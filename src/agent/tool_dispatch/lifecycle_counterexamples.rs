//! Classification counterexamples, and the lifecycle tests that check the
//! dispatcher actually acts on them.
//!
//! Four defects reached live container runs after unit assertions passed,
//! because the units checked classification in isolation while the damage was
//! done downstream — a read-only command marked mutating advances
//! `mutation_sequence`, which makes the verification that just passed look
//! stale, which blocks a correct completion.
//!
//! The first half of this file is the classifier half. It is worth having, but
//! an earlier revision of it claimed to be more: a helper named
//! `advances_mutation_sequence` whose body was `tool_call_is_mutating(..)`.
//! That asserts what a function RETURNS, not what the agent DOES with the
//! answer. Every one of those tests would pass against a dispatcher that
//! computed the classification and threw it away, never incremented a counter,
//! and never consulted the gate — which is the defect class they were written
//! to catch.
//!
//! The second half (`agent_lifecycle`) builds a real `Agent`, drives real tool
//! calls through the real dispatch accounting, and asserts on the counters, the
//! completion gate's actual verdict, and what survives a checkpoint round trip.

use super::helpers::{
    has_file_redirect, shell_command_is_observational, shell_command_is_verification,
};
use super::tool_call_is_mutating;
use serde_json::json;

fn shell(command: &str) -> serde_json::Value {
    json!({ "command": command })
}

/// Classification only. Named for what it checks: whether the dispatcher would
/// SEE this command as an edit. Whether it then acts on that is the subject of
/// the `agent_lifecycle` tests below, which are the ones that can fail when the
/// accounting breaks.
fn classified_as_mutating(command: &str) -> bool {
    tool_call_is_mutating("shell_exec", &shell(command))
}

#[test]
fn running_tests_does_not_look_like_an_edit() {
    // Finding 1. `read_only_prefixes` carried `python -m pytest` but not
    // `python3 -m unittest`, and the test-script check keyed on a path ending
    // in `.py`, which `-m unittest` is not. Running the suite therefore
    // advanced mutation_sequence; the moment the model passed its tests and
    // declared completion, the gate saw a mutation AFTER the verification and
    // refused with StaleVerification.
    for command in [
        "python3 -m unittest test_calculator.py",
        "python -m unittest discover",
        "python3 -m unittest",
        "python3 -m pytest -q",
        "pytest -q",
        "npm test",
        "cargo test --lib",
        "go test ./...",
    ] {
        assert!(
            !classified_as_mutating(command),
            "`{command}` runs tests; treating it as a mutation makes the \
             verification that just passed look stale"
        );
        assert!(
            shell_command_is_verification(command),
            "`{command}` must still count AS verification"
        );
    }
}

#[test]
fn inspecting_the_tree_does_not_look_like_an_edit() {
    // Finding 2. `find . -name 'Cargo.toml' 2>/dev/null` contains `>`, and the
    // redirect check saw a file write. Asking a question about the repository
    // advanced the mutation sequence and blocked completion.
    for command in [
        "find . -name 'Cargo.toml' 2>/dev/null",
        "ls -la 2>/dev/null",
        "grep -r needle src 2>/dev/null",
        "cat calculator.py",
        "git status",
        "pwd",
    ] {
        assert!(
            !has_file_redirect(command),
            "`{command}` writes nothing; 2>/dev/null and friends are not file writes"
        );
        assert!(
            !classified_as_mutating(command),
            "`{command}` only inspects, so it must not advance the mutation sequence"
        );
        assert!(
            shell_command_is_observational(command),
            "`{command}` should read as observational"
        );
    }
}

#[test]
fn a_real_write_still_looks_like_an_edit() {
    // The asymmetry that makes the two tests above safe. If these stopped
    // counting, a genuine edit could slip past the staleness check entirely,
    // which is the far more dangerous direction.
    for command in [
        "echo hi > note.txt",
        "printf 'x' >> log.txt",
        "sed -i s/a/b/ src/a.rs",
        "rm -f scratch.txt",
        "mv a.py b.py",
    ] {
        assert!(
            classified_as_mutating(command),
            "`{command}` changes the tree and must advance the mutation sequence"
        );
    }
    assert!(has_file_redirect("echo hi > note.txt"));
    assert!(has_file_redirect("cat a >> b"));
}

#[test]
fn a_command_that_both_tests_and_writes_counts_as_a_mutation() {
    // Uncertainty resolves toward "an edit happened": missing a write is worse
    // than an extra staleness check.
    for command in [
        "python3 fix.py && python3 -m unittest",
        "pytest > results.txt",
    ] {
        assert!(
            classified_as_mutating(command),
            "`{command}` may have written; it must advance the sequence"
        );
    }
}

#[test]
fn a_background_job_is_a_separate_command_and_a_descriptor_is_not() {
    // A bare `&` was never a separator, because splitting on it would have
    // wrecked `2>&1`. The cost was that a read-only prefix vouched for whatever
    // followed the `&`.
    for command in [
        "ls & python3 fix.py",
        "cat notes.txt & sed -i s/a/b/ src/a.rs",
        "pwd & rm -rf build",
    ] {
        assert!(
            classified_as_mutating(command),
            "`{command}` backgrounds one job and runs another that writes; the \
             read-only half must not vouch for the other"
        );
    }

    // The reason the naive fix was wrong. These must stay single commands.
    for command in [
        "cargo test 2>&1",
        "python3 -m unittest 2>&1",
        "grep -r needle src 2>&1",
    ] {
        assert!(
            !classified_as_mutating(command),
            "`2>&1` duplicates a descriptor and writes no file; `{command}` \
             must not read as an edit"
        );
    }
}

#[test]
fn a_read_only_verb_with_a_mutating_option_is_still_an_edit() {
    // `find` is on the read-only prefix list, and these options write anyway.
    // Phi's observer already rejected them; the dispatcher accepted them, so
    // the same command was an edit to one and not to the other.
    for command in [
        "find . -name '*.tmp' -delete",
        "find . -name '*.pyc' -exec rm {} ;",
        "find build -type f -execdir rm {} +",
    ] {
        assert!(
            classified_as_mutating(command),
            "`{command}` deletes files despite starting with a read-only verb"
        );
        assert!(
            crate::phi::observer::command_may_mutate(command),
            "`{command}` must read the same way to Phi as to the dispatcher"
        );
    }

    // A plain search still must not.
    for command in ["find . -name '*.rs'", "find src -type d"] {
        assert!(
            !classified_as_mutating(command),
            "`{command}` only searches"
        );
        assert!(
            !crate::phi::observer::command_may_mutate(command),
            "`{command}` must not inflate Phi's unrecorded-mutation count"
        );
    }
}

#[test]
fn the_dispatcher_and_phi_split_commands_the_same_way() {
    // They kept separate splitters, and the second was the naive one the first
    // had already been fixed for: a pipe inside a quoted argument.
    let quoted_pipe = "jq '.nodes | length' graph.json";
    assert_eq!(
        super::helpers::split_shell_segments(quoted_pipe).len(),
        1,
        "a pipe inside quotes is an argument, not an operator"
    );
    assert!(
        !crate::phi::observer::command_may_mutate(quoted_pipe),
        "`{quoted_pipe}` reads a file and prints a number"
    );

    for command in [
        "cargo build && ./run.sh",
        "make; make install",
        "cat f | tee out.txt",
        "ls -la\npython3 fix.py",
        "echo hi\r\npython3 fix.py",
    ] {
        assert!(
            super::helpers::split_shell_segments(command).len() > 1,
            "`{command}` is a compound command and must split"
        );
    }
}

#[test]
fn newline_chains_and_command_substitutions_never_hide_behind_observational_prefixes() {
    for command in [
        "ls -la\npython3 fix.py",
        "echo hi\npython3 fix.py",
        "echo hi\nbash deploy.sh",
        "cd /tmp\npython3 fix.py",
        "ls -la\r\npython3 fix.py",
        "echo $(python3 fix.py)",
        "ls `python3 fix.py`",
        "echo \"$(python3 fix.py &)\"",
        "echo \"`python3 fix.py &`\"",
        "echo \"it's $(python3 fix.py)\"",
    ] {
        assert!(
            !shell_command_is_observational(command),
            "`{command}` executes a second command or substitution and must not be observational"
        );
        assert!(
            classified_as_mutating(command),
            "`{command}` must advance the mutation sequence"
        );
    }

    // Operators inside `$(...)` or backticks stay inside that segment rather
    // than splitting the outer command into misleading fragments.
    assert_eq!(
        super::helpers::split_shell_segments("echo \"$(python3 fix.py &)\""),
        vec!["echo \"$(python3 fix.py &)\"".to_string()]
    );
    assert_eq!(
        super::helpers::split_shell_segments("ls `python3 fix.py &`"),
        vec!["ls `python3 fix.py &`".to_string()]
    );

    // Single-quoted `$(...)` and backticks are literal text in Bourne shell.
    for literal in ["echo '$(python3 fix.py)'", "echo '`python3 fix.py`'"] {
        assert!(
            shell_command_is_observational(literal),
            "`{literal}` prints literal single-quoted text and stays observational"
        );
        assert!(!classified_as_mutating(literal));
    }
}

#[test]
fn escaped_cr_before_lf_and_process_substitutions_never_hide_behind_observational_prefixes() {
    assert_eq!(
        super::helpers::split_shell_segments("echo hi\\\r\npython3 fix.py"),
        vec!["echo hi\\\r".to_string(), "python3 fix.py".to_string()]
    );
    assert_eq!(
        super::helpers::split_shell_segments("cat file\\\r\npython3 fix.py"),
        vec!["cat file\\\r".to_string(), "python3 fix.py".to_string()]
    );
    assert_eq!(
        super::helpers::split_shell_segments("cat <(echo a; python3 fix.py)"),
        vec!["cat <(echo a; python3 fix.py)".to_string()]
    );

    for command in [
        "echo hi\\\r\npython3 fix.py",
        "cat file\\\r\npython3 fix.py",
        "ls -la\\\r\npython3 fix.py",
        "cat <(python3 fix.py)",
        "diff <(python3 fix.py) file",
        "cat <(echo a; python3 fix.py)",
        "cat >(python3 fix.py)",
    ] {
        assert!(
            !shell_command_is_observational(command),
            "`{command}` executes a second command or process substitution and must not be observational"
        );
        assert!(
            classified_as_mutating(command),
            "`{command}` must advance the mutation sequence"
        );
        assert!(
            crate::phi::observer::command_may_mutate(command),
            "`{command}` must also register as potentially mutating in Phi's observer"
        );
    }

    // Bash does NOT perform process substitution inside single or double quotes,
    // and genuine POSIX `\` + `\n` remains a single observational command.
    for literal in [
        "echo '<(python3 fix.py)'",
        "echo \"<(python3 fix.py)\"",
        "grep \"<(\" src/lib.rs",
        "echo hi \\\n  world",
    ] {
        assert!(
            shell_command_is_observational(literal),
            "`{literal}` does not run a process substitution or second command"
        );
        assert!(!classified_as_mutating(literal), "`{literal}`");
    }
}

#[test]
fn posix_backslash_lf_continuations_and_git_output_flags_never_hide_behind_read_only_prefixes() {
    assert_eq!(
        super::helpers::fold_posix_backslash_lf_continuations("echo \"$\\\n(python3 fix.py)\""),
        "echo \"$(python3 fix.py)\""
    );
    assert_eq!(
        super::helpers::fold_posix_backslash_lf_continuations("find . -\\\ndelete"),
        "find . -delete"
    );
    assert_eq!(
        super::helpers::fold_posix_backslash_lf_continuations("echo '$\\\n(python3 fix.py)'"),
        "echo '$\\\n(python3 fix.py)'"
    );
    assert_eq!(
        super::helpers::fold_posix_backslash_lf_continuations("echo hi\\\r\npython3 fix.py"),
        "echo hi\\\r\npython3 fix.py"
    );

    for command in [
        "echo \"$\\\n(python3 fix.py)\"",
        "echo $\\\n(python3 fix.py)",
        "cat <\\\n(python3 fix.py)",
        "cat >\\\n(python3 fix.py)",
        "find . \\\n-delete",
        "find . -\\\ndelete",
        "find . \\\n-exec rm {} +",
        "find . \\\n-fprint out.txt",
        "find .\t-delete",
        "git diff --output=out",
        "git diff --output out",
        "git log --output=out",
        "git show --output=out",
        "git diff --ext-diff",
        "git \\\ndiff --output=out",
    ] {
        assert!(
            !shell_command_is_observational(command),
            "`{command}` writes or runs a subcommand after POSIX continuation folding"
        );
        assert!(
            classified_as_mutating(command),
            "`{command}` must advance mutation_sequence"
        );
        assert!(
            crate::phi::observer::command_may_mutate(command),
            "`{command}` must also register as potentially mutating in Phi's observer"
        );
    }

    for literal in [
        "echo '$\\\n(python3 fix.py)'",
        "echo hi \\\n  world",
        "find . \\\n  -name '*.rs'",
    ] {
        assert!(
            shell_command_is_observational(literal),
            "`{literal}` stays observational"
        );
        assert!(!classified_as_mutating(literal), "`{literal}`");
        assert!(
            !crate::phi::observer::command_may_mutate(literal),
            "`{literal}`"
        );
    }
}

#[test]
fn go_test_compile_only_and_mvn_skip_tests_classify_with_authoritative_compile_kind() {
    use super::helpers::{
        command_is_noop_verification, shell_command_verification_kind, VerificationKind,
    };

    for standalone_skip in [
        "go test -c",
        "go test -c ./...",
        "GOFLAGS=-c go test",
        "export GOFLAGS=-c && go test ./...",
        "mvn test -DskipTests",
        "mvn test -DskipTests=true",
        "mvn test -Dmaven.test.skip=true",
        "MAVEN_OPTS=-DskipTests mvn test",
    ] {
        assert!(
            command_is_noop_verification(standalone_skip),
            "`{standalone_skip}` executes no tests and must be noop"
        );
        assert!(
            !shell_command_is_verification(standalone_skip),
            "`{standalone_skip}` must not classify as test verification"
        );
        assert_eq!(
            shell_command_verification_kind(standalone_skip),
            None,
            "`{standalone_skip}` must never return TestExecution"
        );
    }

    for real_test in ["go test -c=false ./...", "mvn test -DskipTests=false"] {
        assert!(!command_is_noop_verification(real_test), "`{real_test}`");
        assert!(shell_command_is_verification(real_test), "`{real_test}`");
        assert_eq!(
            shell_command_verification_kind(real_test),
            Some(VerificationKind::TestExecution),
            "`{real_test}` disables the skip flag and runs tests"
        );
    }

    for compound_compile in [
        "go test -c && go vet ./...",
        "mvn test -DskipTests && cargo clippy",
        "mvn test -Dmaven.test.skip=true && cargo check",
    ] {
        assert!(
            !command_is_noop_verification(compound_compile),
            "`{compound_compile}` runs a real compile/lint check"
        );
        assert!(
            shell_command_is_verification(compound_compile),
            "`{compound_compile}` must classify as verification"
        );
        assert_eq!(
            shell_command_verification_kind(compound_compile),
            Some(VerificationKind::CompileOrLint),
            "`{compound_compile}` must classify as CompileOrLint, never TestExecution"
        );
    }
}

#[test]
fn file_delete_on_an_absent_path_is_not_a_hard_failure() {
    // Finding 4. The FILES: checklist guard blocked file_delete, the model fell
    // back to `rm -f`, and the subsequent file_delete returned "File not found"
    // — which retry-suppression escalated into a hard block. Removing something
    // already absent achieved the requested end state.
    let tool = crate::tools::file::FileDelete::default();
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("already-gone.txt");
    let args = json!({ "path": missing.to_string_lossy() });

    let result = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async { crate::tools::Tool::execute(&tool, args).await });

    let text = format!("{result:?}");
    assert!(
        !text.to_lowercase().contains("file not found"),
        "deleting an absent path must be idempotent, not an error: {text}"
    );
}

/// Tests that drive a real `Agent` through the real dispatch accounting.
///
/// Each one fails if the dispatcher stops acting on a classification, if the
/// completion gate stops consulting the ledger, or if a checkpoint drops the
/// evidence — none of which the classifier tests above can detect.
#[cfg(test)]
mod agent_lifecycle {
    use crate::agent::Agent;
    use crate::checkpoint::TaskCheckpoint;
    use crate::config::Config;
    use serde_json::json;

    fn gate_config() -> Config {
        let mut config = Config::default();
        config.agent.min_completion_steps = 0;
        config.agent.require_verification_before_completion = true;
        config
    }

    /// An agent rooted in a scratch directory, so scope resolution does not
    /// depend on the repository the test happens to run in. A minimal
    /// Cargo.toml is created so the cargo flows these tests simulate are
    /// legitimate Rust-project runs: after the no-runner classification
    /// (`scope_for_command` on a cargo command with NO manifest anywhere is
    /// "the suite never ran", not a failure — the Python-task finding), a
    /// cargo failure in a manifest-less directory is dropped from the ledger
    /// entirely. These tests are about ledger mechanics (check identity, one
    /// failure slot per check), not about missing manifests, so the fixture
    /// must present a real cargo project.
    async fn agent() -> (Agent, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"lifecycle-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("write fixture manifest");
        let mut agent = Agent::new(gate_config()).await.expect("agent should build");
        agent.current_checkpoint = Some(TaskCheckpoint::new(
            "lifecycle".to_string(),
            "fix the failing test".to_string(),
        ));
        agent.current_task_context = "fix the failing test in calculator.py".to_string();
        agent.last_assistant_response = "Done.".to_string();
        agent.task_verification_root = Some(dir.path().to_path_buf());
        (agent, dir)
    }

    /// The gate's verdict, narrowed to the two refusals this module is about.
    ///
    /// `check_completion_gate` also enforces gates keyed to the ambient
    /// repository — a tainted verifier, an empty diff — which fire on whatever
    /// the working tree happens to contain while these tests run. Asserting
    /// "no refusal at all" would make the suite pass or fail on unrelated
    /// uncommitted changes, and asserting "some refusal" would let a test pass
    /// for a reason it never meant to check.
    async fn verification_refusal(agent: &mut Agent) -> Option<String> {
        let verdict = if let Some(root) = agent.task_verification_root.clone() {
            crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(root),
                agent.check_completion_gate(),
            )
            .await
        } else {
            agent.check_completion_gate().await
        };
        verdict.filter(|r| r.contains("FailingTestsAccepted") || r.contains("StaleVerification"))
    }

    /// Put a tool call through the same function both dispatch sites call.
    fn dispatch(agent: &mut Agent, tool: &str, args: serde_json::Value, success: bool) {
        let args_str = args.to_string();
        agent.note_tool_call_lifecycle(tool, &args, &args_str, success, "ok");
    }

    fn shell(agent: &mut Agent, command: &str, success: bool) {
        dispatch(agent, "shell_exec", json!({ "command": command }), success);
    }

    #[tokio::test]
    async fn an_edit_advances_the_sequence_and_a_test_run_does_not() {
        let (mut agent, _dir) = agent().await;
        assert_eq!(agent.mutation_sequence, 0);

        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "def add(a, b): return a + b\n" }),
            true,
        );
        assert_eq!(
            agent.mutation_sequence, 1,
            "an edit must advance the sequence — the classifier saying `mutating` \
             is worth nothing if the dispatcher does not act on it"
        );

        shell(&mut agent, "python3 -m unittest", true);
        assert_eq!(
            agent.mutation_sequence, 1,
            "running the suite is not an edit; if this advances, the verification \
             that just passed is instantly stale and the gate blocks a correct task"
        );
        assert_eq!(
            agent.last_successful_verification_mutation_sequence, 1,
            "the passing run must be credited AT the current revision"
        );
    }

    #[tokio::test]
    async fn a_failing_suite_blocks_completion_and_a_passing_rerun_releases_it() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "broken\n" }),
            true,
        );
        shell(&mut agent, "python3 -m unittest", false);

        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "a failing suite at the current revision must refuse completion, got {refusal:?}"
        );

        shell(&mut agent, "python3 -m unittest", true);
        let after = verification_refusal(&mut agent).await;
        assert!(
            after.is_none(),
            "the same check passing at the same revision must release the gate, got {after:?}"
        );
    }

    /// The defect finding #3 named: a green compile erasing a red test suite.
    #[tokio::test]
    async fn a_passing_compile_does_not_clear_a_failing_test_suite() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "src/lib.rs", "content": "fn main() {}\n" }),
            true,
        );
        shell(&mut agent, "cargo test", false);
        shell(&mut agent, "cargo check", true);

        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "`cargo check` passing answers a different question than `cargo test` \
             failing; it must not clear it. Gate said {refusal:?}"
        );
        assert!(
            agent
                .verification_failures
                .outstanding()
                .iter()
                .any(|f| f.check_id == "cargo test"),
            "the failing suite must still be on the ledger"
        );
    }

    /// The gap the staleness rule left open: the red suite above, then ONE
    /// more write (a README is enough), then a green compile. The failure
    /// was stale, so it no longer blocked; nothing re-ran it; the compile
    /// pass was fresh; the run completed "verification: passed" naming a
    /// test command that still failed on the delivered tree.
    #[tokio::test]
    async fn a_failing_suite_outdated_by_a_later_write_is_rerun_not_forgotten() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "broken\n" }),
            true,
        );
        shell(&mut agent, "python3 -m unittest", false);
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "README.md", "content": "# notes\n" }),
            true,
        );
        assert_eq!(
            agent.mutation_sequence, 2,
            "the README write outdates the failure"
        );
        shell(&mut agent, "python3 -m py_compile calculator.py", true);
        assert_eq!(
            agent.last_successful_verification_mutation_sequence, 2,
            "the compile pass is credited at the current revision"
        );

        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal.as_deref().is_some_and(|r| {
                r.contains("StaleVerification") && r.contains("python3 -m unittest")
            }),
            "a failure that predates the latest edit is not known to be fixed; the gate \
             must demand the same check again, not accept a different one. Gate said {refusal:?}"
        );
        // The run summary reads the same ledger: with both runs on the
        // checkpoint log it must not render "verification: passed" either.
        let cp = agent.current_checkpoint.as_mut().unwrap();
        for (command, success) in [
            ("python3 -m unittest", false),
            ("python3 -m py_compile calculator.py", true),
        ] {
            cp.log_tool_call(crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".into(),
                arguments: json!({ "command": command }).to_string(),
                result: Some("ok".into()),
                success,
                duration_ms: Some(1),
            });
        }
        assert_eq!(
            agent.credited_verification_summary(),
            Some((false, 2)),
            "the summary names the failed suite; it must not count it under a pass"
        );

        shell(&mut agent, "python3 -m unittest", true);
        let after = verification_refusal(&mut agent).await;
        assert!(
            after.is_none(),
            "the same check passing on the new tree resolves it, got {after:?}"
        );
    }

    /// A second failing check used to overwrite the first in a single slot.
    #[tokio::test]
    async fn two_different_failing_checks_are_both_retained() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "src/lib.rs", "content": "x\n" }),
            true,
        );
        shell(&mut agent, "cargo test", false);
        shell(&mut agent, "cargo clippy", false);

        let outstanding = agent.verification_failures.outstanding();
        assert_eq!(
            outstanding.len(),
            2,
            "one slot meant the second failure evicted the first, and whichever \
             was dropped could never be reported or cleared: {outstanding:?}"
        );

        shell(&mut agent, "cargo clippy", true);
        let outstanding = agent.verification_failures.outstanding();
        assert_eq!(
            outstanding.len(),
            1,
            "clippy passing clears only clippy: {outstanding:?}"
        );
        assert_eq!(outstanding[0].check_id, "cargo test");
        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal.as_deref().is_some_and(|r| r.contains("cargo test")),
            "the surviving test failure must still block, and must name itself \
             rather than the check that passed: {refusal:?}"
        );
    }

    /// Caught by the 16-way container matrix, not by a unit test.
    ///
    /// t04-py-dict made the correct repair, and completion stayed blocked. The
    /// model first ran `python -m unittest` on an image with only `python3`;
    /// the shell returned 127. That was recorded as a FAILING CHECK under the
    /// identity `python unittest`, and the `python3 -m unittest` run that
    /// passed moments later is a different identity, so it could never clear
    /// it. The task burned its iteration budget re-running a suite that was
    /// already green.
    ///
    /// Tracking failures per check is what exposed this: before, any pass
    /// cleared any failure, so the bogus 127 record was swept away by accident.
    #[tokio::test]
    async fn a_command_that_could_not_run_is_not_a_failing_check() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "lookup.py", "content": "def get_val(d, k, default=None): return d.get(k, default)\n" }),
            true,
        );

        // 127: no such interpreter on this image. No check ran.
        let args = json!({ "command": "python -m unittest test_lookup.py" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            false,
            r#"{"exit_code":127,"stdout":"","stderr":"python: command not found"}"#,
        );
        assert!(
            agent.verification_failures.is_empty(),
            "a command the shell could not execute is not evidence that the \
             suite failed: {:?}",
            agent.verification_failures.outstanding()
        );

        // The real interpreter, and it passes.
        let args = json!({ "command": "python3 -m unittest test_lookup.py" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            true,
            r#"{"exit_code":0,"stdout":"OK","stderr":""}"#,
        );
        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal.is_none(),
            "the suite passed at this revision; nothing should block: {refusal:?}"
        );
    }

    /// 0.9.4 live finding (python-slugify edit run): the model verified with
    /// an interpreter that could not start the runner — `python3 -m pytest`
    /// on a python3 without pytest ("No module named pytest"), and
    /// `python3 pytest` (a script path that does not exist). Each was recorded
    /// as a failing check with no error lines to attribute; the passing
    /// `python3.12 -m pytest` run could not clear it, and the run ended
    /// UNATTRIBUTED_FAILURE_LOOP. Neither ran a test: nothing is recorded.
    #[tokio::test]
    async fn a_runner_the_interpreter_could_not_start_is_not_a_failing_check() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "slug.py", "content": "def f(): return 1\n" }),
            true,
        );
        for (command, result) in [
            (
                "python3 -m pytest tests/test_release.py -x -q 2>&1",
                r#"{"exit_code":1,"stdout":"/Library/Developer/CommandLineTools/usr/bin/python3: No module named pytest\n","stderr":""}"#,
            ),
            (
                "python3 pytest tests/test_release.py",
                r#"{"exit_code":2,"stdout":"","stderr":"/usr/bin/python3: can't open file '/w/pytest': [Errno 2] No such file or directory\n"}"#,
            ),
        ] {
            let args = json!({ "command": command });
            agent.note_tool_call_lifecycle("shell_exec", &args, &args.to_string(), false, result);
            assert!(
                agent.verification_failures.is_empty(),
                "`{command}` ran no test: {:?}",
                agent.verification_failures.outstanding()
            );
        }
        let args =
            json!({ "command": "/opt/homebrew/bin/python3.12 -m pytest tests/test_release.py" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            true,
            r#"{"exit_code":0,"stdout":"127 passed","stderr":""}"#,
        );
        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal.is_none(),
            "the suite passed; nothing blocks: {refusal:?}"
        );
    }

    /// Review 2026-09-27: `cargo_found_no_manifest` matched the strings
    /// anywhere, so a real failing test run that quoted them was dropped
    /// from the ledger.
    #[test]
    fn a_failing_test_run_that_mentions_the_manifest_error_is_a_failure() {
        use super::super::cargo_found_no_manifest;
        // The refusals themselves.
        assert!(cargo_found_no_manifest(
            "Tool execution failed: NO_CARGO_MANIFEST: no Cargo.toml in /w or any parent directory"
        ));
        assert!(cargo_found_no_manifest(
            r#"{"exit_code":101,"stdout":"","stderr":"error: could not find `Cargo.toml` in `/w` or any parent directory"}"#
        ));
        // A real `cargo test` failure whose output quotes the messages.
        let failing = r#"{"exit_code":101,"stdout":"running 3 tests\ntest t ... FAILED\n---- t stdout ----\nerror: could not find `Cargo.toml` in `/tmp/x`\nleft: NO_CARGO_MANIFEST: no Cargo.toml\ntest result: FAILED. 2 passed; 1 failed","stderr":"   Compiling demo v0.1.0\nerror: test failed"}"#;
        assert!(!cargo_found_no_manifest(failing));
        assert!(!super::super::verification_call_ran_nothing(
            "shell_exec",
            r#"{"command":"cargo test"}"#,
            failing
        ));
        assert!(!cargo_found_no_manifest(
            "Tool execution failed: cargo test exited 101\nrunning 2 tests\nNO_CARGO_MANIFEST: quoted"
        ));
    }

    /// Review 2026-09-27: a read-only-classified task that edited through
    /// `file_multi_edit` / `patch_apply` / a shell redirect is not a "no
    /// edits" run — its failing checks are not informational.
    #[tokio::test]
    async fn edits_outside_file_write_are_not_a_no_edit_run() {
        let (mut agent, _dir) = agent().await;
        agent.current_task_context = "review src/lib.rs and report findings, read-only".to_string();
        agent.classify_task_policy();
        assert!(agent.current_task_is_read_only());
        assert!(agent.run_summary().verification_informational);
        assert!(agent.made_no_edits());
        for (tool, args) in [
            (
                "file_multi_edit",
                json!({"edits": [{"path": "src/lib.rs", "old_str": "a", "new_str": "b"}]}),
            ),
            (
                "patch_apply",
                json!({"diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n"}),
            ),
            ("shell_exec", json!({"command": "echo x > src/lib.rs"})),
        ] {
            let mut cp = TaskCheckpoint::new("t".into(), "review".into());
            cp.log_tool_call(crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: tool.to_string(),
                arguments: args.to_string(),
                result: Some("{}".to_string()),
                success: true,
                duration_ms: Some(1),
            });
            agent.current_checkpoint = Some(cp);
            assert!(!agent.made_no_edits(), "{tool}");
            assert!(
                !agent.run_summary().verification_informational,
                "{tool}: an edit run's checks are not informational"
            );
        }
    }

    /// 0.9.4 live finding: the review of a Python project ran `cargo_check`
    /// (no Cargo.toml anywhere) and the run summary reported "verification
    /// FAILED (1 checks: cargo_check)". A cargo run with no manifest — the
    /// cargo tools' typed refusal or cargo's own message from a shell — and a
    /// runner the interpreter could not start ran no check: the credited
    /// verification must not count them; a real failure still counts.
    #[tokio::test]
    async fn checks_that_ran_nothing_are_not_counted_as_failed_verification() {
        let (mut agent, _dir) = agent().await;
        let mut cp = crate::checkpoint::TaskCheckpoint::new("t".into(), "review".into());
        let log = |name: &str, args: serde_json::Value, success: bool, result: &str| {
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: name.to_string(),
                arguments: args.to_string(),
                result: Some(result.to_string()),
                success,
                duration_ms: Some(1),
            }
        };
        cp.log_tool_call(log(
            "cargo_check",
            json!({}),
            false,
            "Tool execution failed: NO_CARGO_MANIFEST: no Cargo.toml in /w or any parent directory",
        ));
        cp.log_tool_call(log(
            "shell_exec",
            json!({"command": "cargo check"}),
            false,
            r#"{"exit_code":101,"stdout":"","stderr":"error: could not find `Cargo.toml` in `/w` or any parent directory"}"#,
        ));
        cp.log_tool_call(log(
            "shell_exec",
            json!({"command": "python3 -m pytest"}),
            false,
            r#"{"exit_code":1,"stdout":"/usr/bin/python3: No module named pytest\n","stderr":""}"#,
        ));
        agent.current_checkpoint = Some(cp);
        assert_eq!(
            agent.credited_verification_summary(),
            None,
            "nothing ran, so nothing failed (and nothing passed)"
        );
        assert!(agent.verification_check_names().is_empty());

        // A check that ran and failed is still counted.
        if let Some(cp) = agent.current_checkpoint.as_mut() {
            cp.log_tool_call(log(
                "shell_exec",
                json!({"command": "python3.12 -m pytest"}),
                false,
                r#"{"exit_code":1,"stdout":"FAILED tests/test_x.py::test_a\n1 failed","stderr":""}"#,
            ));
        }
        assert_eq!(agent.credited_verification_summary(), Some((false, 1)));
    }

    /// The model is told the right invocation ONCE, then a one-line reminder.
    #[tokio::test]
    async fn the_runner_correction_is_given_once() {
        let (mut agent, _dir) = agent().await;
        let args = json!({ "command": "python3 pytest tests" }).to_string();
        let result = r#"{"exit_code":2,"stdout":"","stderr":"python3: can't open file '/w/pytest': [Errno 2] No such file or directory\n"}"#;
        let mut notes = Vec::new();
        for _ in 0..3 {
            agent
                .push_tool_result_message(true, "c", "shell_exec", &args, false, result)
                .await;
            notes.push(agent.messages.last().unwrap().content.text().to_string());
        }
        assert!(notes[0].contains("RUNNER NOT STARTED:"), "{}", notes[0]);
        assert!(notes[0].contains("`python3 -m pytest …`"), "{}", notes[0]);
        for later in &notes[1..] {
            assert!(later.contains("RUNNER NOT STARTED again"), "{later}");
            assert!(!later.contains("-m pytest …"), "{later}");
        }
    }

    /// The other half: a check that DID run and failed still blocks. Skipping
    /// 126/127 must not become a way to launder a red suite.
    #[tokio::test]
    async fn a_check_that_ran_and_failed_still_blocks() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "lookup.py", "content": "broken\n" }),
            true,
        );
        let args = json!({ "command": "python3 -m unittest test_lookup.py" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            false,
            r#"{"exit_code":1,"stdout":"","stderr":"FAILED (failures=1)"}"#,
        );
        let refusal = verification_refusal(&mut agent).await;
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "exit 1 means the suite ran and was red: {refusal:?}"
        );
    }

    /// Finding #4: the terminal save wrote whatever the last periodic save had
    /// stamped, so a failure recorded after it vanished from the final record.
    #[tokio::test]
    async fn a_failure_after_the_last_periodic_save_survives_the_terminal_save() {
        let (mut agent, _dir) = agent().await;

        // A periodic save stamps the counters as they stand: nothing yet.
        let stamped = agent.to_checkpoint("lifecycle", "fix the failing test");
        agent.current_checkpoint = Some(stamped);
        assert_eq!(
            agent
                .current_checkpoint
                .as_ref()
                .unwrap()
                .guard_counters
                .mutation_sequence,
            0
        );

        // Everything below happens AFTER that save.
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "broken\n" }),
            true,
        );
        shell(&mut agent, "pytest", false);

        // Go through the real terminal path. Calling `refresh_persisted_evidence`
        // directly would still pass if `complete_checkpoint` stopped calling it,
        // which is precisely the defect.
        agent.complete_checkpoint().expect("terminal save");
        let counters = &agent.current_checkpoint.as_ref().unwrap().guard_counters;
        assert_eq!(
            counters.mutation_sequence, 1,
            "the edit made after the last periodic save must reach the terminal record"
        );
        assert!(
            !counters.verification_failures.is_empty(),
            "a run that failed verification must not persist a record claiming otherwise"
        );
        assert_eq!(
            counters.verification_failures.outstanding()[0].check_id,
            "pytest"
        );
    }

    /// Finding #4, second half: the summary string survived resume but the
    /// scope did not, so a restored failure could no longer be told apart from
    /// a foreign one.
    #[tokio::test]
    async fn resume_restores_the_scope_of_a_failure_not_just_its_text() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "broken\n" }),
            true,
        );
        shell(&mut agent, "pytest", false);
        agent.complete_checkpoint().expect("terminal save");

        let checkpoint = agent.current_checkpoint.clone().expect("checkpoint");
        let json = serde_json::to_string(&checkpoint).expect("checkpoint serialises");
        let restored: TaskCheckpoint = serde_json::from_str(&json).expect("and deserialises");

        let failures = &restored.guard_counters.verification_failures;
        assert_eq!(failures.outstanding().len(), 1);
        let failure = &failures.outstanding()[0];
        assert_eq!(failure.check_id, "pytest");
        assert!(
            !failure.passed,
            "a restored failure must still read as a failure"
        );
        assert_eq!(
            failure.mutation_sequence, 1,
            "and must carry the revision it concerned, or staleness cannot be judged"
        );
    }

    /// A mistyped test filter exits 0 having executed nothing. It must neither
    /// credit the edit as verified nor park a failure under a check that never
    /// ran; the gate stays StaleVerification until a real run passes.
    #[tokio::test]
    async fn a_test_run_that_executed_zero_tests_earns_no_credit() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "def add(a, b): return a + b\n" }),
            true,
        );

        let args = json!({ "command": "cargo test typo_filter" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            true,
            r#"{"exit_code":0,"stdout":"running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out","stderr":""}"#,
        );
        assert_eq!(
            agent.last_successful_verification_mutation_sequence, 0,
            "0 tests executed is not a passing verification"
        );
        assert!(
            agent.verification_failures.is_empty(),
            "nor is it a failing one — no check ran: {:?}",
            agent.verification_failures.outstanding()
        );
        let refusal = verification_refusal(&mut agent).await;
        assert!(
            !refusal
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "a run that executed nothing must not park a failing check: {refusal:?}"
        );

        // The same through the structured cargo_test tool.
        let args = json!({ "test_name": "typo_filter" });
        agent.note_tool_call_lifecycle(
            "cargo_test",
            &args,
            &args.to_string(),
            false,
            r#"{"success":false,"no_tests_ran":true,"summary":{"passed":0,"failed":0,"ignored":0,"total":0},"stdout":"","stderr":""}"#,
        );
        assert!(agent.verification_failures.is_empty());
        assert_eq!(agent.last_successful_verification_mutation_sequence, 0);

        // A run that really executed tests releases the gate.
        let args = json!({ "command": "cargo test" });
        agent.note_tool_call_lifecycle(
            "shell_exec",
            &args,
            &args.to_string(),
            true,
            r#"{"exit_code":0,"stdout":"test result: ok. 3 passed; 0 failed; 0 ignored","stderr":""}"#,
        );
        assert_eq!(agent.last_successful_verification_mutation_sequence, 1);
        let refusal = verification_refusal(&mut agent).await;
        assert!(refusal.is_none(), "a real pass verifies: {refusal:?}");
    }

    /// `cargo clippy --fix` rewrites source. It must advance the mutation
    /// sequence like `cargo_fmt`, so an earlier green run no longer covers
    /// the tree it changed.
    #[tokio::test]
    async fn clippy_fix_advances_the_sequence_and_plain_clippy_does_not() {
        let (mut agent, _dir) = agent().await;
        dispatch(&mut agent, "cargo_clippy", json!({}), true);
        assert_eq!(agent.mutation_sequence, 0, "a lint run edits nothing");
        dispatch(&mut agent, "cargo_clippy", json!({ "fix": true }), true);
        assert_eq!(
            agent.mutation_sequence, 1,
            "clippy --fix rewrote source; the sequence must move"
        );
        dispatch(&mut agent, "npm_install", json!({}), true);
        assert_eq!(agent.mutation_sequence, 2, "an install rewrites lockfiles");
    }

    #[tokio::test]
    async fn escaped_crlf_and_input_process_substitution_advance_mutation_sequence() {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "def add(a, b): return a + b\n" }),
            true,
        );
        shell(&mut agent, "python3 -m unittest", true);
        assert_eq!(agent.mutation_sequence, 1);
        assert_eq!(agent.last_successful_verification_mutation_sequence, 1);

        shell(&mut agent, "echo hi\\\r\npython3 fix.py", true);
        assert_eq!(
            agent.mutation_sequence, 2,
            "escaped CR before LF splits in bash; the trailing script must advance mutation_sequence"
        );
        shell(
            &mut agent,
            "echo hi\\\r\nsed -i s/add/plus/ calculator.py",
            true,
        );
        assert_eq!(
            agent.mutation_sequence, 3,
            "escaped CR before LF before non-verification edit must advance mutation_sequence without crediting verification"
        );
        assert!(
            agent.last_successful_verification_mutation_sequence < agent.mutation_sequence,
            "earlier passing verification must now lag behind current mutation_sequence"
        );

        shell(&mut agent, "python3 -m unittest", true);
        assert_eq!(agent.last_successful_verification_mutation_sequence, 3);

        shell(&mut agent, "cat <(python3 fix.py)", true);
        assert_eq!(
            agent.mutation_sequence, 4,
            "input process substitution runs a subprocess and must advance mutation_sequence"
        );
        assert!(
            agent.last_successful_verification_mutation_sequence < agent.mutation_sequence,
            "input process substitution must invalidate prior verification freshness"
        );

        // Drive the completion gate across both `\\\r\n` and `<(...)`: a prior
        // failing suite is outdated into `StaleVerification` (not left at the
        // old revision as `FailingTestsAccepted`) when either form executes.
        shell(&mut agent, "python3 -m unittest", false);
        shell(
            &mut agent,
            "echo hi\\\r\nsed -i s/plus/sum/ calculator.py",
            true,
        );
        assert_eq!(agent.mutation_sequence, 5);
        shell(&mut agent, "python3 -m py_compile calculator.py", true);
        let refusal_crlf = verification_refusal(&mut agent).await;
        assert!(
            refusal_crlf.as_deref().is_some_and(|r| {
                r.contains("StaleVerification") && r.contains("python3 -m unittest")
            }),
            "escaped CRLF mutation must outdate prior suite into StaleVerification, got: {refusal_crlf:?}"
        );

        shell(&mut agent, "python3 -m unittest", false);
        shell(&mut agent, "cat <(python3 fix.py)", true);
        assert_eq!(agent.mutation_sequence, 6);
        shell(&mut agent, "python3 -m py_compile calculator.py", true);
        let refusal_proc_sub = verification_refusal(&mut agent).await;
        assert!(
            refusal_proc_sub.as_deref().is_some_and(|r| {
                r.contains("StaleVerification") && r.contains("python3 -m unittest")
            }),
            "input process substitution must outdate prior suite into StaleVerification, got: {refusal_proc_sub:?}"
        );
    }

    #[tokio::test]
    async fn skip_precheck_before_failing_compile_books_compile_runner_and_blocks_until_compile_passes(
    ) {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "src/lib.rs", "content": "pub fn broken() -> i32 { \"nope\" }\n" }),
            true,
        );

        shell(&mut agent, "pytest --collect-only && cargo check", false);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert_eq!(
            agent.verification_failures.outstanding()[0].check_id,
            "cargo check",
            "skip precheck must not hijack the failing compile runner's check_id"
        );

        // Passing `pytest --collect-only` must NOT clear the failing `cargo check`.
        shell(&mut agent, "pytest --collect-only", true);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert!(
            verification_refusal(&mut agent)
                .await
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "compile failure must remain blocking after a collect-only run"
        );

        // Passing `cargo check` clears the compile failure.
        shell(&mut agent, "cargo check", true);
        assert!(agent.verification_failures.is_empty());
        assert!(verification_refusal(&mut agent).await.is_none());
    }

    #[tokio::test]
    async fn posix_backslash_lf_continuations_and_git_output_flags_advance_mutation_sequence_and_stale_gate(
    ) {
        let (mut agent, _dir) = agent().await;
        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "calculator.py", "content": "def add(a, b): return a + b\n" }),
            true,
        );
        shell(&mut agent, "python3 -m unittest", true);
        assert_eq!(agent.mutation_sequence, 1);
        assert_eq!(agent.last_successful_verification_mutation_sequence, 1);

        // Genuine POSIX continuation and single-quoted `$\<LF>(` stay read-only.
        shell(&mut agent, "echo hi \\\n  world", true);
        shell(&mut agent, "echo '$\\\n(python3 fix.py)'", true);
        assert_eq!(
            agent.mutation_sequence, 1,
            "benign POSIX continuation and single-quoted literal must not advance mutation_sequence"
        );

        let mut expected_seq = 1usize;
        for writer_cmd in [
            "echo \"$\\\n(python3 fix.py)\"",
            "echo $\\\n(python3 fix.py)",
            "cat <\\\n(python3 fix.py)",
            "find . \\\n-delete",
            "find . -\\\ndelete",
            "git diff --output=out",
        ] {
            shell(&mut agent, writer_cmd, true);
            expected_seq += 1;
            assert_eq!(
                agent.mutation_sequence, expected_seq,
                "`{writer_cmd}` must advance mutation_sequence"
            );
            assert!(
                agent.last_successful_verification_mutation_sequence < agent.mutation_sequence,
                "`{writer_cmd}` must invalidate prior verification freshness"
            );
            let refusal = verification_refusal(&mut agent).await;
            assert!(
                refusal
                    .as_deref()
                    .is_some_and(|r| r.contains("StaleVerification")),
                "`{writer_cmd}` must force StaleVerification until re-verified, got: {refusal:?}"
            );
            shell(&mut agent, "python3 -m unittest", true);
            assert_eq!(
                agent.last_successful_verification_mutation_sequence,
                expected_seq
            );
        }
    }

    #[tokio::test]
    async fn go_test_compile_only_and_mvn_skip_tests_before_failing_lint_book_authoritative_lint_runner(
    ) {
        let (mut agent, dir) = agent().await;
        std::fs::write(
            dir.path().join("go.mod"),
            "module example.com/demo\n\ngo 1.21\n",
        )
        .expect("write fixture go.mod");
        std::fs::write(dir.path().join("pom.xml"), "<project/>\n").expect("write fixture pom.xml");

        dispatch(
            &mut agent,
            "file_write",
            json!({ "path": "src/lib.rs", "content": "pub fn broken() -> i32 { \"nope\" }\n" }),
            true,
        );

        // 1. `go test -c && go vet ./...` books `go vet ./...`; passing `go test -c` never clears it.
        shell(&mut agent, "go test -c && go vet ./...", false);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert_eq!(
            agent.verification_failures.outstanding()[0].check_id,
            "go vet ./...",
            "`go test -c` skip precheck must not hijack failing `go vet ./...`"
        );
        shell(&mut agent, "go test -c", true);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert!(
            verification_refusal(&mut agent)
                .await
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "`go vet ./...` failure must remain blocking after `go test -c` pass"
        );
        shell(&mut agent, "go vet ./...", true);
        assert!(agent.verification_failures.is_empty());
        assert!(verification_refusal(&mut agent).await.is_none());

        // 2. `mvn test -DskipTests && cargo clippy` books `cargo clippy`; passing `mvn test -DskipTests` never clears it.
        shell(&mut agent, "mvn test -DskipTests && cargo clippy", false);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert_eq!(
            agent.verification_failures.outstanding()[0].check_id,
            "cargo clippy",
            "`mvn test -DskipTests` skip precheck must not hijack failing `cargo clippy`"
        );
        shell(&mut agent, "mvn test -DskipTests", true);
        assert_eq!(agent.verification_failures.outstanding().len(), 1);
        assert!(
            verification_refusal(&mut agent)
                .await
                .as_deref()
                .is_some_and(|r| r.contains("FailingTestsAccepted")),
            "`cargo clippy` failure must remain blocking after `mvn test -DskipTests` pass"
        );
        shell(&mut agent, "cargo clippy", true);
        assert!(agent.verification_failures.is_empty());
        assert!(verification_refusal(&mut agent).await.is_none());
    }
}
