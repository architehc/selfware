//! Unit tests for selfware modules
//!
//! These tests cover individual components without network I/O.

mod cli;
mod device_loop_acceptance_test;
mod formal_top4_test;
mod test_agent;
mod test_api;
mod test_cognitive;
mod test_config;
mod test_context;
mod test_error_paths;
mod test_file_extended;
mod test_git;
mod test_regex_check;
mod test_safety;
mod test_tools;
mod v0920_acceptance_test;

mod errors {
    pub mod errors_test {
        use selfware::config::BudgetValidationError;
        use selfware::errors::{process_exit_code, SelfwareError, EXIT_ERROR, EXIT_INTERRUPTED};
        use selfware::ShutdownReason;

        #[test]
        fn cli_verdict_exit_codes_match_lean_formal_table() {
            #[derive(serde::Deserialize)]
            struct Row {
                outcome: String,
                exit: u8,
            }

            let raw = include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/formal/cli_verdict_table.json"
            ));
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
                        Err(
                            BudgetValidationError::new("max_budget_tokens", "explicit zero cap")
                                .into(),
                        ),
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
                if name != "completed" {
                    assert_ne!(code, 0, "non-completed outcome {name} exited 0");
                }
                if name == "timedOut" {
                    assert_eq!(code, EXIT_ERROR, "wall-clock timeout must exit EXIT_ERROR");
                    assert_ne!(code, EXIT_INTERRUPTED, "timeout reported as interrupt");
                }
            }
        }
    }
}
