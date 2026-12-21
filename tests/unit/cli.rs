//! CLI tests that spawn the real `selfware` binary.

use std::path::{Path, PathBuf};

use predicates::boolean::PredicateBooleanExt;

fn bug_investigation_swl() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/bug_investigation.swl")
}

#[allow(deprecated)]
fn isolated_selfware_cmd(workdir: &Path) -> assert_cmd::Command {
    let home = workdir.join(".isolated_home");
    let xdg_cfg = home.join(".config");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_cfg).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    let mut cmd = assert_cmd::Command::cargo_bin("selfware").unwrap();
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

#[cfg(unix)]
fn configure_isolated_std_cmd(cmd: &mut std::process::Command, workdir: &Path) {
    let home = workdir.join(".isolated_home");
    let xdg_cfg = home.join(".config");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_cfg).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    cmd.current_dir(workdir)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("APPDATA", &xdg_cfg)
        .env("LOCALAPPDATA", &xdg_data)
        .env("SELFWARE_BOOT_DIR", &boot_dir);
}

#[test]
fn workflow_codegen_prints_rust_stub() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.args(["workflow", "codegen"])
        .arg(bug_investigation_swl())
        .assert()
        .success()
        .stdout(predicates::str::is_empty().not());
}

/// P1-4/P1-5 regression: `multi-chat --help` must list the optional one-shot
/// task argument and the global `--coordinator` flag (both used to be
/// absent — the flag was even a parse error after the subcommand).
#[test]
fn multi_chat_help_mentions_task_and_coordinator() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.args(["multi-chat", "--help"])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("[TASK]").and(predicates::str::contains("--coordinator")),
        );
}

/// P1-5 regression: `multi-chat --coordinator` must parse (previously exit 2,
/// "unexpected argument '--coordinator'"). With a missing config file it
/// fails later on config load — not on clap.
#[test]
fn multi_chat_trailing_coordinator_flag_is_not_a_parse_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing_cfg = dir.path().join("definitely-missing.toml");
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.args(["multi-chat", "--coordinator", "noop", "-c"])
        .arg(&missing_cfg)
        .assert()
        .failure()
        .stderr(predicates::str::contains("unexpected argument").not());
}

/// Regression test for the Windows stack overflow: building the clap
/// command tree plus polling the `cli::run()` dispatch needs more stack
/// than Windows' 1MB main-thread default (debug builds). The binary
/// runs its real entry point on a dedicated large-stack thread, so it
/// must work even when the process main-thread stack is tiny.
#[cfg(unix)]
#[allow(deprecated)]
#[test]
fn binary_runs_with_tiny_main_thread_stack() {
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let bin = assert_cmd::cargo::cargo_bin("selfware");
    let swl = bug_investigation_swl();
    let mut cmd = Command::new("bash");
    configure_isolated_std_cmd(&mut cmd, dir.path());
    let output = cmd
        .arg("-c")
        .arg("ulimit -s 1024; exec \"$0\" workflow codegen \"$1\"")
        .arg(bin)
        .arg(swl)
        .output()
        .expect("failed to spawn bash wrapper");
    assert!(
        output.status.success(),
        "binary failed under a 1MB main-thread stack: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.stdout.is_empty());
}

/// Regression: non-LLM inspection/codegen commands (`workflow codegen`, `workflow validate`,
/// `status`, etc.) must not attempt to auto-start a local neural boot server on port 8787
/// even when the loaded config targets `http://127.0.0.1:8787/v1` with an oversized or
/// unreachable local GGUF context setting.
#[test]
fn workflow_codegen_skips_boot_server_autostart_on_port_8787_config() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cfg_path = tmp.path().join("port8787.toml");
    std::fs::write(
        &cfg_path,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"qwen3.8-27b\"\ncontext_length = 524288\n",
    )
    .expect("write config");

    let mut cmd = isolated_selfware_cmd(tmp.path());
    cmd.arg("-c")
        .arg(&cfg_path)
        .args(["workflow", "codegen"])
        .arg(bug_investigation_swl())
        .assert()
        .success()
        .stdout(predicates::str::is_empty().not());
}
