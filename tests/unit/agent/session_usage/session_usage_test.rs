use super::*;

fn task(prompt: usize, completion: usize) -> TaskUsage {
    TaskUsage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: prompt + completion,
        cost_usd: None,
        cost_complete: true,
        unmetered_attempts: 1,
    }
}

#[test]
fn folding_tasks_sums_every_counter() {
    // 0.9.1 field test: /cost said 139287 and 156657, /quit 207115. One
    // fold across tasks is the only session total.
    let session = SessionUsage::default()
        .with_task(&task(100_000, 1_000))
        .with_task(&task(37_000, 400));
    assert_eq!(session.prompt_tokens, 137_000);
    assert_eq!(session.completion_tokens, 1_400);
    assert_eq!(session.total_tokens, 138_400);
    assert_eq!(session.tasks, 2);
    assert_eq!(session.unmetered_attempts, 2);
    assert_eq!(session.cost_usd, None);
}

#[test]
fn idle_task_does_not_count_or_break_billing_completeness() {
    let idle = TaskUsage {
        cost_complete: false,
        ..TaskUsage::default()
    };
    let session = SessionUsage::default().with_task(&idle);
    assert_eq!(session.tasks, 0);
    assert!(session.cost_complete);
    assert_eq!(session.render_quit_line(0), None);
}

#[test]
fn cost_is_summed_only_from_reported_amounts() {
    let billed = TaskUsage {
        cost_usd: Some(0.05),
        unmetered_attempts: 0,
        ..task(10, 5)
    };
    let unbilled = TaskUsage {
        cost_complete: false,
        ..task(10, 5)
    };
    let session = SessionUsage::default()
        .with_task(&billed)
        .with_task(&unbilled);
    assert_eq!(session.cost_usd, Some(0.05));
    assert!(!session.cost_complete, "one task lacked billing");
    assert!(session.cost_phrase().starts_with("known cost $0.0500"));
    assert_eq!(session.status_bar_cost().as_deref(), Some("≥$0.05"));

    let complete = SessionUsage::default().with_task(&billed);
    assert_eq!(complete.status_bar_cost().as_deref(), Some("$0.05"));
}

#[test]
fn status_bar_shows_no_dollar_figure_without_provider_cost() {
    // The status bar printed "$0.07" from a hard-coded price table while
    // /cost said "cost not tracked" (0.9.1 field test).
    let session = SessionUsage::default().with_task(&task(21_000, 700));
    assert_eq!(session.status_bar_cost(), None);
    assert_eq!(
        session.cost_phrase(),
        "cost not tracked (provider billing unavailable)"
    );
}

#[test]
fn cost_lines_and_quit_line_report_the_same_numbers() {
    let session = SessionUsage::default()
        .with_task(&task(200_000, 2_000))
        .with_task(&task(5_113, 2));
    let main_loop = 139_287;
    let lines = session.render_cost_lines(main_loop).join("\n");
    assert!(lines.contains("Prompt:         205113"), "{lines}");
    assert!(lines.contains("Completion:       2002"), "{lines}");
    assert!(lines.contains("Total:          207115"), "{lines}");
    assert!(lines.contains("main loop:      139287"), "{lines}");
    assert!(lines.contains("side calls:      67828"), "{lines}");
    assert!(lines.contains("2 tasks"), "{lines}");
    assert!(lines.contains("cost not tracked"), "{lines}");
    assert!(!lines.contains("Unsplit"), "{lines}");

    let quit = session.render_quit_line(main_loop).unwrap();
    assert_eq!(
        quit,
        "session tokens: 205113 prompt + 2002 completion = 207115 total \
         (main loop 139287 · side calls 67828) · cost not tracked (provider billing unavailable)"
    );
}

#[test]
fn unsplit_usage_is_shown_so_the_breakdown_adds_up() {
    let restored = TaskUsage {
        total_tokens: 1_500,
        ..task(1_000, 200)
    };
    let lines = SessionUsage::default()
        .with_task(&restored)
        .render_cost_lines(0)
        .join("\n");
    assert!(lines.contains("Unsplit:           300"), "{lines}");
    assert!(lines.contains("Total:            1500"), "{lines}");
}

#[test]
fn main_loop_share_never_exceeds_the_total() {
    let session = SessionUsage::default().with_task(&task(10, 5));
    assert_eq!(session.side_tokens(100), 0);
    let lines = session.render_cost_lines(100).join("\n");
    assert!(lines.contains("main loop:          15"), "{lines}");
}

fn completed_attempt_with_cache(
    model: &str,
    prompt_tokens: usize,
    cached_tokens: Option<usize>,
    completion_tokens: usize,
) -> crate::api::usage::UsageAttempt {
    crate::api::usage::UsageAttempt {
        model: model.to_string(),
        outcome: crate::api::usage::AttemptOutcome::Completed,
        http_status: Some(200),
        usage: Some(crate::api::types::Usage {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
            prompt_tokens_details: cached_tokens.map(|c| crate::api::types::PromptTokensDetails {
                cached_tokens: Some(c),
            }),
            ..Default::default()
        }),
        reported_fields: crate::api::usage::UsageCoverage::all(),
        estimated_usage: None,
        raw_usage: None,
        raw_snapshots: Vec::new(),
        expected_prompt_floor: None,
        prompt_floor_verified: None,
    }
}

#[test]
fn openrouter_savings_computes_input_prefix_and_output_with_speed() {
    let shapes = vec![
        crate::api::usage::CallShape {
            prompt_tokens: 40_000,
            completion_tokens: 1_000,
            elapsed_ms: 20_000,
        },
        crate::api::usage::CallShape {
            prompt_tokens: 60_000,
            completion_tokens: 1_000,
            elapsed_ms: 20_000,
        },
    ];

    // (a) Without provider-reported cached_tokens in wire attempts (`attempts: &[]`),
    // consecutive CallShape prompt overlap must NEVER fabricate cached_tokens or USD savings.
    let (unreported_cached, tok_per_sec) = measure_cache_and_speed(&shapes, &[]);
    assert_eq!(unreported_cached, 0);
    assert!((tok_per_sec.unwrap() - 50.0).abs() < 1e-6);
    assert_eq!(
        OpenRouterSavings::compute(
            "deepseek-v4.1-flash",
            100_000,
            unreported_cached,
            2_000,
            None,
            tok_per_sec,
        ),
        None,
        "zero provider-reported cached_tokens must withhold monetary savings claims"
    );

    // Failed/in-flight attempts or completed attempts without cached_tokens > 0 also yield 0 / None.
    let mut failed_attempt =
        completed_attempt_with_cache("deepseek-v4.1-flash", 60_000, Some(40_000), 1_000);
    failed_attempt.outcome = crate::api::usage::AttemptOutcome::Failed;
    let no_cache_attempt = completed_attempt_with_cache("deepseek-v4.1-flash", 40_000, None, 1_000);
    let zero_cache_attempt =
        completed_attempt_with_cache("deepseek-v4.1-flash", 60_000, Some(0), 1_000);
    let (non_completed_cached, _) = measure_cache_and_speed(
        &shapes,
        &[failed_attempt, no_cache_attempt, zero_cache_attempt],
    );
    assert_eq!(non_completed_cached, 0);

    // Unknown / custom / local models must NEVER fall back to an assumed price tier,
    // even when provider-reported cached_tokens > 0 is present.
    for unknown_model in ["", "unknown", "custom-local-gguf-7b", "llama-3.3-70b-local"] {
        assert_eq!(OpenRouterReferencePricing::for_model(unknown_model), None);
        assert_eq!(
            OpenRouterSavings::compute(unknown_model, 100_000, 40_000, 2_000, None, tok_per_sec),
            None,
            "unknown model `{unknown_model}` must return None instead of fabricating USD savings"
        );
    }

    // (b) Known model + real provider-reported cached_tokens on completed wire attempts
    // computes exact input, prefix-cache, output, and total USD savings.
    let attempts = vec![
        completed_attempt_with_cache("deepseek-v4.1-flash", 40_000, Some(0), 1_000),
        completed_attempt_with_cache("deepseek-v4.1-flash", 60_000, Some(40_000), 1_000),
    ];
    let (cached, tok_per_sec) = measure_cache_and_speed(&shapes, &attempts);
    assert_eq!(cached, 40_000);
    assert!((tok_per_sec.unwrap() - 50.0).abs() < 1e-6);

    let savings = OpenRouterSavings::compute(
        "deepseek-v4.1-flash",
        100_000,
        cached,
        2_000,
        None,
        tok_per_sec,
    )
    .expect("known model with positive provider-reported cached_tokens computes savings");
    assert_eq!(savings.uncached_input_tokens, 60_000);
    assert_eq!(savings.cached_input_tokens, 40_000);
    assert_eq!(savings.output_tokens, 2_000);
    assert!((savings.uncached_input_usd - 0.0162).abs() < 1e-6);
    assert!((savings.cached_input_usd - 0.0028).abs() < 1e-6);
    assert!((savings.prefix_cache_saved_usd - 0.0080).abs() < 1e-6);
    assert!((savings.output_usd - 0.0022).abs() < 1e-6);
    assert!((savings.total_saved_usd - 0.0212).abs() < 1e-6);

    let summary_line = savings.summary_line();
    assert!(
        summary_line.contains(
            "openrouter value saved: ~$0.0212 ($0.0162 input + $0.0028 prefix-cache [saved $0.0080] + $0.0022 output @ $0.27/$0.07/$1.10/1M) · speed: 50.0 tok/s"
        ),
        "{summary_line}"
    );
    assert_eq!(savings.status_bar_badge(), "saved ~$0.02 OR · 50.0 tok/s");
}
