//! Cross-platform integration tests for P1.7 bounded cancellation (`<= 2s` ack)
//! and multi-level descendant process-tree teardown (`<= 5s` tree exit),
//! exercising Windows Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` +
//! `TerminateJobObject` + `QueryInformationJobObject`) on Windows and Unix
//! process-group `SIGKILL` teardown on macOS/Linux.

use selfware::tools::process_guard::{
    is_process_alive, run_command_bounded, wait_for_pids_exit_bounded,
};
use selfware::tools::pty_shell::{cancel_all_active_sessions, PtySession};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

const ROLE_ENV: &str = "SELFWARE_JOB_CANCEL_ROLE";
const STATE_DIR_ENV: &str = "SELFWARE_JOB_CANCEL_STATE_DIR";
const DETACH_PARENT_ENV: &str = "SELFWARE_JOB_CANCEL_DETACH_PARENT";
const SPEC_FILENAME: &str = ".selfware_job_cancel_spec.txt";

/// Worker entrypoint re-executed by the integration tests below via
/// `current_exe() --ignored --exact role_worker_entrypoint --nocapture` so the
/// 3-level `parent -> child -> grandchild` tree needs zero external Python,
/// PowerShell, or netcat dependencies across macOS, Linux, `windows-2022`, and
/// `windows-11-arm`.
// Intentionally exits early without `.wait()` when `detach_parent` is set so
// the test proves `ProcessGroupGuard` / `WindowsJob` reaps detached orphans.
#[allow(clippy::zombie_processes)]
#[test]
#[ignore]
fn role_worker_entrypoint() {
    let cwd = std::env::current_dir().expect("worker cwd");
    let (role, state_dir, detach_parent) = match (
        std::env::var(ROLE_ENV).ok(),
        std::env::var(STATE_DIR_ENV).ok(),
    ) {
        (Some(r), Some(dir)) => {
            let detach = std::env::var(DETACH_PARENT_ENV)
                .ok()
                .is_some_and(|v| v == "1");
            (r, PathBuf::from(dir), detach)
        }
        _ => {
            // Fallback for sanitized shell environments (`pty_shell` strips custom env vars):
            // read the state directory and detach flag from `SPEC_FILENAME` in `cwd`.
            let spec_path = cwd.join(SPEC_FILENAME);
            let raw = std::fs::read_to_string(&spec_path)
                .expect("worker expects ROLE_ENV or .selfware_job_cancel_spec.txt in cwd");
            let mut lines = raw.lines();
            let dir = PathBuf::from(lines.next().expect("state_dir line").trim());
            let detach = lines.next().is_some_and(|l| l.trim() == "detach=1");
            ("parent".to_string(), dir, detach)
        }
    };

    let exe = std::env::current_exe().expect("current test binary path");

    match role.as_str() {
        "parent" => {
            write_atomic_text(
                &state_dir.join("parent.pid"),
                &std::process::id().to_string(),
            );
            let mut child = std::process::Command::new(&exe)
                .args([
                    "--ignored",
                    "--exact",
                    "role_worker_entrypoint",
                    "--nocapture",
                ])
                .env(ROLE_ENV, "child")
                .env(STATE_DIR_ENV, &state_dir)
                .env(DETACH_PARENT_ENV, if detach_parent { "1" } else { "0" })
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("parent failed to spawn child");
            if detach_parent {
                // Wait just until grandchild has bound its port and inherited stdout,
                // then exit the parent early to test orphan/lingering-grandchild teardown!
                let deadline = Instant::now() + Duration::from_secs(10);
                while !state_dir.join("ready.marker").exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(15));
                }
                return;
            }
            let _ = child.wait();
        }
        "child" => {
            write_atomic_text(
                &state_dir.join("child.pid"),
                &std::process::id().to_string(),
            );
            let mut grandchild = std::process::Command::new(&exe)
                .args([
                    "--ignored",
                    "--exact",
                    "role_worker_entrypoint",
                    "--nocapture",
                ])
                .env(ROLE_ENV, "grandchild")
                .env(STATE_DIR_ENV, &state_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("child failed to spawn grandchild");
            if std::env::var(DETACH_PARENT_ENV).ok().as_deref() == Some("1") {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !state_dir.join("ready.marker").exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(15));
                }
                return;
            }
            let _ = grandchild.wait();
        }
        "grandchild" => {
            let listener =
                TcpListener::bind(("127.0.0.1", 0)).expect("grandchild bind ephemeral loopback");
            let port = listener.local_addr().expect("grandchild local_addr").port();
            let my_pid = std::process::id();
            write_atomic_text(&state_dir.join("grandchild.pid"), &my_pid.to_string());
            write_atomic_text(&state_dir.join("grandchild.port"), &port.to_string());
            write_atomic_text(&state_dir.join("ready.marker"), "ready");

            // Emit readiness on inherited stdout pipe and keep BOTH `listener`
            // and `stdout` open while sleeping.
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "GRANDCHILD_READY:{my_pid}:{port}");
            let _ = out.flush();

            for _ in 0..300 {
                std::thread::sleep(Duration::from_millis(200));
            }
            drop(listener);
        }
        other => panic!("unknown worker role: {other}"),
    }
}

fn write_atomic_text(path: &Path, content: &str) {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content.as_bytes()).expect("write tmp state file");
    std::fs::rename(&tmp, path).expect("rename state file");
}

#[derive(Debug, Clone, Copy)]
struct SpawnedTreeState {
    parent_pid: u32,
    child_pid: u32,
    grandchild_pid: u32,
    port: u16,
}

async fn wait_for_tree_ready(state_dir: &Path, timeout: Duration) -> SpawnedTreeState {
    let deadline = Instant::now() + timeout;
    while !state_dir.join("ready.marker").exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for parent -> child -> grandchild tree readiness in {}",
            state_dir.display()
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let read_u32 = |name: &str| -> u32 {
        std::fs::read_to_string(state_dir.join(name))
            .unwrap_or_else(|e| panic!("missing {name}: {e}"))
            .trim()
            .parse::<u32>()
            .unwrap_or_else(|e| panic!("invalid {name}: {e}"))
    };
    let parent_pid = read_u32("parent.pid");
    let child_pid = read_u32("child.pid");
    let grandchild_pid = read_u32("grandchild.pid");
    let port = read_u32("grandchild.port") as u16;
    SpawnedTreeState {
        parent_pid,
        child_pid,
        grandchild_pid,
        port,
    }
}

fn wait_until_port_rebindable(port: u16, timeout: Duration) -> TcpListener {
    let deadline = Instant::now() + timeout;
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(rebound) => return rebound,
            Err(err) => {
                assert!(
                    Instant::now() < deadline,
                    "ephemeral loopback TCP port 127.0.0.1:{port} remained bound after tree cancellation: {err}"
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

fn shell_invoke_worker_command(exe: &Path) -> String {
    #[cfg(windows)]
    {
        format!(
            "\"{}\" --ignored --exact role_worker_entrypoint --nocapture",
            exe.display()
        )
    }
    #[cfg(not(windows))]
    {
        let escaped = exe.to_string_lossy().replace('\'', "'\"'\"'");
        format!("'{escaped}' --ignored --exact role_worker_entrypoint --nocapture")
    }
}

#[tokio::test]
async fn cancelling_bounded_command_acknowledges_under_2s_kills_3_level_tree_under_5s_and_releases_tcp_port(
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state_dir = tmp.path().join("tree_bounded");
    std::fs::create_dir_all(&state_dir).expect("create state_dir");
    let exe = std::env::current_exe().expect("current_exe");

    let mut cmd = tokio::process::Command::new(&exe);
    cmd.args([
        "--ignored",
        "--exact",
        "role_worker_entrypoint",
        "--nocapture",
    ])
    .env(ROLE_ENV, "parent")
    .env(STATE_DIR_ENV, &state_dir)
    .env(DETACH_PARENT_ENV, "0");

    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let runner_handle = tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = cancel_rx => Err("cancelled"),
            res = run_command_bounded(cmd, Duration::from_secs(60), 1024 * 1024) => Ok(res),
        }
    });

    let tree = wait_for_tree_ready(&state_dir, Duration::from_secs(15)).await;
    assert!(
        is_process_alive(tree.parent_pid),
        "parent must be alive before cancel"
    );
    assert!(
        is_process_alive(tree.child_pid),
        "child must be alive before cancel"
    );
    assert!(
        is_process_alive(tree.grandchild_pid),
        "grandchild must be alive before cancel"
    );
    assert!(
        TcpListener::bind(("127.0.0.1", tree.port)).is_err(),
        "grandchild must exclusively hold 127.0.0.1:{} before cancel",
        tree.port
    );

    // 1. Trigger cancellation and assert acknowledgement <= 2s.
    let cancel_started = Instant::now();
    let _ = cancel_tx.send(());
    let join_res = tokio::time::timeout(Duration::from_secs(2), runner_handle)
        .await
        .expect("cancel acknowledgement exceeded 2s budget")
        .expect("runner task panicked");
    let ack_elapsed = cancel_started.elapsed();
    assert!(
        join_res.is_err(),
        "runner must acknowledge cancellation rather than completing normally"
    );
    assert!(
        ack_elapsed <= Duration::from_secs(2),
        "cancel ack took {:?} (> 2s ceiling)",
        ack_elapsed
    );

    // 2. Assert complete 3-level descendant tree (`parent`, `child`, `grandchild`)
    //    exits within <= 5s of cancellation.
    let remaining_tree_budget = Duration::from_secs(5).saturating_sub(cancel_started.elapsed());
    let all_dead = tokio::task::spawn_blocking(move || {
        wait_for_pids_exit_bounded(
            &[tree.parent_pid, tree.child_pid, tree.grandchild_pid],
            remaining_tree_budget,
        )
    })
    .await
    .expect("wait_for_pids_exit_bounded join");
    let tree_exit_elapsed = cancel_started.elapsed();
    assert!(
        all_dead,
        "descendant tree survived past 5s budget (parent={} alive={}, child={} alive={}, grandchild={} alive={})",
        tree.parent_pid,
        is_process_alive(tree.parent_pid),
        tree.child_pid,
        is_process_alive(tree.child_pid),
        tree.grandchild_pid,
        is_process_alive(tree.grandchild_pid),
    );
    assert!(
        tree_exit_elapsed <= Duration::from_secs(5),
        "complete tree exit took {:?} (> 5s ceiling)",
        tree_exit_elapsed
    );

    // 3. Assert ephemeral loopback TCP listener is released and immediately re-bindable.
    let rebound_budget = Duration::from_secs(5)
        .saturating_sub(cancel_started.elapsed())
        .max(Duration::from_millis(250));
    let rebound = wait_until_port_rebindable(tree.port, rebound_budget);
    drop(rebound);

    // 4. Assert a subsequent command starts and completes cleanly with exit code 0.
    #[cfg(windows)]
    let follow_up_cmd = {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", "echo CLEAN_FOLLOWUP_OK"]);
        c
    };
    #[cfg(not(windows))]
    let follow_up_cmd = {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", "printf 'CLEAN_FOLLOWUP_OK\\n'"]);
        c
    };
    let follow_up = run_command_bounded(follow_up_cmd, Duration::from_secs(10), 64 * 1024)
        .await
        .expect("subsequent command should start and complete cleanly");
    assert!(follow_up.success());
    assert_eq!(follow_up.exit_code(), Some(0));
    assert!(
        String::from_utf8_lossy(&follow_up.stdout).contains("CLEAN_FOLLOWUP_OK"),
        "unexpected follow-up stdout: {:?}",
        String::from_utf8_lossy(&follow_up.stdout)
    );
}

#[tokio::test]
async fn cancelling_pty_shell_command_tears_down_3_level_tree_releases_port_and_runs_next_session_cleanly(
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let canon_ws = selfware::tools::workspace_root::simplify_windows_verbatim_path(
        &std::fs::canonicalize(tmp.path()).expect("canonicalize temp workspace"),
    );
    let ws_root = selfware::tools::workspace_root::WorkspaceRoot::fixed(canon_ws.clone());

    selfware::tools::workspace_root::scope(ws_root.clone(), async move {
        let state_dir = canon_ws.join("pty_tree_state");
        std::fs::create_dir_all(&state_dir).expect("create pty state_dir");
        std::fs::write(
            canon_ws.join(SPEC_FILENAME),
            format!("{}\ndetach=0\n", state_dir.display()),
        )
        .expect("write worker spec file");

        let exe = selfware::tools::workspace_root::simplify_windows_verbatim_path(
            &std::env::current_exe().expect("current_exe"),
        );
        let cmd_line = shell_invoke_worker_command(&exe);
        let canon_ws_glob = canon_ws.to_string_lossy().replace('\\', "/");
        let safety = selfware::config::SafetyConfig {
            allowed_paths: vec![
                canon_ws.to_string_lossy().into_owned(),
                format!("{canon_ws_glob}/**"),
            ],
            ..Default::default()
        };

        let mut pty =
            PtySession::new_with_cwd(None, Some(canon_ws.to_str().unwrap()), safety.clone())
                .await
                .expect("start initial PtySession");

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let ws_for_task = ws_root.clone();
        let cmd_for_task = cmd_line.clone();
        let pty_task = tokio::spawn(selfware::tools::workspace_root::scope(
            ws_for_task,
            async move {
                let outcome = tokio::select! {
                    biased;
                    _ = cancel_rx => Err("pty_command_cancelled"),
                    res = pty.send_command(&cmd_for_task, 60) => Ok(res),
                };
                // Explicitly close the session on cancellation, mirroring tool/REPL teardown.
                pty.close().await;
                outcome
            },
        ));

        let ready_deadline = Instant::now() + Duration::from_secs(15);
        while !state_dir.join("ready.marker").exists() {
            if pty_task.is_finished() {
                let detail = match pty_task.await {
                    Ok(Ok(Ok(out))) => format!(
                        "exit_code={}, timed_out={}, stdout={:?}, stderr={:?}",
                        out.exit_code, out.timed_out, out.stdout, out.stderr
                    ),
                    Ok(Ok(Err(err))) => format!("send_command error: {err:#}"),
                    Ok(Err(cancel_msg)) => format!("cancelled early: {cancel_msg}"),
                    Err(join_err) => format!("task join error: {join_err}"),
                };
                panic!(
                    "PTY worker command `{cmd_line}` exited early before writing ready.marker in {}: {detail}",
                    state_dir.display()
                );
            }
            assert!(
                Instant::now() < ready_deadline,
                "timed out waiting for PTY parent -> child -> grandchild readiness in {}",
                state_dir.display()
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let tree = wait_for_tree_ready(&state_dir, Duration::from_secs(1)).await;
        assert!(is_process_alive(tree.grandchild_pid));
        assert!(
            TcpListener::bind(("127.0.0.1", tree.port)).is_err(),
            "grandchild must hold 127.0.0.1:{} inside PTY session before cancel",
            tree.port
        );

        // 1. Cancel in-flight PTY command and assert <= 2s ack.
        let cancel_started = Instant::now();
        let _ = cancel_tx.send(());
        let pty_res = tokio::time::timeout(Duration::from_secs(2), pty_task)
            .await
            .expect("PTY cancel acknowledgement exceeded 2s budget")
            .expect("PTY task panicked");
        assert!(pty_res.is_err());
        assert!(cancel_started.elapsed() <= Duration::from_secs(2));
        let _ = cancel_all_active_sessions().await;

        // 2. Assert complete PTY descendant tree (`parent`, `child`, `grandchild`) exits <= 5s.
        let remaining_budget = Duration::from_secs(5).saturating_sub(cancel_started.elapsed());
        let all_dead = tokio::task::spawn_blocking(move || {
            wait_for_pids_exit_bounded(
                &[tree.parent_pid, tree.child_pid, tree.grandchild_pid],
                remaining_budget,
            )
        })
        .await
        .expect("join wait_for_pids_exit_bounded");
        assert!(
            all_dead,
            "PTY descendant tree survived past 5s budget (parent_alive={}, child_alive={}, grandchild_alive={})",
            is_process_alive(tree.parent_pid),
            is_process_alive(tree.child_pid),
            is_process_alive(tree.grandchild_pid),
        );
        assert!(cancel_started.elapsed() <= Duration::from_secs(5));

        // 3. Assert ephemeral TCP listener is released and immediately re-bindable.
        let rebound = wait_until_port_rebindable(tree.port, Duration::from_secs(1));
        drop(rebound);

        // 4. Assert a subsequent PTY session starts and runs a fresh command cleanly!
        let mut next_pty =
            PtySession::new_with_cwd(None, Some(canon_ws.to_str().unwrap()), safety)
                .await
                .expect("subsequent PtySession must start cleanly after cancel");
        let out = next_pty
            .send_command("echo NEXT_PTY_TASK_OK", 10)
            .await
            .expect("subsequent PTY command must succeed");
        assert_eq!(out.exit_code, 0);
        assert!(!out.timed_out);
        assert!(
            out.stdout.contains("NEXT_PTY_TASK_OK"),
            "unexpected subsequent PTY stdout: {:?}",
            out.stdout
        );
        next_pty.close().await;
    })
    .await;
}

#[tokio::test]
async fn detached_grandchild_holding_pipe_and_port_after_parent_exit_is_terminated_within_5s() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state_dir = tmp.path().join("tree_detached_grandchild");
    std::fs::create_dir_all(&state_dir).expect("create state_dir");
    let exe = std::env::current_exe().expect("current_exe");

    let mut cmd = tokio::process::Command::new(&exe);
    cmd.args([
        "--ignored",
        "--exact",
        "role_worker_entrypoint",
        "--nocapture",
    ])
    .env(ROLE_ENV, "parent")
    .env(STATE_DIR_ENV, &state_dir)
    .env(DETACH_PARENT_ENV, "1");

    let started = Instant::now();
    let bounded_out = run_command_bounded(cmd, Duration::from_secs(30), 1024 * 1024)
        .await
        .expect("run_command_bounded should detect and kill lingering grandchild");

    let tree = wait_for_tree_ready(&state_dir, Duration::from_secs(1)).await;
    assert!(
        bounded_out.killed_descendants,
        "lingering grandchild holding stdout pipe must trigger descendant kill"
    );
    assert!(
        wait_for_pids_exit_bounded(&[tree.grandchild_pid], Duration::from_secs(2)),
        "lingering grandchild PID {} must be dead after Job Object / PG kill",
        tree.grandchild_pid
    );
    assert!(
        started.elapsed() <= Duration::from_secs(10),
        "lingering grandchild cleanup took unexpectedly long: {:?}",
        started.elapsed()
    );
    let rebound = wait_until_port_rebindable(tree.port, Duration::from_secs(1));
    drop(rebound);
}
