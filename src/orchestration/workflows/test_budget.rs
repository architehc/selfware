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
    command: "sleep 1.2"
  - id: after
    name: After
    type: shell
    command: "touch after.txt"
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
    let telemetry = WorkflowTelemetry {
        prompt_tokens: 30,
        completion_tokens: 20,
        total_tokens: 0,
        ..Default::default()
    };
    assert_eq!(telemetry.measured_tokens(), 50);
    let budget = WorkflowBudget {
        max_wall_secs: None,
        max_tokens: Some(50),
    };
    assert!(budget.exceeded(0, &telemetry).is_some());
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
    command: "sleep 1.1 && touch done_${n}"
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
        rendered.contains("token budget exhausted: 25 measured tokens used, max_tokens=100"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "1 LLM call(s) had missing or incomplete provider token accounting; any partial token fields were included in measured totals and halted the budget"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("reported no usage and are not counted"),
        "{rendered}"
    );
}
