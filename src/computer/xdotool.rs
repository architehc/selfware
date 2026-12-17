//! Shared xdotool / WSL-PowerShell detection and execution helpers.
//!
//! Canonical home for the input-backend probes and the `xdotool` runner that
//! the keyboard and mouse controllers previously each carried a copy of.

#[cfg(target_os = "linux")]
use anyhow::Result;
#[cfg(all(target_os = "linux", not(test)))]
use anyhow::{bail, Context};

/// Whether the `xdotool` binary is on PATH.
pub(crate) fn xdotool_available() -> bool {
    let mut cmd = std::process::Command::new("which");
    crate::safety::process_env::sanitize_std_command_env_preserve(
        &mut cmd,
        super::SESSION_ENV_VARS,
    );
    cmd.arg("xdotool")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Whether we are running on native Windows with PowerShell available.
pub(crate) fn can_use_native_windows_powershell() -> bool {
    #[cfg(all(target_os = "windows", test))]
    {
        true
    }
    #[cfg(all(target_os = "windows", not(test)))]
    {
        let mut cmd = std::process::Command::new("powershell.exe");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Write-Output ok",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Whether we are running under WSL with a working `powershell.exe` interop.
pub(crate) fn can_use_wsl_powershell() -> bool {
    is_wsl_environment() && {
        let mut cmd = std::process::Command::new("powershell.exe");
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args(["-NoProfile", "-Command", "Write-Output ok"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

pub(crate) fn is_wsl_environment() -> bool {
    std::env::var_os("WSL_INTEROP").is_some()
        || std::env::var_os("WSL_DISTRO_NAME").is_some()
        || crate::tools::file::read_to_string_capped(
            std::path::Path::new("/proc/sys/kernel/osrelease"),
            4096,
        )
        .map(|r| r.to_ascii_lowercase().contains("microsoft"))
        .unwrap_or(false)
}

/// Execute an xdotool command. Returns error if xdotool is not available.
#[cfg(all(target_os = "linux", not(test)))]
pub(crate) async fn run_xdotool(args: &[String]) -> Result<()> {
    use tokio::process::Command;

    // If no input backend was detected, fail with a clear message instead of
    // shelling out to a missing xdotool binary (which produces a raw ENOENT).
    if !xdotool_available() && !can_use_wsl_powershell() {
        bail!(
            "no input backend available: install xdotool (Linux X11) or run \
             under a supported environment"
        );
    }

    let mut cmd = Command::new("xdotool");
    crate::safety::process_env::sanitize_command_env_preserve(&mut cmd, super::SESSION_ENV_VARS);
    let output = cmd
        .args(args)
        .output()
        .await
        .context("Failed to execute xdotool. Is xdotool installed? (apt install xdotool)")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("xdotool failed (exit {}): {}", output.status, stderr.trim());
    }

    Ok(())
}

/// No-op xdotool stub for tests (avoids requiring xdotool in CI).
#[cfg(all(target_os = "linux", test))]
pub(crate) async fn run_xdotool(_args: &[String]) -> Result<()> {
    Ok(())
}
