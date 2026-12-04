use super::*;
use crate::swl::parse_document;

fn workflow_source(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("workflows")
            .join(name),
    )
    .unwrap()
}

#[test]
fn lower_code_review_produces_executor_workflow() {
    let source = workflow_source("code_review.swl");
    let doc = parse_document(&source).unwrap();
    let lowered = lower_document(&doc).unwrap();

    let workflow = lowered
        .workflows
        .iter()
        .find(|wf| wf.name == "full_review")
        .unwrap();
    assert!(!workflow.steps.is_empty());
    assert!(workflow.outputs.iter().any(|o| o.name == "staff_review"));
    assert!(lowered
        .warnings
        .iter()
        .any(|warning| warning.contains("guard")));
}

#[test]
fn lower_multi_agent_swarm_emits_reduce_output() {
    let source = workflow_source("multi_agent_swarm.swl");
    let doc = parse_document(&source).unwrap();
    let lowered = lower_document(&doc).unwrap();

    let workflow = lowered
        .workflows
        .iter()
        .find(|wf| wf.name == "swarm_with_consensus")
        .unwrap();
    assert!(workflow.outputs.iter().any(|o| o.name == "consensus_spec"));
    let reduce_step = workflow
        .steps
        .iter()
        .find(|s| s.id.contains("reduce_consensus_aggregator"))
        .expect("must have reduce_consensus_aggregator step");
    if let StepType::Llm { context, .. } = &reduce_step.step_type {
        assert!(
            context.iter().any(|c| c.contains("${backend_analysis}")),
            "reduce context must expand bare input identifier to ${{backend_analysis}}: {context:?}"
        );
    } else {
        panic!("expected Llm step for reduce_consensus_aggregator");
    }
}

#[test]
fn lower_legacy_test_execution_emits_log_steps() {
    let source = workflow_source("test_execution.swl");
    let doc = parse_document(&source).unwrap();
    let lowered = lower_document(&doc).unwrap();

    let workflow = lowered
        .workflows
        .iter()
        .find(|wf| wf.name == "main_flow")
        .unwrap();
    assert!(workflow
        .steps
        .iter()
        .any(|step| matches!(step.step_type, StepType::Log { .. })));
}

#[test]
fn lower_workflow_preserves_pre_and_post_guardrail_ordering() {
    let source = r#"
version: "1.0"
name: ordering_test
agents:
  worker:
    model: mock-model
    tools: [shell_exec]
    output_key: worker_out
workflows:
  pipeline:
    type: sequential
    steps:
      - name: run_worker
        delegate: worker
guardrails:
  - name: wf_pre
    type: pre_workflow
    condition: "true"
    on_violation: block
  - name: step_pre_tool
    type: pre_tool
    condition: "!tool_input.contains('rm -rf')"
    on_violation: block
  - name: step_post_agent
    type: post_agent
    condition: "!agent_output.contains('password:')"
    on_violation: block
  - name: wf_post
    type: post_workflow
    condition: "true"
    on_violation: block
"#;
    let doc = parse_document(source).unwrap();
    let lowered = lower_document(&doc).unwrap();
    let wf = &lowered.workflows[0];

    let idx_of = |substr: &str| {
        wf.steps
            .iter()
            .position(|s| s.id.contains(substr))
            .unwrap_or_else(|| panic!("missing step matching '{substr}' in {:?}", wf.steps))
    };

    let pre_wf_idx = idx_of("guard_wf_pre");
    let worker_idx = idx_of("run_worker");
    let post_agent_idx = idx_of("guard_step_post_agent");
    let post_wf_idx = idx_of("guard_wf_post");

    assert!(
        pre_wf_idx < worker_idx,
        "pre_workflow must run BEFORE worker"
    );
    assert!(
        wf.steps[worker_idx]
            .depends_on
            .contains(&wf.steps[pre_wf_idx].id)
            || wf.steps.iter().any(|s| s.id.contains("set_parallel_count")
                && s.depends_on.contains(&wf.steps[pre_wf_idx].id)
                && wf.steps[worker_idx].depends_on.contains(&s.id)),
        "worker step must depend on pre_workflow guard (directly or via parallel_count)"
    );
    assert!(
        worker_idx < post_agent_idx,
        "post_agent must run AFTER worker"
    );
    assert!(post_agent_idx < post_wf_idx);

    // PreTool / PostTool guardrails are lowered onto LoweredSwl.tool_guardrails
    // instead of standalone StepType::Guardrail steps adjacent to StepType::Llm.
    assert!(
        !wf.steps
            .iter()
            .any(|s| s.id.contains("guard_step_pre_tool")),
        "pre_tool must not lower as a standalone StepType::Guardrail step"
    );
    assert_eq!(lowered.tool_guardrails.len(), 1);
    assert_eq!(
        lowered.tool_guardrails[0].name.as_deref(),
        Some("step_pre_tool")
    );
}

#[test]
fn lower_step_guard_invalid_type_fails_closed_before_step_and_echo_honors_pre_guard() {
    let source = r#"
version: "1.0"
name: step_guard_lowering_test
agents:
  worker:
    model: mock-model
workflows:
  invalid_attached_delegate:
    type: sequential
    steps:
      - name: run_worker
        delegate: worker
        guard:
          name: bad_delegate_guard
          type: not_a_real_checkpoint
          condition: "true"
          on_violation: warn
  invalid_attached_echo:
    type: sequential
    steps:
      - name: say_hi
        agent: worker
        action: echo
        input: "hello"
        guard:
          name: bad_echo_guard
          type: post
          condition: "true"
          on_violation: log
  invalid_attached_parallel:
    type: sequential
    steps:
      - name: par_block
        parallel:
          branches:
            - delegate: worker
        guard:
          name: bad_par_guard
          type: pre
          condition: "true"
          on_violation: warn
  echo_with_pre_guard:
    type: sequential
    steps:
      - name: say_safe
        agent: worker
        action: echo
        input: "hello"
        guard:
          name: echo_pre_check
          type: pre_agent
          condition: "true"
          on_violation: block
"#;
    let doc: SwlDocument = serde_yaml::from_str(source).unwrap();
    let lowered = lower_document(&doc).unwrap();

    // 1. Invalid guardrail_type on delegate / echo / parallel must lower BEFORE the step
    //    with fail-closed condition="false", on_violation="block", [guard_timing=pre].
    for (wf_name, target_substr) in [
        ("invalid_attached_delegate", "run_worker"),
        ("invalid_attached_echo", "say_hi"),
        ("invalid_attached_parallel", "worker"),
    ] {
        let wf = lowered
            .workflows
            .iter()
            .find(|w| w.name == wf_name)
            .unwrap_or_else(|| panic!("missing workflow {wf_name}"));
        let guard_idx = wf
            .steps
            .iter()
            .position(|s| matches!(s.step_type, StepType::Guardrail { .. }))
            .unwrap_or_else(|| panic!("{wf_name}: missing guardrail step"));
        let target_idx = wf
            .steps
            .iter()
            .position(|s| {
                s.id.contains(target_substr) && !matches!(s.step_type, StepType::Guardrail { .. })
            })
            .unwrap_or_else(|| panic!("{wf_name}: missing target step '{target_substr}'"));
        assert!(
            guard_idx < target_idx,
            "{wf_name}: invalid step guard must lower BEFORE target step"
        );
        match &wf.steps[guard_idx].step_type {
            StepType::Guardrail {
                condition,
                on_violation,
                description,
                ..
            } => {
                assert_eq!(condition, "false", "{wf_name} must fail closed");
                assert_eq!(on_violation, "block", "{wf_name} must force block");
                assert!(
                    description.ends_with("[guard_timing=pre]"),
                    "{wf_name} must tag [guard_timing=pre], got: {description}"
                );
            }
            other => panic!("expected Guardrail, got {other:?}"),
        }
    }

    // 2. Echo step with valid `pre_agent` guard must lower BEFORE the Log step with [guard_timing=pre].
    let echo_wf = lowered
        .workflows
        .iter()
        .find(|w| w.name == "echo_with_pre_guard")
        .unwrap();
    let pre_idx = echo_wf
        .steps
        .iter()
        .position(|s| matches!(s.step_type, StepType::Guardrail { .. }))
        .unwrap();
    let log_idx = echo_wf
        .steps
        .iter()
        .position(|s| matches!(s.step_type, StepType::Log { .. }))
        .unwrap();
    assert!(
        pre_idx < log_idx,
        "pre_agent guard on echo step must lower BEFORE the Log step"
    );
    assert!(
        echo_wf.steps[log_idx]
            .depends_on
            .contains(&echo_wf.steps[pre_idx].id),
        "Log step must depend on its pre_agent guard"
    );
    match &echo_wf.steps[pre_idx].step_type {
        StepType::Guardrail { description, .. } => {
            assert!(description.ends_with("[guard_timing=pre]"));
        }
        other => panic!("expected Guardrail, got {other:?}"),
    }
}

#[tokio::test]
async fn lower_post_agent_and_parallel_guards_preserve_timing_and_all_branch_outputs() {
    use crate::workflows::{WorkflowExecutor, WorkflowStatus};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let dir = tempfile::tempdir().unwrap();

    // 1. Document-level post_agent guard named without "post_" between agent1 and agent2
    // must inspect agent1's output (not misclassify as pre_agent for agent2).
    let seq_swl = r#"
version: "1.0"
name: post_agent_timing_test
agents:
  agent1:
    model: mock-model
  agent2:
    model: mock-model
workflows:
  two_step_seq:
    type: sequential
    steps:
      - delegate: agent1
      - delegate: agent2
guardrails:
  - name: check_secrets
    type: post_agent
    condition: "!agent_output.contains('password:')"
    on_violation: block
"#;
    let seq_doc = parse_document(seq_swl).unwrap();
    let seq_lowered = lower_document(&seq_doc).unwrap();

    let mut clean_exec =
        WorkflowExecutor::new().with_llm_handler(|_, _| Ok("clean result".to_string()));
    seq_lowered.clone().register_into(&mut clean_exec);
    let clean_res = clean_exec
        .execute("two_step_seq", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(
        clean_res.status,
        WorkflowStatus::Completed,
        "post_agent guard between clean agent1 and agent2 must pass: {:?}",
        clean_res.logs
    );

    let agent2_ran = Arc::new(AtomicUsize::new(0));
    let agent2_ran_clone = Arc::clone(&agent2_ran);
    let mut leak_exec = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
        if prompt.contains("SWL agent: agent1") {
            Ok("leaked password: 123".to_string())
        } else {
            agent2_ran_clone.fetch_add(1, Ordering::SeqCst);
            Ok("clean agent2".to_string())
        }
    });
    seq_lowered.register_into(&mut leak_exec);
    let leak_res = leak_exec
        .execute("two_step_seq", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(leak_res.status, WorkflowStatus::Failed);
    assert_eq!(
        agent2_ran.load(Ordering::SeqCst),
        0,
        "agent2 must not run when agent1's post_agent guard blocks"
    );

    // 2. Parallel workflow with standalone mid-guard must inspect ALL prior branch outputs
    // and prevent subsequent branches from starting when any sibling violates.
    let par_swl = r#"
version: "1.0"
name: parallel_staging_lowering
agents:
  branch_a:
    model: mock-model
  branch_b:
    model: mock-model
  after_gate:
    model: mock-model
workflows:
  staged_par:
    type: parallel
    steps:
      - delegate: branch_a
      - delegate: branch_b
      - guard:
          name: par_secret_gate
          condition: "!agent_output.contains('password:')"
          on_violation: block
      - delegate: after_gate
"#;
    let par_doc = parse_document(par_swl).unwrap();
    let par_lowered = lower_document(&par_doc).unwrap();
    let after_calls = Arc::new(AtomicUsize::new(0));
    let after_calls_clone = Arc::clone(&after_calls);
    let mut par_exec = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
        if prompt.contains("SWL agent: branch_a") {
            // First branch leaks while last branch (`branch_b`) is clean!
            Ok("password: from_branch_a".to_string())
        } else if prompt.contains("SWL agent: after_gate") {
            after_calls_clone.fetch_add(1, Ordering::SeqCst);
            Ok("after_gate ran".to_string())
        } else {
            Ok("clean branch_b".to_string())
        }
    });
    par_lowered.register_into(&mut par_exec);
    let par_res = par_exec
        .execute("staged_par", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(
        par_res.status,
        WorkflowStatus::Failed,
        "lowered parallel post-guard must inspect branch_a even when branch_b is last"
    );
    assert_eq!(
        after_calls.load(Ordering::SeqCst),
        0,
        "branch declared after blocking standalone parallel guard must never run"
    );
}

#[test]
fn lower_empty_steps_nested_parallel_wave_boundary_and_tool_guardrails() {
    // 1. Empty `steps` falls back to doc.agents (test_simple.swl).
    let simple_src = workflow_source("test_simple.swl");
    let simple_doc = parse_document(&simple_src).unwrap();
    let simple_lowered = lower_document(&simple_doc).unwrap();
    let simple_wf = simple_lowered
        .workflows
        .iter()
        .find(|w| w.name == "test_flow")
        .unwrap();
    assert!(
        simple_wf
            .steps
            .iter()
            .any(|s| matches!(s.step_type, StepType::Llm { .. })),
        "test_simple.swl empty steps must fall back to doc.agents"
    );

    // 2. Nested `parallel:` creates a wave boundary before trailing aggregator steps
    //    and records honest `parallel_count` for each wave.
    let swarm_src = workflow_source("multi_agent_swarm.swl");
    let swarm_doc = parse_document(&swarm_src).unwrap();
    let swarm_lowered = lower_document(&swarm_doc).unwrap();
    let quick = swarm_lowered
        .workflows
        .iter()
        .find(|w| w.name == "quick_consensus")
        .unwrap();

    let par_count_3 = quick
        .steps
        .iter()
        .find(|s| {
            matches!(
                &s.step_type,
                StepType::SetVar { name, value } if name == "parallel_count" && value == "3"
            )
        })
        .expect("quick_consensus must emit parallel_count=3 for 3-branch parallel wave");
    let par_count_1 = quick
        .steps
        .iter()
        .find(|s| {
            matches!(
                &s.step_type,
                StepType::SetVar { name, value } if name == "parallel_count" && value == "1"
            )
        })
        .expect("quick_consensus must emit parallel_count=1 for trailing aggregator");
    let agg_step = quick
        .steps
        .iter()
        .find(|s| {
            s.id.contains("consensus_aggregator") && matches!(s.step_type, StepType::Llm { .. })
        })
        .unwrap();
    let par_count_3_pos = quick
        .steps
        .iter()
        .position(|s| s.id == par_count_3.id)
        .unwrap();
    let par_count_1_pos = quick
        .steps
        .iter()
        .position(|s| s.id == par_count_1.id)
        .unwrap();
    let agg_pos = quick
        .steps
        .iter()
        .position(|s| s.id == agg_step.id)
        .unwrap();
    assert!(par_count_3_pos < par_count_1_pos);
    assert!(par_count_1_pos < agg_pos);
    assert!(
        !par_count_1.depends_on.is_empty(),
        "trailing aggregator wave must depend on upstream parallel branch exits"
    );

    // 3. product_sprint.swl keeps PreTool guardrails in LoweredSwl.tool_guardrails
    //    and attached PreTool/PostTool step guards in LoweredSwl.step_tool_guardrails.
    let sprint_src = workflow_source("product_sprint.swl");
    let sprint_doc = parse_document(&sprint_src).unwrap();
    let sprint_lowered = lower_document(&sprint_doc).unwrap();
    assert_eq!(sprint_lowered.tool_guardrails.len(), 2);

    let step_guard_src = r#"
version: "1.0"
name: step_tool_guard_test
agents:
  worker:
    model: mock-model
    tools: [file_read]
workflows:
  run:
    type: sequential
    steps:
      - name: worker_step
        delegate: worker
        guard:
          name: only_readme
          type: pre_tool
          condition: "tool_input.contains('README')"
          on_violation: block
"#;
    let step_doc = parse_document(step_guard_src).unwrap();
    let step_lowered = lower_document(&step_doc).unwrap();
    let run_wf = &step_lowered.workflows[0];
    let worker_llm = run_wf
        .steps
        .iter()
        .find(|s| matches!(s.step_type, StepType::Llm { .. }))
        .unwrap();
    assert!(
        !run_wf
            .steps
            .iter()
            .any(|s| matches!(s.step_type, StepType::Guardrail { .. })),
        "attached pre_tool guard must not emit standalone StepType::Guardrail"
    );
    let attached = step_lowered
        .step_tool_guardrails
        .get(&worker_llm.id)
        .expect("step_tool_guardrails must contain worker_step id");
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].name.as_deref(), Some("only_readme"));
}

#[test]
fn lower_aggregate_preserves_metadata_dedups_context_and_normalizes_role_instruction() {
    let source = r#"
version: "1.0"
name: agg_dedup_test
state:
  fields:
    - name: unset_field
      type: string
    - name: seeded_field
      type: string
      default: "seed"
agents:
  worker:
    model:
      name: default
      temperature: 0.25
      max_tokens: 16384
    role: "Worker checking {{ seeded_field }}"
    instruction: "Inspect {{ worker_out | default('ok') }}"
    tools: [file_read, grep_search]
    output_key: worker_out
  merger:
    model:
      name: default
      temperature: 0.1
      max_tokens: 12288
    role: "Merger role"
    instruction: "Base merge instruction"
    tools: [file_read, file_write]
    output_key: merged_out
workflows:
  pipeline:
    type: sequential
    steps:
      - delegate: worker
      - delegate: merger
        input:
          summary: "{{ all_previous }}"
    merge:
      agent: merger
      instruction: "Final merge {{ worker_out }}"
"#;
    let doc = parse_document(source).unwrap();
    let lowered = lower_document(&doc).unwrap();
    let wf = &lowered.workflows[0];

    // Check normalized role/instruction and StepType::Llm fields on worker
    let worker_step = wf.steps.iter().find(|s| s.id.contains("worker")).unwrap();
    assert_eq!(worker_step.timeout_secs, None);
    if let StepType::Llm {
        prompt,
        tools,
        max_tokens,
        temperature,
        model,
        ..
    } = &worker_step.step_type
    {
        assert!(prompt.contains("Worker checking ${seeded_field}"));
        assert!(prompt.contains("Inspect ${worker_out}"));
        assert_eq!(
            tools,
            &vec!["file_read".to_string(), "grep_search".to_string()]
        );
        assert_eq!(*max_tokens, Some(16384));
        assert!((temperature.unwrap() - 0.25).abs() < 0.01);
        assert_eq!(model.as_deref(), Some("default"));
    } else {
        panic!("expected StepType::Llm");
    }

    // Check `all_previous` on second delegate step has no 2x duplication and no unset_field
    let second_step = wf
        .steps
        .iter()
        .filter(|s| matches!(s.step_type, StepType::Llm { .. }))
        .nth(1)
        .unwrap();
    if let StepType::Llm { context, .. } = &second_step.step_type {
        let joined = context.join("\n");
        assert_eq!(joined.matches("${worker_out}").count(), 1);
        assert!(!joined.contains("001_worker"));
        assert!(!joined.contains("unset_field"));
    } else {
        panic!("expected StepType::Llm");
    }

    // Check merge stage preserves `SWL agent:`, `Requested tools:`, and `Stage instruction:`
    let merge_step = wf
        .steps
        .iter()
        .find(|s| s.id.contains("merge_merger"))
        .unwrap();
    assert_eq!(merge_step.timeout_secs, None);
    if let StepType::Llm {
        prompt,
        context,
        tools,
        max_tokens,
        ..
    } = &merge_step.step_type
    {
        assert!(prompt.contains("SWL agent: merger"));
        assert!(prompt.contains("Requested tools: file_read, file_write"));
        assert!(prompt.contains("Stage instruction:\nFinal merge ${worker_out}"));
        assert_eq!(
            tools,
            &vec!["file_read".to_string(), "file_write".to_string()]
        );
        assert_eq!(*max_tokens, Some(12288));
        assert_eq!(
            context.iter().filter(|c| c.contains("worker_out")).count(),
            1
        );
        assert!(!context.iter().any(|c| c.contains("unset_field")));
    } else {
        panic!("expected StepType::Llm");
    }
}

#[test]
fn lower_document_rejects_reduce_code_stage_honestly() {
    let mut doc = parse_document(
        r#"
version: "1.0"
name: code_reduce_rej
agents:
  a:
    model: default
workflows:
  mr:
    type: map_reduce
    map:
      targets: [a]
    reduce:
      agent: a
"#,
    )
    .unwrap();
    doc.workflows.get_mut("mr").unwrap().reduce = Some(crate::swl::parser::ast::ReduceStage::Code(
        crate::swl::parser::ast::CodeBlock {
            language: crate::swl::parser::ast::CodeLanguage::Rust,
            code: "true".to_string(),
        },
    ));
    let err = lower_document(&doc).unwrap_err().to_string();
    assert!(
        err.contains("inline code reduce"),
        "unexpected error: {err}"
    );
}
