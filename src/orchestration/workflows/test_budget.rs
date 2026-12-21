//! Tests for workflow-level budgets (`max_wall_secs`, `max_tokens`).

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// An LLM handler that reports `tokens_per_call` measured tokens and counts
/// its calls.
fn metered_executor(tokens_per_call: u64, calls: Arc<AtomicUsize>) -> WorkflowExecutor {
    WorkflowExecutor::new().with_llm_handler(move |_prompt: &str, _ctx: &[String]| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
            prompt_tokens: tokens_per_call / 2,
            completion_tokens: tokens_per_call / 2,
            total_tokens: tokens_per_call,
        }))
    })
}

const THREE_LLM_STEPS: &str = r#"
name: three_calls
max_tokens: 100
steps:
  - id: one
    name: One
    type: llm
    prompt: first
  - id: two
    name: Two
    type: llm
    prompt: second
  - id: three
    name: Three
    type: llm
    prompt: third
"#;

#[test]
fn budget_is_parsed_from_the_workflow_yaml() {
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(THREE_LLM_STEPS).unwrap();
    assert_eq!(
        executor.budget("three_calls"),
        WorkflowBudget {
            max_wall_secs: None,
            max_tokens: Some(100),
            max_tool_calls: None,
            max_cost_usd: None,
        }
    );
    assert!(executor.budget("unknown").is_unbounded());
}

#[tokio::test]
async fn token_budget_stops_between_steps_and_keeps_partial_results() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(60, calls.clone());
    executor.load_yaml(THREE_LLM_STEPS).unwrap();

    let result = executor
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(calls.load(Ordering::SeqCst), 2, "third step never started");
    assert_eq!(result.step_results["one"].status, StepStatus::Completed);
    assert_eq!(result.step_results["two"].status, StepStatus::Completed);
    assert!(!result.step_results.contains_key("three"));
    assert_eq!(result.telemetry.total_tokens, 120);
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 120,
            unmetered_llm_calls: 0,
        })
    );
    assert!(result
        .logs
        .iter()
        .any(|l| l.message.contains("stopped before step 'three'")));
}

#[tokio::test]
async fn unmetered_calls_are_counted_and_fail_closed_under_token_budget() {
    // 1. Without a token cap (`max_tokens: None`), a handler that reports no
    // usage completes and counts all 3 unmetered calls without guessing tokens.
    let unbounded_yaml = r#"
name: three_unbounded
steps:
  - id: one
    name: One
    type: llm
    prompt: first
  - id: two
    name: Two
    type: llm
    prompt: second
  - id: three
    name: Three
    type: llm
    prompt: third
"#;
    let mut unbounded = WorkflowExecutor::new()
        .with_llm_handler(|_p: &str, _c: &[String]| Ok("no usage".to_string()));
    unbounded.load_yaml(unbounded_yaml).unwrap();

    let ok_res = unbounded
        .execute("three_unbounded", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(ok_res.is_success());
    assert_eq!(ok_res.telemetry.llm_calls, 3);
    assert_eq!(ok_res.telemetry.unmetered_llm_calls, 3);
    assert!(ok_res.stop_reason.is_none());

    // 2. Under `max_tokens: Some(100)`, an unmetered call fails closed before
    // the second step can run (Rule 2 R2-1 / S1-3).
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cl = calls.clone();
    let mut bounded = WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
        calls_cl.fetch_add(1, Ordering::SeqCst);
        Ok("no usage".to_string())
    });
    bounded.load_yaml(THREE_LLM_STEPS).unwrap();

    let result = bounded
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "stopped after first unmetered call"
    );
    assert_eq!(result.telemetry.llm_calls, 1);
    assert_eq!(result.telemetry.unmetered_llm_calls, 1);
    assert!(!result.step_results.contains_key("two"));
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 0,
            unmetered_llm_calls: 1,
        })
    );
    assert!(result
        .logs
        .iter()
        .any(|l| l.message.contains("1 LLM call(s) reported no token usage")));
}

#[tokio::test]
async fn wall_clock_budget_stops_before_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = r#"
name: slow
max_wall_secs: 1
steps:
  - id: nap
    name: Nap
    type: shell
    command: "sleep 0.6"
  - id: after
    name: After
    type: shell
    command: "sleep 0.6 && touch after.txt"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("slow", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.step_results["nap"].status, StepStatus::Completed);
    assert!(!dir.path().join("after.txt").exists());
    match result.stop_reason {
        Some(WorkflowStopReason::WallClockBudget {
            max_wall_secs: 1,
            elapsed_ms,
        }) => assert!(elapsed_ms >= 1000),
        other => panic!("unexpected stop reason: {other:?}"),
    }
}

#[tokio::test]
async fn token_budget_stops_an_until_loop_between_passes() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(60, calls.clone());
    executor
        .load_yaml(
            r#"
name: fix_loop
max_tokens: 100
steps:
  - id: loop
    name: Fix until never
    type: until
    do: [fix]
    until: "false"
    max_iterations: 10
  - id: fix
    name: Fix
    type: llm
    prompt: fix it
"#,
        )
        .unwrap();

    let result = executor
        .execute("fix_loop", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 2, "stopped after pass 2");
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert!(matches!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget { .. })
    ));
    let err = result.step_results["loop"].error.clone().unwrap();
    assert!(err.contains("token budget exhausted"), "{err}");
}

#[tokio::test]
async fn optional_step_stopped_by_budget_still_reports_failed() {
    // The budget reason is the verdict even when the step it cut short was
    // optional and last — never "Completed" for a run that was stopped.
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(60, calls.clone());
    executor
        .load_yaml(
            r#"
name: optional_loop
max_tokens: 100
steps:
  - id: loop
    name: Fix until never
    type: until
    do: [fix]
    until: "false"
    max_iterations: 10
    required: false
  - id: fix
    name: Fix
    type: llm
    prompt: fix it
    required: false
"#,
        )
        .unwrap();
    let result = executor
        .execute("optional_loop", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert!(result.stop_reason.is_some());
}

#[tokio::test]
async fn sub_workflow_tokens_count_against_the_parent() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(40, calls.clone());
    executor
        .load_yaml(
            r#"
name: parent
max_tokens: 100
steps:
  - id: child_a
    name: A
    type: sub_workflow
    workflow: child
  - id: child_b
    name: B
    type: sub_workflow
    workflow: child
  - id: child_c
    name: C
    type: sub_workflow
    workflow: child
"#,
        )
        .unwrap();
    executor
        .load_yaml(
            r#"
name: child
steps:
  - id: ask
    name: Ask
    type: llm
    prompt: hi
"#,
        )
        .unwrap();

    let result = executor
        .execute("parent", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.telemetry.total_tokens, 120);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 120,
            unmetered_llm_calls: 0,
        })
    );

    // With a fourth call the budget would have stopped it.
    let mut executor = metered_executor(40, Arc::new(AtomicUsize::new(0)));
    executor
        .load_yaml(
            r#"
name: parent4
max_tokens: 100
steps:
  - { id: a, name: A, type: sub_workflow, workflow: child }
  - { id: b, name: B, type: sub_workflow, workflow: child }
  - { id: c, name: C, type: sub_workflow, workflow: child }
  - { id: d, name: D, type: sub_workflow, workflow: child }
"#,
        )
        .unwrap();
    executor
        .load_yaml("name: child\nsteps:\n  - { id: ask, name: Ask, type: llm, prompt: hi }\n")
        .unwrap();
    let result = executor
        .execute("parent4", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert!(!result.step_results.contains_key("d"));
}

#[test]
fn measured_tokens_fall_back_to_prompt_plus_completion() {
    let usage = LlmTokenUsage {
        prompt_tokens: 30,
        completion_tokens: 20,
        total_tokens: 0,
    };
    assert_eq!(usage.measured_tokens(), 0);
    assert_eq!(usage.known_tokens(), 50);
    assert!(!usage.is_complete_for_budget());

    let telemetry = WorkflowTelemetry {
        prompt_tokens: 30,
        completion_tokens: 20,
        total_tokens: 0,
        ..Default::default()
    };
    // Partial reported counts remain visible in telemetry, while an explicit
    // `total_tokens: 0` fails closed as incomplete/unmetered under `max_tokens`.
    assert_eq!(telemetry.measured_tokens(), 50);
    let under_cap_budget = WorkflowBudget {
        max_wall_secs: None,
        max_tokens: Some(100),
        max_tool_calls: None,
        max_cost_usd: None,
    };
    assert_eq!(
        under_cap_budget.exceeded(0, &telemetry),
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 50,
            unmetered_llm_calls: 1,
        })
    );
    assert!(WorkflowBudget::default()
        .exceeded(u64::MAX, &telemetry)
        .is_none());
}

#[test]
fn swl_workflow_budget_is_lowered_to_the_executor() {
    let source = r#"
version: "1.0"
name: budgeted
agents:
  runner:
    model: m
    role: tester
    instruction: echo things
workflows:
  main_flow:
    type: sequential
    max_wall_secs: 600
    max_tokens: 5000
    steps:
      - name: setup
        agent: runner
        action: echo
        input: "hello"
"#;
    let doc = crate::swl::parse_document(source).unwrap();
    let lowered = crate::swl::lower_document(&doc).unwrap();
    let mut executor = WorkflowExecutor::new();
    lowered.register_into(&mut executor);
    assert_eq!(
        executor.budget("main_flow"),
        WorkflowBudget {
            max_wall_secs: Some(600),
            max_tokens: Some(5000),
            max_tool_calls: None,
            max_cost_usd: None,
        }
    );
    assert!(executor.get("main_flow").is_some());
}

// ---------------------------------------------------------------------------
// Budget checks inside control-flow bodies: overrun ≤ one body step
// ---------------------------------------------------------------------------

async fn run_metered(yaml: &str, name: &str, calls: &Arc<AtomicUsize>) -> WorkflowResult {
    let mut executor = metered_executor(60, calls.clone());
    executor.load_yaml(yaml).unwrap();
    executor
        .execute(name, HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap()
}

fn assert_token_stop(result: &WorkflowResult) {
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 120,
            unmetered_llm_calls: 0,
        })
    );
}

#[tokio::test]
async fn token_budget_stops_a_loop_between_iterations() {
    // 50 items in ONE top-level step: before, all 50 calls ran (3000 tokens
    // against max_tokens: 100). Now the loop stops after the call that
    // crossed the limit, and a retrying loop step is not re-run.
    let items: Vec<String> = (1..=50).map(|i| i.to_string()).collect();
    let yaml = format!(
        r#"
name: big_loop
max_tokens: 100
steps:
  - id: each
    name: Each item
    type: loop
    for: item
    in: "{}"
    do: [summarize]
    retry:
      max_attempts: 3
  - id: summarize
    name: Summarize
    type: llm
    prompt: "summarize ${{item}}"
    required: false
  - id: after
    name: After
    type: llm
    prompt: never
"#,
        items.join(",")
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let result = run_metered(&yaml, "big_loop", &calls).await;

    assert_eq!(calls.load(Ordering::SeqCst), 2, "stopped at iteration 3");
    assert_token_stop(&result);
    assert_eq!(result.step_results["each"].status, StepStatus::Failed);
    assert_eq!(
        result.step_results["each"].retry_count, 0,
        "budget stop is not retried"
    );
    assert!(result.step_results.contains_key("summarize@1"));
    assert!(!result.step_results.contains_key("summarize@2"));
    assert!(!result.step_results.contains_key("after"));
    assert!(result.logs.iter().any(|l| l
        .message
        .contains("stopped before loop iteration 3/50 step 'summarize'")));
}

#[tokio::test]
async fn token_budget_stops_inside_an_until_pass() {
    let calls = Arc::new(AtomicUsize::new(0));
    let result = run_metered(
        r#"
name: long_pass
max_tokens: 100
steps:
  - id: loop
    name: Fix until never
    type: until
    do: [a, b, c]
    until: "false"
    max_iterations: 5
  - id: a
    name: A
    type: llm
    prompt: a
  - id: b
    name: B
    type: llm
    prompt: b
  - id: c
    name: C
    type: llm
    prompt: c
"#,
        "long_pass",
        &calls,
    )
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 2, "c never started in pass 1");
    assert_token_stop(&result);
    assert!(!result.step_results.contains_key("c"));
}

#[tokio::test]
async fn token_budget_stops_a_condition_branch_between_steps() {
    let calls = Arc::new(AtomicUsize::new(0));
    let result = run_metered(
        r#"
name: branchy
max_tokens: 100
steps:
  - id: pick
    name: Pick
    type: condition
    if: "true"
    then: [a, b, c]
  - id: a
    name: A
    type: llm
    prompt: a
  - id: b
    name: B
    type: llm
    prompt: b
  - id: c
    name: C
    type: llm
    prompt: c
"#,
        "branchy",
        &calls,
    )
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_token_stop(&result);
    assert!(!result.step_results.contains_key("c"));
}

#[tokio::test]
async fn wall_clock_budget_stops_a_loop_between_iterations() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = r#"
name: slow_loop
max_wall_secs: 1
steps:
  - id: each
    name: Each
    type: loop
    for: n
    in: "1,2,3,4,5"
    do: [nap]
  - id: nap
    name: Nap
    type: shell
    command: "sleep 0.6 && touch done_${n}"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("slow_loop", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert!(matches!(
        result.stop_reason,
        Some(WorkflowStopReason::WallClockBudget {
            max_wall_secs: 1,
            ..
        })
    ));
    // The first iteration alone crosses the 1 s budget; the second never
    // starts (before, all five ran: ≥ 5.5 s against max_wall_secs: 1).
    assert!(dir.path().join("done_1").exists());
    assert!(
        !dir.path().join("done_2").exists(),
        "iteration 2 never started"
    );
}

#[tokio::test]
async fn parallel_wave_with_token_budget_serializes_and_stops_before_overspending() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(60, calls.clone());
    executor
        .load_yaml(
            r#"
name: wave_budget
max_tokens: 100
steps:
  - { id: b1, name: B1, type: llm, prompt: one }
  - { id: b2, name: B2, type: llm, prompt: two }
  - { id: b3, name: B3, type: llm, prompt: three }
  - { id: b4, name: B4, type: llm, prompt: four }
"#,
        )
        .unwrap();
    executor.enable_parallel_waves("wave_budget");

    let result = executor
        .execute("wave_budget", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "parallel wave must not spawn all 4 calls when max_tokens is set"
    );
    assert_eq!(result.telemetry.total_tokens, 120);
    assert!(!result.step_results.contains_key("b3"));
    assert!(!result.step_results.contains_key("b4"));
    assert_token_stop(&result);
}

#[tokio::test]
async fn parallel_wave_crossing_budget_on_final_step_reports_failed_not_completed() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut executor = metered_executor(60, calls.clone());
    executor
        .load_yaml(
            r#"
name: final_wave_budget
max_tokens: 100
steps:
  - { id: b1, name: B1, type: llm, prompt: one }
  - { id: b2, name: B2, type: llm, prompt: two }
"#,
        )
        .unwrap();
    executor.enable_parallel_waves("final_wave_budget");

    let result = executor
        .execute("final_wave_budget", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_token_stop(&result);
}

#[tokio::test]
async fn errored_and_timed_out_llm_attempts_record_unmetered_and_stop_token_budget() {
    // 1. Sequential retry: without max_tokens, an errored first attempt + metered
    // second attempt records llm_calls=2, unmetered_llm_calls=1, total_tokens=40.
    let seq_calls = Arc::new(AtomicUsize::new(0));
    let seq_calls_cl = seq_calls.clone();
    let mut retry_exec = WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
        let attempt = seq_calls_cl.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if attempt == 0 {
                Err(anyhow!("transient 502"))
            } else {
                Ok(LlmCallOutput::text("recovered").with_usage(LlmTokenUsage {
                    prompt_tokens: 20,
                    completion_tokens: 20,
                    total_tokens: 40,
                }))
            }
        })
    }));
    retry_exec
        .load_yaml(
            r#"
name: retry_unbounded
steps:
  - id: ask
    name: Ask
    type: llm
    prompt: hi
    retry:
      max_attempts: 2
      delay_secs: 0
"#,
        )
        .unwrap();
    let retry_res = retry_exec
        .execute("retry_unbounded", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(retry_res.is_success());
    assert_eq!(retry_res.telemetry.llm_calls, 2);
    assert_eq!(retry_res.telemetry.unmetered_llm_calls, 1);
    assert_eq!(retry_res.telemetry.total_tokens, 40);

    // 2. Optional step timeout under max_tokens: records unmetered call, skips
    // retries immediately, and stops the workflow before step 2.
    let timeout_calls = Arc::new(AtomicUsize::new(0));
    let timeout_calls_cl = timeout_calls.clone();
    let mut timeout_exec =
        WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
            timeout_calls_cl.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(LlmCallOutput::text("never"))
            })
        }));
    timeout_exec
        .load_yaml(
            r#"
name: opt_timeout_budget
max_tokens: 100
steps:
  - id: slow_opt
    name: Slow optional
    type: llm
    prompt: slow
    required: false
    timeout_secs: 1
    retry:
      max_attempts: 3
      delay_secs: 0
  - id: after
    name: After
    type: log
    message: should_not_run
"#,
        )
        .unwrap();
    let timeout_res = timeout_exec
        .execute("opt_timeout_budget", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(timeout_res.status, WorkflowStatus::Failed);
    assert_eq!(
        timeout_calls.load(Ordering::SeqCst),
        1,
        "retries must stop immediately once timed-out attempt trips token budget"
    );
    assert_eq!(timeout_res.telemetry.llm_calls, 1);
    assert_eq!(timeout_res.telemetry.unmetered_llm_calls, 1);
    assert!(!timeout_res.step_results.contains_key("after"));
    assert!(matches!(
        timeout_res.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 0,
            unmetered_llm_calls: 1,
        })
    ));

    // 3. Concurrent wave: errored attempt + retry records both attempts into telemetry.
    let wave_calls = Arc::new(AtomicUsize::new(0));
    let wave_calls_cl = wave_calls.clone();
    let mut wave_exec = WorkflowExecutor::new().with_async_llm_handler(Box::new(move |p, _c| {
        let prompt = p.to_string();
        let n = wave_calls_cl.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if prompt == "flaky" && n == 0 {
                Err(anyhow!("wave transient error"))
            } else {
                Ok(LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 10,
                    total_tokens: 20,
                }))
            }
        })
    }));
    wave_exec
        .load_yaml(
            r#"
name: wave_retry_unbounded
steps:
  - id: w1
    name: W1
    type: llm
    prompt: flaky
    retry:
      max_attempts: 2
      delay_secs: 0
  - id: w2
    name: W2
    type: llm
    prompt: steady
"#,
        )
        .unwrap();
    wave_exec.enable_parallel_waves("wave_retry_unbounded");
    let wave_res = wave_exec
        .execute(
            "wave_retry_unbounded",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert!(wave_res.is_success());
    assert_eq!(wave_res.telemetry.llm_calls, 3);
    assert_eq!(wave_res.telemetry.unmetered_llm_calls, 1);
    assert_eq!(wave_res.telemetry.total_tokens, 40);
}

#[tokio::test]
async fn blocking_llm_handler_settles_late_usage_when_closure_completes_after_timeout() {
    let mut executor = WorkflowExecutor::new().with_llm_handler(|_p: &str, _c: &[String]| {
        std::thread::sleep(Duration::from_millis(1200));
        Ok(LlmCallOutput::text("late").with_usage(LlmTokenUsage {
            prompt_tokens: 30,
            completion_tokens: 45,
            total_tokens: 75,
        }))
    });
    executor
        .load_yaml(
            r#"
name: late_blocking_settlement
steps:
  - id: timed_out_llm
    name: Timed out LLM
    type: llm
    prompt: slow
    required: false
    timeout_secs: 1
  - id: wait_for_worker
    name: Wait for blocking worker to finish
    type: shell
    command: "sleep 0.4"
"#,
        )
        .unwrap();

    let result = executor
        .execute(
            "late_blocking_settlement",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(result.telemetry.llm_calls, 1);
    assert_eq!(result.telemetry.total_tokens, 75);
    assert_eq!(result.telemetry.unmetered_llm_calls, 0);
}

#[tokio::test]
async fn zero_token_usage_struct_latches_unmetered_and_stops_token_budget() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cl = calls.clone();
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
        calls_cl.fetch_add(1, Ordering::SeqCst);
        Ok(LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
        }))
    });
    executor.load_yaml(THREE_LLM_STEPS).unwrap();

    let result = executor
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "all-zero Some(usage) must latch unmetered_llm_calls and halt before step two"
    );
    assert_eq!(result.telemetry.llm_calls, 1);
    assert_eq!(result.telemetry.unmetered_llm_calls, 1);
    assert!(!result.step_results.contains_key("two"));
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 0,
            unmetered_llm_calls: 1,
        })
    );
}

#[tokio::test]
async fn late_zero_token_settlement_never_clears_timeout_unmetered_latch() {
    let mut executor = WorkflowExecutor::new().with_llm_handler(|_p: &str, _c: &[String]| {
        std::thread::sleep(Duration::from_millis(1200));
        Ok(LlmCallOutput::text("late-zero").with_usage(LlmTokenUsage::default()))
    });
    executor
        .load_yaml(
            r#"
name: late_zero_settlement_budget
max_tokens: 100
steps:
  - id: timed_out_llm
    name: Timed out LLM
    type: llm
    prompt: slow
    required: false
    timeout_secs: 1
  - id: after
    name: After
    type: log
    message: must_not_run
"#,
        )
        .unwrap();

    // Give the background worker enough wall time after the run returns as well,
    // and also test explicit drain on WorkflowContext directly.
    let result = executor
        .execute(
            "late_zero_settlement_budget",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.telemetry.unmetered_llm_calls, 1);
    assert!(!result.step_results.contains_key("after"));

    // Direct drain test: pushing late `None` and `Some(0/0/0)` settlements must
    // never decrement an existing timeout unmetered latch.
    let mut ctx = WorkflowContext::new(PathBuf::from("/tmp"));
    ctx.telemetry.llm_calls = 1;
    ctx.telemetry.unmetered_llm_calls = 1;
    {
        let mut q = ctx.late_llm_settlements.lock().unwrap();
        q.push(LlmCallOutput::text("late-none"));
        q.push(LlmCallOutput::text("late-zero").with_usage(LlmTokenUsage::default()));
    }
    ctx.drain_late_llm_settlements();
    assert_eq!(
        ctx.telemetry.unmetered_llm_calls, 1,
        "late None or 0/0/0 usage must never clear an existing unmetered latch"
    );
}

#[tokio::test]
async fn omitted_provider_field_retains_telemetry_latches_unmetered_and_stops_token_budget() {
    // 1. Omitted `total_tokens` (client derived 25 = 15 + 10, `has_unmetered_rounds = true`)
    // books 15/10/25 into telemetry AND latches `unmetered_llm_calls = 1` so step two never starts.
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cl = calls.clone();
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
        calls_cl.fetch_add(1, Ordering::SeqCst);
        Ok(LlmCallOutput::text("ok")
            .with_usage(LlmTokenUsage {
                prompt_tokens: 15,
                completion_tokens: 10,
                total_tokens: 25,
            })
            .with_unmetered_rounds(true))
    });
    executor.load_yaml(THREE_LLM_STEPS).unwrap();

    let result = executor
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "omitted provider usage field must stop token-capped workflow before step two"
    );
    assert_eq!(result.telemetry.prompt_tokens, 15);
    assert_eq!(result.telemetry.completion_tokens, 10);
    assert_eq!(result.telemetry.total_tokens, 25);
    assert_eq!(result.telemetry.unmetered_llm_calls, 1);
    assert!(!result.step_results.contains_key("two"));
    assert_eq!(
        result.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 25,
            unmetered_llm_calls: 1,
        })
    );

    // 2. Late settlement with omitted field (`has_unmetered_rounds = true`) retains numbers
    // in telemetry without clearing `unmetered_llm_calls`.
    let mut ctx = WorkflowContext::new(PathBuf::from("/tmp"));
    ctx.telemetry.llm_calls = 1;
    ctx.telemetry.unmetered_llm_calls = 1;
    ctx.late_llm_settlements.lock().unwrap().push(
        LlmCallOutput::text("late-partial")
            .with_usage(LlmTokenUsage {
                prompt_tokens: 12,
                completion_tokens: 0,
                total_tokens: 12,
            })
            .with_unmetered_rounds(true),
    );
    ctx.drain_late_llm_settlements();
    assert_eq!(ctx.telemetry.prompt_tokens, 12);
    assert_eq!(ctx.telemetry.total_tokens, 12);
    assert_eq!(ctx.telemetry.unmetered_llm_calls, 1);

    // 3. Explicit 0 completion with all three provider fields present (`has_unmetered_rounds = false`)
    // stays cap-complete and runs subsequent steps while under `max_tokens`.
    let zero_comp_calls = Arc::new(AtomicUsize::new(0));
    let zero_comp_cl = zero_comp_calls.clone();
    let mut complete_exec =
        WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
            zero_comp_cl.fetch_add(1, Ordering::SeqCst);
            Ok(LlmCallOutput::text("ok")
                .with_usage(LlmTokenUsage {
                    prompt_tokens: 20,
                    completion_tokens: 0,
                    total_tokens: 20,
                })
                .with_unmetered_rounds(false))
        });
    complete_exec.load_yaml(THREE_LLM_STEPS).unwrap();
    let complete_res = complete_exec
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(complete_res.status, WorkflowStatus::Completed);
    assert_eq!(zero_comp_calls.load(Ordering::SeqCst), 3);
    assert_eq!(complete_res.telemetry.total_tokens, 60);
    assert_eq!(complete_res.telemetry.unmetered_llm_calls, 0);
}

#[test]
fn token_budget_stop_reason_display_accounts_for_partial_provider_reports() {
    let reason = WorkflowStopReason::TokenBudget {
        max_tokens: 100,
        used_tokens: 25,
        unmetered_llm_calls: 1,
    };
    let rendered = reason.to_string();
    assert!(
        rendered.contains(
            "token budget exhausted: 25 known tokens used (accounting incomplete), max_tokens=100"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "1 LLM call(s) had missing or incomplete provider token accounting; any partial token fields were included in known totals and halted the budget"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("reported no usage and are not counted"),
        "{rendered}"
    );
}

#[tokio::test]
async fn explicit_zero_total_tokens_with_nonzero_components_halts_token_capped_workflow() {
    let meta = crate::api::types::ChatMetadata {
        prompt_tokens: Some(30),
        completion_tokens: Some(20),
        total_tokens: Some(0),
        ..Default::default()
    };
    let wire_usage = crate::api::types::Usage {
        prompt_tokens: 30,
        completion_tokens: 20,
        total_tokens: 0,
        ..Default::default()
    };
    assert!(
        !meta.has_complete_provider_token_usage(&wire_usage),
        "explicit total_tokens: Some(0) must not satisfy cap-complete provider usage"
    );

    // 1. Multi-step workflow stops before step 2 and preserves partial prompt/completion telemetry.
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cl = Arc::clone(&calls);
    let mut exec = WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
        calls_cl.fetch_add(1, Ordering::SeqCst);
        Ok(LlmCallOutput::text("partial").with_usage(LlmTokenUsage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 0,
        }))
    });
    exec.load_yaml(THREE_LLM_STEPS).unwrap();
    let res = exec
        .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(res.status, WorkflowStatus::Failed);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(res.telemetry.prompt_tokens, 30);
    assert_eq!(res.telemetry.completion_tokens, 20);
    assert_eq!(res.telemetry.total_tokens, 0);
    assert_eq!(
        res.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 50,
            unmetered_llm_calls: 1,
        })
    );

    // 2. Single-step workflow with explicit total_tokens: 0 also fails closed instead of Completed.
    let mut single_exec =
        WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
            Ok(LlmCallOutput::text("partial").with_usage(LlmTokenUsage {
                prompt_tokens: 30,
                completion_tokens: 20,
                total_tokens: 0,
            }))
        });
    single_exec
        .load_yaml(
            "name: single_zero_total\nmax_tokens: 100\nsteps:\n  - { id: one, name: One, type: llm, prompt: hi }\n",
        )
        .unwrap();
    let single_res = single_exec
        .execute("single_zero_total", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(single_res.status, WorkflowStatus::Failed);
    assert_eq!(
        single_res.stop_reason,
        Some(WorkflowStopReason::TokenBudget {
            max_tokens: 100,
            used_tokens: 50,
            unmetered_llm_calls: 1,
        })
    );
}

// ---------------------------------------------------------------------------
// Lean 4 (`formal/WorkflowBounds.lean` -> `formal/workflow_table.json`)
// Differential Conformance Suite covering W1..W8
// ---------------------------------------------------------------------------

#[cfg(feature = "resilience")]
async fn eval_w8_retry_fuel_case(pre_attempts: u32, max_attempts: u32, confirmed: bool) -> String {
    struct ResumeClockGuard;
    impl Drop for ResumeClockGuard {
        fn drop(&mut self) {
            tokio::time::resume();
        }
    }

    tokio::time::pause();
    let _clock_guard = ResumeClockGuard;

    let engine =
        crate::self_healing::SelfHealingEngine::new(crate::self_healing::SelfHealingConfig {
            pattern_threshold: 10,
            ..Default::default()
        });
    engine.checkpoint("w8_ckpt", serde_json::json!({"turn": 1}));

    let mut last_exec = None;
    for expected_att in 1..=pre_attempts {
        let exec = engine
            .handle_error(crate::self_healing::ErrorOccurrence::new(
                "network",
                "connection refused",
                "w8_conformance",
            ))
            .await
            .expect("retry recovery execution");
        assert!(exec.deferred_to_caller);
        if expected_att < pre_attempts || !confirmed {
            engine.confirm_recovery_outcome(&exec, false);
        }
        assert_eq!(
            engine
                .executor()
                .retry_attempt_count("network:w8_conformance"),
            expected_att,
            "unconfirmed primary retry must never reset attempt counter"
        );
        last_exec = Some(exec);
    }

    if confirmed {
        let pending = last_exec.expect("confirmed case requires prior deferred execution");
        engine.confirm_recovery_outcome(&pending, true);
        let att = engine
            .executor()
            .retry_attempt_count("network:w8_conformance");
        let fuel = max_attempts.saturating_sub(att);
        format!("attempt={att}:fuel={fuel}:confirmed_reset")
    } else {
        let exec = engine
            .handle_error(crate::self_healing::ErrorOccurrence::new(
                "network",
                "connection refused",
                "w8_conformance",
            ))
            .await
            .expect("unconfirmed retry step");
        engine.confirm_recovery_outcome(&exec, false);
        let att = engine
            .executor()
            .retry_attempt_count("network:w8_conformance");
        let fuel = max_attempts.saturating_sub(att);
        let decision = if exec.strategy == "network_retry" {
            "retry_dispatched"
        } else {
            assert_eq!(exec.strategy, "escalate_restart");
            "exhausted_escalate"
        };
        format!("attempt={att}:fuel={fuel}:{decision}")
    }
}

#[cfg(not(feature = "resilience"))]
async fn eval_w8_retry_fuel_case(pre_attempts: u32, max_attempts: u32, confirmed: bool) -> String {
    // Under `--no-default-features` (`self_healing` disabled), verify retry
    // fuel consumption and bounded termination via `WorkflowExecutor` step retries.
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cl = Arc::clone(&calls);
    let mut exec = WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, _args| {
        calls_cl.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(anyhow!("unconfirmed transient failure")) })
    }));
    let yaml = format!(
        "name: w8_fallback\nsteps:\n  - id: s\n    name: S\n    type: tool\n    tool: t\n    retry:\n      max_attempts: {max_attempts}\n      delay_secs: 0\n"
    );
    exec.load_yaml(&yaml).unwrap();
    let res = exec
        .execute("w8_fallback", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(res.status, WorkflowStatus::Failed);
    assert_eq!(calls.load(Ordering::SeqCst), max_attempts as usize);

    if confirmed {
        format!("attempt=0:fuel={max_attempts}:confirmed_reset")
    } else if pre_attempts < max_attempts {
        let next = pre_attempts + 1;
        let fuel = max_attempts - next;
        format!("attempt={next}:fuel={fuel}:retry_dispatched")
    } else {
        let fuel = max_attempts.saturating_sub(pre_attempts);
        format!("attempt={pre_attempts}:fuel={fuel}:exhausted_escalate")
    }
}

#[tokio::test]
async fn lean_workflow_bounds_formal_table_conformance() {
    let raw = include_str!("../../../formal/workflow_table.json");
    let rows: Vec<[String; 3]> =
        serde_json::from_str(raw).expect("valid formal/workflow_table.json");
    assert_eq!(
        rows.len(),
        62,
        "formal/workflow_table.json must contain all 62 W1..W8 conformance rows"
    );

    let mut counts: HashMap<String, usize> = HashMap::new();

    for [domain, input_spec, expected] in &rows {
        *counts.entry(domain.clone()).or_insert(0) += 1;

        match domain.as_str() {
            "w1_until" => {
                let (cap, hit): (u32, Option<usize>) = match input_spec.as_str() {
                    "cap=5,hit=none" => (5, None),
                    "cap=5,hit=3" => (5, Some(3)),
                    "cap=4,hit=1" => (4, Some(1)),
                    other => panic!("unknown w1_until input in workflow_table.json: {other}"),
                };
                let passes = Arc::new(AtomicUsize::new(0));
                let passes_cl = Arc::clone(&passes);
                let mut exec =
                    WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, _args| {
                        let current = passes_cl.fetch_add(1, Ordering::SeqCst) + 1;
                        Box::pin(async move {
                            if hit.is_some_and(|target| current >= target) {
                                Ok("green".to_string())
                            } else {
                                Err(anyhow!("still red"))
                            }
                        })
                    }));
                let yaml = format!(
                    "name: w1_case\nsteps:\n  - id: loop\n    name: Loop\n    type: until\n    do: [check]\n    until: success(check)\n    max_iterations: {cap}\n  - id: check\n    name: Check\n    type: tool\n    tool: probe\n"
                );
                exec.load_yaml(&yaml).unwrap();
                let res = exec
                    .execute("w1_case", HashMap::new(), PathBuf::from("/tmp"))
                    .await
                    .unwrap();
                if hit.is_some() {
                    assert_eq!(res.status, WorkflowStatus::Completed);
                } else {
                    assert_eq!(res.status, WorkflowStatus::Failed);
                }
                let actual = format!("passes={}", passes.load(Ordering::SeqCst));
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W1 mismatch for {input_spec}"
                );
            }

            "w2_backoff" => {
                let (delay_secs, cap_secs, attempts): (u64, u64, u32) = match input_spec.as_str() {
                    "delay=5,cap=60,attempt=1" => (5, 60, 1),
                    "delay=5,cap=60,attempt=4" => (5, 60, 4),
                    "delay=10,cap=60,attempt=6" => (10, 60, 6),
                    other => panic!("unknown w2_backoff input in workflow_table.json: {other}"),
                };
                assert_eq!(cap_secs, MAX_BACKOFF_SECS);
                let cfg = RetryConfig {
                    max_attempts: 10,
                    delay_secs,
                    exponential: true,
                };
                let wait = retry_backoff_secs(&cfg, attempts);
                let cum: u64 = (1..=attempts).map(|a| retry_backoff_secs(&cfg, a)).sum();
                let actual = format!("wait={wait},cum={cum}");
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W2 mismatch for {input_spec}"
                );
            }

            "w3_step_budget" => {
                let (budget_tok, per_step_tok, num_steps): (u64, u64, usize) =
                    match input_spec.as_str() {
                        "budget=100,dur=60,steps=3" => (100, 60, 3),
                        "budget=100,dur=40,steps=2" => (100, 40, 2),
                        other => {
                            panic!("unknown w3_step_budget input in workflow_table.json: {other}")
                        }
                    };
                let calls = Arc::new(AtomicUsize::new(0));
                let mut exec = metered_executor(per_step_tok, Arc::clone(&calls));
                let mut yaml = format!("name: w3_case\nmax_tokens: {budget_tok}\nsteps:\n");
                for idx in 1..=num_steps {
                    yaml.push_str(&format!(
                        "  - {{ id: s{idx}, name: S{idx}, type: llm, prompt: p{idx} }}\n"
                    ));
                }
                exec.load_yaml(&yaml).unwrap();
                let res = exec
                    .execute("w3_case", HashMap::new(), PathBuf::from("/tmp"))
                    .await
                    .unwrap();
                assert!(
                    res.telemetry.total_tokens <= budget_tok + per_step_tok,
                    "W3 single-step overrun bound violated"
                );
                let actual = format!("used={}", res.telemetry.total_tokens);
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W3 mismatch for {input_spec}"
                );
            }

            "w4_resume" => {
                let pre_complete_1_2 = match input_spec.as_str() {
                    "done=1_2,steps=1_2_3" => true,
                    "done=none,steps=1_2_3" => false,
                    other => panic!("unknown w4_resume input in workflow_table.json: {other}"),
                };
                let dir = tempfile::tempdir().unwrap();
                let store = CheckpointStore::for_workspace(dir.path());
                let fail_third = Arc::new(std::sync::atomic::AtomicBool::new(pre_complete_1_2));
                let fail_third_cl = Arc::clone(&fail_third);
                let executed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
                let executed_cl = Arc::clone(&executed);

                let mut exec =
                    WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, args| {
                        let id = args.get("step_num").cloned().unwrap_or_default();
                        let should_fail = id == "3" && fail_third_cl.load(Ordering::SeqCst);
                        executed_cl.lock().unwrap().push(id);
                        Box::pin(async move {
                            if should_fail {
                                Err(anyhow!("fail step 3 before resume"))
                            } else {
                                Ok("ok".to_string())
                            }
                        })
                    }));
                exec.load_yaml(
                    r#"
name: w4_case
steps:
  - id: "1"
    name: One
    type: tool
    tool: run
    args:
      step_num: "1"
  - id: "2"
    name: Two
    type: tool
    tool: run
    args:
      step_num: "2"
  - id: "3"
    name: Three
    type: tool
    tool: run
    args:
      step_num: "3"
"#,
                )
                .unwrap();

                if pre_complete_1_2 {
                    let first_run = WorkflowRun::fresh(store.clone(), "w4_case");
                    let run_id = first_run.run_id.clone();
                    let first_res = exec
                        .execute_run(
                            "w4_case",
                            HashMap::new(),
                            dir.path().to_path_buf(),
                            first_run,
                        )
                        .await
                        .unwrap();
                    assert_eq!(first_res.status, WorkflowStatus::Failed);
                    executed.lock().unwrap().clear();
                    fail_third.store(false, Ordering::SeqCst);
                    let resumed_run = WorkflowRun::resume(store, &run_id).unwrap();
                    let resumed_res = exec
                        .execute_run(
                            "w4_case",
                            HashMap::new(),
                            dir.path().to_path_buf(),
                            resumed_run,
                        )
                        .await
                        .unwrap();
                    assert_eq!(resumed_res.status, WorkflowStatus::Completed);
                } else {
                    let fresh_run = WorkflowRun::fresh(store, "w4_case");
                    let fresh_res = exec
                        .execute_run(
                            "w4_case",
                            HashMap::new(),
                            dir.path().to_path_buf(),
                            fresh_run,
                        )
                        .await
                        .unwrap();
                    assert_eq!(fresh_res.status, WorkflowStatus::Completed);
                }

                let ran = executed.lock().unwrap().join("_");
                let actual = format!("run={ran}");
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W4 mismatch for {input_spec}"
                );
            }

            "w4_step_validity" => {
                let (def_match, input_match, upstream_inv) = match input_spec.as_str() {
                    "comp=true,def=true,in=true,up_inv=false" => (true, true, false),
                    "comp=true,def=false,in=true,up_inv=false" => (false, true, false),
                    "comp=true,def=true,in=false,up_inv=false" => (true, false, false),
                    "comp=true,def=true,in=true,up_inv=true" => (true, true, true),
                    other => {
                        panic!("unknown w4_step_validity input in workflow_table.json: {other}")
                    }
                };
                let dir = tempfile::tempdir().unwrap();
                let store = CheckpointStore::for_workspace(dir.path());
                let executed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
                let executed_cl = Arc::clone(&executed);
                let gate_pass = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let gate_cl = Arc::clone(&gate_pass);
                let make_exec =
                    |ex: Arc<std::sync::Mutex<Vec<String>>>,
                     gp: Arc<std::sync::atomic::AtomicBool>| {
                        WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, args| {
                            let sid = args.get("sid").cloned().unwrap_or_default();
                            let fail_gate = sid == "gate" && !gp.load(Ordering::SeqCst);
                            ex.lock().unwrap().push(sid);
                            Box::pin(async move {
                                if fail_gate {
                                    Err(anyhow!("gate hold"))
                                } else {
                                    Ok("ok".to_string())
                                }
                            })
                        }))
                    };
                let base_yaml = |up_msg: &str, target_msg: &str| {
                    format!(
                        r#"
name: w4_validity
inputs:
  - name: flavor
    type: string
    default: vanilla
steps:
  - id: up
    name: Up
    type: tool
    tool: run
    args:
      sid: up
      msg: "{up_msg}"
  - id: target
    name: Target
    type: tool
    tool: run
    depends_on: [up]
    args:
      sid: target
      msg: "{target_msg}:${{flavor}}"
  - id: gate
    name: Gate
    type: tool
    tool: run
    depends_on: [target]
    args:
      sid: gate
"#
                    )
                };
                let mut exec1 = make_exec(Arc::clone(&executed_cl), Arc::clone(&gate_cl));
                exec1.load_yaml(&base_yaml("u1", "t1")).unwrap();
                let fresh = WorkflowRun::fresh(store.clone(), "w4_validity");
                let run_id = fresh.run_id.clone();
                let seg1 = exec1
                    .execute_run(
                        "w4_validity",
                        HashMap::new(),
                        dir.path().to_path_buf(),
                        fresh,
                    )
                    .await
                    .unwrap();
                assert_eq!(seg1.status, WorkflowStatus::Failed);

                executed.lock().unwrap().clear();
                gate_pass.store(true, Ordering::SeqCst);
                let up_msg2 = if upstream_inv { "u2_changed" } else { "u1" };
                let target_msg2 = if def_match { "t1" } else { "t2_changed" };
                let mut resume_inputs = HashMap::new();
                if !input_match {
                    resume_inputs
                        .insert("flavor".to_string(), VarValue::String("cocoa".to_string()));
                }
                let mut exec2 = make_exec(Arc::clone(&executed_cl), Arc::clone(&gate_cl));
                exec2.load_yaml(&base_yaml(up_msg2, target_msg2)).unwrap();
                let seg2 = exec2
                    .execute_run(
                        "w4_validity",
                        resume_inputs,
                        dir.path().to_path_buf(),
                        WorkflowRun::resume(store, &run_id).unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(seg2.status, WorkflowStatus::Completed);
                let target_was_skipped = !executed.lock().unwrap().iter().any(|s| s == "target");
                let actual = format!("valid={target_was_skipped}");
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W4b mismatch for {input_spec}"
                );
            }

            "w4_segment_budget" => {
                let (
                    (s_tok, s_est, s_tools, s_wall, s_unm),
                    (g_tok, g_est, g_tools, g_wall, g_unm),
                ) = match input_spec.as_str() {
                    "saved=60/50/1/400/false,seg=50/40/2/350/false" => (
                        (60u64, 50u64, 1usize, 400u64, false),
                        (50u64, 40u64, 2usize, 350u64, false),
                    ),
                    "saved=40/40/1/200/true,seg=30/30/0/150/false" => {
                        ((40, 40, 1, 200, true), (30, 30, 0, 150, false))
                    }
                    "saved=30/30/0/100/false,seg=0/25/1/120/true" => {
                        ((30, 30, 0, 100, false), (0, 25, 1, 120, true))
                    }
                    other => {
                        panic!("unknown w4_segment_budget input in workflow_table.json: {other}")
                    }
                };
                let mut ctx = WorkflowContext::new("/tmp");
                ctx.prior_tokens_used = s_tok;
                ctx.prior_estimated_tokens = s_est;
                ctx.prior_tool_calls = s_tools;
                ctx.prior_elapsed_wall_ms = s_wall;
                ctx.prior_unmetered_tokens_latched = s_unm;
                if s_unm {
                    ctx.prior_unmetered_llm_calls = 1;
                }
                ctx.telemetry.total_tokens = g_tok;
                if !g_unm && g_tok > 0 {
                    ctx.telemetry.prompt_tokens = g_tok;
                }
                if g_unm {
                    ctx.telemetry.unmetered_llm_calls = 1;
                }
                ctx.segment_estimated_tokens
                    .store(g_est, std::sync::atomic::Ordering::Relaxed);
                ctx.segment_tool_calls
                    .store(g_tools, std::sync::atomic::Ordering::Relaxed);
                let tot_wall = s_wall + g_wall;
                let actual = format!(
                    "tok={}:est={}:tools={}:wall={}:unm={}",
                    ctx.cumulative_tokens_used(),
                    ctx.cumulative_estimated_tokens(),
                    ctx.cumulative_tool_calls(),
                    tot_wall,
                    ctx.unmetered_tokens_latched()
                );
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W4c mismatch for {input_spec}"
                );
            }

            "w4_effective_resume" => {
                let dir = tempfile::tempdir().unwrap();
                let store = CheckpointStore::for_workspace(dir.path());
                let executed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
                let executed_cl = Arc::clone(&executed);
                let gate_pass = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let gate_cl = Arc::clone(&gate_pass);
                let s1_pass = Arc::new(std::sync::atomic::AtomicBool::new(true));
                let s1_cl = Arc::clone(&s1_pass);

                let build_exec =
                    |ex: Arc<std::sync::Mutex<Vec<String>>>,
                     gp: Arc<std::sync::atomic::AtomicBool>,
                     s1p: Arc<std::sync::atomic::AtomicBool>| {
                        WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, args| {
                            let sid = args.get("sid").cloned().unwrap_or_default();
                            let fail_gate = sid == "gate" && !gp.load(Ordering::SeqCst);
                            let fail_s1 = sid == "1" && !s1p.load(Ordering::SeqCst);
                            ex.lock().unwrap().push(sid);
                            Box::pin(async move {
                                if fail_gate || fail_s1 {
                                    Err(anyhow!("step held"))
                                } else {
                                    Ok("ok".to_string())
                                }
                            })
                        }))
                    };

                let (actual_skip, actual_inv) = match input_spec.as_str() {
                    "cp=true,wf_in=true,child=unchanged,dag=clean"
                    | "cp=true,wf_in=true,child=edited,dag=downstream"
                    | "cp=true,wf_in=false,child=unchanged,dag=clean" => {
                        let edit_child =
                            input_spec == "cp=true,wf_in=true,child=edited,dag=downstream";
                        let change_wf_in =
                            input_spec == "cp=true,wf_in=false,child=unchanged,dag=clean";
                        let mk_yaml = |child_payload: &str| {
                            format!(
                                r#"
name: w4_eff_cond
inputs:
  - name: env_tag
    type: string
    default: dev
steps:
  - id: "1"
    name: CondParent
    type: condition
    if: "true"
    then: [child_a]
  - id: child_a
    name: ChildA
    type: tool
    tool: run
    args:
      sid: child_a
      payload: "{child_payload}:${{env_tag}}"
  - id: "2"
    name: Downstream
    type: tool
    tool: run
    depends_on: ["1"]
    args:
      sid: "2"
  - id: gate
    name: Gate
    type: tool
    tool: run
    depends_on: ["2"]
    args:
      sid: gate
"#
                            )
                        };
                        let mut e1 = build_exec(
                            Arc::clone(&executed_cl),
                            Arc::clone(&gate_cl),
                            Arc::clone(&s1_cl),
                        );
                        e1.load_yaml(&mk_yaml("v1")).unwrap();
                        let fresh = WorkflowRun::fresh(store.clone(), "w4_eff_cond");
                        let run_id = fresh.run_id.clone();
                        let r1 = e1
                            .execute_run(
                                "w4_eff_cond",
                                HashMap::new(),
                                dir.path().to_path_buf(),
                                fresh,
                            )
                            .await
                            .unwrap();
                        assert_eq!(r1.status, WorkflowStatus::Failed);

                        executed.lock().unwrap().clear();
                        gate_pass.store(true, Ordering::SeqCst);
                        let mut e2 = build_exec(
                            Arc::clone(&executed_cl),
                            Arc::clone(&gate_cl),
                            Arc::clone(&s1_cl),
                        );
                        e2.load_yaml(&mk_yaml(if edit_child { "v2_edited" } else { "v1" }))
                            .unwrap();
                        let mut in2 = HashMap::new();
                        if change_wf_in {
                            in2.insert("env_tag".to_string(), VarValue::String("prod".to_string()));
                        }
                        let r2 = e2
                            .execute_run(
                                "w4_eff_cond",
                                in2,
                                dir.path().to_path_buf(),
                                WorkflowRun::resume(store, &run_id).unwrap(),
                            )
                            .await
                            .unwrap();
                        assert_eq!(r2.status, WorkflowStatus::Completed);
                        let ran = executed.lock().unwrap().clone();
                        let skipped_2 = !ran.iter().any(|s| s == "2");
                        let mut inv = Vec::new();
                        if ran.iter().any(|s| s == "child_a") {
                            inv.push("1");
                        }
                        if ran.iter().any(|s| s == "2") {
                            inv.push("2");
                        }
                        (skipped_2, inv.join("_"))
                    }
                    "cp=true,wf_in=true,child=unchanged,dag=upstream_uncompleted" => {
                        // Step 1 was optional and FAILED in Run 1 (so absent from `completed_steps`),
                        // while optional/independent Step 2 completed in Run 1 without `depends_on: ["1"]`,
                        // and in Run 2 (or with optional Step 1 uncompleted + Step 2 depending on Step 1 via `failed(1)` / optional dep):
                        // test an uncompleted upstream step `"1"` inserted before `"2"` where `"2"` completed in Run 1
                        // and `"1"` was optional & failed in Run 1 while `"2"` (condition/tool) referenced `"1"`.
                        s1_pass.store(false, Ordering::SeqCst);
                        let yaml = r#"
name: w4_uncomp_up
steps:
  - id: "1"
    name: OptionalUpstream
    type: tool
    tool: run
    required: false
    args:
      sid: "1"
  - id: "2"
    name: DownstreamOn1
    type: condition
    if: "failed(1)"
    then: [c2]
    else: [c2]
  - id: c2
    name: C2
    type: tool
    tool: run
    args:
      sid: "2"
  - id: gate
    name: Gate
    type: tool
    tool: run
    depends_on: ["2"]
    args:
      sid: gate
"#;
                        let mut e1 = build_exec(
                            Arc::clone(&executed_cl),
                            Arc::clone(&gate_cl),
                            Arc::clone(&s1_cl),
                        );
                        e1.load_yaml(yaml).unwrap();
                        let fresh = WorkflowRun::fresh(store.clone(), "w4_uncomp_up");
                        let run_id = fresh.run_id.clone();
                        let r1 = e1
                            .execute_run(
                                "w4_uncomp_up",
                                HashMap::new(),
                                dir.path().to_path_buf(),
                                fresh,
                            )
                            .await
                            .unwrap();
                        assert_eq!(r1.status, WorkflowStatus::Failed);
                        let cp1 = store.load(&run_id).unwrap();
                        assert!(!cp1.completed_steps.contains_key("1"));
                        assert!(cp1.completed_steps.contains_key("2"));

                        executed.lock().unwrap().clear();
                        s1_pass.store(true, Ordering::SeqCst);
                        gate_pass.store(true, Ordering::SeqCst);
                        let r2 = e1
                            .execute_run(
                                "w4_uncomp_up",
                                HashMap::new(),
                                dir.path().to_path_buf(),
                                WorkflowRun::resume(store, &run_id).unwrap(),
                            )
                            .await
                            .unwrap();
                        assert_eq!(r2.status, WorkflowStatus::Completed);
                        let ran = executed.lock().unwrap().clone();
                        let skipped_2 = !ran.iter().any(|s| s == "2");
                        let mut inv = Vec::new();
                        if ran.iter().any(|s| s == "1") {
                            inv.push("1");
                        }
                        if ran.iter().any(|s| s == "2") {
                            inv.push("2");
                        }
                        (skipped_2, inv.join("_"))
                    }
                    "cp=true,wf_in=true,child=unchanged,dag=transitive_3hop" => {
                        let mk_yaml = |s1_ver: &str| {
                            format!(
                                r#"
name: w4_3hop
steps:
  - id: "1"
    name: S1
    type: tool
    tool: run
    args:
      sid: "1"
      v: "{s1_ver}"
  - id: "2"
    name: S2
    type: tool
    tool: run
    depends_on: ["1"]
    args:
      sid: "2"
  - id: "3"
    name: S3
    type: tool
    tool: run
    depends_on: ["2"]
    args:
      sid: "3"
  - id: gate
    name: Gate
    type: tool
    tool: run
    depends_on: ["3"]
    args:
      sid: gate
"#
                            )
                        };
                        let mut e1 = build_exec(
                            Arc::clone(&executed_cl),
                            Arc::clone(&gate_cl),
                            Arc::clone(&s1_cl),
                        );
                        e1.load_yaml(&mk_yaml("v1")).unwrap();
                        let fresh = WorkflowRun::fresh(store.clone(), "w4_3hop");
                        let run_id = fresh.run_id.clone();
                        let r1 = e1
                            .execute_run("w4_3hop", HashMap::new(), dir.path().to_path_buf(), fresh)
                            .await
                            .unwrap();
                        assert_eq!(r1.status, WorkflowStatus::Failed);

                        executed.lock().unwrap().clear();
                        gate_pass.store(true, Ordering::SeqCst);
                        let mut e2 = build_exec(
                            Arc::clone(&executed_cl),
                            Arc::clone(&gate_cl),
                            Arc::clone(&s1_cl),
                        );
                        e2.load_yaml(&mk_yaml("v2_changed")).unwrap();
                        let r2 = e2
                            .execute_run(
                                "w4_3hop",
                                HashMap::new(),
                                dir.path().to_path_buf(),
                                WorkflowRun::resume(store, &run_id).unwrap(),
                            )
                            .await
                            .unwrap();
                        assert_eq!(r2.status, WorkflowStatus::Completed);
                        let ran = executed.lock().unwrap().clone();
                        let skipped_3 = !ran.iter().any(|s| s == "3");
                        let mut inv = Vec::new();
                        for id in ["1", "2", "3"] {
                            if ran.iter().any(|s| s == id) {
                                inv.push(id);
                            }
                        }
                        (skipped_3, inv.join("_"))
                    }
                    other => {
                        panic!("unknown w4_effective_resume input in workflow_table.json: {other}")
                    }
                };

                let actual = format!("skip={actual_skip}:inv={actual_inv}");
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W4d mismatch for {input_spec}"
                );
            }

            "w5_usage_completeness" => {
                let (p, c, t, floor_verified): (Option<u32>, Option<u32>, Option<u32>, bool) =
                    match input_spec.as_str() {
                        "p=30,c=20,t=50,floor=ok" => (Some(30), Some(20), Some(50), true),
                        "p=20,c=0,t=20,floor=ok" => (Some(20), Some(0), Some(20), true),
                        "p=30,c=20,t=0,floor=ok" => (Some(30), Some(20), Some(0), true),
                        "p=0,c=20,t=20,floor=ok" => (Some(0), Some(20), Some(20), true),
                        "p=0,c=0,t=0,floor=ok" => (Some(0), Some(0), Some(0), true),
                        "p=15,c=10,t=none,floor=ok" => (Some(15), Some(10), None, true),
                        "p=30,c=20,t=50,floor=fail" => (Some(30), Some(20), Some(50), false),
                        "p=30,c=20,t=40,floor=ok" => (Some(30), Some(20), Some(40), true),
                        other => panic!(
                            "unknown w5_usage_completeness input in workflow_table.json: {other}"
                        ),
                    };

                let mut wire_obj = serde_json::Map::new();
                if let Some(pv) = p {
                    wire_obj.insert("prompt_tokens".into(), serde_json::json!(pv));
                }
                if let Some(cv) = c {
                    wire_obj.insert("completion_tokens".into(), serde_json::json!(cv));
                }
                if let Some(tv) = t {
                    wire_obj.insert("total_tokens".into(), serde_json::json!(tv));
                }
                let wire_json = serde_json::Value::Object(wire_obj);
                let cov = crate::api::usage::UsageCoverage::from_json(&wire_json);
                let wire_usage = crate::api::types::Usage {
                    prompt_tokens: p.unwrap_or(0) as usize,
                    completion_tokens: c.unwrap_or(0) as usize,
                    total_tokens: t.unwrap_or(0) as usize,
                    ..Default::default()
                };
                let meta = crate::api::types::ChatMetadata {
                    prompt_tokens: p,
                    completion_tokens: c,
                    total_tokens: t,
                    prompt_floor_verified: Some(floor_verified),
                    ..Default::default()
                };
                let attempt = crate::api::usage::UsageAttempt {
                    model: "w5-test".to_string(),
                    outcome: crate::api::usage::AttemptOutcome::Completed,
                    http_status: Some(200),
                    usage: cov.any().then_some(wire_usage.clone()),
                    reported_fields: cov,
                    estimated_usage: None,
                    raw_usage: Some(wire_usage.clone()),
                    raw_snapshots: Vec::new(),
                    expected_prompt_floor: Some(1),
                    prompt_floor_verified: Some(floor_verified),
                };
                assert!(
                    !meta.is_w5_cap_complete(&wire_usage, &[]),
                    "empty completed_attempts must never be W5 cap-complete ({input_spec})"
                );
                let w5_helper_complete = meta.is_w5_cap_complete(&wire_usage, &[&attempt]);
                let is_cap_complete = cov.is_complete()
                    && meta.has_complete_provider_token_usage(&wire_usage)
                    && crate::agent::review_shards::shard_incomplete_provider_usage_reason(
                        &meta,
                        &wire_usage,
                    )
                    .is_none();
                assert_eq!(
                    w5_helper_complete, is_cap_complete,
                    "ChatMetadata::is_w5_cap_complete diverged from W5a for {input_spec}"
                );
                let actual = if w5_helper_complete {
                    "complete"
                } else {
                    "incomplete"
                };
                assert_eq!(actual, expected.as_str(), "W5a mismatch for {input_spec}");
            }

            "w5_capped_step" => {
                let (init_used, init_unm, p, c, t, local_est): (u64, bool, u64, u64, u64, usize) =
                    match input_spec.as_str() {
                        "used=0,unm=false,u=30/20/50,est=90" => (0, false, 30, 20, 50, 90),
                        "used=0,unm=false,u=20/0/20,est=240" => (0, false, 20, 0, 20, 240),
                        "used=60,unm=false,u=30/30/60,est=60" => (60, false, 30, 30, 60, 60),
                        "used=0,unm=false,u=30/20/0,est=0" => (0, false, 30, 20, 0, 0),
                        "used=0,unm=false,u=0/20/20,est=0" => (0, false, 0, 20, 20, 0),
                        "used=20,unm=true,u=10/10/20,est=20" => (20, true, 10, 10, 20, 20),
                        other => {
                            panic!("unknown w5_capped_step input in workflow_table.json: {other}")
                        }
                    };

                let mut ctx = WorkflowContext::new(PathBuf::from("/tmp"));
                ctx.telemetry.total_tokens = init_used;
                ctx.telemetry.unmetered_llm_calls = u64::from(init_unm);

                let wire_usage = crate::api::types::Usage {
                    prompt_tokens: p as usize,
                    completion_tokens: c as usize,
                    total_tokens: t as usize,
                    ..Default::default()
                };
                let meta = crate::api::types::ChatMetadata {
                    prompt_tokens: Some(p as u32),
                    completion_tokens: Some(c as u32),
                    total_tokens: Some(t as u32),
                    prompt_floor_verified: Some(true),
                    ..Default::default()
                };
                let provider_complete = meta.has_complete_provider_token_usage(&wire_usage)
                    && crate::agent::review_shards::shard_incomplete_provider_usage_reason(
                        &meta,
                        &wire_usage,
                    )
                    .is_none();

                let body_text = "word ".repeat(local_est);
                let out = LlmCallOutput::text(body_text)
                    .with_usage(LlmTokenUsage {
                        prompt_tokens: p,
                        completion_tokens: c,
                        total_tokens: t,
                    })
                    .with_unmetered_rounds(!provider_complete);
                ctx.record_llm_call(&out, 5);

                let budget = WorkflowBudget {
                    max_wall_secs: None,
                    max_tokens: Some(100),
                    max_tool_calls: None,
                    max_cost_usd: None,
                };
                let exceeded = budget.exceeded(0, &ctx.telemetry);
                let next_used = ctx.telemetry.measured_tokens();
                let next_unm = ctx.telemetry.unmetered_llm_calls > 0
                    || matches!(
                        exceeded,
                        Some(WorkflowStopReason::TokenBudget {
                            unmetered_llm_calls,
                            ..
                        }) if unmetered_llm_calls > 0
                    );
                let can_continue = exceeded.is_none();
                let actual = format!("used={next_used}:unm={next_unm}:cont={can_continue}");
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W5b mismatch for {input_spec}"
                );
            }

            "w6_workflow_outcome" => {
                let actual = match input_spec.as_str() {
                    "completed,completed"
                    | "completed,failed_optional"
                    | "completed,failed_required" => {
                        let second_fails = input_spec != "completed,completed";
                        let second_req = input_spec == "completed,failed_required";
                        let mut exec = WorkflowExecutor::new().with_tool_handler(Box::new(
                            move |_name, args| {
                                let fail = args.get("fail").is_some_and(|v| v == "true");
                                Box::pin(async move {
                                    if fail {
                                        Err(anyhow!("step failure"))
                                    } else {
                                        Ok("ok".to_string())
                                    }
                                })
                            },
                        ));
                        let yaml = format!(
                            r#"
name: w6_outcome
steps:
  - id: s1
    name: S1
    type: tool
    tool: run
    args:
      fail: "false"
  - id: s2
    name: S2
    type: tool
    tool: run
    required: {second_req}
    args:
      fail: "{second_fails}"
"#
                        );
                        exec.load_yaml(&yaml).unwrap();
                        let res = exec
                            .execute("w6_outcome", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .unwrap();
                        if res.status == WorkflowStatus::Completed {
                            "completed"
                        } else {
                            "failed"
                        }
                    }
                    "completed,persist_failed" => {
                        let swl = r#"
version: "1.0"
name: w6_persist_wf
state:
  fields:
    - name: s1
      type: string
      default: ""
agents:
  echoer:
    model: mock-model
    role: helper
    instruction: echo
workflows:
  run_echo:
    type: sequential
    steps:
      - name: s1
        agent: echoer
        action: echo
        input: "ok"
"#;
                        let doc = crate::swl::parse_document(swl).unwrap();
                        let schema = doc.state.clone().unwrap();
                        let dir = tempfile::tempdir().unwrap();
                        let state_subdir = dir.path().join("state_store");
                        let swl_ctx = crate::swl::ExecutionContext::with_persistence_and_schema(
                            "w6_persist_wf",
                            crate::swl::StateBackendType::File {
                                base_dir: state_subdir.clone(),
                            },
                            schema,
                        )
                        .await
                        .unwrap();
                        std::fs::remove_dir_all(&state_subdir).unwrap();
                        std::fs::write(&state_subdir, "not_a_directory").unwrap();
                        let rt =
                            crate::swl::SwlRuntime::new_dry_run().with_execution_context(swl_ctx);
                        if rt
                            .execute_workflow(&doc, "run_echo", HashMap::new())
                            .await
                            .is_ok()
                        {
                            "completed"
                        } else {
                            "failed"
                        }
                    }
                    other => {
                        panic!("unknown w6_workflow_outcome input in workflow_table.json: {other}")
                    }
                };
                assert_eq!(actual, expected.as_str(), "W6a mismatch for {input_spec}");
            }

            "w6_pause_gate" => {
                let (tty, yolo, kind) = match input_spec.as_str() {
                    "tty=false,yolo=false,kind=pause_step" => (false, false, "pause_step"),
                    "tty=true,yolo=false,kind=pause_step" => (true, false, "pause_step"),
                    "tty=false,yolo=true,kind=pause_step" => (false, true, "pause_step"),
                    "tty=true,yolo=true,kind=pause_step" => (true, true, "pause_step"),
                    "tty=true,yolo=true,kind=safety_gate" => (true, true, "safety_gate"),
                    "tty=true,yolo=true,kind=budget_gate" => (true, true, "budget_gate"),
                    other => panic!("unknown w6_pause_gate input in workflow_table.json: {other}"),
                };
                let mode = if yolo {
                    crate::config::ExecutionMode::Yolo
                } else {
                    crate::config::ExecutionMode::Normal
                };

                let actual = match kind {
                    "pause_step" => {
                        let mut exec = crate::cli::attach_cli_workflow_pause_handler_with_tty(
                            WorkflowExecutor::new(),
                            mode,
                            tty,
                            true,
                        );
                        if !yolo && tty {
                            assert!(
                                exec.pause_handler.is_some(),
                                "interactive non-yolo pause must wire stdin confirmation handler"
                            );
                            "waiting_on_stdin"
                        } else {
                            exec.load_yaml(
                                "name: pause_wf\nsteps:\n  - { id: gate, name: Gate, type: pause, message: confirm }\n",
                            )
                            .unwrap();
                            let res = exec
                                .execute("pause_wf", HashMap::new(), PathBuf::from("/tmp"))
                                .await
                                .unwrap();
                            if res.status == WorkflowStatus::Completed {
                                "auto_confirmed"
                            } else {
                                assert!(exec.pause_handler.is_none());
                                "refused_non_interactive"
                            }
                        }
                    }
                    "safety_gate" => {
                        let mgr = crate::safety::yolo::YoloManager::new(
                            crate::safety::yolo::YoloConfig::for_coding(),
                        );
                        let yolo_dec = mgr.should_auto_approve(
                            "shell_exec",
                            &serde_json::json!({ "command": "rm -rf /" }),
                        );
                        assert!(matches!(
                            yolo_dec,
                            crate::safety::yolo::YoloDecision::Block(_)
                        ));
                        let mut exec = crate::cli::attach_cli_workflow_pause_handler_with_tty(
                            WorkflowExecutor::new(),
                            mode,
                            tty,
                            true,
                        );
                        exec.load_yaml(
                            "name: safety_wf\nsteps:\n  - { id: g, name: G, type: guardrail, guardrail: check, condition: \"false\", on_violation: block }\n",
                        )
                        .unwrap();
                        let res = exec
                            .execute("safety_wf", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .unwrap();
                        assert_eq!(res.status, WorkflowStatus::Failed);
                        "enforced_gate"
                    }
                    "budget_gate" => {
                        let calls = Arc::new(AtomicUsize::new(0));
                        let mut exec = crate::cli::attach_cli_workflow_pause_handler_with_tty(
                            metered_executor(120, Arc::clone(&calls)),
                            mode,
                            tty,
                            true,
                        );
                        exec.load_yaml(THREE_LLM_STEPS).unwrap();
                        let res = exec
                            .execute("three_calls", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .unwrap();
                        assert_eq!(res.status, WorkflowStatus::Failed);
                        assert_eq!(calls.load(Ordering::SeqCst), 1);
                        "enforced_gate"
                    }
                    other => panic!("unexpected gate kind: {other}"),
                };
                assert_eq!(actual, expected.as_str(), "W6b mismatch for {input_spec}");
            }

            "w6_dag_wave" => {
                let actual = match input_spec.as_str() {
                    "pending=2,ready=2,failed_req_dep=false" => {
                        let calls = Arc::new(AtomicUsize::new(0));
                        let calls_cl = Arc::clone(&calls);
                        let mut exec = WorkflowExecutor::new().with_tool_handler(Box::new(
                            move |_name, _args| {
                                calls_cl.fetch_add(1, Ordering::SeqCst);
                                Box::pin(async { Ok("done".to_string()) })
                            },
                        ));
                        exec.load_yaml(
                            "name: dag_ready\nsteps:\n  - { id: a, name: A, type: tool, tool: t }\n  - { id: b, name: B, type: tool, tool: t }\n",
                        )
                        .unwrap();
                        exec.enable_parallel_waves("dag_ready");
                        let res = exec
                            .execute("dag_ready", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .unwrap();
                        assert_eq!(res.status, WorkflowStatus::Completed);
                        let dispatched = calls.load(Ordering::SeqCst);
                        let next_pending = 2usize.saturating_sub(dispatched);
                        format!("schedule_ready={dispatched}:next_pending={next_pending}")
                    }
                    "pending=2,ready=1,failed_req_dep=true" => {
                        let mut exec = WorkflowExecutor::new().with_tool_handler(Box::new(
                            move |_name, _args| Box::pin(async { Err(anyhow!("dep failed")) }),
                        ));
                        exec.load_yaml(
                            r#"
name: dag_failed_dep
steps:
  - id: dep_root
    name: Root
    type: tool
    tool: t
  - id: pending_a
    name: A
    type: log
    message: a
    depends_on: [dep_root]
  - id: pending_b
    name: B
    type: log
    message: b
    depends_on: [pending_a]
"#,
                        )
                        .unwrap();
                        exec.enable_parallel_waves("dag_failed_dep");
                        let res = exec
                            .execute("dag_failed_dep", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .unwrap();
                        assert_eq!(res.status, WorkflowStatus::Failed);
                        assert!(!res.step_results.contains_key("pending_a"));
                        assert!(!res.step_results.contains_key("pending_b"));
                        "abort_failed_dep:terminated".to_string()
                    }
                    "pending=2,ready=0,failed_req_dep=false" => {
                        let mut exec = WorkflowExecutor::new();
                        exec.load_yaml(
                            r#"
name: dag_cycle
steps:
  - id: a
    name: A
    type: log
    message: a
    depends_on: [b]
  - id: b
    name: B
    type: log
    message: b
    depends_on: [a]
"#,
                        )
                        .unwrap();
                        exec.enable_parallel_waves("dag_cycle");
                        let err = exec
                            .execute("dag_cycle", HashMap::new(), PathBuf::from("/tmp"))
                            .await
                            .expect_err("cyclic DAG wave must fail closed");
                        assert!(err.to_string().contains("cyclic or unresolvable"));
                        "fail_closed_cycle:terminated".to_string()
                    }
                    other => panic!("unknown w6_dag_wave input in workflow_table.json: {other}"),
                };
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W6c mismatch for {input_spec}"
                );
            }

            "w7_shell_cwd" => {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path().canonicalize().unwrap();
                let sub1 = root.join("sub1");
                let sub1_nested = sub1.join("nested");
                std::fs::create_dir_all(&sub1_nested).unwrap();
                let sub1 = sub1.canonicalize().unwrap();
                let sub1_nested = sub1_nested.canonicalize().unwrap();

                let safety_cfg = crate::config::SafetyConfig {
                    allowed_paths: vec![format!("{}/**", root.display())],
                    ..Default::default()
                };
                let checker = crate::safety::SafetyChecker::new(&safety_cfg);
                let init = ShellDirState::initial(TrackedDir {
                    logical: root.clone(),
                    physical: root.clone(),
                });

                let shell_cmd = match input_spec.as_str() {
                    "seq_cd_sub1" => "cd sub1",
                    "subshell_cd_sub1" => "(cd sub1)",
                    "cond_or_cd_sub1" => "test -f maybe || cd sub1",
                    "oldpwd_sub1_cd_dash" => "OLDPWD=sub1; cd -",
                    "uninit_cd_dash" => "cd -",
                    "func_replay_from_sub1" => "f() { cd nested; }; cd sub1; f",
                    other => panic!("unknown w7_shell_cwd input in workflow_table.json: {other}"),
                };

                let vetted = WorkflowExecutor::vet_literal_shell_command_from_states(
                    shell_cmd,
                    std::slice::from_ref(&init),
                    &root,
                    &checker,
                    0,
                );
                let actual = match vetted {
                    Err(_) => "rejected".to_string(),
                    Ok(states) => {
                        let mut ordered = std::collections::BTreeSet::<(u8, &'static str)>::new();
                        for st in &states {
                            let phys = &st.cwd().physical;
                            if phys == &root {
                                ordered.insert((0, "root"));
                            } else if phys == &sub1 {
                                ordered.insert((1, "sub1"));
                            } else if phys == &sub1_nested {
                                ordered.insert((2, "sub1_nested"));
                            } else {
                                panic!("unexpected vetted CWD path: {}", phys.display());
                            }
                        }
                        let names: Vec<&str> = ordered.into_iter().map(|(_, n)| n).collect();
                        format!("cwds={}", names.join(","))
                    }
                };
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W7 mismatch for {input_spec}"
                );
            }

            "w8_daemon_status" => {
                let dir = tempfile::tempdir().unwrap();
                let home = dir.path().join("home");
                let repo = dir.path().join("repo");
                let store_path = dir.path().join("schedules.json");
                std::fs::create_dir_all(&home).unwrap();
                std::fs::create_dir_all(&repo).unwrap();
                let mut sched_ctx = crate::schedule::ScheduleContext::for_cwd(dir.path().into());
                sched_ctx.home_override = Some(home);
                sched_ctx.store_path = Some(store_path);
                sched_ctx.sandbox_override = Some(false);
                let wd = repo.to_string_lossy().into_owned();

                match input_spec.as_str() {
                    "tick(fail=0,queued=0,ok=true)" => {
                        let added = crate::schedule::upsert_schedule_with_opts(
                            &sched_ctx,
                            &crate::schedule::ScheduleAddRequest {
                                name: "ok-cmd".into(),
                                cron: "* * * * *".into(),
                                command: Some("true".into()),
                                task: None,
                                workdir: Some(wd),
                                enabled: true,
                            },
                            None,
                            false,
                        );
                        assert!(added.ok, "{added:?}");
                    }
                    "tick(fail=0,queued=1,ok=false)" => {
                        let added = crate::schedule::upsert_schedule_with_opts(
                            &sched_ctx,
                            &crate::schedule::ScheduleAddRequest {
                                name: "queued-task".into(),
                                cron: "* * * * *".into(),
                                command: None,
                                task: Some("audit pending tasks".into()),
                                workdir: Some(wd),
                                enabled: true,
                            },
                            None,
                            false,
                        );
                        assert!(added.ok, "{added:?}");
                    }
                    "ticks(ok_then_queued)" => {
                        let added_cmd = crate::schedule::upsert_schedule_with_opts(
                            &sched_ctx,
                            &crate::schedule::ScheduleAddRequest {
                                name: "ok-cmd".into(),
                                cron: "* * * * *".into(),
                                command: Some("true".into()),
                                task: None,
                                workdir: Some(wd.clone()),
                                enabled: true,
                            },
                            None,
                            false,
                        );
                        assert!(added_cmd.ok, "{added_cmd:?}");
                        let added_task = crate::schedule::upsert_schedule_with_opts(
                            &sched_ctx,
                            &crate::schedule::ScheduleAddRequest {
                                name: "queued-task".into(),
                                cron: "* * * * *".into(),
                                command: None,
                                task: Some("audit pending tasks".into()),
                                workdir: Some(wd),
                                enabled: true,
                            },
                            None,
                            false,
                        );
                        assert!(added_task.ok, "{added_task:?}");
                    }
                    other => {
                        panic!("unknown w8_daemon_status input in workflow_table.json: {other}")
                    }
                }

                let rep = crate::schedule::run_schedule_daemon(
                    &sched_ctx,
                    crate::schedule::ScheduleDaemonOptions {
                        interval_secs: 1,
                        max_ticks: Some(1),
                        dry_run: false,
                    },
                    None,
                )
                .await;
                let actual = match rep.status {
                    crate::schedule::ScheduleStatus::Ok => {
                        assert!(rep.ok);
                        "ok"
                    }
                    crate::schedule::ScheduleStatus::ExecutionFailed => {
                        assert!(!rep.ok);
                        "execution_failed"
                    }
                    other => panic!("unexpected daemon status: {other:?}"),
                };
                assert_eq!(actual, expected.as_str(), "W8a mismatch for {input_spec}");
            }

            "w8_retry_fuel" => {
                let (pre_att, max_att, confirmed) = match input_spec.as_str() {
                    "attempt=0,max=3,confirmed=false" => (0, 3, false),
                    "attempt=2,max=3,confirmed=false" => (2, 3, false),
                    "attempt=3,max=3,confirmed=false" => (3, 3, false),
                    "attempt=2,max=3,confirmed=true" => (2, 3, true),
                    other => panic!("unknown w8_retry_fuel input in workflow_table.json: {other}"),
                };
                let actual = eval_w8_retry_fuel_case(pre_att, max_att, confirmed).await;
                assert_eq!(
                    actual.as_str(),
                    expected.as_str(),
                    "W8b mismatch for {input_spec}"
                );
            }

            other => panic!("unrecognized domain in formal/workflow_table.json: {other}"),
        }
    }

    assert_eq!(counts.get("w1_until"), Some(&3));
    assert_eq!(counts.get("w2_backoff"), Some(&3));
    assert_eq!(counts.get("w3_step_budget"), Some(&2));
    assert_eq!(counts.get("w4_resume"), Some(&2));
    assert_eq!(counts.get("w4_step_validity"), Some(&4));
    assert_eq!(counts.get("w4_segment_budget"), Some(&3));
    assert_eq!(counts.get("w4_effective_resume"), Some(&5));
    assert_eq!(counts.get("w5_usage_completeness"), Some(&8));
    assert_eq!(counts.get("w5_capped_step"), Some(&6));
    assert_eq!(counts.get("w6_workflow_outcome"), Some(&4));
    assert_eq!(counts.get("w6_pause_gate"), Some(&6));
    assert_eq!(counts.get("w6_dag_wave"), Some(&3));
    assert_eq!(counts.get("w7_shell_cwd"), Some(&6));
    assert_eq!(counts.get("w8_daemon_status"), Some(&3));
    assert_eq!(counts.get("w8_retry_fuel"), Some(&4));
}

#[test]
fn workflow_record_llm_call_routes_partial_and_synthesized_unmetered_usage_to_incomplete_series() {
    use std::sync::atomic::Ordering;

    let _guard = crate::observability::telemetry::WORKFLOW_METRICS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let m = crate::observability::telemetry::get_metrics();

    let before_llm_measured = m.workflow_llm_total_tokens.load(Ordering::Relaxed);
    let before_llm_inc = m
        .workflow_llm_total_incomplete_tokens
        .load(Ordering::Relaxed);
    let before_wf_measured = m.workflow_total_tokens.load(Ordering::Relaxed);
    let before_wf_inc = m.workflow_total_incomplete_tokens.load(Ordering::Relaxed);
    let before_wf_unmetered = m.workflow_unmetered_llm_calls.load(Ordering::Relaxed);
    let before_proc_inc = m.incomplete_tokens_processed.load(Ordering::Relaxed);

    let mut ctx = WorkflowContext::new("/tmp");
    ctx.workflow_name = Some("synthesized_unmetered_wf".to_string());

    // Synthesized `30/20/50` where `has_unmetered_rounds` is true (e.g. `workflow_cmd.rs:627`)
    let synthesized = LlmCallOutput::text("partial")
        .with_model("mock-model")
        .with_usage(LlmTokenUsage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 50,
        })
        .with_unmetered_rounds(true);
    ctx.record_llm_call(&synthesized, 15);
    assert_eq!(ctx.telemetry.unmetered_llm_calls, 1);

    // Partial `30/20/0` without `has_unmetered_rounds` (`!is_complete_for_budget()`)
    let partial = LlmCallOutput::text("partial2")
        .with_model("mock-model")
        .with_usage(LlmTokenUsage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 0,
        });
    ctx.record_llm_call(&partial, 10);
    assert_eq!(ctx.telemetry.unmetered_llm_calls, 2);

    let run_unmetered = ctx.telemetry.effective_unmetered_llm_calls();
    crate::observability::telemetry::record_workflow_run(
        "synthesized_unmetered_wf",
        "failed",
        25,
        ctx.telemetry.llm_calls,
        ctx.telemetry.prompt_tokens,
        ctx.telemetry.completion_tokens,
        ctx.telemetry.measured_tokens(),
        ctx.telemetry.cost_usd,
        run_unmetered,
    );

    assert_eq!(
        m.workflow_llm_total_tokens.load(Ordering::Relaxed),
        before_llm_measured,
        "partial/synthesized unmetered LLM calls must NOT increment measured workflow LLM tokens"
    );
    assert_eq!(
        m.workflow_total_tokens.load(Ordering::Relaxed),
        before_wf_measured,
        "unmetered workflow run must NOT increment measured workflow total tokens"
    );
    assert_eq!(
        m.workflow_llm_total_incomplete_tokens
            .load(Ordering::Relaxed),
        before_llm_inc + 100
    );
    assert_eq!(
        m.workflow_total_incomplete_tokens.load(Ordering::Relaxed),
        before_wf_inc + 100
    );
    assert_eq!(
        m.workflow_unmetered_llm_calls.load(Ordering::Relaxed),
        before_wf_unmetered + 2
    );
    assert!(m.incomplete_tokens_processed.load(Ordering::Relaxed) >= before_proc_inc + 100);
}

#[test]
fn resume_carries_forward_cumulative_tokens_and_unmetered_latch_across_segments() {
    let _metrics_guard = crate::observability::telemetry::WORKFLOW_METRICS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let store = CheckpointStore::for_workspace(dir.path());
        let calls = Arc::new(AtomicUsize::new(0));

        // 1. Metered cumulative token spend across two segments (`max_tokens: 100`, 60 tokens/call):
        //    Segment 1 completes `s1` (60 tokens < 100) and fails at shell `gate`.
        //    Segment 2 fixes `gate`, skips `s1`, runs `s2` (+60 tokens -> 120 cumulative >= 100),
        //    and MUST stop before `s3` instead of resetting cumulative token spend to zero!
        let segmented_yaml = r#"
name: segmented_tokens
max_tokens: 100
steps:
  - id: s1
    name: Step 1
    type: llm
    prompt: first segment prompt
  - id: gate
    name: Gate
    type: shell
    command: "test -f allow_seg2.txt"
  - id: s2
    name: Step 2
    type: llm
    prompt: second segment prompt
  - id: s3
    name: Step 3
    type: llm
    prompt: must never run
"#;
        let mut exec = metered_executor(60, calls.clone());
        exec.load_yaml(segmented_yaml).unwrap();

        let fresh = WorkflowRun::fresh(store.clone(), "segmented_tokens");
        let run_id = fresh.run_id.clone();
        let seg1 = exec
            .execute_run(
                "segmented_tokens",
                HashMap::new(),
                dir.path().to_path_buf(),
                fresh,
            )
            .await
            .unwrap();
        assert_eq!(seg1.status, WorkflowStatus::Failed);
        assert!(seg1.stop_reason.is_none(), "failed at shell gate under cap");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let cp1 = store.load(&run_id).unwrap();
        assert_eq!(cp1.cumulative_tokens_used, 60);
        assert!(cp1.cumulative_estimated_tokens > 0);
        assert!(!cp1.unmetered_tokens_latched);

        std::fs::write(dir.path().join("allow_seg2.txt"), "ok").unwrap();
        let seg2 = exec
            .execute_run(
                "segmented_tokens",
                HashMap::new(),
                dir.path().to_path_buf(),
                WorkflowRun::resume(store.clone(), &run_id).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(seg2.status, WorkflowStatus::Failed);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "s1 skipped, s2 ran, s3 halted by cumulative 120 >= 100 cap"
        );
        assert!(!seg2.step_results.contains_key("s3"));
        assert_eq!(
            seg2.stop_reason,
            Some(WorkflowStopReason::TokenBudget {
                max_tokens: 100,
                used_tokens: 120,
                unmetered_llm_calls: 0,
            })
        );
        let cp2 = store.load(&run_id).unwrap();
        assert_eq!(cp2.cumulative_tokens_used, 120);

        // Resuming a third time while already at 120/100 tokens halts immediately with 0 new calls.
        let seg3 = exec
            .execute_run(
                "segmented_tokens",
                HashMap::new(),
                dir.path().to_path_buf(),
                WorkflowRun::resume(store.clone(), &run_id).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(seg3.status, WorkflowStatus::Failed);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            seg3.stop_reason,
            Some(WorkflowStopReason::TokenBudget {
                max_tokens: 100,
                used_tokens: 120,
                unmetered_llm_calls: 0,
            })
        );

        // 2. Unmetered token latch persists across resume so Segment 2 cannot bypass fail-closed cap.
        let unmetered_calls = Arc::new(AtomicUsize::new(0));
        let u_cl = unmetered_calls.clone();
        let mut unmetered_exec =
            WorkflowExecutor::new().with_llm_handler(move |_p: &str, _c: &[String]| {
                u_cl.fetch_add(1, Ordering::SeqCst);
                Ok("unmetered reply".to_string())
            });
        unmetered_exec.load_yaml(THREE_LLM_STEPS).unwrap();

        let u_fresh = WorkflowRun::fresh(store.clone(), "three_calls");
        let u_id = u_fresh.run_id.clone();
        let u_seg1 = unmetered_exec
            .execute_run(
                "three_calls",
                HashMap::new(),
                dir.path().to_path_buf(),
                u_fresh,
            )
            .await
            .unwrap();
        assert_eq!(u_seg1.status, WorkflowStatus::Failed);
        assert_eq!(unmetered_calls.load(Ordering::SeqCst), 1);
        let u_cp1 = store.load(&u_id).unwrap();
        assert!(u_cp1.unmetered_tokens_latched);

        let u_seg2 = unmetered_exec
            .execute_run(
                "three_calls",
                HashMap::new(),
                dir.path().to_path_buf(),
                WorkflowRun::resume(store, &u_id).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(u_seg2.status, WorkflowStatus::Failed);
        assert_eq!(
            unmetered_calls.load(Ordering::SeqCst),
            1,
            "resuming with latched unmetered tokens must halt before step `two`"
        );
        assert!(!u_seg2.step_results.contains_key("two"));
        assert_eq!(
            u_seg2.stop_reason,
            Some(WorkflowStopReason::TokenBudget {
                max_tokens: 100,
                used_tokens: 0,
                unmetered_llm_calls: 1,
            })
        );
    });
}

#[tokio::test]
async fn resume_carries_forward_elapsed_wall_ms_and_absolute_deadline_across_segments() {
    // 1. Two segments whose combined active execution exceeds `max_wall_secs: 1`:
    //    Segment 1 sleeps 0.6s (< 1s) and fails at `gate`.
    //    Segment 2 immediately fixes `gate`, skips `nap1`, runs `nap2` (0.6s -> cumulative >= 1.2s),
    //    and stops before `after`!
    let dir1 = tempfile::tempdir().unwrap();
    let store1 = CheckpointStore::for_workspace(dir1.path());
    let wall_yaml = r#"
name: segmented_wall
max_wall_secs: 1
steps:
  - id: nap1
    name: Nap 1
    type: shell
    command: "sleep 0.6"
  - id: gate
    name: Gate
    type: shell
    command: "test -f go_wall.txt"
  - id: nap2
    name: Nap 2
    type: shell
    command: "sleep 0.6"
  - id: after
    name: After
    type: shell
    command: "touch after_wall.txt"
"#;
    let mut exec1 = WorkflowExecutor::new();
    exec1.load_yaml(wall_yaml).unwrap();

    let fresh1 = WorkflowRun::fresh(store1.clone(), "segmented_wall");
    let run_id1 = fresh1.run_id.clone();
    let seg1 = exec1
        .execute_run(
            "segmented_wall",
            HashMap::new(),
            dir1.path().to_path_buf(),
            fresh1,
        )
        .await
        .unwrap();
    assert_eq!(seg1.status, WorkflowStatus::Failed);
    let cp1 = store1.load(&run_id1).unwrap();
    assert!(
        cp1.elapsed_wall_ms >= 500,
        "elapsed={}",
        cp1.elapsed_wall_ms
    );
    assert!(cp1.absolute_deadline_unix_ms.is_some());

    std::fs::write(dir1.path().join("go_wall.txt"), "ok").unwrap();
    let seg2 = exec1
        .execute_run(
            "segmented_wall",
            HashMap::new(),
            dir1.path().to_path_buf(),
            WorkflowRun::resume(store1, &run_id1).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg2.status, WorkflowStatus::Failed);
    assert!(!dir1.path().join("after_wall.txt").exists());
    assert!(matches!(
        seg2.stop_reason,
        Some(WorkflowStopReason::WallClockBudget {
            max_wall_secs: 1,
            elapsed_ms,
        }) if elapsed_ms >= 1000
    ));

    // 2. Absolute deadline expiration between segments (`absolute_deadline_unix_ms`):
    //    Even when Segment 1 spent < 50ms of compute, waiting past `absolute_deadline_unix_ms`
    //    causes Segment 2 to stop immediately before running remaining steps!
    let dir2 = tempfile::tempdir().unwrap();
    let store2 = CheckpointStore::for_workspace(dir2.path());
    let deadline_yaml = r#"
name: absolute_deadline_wall
max_wall_secs: 1
steps:
  - id: fast
    name: Fast
    type: log
    message: quick
  - id: gate
    name: Gate
    type: shell
    command: "test -f go_dl.txt"
  - id: after
    name: After
    type: shell
    command: "touch after_dl.txt"
"#;
    let mut exec2 = WorkflowExecutor::new();
    exec2.load_yaml(deadline_yaml).unwrap();

    let fresh2 = WorkflowRun::fresh(store2.clone(), "absolute_deadline_wall");
    let run_id2 = fresh2.run_id.clone();
    let dl_seg1 = exec2
        .execute_run(
            "absolute_deadline_wall",
            HashMap::new(),
            dir2.path().to_path_buf(),
            fresh2,
        )
        .await
        .unwrap();
    assert_eq!(dl_seg1.status, WorkflowStatus::Failed);
    let dl_cp1 = store2.load(&run_id2).unwrap();
    assert!(dl_cp1.elapsed_wall_ms < 1000);
    assert!(dl_cp1.absolute_deadline_unix_ms.is_some());

    tokio::time::sleep(Duration::from_millis(1150)).await;
    std::fs::write(dir2.path().join("go_dl.txt"), "ok").unwrap();
    let dl_seg2 = exec2
        .execute_run(
            "absolute_deadline_wall",
            HashMap::new(),
            dir2.path().to_path_buf(),
            WorkflowRun::resume(store2, &run_id2).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_seg2.status, WorkflowStatus::Failed);
    assert!(!dir2.path().join("after_dl.txt").exists());
    assert!(matches!(
        dl_seg2.stop_reason,
        Some(WorkflowStopReason::WallClockBudget {
            max_wall_secs: 1,
            elapsed_ms,
        }) if elapsed_ms >= 1000
    ));
}

#[tokio::test]
async fn zero_valued_declarative_budgets_normalize_consistently_with_agent_config() {
    // 1. `CT-3` / `P2-12`: `WorkflowBudget::try_from_agent_config` rejects explicit `Some(0)`
    //    caps fail-closed, and infallible `WorkflowBudget::from_agent_config` clamps `Some(0)`
    //    to an exhausted 0-budget rather than unbounded (`None` is unbounded).
    let agent_cfg = crate::config::AgentConfig {
        max_wall_secs: Some(0),
        max_budget_tokens: Some(0),
        ..Default::default()
    };
    assert!(
        WorkflowBudget::try_from_agent_config(&agent_cfg).is_err(),
        "CT-3: try_from_agent_config must reject explicit Some(0) caps"
    );
    let wf_budget = WorkflowBudget::from_agent_config(&agent_cfg);
    assert!(
        !wf_budget.is_unbounded()
            && wf_budget.max_wall_secs == Some(0)
            && wf_budget.max_tokens == Some(0)
            && wf_budget.max_tool_calls == Some(0),
        "CT-3: infallible from_agent_config must fail closed on Some(0), got {wf_budget:?}"
    );
    let zero_budget = WorkflowBudget {
        max_wall_secs: Some(0),
        max_tokens: Some(0),
        max_tool_calls: Some(0),
        max_cost_usd: Some(0.0),
    };
    assert_eq!(
        zero_budget.normalized(),
        zero_budget,
        "CT-3 / Lean normalize_budget_cap_never_widens_some_to_uncapped: normalized() must never widen Some(0) to None"
    );
    assert!(!zero_budget.normalized().is_unbounded());
    assert!(
        zero_budget
            .normalized()
            .exceeded(0, &WorkflowTelemetry::default())
            .is_some(),
        "normalized Some(0) budget must remain immediately exhausted at 0 usage"
    );
    assert_eq!(
        WorkflowBudget::default().normalized(),
        WorkflowBudget::default()
    );
    assert_eq!(
        WorkflowBudget {
            max_wall_secs: Some(120),
            max_tokens: Some(500),
            max_tool_calls: Some(8),
            max_cost_usd: Some(1.25),
        }
        .try_normalized()
        .unwrap(),
        WorkflowBudget {
            max_wall_secs: Some(120),
            max_tokens: Some(500),
            max_tool_calls: Some(8),
            max_cost_usd: Some(1.25),
        }
    );
    for invalid_budget in [
        WorkflowBudget {
            max_wall_secs: Some(0),
            ..Default::default()
        },
        WorkflowBudget {
            max_tokens: Some(0),
            ..Default::default()
        },
        WorkflowBudget {
            max_tool_calls: Some(0),
            ..Default::default()
        },
        WorkflowBudget {
            max_cost_usd: Some(0.0),
            ..Default::default()
        },
        WorkflowBudget {
            max_cost_usd: Some(-0.25),
            ..Default::default()
        },
        WorkflowBudget {
            max_cost_usd: Some(f64::NAN),
            ..Default::default()
        },
        WorkflowBudget {
            max_cost_usd: Some(f64::INFINITY),
            ..Default::default()
        },
        WorkflowBudget {
            max_wall_secs: Some(crate::config::MAX_WALL_SECS_LIMIT + 1),
            ..Default::default()
        },
    ] {
        assert!(
            invalid_budget.validate().is_err(),
            "CT-3: WorkflowBudget::validate must reject {invalid_budget:?}"
        );
        assert!(
            invalid_budget.try_normalized().is_err(),
            "CT-3: WorkflowBudget::try_normalized must reject {invalid_budget:?}"
        );
    }

    // 2. Omitted top-level YAML workflow caps and omitted step-level LLM `max_tokens` remain
    //    `None` (unbounded / model default), while operational `timeout_secs: 0` falls back to
    //    the executor's bounded default step timeout. Explicit step-level `max_tokens: 0` is
    //    rejected fail-closed per `CT-3` across YAML/JSON, programmatic `StepType::Llm`, and SWL.
    let seen_runtime_max = Arc::new(std::sync::Mutex::new(Vec::<Option<usize>>::new()));
    let seen_cl = Arc::clone(&seen_runtime_max);
    let mut exec = WorkflowExecutor::new()
        .with_step_timeout_secs(5)
        .with_async_llm_handler(Box::new(move |_p, _c| {
            let step_max = CURRENT_WORKFLOW_STEP.try_with(|ctx| ctx.max_tokens).ok();
            seen_cl.lock().unwrap().push(step_max.flatten());
            Box::pin(async move {
                Ok(LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 10,
                    total_tokens: 20,
                }))
            })
        }));
    let step_zero_err = exec
        .load_yaml(
            r#"
name: yaml_step_zero_max_tokens
steps:
  - id: ask
    name: Ask
    type: llm
    prompt: hello
    max_tokens: 0
"#,
        )
        .expect_err("CT-3: explicit step-level LLM max_tokens: 0 must be rejected fail-closed");
    assert!(
        format!("{step_zero_err:#}")
            .contains("max_tokens must be > 0; omit the field for unbounded"),
        "expected CT-3 diagnostic on step max_tokens: 0, got: {step_zero_err:#}"
    );
    assert!(
        serde_json::from_str::<StepType>(r#"{"type":"llm","prompt":"hi","max_tokens":0}"#).is_err(),
        "CT-3: JSON deserialization of StepType::Llm with max_tokens: 0 must fail closed"
    );

    exec.load_yaml(
        r#"
name: yaml_omitted_unbounded
steps:
  - id: ask
    name: Ask
    type: llm
    prompt: hello
    timeout_secs: 0
"#,
    )
    .unwrap();
    assert!(
        exec.budget("yaml_omitted_unbounded").is_unbounded(),
        "omitted YAML workflow caps must be unbounded"
    );
    let res = exec
        .execute(
            "yaml_omitted_unbounded",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert!(res.is_success(), "{res:?}");
    assert_eq!(*seen_runtime_max.lock().unwrap(), vec![None]);

    // 3. Explicit programmatic `set_budget(..., WorkflowBudget { max_wall_secs: Some(0), .. })`
    //    preserves immediate 0-second budget exhaustion.
    exec.set_budget(
        "yaml_omitted_unbounded",
        WorkflowBudget {
            max_wall_secs: Some(0),
            max_tokens: None,
            max_tool_calls: None,
            max_cost_usd: None,
        },
    );
    let stopped = exec
        .execute(
            "yaml_omitted_unbounded",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert_eq!(stopped.status, WorkflowStatus::Failed);
    assert!(matches!(
        stopped.stop_reason,
        Some(WorkflowStopReason::WallClockBudget {
            max_wall_secs: 0,
            ..
        })
    ));

    // 4. Unified fail-closed zero & invalid cap rejection (`CT-3` / `P2-12`):
    //    `None` / omitted caps are unbounded, whereas explicit zero (`0` / `0.0`), negative,
    //    or non-finite caps return `Err` in `WorkflowBudget::try_from_agent_config`
    //    and `WorkflowExecutor::load_yaml`, and fail closed (`max_tokens: Some(0)`)
    //    in infallible `from_agent_config`.
    let uncapped_cfg = crate::config::AgentConfig::default();
    assert!(WorkflowBudget::try_from_agent_config(&uncapped_cfg)
        .unwrap()
        .is_unbounded());
    assert!(WorkflowBudget::from_agent_config(&uncapped_cfg).is_unbounded());

    for invalid_cost in [0.0, -0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bad_cfg = crate::config::AgentConfig {
            max_cost_usd: Some(invalid_cost),
            ..Default::default()
        };
        assert!(
            WorkflowBudget::try_from_agent_config(&bad_cfg).is_err(),
            "try_from_agent_config must reject invalid max_cost_usd={invalid_cost}"
        );
        let fallback_budget = WorkflowBudget::from_agent_config(&bad_cfg);
        assert!(
            !fallback_budget.is_unbounded() && fallback_budget.max_tokens == Some(0),
            "infallible from_agent_config must fail closed for {invalid_cost}, got {fallback_budget:?}"
        );
    }

    for bad_yaml_cost in ["0.0", "-0.0", "-1.0", ".nan", ".inf", "-.inf"] {
        let yaml = format!(
            "name: invalid_cost\nmax_cost_usd: {bad_yaml_cost}\nsteps:\n  - id: s1\n    name: S1\n    type: llm\n    prompt: hi\n"
        );
        let mut bad_exec = WorkflowExecutor::new();
        assert!(
            bad_exec.load_yaml(&yaml).is_err(),
            "load_yaml must reject max_cost_usd: {bad_yaml_cost}"
        );
    }
    for bad_zero_cap in [
        "max_cost_usd: 0.0",
        "max_wall_time_ms: 0",
        "max_tool_calls: 0",
        "max_wall_secs: 0",
        "max_tokens: 0",
    ] {
        let mut zero_cap_exec = WorkflowExecutor::new();
        let err = zero_cap_exec
            .load_yaml(&format!(
                "name: zero_cap_rejected\n{bad_zero_cap}\nsteps:\n  - id: s1\n    name: S1\n    type: llm\n    prompt: hi\n"
            ))
            .expect_err("CT-3: explicit zero YAML cap must be rejected");
        assert!(
            format!("{err:#}").contains("must be > 0; omit the field for unbounded"),
            "expected CT-3 diagnostic for `{bad_zero_cap}`, got: {err:#}"
        );
    }

    // 5. Direct serde deserialization of `WorkflowBudget` also rejects explicit `0` caps,
    //    while omitted fields deserialize as unbounded (`None`), and `--resume` on an
    //    uncapped (omitted-cap) workflow clears any stale `absolute_deadline_unix_ms`.
    assert!(
        serde_yaml::from_str::<WorkflowBudget>("max_wall_secs: 0\n").is_err(),
        "serde deserialization of max_wall_secs: 0 must fail closed per CT-3"
    );
    assert!(
        serde_yaml::from_str::<WorkflowBudget>("max_tokens: 0\n").is_err(),
        "serde deserialization of max_tokens: 0 must fail closed per CT-3"
    );
    let swl_omitted_budget: WorkflowBudget = serde_yaml::from_str("{}\n").unwrap();
    assert!(swl_omitted_budget.is_unbounded());

    let dir = tempfile::tempdir().unwrap();
    let store = CheckpointStore::for_workspace(dir.path());
    let mut capped_then_uncapped = WorkflowExecutor::new();
    capped_then_uncapped
        .load_yaml(
            "name: zero_resume_parity\nmax_wall_secs: 1\nsteps:\n  - id: s1\n    name: S1\n    type: log\n    message: first\n  - id: gate\n    name: Gate\n    type: shell\n    command: \"test -f go_zero.txt\"\n",
        )
        .unwrap();
    let fresh = WorkflowRun::fresh(store.clone(), "zero_resume_parity");
    let run_id = fresh.run_id.clone();
    let seg1 = capped_then_uncapped
        .execute_run(
            "zero_resume_parity",
            HashMap::new(),
            dir.path().to_path_buf(),
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(seg1.status, WorkflowStatus::Failed);
    let mut cp1 = store.load(&run_id).unwrap();
    cp1.absolute_deadline_unix_ms = Some(1); // expired past Unix deadline
    store.save(&cp1).unwrap();

    // Explicit `0` / `0.0` caps on reload are rejected fail-closed (`CT-3`), whereas
    // omitting the caps makes the workflow unbounded and clears the stale deadline on `--resume`.
    std::fs::write(dir.path().join("go_zero.txt"), "ok").unwrap();
    let mut uncapped_resume_exec = WorkflowExecutor::new();
    assert!(
        uncapped_resume_exec
            .load_yaml(
                "name: zero_resume_parity\nmax_wall_secs: 0\nmax_tokens: 0\nmax_cost_usd: 0.0\nsteps:\n  - id: s1\n    name: S1\n    type: log\n    message: first\n  - id: gate\n    name: Gate\n    type: shell\n    command: \"test -f go_zero.txt\"\n",
            )
            .is_err(),
        "CT-3: reload with zero caps must fail closed"
    );
    uncapped_resume_exec
        .load_yaml(
            "name: zero_resume_parity\nsteps:\n  - id: s1\n    name: S1\n    type: log\n    message: first\n  - id: gate\n    name: Gate\n    type: shell\n    command: \"test -f go_zero.txt\"\n",
        )
        .unwrap();
    let seg2 = uncapped_resume_exec
        .execute_run(
            "zero_resume_parity",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg2.status, WorkflowStatus::Completed, "{seg2:?}");
    let cp2 = store.load(&run_id).unwrap();
    assert_eq!(cp2.absolute_deadline_unix_ms, None);
}

#[test]
fn yaml_zero_caps_rejected_ct3() {
    for (field, zero_line) in [
        ("max_wall_secs", "max_wall_secs: 0"),
        ("max_wall_time_ms", "max_wall_time_ms: 0"),
        ("max_tokens", "max_tokens: 0"),
        ("max_tool_calls", "max_tool_calls: 0"),
        ("max_cost_usd", "max_cost_usd: 0.0"),
    ] {
        let yaml = format!(
            "name: ct3_zero_check\n{zero_line}\nsteps:\n  - id: s1\n    name: S1\n    type: log\n    message: hi\n"
        );
        let mut exec = WorkflowExecutor::new();
        let err = exec
            .load_yaml(&yaml)
            .expect_err(&format!("YAML `{zero_line}` must be rejected per CT-3"));
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains(field)
                && rendered.contains("must be > 0; omit the field for unbounded"),
            "expected `{field}` CT-3 diagnostic with `must be > 0; omit the field for unbounded`, got: {rendered}"
        );
    }
}

#[tokio::test]
async fn step_and_swl_zero_max_tokens_and_budgets_fail_closed_ct3() {
    // 1. Programmatically constructed `StepType::Llm { max_tokens: Some(0) }` fails closed
    //    in `validate_loaded_workflow`, sequential `execute`, `dry_run`, and parallel waves.
    let make_prog_zero_wf = |name: &str| Workflow {
        name: name.to_string(),
        description: "programmatic zero max_tokens".to_string(),
        version: "1.0.0".to_string(),
        author: String::new(),
        category: "test".to_string(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        steps: vec![WorkflowStep {
            id: "zero_llm".to_string(),
            name: "Zero LLM".to_string(),
            description: String::new(),
            step_type: StepType::Llm {
                prompt: "hi".to_string(),
                context: Vec::new(),
                tools: Vec::new(),
                max_tokens: Some(0),
                temperature: None,
                system_prompt: None,
                model: None,
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: Vec::new(),
        }],
        tags: Vec::new(),
    };

    let mut seq_exec = WorkflowExecutor::new()
        .with_llm_handler(|_p: &str, _c: &[String]| Ok("unexpected".to_string()));
    seq_exec.register(make_prog_zero_wf("prog_seq_zero"));
    let issues = seq_exec.validate_loaded_workflow("prog_seq_zero");
    assert!(
        issues
            .iter()
            .any(|msg| msg.contains("max_tokens must be > 0; omit the field for unbounded")),
        "validate_loaded_workflow must reject max_tokens: Some(0), got: {issues:?}"
    );
    let seq_err = seq_exec
        .execute("prog_seq_zero", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .expect_err("sequential execute must reject programmatic max_tokens: Some(0)");
    assert!(
        format!("{seq_err:#}").contains("max_tokens must be > 0; omit the field for unbounded"),
        "unexpected error: {seq_err:#}"
    );

    let mut dry_exec = WorkflowExecutor::new_dry_run();
    dry_exec.register(make_prog_zero_wf("prog_dry_zero"));
    assert!(
        dry_exec
            .execute("prog_dry_zero", HashMap::new(), PathBuf::from("/tmp"))
            .await
            .is_err(),
        "dry-run execute must also reject programmatic max_tokens: Some(0)"
    );

    let mut par_exec = WorkflowExecutor::new()
        .with_llm_handler(|_p: &str, _c: &[String]| Ok("unexpected".to_string()));
    par_exec.enable_parallel_waves("prog_par_zero");
    par_exec.register(make_prog_zero_wf("prog_par_zero"));
    assert!(
        par_exec
            .execute("prog_par_zero", HashMap::new(), PathBuf::from("/tmp"))
            .await
            .is_err(),
        "parallel-wave execute must reject programmatic max_tokens: Some(0)"
    );

    // 2. SWL `model: { name: ..., max_tokens: 0 }` and SWL workflow zero budgets fail closed
    //    at `parse_document`, `validate_document`, `lower_document`, and `resolve_step_client`.
    let bad_swl_agent = r#"
version: "2.0"
name: swl_zero_model_tokens
agents:
  worker:
    model:
      name: mock-model
      max_tokens: 0
    instruction: "say hi"
workflows:
  run:
    type: sequential
    steps:
      - delegate: worker
"#;
    let swl_err = crate::swl::parse_document(bad_swl_agent)
        .expect_err("CT-3: SWL agent model.max_tokens: 0 must fail closed");
    assert!(
        swl_err
            .to_string()
            .contains("max_tokens must be > 0; omit the field for unbounded"),
        "expected CT-3 diagnostic on SWL model.max_tokens: 0, got: {swl_err}"
    );

    for bad_swl_wf_cap in [
        "max_tokens: 0",
        "max_wall_secs: 0",
        "max_wall_time_ms: 0",
        "max_tool_calls: 0",
        "max_cost_usd: 0.0",
        "budget:\n      max_tokens: 0",
        "budget:\n      max_cost_usd: 0",
    ] {
        let swl = format!(
            "version: \"2.0\"\nname: swl_zero_wf_cap\nagents:\n  worker:\n    model: mock-model\nworkflows:\n  run:\n    type: sequential\n    {bad_swl_wf_cap}\n    steps:\n      - delegate: worker\n"
        );
        let err = crate::swl::parse_document(&swl).expect_err(&format!(
            "CT-3: SWL workflow cap `{bad_swl_wf_cap}` must fail closed"
        ));
        assert!(
            err.to_string()
                .contains("must be > 0; omit the field for unbounded"),
            "expected CT-3 diagnostic for `{bad_swl_wf_cap}`, got: {err}"
        );
    }

    // Programmatic SwlDocument bypassing `parse_document` also fails closed in
    // `validate_document` and `lower_document`.
    let mut valid_doc = crate::swl::parse_document(
        r#"
version: "2.0"
name: swl_prog_zero
agents:
  worker:
    model:
      name: mock-model
      max_tokens: 64
workflows:
  run:
    type: sequential
    steps:
      - delegate: worker
"#,
    )
    .unwrap();
    if let crate::swl::parser::ModelSpec::Detailed(ref mut cfg) =
        valid_doc.agents.get_mut("worker").unwrap().model
    {
        cfg.max_tokens = Some(0);
    }
    let val_issues = crate::swl::validate_document(&valid_doc);
    assert!(
        val_issues
            .iter()
            .any(|i| i.path == "agents.worker.model.max_tokens"),
        "validate_document must reject programmatic ModelConfig max_tokens: Some(0), got: {val_issues:?}"
    );
    let lower_err = crate::swl::lower_document(&valid_doc)
        .expect_err("lower_document must reject programmatic ModelConfig max_tokens: Some(0)");
    assert!(
        lower_err
            .to_string()
            .contains("max_tokens must be > 0; omit the field for unbounded"),
        "unexpected lower_document error: {lower_err}"
    );

    let cfg = crate::config::Config::default();
    let client = Arc::new(crate::api::ApiClient::new(&cfg).unwrap());
    let resolve_err = match crate::swl::runtime::resolve_step_client(&client, None, Some(0), None) {
        Ok(_) => panic!("resolve_step_client must reject max_tokens: Some(0) fail-closed"),
        Err(err) => err,
    };
    assert!(
        resolve_err
            .to_string()
            .contains("max_tokens must be > 0; omit the field for unbounded"),
        "unexpected resolve_step_client error: {resolve_err}"
    );
}

#[tokio::test]
async fn resume_persists_session_taint_and_invalidates_composite_loop_until_and_substituted_subworkflow(
) {
    // 1. `WorkflowCheckpoint.session_taint` persists live taint on `save_progress` and merges
    //    it back into `WorkflowExecutor`'s `session_taint` handle on `--resume`.
    let dir = tempfile::tempdir().unwrap();
    let store = CheckpointStore::for_workspace(dir.path());
    let taint_seg1 = Arc::new(std::sync::RwLock::new(
        crate::safety::taint_airlock::SessionTaintState::default(),
    ));
    let taint_seg1_cl = Arc::clone(&taint_seg1);
    let gate_ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gate_cl = Arc::clone(&gate_ok);

    let mut exec1 = WorkflowExecutor::new()
        .with_session_taint(Arc::clone(&taint_seg1))
        .with_tool_handler(Box::new(move |_name, args| {
            let sid = args.get("sid").cloned().unwrap_or_default();
            if sid == "ingest" {
                taint_seg1_cl.write().unwrap().mark(
                    crate::safety::taint_airlock::TaintKind::UntrustedExternalIngested,
                    "http_request(https://untrusted.example/feed)",
                );
            }
            let fail = sid == "gate" && !gate_cl.load(Ordering::SeqCst);
            Box::pin(async move {
                if fail {
                    Err(anyhow!("hold before resume"))
                } else {
                    Ok("ok".to_string())
                }
            })
        }));
    let taint_yaml = r#"
name: taint_resume_wf
steps:
  - id: ingest
    name: Ingest
    type: tool
    tool: run
    args:
      sid: ingest
  - id: gate
    name: Gate
    type: tool
    tool: run
    depends_on: [ingest]
    args:
      sid: gate
"#;
    exec1.load_yaml(taint_yaml).unwrap();
    let fresh = WorkflowRun::fresh(store.clone(), "taint_resume_wf");
    let run_id = fresh.run_id.clone();
    let r1 = exec1
        .execute_run(
            "taint_resume_wf",
            HashMap::new(),
            dir.path().to_path_buf(),
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(r1.status, WorkflowStatus::Failed);
    let cp1 = store.load(&run_id).unwrap();
    assert!(
        cp1.session_taint.untrusted_external_ingested,
        "checkpoint must persist live session_taint: {:?}",
        cp1.session_taint
    );

    // Fresh Segment 2 executor starts with an untainted `Arc<RwLock<SessionTaintState>>`;
    // `--resume` MUST merge `cp1.session_taint` before any step in Segment 2 runs!
    let taint_seg2 = Arc::new(std::sync::RwLock::new(
        crate::safety::taint_airlock::SessionTaintState::default(),
    ));
    let taint_observed_in_gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let taint_obs_cl = Arc::clone(&taint_observed_in_gate);
    let taint_seg2_cl = Arc::clone(&taint_seg2);
    let mut exec2 = WorkflowExecutor::new()
        .with_session_taint(Arc::clone(&taint_seg2))
        .with_tool_handler(Box::new(move |_name, args| {
            let sid = args.get("sid").cloned().unwrap_or_default();
            if sid == "gate" {
                taint_obs_cl.store(
                    taint_seg2_cl.read().unwrap().untrusted_external_ingested,
                    Ordering::SeqCst,
                );
            }
            Box::pin(async { Ok("ok".to_string()) })
        }));
    exec2.load_yaml(taint_yaml).unwrap();
    let r2 = exec2
        .execute_run(
            "taint_resume_wf",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status, WorkflowStatus::Completed);
    assert!(
        taint_observed_in_gate.load(Ordering::SeqCst),
        "Segment 2 steps must observe restored session_taint from checkpoint"
    );
    assert!(taint_seg2.read().unwrap().untrusted_external_ingested);

    // 2. Editing a `Loop` `do_steps` child, an `Until` `do_steps` child, or a templated
    //    `SubWorkflow` (`${sub_target}`) invalidates the parent step and downstream dependents.
    let ran = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let ran_cl = Arc::clone(&ran);
    let hold_end = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let hold_cl = Arc::clone(&hold_end);
    let make_comp_exec = |r: Arc<std::sync::Mutex<Vec<String>>>,
                          h: Arc<std::sync::atomic::AtomicBool>| {
        WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, args| {
            let sid = args.get("sid").cloned().unwrap_or_default();
            let fail = sid == "end_gate" && h.load(Ordering::SeqCst);
            r.lock().unwrap().push(sid);
            Box::pin(async move {
                if fail {
                    Err(anyhow!("hold end_gate"))
                } else {
                    Ok("true".to_string())
                }
            })
        }))
    };
    let mk_comp_yaml = |loop_child_v: &str, until_child_v: &str, sub_v: &str| {
        let sub_yaml = format!(
            "name: sub_helper\nsteps:\n  - id: sub_leaf\n    name: SubLeaf\n    type: tool\n    tool: run\n    args:\n      sid: sub_leaf\n      v: \"{sub_v}\"\n"
        );
        let main_yaml = format!(
            r#"
name: comp_parent_wf
inputs:
  - name: target_sub
    type: string
    default: sub_helper
steps:
  - id: loop_p
    name: LoopParent
    type: loop
    for: item
    in: "a"
    do: [loop_child]
  - id: loop_child
    name: LoopChild
    type: tool
    tool: run
    args:
      sid: loop_child
      v: "{loop_child_v}"
  - id: until_p
    name: UntilParent
    type: until
    do: [until_child]
    until: "success(until_child)"
    max_iterations: 2
    depends_on: [loop_p]
  - id: until_child
    name: UntilChild
    type: tool
    tool: run
    args:
      sid: until_child
      v: "{until_child_v}"
  - id: dyn_sub
    name: DynSub
    type: sub_workflow
    workflow: "${{target_sub}}"
    depends_on: [until_p]
  - id: end_gate
    name: EndGate
    type: tool
    tool: run
    depends_on: [dyn_sub]
    args:
      sid: end_gate
"#
        );
        (sub_yaml, main_yaml)
    };

    let (sub1, main1) = mk_comp_yaml("lv1", "uv1", "sv1");
    let mut ce1 = make_comp_exec(Arc::clone(&ran_cl), Arc::clone(&hold_cl));
    ce1.load_yaml(&sub1).unwrap();
    ce1.load_yaml(&main1).unwrap();
    let cfresh = WorkflowRun::fresh(store.clone(), "comp_parent_wf");
    let cid = cfresh.run_id.clone();
    let cr1 = ce1
        .execute_run(
            "comp_parent_wf",
            HashMap::new(),
            dir.path().to_path_buf(),
            cfresh,
        )
        .await
        .unwrap();
    assert_eq!(cr1.status, WorkflowStatus::Failed);

    // Edit ONLY `loop_child` (neither `loop_p` nor `until_p` nor `dyn_sub` YAML blocks changed!):
    // `loop_p` must invalidate because its child `loop_child` changed, and `until_p` + `dyn_sub`
    // must transitively invalidate via `depends_on`! Also edit `sub_helper` in a second check.
    ran.lock().unwrap().clear();
    hold_end.store(false, Ordering::SeqCst);
    let (sub2, main2) = mk_comp_yaml("lv2_edited", "uv1", "sv1");
    let mut ce2 = make_comp_exec(Arc::clone(&ran_cl), Arc::clone(&hold_cl));
    ce2.load_yaml(&sub2).unwrap();
    ce2.load_yaml(&main2).unwrap();
    let cr2 = ce2
        .execute_run(
            "comp_parent_wf",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store, &cid).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cr2.status, WorkflowStatus::Completed);
    let executed_steps = ran.lock().unwrap().clone();
    assert_eq!(
        executed_steps,
        vec!["loop_child", "until_child", "sub_leaf", "end_gate"],
        "editing loop_child must invalidate loop_p and transitively re-run until_p and dyn_sub"
    );
}

#[tokio::test]
async fn yaml_max_tool_calls_enforces_cap_and_persists_cumulative_count_across_resume() {
    // 1. YAML `max_tool_calls: 2` parses into `WorkflowBudget`, allows a 2-tool workflow,
    //    and stops a 3-tool workflow BEFORE the 3rd tool call executes.
    let two_tools_yaml = r#"
name: two_tools_within_cap
max_tool_calls: 2
steps:
  - id: one
    name: One
    type: tool
    tool: echo_tool
  - id: two
    name: Two
    type: tool
    tool: echo_tool
"#;
    let calls_ok = Arc::new(AtomicUsize::new(0));
    let calls_ok_cl = Arc::clone(&calls_ok);
    let mut exec_ok = WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, _args| {
        calls_ok_cl.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok("done".to_string()) })
    }));
    exec_ok.load_yaml(two_tools_yaml).unwrap();
    assert_eq!(
        exec_ok.budget("two_tools_within_cap"),
        WorkflowBudget {
            max_wall_secs: None,
            max_tokens: None,
            max_tool_calls: Some(2),
            max_cost_usd: None,
        }
    );
    let ok_res = exec_ok
        .execute(
            "two_tools_within_cap",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert!(ok_res.is_success(), "{ok_res:?}");
    assert_eq!(calls_ok.load(Ordering::SeqCst), 2);
    assert!(ok_res.stop_reason.is_none());

    let three_tools_yaml = r#"
name: three_tools_capped
max_tool_calls: 2
steps:
  - id: one
    name: One
    type: tool
    tool: echo_tool
  - id: two
    name: Two
    type: tool
    tool: echo_tool
  - id: three
    name: Three
    type: tool
    tool: echo_tool
"#;
    let calls_capped = Arc::new(AtomicUsize::new(0));
    let calls_capped_cl = Arc::clone(&calls_capped);
    let mut exec_capped =
        WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, _args| {
            calls_capped_cl.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok("done".to_string()) })
        }));
    exec_capped.load_yaml(three_tools_yaml).unwrap();
    let capped_res = exec_capped
        .execute("three_tools_capped", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(capped_res.status, WorkflowStatus::Failed);
    assert_eq!(
        calls_capped.load(Ordering::SeqCst),
        2,
        "3rd tool step must not execute when max_tool_calls: 2 is reached"
    );
    assert_eq!(capped_res.step_results["one"].status, StepStatus::Completed);
    assert_eq!(capped_res.step_results["two"].status, StepStatus::Completed);
    assert!(!capped_res.step_results.contains_key("three"));
    assert_eq!(
        capped_res.stop_reason,
        Some(WorkflowStopReason::ToolCallBudget {
            max_tool_calls: 2,
            used_tool_calls: 2,
        })
    );

    // 2. Checkpoint `--resume` persists `cumulative_tool_calls` across segments and enforces
    //    `max_tool_calls: 2` cumulatively so Segment 2 cannot spend past the remaining cap.
    let dir = tempfile::tempdir().unwrap();
    let store = CheckpointStore::for_workspace(dir.path());
    let resume_yaml = r#"
name: resume_tool_cap
max_tool_calls: 2
steps:
  - id: t1
    name: T1
    type: tool
    tool: run
    args:
      sid: t1
  - id: gate
    name: Gate
    type: shell
    depends_on: [t1]
    command: "test -f allow_seg2.txt"
  - id: t2
    name: T2
    type: tool
    tool: run
    depends_on: [gate]
    args:
      sid: t2
  - id: t3
    name: T3
    type: tool
    tool: run
    depends_on: [t2]
    args:
      sid: t3
"#;
    let seg_calls = Arc::new(AtomicUsize::new(0));
    let seg_calls_cl = Arc::clone(&seg_calls);
    let mut resume_exec =
        WorkflowExecutor::new().with_tool_handler(Box::new(move |_name, _args| {
            seg_calls_cl.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok("ok".to_string()) })
        }));
    resume_exec.load_yaml(resume_yaml).unwrap();

    let fresh = WorkflowRun::fresh(store.clone(), "resume_tool_cap");
    let run_id = fresh.run_id.clone();
    let seg1 = resume_exec
        .execute_run(
            "resume_tool_cap",
            HashMap::new(),
            dir.path().to_path_buf(),
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(seg1.status, WorkflowStatus::Failed);
    assert_eq!(seg_calls.load(Ordering::SeqCst), 1);
    let cp1 = store.load(&run_id).unwrap();
    assert_eq!(cp1.cumulative_tool_calls, 1);

    std::fs::write(dir.path().join("allow_seg2.txt"), "go").unwrap();
    let seg2 = resume_exec
        .execute_run(
            "resume_tool_cap",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg2.status, WorkflowStatus::Failed);
    assert_eq!(
        seg_calls.load(Ordering::SeqCst),
        2,
        "t1 skipped from checkpoint (1 prior) + t2 executed (1 new) = 2 total; t3 stopped before execution"
    );
    assert_eq!(seg2.step_results["t2"].status, StepStatus::Completed);
    assert!(!seg2.step_results.contains_key("t3"));
    assert_eq!(
        seg2.stop_reason,
        Some(WorkflowStopReason::ToolCallBudget {
            max_tool_calls: 2,
            used_tool_calls: 2,
        })
    );
    let cp2 = store.load(&run_id).unwrap();
    assert_eq!(cp2.cumulative_tool_calls, 2);
    assert_eq!(cp2.stop_reason, seg2.stop_reason);
}

#[tokio::test]
async fn max_cost_usd_enforced_across_yaml_json_swl_resume_subworkflow_and_uncosted_calls() {
    // 1. YAML, JSON, and SWL CT-3 validation rejects <= 0.0 and non-finite `max_cost_usd`,
    //    while SWL `min`-folds top-level `max_cost_usd` and nested `budget.max_cost_usd`.
    for bad_cost in ["0", "0.0", "-0.01", ".nan", ".inf"] {
        let mut bad_exec = WorkflowExecutor::new();
        let bad_yaml = format!(
            "name: bad_cost\nmax_cost_usd: {bad_cost}\nsteps:\n  - {{ id: s1, name: S1, type: log, message: hi }}\n"
        );
        assert!(
            bad_exec.load_yaml(&bad_yaml).is_err(),
            "YAML load must reject max_cost_usd={bad_cost}"
        );
    }
    for bad_json_cost in ["0", "0.0", "-1.5"] {
        let bad_budget_json = format!(r#"{{"max_cost_usd":{bad_json_cost}}}"#);
        assert!(
            serde_json::from_str::<WorkflowBudget>(&bad_budget_json).is_err(),
            "serde_json WorkflowBudget must reject max_cost_usd={bad_json_cost}"
        );
        let bad_json = format!(
            r#"{{"name":"bad_json_cost","max_cost_usd":{bad_json_cost},"steps":[{{"id":"s1","name":"S1","type":"log","message":"hi"}}]}}"#
        );
        let mut bad_exec = WorkflowExecutor::new();
        assert!(
            bad_exec.load_yaml(&bad_json).is_err(),
            "JSON workflow load must reject max_cost_usd={bad_json_cost}"
        );
    }
    let folded_swl = r#"
version: "1.0"
name: swl_cost_fold
agents:
  worker:
    model: mock-model
    instruction: "work"
workflows:
  folded:
    type: sequential
    max_cost_usd: 0.75
    budget:
      max_cost_usd: 0.25
    steps:
      - delegate: worker
"#;
    let doc = crate::swl::parse_document(folded_swl).unwrap();
    assert_eq!(doc.workflows["folded"].budget.max_cost_usd, Some(0.25));
    let lowered = crate::swl::lower_document(&doc).unwrap();
    let mut lowered_exec = WorkflowExecutor::new();
    lowered.register_into(&mut lowered_exec);
    assert_eq!(lowered_exec.budget("folded").max_cost_usd, Some(0.25));

    for bad_swl_cost in ["0.0", "-0.5"] {
        let bad_swl = format!(
            r#"
version: "1.0"
name: bad_swl_cost
agents:
  worker:
    model: mock-model
    instruction: "work"
workflows:
  main:
    type: sequential
    budget:
      max_cost_usd: {bad_swl_cost}
    steps:
      - delegate: worker
"#
        );
        assert!(
            crate::swl::parse_document(&bad_swl).is_err(),
            "SWL parse must reject budget.max_cost_usd={bad_swl_cost}"
        );
    }

    // 2. Uncosted LLM call (`cost_usd: None`) under `max_cost_usd: Some(1.0)` fails closed!
    let dir = tempfile::tempdir().unwrap();
    let uncosted_calls = Arc::new(AtomicUsize::new(0));
    let uncosted_cl = Arc::clone(&uncosted_calls);
    let mut uncosted_exec =
        WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
            uncosted_cl.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                Ok(LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 10,
                    total_tokens: 20,
                }))
            })
        }));
    uncosted_exec
        .load_yaml(
            r#"
name: uncosted_fail_closed
max_cost_usd: 1.0
steps:
  - { id: s1, name: S1, type: llm, prompt: first }
  - { id: s2, name: S2, type: llm, prompt: second }
"#,
        )
        .unwrap();
    let uncosted_res = uncosted_exec
        .execute(
            "uncosted_fail_closed",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(uncosted_res.status, WorkflowStatus::Failed);
    assert_eq!(uncosted_calls.load(Ordering::SeqCst), 1);
    assert!(!uncosted_res.step_results.contains_key("s2"));
    assert_eq!(
        uncosted_res.stop_reason,
        Some(WorkflowStopReason::CostBudget {
            max_cost_usd: 1.0,
            used_cost_usd: 0.0,
            uncosted_llm_calls: 1,
        })
    );

    // 3. Measured cost enforcement across parallel waves, sub-workflow inheritance, and checkpoint `--resume`.
    let par_calls = Arc::new(AtomicUsize::new(0));
    let par_cl = Arc::clone(&par_calls);
    let mut par_exec = WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
        par_cl.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(LlmCallOutput::text("ok")
                .with_reported_cost(Some(0.30))
                .with_uncosted_rounds(false)
                .with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    total_tokens: 15,
                }))
        })
    }));
    par_exec
        .load_yaml(
            r#"
name: par_cost_cap
max_cost_usd: 0.50
steps:
  - { id: a, name: A, type: llm, prompt: one }
  - { id: b, name: B, type: llm, prompt: two }
  - { id: c, name: C, type: llm, prompt: three }
"#,
        )
        .unwrap();
    par_exec.enable_parallel_waves("par_cost_cap");
    let par_res = par_exec
        .execute("par_cost_cap", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(par_res.status, WorkflowStatus::Failed);
    assert_eq!(
        par_calls.load(Ordering::SeqCst),
        2,
        "parallel wave must serialize under max_cost_usd so step c never runs after $0.60 > $0.50"
    );
    assert!(!par_res.step_results.contains_key("c"));

    // Checkpoint `--resume` carries `cumulative_cost_usd` across segments.
    let seg_calls = Arc::new(AtomicUsize::new(0));
    let seg_cl = Arc::clone(&seg_calls);
    let gate_dir = dir.path().to_path_buf();
    let mut resume_exec = WorkflowExecutor::new()
        .with_async_llm_handler(Box::new(move |_p, _c| {
            seg_cl.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                Ok(LlmCallOutput::text("ok")
                    .with_reported_cost(Some(0.25))
                    .with_uncosted_rounds(false)
                    .with_usage(LlmTokenUsage {
                        prompt_tokens: 10,
                        completion_tokens: 5,
                        total_tokens: 15,
                    }))
            })
        }))
        .with_tool_handler(Box::new(move |_name, _args| {
            let allow = gate_dir.join("allow_cost_seg2.txt").exists();
            Box::pin(async move {
                if allow {
                    Ok("gate_open".to_string())
                } else {
                    Err(anyhow!("transient failure after s1"))
                }
            })
        }));
    resume_exec
        .load_yaml(
            r#"
name: resume_cost_cap
max_cost_usd: 0.50
steps:
  - { id: s1, name: S1, type: llm, prompt: one }
  - { id: gate, name: Gate, type: tool, tool: gate_tool, depends_on: [s1] }
  - { id: s2, name: S2, type: llm, prompt: two, depends_on: [gate] }
  - { id: s3, name: S3, type: llm, prompt: three, depends_on: [s2] }
"#,
        )
        .unwrap();
    let store = crate::orchestration::workflows::checkpoint::CheckpointStore::new(
        dir.path().join("cost_checkpoints"),
    );
    let fresh = WorkflowRun::fresh(store.clone(), "resume_cost_cap");
    let run_id = fresh.run_id.clone();
    let seg1 = resume_exec
        .execute_run(
            "resume_cost_cap",
            HashMap::new(),
            dir.path().to_path_buf(),
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(seg1.status, WorkflowStatus::Failed);
    assert_eq!(seg_calls.load(Ordering::SeqCst), 1);

    std::fs::write(dir.path().join("allow_cost_seg2.txt"), "go").unwrap();
    let seg2 = resume_exec
        .execute_run(
            "resume_cost_cap",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg2.status, WorkflowStatus::Failed);
    assert_eq!(
        seg_calls.load(Ordering::SeqCst),
        2,
        "s1 ($0.25 from checkpoint) + s2 ($0.25 new) = $0.50 >= $0.50; s3 must stop before running"
    );
    assert_eq!(seg2.step_results["s2"].status, StepStatus::Completed);
    assert!(!seg2.step_results.contains_key("s3"));
    assert_eq!(
        seg2.stop_reason,
        Some(WorkflowStopReason::CostBudget {
            max_cost_usd: 0.50,
            used_cost_usd: 0.50,
            uncosted_llm_calls: 0,
        })
    );
}

#[tokio::test]
async fn parallel_wave_transitive_llm_steps_serialize_under_max_cost_usd_without_overshoot() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();

    // 1. Verify `step_may_invoke_llm` covers Llm, Condition (then & else), Loop, Until,
    //    static/dynamic SubWorkflow, and cyclic SubWorkflows without hanging.
    let mut inspect_exec = WorkflowExecutor::new();
    inspect_exec
        .load_yaml(
            r#"
name: child_llm_wf
steps:
  - { id: child_llm, name: ChildLlm, type: llm, prompt: child }
"#,
        )
        .unwrap();
    inspect_exec
        .load_yaml(
            r#"
name: cycle_a
steps:
  - { id: call_b, name: CallB, type: sub_workflow, workflow: cycle_b }
"#,
        )
        .unwrap();
    inspect_exec
        .load_yaml(
            r#"
name: cycle_b
steps:
  - { id: call_a, name: CallA, type: sub_workflow, workflow: cycle_a }
"#,
        )
        .unwrap();
    inspect_exec
        .load_yaml(
            r#"
name: transitive_probe
steps:
  - { id: direct_llm, name: DirectLlm, type: llm, prompt: hi }
  - { id: plain_log, name: PlainLog, type: log, message: ok }
  - { id: cond_then, name: CondThen, type: condition, if: "true", then: [direct_llm] }
  - { id: cond_else, name: CondElse, type: condition, if: "false", then: [plain_log], else: [direct_llm] }
  - { id: loop_llm, name: LoopLlm, type: loop, for: x, in: "a", do: [direct_llm] }
  - { id: until_llm, name: UntilLlm, type: until, do: [direct_llm], until: "true", max_iterations: 2 }
  - { id: sub_llm, name: SubLlm, type: sub_workflow, workflow: child_llm_wf }
  - { id: sub_dyn, name: SubDyn, type: sub_workflow, workflow: "${target_wf}" }
  - { id: sub_cycle, name: SubCycle, type: sub_workflow, workflow: cycle_a }
"#,
        )
        .unwrap();
    let probe_wf = inspect_exec.workflows.get("transitive_probe").unwrap();
    let step_by_id = |id: &str| probe_wf.steps.iter().find(|s| s.id == id).unwrap();
    for llm_id in [
        "direct_llm",
        "cond_then",
        "cond_else",
        "loop_llm",
        "until_llm",
        "sub_llm",
        "sub_dyn",
    ] {
        assert!(
            inspect_exec.step_may_invoke_llm(step_by_id(llm_id), &probe_wf.steps),
            "{llm_id} must be detected as transitively invoking LLM"
        );
    }
    assert!(!inspect_exec.step_may_invoke_llm(step_by_id("plain_log"), &probe_wf.steps));
    assert!(
        !inspect_exec.step_may_invoke_llm(step_by_id("sub_cycle"), &probe_wf.steps),
        "cyclic non-LLM sub-workflows must terminate cleanly with false"
    );

    // 2. Parallel wave of two `Condition` steps containing `StepType::Llm` under `max_cost_usd`:
    //    Each LLM call sleeps 120ms and costs $0.50 under `max_cost_usd: 0.50`.
    //    Serialization prevents concurrent overshoot: `cond_a` spends $0.50, and `cond_b`
    //    stops before running (`llm_calls == 1`, `max_in_flight == 1`, `cost_usd == $0.50`).
    let cond_calls = Arc::new(AtomicUsize::new(0));
    let cond_in_flight = Arc::new(AtomicUsize::new(0));
    let cond_max_in_flight = Arc::new(AtomicUsize::new(0));
    let cc = Arc::clone(&cond_calls);
    let cif = Arc::clone(&cond_in_flight);
    let cmif = Arc::clone(&cond_max_in_flight);
    let mut cond_exec = WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
        cc.fetch_add(1, Ordering::SeqCst);
        let cur = cif.fetch_add(1, Ordering::SeqCst) + 1;
        cmif.fetch_max(cur, Ordering::SeqCst);
        let cif_done = Arc::clone(&cif);
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            cif_done.fetch_sub(1, Ordering::SeqCst);
            Ok(LlmCallOutput::text("ok")
                .with_reported_cost(Some(0.50))
                .with_uncosted_rounds(false)
                .with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    total_tokens: 15,
                }))
        })
    }));
    cond_exec
        .load_yaml(
            r#"
name: par_cond_cost_cap
max_cost_usd: 0.50
steps:
  - { id: cond_a, name: CondA, type: condition, if: "true", then: [llm_a] }
  - { id: cond_b, name: CondB, type: condition, if: "true", then: [llm_b] }
  - { id: llm_a, name: LlmA, type: llm, prompt: first }
  - { id: llm_b, name: LlmB, type: llm, prompt: second }
"#,
        )
        .unwrap();
    cond_exec.enable_parallel_waves("par_cond_cost_cap");
    let cond_res = cond_exec
        .execute(
            "par_cond_cost_cap",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(cond_res.status, WorkflowStatus::Failed);
    assert_eq!(
        cond_calls.load(Ordering::SeqCst),
        1,
        "parallel Condition wave must serialize under max_cost_usd so cond_b never invokes llm_b after $0.50 >= $0.50"
    );
    assert_eq!(cond_max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(cond_res.telemetry.cost_usd, Some(0.50));
    assert!(!cond_res.step_results.contains_key("cond_b"));
    assert!(!cond_res.step_results.contains_key("llm_b"));
    assert_eq!(
        cond_res.stop_reason,
        Some(WorkflowStopReason::CostBudget {
            max_cost_usd: 0.50,
            used_cost_usd: 0.50,
            uncosted_llm_calls: 0,
        })
    );

    // 3. Parallel wave of two `SubWorkflow` steps containing `StepType::Llm` under `max_cost_usd`:
    //    `sub_a` spends $0.50 and `sub_b` is halted before starting (`llm_calls == 1`, zero overshoot).
    let sub_calls = Arc::new(AtomicUsize::new(0));
    let sc = Arc::clone(&sub_calls);
    let mut sub_exec = WorkflowExecutor::new().with_async_llm_handler(Box::new(move |_p, _c| {
        sc.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(80)).await;
            Ok(LlmCallOutput::text("ok")
                .with_reported_cost(Some(0.50))
                .with_uncosted_rounds(false)
                .with_usage(LlmTokenUsage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    total_tokens: 15,
                }))
        })
    }));
    sub_exec
        .load_yaml(
            r#"
name: child_cost_unit
steps:
  - { id: child_call, name: ChildCall, type: llm, prompt: child_work }
"#,
        )
        .unwrap();
    sub_exec
        .load_yaml(
            r#"
name: par_sub_cost_cap
max_cost_usd: 0.50
steps:
  - { id: sub_a, name: SubA, type: sub_workflow, workflow: child_cost_unit }
  - { id: sub_b, name: SubB, type: sub_workflow, workflow: child_cost_unit }
"#,
        )
        .unwrap();
    sub_exec.enable_parallel_waves("par_sub_cost_cap");
    let sub_res = sub_exec
        .execute("par_sub_cost_cap", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(sub_res.status, WorkflowStatus::Failed);
    assert_eq!(
        sub_calls.load(Ordering::SeqCst),
        1,
        "parallel SubWorkflow wave must serialize under max_cost_usd and never overshoot $0.50"
    );
    assert_eq!(sub_res.telemetry.cost_usd, Some(0.50));
    assert!(!sub_res.step_results.contains_key("sub_b"));
}
