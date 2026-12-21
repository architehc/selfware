use assert_cmd::Command;
use std::path::Path;

#[allow(deprecated)]
fn isolated_selfware_cmd(workdir: &Path) -> Command {
    let home = workdir.join(".isolated_home");
    let xdg_cfg = home.join(".config");
    let xdg_data = home.join(".local/share");
    let boot_dir = home.join(".selfware/boot");
    std::fs::create_dir_all(&xdg_cfg).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    let mut cmd = Command::cargo_bin("selfware").unwrap();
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

#[test]
fn test_cli_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.arg("--version").assert().success();
}

#[test]
fn test_cli_help() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.arg("--help").assert().success();
}

#[test]
fn test_cli_chat_help() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.arg("chat").arg("--help").assert().success();
}

#[test]
fn test_cli_headless_requires_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.arg("-p").assert().failure();
}

#[test]
fn test_cli_status_json() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = isolated_selfware_cmd(dir.path());
    cmd.arg("status")
        .arg("--output-format=json")
        .assert()
        .success();
}
