//! Container Tool Implementations
//!
//! Individual tool implementations for container management.

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use tokio::process::Command;

use super::runtime::{get_runtime, ContainerRuntime};
use super::validation::{
    is_valid_memory, is_valid_user, validate_port_mapping, validate_volume_spec,
};
use crate::safety::process_env::SanitizedEnvExt;
use crate::tools::argv_guard::{reject_flag_like_operand, reject_flag_like_operands};
use crate::tools::process_guard::{run_command_bounded, BoundedCommandOutput, CommandRunError};
use crate::tools::Tool;

const DEFAULT_CONTAINER_CMD_TIMEOUT_SECS: u64 = 120;
const MAX_CONTAINER_CMD_OUTPUT_BYTES: usize = 10 * 1024 * 1024;

async fn run_container_cmd(
    cmd: Command,
    timeout_secs: u64,
    context_msg: &'static str,
) -> Result<BoundedCommandOutput> {
    run_command_bounded(
        cmd,
        std::time::Duration::from_secs(timeout_secs),
        MAX_CONTAINER_CMD_OUTPUT_BYTES,
    )
    .await
    .map_err(|e| anyhow::Error::new(e).context(context_msg))
}

/// Validate a model-supplied build/compose path operand: it must not be
/// option-shaped and must pass the same workspace path policy as `file_read`
/// (a build context or compose project outside the workspace would let the
/// runtime read — and bake into an image — files the agent may not touch).
fn validate_container_path(tool: &str, field: &str, path: &str) -> Result<()> {
    reject_flag_like_operand(tool, field, Some(path))?;
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path(&crate::tools::workspace_root::anchor(path), &safety)
        .with_context(|| format!("{tool} `{field}` is outside the allowed paths"))
}

fn validate_container_kv(field_label: &str, key: &str, val: &str) -> Result<()> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        anyhow::bail!(
            "Invalid {field_label} name '{key}'. Only alphanumeric and underscores allowed."
        );
    }
    if val.contains('\0') {
        anyhow::bail!("{field_label} value for '{key}' must not contain null bytes");
    }
    Ok(())
}

/// Build the container-runtime isolation flags for a run request's `profile`
/// (default: "hardened"). Pure and validated so it is unit-tested without a
/// container runtime. See docs/redteam_boundary_lab.md for the threat model and
/// the measured containment of each profile.
///
/// - `hardened` (default): `--security-opt no-new-privileges`, `--pids-limit`,
///   `--memory`/`--memory-swap`, and drops `NET_RAW`+`MKNOD`. Keeps root, a
///   writable rootfs and networking so ordinary build/dev images still work.
/// - `sealed`: hardened plus `--cap-drop ALL`, `--read-only`, a `tmpfs /tmp`
///   and a non-root `--user`. For untrusted code; pair with `network: "none"`.
/// - `unsafe`: no added isolation (legacy behaviour) — an explicit opt-out.
pub fn security_flags(args: &Value) -> Result<Vec<String>> {
    let profile = args
        .get("profile")
        .and_then(|v| v.as_str())
        .unwrap_or("hardened");
    match profile {
        "unsafe" => return Ok(Vec::new()),
        "hardened" | "sealed" => {}
        other => anyhow::bail!(
            "Unknown container profile '{}'. Use 'hardened', 'sealed', or 'unsafe'.",
            other
        ),
    }

    let mut flags: Vec<String> = vec!["--security-opt".into(), "no-new-privileges".into()];

    let pids = args
        .get("pids_limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(1024);
    if pids < 1 {
        anyhow::bail!("pids_limit must be >= 1, got {}", pids);
    }
    flags.push("--pids-limit".into());
    flags.push(pids.to_string());

    let memory = args.get("memory").and_then(|v| v.as_str()).unwrap_or("4g");
    if !is_valid_memory(memory) {
        anyhow::bail!("Invalid memory '{}'. Expected e.g. '512m', '2g'.", memory);
    }
    flags.push("--memory".into());
    flags.push(memory.into());
    flags.push("--memory-swap".into());
    flags.push(memory.into());

    if profile == "sealed" {
        flags.push("--cap-drop".into());
        flags.push("ALL".into());
        flags.push("--read-only".into());
        flags.push("--tmpfs".into());
        flags.push("/tmp:rw,nosuid,nodev,size=256m".into());
        let user = args
            .get("user")
            .and_then(|v| v.as_str())
            .unwrap_or("65534:65534");
        if !is_valid_user(user) {
            anyhow::bail!("Invalid user '{}'. Expected uid[:gid] or name.", user);
        }
        flags.push("--user".into());
        flags.push(user.into());
    } else {
        for cap in ["NET_RAW", "MKNOD"] {
            flags.push("--cap-drop".into());
            flags.push(cap.into());
        }
        if let Some(user) = args.get("user").and_then(|v| v.as_str()) {
            if !is_valid_user(user) {
                anyhow::bail!("Invalid user '{}'. Expected uid[:gid] or name.", user);
            }
            flags.push("--user".into());
            flags.push(user.into());
        }
    }

    Ok(flags)
}

// ============================================================================
// Container Run
// ============================================================================

/// Run a container
pub struct ContainerRun;

#[async_trait]
impl Tool for ContainerRun {
    fn name(&self) -> &str {
        "container_run"
    }

    fn description(&self) -> &str {
        "Run a container from an image (docker run / podman run)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Container image to run (e.g., 'nginx:latest', 'python:3.11')"
                },
                "name": {
                    "type": "string",
                    "description": "Container name (optional)"
                },
                "command": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command to run in container"
                },
                "ports": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Port mappings (e.g., ['8080:80', '3000:3000'])"
                },
                "volumes": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Volume mounts (e.g., ['./data:/data', '/host/path:/container/path'])"
                },
                "env": {
                    "type": "object",
                    "description": "Environment variables (e.g., {\"NODE_ENV\": \"production\"})"
                },
                "detach": {
                    "type": "boolean",
                    "description": "Run in background (default: true)"
                },
                "rm": {
                    "type": "boolean",
                    "description": "Remove container when it exits (default: false)"
                },
                "network": {
                    "type": "string",
                    "description": "Network to connect to (e.g., 'host', 'bridge', custom network)"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory inside the container"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use (default: auto-detect)"
                },
                "profile": {
                    "type": "string",
                    "enum": ["hardened", "sealed", "unsafe"],
                    "description": "Isolation profile (default: hardened). 'hardened' adds no-new-privileges, pid/memory caps and drops NET_RAW+MKNOD while staying usable for normal builds. 'sealed' also drops all capabilities, makes the rootfs read-only and runs non-root — for untrusted code (pair with network 'none' for full isolation). 'unsafe' disables all added isolation."
                },
                "memory": {
                    "type": "string",
                    "description": "Memory limit for hardened/sealed profiles (e.g. '512m', '2g'). Default '4g'."
                },
                "pids_limit": {
                    "type": "integer",
                    "description": "Max process count for hardened/sealed profiles. Default 1024."
                },
                "user": {
                    "type": "string",
                    "description": "Run as this user (uid, uid:gid, or name). 'sealed' defaults to 65534:65534 (nobody)."
                }
            },
            "required": ["image"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerRun {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let image = args
            .get("image")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("image is required"))?;
        // The image is a positional operand: `--privileged` or
        // `--volume=/:/host` would become run flags and bypass the isolation
        // profile and the volume validation below (review, 0.9.2).
        reject_flag_like_operand("container_run", "image", Some(image))?;
        reject_flag_like_operand(
            "container_run",
            "name",
            args.get("name").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_run",
            "network",
            args.get("network").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_run",
            "workdir",
            args.get("workdir").and_then(|v| v.as_str()),
        )?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.arg("run");

        // Apply the isolation profile (default: hardened) before user-supplied
        // flags so explicit `network` or `user` overrides still take precedence.
        for flag in security_flags(&args)? {
            cmd.arg(flag);
        }

        // Container name
        if let Some(name) = args.get("name").and_then(|v| v.as_str()) {
            cmd.args(["--name", name]);
        }

        // Detach mode (default: true)
        let detach = args.get("detach").and_then(|v| v.as_bool()).unwrap_or(true);
        if detach {
            cmd.arg("-d");
        }

        // Remove on exit
        let auto_remove = args.get("rm").and_then(|v| v.as_bool()).unwrap_or(false);
        if auto_remove {
            cmd.arg("--rm");
        }

        // Ownership labels (selfware.task / selfware.session / selfware.agent)
        // let teardown and `selfware resources reap` find exactly the
        // containers selfware started, and a --cidfile gives the full id
        // even for foreground runs.
        let (owner_task, _) = crate::resources::context::current_owner();
        cmd.args(crate::resources::context::container_label_args());
        // A per-run label: the registry entry is written BEFORE the runtime
        // is spawned, and a run cancelled or timed out before its id could be
        // read is found by this label at teardown.
        let run_label = uuid::Uuid::new_v4().simple().to_string();
        cmd.arg("--label").arg(format!("selfware.run={run_label}"));
        let cid_dir = tempfile::tempdir().context("create cidfile directory")?;
        let cid_file = cid_dir.path().join("cid");
        cmd.arg("--cidfile").arg(&cid_file);

        // Port mappings -- validate to prevent argument injection
        if let Some(ports) = args.get("ports").and_then(|v| v.as_array()) {
            for port in ports {
                if let Some(p) = port.as_str() {
                    if !validate_port_mapping(p) {
                        anyhow::bail!(
                            "Invalid port mapping '{}'. Expected: HOST_PORT:CONTAINER_PORT[/tcp|udp]",
                            p
                        );
                    }
                    cmd.args(["-p", p]);
                }
            }
        }

        // Volume mounts -- validate to prevent argument injection
        if let Some(volumes) = args.get("volumes").and_then(|v| v.as_array()) {
            for vol in volumes {
                if let Some(v) = vol.as_str() {
                    if !validate_volume_spec(v) {
                        anyhow::bail!(
                            "Invalid volume spec '{}'. Expected: HOST_PATH:CONTAINER_PATH[:ro|rw]",
                            v
                        );
                    }
                    cmd.args(["-v", v]);
                }
            }
        }

        // Environment variables -- validate names and values
        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.is_empty()
                    {
                        anyhow::bail!(
                            "Invalid env var name '{}'. Only alphanumeric and underscores allowed.",
                            key
                        );
                    }
                    if v.contains('\0') {
                        anyhow::bail!("Env var value for '{}' must not contain null bytes", key);
                    }
                    cmd.args(["-e", &format!("{}={}", key, v)]);
                }
            }
        }

        // Network
        if let Some(network) = args.get("network").and_then(|v| v.as_str()) {
            cmd.args(["--network", network]);
        }

        // Working directory
        if let Some(workdir) = args.get("workdir").and_then(|v| v.as_str()) {
            cmd.args(["-w", workdir]);
        }

        // Image
        cmd.arg(image);

        // Command
        if let Some(command) = args.get("command").and_then(|v| v.as_array()) {
            for arg in command {
                if let Some(a) = arg.as_str() {
                    cmd.arg(a);
                }
            }
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // Record the container as `starting` before anything is spawned: if
        // this future is dropped (Ctrl-C cancel, tool timeout) the docker CLI
        // is killed but the container lives on in the daemon, and it must
        // still be drained at task end (session end outside a task).
        use crate::resources::{
            NewResource, ResourceEvent, ResourceHandle, ResourceKind, ResourceState,
        };
        let runtime_name = runtime.command().to_string();
        let mut entry = NewResource::new(
            ResourceKind::Container,
            ResourceHandle::Container {
                runtime: runtime_name.clone(),
                id: String::new(),
                task_label: owner_task.clone(),
                run_label: Some(run_label.clone()),
            },
            match args.get("name").and_then(|v| v.as_str()) {
                Some(name) => format!("{image} {name}"),
                None => image.to_string(),
            },
        );
        entry.state = ResourceState::Starting;
        // Fail before spawning the runtime so we never launch an untracked container.
        let entry_id = registry
            .register(entry)
            .context("Failed to persist container_run resource entry")?;

        // A spawn/wait error leaves the `starting` entry: teardown looks the
        // container up by its run label and releases the entry if none exists.
        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to run container",
        )
        .await?;

        // Settle the entry. A failed start still leaves a created container
        // behind, so the cidfile — not the exit code — decides.
        let full_id = crate::tools::file::read_to_string_capped(&cid_file, 65_536)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let removed_itself = auto_remove && !detach;
        if !full_id.is_empty() && !removed_itself {
            if !registry.set_handle(
                &entry_id,
                ResourceHandle::Container {
                    runtime: runtime_name,
                    id: full_id.clone(),
                    task_label: owner_task,
                    run_label: Some(run_label),
                },
            ) {
                let mut rm_cmd = Command::new(runtime.command());
                rm_cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut rm_cmd);
                rm_cmd
                    .args(["rm", "-f", &full_id])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let _ = run_container_cmd(
                    rm_cmd,
                    DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
                    "Failed to remove untracked container after registry persist error",
                )
                .await;
                anyhow::bail!(
                    "Failed to persist started container '{}' in resource registry; container removed",
                    full_id
                );
            }
            let _ = registry.transition(
                &entry_id,
                ResourceEvent::Ready,
                "container_run: container created",
                None,
            );
        } else {
            let cause = if removed_itself {
                "container_run: foreground --rm run returned; the container removed itself"
            } else {
                "container_run: no container was created (no cidfile written)"
            };
            if registry
                .transition(&entry_id, ResourceEvent::Drain, cause, None)
                .is_ok()
            {
                let _ = registry.transition(&entry_id, ResourceEvent::Stopped, cause, None);
            }
        }

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        // When detached, docker/podman prints just the container ID (a 64-char
        // hex string) on stdout.  When NOT detached, stdout is the command's
        // output and there is no ID to extract — don't pretend it's an ID.
        let container_id = if detach {
            stdout.lines().next().unwrap_or("").trim().to_string()
        } else {
            String::new()
        };

        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "image": image,
            "container_id": if container_id.is_empty() { None } else if container_id.len() >= 12 { Some(&container_id[..12]) } else { Some(container_id.as_str()) },
            "detached": detach,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Stop
// ============================================================================

/// Stop a running container
pub struct ContainerStop;

#[async_trait]
impl Tool for ContainerStop {
    fn name(&self) -> &str {
        "container_stop"
    }

    fn description(&self) -> &str {
        "Stop a running container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Seconds to wait before killing (default: 10)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_stop", "container", Some(container))?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let timeout = args.get("timeout").and_then(|v| v.as_u64()).unwrap_or(10);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["stop", "-t", &timeout.to_string(), container]);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            timeout
                .saturating_add(30)
                .max(DEFAULT_CONTAINER_CMD_TIMEOUT_SECS),
            "Failed to stop container",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "stdout": stdout.trim(),
            "stderr": stderr_meta.text,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container List
// ============================================================================

/// List containers
pub struct ContainerList;

#[derive(Debug, Serialize, Deserialize)]
struct ContainerInfo {
    id: String,
    image: String,
    command: String,
    created: String,
    status: String,
    ports: String,
    names: String,
}

#[async_trait]
impl Tool for ContainerList {
    fn name(&self) -> &str {
        "container_list"
    }

    fn description(&self) -> &str {
        "List containers (running by default, or all with 'all: true')"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "all": {
                    "type": "boolean",
                    "description": "Show all containers (default: only running)"
                },
                "filter": {
                    "type": "string",
                    "description": "Filter by name, image, or status (e.g., 'name=myapp', 'status=running')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_flag_like_operand(
            "container_list",
            "filter",
            args.get("filter").and_then(|v| v.as_str()),
        )?;
        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["ps", "--format", "{{.ID}}\t{{.Image}}\t{{.Command}}\t{{.CreatedAt}}\t{{.Status}}\t{{.Ports}}\t{{.Names}}"]);

        if all {
            cmd.arg("-a");
        }

        if let Some(filter) = args.get("filter").and_then(|v| v.as_str()) {
            cmd.args(["--filter", filter]);
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to list containers",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        let containers: Vec<ContainerInfo> = stdout
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                // The template has 7 fields, but the Command field (index 2)
                // may itself contain tabs, producing more than 7 parts.  Merge
                // any extra parts back into the command field so we don't drop
                // valid rows.
                if parts.len() < 7 {
                    // Not enough fields for even the minimum — skip genuinely
                    // malformed lines, but don't drop rows just because the
                    // command contained tab characters.
                    return None;
                }
                let (command, names_idx) = if parts.len() > 7 {
                    // Extra tabs were in the command; rejoin parts[2..len-4]
                    let cmd = parts[2..parts.len() - 4].join("\t");
                    (cmd, parts.len() - 1)
                } else {
                    (parts[2].to_string(), 6)
                };
                Some(ContainerInfo {
                    id: parts[0].to_string(),
                    image: parts[1].to_string(),
                    command,
                    created: parts[names_idx - 3].to_string(),
                    status: parts[names_idx - 2].to_string(),
                    ports: parts[names_idx - 1].to_string(),
                    names: parts[names_idx].to_string(),
                })
            })
            .collect();

        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "containers": containers,
            "count": containers.len(),
            "show_all": all,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "stderr": if stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
        }))
    }
}

// ============================================================================
// Container Logs
// ============================================================================

/// Get container logs
pub struct ContainerLogs;

#[async_trait]
impl Tool for ContainerLogs {
    fn name(&self) -> &str {
        "container_logs"
    }

    fn description(&self) -> &str {
        "Get logs from a container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "tail": {
                    "type": "integer",
                    "description": "Number of lines to show from end (default: 100)"
                },
                "since": {
                    "type": "string",
                    "description": "Show logs since timestamp (e.g., '2023-01-01', '10m', '1h')"
                },
                "timestamps": {
                    "type": "boolean",
                    "description": "Show timestamps (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_logs", "container", Some(container))?;
        reject_flag_like_operand(
            "container_logs",
            "since",
            args.get("since").and_then(|v| v.as_str()),
        )?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(100);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["logs", "--tail", &tail.to_string()]);

        if let Some(since) = args.get("since").and_then(|v| v.as_str()) {
            cmd.args(["--since", since]);
        }

        if args
            .get("timestamps")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-t");
        }

        cmd.arg(container);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to get container logs",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        // Container logs often go to stderr
        let logs = if stdout.is_empty() && !stderr.is_empty() {
            stderr.clone()
        } else if stderr.is_empty() {
            stdout.clone()
        } else {
            format!("{}\n{}", stdout, stderr)
        };
        let total_stream_bytes = output
            .stdout_total_bytes
            .saturating_add(output.stderr_total_bytes);
        let logs_meta = crate::tools::truncate_output_meta(
            &logs,
            32_768,
            total_stream_bytes,
            output.any_stream_truncated(),
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "logs": logs_meta.text,
            "lines": logs.lines().count(),
            "truncated": logs_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": output.stderr_truncated,
            "total_bytes": logs_meta.total_bytes,
            "omitted_bytes": logs_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Exec
// ============================================================================

/// Execute a command in a running container
pub struct ContainerExec;

#[async_trait]
impl Tool for ContainerExec {
    fn name(&self) -> &str {
        "container_exec"
    }

    fn description(&self) -> &str {
        "Execute a command inside a running container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "command": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command and arguments to execute (e.g., ['ls', '-la'])"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory inside container"
                },
                "env": {
                    "type": "object",
                    "description": "Environment variables for the command"
                },
                "user": {
                    "type": "string",
                    "description": "User to run command as (e.g., 'root', '1000:1000')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container", "command"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        // `--privileged` / `--user=root` here would be parsed as exec flags.
        reject_flag_like_operand("container_exec", "container", Some(container))?;
        reject_flag_like_operand(
            "container_exec",
            "workdir",
            args.get("workdir").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_exec",
            "user",
            args.get("user").and_then(|v| v.as_str()),
        )?;

        let command: Vec<String> = args
            .get("command")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .ok_or_else(|| anyhow::anyhow!("command is required"))?;

        if command.is_empty() {
            return Err(anyhow::anyhow!("command cannot be empty"));
        }

        const FORBIDDEN_CHARS: &[char] = &[';', '&', '|', '`', '$', '(', ')', '<', '>'];
        for arg in &command {
            if arg.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
                anyhow::bail!("Blocked forbidden metacharacter in container command argument.");
            }
        }

        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    validate_container_kv("env var", key, v)?;
                }
            }
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.arg("exec");

        // Working directory
        if let Some(workdir) = args.get("workdir").and_then(|v| v.as_str()) {
            cmd.args(["-w", workdir]);
        }

        // User
        if let Some(user) = args.get("user").and_then(|v| v.as_str()) {
            cmd.args(["-u", user]);
        }

        // Environment variables
        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    cmd.args(["-e", &format!("{}={}", key, v)]);
                }
            }
        }

        cmd.arg(container);
        cmd.args(&command);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to exec in container",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            32_768,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "command": command.join(" "),
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Build
// ============================================================================

/// Build a container image from Dockerfile
pub struct ContainerBuild;

#[async_trait]
impl Tool for ContainerBuild {
    fn name(&self) -> &str {
        "container_build"
    }

    fn description(&self) -> &str {
        "Build a container image from a Dockerfile"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tag": {
                    "type": "string",
                    "description": "Image tag (e.g., 'myapp:latest', 'myregistry/myapp:v1.0')"
                },
                "path": {
                    "type": "string",
                    "description": "Build context path (default: current directory)"
                },
                "dockerfile": {
                    "type": "string",
                    "description": "Path to Dockerfile (default: Dockerfile in context)"
                },
                "build_args": {
                    "type": "object",
                    "description": "Build arguments (e.g., {\"NODE_VERSION\": \"18\"})"
                },
                "no_cache": {
                    "type": "boolean",
                    "description": "Do not use cache (default: false)"
                },
                "target": {
                    "type": "string",
                    "description": "Build target stage (for multi-stage builds)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["tag"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let tag = args
            .get("tag")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("tag is required"))?;
        reject_flag_like_operand("container_build", "tag", Some(tag))?;
        reject_flag_like_operand(
            "container_build",
            "target",
            args.get("target").and_then(|v| v.as_str()),
        )?;

        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("container_build", "path", path)?;
        if let Some(dockerfile) = args.get("dockerfile").and_then(|v| v.as_str()) {
            validate_container_path("container_build", "dockerfile", dockerfile)?;
        }
        if let Some(build_args) = args.get("build_args").and_then(|v| v.as_object()) {
            for (key, val) in build_args {
                if let Some(v) = val.as_str() {
                    validate_container_kv("build arg", key, v)?;
                }
            }
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["build", "-t", tag]);
        // Attribution only. Deliberately NOT the `selfware.task` key: image
        // labels are inherited by every container run from the image, and a
        // user's own container must never look selfware-owned to the reaper.
        cmd.args(crate::resources::context::image_label_args());

        // Dockerfile path
        if let Some(dockerfile) = args.get("dockerfile").and_then(|v| v.as_str()) {
            cmd.args(["-f", dockerfile]);
        }

        // Build args
        if let Some(build_args) = args.get("build_args").and_then(|v| v.as_object()) {
            for (key, val) in build_args {
                if let Some(v) = val.as_str() {
                    cmd.args(["--build-arg", &format!("{}={}", key, v)]);
                }
            }
        }

        // No cache
        if args
            .get("no_cache")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("--no-cache");
        }

        // Target stage
        if let Some(target) = args.get("target").and_then(|v| v.as_str()) {
            cmd.args(["--target", target]);
        }

        cmd.arg(path);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(600), // 10 minute timeout for builds
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!("Build timed out"),
            other => anyhow::Error::new(other).context("Failed to build image"),
        })?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        // Parse build output for image ID
        let image_id = parse_build_output(&stdout, &stderr);
        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            32_768,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "tag": tag,
            "image_id": image_id,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Images
// ============================================================================

/// List container images
pub struct ContainerImages;

#[derive(Debug, Serialize, Deserialize)]
struct ImageInfo {
    id: String,
    repository: String,
    tag: String,
    created: String,
    size: String,
}

#[async_trait]
impl Tool for ContainerImages {
    fn name(&self) -> &str {
        "container_images"
    }

    fn description(&self) -> &str {
        "List container images"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "filter": {
                    "type": "string",
                    "description": "Filter images (e.g., 'reference=nginx*')"
                },
                "all": {
                    "type": "boolean",
                    "description": "Show all images including intermediate (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_flag_like_operand(
            "container_images",
            "filter",
            args.get("filter").and_then(|v| v.as_str()),
        )?;
        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args([
            "images",
            "--format",
            "{{.ID}}\t{{.Repository}}\t{{.Tag}}\t{{.CreatedAt}}\t{{.Size}}",
        ]);

        if all {
            cmd.arg("-a");
        }

        if let Some(filter) = args.get("filter").and_then(|v| v.as_str()) {
            cmd.args(["--filter", filter]);
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to list images",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        let images: Vec<ImageInfo> = stdout
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                if parts.len() >= 5 {
                    Some(ImageInfo {
                        id: parts[0].to_string(),
                        repository: parts[1].to_string(),
                        tag: parts[2].to_string(),
                        created: parts[3].to_string(),
                        size: parts[4].to_string(),
                    })
                } else {
                    None
                }
            })
            .collect();

        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "images": images,
            "count": images.len(),
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "stderr": if stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
        }))
    }
}

// ============================================================================
// Container Pull
// ============================================================================

/// Pull a container image
pub struct ContainerPull;

#[async_trait]
impl Tool for ContainerPull {
    fn name(&self) -> &str {
        "container_pull"
    }

    fn description(&self) -> &str {
        "Pull a container image from a registry"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Image to pull (e.g., 'nginx:latest', 'python:3.11-slim')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["image"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let image = args
            .get("image")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("image is required"))?;
        reject_flag_like_operand("container_pull", "image", Some(image))?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["pull", image]);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(300), // 5 minute timeout for pulls
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!("Pull timed out"),
            other => anyhow::Error::new(other).context("Failed to pull image"),
        })?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "image": image,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Remove
// ============================================================================

/// Remove a container
pub struct ContainerRemove;

#[async_trait]
impl Tool for ContainerRemove {
    fn name(&self) -> &str {
        "container_remove"
    }

    fn description(&self) -> &str {
        "Remove a stopped container (use force to remove running containers)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "force": {
                    "type": "boolean",
                    "description": "Force remove even if running (default: false)"
                },
                "volumes": {
                    "type": "boolean",
                    "description": "Remove associated volumes (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_remove", "container", Some(container))?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["rm"]);

        if args.get("force").and_then(|v| v.as_bool()).unwrap_or(false) {
            cmd.arg("-f");
        }

        if args
            .get("volumes")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-v");
        }

        cmd.arg(container);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to remove container",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "removed": output.status.success(),
            "stdout": stdout.trim(),
            "stderr": stderr_meta.text,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Docker Compose / Podman Compose
// ============================================================================

/// Absolute compose project directory for the registry.
fn compose_project_dir(path: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(crate::tools::workspace_root::anchor(path));
    let dir = if dir.is_absolute() {
        dir
    } else {
        crate::tools::workspace_root::current_path().join(dir)
    };
    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// Run docker-compose or podman-compose commands
pub struct ComposeUp;

#[async_trait]
impl Tool for ComposeUp {
    fn name(&self) -> &str {
        "compose_up"
    }

    fn description(&self) -> &str {
        "Start services defined in docker-compose.yml (docker compose up / podman-compose up)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to directory containing docker-compose.yml (default: current directory)"
                },
                "file": {
                    "type": "string",
                    "description": "Compose file name (default: docker-compose.yml)"
                },
                "services": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Specific services to start (default: all)"
                },
                "detach": {
                    "type": "boolean",
                    "description": "Run in background (default: true)"
                },
                "build": {
                    "type": "boolean",
                    "description": "Build images before starting (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ComposeUp {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("compose_up", "path", path)?;
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            // `-f` resolves against the compose project directory (`path`).
            let file_in_project = std::path::Path::new(&crate::tools::workspace_root::anchor(path))
                .join(file)
                .to_string_lossy()
                .into_owned();
            reject_flag_like_operand("compose_up", "file", Some(file))?;
            validate_container_path("compose_up", "file", &file_in_project)?;
        }
        // Service names are positional operands after `up`: `--no-deps`-style
        // or `--project-directory=/elsewhere` items would become flags.
        if let Some(services) = args.get("services").and_then(|v| v.as_array()) {
            reject_flag_like_operands(
                "compose_up",
                "services",
                services.iter().filter_map(|v| v.as_str()),
            )?;
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        // Use 'docker compose' (v2) for Docker, 'podman-compose' for Podman
        let (cmd_name, compose_args) = match runtime {
            ContainerRuntime::Docker => ("docker", vec!["compose"]),
            ContainerRuntime::Podman => ("podman-compose", vec![]),
        };

        let mut cmd = Command::new(cmd_name);
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(&compose_args);

        // Compose file
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            cmd.args(["-f", file]);
        }

        cmd.arg("up");

        // Detach
        if args.get("detach").and_then(|v| v.as_bool()).unwrap_or(true) {
            cmd.arg("-d");
        }

        // Build
        if args.get("build").and_then(|v| v.as_bool()).unwrap_or(false) {
            cmd.arg("--build");
        }

        // Specific services
        if let Some(services) = args.get("services").and_then(|v| v.as_array()) {
            for service in services {
                if let Some(s) = service.as_str() {
                    cmd.arg(s);
                }
            }
        }

        cmd.current_dir(crate::tools::workspace_root::anchor(path));
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // Record the project so task teardown runs `compose down` for it.
        // (Compose has no CLI flag to label its containers; the registry
        // entry is the ownership record.) It is recorded as `starting` BEFORE
        // compose is spawned: a timed-out or cancelled `up` (the compose
        // process group is killed) can already have started services, and
        // they must still be taken down at task end.
        use crate::resources::{
            NewResource, ResourceEvent, ResourceHandle, ResourceKind, ResourceState,
        };
        let dir = compose_project_dir(path);
        let mut entry = NewResource::new(
            ResourceKind::Container,
            ResourceHandle::Compose {
                runtime: runtime.command().to_string(),
                dir: dir.clone(),
                file: args.get("file").and_then(|v| v.as_str()).map(String::from),
            },
            format!("compose project {}", dir.display()),
        );
        entry.state = ResourceState::Starting;
        // Fail before spawning compose so we never launch untracked services.
        let entry_id = registry
            .register(entry)
            .context("Failed to persist compose_up resource entry")?;

        const COMPOSE_UP_TIMEOUT_SECS: u64 = 300;
        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(COMPOSE_UP_TIMEOUT_SECS),
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!(
                "compose up timed out after {COMPOSE_UP_TIMEOUT_SECS}s; the compose processes \
                 were killed, but some services may already be running. The project is \
                 recorded and `compose down` runs for it when the task ends — check \
                 `docker compose ps` in {}",
                dir.display()
            ),
            other => anyhow::Error::new(other).context("Failed to run compose up"),
        })?;

        if output.status.success() {
            let _ = registry.transition(
                &entry_id,
                ResourceEvent::Ready,
                "compose_up: up finished",
                None,
            );
        } else {
            // A failed `up` can still have started some services: keep the
            // entry only when `compose ps` shows something running. Nothing
            // running (or no project compose can read) releases it, so a bad
            // compose file is not reported as a leak at task end.
            use crate::resources::ResourceDriver;
            let running = match registry.get(&entry_id) {
                Some(resource) => matches!(
                    crate::resources::SystemDriver::default()
                        .probe(&resource)
                        .await,
                    crate::resources::Probe::Running
                ),
                None => false,
            };
            if running {
                let _ = registry.transition(
                    &entry_id,
                    ResourceEvent::Ready,
                    "compose_up: up failed but some services are running",
                    None,
                );
            } else {
                let cause = "compose_up: up failed and no service is running";
                if registry
                    .transition(&entry_id, ResourceEvent::Drain, cause, None)
                    .is_ok()
                {
                    let _ = registry.transition(&entry_id, ResourceEvent::Stopped, cause, None);
                }
            }
        }

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "path": path,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

/// Stop compose services
pub struct ComposeDown;

#[async_trait]
impl Tool for ComposeDown {
    fn name(&self) -> &str {
        "compose_down"
    }

    fn description(&self) -> &str {
        "Stop and remove containers defined in docker-compose.yml"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to directory containing docker-compose.yml"
                },
                "file": {
                    "type": "string",
                    "description": "Compose file name (default: docker-compose.yml)"
                },
                "volumes": {
                    "type": "boolean",
                    "description": "Remove named volumes (default: false)"
                },
                "rmi": {
                    "type": "string",
                    "enum": ["all", "local"],
                    "description": "Remove images ('all' or 'local')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("compose_down", "path", path)?;
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            // `-f` resolves against the compose project directory (`path`).
            let file_in_project = std::path::Path::new(&crate::tools::workspace_root::anchor(path))
                .join(file)
                .to_string_lossy()
                .into_owned();
            reject_flag_like_operand("compose_down", "file", Some(file))?;
            validate_container_path("compose_down", "file", &file_in_project)?;
        }
        reject_flag_like_operand(
            "compose_down",
            "rmi",
            args.get("rmi").and_then(|v| v.as_str()),
        )?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let (cmd_name, compose_args) = match runtime {
            ContainerRuntime::Docker => ("docker", vec!["compose"]),
            ContainerRuntime::Podman => ("podman-compose", vec![]),
        };

        let mut cmd = Command::new(cmd_name);
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(&compose_args);

        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            cmd.args(["-f", file]);
        }

        cmd.arg("down");

        if args
            .get("volumes")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-v");
        }

        if let Some(rmi) = args.get("rmi").and_then(|v| v.as_str()) {
            cmd.args(["--rmi", rmi]);
        }

        cmd.current_dir(crate::tools::workspace_root::anchor(path));
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to run compose down",
        )
        .await?;

        if output.status.success() {
            use crate::resources::{ResourceHandle, ResourceRegistry};
            let dir = compose_project_dir(path);
            let file = args.get("file").and_then(|v| v.as_str()).map(String::from);
            let session = crate::resources::session_id();
            ResourceRegistry::global().release_where("compose down succeeded", |r| {
                r.session == session
                    && matches!(&r.handle, ResourceHandle::Compose { dir: d, file: f, .. } if *d == dir && *f == file)
            });
        }

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout_meta = crate::tools::truncate_output_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = crate::tools::truncate_output_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "path": path,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Truncate output to max length (kept for unit tests).
#[cfg(test)]
fn truncate_output(output: &str, max_len: usize) -> String {
    crate::tools::truncate_output(output, max_len)
}

/// Parse build output for image ID
fn parse_build_output(stdout: &str, stderr: &str) -> Option<String> {
    let combined = format!("{}\n{}", stdout, stderr);

    // Look for "Successfully built <id>" or "writing image sha256:<id>"
    for line in combined.lines() {
        if line.contains("Successfully built") {
            return line.split_whitespace().last().map(String::from);
        }
        if line.contains("writing image sha256:") {
            if let Some(sha) = line.split("sha256:").nth(1) {
                return Some(sha.split_whitespace().next().unwrap_or(sha).to_string());
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/container/tools/tools_test.rs"]
mod tests;
