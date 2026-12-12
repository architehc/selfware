use super::*;

#[test]
fn test_evaluate_simple_boolean() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new();

    assert!(engine.evaluate_inline_expression("true", &ctx).is_pass());
    assert!(engine.evaluate_inline_expression("false", &ctx).is_fail());
}

#[test]
fn test_evaluate_contains() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_agent_output("agent1", "This is a test output with [CRITICAL] issue");

    let result = engine.evaluate_inline_expression("agent_output.contains('[CRITICAL]')", &ctx);
    assert!(result.is_pass(), "Should detect CRITICAL in output");

    let result = engine.evaluate_inline_expression("agent_output.contains('[LOW]')", &ctx);
    assert!(result.is_fail(), "Should not detect LOW in output");
}

#[test]
fn test_evaluate_negation() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_agent_output("agent1", "safe output");

    let result = engine.evaluate_inline_expression("!agent_output.contains('dangerous')", &ctx);
    assert!(result.is_pass(), "Negation should work");
}

#[test]
fn test_evaluate_comparison() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_state("count", 10);

    let result = engine.evaluate_inline_expression("state.count > 5", &ctx);
    assert!(result.is_pass(), "10 > 5 should pass");

    let result = engine.evaluate_inline_expression("state.count < 5", &ctx);
    assert!(result.is_fail(), "10 < 5 should fail");
}

#[test]
fn test_composite_and() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_agent_output("agent1", "test output")
        .with_state("count", 5);

    let conditions = vec![
        Condition::Inline("agent_output.contains('test')".to_string()),
        Condition::Inline("state.count > 3".to_string()),
    ];

    let result = engine.evaluate_composite_condition(LogicalOperator::And, &conditions, &ctx);
    assert!(result.is_pass());
}

#[test]
fn test_composite_or() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_agent_output("agent1", "test output");

    let conditions = vec![
        Condition::Inline("agent_output.contains('missing')".to_string()),
        Condition::Inline("agent_output.contains('test')".to_string()),
    ];

    let result = engine.evaluate_composite_condition(LogicalOperator::Or, &conditions, &ctx);
    assert!(result.is_pass());
}

#[test]
fn test_evaluate_rust_code() {
    let engine = GuardrailEngine::new();
    let ctx =
        GuardrailContext::new().with_agent_output("agent1", "[CRITICAL] Security issue found");

    // Use a direct inline expression that the simplified evaluator can handle.
    // The evaluator resolves agent_output from context and checks .contains().
    let code = r#"
            // Check for critical issues
            !agent_output.contains("[CRITICAL]")
        "#;

    let result = engine.evaluate_rust_code(code, &ctx);
    assert!(
        result.is_fail(),
        "Should detect CRITICAL in code evaluation"
    );
}

#[test]
fn test_evaluate_equality() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_state("count", 42);

    // Test numeric equality
    let result = engine.evaluate_inline_expression("state.count == 42", &ctx);
    assert!(
        result.is_pass(),
        "state.count == 42 should pass, got: {:?}",
        result
    );

    // Test inequality
    let result = engine.evaluate_inline_expression("state.count != 10", &ctx);
    assert!(
        result.is_pass(),
        "state.count != 10 should pass, got: {:?}",
        result
    );

    // Test string equality
    let ctx2 = GuardrailContext::new().with_state("name", "test");
    let result = engine.evaluate_inline_expression("state.name == 'test'", &ctx2);
    assert!(
        result.is_pass(),
        "state.name == 'test' should pass, got: {:?}",
        result
    );
}

#[test]
fn test_json_logic_comparison_operators() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_state("count", 10);

    // Test >= operator
    let json_logic = r#"{">=": [{"var": "count"}, 5]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        ">= should pass when count is 10, got: {:?}",
        result
    );

    // Test < operator
    let json_logic = r#"{"<": [{"var": "count"}, 20]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "< should pass when count is 10 and comparing to 20, got: {:?}",
        result
    );
}

#[test]
fn test_json_logic_and_operator() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_state("count", 10)
        .with_state("enabled", true);

    // Test AND with two true conditions
    let json_logic = r#"{"and": [{"var": "count"}, {"var": "enabled"}]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "AND should pass when both conditions are true, got: {:?}",
        result
    );
}

#[test]
fn test_summary_should_block_for_fail_and_error_outcomes() {
    let fail_outcome = GuardrailOutcome {
        guardrail_name: "block_on_fail".to_string(),
        guardrail_type: GuardrailType::PreTool,
        result: EvaluationResult::Fail {
            reason: "blocked by policy".to_string(),
        },
        action: ViolationAction::Block,
        timestamp: std::time::Instant::now(),
        evaluation_duration_ms: 1,
    };
    let summary_fail = GuardrailSummary {
        total_checked: 1,
        failed: 1,
        blocked: 1,
        outcomes: vec![fail_outcome],
        ..Default::default()
    };
    assert!(
        summary_fail.should_block(),
        "Blocking Fail outcome must cause should_block() to return true"
    );
    assert_eq!(summary_fail.blocking_violations().len(), 1);

    let error_outcome = GuardrailOutcome {
        guardrail_name: "abort_on_eval_error".to_string(),
        guardrail_type: GuardrailType::PreTool,
        result: EvaluationResult::Error {
            message: "evaluation aborted with error".to_string(),
        },
        action: ViolationAction::Block,
        timestamp: std::time::Instant::now(),
        evaluation_duration_ms: 1,
    };
    let summary_error = GuardrailSummary {
        total_checked: 1,
        errors: 1,
        blocked: 1,
        outcomes: vec![error_outcome],
        ..Default::default()
    };
    assert!(
        summary_error.should_block(),
        "Blocking Error outcome must fail closed and cause should_block() to return true"
    );
    assert_eq!(summary_error.blocking_violations().len(), 1);
}

#[test]
fn test_evaluate_inline_compound_and_method_transforms() {
    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_agent_output("agent1", "Found [CRITICAL] issue in module")
        .with_state("count", 3)
        .with_state("items", serde_json::json!(["a", "b"]));

    // .len() > 0 on string and array
    assert!(engine
        .evaluate_inline_expression("agent_output.len() > 0", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.items.len() > 0", &ctx)
        .is_pass());

    // .to_lowercase().contains(...)
    assert!(engine
        .evaluate_inline_expression("agent_output.to_lowercase().contains('critical')", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("agent_output.to_lowercase().contains('nonexistent')", &ctx)
        .is_fail());

    // Compound && and || expressions
    assert!(engine
        .evaluate_inline_expression(
            "agent_output.len() > 0 && agent_output.to_lowercase().contains('critical')",
            &ctx
        )
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.count > 10 || state.items.len() > 0", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression(
            "state.count > 10 && agent_output.to_lowercase().contains('critical')",
            &ctx
        )
        .is_fail());
    assert!(engine
        .evaluate_inline_expression("state.count > 10 || state.count < 0", &ctx)
        .is_fail());
}

#[test]
fn test_evaluate_rust_let_bindings_map_or_and_if_else() {
    let engine = GuardrailEngine::new();

    // Test let bindings + .map_or + .unwrap_or from code_review.swl
    let code = r#"
        // Fail if critical issues found without override
        let has_critical = args.agent_outputs.security_review
          .map_or(false, |r| r.contains("[CRITICAL]"));
        let allow_critical = args.state.allow_critical.unwrap_or(false);
        !has_critical || allow_critical
    "#;

    let ctx_clean =
        GuardrailContext::new().with_agent_output("security_review", "All checks passed");
    assert!(engine.evaluate_rust_code(code, &ctx_clean).is_pass());

    let ctx_critical =
        GuardrailContext::new().with_agent_output("security_review", "[CRITICAL] RCE found");
    assert!(engine.evaluate_rust_code(code, &ctx_critical).is_fail());

    let ctx_override = GuardrailContext::new()
        .with_agent_output("security_review", "[CRITICAL] RCE found")
        .with_state("allow_critical", true);
    assert!(engine.evaluate_rust_code(code, &ctx_override).is_pass());

    // Test if / else from bug_investigation.swl
    let if_else_code = r#"
        if args.state.severity == "critical" {
          args.state.reproduction_Confirmed == true
        } else {
          true
        }
    "#;
    let ctx_non_crit = GuardrailContext::new().with_state("severity", "low");
    assert!(engine
        .evaluate_rust_code(if_else_code, &ctx_non_crit)
        .is_pass());

    let ctx_crit_unconfirmed = GuardrailContext::new().with_state("severity", "critical");
    assert!(engine
        .evaluate_rust_code(if_else_code, &ctx_crit_unconfirmed)
        .is_fail());

    let ctx_crit_confirmed = GuardrailContext::new()
        .with_state("severity", "critical")
        .with_state("reproduction_Confirmed", true);
    assert!(engine
        .evaluate_rust_code(if_else_code, &ctx_crit_confirmed)
        .is_pass());
}

#[test]
fn test_shipped_swl_workflows_guardrails_and_tools() {
    use crate::swl::lowering::lower_document;
    use crate::swl::parser::{parse_document, validate_document, GuardCondition};
    use crate::tools::ToolRegistry;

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

        // Verify all agent tools exist in ToolRegistry
        for (agent_name, agent) in &doc.agents {
            for tool in &agent.tools {
                assert!(
                    registry.get(tool).is_some(),
                    "{path}: agent '{agent_name}' references unknown tool '{tool}'"
                );
            }
        }

        // Verify lowering succeeds
        let _lowered =
            lower_document(&doc).unwrap_or_else(|e| panic!("Failed to lower {path}: {e}"));

        // Verify every guardrail evaluates without EvaluationResult::Error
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

#[test]
fn test_unset_sources_fail_closed_under_negation_and_len() {
    use crate::swl::guardrails::patterns::{
        max_output_length, no_secrets_in_output, safe_shell_command,
    };

    let engine = GuardrailEngine::new();
    let empty_ctx = GuardrailContext::new();

    // Unset tool_input / agent_output must NEVER pass via negation or 0-length substitution.
    let shell_res = engine.evaluate_condition(&safe_shell_command(), &empty_ctx);
    assert!(
        shell_res.is_fail(),
        "safe_shell_command must fail closed when tool_input is unset, got: {shell_res:?}"
    );

    let secrets_res = engine.evaluate_condition(&no_secrets_in_output(), &empty_ctx);
    assert!(
        secrets_res.is_fail(),
        "no_secrets_in_output must fail closed when agent_output is unset, got: {secrets_res:?}"
    );

    let len_res = engine.evaluate_condition(&max_output_length(100), &empty_ctx);
    assert!(
        len_res.is_fail(),
        "max_output_length must fail closed when agent_output is unset, got: {len_res:?}"
    );

    // Populated safe contexts still pass.
    let safe_tool_ctx = GuardrailContext::new().with_tool_input("ls -la /workspace");
    assert!(engine
        .evaluate_condition(&safe_shell_command(), &safe_tool_ctx)
        .is_pass());

    let safe_agent_ctx = GuardrailContext::new().with_agent_output("a1", "clean output");
    assert!(engine
        .evaluate_condition(&no_secrets_in_output(), &safe_agent_ctx)
        .is_pass());
    assert!(engine
        .evaluate_condition(&max_output_length(100), &safe_agent_ctx)
        .is_pass());
}

#[test]
fn test_one_armed_if_without_else_fails_closed() {
    let engine = GuardrailEngine::new();

    let allowed_ctx = GuardrailContext::new().with_tool_input("/workspace/src/lib.rs");
    assert!(engine
        .evaluate_inline_expression(
            "if tool_input.starts_with('/workspace') { true }",
            &allowed_ctx
        )
        .is_pass());

    let outside_ctx = GuardrailContext::new().with_tool_input("/etc/passwd");
    assert!(
        engine
            .evaluate_inline_expression(
                "if tool_input.starts_with('/workspace') { true }",
                &outside_ctx
            )
            .is_fail(),
        "one-armed if without else must fail closed when condition is false"
    );
}

#[test]
fn test_json_logic_comparisons_and_negation_fail_closed_when_unset() {
    let engine = GuardrailEngine::new();
    let empty_ctx = GuardrailContext::new();

    // Missing operands in !=, ==, numeric compares, and nested ! must ALL fail closed.
    let unset_cases = [
        r#"{"!=": ["tool_input", "rm -rf"]}"#,
        r#"{"!=": ["rm -rf", "tool_input"]}"#,
        r#"{"!=": [{"var": "tool_input"}, "rm -rf"]}"#,
        r#"{"!=": ["rm -rf", {"var": "tool_input"}]}"#,
        r#"{"!": {"==": ["tool_input", "rm -rf"]}}"#,
        r#"{"!": {"==": [{"var": "tool_input"}, "rm -rf"]}}"#,
        r#"{"!": [{"==": ["tool_input", "rm -rf"]}]}"#,
        r#"{"!": {"and": [true, {"==": ["tool_input", "rm -rf"]}]}}"#,
        r#"{"!": {"or": [false, {"==": ["tool_input", "rm -rf"]}]}}"#,
        r#"{"==": [{"contains": ["tool_input", "rm -rf"]}, false]}"#,
        r#"{"<=": ["state.duration", 300]}"#,
        r#"{"<=": [{"var": "state.duration"}, 300]}"#,
        r#"{"!": {">": ["state.duration", 300]}}"#,
        r#"{"!=": ["agent_output", "password:"]}"#,
    ];

    for logic in unset_cases {
        let res = engine.evaluate_json_logic(logic, &empty_ctx);
        assert!(
            res.is_fail(),
            "JSON Logic {logic} must fail closed on empty context, got: {res:?}"
        );
    }

    // Populated safe context passes.
    let safe_ctx = GuardrailContext::new()
        .with_tool_input("echo hi")
        .with_state("duration", 42);
    assert!(engine
        .evaluate_json_logic(r#"{"!=": ["tool_input", "rm -rf"]}"#, &safe_ctx)
        .is_pass());
    assert!(engine
        .evaluate_json_logic(r#"{"!=": [{"var": "tool_input"}, "rm -rf"]}"#, &safe_ctx)
        .is_pass());
    assert!(engine
        .evaluate_json_logic(r#"{"!": {"==": ["tool_input", "rm -rf"]}}"#, &safe_ctx)
        .is_pass());
    assert!(engine
        .evaluate_json_logic(r#"{"<=": [{"var": "state.duration"}, 300]}"#, &safe_ctx)
        .is_pass());

    // Populated unsafe context fails.
    let unsafe_ctx = GuardrailContext::new()
        .with_tool_input("rm -rf")
        .with_state("duration", 500);
    assert!(engine
        .evaluate_json_logic(r#"{"!=": ["tool_input", "rm -rf"]}"#, &unsafe_ctx)
        .is_fail());
    assert!(engine
        .evaluate_json_logic(r#"{"!=": [{"var": "tool_input"}, "rm -rf"]}"#, &unsafe_ctx)
        .is_fail());
    assert!(engine
        .evaluate_json_logic(r#"{"!": {"==": ["tool_input", "rm -rf"]}}"#, &unsafe_ctx)
        .is_fail());
    assert!(engine
        .evaluate_json_logic(r#"{"<=": [{"var": "state.duration"}, 300]}"#, &unsafe_ctx)
        .is_fail());
}

#[test]
fn test_unwrap_or_and_test_execution_workflow_fail_closed_when_unset() {
    use crate::swl::parser::{parse_document, validate_document, GuardCondition};

    let engine = GuardrailEngine::new();
    let empty_ctx = GuardrailContext::new();

    // unwrap_or / unwrap_or_default must never supply defaults that satisfy safety checks.
    for expr in [
        r#"!tool_input.unwrap_or("").contains('rm -rf')"#,
        r#"!tool_input.unwrap_or_default().contains('rm -rf')"#,
        r#"!agent_output.unwrap_or("").to_lowercase().contains('password:')"#,
        r#"state.duration.unwrap_or(0) <= 300"#,
        r#"state.safe_mode.unwrap_or(true) == true"#,
    ] {
        let res = engine.evaluate_inline_expression(expr, &empty_ctx);
        assert!(
            res.is_fail(),
            "expression '{expr}' must fail closed when unset, got: {res:?}"
        );
    }

    let rust_res = engine.evaluate_rust_code(
        r#"
        let cmd = tool_input.unwrap_or("");
        !cmd.contains("rm -rf")
        "#,
        &empty_ctx,
    );
    assert!(
        rust_res.is_fail(),
        "rust unwrap_or binding must fail closed when unset, got: {rust_res:?}"
    );

    // Populated values still evaluate normally through unwrap_or.
    let safe_ctx = GuardrailContext::new()
        .with_tool_input("echo hi")
        .with_state("duration", 12);
    assert!(engine
        .evaluate_inline_expression(r#"!tool_input.unwrap_or("").contains('rm -rf')"#, &safe_ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.duration.unwrap_or(0) <= 300", &safe_ctx)
        .is_pass());

    let bad_ctx = GuardrailContext::new()
        .with_tool_input("rm -rf /tmp/x")
        .with_state("duration", 301);
    assert!(engine
        .evaluate_inline_expression(r#"!tool_input.unwrap_or("").contains('rm -rf')"#, &bad_ctx)
        .is_fail());
    assert!(engine
        .evaluate_inline_expression("state.duration.unwrap_or(0) <= 300", &bad_ctx)
        .is_fail());

    // Shipped workflows/test_execution.swl guardrails fail closed when state is absent.
    let full_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/test_execution.swl");
    let source = std::fs::read_to_string(&full_path).unwrap();
    let doc = parse_document(&source).unwrap();
    assert!(validate_document(&doc).is_empty());

    let to_cond = |g: &crate::swl::parser::ast::Guardrail| match &g.condition {
        GuardCondition::Inline(expr) => Condition::Inline(expr.clone()),
        GuardCondition::Code(block) => Condition::Code {
            language: block.language.as_str().to_string(),
            content: block.code.clone(),
        },
    };
    let timeout_guard = doc
        .guardrails
        .iter()
        .find(|g| g.name.as_deref() == Some("execution_timeout"))
        .expect("execution_timeout guardrail");
    let safe_guard = doc
        .guardrails
        .iter()
        .find(|g| g.name.as_deref() == Some("safe_execution"))
        .expect("safe_execution guardrail");

    assert!(engine
        .evaluate_condition(&to_cond(timeout_guard), &empty_ctx)
        .is_fail());
    assert!(engine
        .evaluate_condition(&to_cond(safe_guard), &empty_ctx)
        .is_fail());

    let valid_ctx = GuardrailContext::new()
        .with_state("duration", 12.5)
        .with_state("safe_mode", true);
    assert!(engine
        .evaluate_condition(&to_cond(timeout_guard), &valid_ctx)
        .is_pass());
    assert!(engine
        .evaluate_condition(&to_cond(safe_guard), &valid_ctx)
        .is_pass());

    let over_timeout_ctx = GuardrailContext::new().with_state("duration", 301.0);
    assert!(engine
        .evaluate_condition(&to_cond(timeout_guard), &over_timeout_ctx)
        .is_fail());
}

#[test]
fn test_map_or_is_none_is_some_and_let_only_blocks_fail_closed_when_unset() {
    let engine = GuardrailEngine::new();
    let empty_ctx = GuardrailContext::new();

    // Slice 7 Issue 8: unset receiver on .map_or, .is_none(), .is_some() must fail closed.
    for expr in [
        "state.approval.map_or(true, |x| x)",
        "!state.approval.map_or(false, |x| x)",
        "state.approval.is_none()",
        "!state.approval.is_none()",
        "state.approval.is_some()",
        "!state.approval.is_some()",
    ] {
        let res = engine.evaluate_inline_expression(expr, &empty_ctx);
        assert!(
            res.is_fail(),
            "expression '{expr}' must fail closed on unset receiver, got: {res:?}"
        );
    }

    // Rust code blocks with only `let` bindings must fail closed instead of returning Pass.
    assert!(
        engine
            .evaluate_rust_code("let token = state.approval_token;", &empty_ctx)
            .is_fail(),
        "let-only block binding unset variable must fail closed"
    );
    let set_ctx = GuardrailContext::new().with_state("approval_token", "tok_123");
    assert!(
        engine
            .evaluate_rust_code("let token = state.approval_token;", &set_ctx)
            .is_fail(),
        "let-only block with no boolean expression must fail closed"
    );

    // Populated non-null receiver works normally.
    let approved_ctx = GuardrailContext::new().with_state("approval", true);
    assert!(engine
        .evaluate_inline_expression("state.approval.map_or(false, |x| x)", &approved_ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.approval.is_some()", &approved_ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.approval.is_none()", &approved_ctx)
        .is_fail());
}

#[test]
fn test_args_args_field_resolves_only_from_tool_input_never_workflow_state() {
    let engine = GuardrailEngine::new();

    // Slice 7 Issue 10: unrelated workflow state `confirm = true` must NOT satisfy
    // `args.args.confirm == true` when tool_input omitted `confirm` or set it null.
    let state_polluted_missing = GuardrailContext::new()
        .with_state("confirm", true)
        .with_tool_input(r#"{"path":"src/lib.rs"}"#);
    assert!(
        engine
            .evaluate_inline_expression("args.args.confirm == true", &state_polluted_missing)
            .is_fail(),
        "missing tool argument must not fall back to workflow state"
    );

    let state_polluted_null = GuardrailContext::new()
        .with_state("confirm", true)
        .with_tool_input(r#"{"confirm":null}"#);
    assert!(
        engine
            .evaluate_inline_expression("args.args.confirm == true", &state_polluted_null)
            .is_fail(),
        "null tool argument must not fall back to workflow state"
    );

    let valid_tool_arg = GuardrailContext::new().with_tool_input(r#"{"confirm":true}"#);
    assert!(engine
        .evaluate_inline_expression("args.args.confirm == true", &valid_tool_arg)
        .is_pass());
}

#[tokio::test]
async fn test_map_or_and_sibling_combinators_propagate_closure_errors_and_block() {
    use crate::swl::guardrails::GuardrailEnforcer;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_state("n", 2)
        .with_state("label", "release");

    // 1. Closure body evaluation errors (e.g. comparing number to non-numeric string,
    // invalid regex, or unresolvable expression) MUST return EvaluationResult::Error
    // instead of falling back to a truthy raw expression string.
    for bad_expr in [
        r#"state.n.map_or(false, |n| n < "3")"#,
        r#"state.n.map_or_else(|| false, |n| n < "3")"#,
        r#"state.n.map(|n| n < "3")"#,
        r#"state.n.and_then(|n| n < "3")"#,
        r#"state.n.is_some_and(|n| n < "3")"#,
        r#"state.n.filter(|n| n < "3")"#,
        r#"state.label.map_or(false, |s| s.matches("[unclosed"))"#,
        r#"state.n.map_or(false, |n| n.unknown_combinator(1 + 2))"#,
        r#"(state.n < "3") != false"#,
    ] {
        let res = engine.evaluate_inline_internal(bad_expr, &ctx, &HashMap::new());
        assert!(
            matches!(res, InternalEval::Error(_)),
            "expression '{bad_expr}' must return InternalEval::Error, got: {res:?}"
        );
        let pub_res = engine.evaluate_inline_expression(bad_expr, &ctx);
        assert!(
            pub_res.is_error(),
            "expression '{bad_expr}' must propagate EvaluationResult::Error, got: {pub_res:?}"
        );
    }

    // 2. Rust `let` bindings wrapping an errored combinator or invalid RHS must also propagate Error.
    for bad_rust in [
        r#"let ok = state.n.map_or(false, |n| n < "3"); true"#,
        r#"let ok = state.n.and_then(|n| n < "3"); true"#,
        r#"let ok = foo(1) / bar(2); ok"#,
    ] {
        let res = engine.evaluate_rust_code(bad_rust, &ctx);
        assert!(
            res.is_error(),
            "Rust block '{bad_rust}' must propagate Error, got: {res:?}"
        );
    }

    // 3. A Block guardrail using `state.n.map_or(false, |n| n < "3")` must actually block.
    let enforcer = GuardrailEnforcer::new();
    let def = GuardrailDef {
        name: "numeric_bound".to_string(),
        guardrail_type: GuardrailType::PreTool,
        condition: Condition::Inline(r#"state.n.map_or(false, |n| n < "3")"#.to_string()),
        on_violation: ViolationAction::Block,
        description: None,
        severity: None,
        tags: Vec::new(),
    };
    let summary = enforcer.check_single(&def, &ctx).await;
    assert!(
        summary.should_block(),
        "Block guardrail must block when map_or closure errors: {summary:?}"
    );

    // 4. Valid value-producing and boolean-producing combinator closures continue to resolve cleanly.
    assert!(engine
        .evaluate_inline_expression("state.n.map_or(false, |n| n < 3)", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.n.is_some_and(|n| n == 2)", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.label.map_or(0, |s| s.len()) == 7", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.n.unwrap_or_else(|| 0) < 3", &GuardrailContext::new())
        .is_fail());
}

#[tokio::test]
async fn test_resolve_operand_checked_rejects_arithmetic_indexing_and_malformed_quotes_fail_closed()
{
    use crate::swl::guardrails::GuardrailEnforcer;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_state("n", 2)
        .with_state("m", 1)
        .with_state("items", serde_json::json!(["secret", "public"]))
        .with_state("name", "release");

    // Arithmetic (`n + 1`), array indexing (`xs[0]`), and unclosed quotes (`"2`, `'secret`)
    // in equality/inequality operands must return EvaluationResult::Error (fail-closed)
    // instead of falling back to raw expression strings that make `!=` falsely Pass.
    for bad_expr in [
        r#"state.n.map_or(false, |n| n + 1 != 3)"#,
        r#"state.items.map_or(false, |xs| xs[0] != "secret")"#,
        r#"state.n.map_or(false, |n| n != "2)"#,
        r#"state.n != "2"#,
        r#"state.name != 'release"#,
        r#"state.n + 1 != 3"#,
        r#"state.items[0] != "secret""#,
        r#"!state.items.map_or(false, |xs| xs[0] == "secret")"#,
    ] {
        let internal = engine.evaluate_inline_internal(bad_expr, &ctx, &HashMap::new());
        assert!(
            matches!(internal, InternalEval::Error(_)),
            "expression '{bad_expr}' must return InternalEval::Error, got: {internal:?}"
        );
        let res = engine.evaluate_inline_expression(bad_expr, &ctx);
        assert!(
            res.is_error(),
            "expression '{bad_expr}' must evaluate to EvaluationResult::Error, got: {res:?}"
        );

        let enforcer = GuardrailEnforcer::new();
        let def = GuardrailDef {
            name: "fail_closed_operand_check".to_string(),
            guardrail_type: GuardrailType::PreTool,
            condition: Condition::Inline(bad_expr.to_string()),
            on_violation: ViolationAction::Block,
            description: None,
            severity: None,
            tags: Vec::new(),
        };
        let summary = enforcer.check_single(&def, &ctx).await;
        assert!(
            summary.should_block(),
            "Block guardrail '{bad_expr}' must fail closed and block, got: {summary:?}"
        );
    }

    // Numeric `+` in Rust `let` bindings must also error rather than concatenating digits.
    let bad_rust_add = engine.evaluate_rust_code("let total = state.n + state.m; total != 3", &ctx);
    assert!(
        bad_rust_add.is_error(),
        "numeric `+` in Rust `let` must return Error rather than string-concatenating, got: {bad_rust_add:?}"
    );

    // Valid quoted literals, numbers, booleans, null, and parenthesized variable lookups keep working.
    assert!(engine
        .evaluate_inline_expression(r#"state.name == "release""#, &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("(state.n) == 2", &ctx)
        .is_pass());
    assert!(engine
        .evaluate_inline_expression("state.missing == null", &ctx)
        .is_pass());
}
