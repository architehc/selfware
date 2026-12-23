//! Container Runtime Detection
//!
//! Detects and manages Docker and Podman container runtimes.

use crate::safety::process_env::SanitizedEnvExt;
use anyhow::Result;
use std::future::Future;
use std::time::Duration;
use tokio::process::Command;

const RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Environment variable allowing operators to pin or disable runtime fallback.
pub const CONTAINER_RUNTIME_OVERRIDE_ENV: &str = "SELFWARE_CONTAINER_RUNTIME";

/// Detected container runtime
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerRuntime {
    Docker,
    Podman,
}

impl ContainerRuntime {
    pub fn command(&self) -> &'static str {
        match self {
            ContainerRuntime::Docker => "docker",
            ContainerRuntime::Podman => "podman",
        }
    }
}

/// Parsed runtime preference from `runtime` arg or `SELFWARE_CONTAINER_RUNTIME`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimePreference {
    Auto,
    Docker,
    Podman,
}

/// Runtime capabilities probed from the daemon/host configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    pub rootless: bool,
    pub memory_swap: bool,
}

/// Resolved compose invocation for Docker or Podman.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComposeCommand {
    pub program: &'static str,
    pub subcommand: Option<&'static str>,
}

impl ComposeCommand {
    pub fn display(&self) -> String {
        match self.subcommand {
            Some(sub) => format!("{} {sub}", self.program),
            None => self.program.to_string(),
        }
    }
}

/// Parse a runtime preference string (`auto`, `docker`, or `podman`).
/// Fails closed on any unrecognized value.
pub fn parse_runtime_preference(raw: &str, source: &str) -> Result<RuntimePreference> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(RuntimePreference::Auto),
        "docker" => Ok(RuntimePreference::Docker),
        "podman" => Ok(RuntimePreference::Podman),
        other => {
            anyhow::bail!("Invalid {source} '{other}'. Expected 'auto', 'docker', or 'podman'.")
        }
    }
}

pub fn resolve_runtime_preference(
    preferred: Option<&str>,
    env_override: Option<&str>,
) -> Result<RuntimePreference> {
    let parse_env = || match env_override {
        Some(raw) if !raw.trim().is_empty() => {
            parse_runtime_preference(raw, CONTAINER_RUNTIME_OVERRIDE_ENV)
        }
        _ => Ok(RuntimePreference::Auto),
    };

    match preferred {
        Some(raw) => match parse_runtime_preference(raw, "runtime")? {
            RuntimePreference::Auto => parse_env(),
            explicit => Ok(explicit),
        },
        None => parse_env(),
    }
}

fn probe_program_kind(program: &str) -> Option<&'static str> {
    let base = std::path::Path::new(program)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(program);
    match base {
        "docker" | "docker.exe" => Some("docker"),
        "docker-compose" | "docker-compose.exe" => Some("docker-compose"),
        "podman" | "podman.exe" => Some("podman"),
        "podman-compose" | "podman-compose.exe" => Some("podman-compose"),
        _ => None,
    }
}

async fn run_probe_command(
    program: &str,
    args: &[&str],
) -> Option<crate::tools::process_guard::BoundedCommandOutput> {
    let offline = crate::boot::offline_fallback::is_process_offline_mode();
    if offline
        && crate::tools::validate_offline_container_daemon_env_map(
            probe_program_kind(program),
            |_| None,
            None,
            "container_runtime_probe",
        )
        .is_err()
    {
        return None;
    }
    let mut cmd = Command::new(program);
    cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
    if offline {
        for &key in crate::tools::OFFLINE_SCRUBBED_CONTAINER_DAEMON_ENV {
            cmd.env_remove(key);
        }
    }
    cmd.args(args);
    crate::tools::process_guard::run_command_bounded(cmd, RUNTIME_PROBE_TIMEOUT, 65_536)
        .await
        .ok()
}

/// Probe whether the container runtime CLI is present AND its daemon/machine is responsive.
pub async fn probe_runtime_info(rt: ContainerRuntime) -> bool {
    run_probe_command(rt.command(), &["info"])
        .await
        .is_some_and(|out| out.status.success())
}

pub(crate) async fn detect_runtime_with_probe<F, Fut>(
    preferred: Option<&str>,
    env_override: Option<&str>,
    mut probe: F,
) -> Result<ContainerRuntime>
where
    F: FnMut(ContainerRuntime) -> Fut,
    Fut: Future<Output = bool>,
{
    let offline = crate::boot::offline_fallback::is_process_offline_mode();
    if offline {
        crate::tools::validate_offline_container_daemon_env_map(
            None,
            |_| None,
            None,
            "container_runtime_probe",
        )?;
    }
    match resolve_runtime_preference(preferred, env_override)? {
        RuntimePreference::Docker => {
            if offline {
                crate::tools::validate_offline_container_daemon_env_map(
                    Some("docker"),
                    |_| None,
                    None,
                    "container_runtime_probe",
                )?;
            }
            if probe(ContainerRuntime::Docker).await {
                Ok(ContainerRuntime::Docker)
            } else {
                Err(anyhow::anyhow!(
                    "Container runtime 'docker' was requested, but 'docker info' failed or timed out. Start Docker or unset {CONTAINER_RUNTIME_OVERRIDE_ENV}."
                ))
            }
        }
        RuntimePreference::Podman => {
            if offline {
                crate::tools::validate_offline_container_daemon_env_map(
                    Some("podman"),
                    |_| None,
                    None,
                    "container_runtime_probe",
                )?;
            }
            if probe(ContainerRuntime::Podman).await {
                Ok(ContainerRuntime::Podman)
            } else {
                Err(anyhow::anyhow!(
                    "Container runtime 'podman' was requested, but 'podman info' failed or timed out. Start Podman / `podman machine start` or unset {CONTAINER_RUNTIME_OVERRIDE_ENV}."
                ))
            }
        }
        RuntimePreference::Auto => {
            if offline {
                crate::tools::validate_offline_container_daemon_env_map(
                    Some("docker"),
                    |_| None,
                    None,
                    "container_runtime_probe",
                )?;
            }
            if probe(ContainerRuntime::Docker).await {
                return Ok(ContainerRuntime::Docker);
            }
            if offline {
                crate::tools::validate_offline_container_daemon_env_map(
                    Some("podman"),
                    |_| None,
                    None,
                    "container_runtime_probe",
                )?;
            }
            if probe(ContainerRuntime::Podman).await {
                return Ok(ContainerRuntime::Podman);
            }
            Err(anyhow::anyhow!(
                "No responsive container runtime found (checked 'docker info' and 'podman info'). Please install and start Docker or Podman."
            ))
        }
    }
}

/// Detect available responsive container runtime (prefers Docker, falls back to Podman).
/// Honors `SELFWARE_CONTAINER_RUNTIME=auto|docker|podman` and fails closed on invalid values.
pub async fn detect_runtime() -> Result<ContainerRuntime> {
    get_runtime(None).await
}

/// Get container runtime, with optional override (`auto`, `docker`, `podman`).
/// Verifies daemon liveness via `<rt> info` and fails closed on invalid or unresponsive pinned runtimes.
pub async fn get_runtime(preferred: Option<&str>) -> Result<ContainerRuntime> {
    let env_override = std::env::var(CONTAINER_RUNTIME_OVERRIDE_ENV).ok();
    detect_runtime_with_probe(preferred, env_override.as_deref(), probe_runtime_info).await
}

pub(crate) fn parse_podman_capabilities_json(raw: &str) -> RuntimeCapabilities {
    let default_rootless = {
        #[cfg(unix)]
        {
            unsafe { libc::geteuid() != 0 }
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return RuntimeCapabilities {
            rootless: default_rootless,
            memory_swap: false,
        };
    };
    let rootless = val
        .pointer("/host/security/rootless")
        .and_then(|v| v.as_bool())
        .unwrap_or(default_rootless);
    let swap_total = val
        .pointer("/host/swapTotal")
        .and_then(|v| v.as_u64())
        .or_else(|| val.pointer("/host/swapFree").and_then(|v| v.as_u64()))
        .unwrap_or(0);
    // Rootless / cgroupv2 Podman commonly rejects `--memory-swap` unless swap
    // delegation is explicitly enabled; treat rootless as no memory-swap.
    let memory_swap = !rootless && swap_total > 0;
    RuntimeCapabilities {
        rootless,
        memory_swap,
    }
}

/// Probe runtime capabilities (rootless mode, `--memory-swap` support).
pub async fn runtime_capabilities(rt: ContainerRuntime) -> RuntimeCapabilities {
    match rt {
        ContainerRuntime::Docker => RuntimeCapabilities {
            rootless: false,
            memory_swap: true,
        },
        ContainerRuntime::Podman => {
            if let Some(out) = run_probe_command("podman", &["info", "--format", "json"]).await {
                if out.status.success() {
                    return parse_podman_capabilities_json(&String::from_utf8_lossy(&out.stdout));
                }
            }
            parse_podman_capabilities_json("")
        }
    }
}

pub(crate) async fn resolve_compose_command_with_probe<F, Fut>(
    rt: ContainerRuntime,
    mut probe: F,
) -> ComposeCommand
where
    F: FnMut(&'static str, &'static [&'static str]) -> Fut,
    Fut: Future<Output = bool>,
{
    match rt {
        ContainerRuntime::Docker => {
            if probe("docker", &["compose", "version"]).await {
                ComposeCommand {
                    program: "docker",
                    subcommand: Some("compose"),
                }
            } else if probe("docker-compose", &["--version"]).await {
                ComposeCommand {
                    program: "docker-compose",
                    subcommand: None,
                }
            } else {
                ComposeCommand {
                    program: "docker",
                    subcommand: Some("compose"),
                }
            }
        }
        ContainerRuntime::Podman => {
            if probe("podman", &["compose", "version"]).await {
                ComposeCommand {
                    program: "podman",
                    subcommand: Some("compose"),
                }
            } else {
                ComposeCommand {
                    program: "podman-compose",
                    subcommand: None,
                }
            }
        }
    }
}

/// Resolve the compose command for `rt` (`docker compose` / `docker-compose`,
/// or `podman compose` falling back to `podman-compose`).
pub async fn resolve_compose_command(rt: ContainerRuntime) -> ComposeCommand {
    resolve_compose_command_with_probe(rt, |prog, args| async move {
        run_probe_command(prog, args)
            .await
            .is_some_and(|out| out.status.success())
    })
    .await
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static TEST_SELINUX_ENFORCING_OVERRIDE: bool;
}

/// Detect whether the host is Linux with SELinux enforcing (`1`).
pub fn is_selinux_enforcing() -> bool {
    #[cfg(test)]
    if let Ok(over) = TEST_SELINUX_ENFORCING_OVERRIDE.try_with(|v| *v) {
        return over;
    }
    if !cfg!(target_os = "linux") {
        return false;
    }
    std::fs::read_to_string("/sys/fs/selinux/enforce")
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}
