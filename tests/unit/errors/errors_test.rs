use super::*;

// =========================================================================
// is_confirmation_error tests
// =========================================================================

#[test]
fn test_is_confirmation_error_with_selfware_agent_wrapper() {
    // SelfwareError::Agent(AgentError::ConfirmationRequired) wrapped in anyhow
    let err = SelfwareError::Agent(AgentError::ConfirmationRequired {
        tool_name: "shell_exec".to_string(),
    });
    let anyhow_err: anyhow::Error = err.into();
    assert!(
        is_confirmation_error(&anyhow_err),
        "SelfwareError::Agent(ConfirmationRequired) should be detected"
    );
}

#[test]
fn test_is_confirmation_error_with_direct_agent_error() {
    // AgentError::ConfirmationRequired put directly into anyhow (no SelfwareError wrapper)
    let err: anyhow::Error = AgentError::ConfirmationRequired {
        tool_name: "file_write".to_string(),
    }
    .into();
    assert!(
        is_confirmation_error(&err),
        "Direct AgentError::ConfirmationRequired should be detected"
    );
}

#[test]
fn test_is_confirmation_error_plain_anyhow() {
    let err = anyhow::anyhow!("something went wrong");
    assert!(
        !is_confirmation_error(&err),
        "Plain anyhow error should not be a confirmation error"
    );
}

#[test]
fn test_is_confirmation_error_api_error() {
    let err: anyhow::Error = SelfwareError::Api(ApiError::Timeout).into();
    assert!(
        !is_confirmation_error(&err),
        "ApiError::Timeout should not be a confirmation error"
    );
}

#[test]
fn test_is_confirmation_error_tool_error() {
    let err: anyhow::Error = SelfwareError::Tool(ToolError::NotFound {
        name: "missing_tool".to_string(),
    })
    .into();
    assert!(
        !is_confirmation_error(&err),
        "ToolError should not be a confirmation error"
    );
}

#[test]
fn test_is_confirmation_error_safety_error() {
    let err: anyhow::Error = SelfwareError::Safety(SafetyError::BlockedPath {
        path: "/etc/passwd".to_string(),
    })
    .into();
    assert!(
        !is_confirmation_error(&err),
        "SafetyError should not be a confirmation error"
    );
}

#[test]
fn test_is_confirmation_error_safety_blocked_path() {
    // SafetyError variants should not be detected as confirmation errors
    let err: anyhow::Error = SelfwareError::Safety(SafetyError::BlockedPath {
        path: "/etc/shadow".to_string(),
    })
    .into();
    assert!(
        !is_confirmation_error(&err),
        "SafetyError::BlockedPath is not the agent-level confirmation error"
    );
}

#[test]
fn test_is_confirmation_error_other_agent_errors() {
    let cases: Vec<AgentError> = vec![
        AgentError::IterationLimit { limit: 10 },
        AgentError::StepTimeout { seconds: 30 },
        AgentError::Cancelled,
        AgentError::MissingSystemPrompt,
        AgentError::Panic("oops".to_string()),
        AgentError::InvalidStateTransition {
            from: "A".to_string(),
            to: "B".to_string(),
        },
    ];
    for agent_err in cases {
        let display = format!("{}", agent_err);
        let err: anyhow::Error = agent_err.into();
        assert!(
            !is_confirmation_error(&err),
            "AgentError '{}' should not be a confirmation error",
            display
        );
    }
}

// =========================================================================
// get_exit_code tests
// =========================================================================

#[test]
fn test_exit_code_confirmation_required_via_selfware_wrapper() {
    let err: anyhow::Error = SelfwareError::Agent(AgentError::ConfirmationRequired {
        tool_name: "shell_exec".to_string(),
    })
    .into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_CONFIRMATION_REQUIRED,
        "ConfirmationRequired should yield exit code 6"
    );
}

#[test]
fn test_exit_code_confirmation_required_direct() {
    let err: anyhow::Error = AgentError::ConfirmationRequired {
        tool_name: "git_push".to_string(),
    }
    .into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_CONFIRMATION_REQUIRED,
        "Direct AgentError::ConfirmationRequired should yield exit code 6"
    );
}

#[test]
fn test_exit_code_config_error() {
    let err: anyhow::Error = SelfwareError::Config("missing API key".to_string()).into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_CONFIG_ERROR,
        "Config error should yield exit code 2"
    );
}

#[test]
fn test_exit_code_api_error_wrapped() {
    let err: anyhow::Error =
        SelfwareError::Api(ApiError::Authentication("bad key".to_string())).into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_API_ERROR,
        "Api error should yield exit code 4"
    );
}

#[test]
fn test_exit_code_api_error_direct() {
    // ApiError placed directly into anyhow (not wrapped in SelfwareError)
    let err: anyhow::Error = ApiError::Timeout.into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_API_ERROR,
        "Direct ApiError should yield exit code 4"
    );
}

#[test]
fn test_exit_code_safety_error_wrapped() {
    let err: anyhow::Error = SelfwareError::Safety(SafetyError::BlockedCommand {
        command: "rm -rf /".to_string(),
        reason: "dangerous".to_string(),
    })
    .into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_SAFETY_ERROR,
        "Safety error should yield exit code 5"
    );
}

#[test]
fn test_exit_code_safety_error_direct() {
    let err: anyhow::Error = SafetyError::SecretDetected {
        finding: "AWS key".to_string(),
    }
    .into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_SAFETY_ERROR,
        "Direct SafetyError should yield exit code 5"
    );
}

#[test]
fn test_exit_code_agent_error_non_confirmation() {
    // Non-confirmation AgentError should yield generic EXIT_ERROR
    let err: anyhow::Error = SelfwareError::Agent(AgentError::IterationLimit { limit: 50 }).into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_ERROR,
        "Non-confirmation agent error should yield exit code 1"
    );
}

#[test]
fn test_exit_code_tool_error() {
    let err: anyhow::Error = SelfwareError::Tool(ToolError::Execution {
        name: "shell_exec".to_string(),
        message: "command not found".to_string(),
    })
    .into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_ERROR,
        "Tool error should yield exit code 1"
    );
}

#[test]
fn test_exit_code_session_error() {
    let err: anyhow::Error =
        SelfwareError::Session(SessionError::CheckpointSave("disk full".to_string())).into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_ERROR,
        "Session error should yield exit code 1"
    );
}

#[test]
fn test_exit_code_internal_error() {
    let err: anyhow::Error = SelfwareError::Internal("unexpected state".to_string()).into();
    assert_eq!(
        get_exit_code(&err),
        EXIT_ERROR,
        "Internal error should yield exit code 1"
    );
}

#[test]
fn test_exit_code_plain_anyhow_default() {
    // A plain anyhow error with no recognizable keywords falls back to EXIT_ERROR
    let err = anyhow::anyhow!("something completely unexpected happened");
    assert_eq!(
        get_exit_code(&err),
        EXIT_ERROR,
        "Unrecognized plain anyhow error should yield exit code 1"
    );
}

#[test]
fn test_exit_code_string_fallback_config() {
    // Plain anyhow with "config" in the message triggers string fallback
    let err = anyhow::anyhow!("config file not found");
    assert_eq!(
        get_exit_code(&err),
        EXIT_CONFIG_ERROR,
        "String containing 'config' should fallback to exit code 2"
    );
}

#[test]
fn test_exit_code_string_fallback_api_error() {
    let err = anyhow::anyhow!("api error: rate limited");
    assert_eq!(
        get_exit_code(&err),
        EXIT_API_ERROR,
        "String containing 'api error' should fallback to exit code 4"
    );
}

#[test]
fn test_exit_code_string_fallback_network() {
    let err = anyhow::anyhow!("network connection refused");
    assert_eq!(
        get_exit_code(&err),
        EXIT_API_ERROR,
        "String containing 'network' should fallback to exit code 4"
    );
}

#[test]
fn test_exit_code_string_fallback_safety() {
    let err = anyhow::anyhow!("safety violation detected");
    assert_eq!(
        get_exit_code(&err),
        EXIT_SAFETY_ERROR,
        "String containing 'safety' should fallback to exit code 5"
    );
}

#[test]
fn test_exit_code_string_fallback_blocked() {
    let err = anyhow::anyhow!("operation blocked by policy");
    assert_eq!(
        get_exit_code(&err),
        EXIT_SAFETY_ERROR,
        "String containing 'blocked' should fallback to exit code 5"
    );
}

#[test]
fn test_exit_code_constants() {
    assert_eq!(EXIT_SUCCESS, 0);
    assert_eq!(EXIT_ERROR, 1);
    assert_eq!(EXIT_CONFIG_ERROR, 2);
    assert_eq!(EXIT_API_ERROR, 4);
    assert_eq!(EXIT_SAFETY_ERROR, 5);
    assert_eq!(EXIT_CONFIRMATION_REQUIRED, 6);
}

// =========================================================================
// Shutdown-reason → typed cancellation error (one shared mapping)
// =========================================================================

#[test]
fn shutdown_reason_maps_sigterm_to_terminated_exit_143() {
    let err = AgentError::from_shutdown_reason(Some(crate::ShutdownReason::SignalTerminate));
    assert!(matches!(err, AgentError::Terminated(ref s) if s == "SIGTERM"));
    assert_eq!(get_exit_code(&anyhow::Error::from(err)), 143);
}

#[test]
fn shutdown_reason_maps_internal_timeout_to_cancelled_with_reason() {
    // CT-9: Internal timeout maps to EXIT_ERROR (1); EXIT_INTERRUPTED (130) is reserved
    // strictly for external POSIX SIGINT / user Ctrl+C interrupts.
    let err = AgentError::from_shutdown_reason(Some(crate::ShutdownReason::Timeout));
    assert!(matches!(err, AgentError::CancelledWithReason(ref s) if s == "timeout"));
    assert_eq!(get_exit_code(&anyhow::Error::from(err)), EXIT_ERROR);
}

#[test]
fn only_user_interrupt_or_no_latch_maps_to_bare_cancelled() {
    for reason in [Some(crate::ShutdownReason::UserInterrupt), None] {
        let err = AgentError::from_shutdown_reason(reason);
        assert!(
            matches!(err, AgentError::Cancelled),
            "{reason:?} must be a user cancel"
        );
        assert_eq!(err.to_string(), "Task cancelled by user");
    }
}

// =========================================================================
// Provider context-overflow classification
// =========================================================================

/// Real-shaped provider bodies for "the prompt does not fit the window".
const OVERFLOW_BODIES: &[(u16, &str)] = &[
    // OpenAI / DeepSeek
    (
        400,
        r#"{"error":{"message":"This model's maximum context length is 8192 tokens. However, your messages resulted in 9000 tokens (including 200 in the functions). Please reduce the length of the messages or functions.","type":"invalid_request_error","param":"messages","code":"context_length_exceeded"}}"#,
    ),
    // OpenAI newer wording
    (
        400,
        r#"{"error":{"message":"Your input exceeds the context window of this model. Please adjust your input and try again.","code":"context_length_exceeded"}}"#,
    ),
    // vLLM
    (
        400,
        r#"{"object":"error","message":"This model's maximum context length is 32768 tokens. However, you requested 40035 tokens (39035 in the messages, 1000 in the completion). Please reduce the length of the messages or completion.","type":"BadRequestError","code":400}"#,
    ),
    // SGLang
    (
        400,
        r#"{"object":"error","message":"The input (40000 tokens) is longer than the model's context length (32768 tokens).","type":"BadRequestError","code":400}"#,
    ),
    // llama.cpp server
    (
        400,
        r#"{"error":{"code":400,"message":"the request exceeds the available context size, try increasing it","type":"exceed_context_size_error","n_prompt_tokens":9000,"n_ctx":8192}}"#,
    ),
    // Ollama
    (
        400,
        r#"{"error":"input length exceeds maximum context length"}"#,
    ),
    // OpenRouter
    (
        400,
        r#"{"error":{"message":"This endpoint's maximum context length is 131072 tokens. However, you requested about 140000 tokens (138000 of text input, 2000 in the output). Please reduce the length of either one.","code":400}}"#,
    ),
    // Anthropic-style
    (
        400,
        r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#,
    ),
    (
        413,
        r#"{"type":"error","error":{"type":"request_too_large","message":"Request exceeds the maximum allowed number of bytes."}}"#,
    ),
    // TGI
    (
        422,
        r#"{"error":"Input validation error: `inputs` tokens + `max_new_tokens` must be <= 4096. Given: 4000 `inputs` tokens and 512 `max_new_tokens`","error_type":"validation"}"#,
    ),
    // Bare 413 with no body (proxy-level payload limit)
    (413, ""),
];

#[test]
fn provider_context_overflow_bodies_are_classified() {
    for (status, body) in OVERFLOW_BODIES {
        assert!(
            is_provider_context_overflow(*status, body),
            "HTTP {status} must classify as context overflow: {body}"
        );
        let err: anyhow::Error = ApiError::HttpStatus {
            status: *status,
            message: body.to_string(),
        }
        .into();
        assert!(is_context_overflow_error(&err), "{status}: {body}");
    }
}

#[test]
fn genuine_client_errors_are_not_context_overflow() {
    let genuine: &[(u16, &str)] = &[
        (
            400,
            r#"{"error":{"message":"Invalid value for 'temperature': must be <= 2","type":"invalid_request_error"}}"#,
        ),
        (
            400,
            r#"{"error":{"message":"The model `gpt-9` does not exist","code":"model_not_found"}}"#,
        ),
        (
            400,
            r#"{"error":"messages with role 'tool' must immediately follow an assistant message with 'tool_calls'"}"#,
        ),
        (400, ""),
        (
            422,
            r#"{"detail":[{"loc":["body","messages"],"msg":"field required"}]}"#,
        ),
        // Auth / not found / rate limit are never overflow, whatever the body says.
        (401, "maximum context length is 8192 tokens"),
        (403, "prompt is too long"),
        (404, "context_length_exceeded"),
        (
            429,
            "Rate limit reached: too many tokens per minute; context_length_exceeded",
        ),
        (500, "maximum context length"),
    ];
    for (status, body) in genuine {
        assert!(
            !is_provider_context_overflow(*status, body),
            "HTTP {status} must NOT classify as context overflow: {body}"
        );
    }
}

#[test]
fn context_overflow_is_found_through_anyhow_context() {
    let err = anyhow::Error::from(ApiError::ContextOverflow("too big".into()))
        .context("Streaming failed. Non-streaming fallback request also failed");
    assert!(is_context_overflow_error(&err));
    let plain: anyhow::Error = ApiError::Timeout.into();
    assert!(!is_context_overflow_error(&plain));
}

#[test]
fn reasoning_only_long_call_message_names_the_reasoning() {
    let msg = ApiError::ReasoningOnlyLongCall {
        elapsed_ms: 400_000,
        reasoning_chars: 1234,
    }
    .to_string();
    assert!(msg.contains("400000ms"), "{msg}");
    assert!(msg.contains("1234 reasoning chars"), "{msg}");
    assert!(!msg.contains("no reasoning"), "{msg}");
}

// =========================================================================
// process_exit_code: one mapping for the process exit and `exit_status`
// =========================================================================

#[test]
fn process_exit_code_maps_errors_like_get_exit_code() {
    let cancelled: anyhow::Result<()> = Err(AgentError::Cancelled.into());
    // Non-SIGINT cancellation (`shutdown == None`) exits 1 (`EXIT_ERROR`), never 130.
    assert_eq!(process_exit_code(&cancelled, None), EXIT_ERROR);
    assert_eq!(
        process_exit_code(&cancelled, Some(crate::ShutdownReason::Timeout)),
        EXIT_ERROR
    );
    // Genuine SIGINT (`ShutdownReason::UserInterrupt`) exits 130 (`EXIT_INTERRUPTED`).
    assert_eq!(
        process_exit_code(&cancelled, Some(crate::ShutdownReason::UserInterrupt)),
        EXIT_INTERRUPTED
    );
    assert_eq!(
        process_exit_code(&cancelled, Some(crate::ShutdownReason::SignalTerminate)),
        EXIT_TERMINATED
    );
    let terminated: anyhow::Result<()> = Err(AgentError::Terminated("SIGTERM".into()).into());
    assert_eq!(process_exit_code(&terminated, None), EXIT_TERMINATED);
    let generic: anyhow::Result<()> = Err(anyhow::anyhow!("boom"));
    assert_eq!(process_exit_code(&generic, None), EXIT_ERROR);
    // An error's own code wins over a concurrent shutdown signal, exactly as
    // `main` exits.
    assert_eq!(
        process_exit_code(&generic, Some(crate::ShutdownReason::SignalTerminate)),
        EXIT_ERROR
    );
}

#[test]
fn process_exit_code_reports_the_shutdown_signal_on_ok() {
    let ok: anyhow::Result<()> = Ok(());
    assert_eq!(process_exit_code(&ok, None), EXIT_SUCCESS);
    assert_eq!(
        process_exit_code(&ok, Some(crate::ShutdownReason::SignalTerminate)),
        143
    );
    assert_eq!(
        process_exit_code(&ok, Some(crate::ShutdownReason::UserInterrupt)),
        130
    );
    assert_eq!(
        process_exit_code(&ok, Some(crate::ShutdownReason::Timeout)),
        EXIT_ERROR
    );

    let timeout_api_err: anyhow::Result<()> =
        Err(ApiError::ShutdownRequested("wall-clock timeout".into()).into());
    assert_eq!(
        process_exit_code(&timeout_api_err, Some(crate::ShutdownReason::Timeout)),
        EXIT_ERROR
    );
    assert_eq!(
        process_exit_code(&timeout_api_err, Some(crate::ShutdownReason::UserInterrupt)),
        EXIT_INTERRUPTED
    );

    let timeout_agent_err: anyhow::Result<()> =
        Err(AgentError::CancelledWithReason("timeout".into()).into());
    assert_eq!(process_exit_code(&timeout_agent_err, None), EXIT_ERROR);
}

/// A user interrupt is its own outcome, never `failed`; SIGTERM is
/// `terminated`; the internal wall-clock timeout and ordinary errors fail.
#[test]
fn run_end_classifies_interrupt_terminate_and_failure() {
    use crate::ShutdownReason;
    let ok: anyhow::Result<()> = Ok(());
    assert_eq!(RunEnd::classify(&ok, None), RunEnd::Completed);
    assert_eq!(
        RunEnd::classify(&ok, Some(ShutdownReason::UserInterrupt)),
        RunEnd::Interrupted
    );
    assert_eq!(
        RunEnd::classify(&ok, Some(ShutdownReason::SignalTerminate)),
        RunEnd::Terminated
    );
    assert_eq!(
        RunEnd::classify(&ok, Some(ShutdownReason::Timeout)),
        RunEnd::Failed
    );

    let non_sigint_cases: Vec<(anyhow::Error, RunEnd)> = vec![
        (AgentError::Cancelled.into(), RunEnd::Failed),
        (
            anyhow::Error::from(AgentError::Cancelled).context("while running"),
            RunEnd::Failed,
        ),
        (
            SelfwareError::Agent(AgentError::Cancelled).into(),
            RunEnd::Failed,
        ),
        (SelfwareError::Interrupted.into(), RunEnd::Interrupted),
        (
            AgentError::Terminated("SIGTERM".into()).into(),
            RunEnd::Terminated,
        ),
        (
            AgentError::CancelledWithReason("timeout".into()).into(),
            RunEnd::Failed,
        ),
        (anyhow::anyhow!("something broke"), RunEnd::Failed),
    ];
    for (e, expected) in non_sigint_cases {
        let label = format!("{e:#}");
        let result: anyhow::Result<()> = Err(e);
        assert_eq!(RunEnd::classify(&result, None), expected, "{label}");
    }
    for sigint_cancelled in [
        anyhow::Error::from(AgentError::Cancelled),
        anyhow::Error::from(AgentError::Cancelled).context("while running"),
        SelfwareError::Agent(AgentError::Cancelled).into(),
    ] {
        let label = format!("{sigint_cancelled:#}");
        let result: anyhow::Result<()> = Err(sigint_cancelled);
        assert_eq!(
            RunEnd::classify(&result, Some(ShutdownReason::UserInterrupt)),
            RunEnd::Interrupted,
            "{label}"
        );
    }
    assert_eq!(RunEnd::Completed.as_str(), "completed");
    assert_eq!(RunEnd::Failed.as_str(), "failed");
    assert_eq!(RunEnd::Interrupted.as_str(), "interrupted");
    assert_eq!(RunEnd::Terminated.as_str(), "terminated");
}

#[test]
fn shutdown_during_a_provider_call_is_an_interrupt_not_a_failure() {
    use crate::ShutdownReason;

    // Live (0.9.2): Ctrl-C (SIGINT -> UserInterrupt) during the planning stream
    // surfaces as a typed ShutdownRequested and exits 130 (`Interrupted`).
    // Without `UserInterrupt` (programmatic shutdown / non-SIGINT), it fails closed with exit 1.
    let err: anyhow::Result<()> = Err(SelfwareError::Api(ApiError::ShutdownRequested(
        "Shutdown requested during provider stream".into(),
    ))
    .into());
    assert_eq!(
        RunEnd::classify(&err, Some(ShutdownReason::UserInterrupt)),
        RunEnd::Interrupted
    );
    assert_eq!(
        process_exit_code(&err, Some(ShutdownReason::UserInterrupt)),
        EXIT_INTERRUPTED
    );
    assert_eq!(RunEnd::classify(&err, None), RunEnd::Failed);
    assert_eq!(process_exit_code(&err, None), EXIT_ERROR);

    // A bare ApiError (as the client returns it) classifies the same.
    let bare: anyhow::Result<()> = Err(ApiError::ShutdownRequested("x".into()).into());
    assert_eq!(
        RunEnd::classify(&bare, Some(ShutdownReason::UserInterrupt)),
        RunEnd::Interrupted
    );
    assert_eq!(
        process_exit_code(&bare, Some(ShutdownReason::UserInterrupt)),
        EXIT_INTERRUPTED
    );
    assert_eq!(RunEnd::classify(&bare, None), RunEnd::Failed);
    assert_eq!(process_exit_code(&bare, None), EXIT_ERROR);

    // A real network error is still a failure (exit 4) even under SIGINT.
    let net: anyhow::Result<()> = Err(ApiError::Network("connection reset".into()).into());
    assert_eq!(
        RunEnd::classify(&net, Some(ShutdownReason::UserInterrupt)),
        RunEnd::Failed
    );
    assert_eq!(
        process_exit_code(&net, Some(ShutdownReason::UserInterrupt)),
        EXIT_API_ERROR
    );
}

#[test]
fn rust_run_end_and_exit_code_match_lean_formal_table() {
    use crate::ShutdownReason;

    let raw = include_str!("../../../formal/supervision_table.json");
    let rows: Vec<[String; 3]> =
        serde_json::from_str(raw).expect("formal/supervision_table.json must parse");

    let mut checked = 0usize;
    for [state_key, shutdown_key, expected] in &rows {
        let Some(input_name) = state_key.strip_prefix("run_end:") else {
            continue;
        };
        let shutdown = match shutdown_key.as_str() {
            "none" => None,
            "user_interrupt" => Some(ShutdownReason::UserInterrupt),
            "signal_terminate" => Some(ShutdownReason::SignalTerminate),
            "timeout" => Some(ShutdownReason::Timeout),
            other => panic!("unknown shutdown key in formal table: {other}"),
        };
        let result: anyhow::Result<()> = match input_name {
            "ok" => Ok(()),
            "err:cancelled" => Err(AgentError::Cancelled.into()),
            "err:cancelled_with_reason" => {
                Err(AgentError::CancelledWithReason("timeout".into()).into())
            }
            "err:terminated" => Err(AgentError::Terminated("SIGTERM".into()).into()),
            "err:selfware_interrupted" => Err(SelfwareError::Interrupted.into()),
            "err:shutdown_api" => Err(ApiError::ShutdownRequested("shutdown".into()).into()),
            "err:config" => Err(SelfwareError::Config("bad config".into()).into()),
            "err:api" => Err(ApiError::Network("conn reset".into()).into()),
            "err:safety" => Err(SafetyError::BlockedCommand {
                command: "rm -rf /".into(),
                reason: "blocked".into(),
            }
            .into()),
            "err:confirmation" => Err(AgentError::ConfirmationRequired {
                tool_name: "shell_exec".into(),
            }
            .into()),
            "err:other" => Err(anyhow::anyhow!("unexpected failure")),
            other => panic!("unknown run_end input in formal table: {other}"),
        };

        let run_end = RunEnd::classify(&result, shutdown);
        let code = process_exit_code(&result, shutdown);
        let actual = format!("{}:{code}", run_end.as_str());
        assert_eq!(
            &actual, expected,
            "Lean/Rust RunEnd + exit_code mismatch for ({state_key}, {shutdown_key})"
        );
        checked += 1;
    }

    assert_eq!(
        checked, 44,
        "expected all 44 Lean run_end rows to be checked"
    );
}

/// Conformance for `formal/CliVerdictSemanticsBounds.lean` (C1-C3): the
/// six-outcome exit-code classification, checked against the real
/// `RunEnd::classify` + `process_exit_code` path. C2 (timeout exits 1,
/// never the 130 interrupt code) is the CT-9 fix pinned by the table.
#[test]
fn cli_verdict_exit_codes_match_lean_formal_table() {
    use crate::ShutdownReason;

    #[derive(serde::Deserialize)]
    struct Row {
        outcome: String,
        exit: u8,
    }

    let raw = include_str!("../../../formal/cli_verdict_table.json");
    let rows: Vec<Row> =
        serde_json::from_str(raw).expect("formal/cli_verdict_table.json must parse");
    assert_eq!(rows.len(), 6, "expected all 6 Lean exit-code rows");

    for row in &rows {
        let name = row
            .outcome
            .strip_prefix("CliVerdictSemantics.RunEnd.")
            .unwrap_or_else(|| panic!("unexpected outcome name: {}", row.outcome));
        let (result, shutdown): (anyhow::Result<()>, Option<ShutdownReason>) = match name {
            "completed" => (Ok(()), None),
            "failed" => (Err(anyhow::anyhow!("unexpected failure")), None),
            "interrupted" => (Err(SelfwareError::Interrupted.into()), None),
            "timedOut" => (Ok(()), Some(ShutdownReason::Timeout)),
            "budgetError" => (
                Err(crate::config::BudgetValidationError::new(
                    "max_budget_tokens",
                    "explicit zero cap",
                )
                .into()),
                None,
            ),
            "configError" => (Err(SelfwareError::Config("bad config".into()).into()), None),
            other => panic!("unknown outcome in formal table: {other}"),
        };

        let code = process_exit_code(&result, shutdown);
        assert_eq!(
            code, row.exit,
            "Lean/Rust exit-code mismatch for outcome {name}"
        );

        // C1: exit 0 happens for exactly one outcome.
        if name != "completed" {
            assert_ne!(code, 0, "non-completed outcome {name} exited 0");
        }
        // C2: a timeout is never reported as a user interrupt.
        if name == "timedOut" {
            assert_eq!(code, EXIT_ERROR, "wall-clock timeout must exit EXIT_ERROR");
            assert_ne!(code, EXIT_INTERRUPTED, "timeout reported as interrupt");
        }
    }
}

#[test]
fn wrapped_selfware_api_and_agent_errors_unwrap_through_helpers() {
    let wrapped_overflow = anyhow::Error::from(SelfwareError::Api(ApiError::ContextOverflow(
        "exceeded 128k".into(),
    )))
    .context("outer layer");
    assert!(is_context_overflow_error(&wrapped_overflow));

    let wrapped_reasoning =
        anyhow::Error::from(SelfwareError::Api(ApiError::ReasoningBudgetExhausted {
            reasoning_chars: 4096,
            retry: Some("retried once".into()),
        }))
        .context("outer layer");
    assert_eq!(
        reasoning_budget_exhaustion(&wrapped_reasoning),
        Some((4096, Some("retried once".into())))
    );

    let wrapped_gateway = anyhow::Error::from(SelfwareError::Api(ApiError::GatewayTimeout {
        status: 503,
        elapsed_secs: 300,
        detail: "ngrok gateway error ERR_NGROK_3004".into(),
    }))
    .context("outer layer");
    assert!(is_gateway_timeout_error(&wrapped_gateway));
    assert!(!is_gateway_timeout_error(&wrapped_overflow));

    let wrapped_truncated = anyhow::Error::from(SelfwareError::Api(ApiError::Parse(
        "stream ended before an accepted terminal indication (no [DONE], no finish_reason): truncated after 2 content chars / 910 reasoning chars / 0 tool call(s)".into(),
    )))
    .context("outer layer");
    assert!(is_stream_truncated_error(&wrapped_truncated));
    assert!(!is_stream_truncated_error(&wrapped_gateway));
}

#[test]
fn broken_output_pipe_maps_to_exit_141_without_misclassifying_generic_io_errors() {
    let broken = map_output_io_error(std::io::Error::new(
        std::io::ErrorKind::BrokenPipe,
        "broken pipe",
    ))
    .context("writing headless stdout");
    assert!(is_broken_output_pipe_error(&broken));
    assert_eq!(
        get_exit_code(&broken),
        crate::output::BROKEN_PIPE_EXIT_CODE as u8
    );
    assert_eq!(get_exit_code(&broken), 141);
    let broken_res: anyhow::Result<()> = Err(broken);
    assert_eq!(process_exit_code(&broken_res, None), 141);

    let enospc =
        map_output_io_error(std::io::Error::other("No space left on device")).context("flush");
    assert!(!is_broken_output_pipe_error(&enospc));
    assert_eq!(get_exit_code(&enospc), EXIT_ERROR);
}
