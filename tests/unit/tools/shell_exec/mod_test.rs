use super::*;

#[test]
fn test_shell_exec_name() {
    let tool = ShellExec;
    assert_eq!(tool.name(), "shell_exec");
}

#[test]
fn test_shell_exec_description() {
    let tool = ShellExec;
    assert!(tool.description().contains("Execute"));
    assert!(tool.description().contains("command"));
}

#[test]
fn test_shell_exec_schema() {
    let tool = ShellExec;
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["command"].is_object());
    assert!(schema["properties"]["timeout_secs"].is_object());
}

#[tokio::test]
async fn test_shell_exec_echo() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "echo 'hello world'",
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["exit_code"], 0);
    assert!(result["stdout"].as_str().unwrap().contains("hello world"));
    assert_eq!(result["timed_out"], false);
}

#[tokio::test]
async fn test_shell_exec_accepts_cmd_alias() {
    // Regression: models frequently emit `cmd` instead of the canonical
    // `command`; that previously failed deserialization with
    // "missing field 'command'".
    let tool = ShellExec;
    let args = serde_json::json!({
        "cmd": "echo 'via cmd alias'",
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["exit_code"], 0);
    assert!(result["stdout"].as_str().unwrap().contains("via cmd alias"));
    assert_eq!(result["timed_out"], false);
}

#[tokio::test]
#[cfg(unix)]
async fn registered_shell_exec_timeout_reaps_process_group() {
    // The REGISTERED shell tool must reap the whole tree on timeout — a
    // backgrounded grandchild (`sleep 30 &`) must be killed, not orphaned.
    // 3s (not 1s): the shell must have written the pid before the timeout
    // kills it, even on a loaded CI runner.
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("gc.pid");
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": format!("sleep 30 & echo $! > {}; wait", pidfile.display()),
        "timeout_secs": 3
    });
    let start = std::time::Instant::now();
    let result = tool.execute(args).await.unwrap();
    assert!(start.elapsed().as_secs() < 10, "should return at timeout");
    assert_eq!(result["timed_out"], true);

    let gc_pid: i32 = std::fs::read_to_string(&pidfile)
        .expect("grandchild wrote its pid")
        .trim()
        .parse()
        .expect("valid pid");
    tokio::time::sleep(Duration::from_millis(500)).await;
    #[cfg(unix)]
    {
        use nix::sys::signal::kill;
        use nix::unistd::Pid;
        let alive = kill(Pid::from_raw(gc_pid), None).is_ok();
        assert!(!alive, "grandchild pid {gc_pid} should have been reaped");
    }
}

#[tokio::test]
#[cfg(unix)]
async fn registered_shell_exec_future_cancellation_reaps_process_group() {
    // When the agent cancels a running shell command future (e.g. step timeout or abort),
    // ProcessGroupGuard must ensure the entire process group is reaped immediately.
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("gc_cancel.pid");
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": format!("sleep 60 & echo $! > {}; wait", pidfile.display()),
        "timeout_secs": 60
    });
    let mut fut = Box::pin(tool.execute(args));

    // `echo $! > file` creates (truncates) the file before it writes the
    // pid, so "the file exists" can still read as empty (seen on a loaded
    // CI runner: `ParseIntError { kind: Empty }`). Drive the future until
    // the file holds a whole pid, bounded; the command sleeps 60s, so it
    // finishing first is itself a failure.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let gc_pid: i32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .filter(|s| s.ends_with('\n'))
            .and_then(|s| s.trim().parse().ok())
        {
            break pid;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "grandchild never wrote its pid within 30s: {:?}",
            std::fs::read_to_string(&pidfile)
        );
        tokio::select! {
            r = &mut fut => panic!("the 60s command finished before it was cancelled: {r:?}"),
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    };

    // Cancel / drop the future mid-execution
    drop(fut);

    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let mut alive = true;
    for _ in 0..50 {
        if kill(Pid::from_raw(gc_pid), None).is_err() {
            alive = false;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        !alive,
        "grandchild pid {gc_pid} should have been reaped on future drop"
    );
}

#[tokio::test]
async fn registered_shell_exec_large_output_completes() {
    // ~40 MiB of output must complete without hang/OOM (bounded drain) and
    // honestly report stream capture truncation rather than pretending 10 MiB is EOF.
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "head -c 41943040 /dev/zero | tr '\\0' 'a'",
        "output_limit": 20_000_000,
        "timeout_secs": 30
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["timed_out"], false);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["truncated"], true);
    assert_eq!(result["capture_truncated"], true);
    assert_eq!(result["stdout_capture_truncated"], true);
    assert_eq!(result["stderr_capture_truncated"], false);
    assert_eq!(result["stdout_total_bytes"], 41_943_040_u64);
    assert_eq!(result["stdout_omitted_bytes"], 31_457_280_u64);
    assert_eq!(result["stdout_pagination"]["capture_truncated"], true);
}

#[tokio::test]
async fn test_shell_exec_exit_code() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "exit 42",
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["exit_code"], 42);
}

#[tokio::test]
async fn test_shell_exec_stderr() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "echo 'error' >&2",
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["stderr"].as_str().unwrap().contains("error"));
}

#[tokio::test]
async fn test_shell_exec_with_env() {
    let tool = ShellExec;
    let command = if cfg!(target_os = "windows") {
        "echo %MY_VAR%"
    } else {
        "echo $MY_VAR"
    };
    let args = serde_json::json!({
        "command": command,
        "timeout_secs": 5,
        "env": {
            "MY_VAR": "custom_value"
        }
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["stdout"].as_str().unwrap().contains("custom_value"));
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_exec_with_cwd() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "pwd",
        "cwd": "/tmp",
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["stdout"].as_str().unwrap().contains("/tmp"));
}

#[tokio::test]
#[cfg(unix)]
async fn test_shell_exec_timeout() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "sleep 10",
        "timeout_secs": 1
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["timed_out"], true);
    let stderr = result["stderr"].as_str().unwrap();
    assert!(stderr.contains("timed out"));
    // Regression: the timeout must be actionable so the model retries with a
    // larger timeout instead of looping (e.g. `cargo check` on big crates).
    assert!(stderr.contains("timeout_secs"), "stderr was: {stderr}");
}

/// Regression: a drain timeout must not discard output the OTHER stream
/// already captured. The shell prints to stdout and exits (stdout EOFs) while
/// a backgrounded sleeper keeps only STDERR open past the budget: the call is
/// reported as timed out, but the stdout text survives.
#[tokio::test]
#[cfg(unix)]
async fn test_shell_exec_drain_timeout_keeps_captured_stdout() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "echo early-stdout-marker; sleep 30 >/dev/null & exit 0",
        "timeout_secs": 2
    });

    let start = std::time::Instant::now();
    let result = tool.execute(args).await.unwrap();
    assert!(
        start.elapsed().as_secs() < 10,
        "must return in bounded time"
    );
    assert_eq!(result["timed_out"], true);
    let stdout = result["stdout"].as_str().unwrap();
    assert!(
        stdout.contains("early-stdout-marker"),
        "stdout captured before the stderr drain timed out must be kept: {stdout}"
    );
    let stderr = result["stderr"].as_str().unwrap();
    assert!(stderr.contains("timed out"), "stderr was: {stderr}");
}

#[test]
fn test_command_is_long_running_build() {
    // Build/test commands get a generous timeout floor so they aren't killed
    // at 60s with empty output (which made the model loop on `cargo check`).
    assert!(command_is_long_running_build("cargo check --all-targets"));
    assert!(command_is_long_running_build(
        "cd foo && cargo build --release"
    ));
    assert!(command_is_long_running_build("npm install"));
    assert!(!command_is_long_running_build("ls -la"));
    assert!(!command_is_long_running_build("grep -r foo src/"));
}

#[tokio::test]
async fn test_dangerous_pattern_dev_tcp() {
    let tool = ShellExec;
    let args = serde_json::json!({
        "command": "cat < /dev/tcp/127.0.0.1/8080",
        "timeout_secs": 5
    });
    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("Blocked potentially dangerous shell pattern"));
}

#[cfg(unix)]
#[tokio::test]
async fn test_cwd_relative_path_resolves_against_the_workspace_root() {
    // UX field test (0.9.0): models write `cwd: "."`, which used to be
    // rejected ("cwd must be an absolute path"). A relative cwd now resolves
    // against the agent's workspace root.
    let ws = tempfile::Builder::new().prefix("cwd-ws").tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("sub")).unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path().to_path_buf());
    for (cwd, expect) in [
        (".", ws.path().to_path_buf()),
        ("sub", ws.path().join("sub")),
    ] {
        let args = serde_json::json!({ "command": "pwd -P", "cwd": cwd, "timeout_secs": 10 });
        let out = crate::tools::workspace_root::scope(root.clone(), ShellExec.execute(args))
            .await
            .unwrap_or_else(|e| panic!("cwd {cwd:?} must run: {e}"));
        let stdout = out["stdout"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        assert_eq!(
            std::path::Path::new(&stdout),
            expect.canonicalize().unwrap(),
            "cwd {cwd:?} runs in the workspace"
        );
    }
}

#[tokio::test]
async fn test_cwd_with_parent_traversal_is_still_rejected() {
    let tool = ShellExec;
    for cwd in ["../outside", "sub/../../outside"] {
        let args = serde_json::json!({ "command": "echo test", "cwd": cwd, "timeout_secs": 5 });
        let err = tool.execute(args).await.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "{cwd}: {err}");
    }
}

#[tokio::test]
async fn test_command_exceeds_max_length_rejected() {
    let tool = ShellExec;
    let long_cmd = "a".repeat(10_001);
    let args = serde_json::json!({
        "command": long_cmd,
        "timeout_secs": 5
    });
    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("exceeds maximum length"));
}

// --- sed -i interception tests ---

#[test]
fn test_parse_sed_substitution_simple() {
    let result = try_parse_sed_substitution("sed -i 's/old/new/g' file.txt");
    assert!(result.is_some());
    let sub = result.unwrap();
    assert_eq!(sub.file, "file.txt");
    assert_eq!(sub.old_str, "old");
    assert_eq!(sub.new_str, "new");
    assert!(sub.global);
    assert_eq!(sub.backup_suffix, None);
}

#[test]
fn test_parse_sed_substitution_no_global() {
    let result = try_parse_sed_substitution("sed -i 's/old/new/' file.txt");
    assert!(result.is_some());
    assert!(!result.unwrap().global);
}

#[test]
fn test_parse_sed_substitution_backup_suffix() {
    let sub = try_parse_sed_substitution("sed -i.bak 's/a/b/' f.txt").unwrap();
    assert_eq!(sub.backup_suffix.as_deref(), Some(".bak"));
    let sub = try_parse_sed_substitution("sed --in-place=.orig 's/a/b/' f.txt").unwrap();
    assert_eq!(sub.backup_suffix.as_deref(), Some(".orig"));
}

#[test]
fn test_parse_sed_substitution_falls_back_for_complex() {
    // Regex metacharacters in pattern
    assert!(try_parse_sed_substitution("sed -i 's/foo.bar/baz/g' file.txt").is_none());
    // Empty pattern (sed's "repeat last regex" semantics — real sed errors here)
    assert!(try_parse_sed_substitution("sed -i 's//x/g' file.txt").is_none());
    // Replacement escapes (& expands to the match, \1 is a backreference)
    assert!(try_parse_sed_substitution("sed -i 's/foo/[&]/' file.txt").is_none());
    assert!(try_parse_sed_substitution("sed -i 's/foo/\\\\1/' file.txt").is_none());
    // Unterminated s command — real sed must report the error
    assert!(try_parse_sed_substitution("sed -i 's/foo/bar' file.txt").is_none());
    // Non-g flags have their own semantics (numeric, p, w, i)
    assert!(try_parse_sed_substitution("sed -i 's/a/b/2' file.txt").is_none());
    assert!(try_parse_sed_substitution("sed -i 's/a/b/gp' file.txt").is_none());
    // Extra delimiters — real sed errors ("unknown option to `s'")
    assert!(try_parse_sed_substitution("sed -i 's/a/b/c/d' file.txt").is_none());
    // Extra sed flags beyond -i
    assert!(try_parse_sed_substitution("sed -n -i 's/a/b/' file.txt").is_none());
    assert!(try_parse_sed_substitution("sed -i -e 's/a/b/' file.txt").is_none());
    // No -i at all
    assert!(try_parse_sed_substitution("sed 's/a/b/' file.txt").is_none());
    // Multiple files
    assert!(try_parse_sed_substitution("sed -i 's/a/b/g' f1 f2").is_none());
    // Not sed
    assert!(try_parse_sed_substitution("echo hello").is_none());
    assert!(try_parse_sed_substitution("sediment -i 's/a/b/' f").is_none());
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_exec_intercepts_sed() {
    let _g = crate::test_support::CwdGuard::hold();
    let tool = ShellExec;
    // Keep the temp directory under the current working dir so the default
    // safety config (`./**`) allows the intercepted path validation.
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("test.txt");
    tokio::fs::write(&file_path, "hello world\nfoo bar\n")
        .await
        .unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i 's/foo/FOO/g' {}", file_path.display()),
        "timeout_secs": 5
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["intercepted"], true);
    assert_eq!(result["replacements"], 1);

    let content = tokio::fs::read_to_string(&file_path).await.unwrap();
    assert!(content.contains("FOO bar"));
    assert!(!content.contains("foo bar"));

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_interception_no_g_replaces_first_match_per_line() {
    let _g = crate::test_support::CwdGuard::hold();
    // Real sed without `g` replaces the first match ON EACH LINE, not the
    // first match in the whole file — the old interception got this wrong.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-lines-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("lines.txt");
    tokio::fs::write(&file_path, "foo one\nnope\nfoo two foo two\n")
        .await
        .unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i 's/foo/bar/' {}", file_path.display()),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["intercepted"], true);
    assert_eq!(result["replacements"], 2);

    let content = tokio::fs::read_to_string(&file_path).await.unwrap();
    assert_eq!(content, "bar one\nnope\nbar two foo two\n");

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_interception_honors_backup_suffix() {
    let _g = crate::test_support::CwdGuard::hold();
    // `sed -i.bak` must leave the original at <file>.bak like real sed.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-bak-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("bak.txt");
    tokio::fs::write(&file_path, "alpha\n").await.unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i.bak 's/alpha/BETA/' {}", file_path.display()),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["intercepted"], true);

    let backup = temp_dir.join("bak.txt.bak");
    assert!(backup.exists(), "-i.bak must create a backup file");
    assert_eq!(tokio::fs::read_to_string(&backup).await.unwrap(), "alpha\n");
    assert_eq!(
        tokio::fs::read_to_string(&file_path).await.unwrap(),
        "BETA\n"
    );

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_interception_resolves_relative_path_against_cwd() {
    let _g = crate::test_support::CwdGuard::hold();
    // The interception must resolve a relative target against the call's
    // cwd, exactly like the real sed subprocess would.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-cwd-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    tokio::fs::write(temp_dir.join("rel.txt"), "foo\n")
        .await
        .unwrap();

    let args = serde_json::json!({
        "command": "sed -i 's/foo/bar/' rel.txt",
        "cwd": temp_dir.to_str().unwrap(),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["intercepted"], true);
    assert_eq!(
        tokio::fs::read_to_string(temp_dir.join("rel.txt"))
            .await
            .unwrap(),
        "bar\n"
    );

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_no_match_exits_zero_and_leaves_file_untouched() {
    let _g = crate::test_support::CwdGuard::hold();
    // Real sed with no match exits 0 and does not modify the file; the
    // interception must not invent a failure.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-nomatch-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("nomatch.txt");
    tokio::fs::write(&file_path, "untouched\n").await.unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i 's/zzz/yyy/' {}", file_path.display()),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["intercepted"], true);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["replacements"], 0);
    assert_eq!(
        tokio::fs::read_to_string(&file_path).await.unwrap(),
        "untouched\n"
    );

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_empty_pattern_passes_through_to_real_sed_error() {
    let _g = crate::test_support::CwdGuard::hold();
    // Empty pattern is outside the safe subset: the real sed binary runs
    // and reports its own error instead of the interception corrupting the
    // file by inserting the replacement at every position.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-empty-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("empty.txt");
    tokio::fs::write(&file_path, "abc\n").await.unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i 's//x/g' {}", file_path.display()),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert!(
        result.get("intercepted").is_none(),
        "empty pattern must fall through to the real sed: {result}"
    );
    assert_ne!(result["exit_code"], 0, "real sed errors on empty pattern");
    // File content is unchanged.
    assert_eq!(
        tokio::fs::read_to_string(&file_path).await.unwrap(),
        "abc\n"
    );

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn sed_replacement_metachars_pass_through_to_real_sed() {
    let _g = crate::test_support::CwdGuard::hold();
    // `&` in the replacement expands to the matched text in real sed; the
    // interception must not treat it literally.
    let tool = ShellExec;
    let temp_dir = std::env::current_dir()
        .unwrap()
        .join(format!("selfware-sed-test-amp-{}", std::process::id()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let file_path = temp_dir.join("amp.txt");
    tokio::fs::write(&file_path, "foo\n").await.unwrap();

    let args = serde_json::json!({
        "command": format!("sed -i 's/foo/[&]/' {}", file_path.display()),
        "timeout_secs": 5
    });
    let result = tool.execute(args).await.unwrap();
    assert!(
        result.get("intercepted").is_none(),
        "& replacement must fall through to real sed: {result}"
    );
    // The remaining assertions exercise the *real* sed binary, whose `-i`
    // semantics are GNU-specific: BSD sed (macOS) requires an explicit
    // backup suffix, so `sed -i 's/…' file` errors there. The portable
    // subject of this test is the interception decision asserted above.
    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(result["exit_code"], 0);
        assert_eq!(
            tokio::fs::read_to_string(&file_path).await.unwrap(),
            "[foo]\n"
        );
    }

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

// ── Structured env map denylist (aligned with the command-string check) ──

#[tokio::test]
async fn test_shell_exec_env_allows_everyday_vars() {
    // ENV / LD_DEBUG / HOME / TERM were denied by the old structured
    // denylist but are everyday settings (ENV=production, loader debugging,
    // scratch HOME) — and the inline `VAR=value cmd` check never blocked
    // them. Both forms now share one denylist.
    let tool = ShellExec;
    let command = if cfg!(target_os = "windows") {
        "echo %MY_VAR%"
    } else {
        "echo $MY_VAR"
    };
    let args = serde_json::json!({
        "command": command,
        "timeout_secs": 5,
        "env": {
            "MY_VAR": "ok",
            "ENV": "production",
            "LD_DEBUG": "libs",
            "HOME": "/tmp/selfware-test-home",
            "TERM": "xterm-256color"
        }
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["stdout"].as_str().unwrap().contains("ok"));
}

#[tokio::test]
async fn test_shell_exec_env_still_denies_injection_vars() {
    // PATH hijack, loader injection/audit, interpreter startup hooks stay
    // denied in the structured map — same list as the inline check.
    let tool = ShellExec;
    for var in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "BASH_ENV",
        "PYTHONPATH",
        "PATH",
        "IFS",
    ] {
        let args = serde_json::json!({
            "command": "echo hi",
            "timeout_secs": 5,
            "env": { var: "/tmp/evil" }
        });
        let result = tool.execute(args).await;
        assert!(result.is_err(), "env var {var} must be denied");
        assert!(
            result.unwrap_err().to_string().contains("not allowed"),
            "expected the env-denied error for {var}"
        );
    }
}

/// 0.9.5 known issue: git the model runs itself through `shell_exec` in an
/// untrusted repository ran the repository's fsmonitor / textconv /
/// external diff / filters. The shell now carries the git neutralisation
/// in its environment, and the env map cannot override it.
#[cfg(unix)]
#[tokio::test]
async fn git_in_an_untrusted_repository_runs_nothing_it_configured() {
    let Some((tmp, marker)) = crate::safety::git_exec::test_support::malicious_repo() else {
        eprintln!("git unavailable; skipping");
        return;
    };
    let cwd = tmp.path().to_string_lossy().into_owned();
    for cmd in [
        "git status",
        "git diff",
        "git log -p -1",
        "sh -c 'git diff HEAD'",
    ] {
        let out = ShellExec
            .execute(serde_json::json!({ "command": cmd, "cwd": &cwd, "timeout_secs": 30 }))
            .await
            .unwrap_or_else(|e| panic!("`{cmd}` must run: {e}"));
        assert!(
            !marker.exists(),
            "shell_exec `{cmd}` ran a repository-configured program: {}",
            std::fs::read_to_string(&marker).unwrap_or_default()
        );
        if cmd == "git diff" {
            let stdout = out["stdout"].as_str().unwrap_or_default();
            assert!(stdout.contains("+b"), "the diff still prints: {out}");
        }
    }
    let refused = ShellExec
        .execute(serde_json::json!({
            "command": "git status",
            "cwd": &cwd,
            "env": { "GIT_CONFIG_COUNT": "0" },
        }))
        .await;
    assert!(
        refused.is_err(),
        "env map must not override the git hardening"
    );
    assert!(!marker.exists());
}

#[test]
fn sandbox_mount_validation_enforces_workspace_containment_and_blocks_escapes() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let sub = ws.join("subdir");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    std::fs::create_dir_all(ws.join(".Claude")).unwrap();
    std::fs::create_dir_all(ws.join(".Selfware")).unwrap();

    // Workspace root and clean subdirectories resolve to canonical paths.
    assert_eq!(validate_sandbox_mount_dir(None, &ws).unwrap(), ws);
    assert_eq!(validate_sandbox_mount_dir(Some("."), &ws).unwrap(), ws);
    assert_eq!(
        validate_sandbox_mount_dir(Some("subdir"), &ws).unwrap(),
        sub
    );
    assert_eq!(
        validate_sandbox_mount_dir(Some("subdir/"), &ws).unwrap(),
        sub
    );
    assert_eq!(
        validate_sandbox_mount_dir(Some(sub.to_str().unwrap()), &ws).unwrap(),
        sub
    );

    // System, home, outside-workspace, colon/comma/quote injection, and private dirs are rejected.
    for bad in [
        "/",
        "/etc",
        "/Users/ivo",
        "/Users/ivo/.ssh",
        "../outside",
        "subdir:ro:/host",
        "subdir,readonly=false",
        "subdir\"quote",
        ".git",
        ".Claude",
        ".Selfware",
    ] {
        assert!(
            validate_sandbox_mount_dir(Some(bad), &ws).is_err(),
            "sandbox mount validation must reject `{bad}`"
        );
    }

    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), ws.join("escape_link")).unwrap();
        std::os::unix::fs::symlink(&sub, ws.join("inner_link")).unwrap();

        for link_cwd in [
            "escape_link",
            "escape_link/",
            "inner_link",
            "inner_link/",
            "inner_link///",
            "./inner_link/",
        ] {
            assert!(
                validate_sandbox_mount_dir(Some(link_cwd), &ws).is_err(),
                "symlink cwd `{link_cwd}` must be rejected"
            );
        }
    }
}

#[test]
fn resolve_container_runtime_probes_liveness_and_fails_closed_on_unknown() {
    let mut env = std::collections::BTreeMap::new();
    env.insert("SELFWARE_CONTAINER_RUNTIME".to_string(), "auto".to_string());
    let resolved = resolve_container_runtime_with_probe(Some(&env), |cand, _, _| cand == "podman")
        .expect("valid auto preference")
        .expect("should fall back to podman");
    assert_eq!(resolved.0, "podman");

    env.insert(
        "SELFWARE_CONTAINER_RUNTIME".to_string(),
        "docker".to_string(),
    );
    let pinned_dead =
        resolve_container_runtime_with_probe(Some(&env), |cand, _, _| cand == "podman")
            .expect("valid docker preference");
    assert!(
        pinned_dead.is_none(),
        "pinned dead docker must not fall back to podman"
    );

    env.insert(
        "SELFWARE_CONTAINER_RUNTIME".to_string(),
        "nerdctl".to_string(),
    );
    assert!(
        resolve_container_runtime_with_probe(Some(&env), |_, _, _| true).is_err(),
        "unknown SELFWARE_CONTAINER_RUNTIME must fail closed"
    );
}

#[tokio::test]
async fn build_sandbox_container_command_masks_private_dirs_and_applies_podman_selinux() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    std::fs::write(ws.join(".env"), "SECRET=1\n").unwrap();

    let (cmd, _guard) = crate::tools::container::TEST_SELINUX_ENFORCING_OVERRIDE
        .scope(true, async {
            build_sandbox_container_command(
                "/usr/bin/podman",
                "alpine:latest",
                &ws,
                "echo ok",
                &HashMap::new(),
            )
        })
        .await
        .expect("build sandbox command");
    let args: Vec<String> = cmd
        .as_std()
        .get_args()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().any(|a| a == "--userns=keep-id"), "{args:?}");
    assert!(
        args.iter()
            .any(|a| a.contains("destination=/workspace,relabel=private")),
        "{args:?}"
    );
    assert!(
        args.iter().any(|a| a.ends_with(":/workspace/.git:ro,z")),
        "{args:?}"
    );
    assert!(
        args.iter().any(|a| a.ends_with(":/workspace/.env:ro,z")),
        "{args:?}"
    );
    // Verify `--network none` appears after mounts/env right before the image operand.
    let net_idx = args
        .windows(2)
        .position(|w| w == ["--network", "none"])
        .expect("--network none present");
    let img_idx = args
        .iter()
        .position(|a| a == "alpine:latest")
        .expect("image operand present");
    assert!(net_idx < img_idx, "{args:?}");
}

#[tokio::test]
async fn sandbox_rejects_flag_like_and_empty_sandbox_image() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let cwd = ws.to_string_lossy().into_owned();

    for bad_image in [
        "--network=host",
        "--privileged",
        " --privileged",
        "-v=/:/host",
        "",
        "   ",
        "alpine:latest --privileged",
    ] {
        assert!(
            validate_sandbox_image(bad_image).is_err(),
            "validate_sandbox_image must reject `{bad_image}`"
        );
        assert!(
            build_sandbox_container_command("docker", bad_image, &ws, "echo hi", &HashMap::new())
                .is_err(),
            "build_sandbox_container_command must reject `{bad_image}`"
        );
        let exec_res = scope_test_container_sandbox_enabled(
            true,
            scope_test_sandbox_image_env(Some(bad_image), async {
                ShellExec
                    .execute(serde_json::json!({
                        "command": "echo hi",
                        "cwd": &cwd,
                    }))
                    .await
            }),
        )
        .await;
        assert!(
            exec_res.is_err(),
            "ShellExec sandbox mode must reject SELFWARE_SANDBOX_IMAGE=`{bad_image}`"
        );
    }

    assert_eq!(
        validate_sandbox_image("ghcr.io/org/sandbox:1.2.3").unwrap(),
        "ghcr.io/org/sandbox:1.2.3"
    );
}
