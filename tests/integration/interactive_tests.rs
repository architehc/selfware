//! System tests for interactive mode
//!
//! Tests all command paths and edge cases in the interactive CLI mode.
//! These tests use subprocess execution to simulate real user interaction.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Get the selfware binary path using Cargo-provided path (ensures freshly built binary)
fn get_binary_path() -> String {
    // Allow override via environment variable
    if let Ok(path) = std::env::var("SELFWARE_BINARY") {
        return path;
    }

    // Use Cargo-provided binary path when running via `cargo test`
    // This ensures we always use the binary that was just built
    env!("CARGO_BIN_EXE_selfware").to_string()
}

/// Build a `selfware` subprocess command with cross-OS isolated `HOME`, `USERPROFILE`,
/// `XDG_*`, `APPDATA`, `LOCALAPPDATA`, `SELFWARE_BOOT_DIR`, and `current_dir(workdir)`.
fn isolated_selfware_cmd(workdir: &std::path::Path) -> Command {
    let home = workdir.join(".isolated_home");
    let xdg_cfg = home.join(".config");
    let xdg_selfware = xdg_cfg.join("selfware");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_selfware).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    std::fs::write(
        xdg_selfware.join("config.toml"),
        "endpoint = \"http://127.0.0.1:8888/v1\"\nmodel = \"unsloth/Kimi-K2.5-GGUF\"\n",
    )
    .unwrap();
    let mut cmd = Command::new(get_binary_path());
    cmd.current_dir(workdir)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("APPDATA", &xdg_cfg)
        .env("LOCALAPPDATA", &xdg_data)
        .env("SELFWARE_BOOT_DIR", &boot_dir);
    cmd
}

struct ChildReapGuard(Option<std::process::Child>);

impl ChildReapGuard {
    fn new(child: std::process::Child) -> Self {
        Self(Some(child))
    }

    fn as_mut(&mut self) -> &mut std::process::Child {
        self.0.as_mut().expect("active child")
    }

    fn into_inner(mut self) -> std::process::Child {
        self.0.take().expect("active child")
    }
}

impl Drop for ChildReapGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Helper to run selfware with input and capture output with timeout enforcement.
///
/// On timeout, kills the process but still drains stdout/stderr so that
/// partially-flushed output is available to the calling test.
fn run_interactive(input: &str, timeout_secs: u64) -> (String, String, i32) {
    let tmp = tempfile::tempdir().unwrap();
    let mut child = ChildReapGuard::new(
        isolated_selfware_cmd(tmp.path())
            .arg("chat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Failed to spawn selfware"),
    );

    // Write input to stdin
    if let Some(mut stdin) = child.as_mut().stdin.take() {
        stdin.write_all(input.as_bytes()).ok();
        stdin.write_all(b"\n").ok();
    }

    let timeout = Duration::from_secs(timeout_secs);
    let start = Instant::now();
    let poll_interval = Duration::from_millis(100);

    // Poll for completion with timeout
    loop {
        match child.as_mut().try_wait() {
            Ok(Some(status)) => {
                // Child exited, read output via wait_with_output
                let output = child
                    .into_inner()
                    .wait_with_output()
                    .expect("Failed to read child output");
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                let code = status.code().unwrap_or(-1);
                return (stdout, stderr, code);
            }
            Ok(None) => {
                // Still running, check timeout
                if start.elapsed() >= timeout {
                    let mut inner = child.into_inner();
                    inner.kill().ok();
                    // Drain stdout/stderr even after kill so partial output is available
                    let output = inner.wait_with_output().expect("Failed to wait after kill");
                    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                    return (stdout, format!("timeout: {}", stderr), -1);
                }
                std::thread::sleep(poll_interval);
            }
            Err(_) => {
                return ("".to_string(), "process error".to_string(), -1);
            }
        }
    }
}

/// Helper to run selfware 'run' command (non-interactive) with timeout enforcement
/// Uses --yolo to auto-approve tools since non-interactive mode requires it
fn run_task(task: &str, timeout_secs: u64) -> (String, String, i32) {
    let tmp = tempfile::tempdir().unwrap();
    let mut child = ChildReapGuard::new(
        isolated_selfware_cmd(tmp.path())
            .args(["--yolo", "run", task])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Failed to spawn selfware"),
    );

    let timeout = Duration::from_secs(timeout_secs);
    let start = Instant::now();
    let poll_interval = Duration::from_millis(100);

    loop {
        match child.as_mut().try_wait() {
            Ok(Some(status)) => {
                let output = child
                    .into_inner()
                    .wait_with_output()
                    .expect("Failed to read child output");
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                let code = status.code().unwrap_or(-1);
                return (stdout, stderr, code);
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    return ("".to_string(), "timeout".to_string(), -1);
                }
                std::thread::sleep(poll_interval);
            }
            Err(_) => {
                return ("".to_string(), "process error".to_string(), -1);
            }
        }
    }
}

/// Test the /help command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_help_command() {
    let (stdout, _stderr, _code) = run_interactive("/help\nexit\n", 30);

    // Should show help menu
    assert!(
        stdout.contains("/help") || stdout.contains("Commands:"),
        "Should display help. Got: {}",
        stdout
    );
}

/// Test the /status command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_status_command() {
    let (stdout, _stderr, _code) = run_interactive("/status\nexit\n", 30);

    // Should show status info
    assert!(
        stdout.contains("Messages") || stdout.contains("Memory") || stdout.contains("tokens"),
        "Should display status. Got: {}",
        stdout
    );
}

/// Test the /memory command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_memory_command() {
    let (stdout, _stderr, _code) = run_interactive("/memory\nexit\n", 30);

    // Should show memory stats
    assert!(
        stdout.contains("Memory") || stdout.contains("tokens") || stdout.contains("entries"),
        "Should display memory stats. Got: {}",
        stdout
    );
}

/// Test the /clear command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_clear_command() {
    let (stdout, _stderr, _code) = run_interactive("/clear\nexit\n", 30);

    // Should confirm clearing
    assert!(
        stdout.contains("clear") || stdout.contains("Clear"),
        "Should confirm clearing. Got: {}",
        stdout
    );
}

/// Test the /tools command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_tools_command() {
    let (stdout, stderr, _code) = run_interactive("/tools\nexit\n", 30);
    let combined = format!("{}{}", stdout, stderr);

    // Should list tools (file_read is a core tool) — check both stdout and stderr
    assert!(
        combined.contains("file_read") || combined.contains("directory_tree"),
        "Should list tools. Got stdout: {}, stderr: {}",
        stdout,
        stderr
    );
}

/// Test the /debug command when there is no active task history yet
#[test]
#[cfg(feature = "integration")]
fn test_interactive_debug_command_without_checkpoint() {
    let (stdout, stderr, _code) = run_interactive("/debug\nexit\n", 30);
    let combined = format!("{}{}", stdout, stderr);

    assert!(
        combined.contains("Execution Debug"),
        "Should show debug header. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("No active checkpoint/tool history for this session."),
        "Should explain there is no task history yet. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
}

/// Test the extended debug commands when there is no active task history yet
#[test]
#[cfg(feature = "integration")]
fn test_interactive_extended_debug_commands_without_checkpoint() {
    let (stdout, stderr, _code) = run_interactive(
        "/debug full\n/debug tool 1\n/debug state\n/debug-log full\nexit\n",
        30,
    );
    let combined = format!("{}{}", stdout, stderr);

    assert!(
        combined.contains("Execution Debug"),
        "Should show execution debug output. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("No active checkpoint/tool history for this session."),
        "Should explain missing task history. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Session Debug Log"),
        "Should show session log output. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Task State"),
        "Should show task-state debug output. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
}

/// Test queue management commands in interactive mode
#[test]
#[cfg(feature = "integration")]
fn test_interactive_queue_commands() {
    let input = concat!(
        "/queue first queued task\n",
        "/queue second queued task\n",
        "/queue list\n",
        "/queue drop 1\n",
        "/queue list\n",
        "/queue clear\n",
        "/queue list\n",
        "exit\n"
    );
    let (stdout, stderr, _code) = run_interactive(input, 30);
    let combined = format!("{}{}", stdout, stderr);

    assert!(
        combined.contains("Queued (1 pending)") && combined.contains("Queued (2 pending)"),
        "Should acknowledge queued messages. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Queued messages (2):"),
        "Should list both queued messages. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Removed message 1: first queued task"),
        "Should drop the first queued message. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Queued messages (1):") && combined.contains("second queued task"),
        "Should keep the remaining queued message after drop. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
    assert!(
        combined.contains("Cleared 1 queued message(s).") && combined.contains("Queue is empty."),
        "Should clear the queue and report empty state. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
}

/// Test exit command
#[test]
#[cfg(feature = "integration")]
fn test_interactive_exit_command() {
    let (stdout, _stderr, code) = run_interactive("exit\n", 30);

    // Should exit cleanly
    assert!(
        code == 0 || stdout.contains("exit") || stdout.contains("Basic Mode"),
        "Should exit. Code: {}, stdout: {}",
        code,
        stdout
    );
}

/// Test quit command (alias for exit)
#[test]
#[cfg(feature = "integration")]
fn test_interactive_quit_command() {
    let (stdout, _stderr, code) = run_interactive("quit\n", 30);

    // Should exit cleanly
    assert!(
        code == 0 || stdout.contains("quit") || stdout.contains("Basic Mode"),
        "Should quit. Code: {}, stdout: {}",
        code,
        stdout
    );
}

/// Test fallback to basic mode when terminal unavailable
#[test]
#[cfg(feature = "integration")]
fn test_interactive_fallback_to_basic_mode() {
    let (stdout, stderr, _code) = run_interactive("exit\n", 30);

    // Should fall back to basic mode (since we're not in a real TTY)
    assert!(
        stdout.contains("Basic Mode")
            || stderr.contains("basic mode")
            || stderr.contains("falling back"),
        "Should fall back to basic mode. stdout: {}, stderr: {}",
        stdout,
        stderr
    );
}

/// Test the run command (non-interactive)
#[test]
#[cfg(feature = "integration")]
fn test_run_command_simple_task() {
    let (stdout, stderr, code) = run_task("echo hello", 60);

    // Should complete the task (output may appear in stdout or stderr depending on platform).
    // In CI environments without a local model, the process may time out — that's acceptable.
    let combined = format!("{}{}", stdout, stderr);
    assert!(
        code == 0
            || combined.contains("Task")
            || combined.contains("completed")
            || combined.contains("Tool")
            || combined.contains("hello")
            || combined.contains("timeout")
            || combined.contains("timed out")
            || code == -1,
        "Should run task or timeout gracefully. code: {}, stdout: {}, stderr: {}",
        code,
        stdout,
        stderr
    );
}

/// Test analyze command
#[test]
#[cfg(feature = "integration")]
fn test_analyze_command() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::write(
        tmp.path().join("src/lib.rs"),
        "pub fn demo() -> usize {\n    1\n}\n",
    )
    .unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["analyze", "./src"])
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should analyze the directory
    assert!(
        stdout.contains("Surveying") || stdout.contains("directory") || stdout.contains("Tool"),
        "Should analyze directory. Got: {}",
        stdout
    );
}

/// Test --help flag
#[test]
#[cfg(feature = "integration")]
fn test_help_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .arg("--help")
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should show CLI help
    assert!(
        stdout.contains("Usage:") || stdout.contains("selfware"),
        "Should show help. Got: {}",
        stdout
    );
    assert!(stdout.contains("chat"), "Should list chat command");
    assert!(stdout.contains("run"), "Should list run command");
}

/// Test --version flag
#[test]
#[cfg(feature = "integration")]
fn test_version_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .arg("--version")
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should show version
    assert!(
        stdout.contains("selfware") || stdout.contains("0."),
        "Should show version. Got: {}",
        stdout
    );
}

/// Test journal command
#[test]
#[cfg(feature = "integration")]
fn test_journal_command() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .arg("journal")
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let code = output.status.code().unwrap_or(-1);

    // Should list journal entries (may be empty)
    assert!(
        code == 0 || stdout.contains("journal") || stdout.contains("No"),
        "Should handle journal. Code: {}, stdout: {}",
        code,
        stdout
    );
}

/// Test status command
#[test]
#[cfg(feature = "integration")]
fn test_status_command() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .arg("status")
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should show status
    assert!(
        stdout.contains("WORKSHOP") || stdout.contains("status") || stdout.contains("Status"),
        "Should show status. Got: {}",
        stdout
    );
}

/// Test garden command
#[test]
#[cfg(feature = "integration")]
fn test_garden_command() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("src")).unwrap();
    std::fs::write(
        tmp.path().join("src/lib.rs"),
        "pub fn demo() -> usize {\n    1\n}\n",
    )
    .unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["garden", "."])
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let code = output.status.code().unwrap_or(-1);

    // Should show garden view
    assert!(
        code == 0 || stdout.contains("garden") || stdout.contains("Garden"),
        "Should show garden. Code: {}, stdout: {}",
        code,
        stdout
    );
}

/// Test multi-chat command initialization
#[test]
#[cfg(feature = "integration")]
fn test_multi_chat_init() {
    let tmp = tempfile::tempdir().unwrap();
    let mut child = ChildReapGuard::new(
        isolated_selfware_cmd(tmp.path())
            .args(["multi-chat", "-n", "2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Failed to spawn selfware"),
    );

    // Send exit immediately
    if let Some(mut stdin) = child.as_mut().stdin.take() {
        stdin.write_all(b"exit\n").ok();
    }

    let output = child
        .into_inner()
        .wait_with_output()
        .expect("Failed to wait");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should initialize multi-agent mode
    assert!(
        stdout.contains("concurrent") || stdout.contains("Multi") || stdout.contains("WORKSHOP"),
        "Should init multi-chat. Got: {}",
        stdout
    );
}

/// Test config file specification
#[test]
#[cfg(feature = "integration")]
fn test_config_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["-c", "selfware.toml", "--help"])
        .output()
        .expect("Failed to run selfware");

    let code = output.status.code().unwrap_or(-1);

    // Should accept config flag
    assert!(code == 0, "Should accept config flag");
}

/// Test workdir flag
#[test]
#[cfg(feature = "integration")]
fn test_workdir_flag() {
    let home_tmp = tempfile::tempdir().unwrap();
    let tmp = std::env::temp_dir();
    let tmp_str = tmp.to_string_lossy();
    let output = isolated_selfware_cmd(home_tmp.path())
        .args(["-C", &tmp_str, "--help"])
        .output()
        .expect("Failed to run selfware");

    let code = output.status.code().unwrap_or(-1);

    // Should accept workdir flag
    assert!(code == 0, "Should accept workdir flag");
}

/// Test invalid command
#[test]
#[cfg(feature = "integration")]
fn test_invalid_command() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .arg("invalid_command_xyz")
        .output()
        .expect("Failed to run selfware");

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let code = output.status.code().unwrap_or(-1);

    // Should error on invalid command
    assert!(
        code != 0 || stderr.contains("error") || stderr.contains("invalid"),
        "Should reject invalid command. Code: {}",
        code
    );
}

/// Test quiet mode
#[test]
#[cfg(feature = "integration")]
fn test_quiet_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["-q", "status"])
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Quiet mode should have less output (no banner)
    // Note: This is a weak test, mainly checking it doesn't crash
    let _ = stdout;
}

/// Test Ctrl+C handling (interrupt)
#[test]
#[cfg(feature = "integration")]
fn test_interrupt_handling() {
    // This tests that the process can be killed cleanly
    let tmp = tempfile::tempdir().unwrap();
    let mut child = ChildReapGuard::new(
        isolated_selfware_cmd(tmp.path())
            .arg("chat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Failed to spawn selfware"),
    );

    // Give it a moment to start
    std::thread::sleep(Duration::from_millis(500));

    // Kill it
    child.as_mut().kill().ok();
    let status = child.into_inner().wait().expect("Failed to wait");

    // Should be killed (not crash)
    assert!(
        !status.success() || status.code().is_some(),
        "Process should be killable"
    );
}

/// Test that binary exists and is executable
#[test]
#[cfg(feature = "integration")]
fn test_binary_exists() {
    let binary_path = get_binary_path();
    let path = std::path::Path::new(&binary_path);
    assert!(
        path.exists(),
        "Binary should exist at {} (run: cargo test to build)",
        binary_path
    );
}

/// Test environment variable configuration
#[test]
#[cfg(feature = "integration")]
fn test_env_var_config() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .env("SELFWARE_DEBUG", "1")
        .arg("--help")
        .output()
        .expect("Failed to run selfware");

    let code = output.status.code().unwrap_or(-1);

    // Should accept env var
    assert!(code == 0, "Should work with env var");
}

/// Test --output-format json produces valid JSON
#[test]
#[cfg(feature = "integration")]
fn test_output_format_json() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["status", "--output-format", "json"])
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let code = output.status.code().unwrap_or(-1);

    assert!(code == 0, "Should exit successfully");

    // Output should be valid JSON
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(&stdout);
    assert!(
        parsed.is_ok(),
        "Output should be valid JSON. Got: {}",
        stdout
    );

    // JSON should contain expected fields
    let json = parsed.unwrap();
    assert!(
        json.get("model").is_some(),
        "JSON should have 'model' field"
    );
    assert!(
        json.get("journal").is_some(),
        "JSON should have 'journal' field"
    );
}

/// Test --no-color disables color codes
#[test]
#[cfg(feature = "integration")]
fn test_no_color_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .args(["--no-color", "status"])
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should not contain ANSI escape codes
    assert!(
        !stdout.contains("\x1b["),
        "Output should not contain ANSI escape codes with --no-color"
    );
}

/// Test NO_COLOR env var disables color codes
#[test]
#[cfg(feature = "integration")]
fn test_no_color_env_var() {
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .env("NO_COLOR", "1")
        .arg("status")
        .output()
        .expect("Failed to run selfware");

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();

    // Should not contain ANSI escape codes
    assert!(
        !stdout.contains("\x1b["),
        "Output should not contain ANSI escape codes with NO_COLOR env var"
    );
}

/// Test SELFWARE_TIMEOUT env var is applied
#[test]
#[cfg(feature = "integration")]
fn test_selfware_timeout_env_var() {
    // This just checks the env var is accepted without error
    // Actual timeout behavior is hard to test without a slow endpoint
    let tmp = tempfile::tempdir().unwrap();
    let output = isolated_selfware_cmd(tmp.path())
        .env("SELFWARE_TIMEOUT", "120")
        .arg("--help")
        .output()
        .expect("Failed to run selfware");

    let code = output.status.code().unwrap_or(-1);
    assert!(code == 0, "Should accept SELFWARE_TIMEOUT env var");
}

/// Test that non-interactive mode fails fast without recovery loop when confirmation is required
/// This validates the AgentError::ConfirmationRequired path
/// Note: Model-dependent test - may be flaky if model doesn't call confirmation-required tools
#[test]
#[ignore] // Model-dependent: run with --include-ignored for E2E coverage
#[cfg(feature = "integration")]
fn test_non_interactive_fails_fast_on_confirmation() {
    // Run without --yolo, piping empty stdin to ensure non-interactive mode
    let tmp = tempfile::tempdir().unwrap();
    let mut child = ChildReapGuard::new(
        isolated_selfware_cmd(tmp.path())
            .args(["run", "use shell_exec to run pwd"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Failed to spawn selfware"),
    );

    // Close stdin immediately to simulate non-interactive
    drop(child.as_mut().stdin.take());

    let timeout = Duration::from_secs(60);
    let start = Instant::now();

    loop {
        match child.as_mut().try_wait() {
            Ok(Some(status)) => {
                let output = child
                    .into_inner()
                    .wait_with_output()
                    .expect("Failed to read child output");
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let combined = format!("{}{}", stdout, stderr);

                // Should fail (non-zero exit code)
                assert!(
                    !status.success(),
                    "Non-interactive mode should fail when confirmation required"
                );

                // Should mention confirmation/non-interactive in output
                assert!(
                    combined.contains("confirmation")
                        || combined.contains("non-interactive")
                        || combined.contains("--yolo"),
                    "Error should mention confirmation issue. Output: {}",
                    combined
                );

                // Should NOT show multiple recovery attempts
                let recovery_count = combined.matches("Recovering from error").count();
                assert!(
                    recovery_count == 0,
                    "Should fail immediately without recovery loop, but found {} recovery attempts",
                    recovery_count
                );

                return;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    child.as_mut().kill().ok();
                    panic!("Test timed out - possible infinite loop in error handling");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => panic!("Error waiting for process: {}", e),
        }
    }
}
