use super::*;

fn task(prompt: usize, completion: usize) -> TaskUsage {
    TaskUsage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: prompt + completion,
        cost_usd: None,
        cost_complete: true,
        unmetered_attempts: 1,
        token_accounting_complete: true,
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
            CostProvenance::ProviderReported(0.0),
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
            OpenRouterSavings::compute(
                unknown_model,
                100_000,
                40_000,
                2_000,
                CostProvenance::ProviderReported(0.0),
                tok_per_sec,
            ),
            None,
            "unknown model `{unknown_model}` must return None instead of fabricating USD savings"
        );
    }

    // (b) Known model + real provider-reported cached_tokens on completed wire attempts
    // + explicit provider-reported $0.00 cost provenance computes exact USD savings.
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
        CostProvenance::ProviderReported(0.0),
        tok_per_sec,
    )
    .expect("known model with positive provider-reported cached_tokens and explicit $0.00 provider cost computes savings");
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

#[test]
fn openrouter_savings_suppresses_unmeasured_remote_and_tracks_provenance() {
    // 1. Strict local loopback verification rejects remote, LAN, userinfo-spoofed,
    //    unspecified, and port-0 sentinel endpoints.
    for valid_local in [
        "http://127.0.0.1:8000/v1",
        "http://localhost:8787/v1",
        "http://[::1]:11434/v1",
        "https://localhost:8443/v1",
    ] {
        assert!(
            is_verified_local_loopback_endpoint(valid_local),
            "expected `{valid_local}` to be verified local loopback"
        );
    }
    for rejected in [
        "https://openrouter.ai/api/v1",
        "https://api.deepseek.com/v1",
        "http://192.168.1.42:8000/v1",
        "http://localhost@evil.example/v1",
        "http://user:pass@127.0.0.1:8000/v1",
        "http://0.0.0.0:8000/v1",
        "http://[::]:8000/v1",
        "http://127.0.0.1:0/v1",
        "ftp://127.0.0.1:8000/v1",
        "not-a-url",
    ] {
        assert!(
            !is_verified_local_loopback_endpoint(rejected),
            "expected `{rejected}` NOT to qualify as verified local loopback"
        );
    }

    // 2. Neither remote NOR loopback endpoints (`127.0.0.1`, `localhost`, `[::1]`)
    //    may infer `$0.00` billing or `cost_complete == true` when provider omits `cost_usd`.
    for endpoint in [
        "https://openrouter.ai/api/v1",
        "http://127.0.0.1:8000/v1",
        "http://localhost:4000/v1",
        "http://[::1]:11434/v1",
    ] {
        let unreported_prov = CostProvenance::from_endpoint_and_usage(endpoint, None, false);
        assert_eq!(
            unreported_prov,
            CostProvenance::Unreported,
            "endpoint `{endpoint}` without explicit provider cost must remain Unreported"
        );
        // Even if cost_complete were mistakenly true while cost_usd is None, provenance stays Unreported.
        assert_eq!(
            CostProvenance::from_endpoint_and_usage(endpoint, None, true),
            CostProvenance::Unreported
        );
        assert_eq!(
            OpenRouterSavings::compute(
                "deepseek-v4.1-flash",
                100_000,
                40_000,
                2_000,
                unreported_prov,
                Some(50.0),
            ),
            None,
            "unreported cost on `{endpoint}` must suppress OpenRouter dollar savings claim"
        );
    }

    // Incomplete billing (`cost_complete == false` even with partial `cost_usd`) is also `Unreported`.
    assert_eq!(
        CostProvenance::from_endpoint_and_usage("http://127.0.0.1:8000/v1", Some(0.0), false),
        CostProvenance::Unreported
    );
    assert_eq!(
        CostProvenance::from_endpoint_and_usage("https://openrouter.ai/api/v1", Some(0.005), false),
        CostProvenance::Unreported
    );

    // 3. Explicit provider-reported cost (`Some(0.0)` or `Some(0.0100)` with `cost_complete == true`)
    //    records `ProviderReported` and computes net savings when below reference.
    let explicit_zero_prov =
        CostProvenance::from_endpoint_and_usage("http://127.0.0.1:8000/v1", Some(0.0), true);
    assert_eq!(explicit_zero_prov, CostProvenance::ProviderReported(0.0));

    let measured_prov = CostProvenance::from_endpoint_and_usage(
        "https://llm.provider.example/v1",
        Some(0.0100),
        true,
    );
    assert_eq!(measured_prov, CostProvenance::ProviderReported(0.0100));
    let net_savings = OpenRouterSavings::compute(
        "deepseek-v4.1-flash",
        100_000,
        40_000,
        2_000,
        measured_prov,
        Some(40.0),
    )
    .expect("complete measured provider cost below OpenRouter reference computes net savings");
    assert!((net_savings.total_saved_usd - 0.0112).abs() < 1e-6);

    for non_saving_cost in [0.0212, 0.0500, -0.01, f64::NAN, f64::INFINITY] {
        assert_eq!(
            OpenRouterSavings::compute(
                "deepseek-v4.1-flash",
                100_000,
                40_000,
                2_000,
                CostProvenance::ProviderReported(non_saving_cost),
                Some(40.0),
            ),
            None,
            "cost {non_saving_cost} must not claim positive OpenRouter savings"
        );
    }

    // 4. Session folding: a loopback task WITHOUT explicit provider cost metadata
    //    must NOT infer `$0.00` or `cost_complete == true`, whereas explicit
    //    provider cost (`Some(0.0)` or `Some(0.042)`) preserves `cost_complete == true`.
    let unbilled_loopback_task = TaskUsage {
        cost_usd: None,
        cost_complete: false,
        ..task(50_000, 1_000)
    };
    let loopback_without_cost = SessionUsage::default().with_task_and_endpoint(
        &unbilled_loopback_task,
        false,
        "http://127.0.0.1:8000/v1",
    );
    assert!(!loopback_without_cost.cost_complete);
    assert_eq!(loopback_without_cost.cost_usd, None);
    assert_eq!(
        loopback_without_cost.cost_provenance(),
        CostProvenance::Unreported,
        "http://127.0.0.1:8000/v1 without explicit provider cost must not infer $0.00"
    );

    let explicit_zero_task = TaskUsage {
        cost_usd: Some(0.0),
        cost_complete: true,
        unmetered_attempts: 0,
        ..task(50_000, 1_000)
    };
    let explicit_paid_task = TaskUsage {
        cost_usd: Some(0.042),
        cost_complete: true,
        unmetered_attempts: 0,
        ..task(50_000, 1_000)
    };
    let verified_session = SessionUsage::default()
        .with_task_and_endpoint(&explicit_zero_task, false, "http://127.0.0.1:8000/v1")
        .with_task_and_endpoint(&explicit_paid_task, false, "http://127.0.0.1:4000/v1");
    assert!(verified_session.cost_complete);
    assert_eq!(verified_session.cost_usd, Some(0.042));
    assert_eq!(
        verified_session.cost_provenance(),
        CostProvenance::ProviderReported(0.042)
    );

    let mixed_explicit_and_unbilled_loopback = verified_session.with_task_and_endpoint(
        &unbilled_loopback_task,
        false,
        "http://127.0.0.1:8000/v1",
    );
    assert!(!mixed_explicit_and_unbilled_loopback.cost_complete);
    assert_eq!(
        mixed_explicit_and_unbilled_loopback.cost_provenance(),
        CostProvenance::Unreported,
        "any task without explicit provider cost must downgrade session provenance to Unreported"
    );
}

#[test]
fn pinned_pricing_catalog_requires_exact_model_id_and_tracks_versioned_provenance() {
    assert!(!PRICING_TABLE_VERSION.is_empty());

    // (i) Exact versioned model IDs (canonical provider/model slug or exact canonical bare ID,
    //     case- and outer-whitespace-normalized) record `PinnedCatalog { version, model_id }`.
    let exact_cases = [
        (
            "deepseek/deepseek-v4.1-flash",
            "deepseek/deepseek-v4.1-flash",
        ),
        ("  DeepSeek-V4.1-Flash  ", "deepseek/deepseek-v4.1-flash"),
        ("deepseek/deepseek-r1", "deepseek/deepseek-r1"),
        ("anthropic/claude-sonnet-4", "anthropic/claude-sonnet-4"),
        ("claude-3-5-sonnet-20241022", "anthropic/claude-sonnet-4"),
        ("anthropic/claude-opus-4", "anthropic/claude-opus-4"),
        ("openai/gpt-4o", "openai/gpt-4o"),
        ("qwen/qwen3-coder-next", "qwen/qwen3-coder-next"),
        ("z-ai/glm-5.2", "z-ai/glm-5.2"),
    ];
    for (raw_model, expected_canonical) in exact_cases {
        let (_pricing, prov) = OpenRouterReferencePricing::lookup(raw_model)
            .unwrap_or_else(|| panic!("expected exact catalog match for `{raw_model}`"));
        assert_eq!(
            prov,
            PricingProvenance::PinnedCatalog {
                version: PRICING_TABLE_VERSION,
                model_id: expected_canonical,
            }
        );
        let (cost, complete, eval_prov) =
            evaluate_call_pricing("https://openrouter.ai/api/v1", raw_model, None, false);
        assert_eq!(cost, None);
        assert!(
            !complete,
            "missing provider cost must keep cost_complete=false"
        );
        assert_eq!(
            eval_prov,
            PricingProvenance::PinnedCatalog {
                version: PRICING_TABLE_VERSION,
                model_id: expected_canonical,
            }
        );
    }

    let savings = OpenRouterSavings::compute(
        "deepseek-v4.1-flash",
        100_000,
        40_000,
        2_000,
        CostProvenance::ProviderReported(0.0),
        Some(50.0),
    )
    .expect("exact catalog ID computes savings");
    assert_eq!(
        savings.catalog_provenance,
        PricingProvenance::PinnedCatalog {
            version: PRICING_TABLE_VERSION,
            model_id: "deepseek/deepseek-v4.1-flash",
        }
    );

    // (ii) Near-miss substring names MUST stay `Unpriced` rather than inheriting substring rates.
    for near_miss in [
        "my-custom-claude-finetune",
        "my-custom-claude-sonnet-finetune",
        "my-custom-claude-opus-finetune",
        "local-deepseek-lora",
        "local-deepseek-r1-lora",
        "deepseek-v4.1-flash-finetune",
        "deepseek-v3-abliterated-q4",
        "qwen3-custom-gguf-7b",
        "glm-local-quant",
        "gpt-4o-custom-finetune",
    ] {
        assert_eq!(
            OpenRouterReferencePricing::lookup(near_miss),
            None,
            "near-miss model `{near_miss}` must NOT match substring rates"
        );
        assert_eq!(
            OpenRouterReferencePricing::for_model(near_miss),
            None,
            "near-miss model `{near_miss}` must return None from for_model"
        );
        assert_eq!(
            OpenRouterReferencePricing::provenance_for_model(near_miss),
            PricingProvenance::Unpriced
        );
        let (cost, complete, prov) =
            evaluate_call_pricing("https://openrouter.ai/api/v1", near_miss, None, false);
        assert_eq!(cost, None);
        assert!(!complete);
        assert_eq!(prov, PricingProvenance::Unpriced);
    }

    // (iii) Loopback endpoints without explicit provider cost MUST stay `Unpriced`
    //       (never inferring `$0.00` and never assuming remote catalog billing).
    for loopback in [
        "http://127.0.0.1:8000/v1",
        "http://localhost:11434/v1",
        "http://[::1]:8000/v1",
    ] {
        for model in ["deepseek/deepseek-v4.1-flash", "local-deepseek-lora"] {
            let (cost, complete, prov) = evaluate_call_pricing(loopback, model, None, false);
            assert_eq!(cost, None);
            assert!(!complete);
            assert_eq!(
                prov,
                PricingProvenance::Unpriced,
                "loopback `{loopback}` without provider cost must remain Unpriced for `{model}`"
            );
            let unbilled_task = TaskUsage {
                cost_usd: None,
                cost_complete: false,
                ..task(10_000, 500)
            };
            let session =
                SessionUsage::default().with_task_and_endpoint(&unbilled_task, false, loopback);
            assert!(!session.cost_complete);
            assert_eq!(
                session.pricing_provenance_for(loopback, model),
                PricingProvenance::Unpriced
            );
        }

        // Explicit provider cost on loopback records `ProviderReported`.
        let (reported_cost, complete, prov) =
            evaluate_call_pricing(loopback, "local-deepseek-lora", Some(0.0), true);
        assert_eq!(reported_cost, Some(0.0));
        assert!(complete);
        assert_eq!(prov, PricingProvenance::ProviderReported);
    }
}

#[test]
fn missing_provider_total_tokens_marks_session_usage_incomplete_and_never_fabricates_measured_total(
) {
    // 1. Task with omitted/zero `total_tokens` alongside positive `prompt_tokens` + `completion_tokens`.
    let partial_task = TaskUsage {
        prompt_tokens: 1_200,
        completion_tokens: 300,
        total_tokens: 0,
        cost_usd: None,
        cost_complete: false,
        unmetered_attempts: 1,
        token_accounting_complete: false,
    };
    let partial_session = SessionUsage::default().with_task(&partial_task);
    assert_eq!(partial_session.tasks, 1);
    assert_eq!(partial_session.prompt_tokens, 1_200);
    assert_eq!(partial_session.completion_tokens, 300);
    assert_eq!(
        partial_session.total_tokens, 0,
        "must not fabricate a provider-reported total_tokens from prompt + completion"
    );
    assert!(!partial_session.usage_complete);
    assert!(!partial_session.cost_complete);

    let cost_body = partial_session.render_cost_lines(0).join("\n");
    assert!(
        !cost_body.contains("all model calls, measured"),
        "missing total_tokens must withhold measured label: {cost_body}"
    );
    assert!(
        cost_body.contains("partial provider token accounting"),
        "{cost_body}"
    );
    let quit_line = partial_session
        .render_quit_line(0)
        .expect("non-zero prompt/completion tokens render quit line");
    assert!(
        quit_line.contains("partial provider token accounting — total_tokens unreported"),
        "{quit_line}"
    );

    // 2. Attempt where internal budget ledger derived `total_tokens = 1500` from `1200 + 300`
    //    while `reported_fields.total == false` MUST still mark `SessionUsage.usage_complete == false`.
    let derived_budget_task = TaskUsage {
        prompt_tokens: 1_200,
        completion_tokens: 300,
        total_tokens: 1_500,
        cost_usd: None,
        cost_complete: false,
        unmetered_attempts: 1,
        token_accounting_complete: true,
    };
    let mut missing_total_attempt =
        completed_attempt_with_cache("deepseek-v4.1-flash", 1_200, None, 300);
    missing_total_attempt.reported_fields.total = false;
    missing_total_attempt.raw_usage = Some(crate::api::types::Usage {
        prompt_tokens: 1_200,
        completion_tokens: 300,
        total_tokens: 0,
        ..Default::default()
    });
    assert!(!missing_total_attempt.usage_complete());

    let from_attempt = SessionUsage::default().with_task_and_attempts(
        &derived_budget_task,
        &[missing_total_attempt],
        false,
        "https://openrouter.ai/api/v1",
    );
    assert!(
        !from_attempt.usage_complete,
        "derived budget total without provider-reported total_tokens must keep usage_complete=false"
    );
    assert!(
        !from_attempt.has_estimated_fallback,
        "unreported wire total_tokens must remain distinct from tokenizer fallback estimates"
    );
    let attempt_lines = from_attempt.render_cost_lines(1_500).join("\n");
    assert!(!attempt_lines.contains("all model calls, measured"));
    assert!(
        attempt_lines.contains("partial provider token accounting"),
        "{attempt_lines}"
    );
    let attempt_quit = from_attempt.render_quit_line(1_500).unwrap();
    assert!(
        attempt_quit.contains("partial provider token accounting — total_tokens unreported"),
        "{attempt_quit}"
    );

    // 3. Prior task's `usage_complete == false` persists across subsequent complete tasks.
    let complete_task = TaskUsage {
        prompt_tokens: 1_000,
        completion_tokens: 200,
        total_tokens: 1_200,
        cost_usd: Some(0.0),
        cost_complete: true,
        unmetered_attempts: 0,
        token_accounting_complete: true,
    };
    let complete_attempt =
        completed_attempt_with_cache("deepseek/deepseek-v4.1-flash", 1_000, Some(400), 200);
    let multi_task_session = from_attempt.with_task_and_attempts(
        &complete_task,
        &[complete_attempt],
        false,
        "https://openrouter.ai/api/v1",
    );
    assert_eq!(multi_task_session.tasks, 2);
    assert!(
        !multi_task_session.usage_complete,
        "prior task's unreported wire total_tokens must keep cumulative session usage_complete=false"
    );
}

#[test]
fn multi_task_model_switch_never_retroactively_reprices_earlier_tokens_at_opus_rates() {
    // 1. Task 1 on an Unpriced local model (even with explicit $0.00 provider cost!)
    //    followed by `/model anthropic/claude-opus-4` on Task 2 MUST downgrade cumulative
    //    session OpenRouter savings to `None` and session `PricingProvenance` to `Unpriced`.
    let local_task = TaskUsage {
        prompt_tokens: 200_000,
        completion_tokens: 10_000,
        total_tokens: 210_000,
        cost_usd: Some(0.0),
        cost_complete: true,
        unmetered_attempts: 0,
        token_accounting_complete: true,
    };
    let local_attempt =
        completed_attempt_with_cache("local-qwen-gguf-7b", 200_000, Some(100_000), 10_000);
    let opus_task = TaskUsage {
        prompt_tokens: 10_000,
        completion_tokens: 1_000,
        total_tokens: 11_000,
        cost_usd: Some(0.0),
        cost_complete: true,
        unmetered_attempts: 0,
        token_accounting_complete: true,
    };
    let opus_attempt =
        completed_attempt_with_cache("anthropic/claude-opus-4", 10_000, Some(5_000), 1_000);

    let after_local_then_opus = SessionUsage::default()
        .with_task_attempts_and_shapes(
            &local_task,
            &[local_attempt],
            &[],
            false,
            "http://127.0.0.1:8000/v1",
        )
        .with_task_attempts_and_shapes(
            &opus_task,
            std::slice::from_ref(&opus_attempt),
            &[],
            false,
            "https://openrouter.ai/api/v1",
        );
    assert_eq!(
        after_local_then_opus.openrouter_savings(),
        None,
        "Unpriced earlier task must downgrade cumulative session OpenRouter savings to None"
    );
    assert_eq!(
        after_local_then_opus.pricing_provenance,
        PricingProvenance::Unpriced
    );
    assert_eq!(
        after_local_then_opus
            .pricing_provenance_for("https://openrouter.ai/api/v1", "anthropic/claude-opus-4"),
        PricingProvenance::Unpriced,
        "switching to Opus must never retroactively claim Opus PinnedCatalog provenance for the session"
    );

    // 2. Task 1 on a priced model with `CostProvenance::Unreported` followed by Task 2
    //    with `CostProvenance::ProviderReported(0.0)` on Opus ALSO downgrades to `None` / `Unpriced`.
    let unreported_cost_task = TaskUsage {
        prompt_tokens: 100_000,
        completion_tokens: 2_000,
        total_tokens: 102_000,
        cost_usd: None,
        cost_complete: false,
        unmetered_attempts: 1,
        token_accounting_complete: true,
    };
    let flash_attempt =
        completed_attempt_with_cache("deepseek/deepseek-v4.1-flash", 100_000, Some(40_000), 2_000);
    let unreported_then_opus = SessionUsage::default()
        .with_task_attempts_and_shapes(
            &unreported_cost_task,
            std::slice::from_ref(&flash_attempt),
            &[],
            false,
            "https://openrouter.ai/api/v1",
        )
        .with_task_attempts_and_shapes(
            &opus_task,
            std::slice::from_ref(&opus_attempt),
            &[],
            false,
            "https://openrouter.ai/api/v1",
        );
    assert_eq!(unreported_then_opus.openrouter_savings(), None);
    assert_eq!(
        unreported_then_opus.pricing_provenance,
        PricingProvenance::Unpriced
    );

    // 3. Task 1 on `deepseek/deepseek-v4.1-flash` ($0.27/$0.07/$1.10 per 1M -> $0.0212 saved)
    //    followed by `/model anthropic/claude-opus-4` ($15.00/$1.50/$75.00 per 1M -> $0.1575 saved),
    //    both with explicit `ProviderReported(0.0)`:
    //    each task's tokens are priced STRICTLY at its own attempt catalog rate subtracting its
    //    own `cached_tokens` ($0.0212 + $0.1575 = $0.1787, NEVER $1.50+ at Opus rates!).
    let flash_priced_task = TaskUsage {
        prompt_tokens: 100_000,
        completion_tokens: 2_000,
        total_tokens: 102_000,
        cost_usd: Some(0.0),
        cost_complete: true,
        unmetered_attempts: 0,
        token_accounting_complete: true,
    };
    let flash_shape = crate::api::usage::CallShape {
        prompt_tokens: 100_000,
        completion_tokens: 2_000,
        elapsed_ms: 40_000,
    };
    let opus_shape = crate::api::usage::CallShape {
        prompt_tokens: 10_000,
        completion_tokens: 1_000,
        elapsed_ms: 20_000,
    };
    let flash_only = compute_task_openrouter_savings_from_attempts(
        &flash_priced_task,
        std::slice::from_ref(&flash_attempt),
        &[flash_shape],
        false,
    )
    .expect("flash task savings");
    assert!((flash_only.total_saved_usd - 0.0212).abs() < 1e-6);

    let opus_only = compute_task_openrouter_savings_from_attempts(
        &opus_task,
        std::slice::from_ref(&opus_attempt),
        &[opus_shape],
        false,
    )
    .expect("opus task savings");
    // 5,000 uncached @ $15/1M = $0.0750; 5,000 cached @ $1.50/1M = $0.0075; 1,000 output @ $75/1M = $0.0750 -> $0.1575
    assert!((opus_only.total_saved_usd - 0.1575).abs() < 1e-6);

    let folded_flash_then_opus = SessionUsage::default()
        .with_task_attempts_and_shapes(
            &flash_priced_task,
            &[flash_attempt],
            &[flash_shape],
            false,
            "http://127.0.0.1:8000/v1",
        )
        .with_task_attempts_and_shapes(
            &opus_task,
            &[opus_attempt],
            &[opus_shape],
            false,
            "http://127.0.0.1:8000/v1",
        );
    let combined = folded_flash_then_opus
        .openrouter_savings()
        .expect("both tasks verified in pinned catalog with ProviderReported(0.0)");
    assert_eq!(combined.uncached_input_tokens, 65_000);
    assert_eq!(combined.cached_input_tokens, 45_000);
    assert_eq!(combined.output_tokens, 3_000);
    assert!(
        (combined.total_saved_usd - (0.0212 + 0.1575)).abs() < 1e-6,
        "expected exact per-task sum $0.1787, got {}",
        combined.total_saved_usd
    );
    assert!(combined.multi_model_rates);
    assert!(
        combined
            .summary_line()
            .contains("@ per-task pinned catalog rates"),
        "{}",
        combined.summary_line()
    );
}
