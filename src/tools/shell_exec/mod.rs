//! Shell execution tool - runs shell commands with timeout and safety checks.

use crate::tools::file::is_file_stale;
use crate::tools::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

pub mod prompt;

static CONTAINER_SANDBOX_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static CONTAINER_SANDBOX_IMAGE: std::sync::OnceLock<std::sync::RwLock<Option<String>>> =
    std::sync::OnceLock::new();

/// Enable or disable isolated container execution for `shell_exec`.
///
/// Under `#[cfg(test)]`, mutations are isolated to the calling thread so parallel
/// unit tests (`TaskControl::set_sandbox_enabled`, schedule non-downgrade tests)
/// never leak process-global container sandbox state onto unrelated test threads.
pub fn set_container_sandbox_enabled(enabled: bool) {
    #[cfg(test)]
    {
        THREAD_TEST_CONTAINER_SANDBOX_OVERRIDE.with(|cell| cell.set(Some(enabled)));
    }
    #[cfg(not(test))]
    {
        CONTAINER_SANDBOX_ENABLED.store(enabled, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Set or clear the container image override used when container sandbox execution is enabled.
pub fn set_container_sandbox_image(image: Option<String>) {
    let lock = CONTAINER_SANDBOX_IMAGE.get_or_init(|| std::sync::RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = image
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
}

/// Validate a sandbox container image name, rejecting empty/whitespace strings,
/// embedded whitespace/control characters, and leading-`-` flag-like operands.
pub fn validate_sandbox_image(image: &str) -> Result<&str> {
    crate::tools::argv_guard::reject_flag_like_operand("shell_exec", "sandbox_image", Some(image))?;
    let trimmed = image.trim();
    if trimmed.is_empty() {
        anyhow::bail!("shell_exec `sandbox_image` must not be empty or whitespace-only");
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        anyhow::bail!(
            "shell_exec `sandbox_image` must not contain whitespace or control characters: {image:?}"
        );
    }
    Ok(trimmed)
}

pub(crate) fn resolve_validated_sandbox_image_from(
    configured: Option<&str>,
    env_val: Option<&str>,
) -> Result<String> {
    if let Some(cfg_img) = configured {
        if !cfg_img.trim().is_empty() {
            return validate_sandbox_image(cfg_img).map(str::to_string);
        }
    }
    if let Some(raw_env) = env_val {
        return validate_sandbox_image(raw_env).map(str::to_string);
    }
    Ok("alpine:latest".to_string())
}

fn current_sandbox_image_env_var() -> Option<String> {
    #[cfg(test)]
    if let Ok(override_val) = TEST_SANDBOX_IMAGE_ENV_OVERRIDE.try_with(|v| v.clone()) {
        return override_val;
    }
    std::env::var("SELFWARE_SANDBOX_IMAGE").ok()
}

/// Resolve and validate the active container image for sandboxed `shell_exec` execution.
pub fn validated_container_sandbox_image() -> Result<String> {
    let configured = CONTAINER_SANDBOX_IMAGE
        .get()
        .and_then(|lock| lock.read().ok().and_then(|g| g.clone()));
    let env_val = current_sandbox_image_env_var();
    resolve_validated_sandbox_image_from(configured.as_deref(), env_val.as_deref())
}

/// Resolve the active container image for sandboxed `shell_exec` execution.
pub fn container_sandbox_image() -> String {
    if let Some(lock) = CONTAINER_SANDBOX_IMAGE.get() {
        if let Ok(guard) = lock.read() {
            if let Some(ref configured) = *guard {
                if !configured.trim().is_empty() {
                    return configured.trim().to_string();
                }
            }
        }
    }
    current_sandbox_image_env_var()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "alpine:latest".to_string())
}

#[cfg(test)]
std::thread_local! {
    static THREAD_TEST_CONTAINER_SANDBOX_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
tokio::task_local! {
    static TEST_CONTAINER_SANDBOX_OVERRIDE: bool;
    static TEST_SANDBOX_IMAGE_ENV_OVERRIDE: Option<String>;
}

#[cfg(test)]
pub(crate) async fn scope_test_container_sandbox_enabled<F, R>(enabled: bool, fut: F) -> R
where
    F: std::future::Future<Output = R>,
{
    TEST_CONTAINER_SANDBOX_OVERRIDE.scope(enabled, fut).await
}

#[cfg(test)]
pub(crate) async fn scope_test_sandbox_image_env<F, R>(env_image: Option<&str>, fut: F) -> R
where
    F: std::future::Future<Output = R>,
{
    TEST_SANDBOX_IMAGE_ENV_OVERRIDE
        .scope(env_image.map(str::to_string), fut)
        .await
}

/// Check whether `shell_exec` should run inside an isolated container (`docker`/`podman`).
pub fn is_container_sandbox_enabled() -> bool {
    #[cfg(test)]
    if let Ok(override_enabled) = TEST_CONTAINER_SANDBOX_OVERRIDE.try_with(|v| *v) {
        return override_enabled;
    }
    #[cfg(test)]
    if let Some(thread_enabled) = THREAD_TEST_CONTAINER_SANDBOX_OVERRIDE.with(|cell| cell.get()) {
        return thread_enabled;
    }
    CONTAINER_SANDBOX_ENABLED.load(std::sync::atomic::Ordering::SeqCst)
        || std::env::var("SELFWARE_SANDBOX").ok().is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

fn find_executable_in_path(name: &str, path_var: &str) -> Option<std::path::PathBuf> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() {
                #[cfg(unix)]
                if meta.permissions().mode() & 0o111 == 0 {
                    continue;
                }
                return Some(candidate);
            }
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if let Ok(meta) = std::fs::metadata(&exe) {
                if meta.is_file() {
                    return Some(exe);
                }
            }
        }
    }
    None
}

const SYNC_RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

fn run_std_probe_bounded(
    mut cmd: std::process::Command,
    capture_stdout: bool,
    timeout: Duration,
) -> Option<std::process::Output> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(if capture_stdout {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn env_flag_is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn is_offline_active_with_btree_env(
    env_override: Option<&std::collections::BTreeMap<String, String>>,
) -> bool {
    crate::boot::offline_fallback::is_process_offline_mode()
        || env_override
            .and_then(|m| m.get("SELFWARE_OFFLINE"))
            .is_some_and(|v| env_flag_is_truthy(v))
}

fn is_offline_active_with_hash_env(env: &HashMap<String, String>) -> bool {
    crate::boot::offline_fallback::is_process_offline_mode()
        || env
            .get("SELFWARE_OFFLINE")
            .is_some_and(|v| env_flag_is_truthy(v))
}

fn scrub_offline_std_container_daemon_env(cmd: &mut std::process::Command) {
    for &key in super::OFFLINE_SCRUBBED_CONTAINER_DAEMON_ENV {
        cmd.env_remove(key);
    }
}

fn scrub_offline_tokio_container_daemon_env(cmd: &mut tokio::process::Command) {
    for &key in super::OFFLINE_SCRUBBED_CONTAINER_DAEMON_ENV {
        cmd.env_remove(key);
    }
}

fn is_podman_rootless_sync(runtime: &str) -> bool {
    let offline = crate::boot::offline_fallback::is_process_offline_mode();
    if offline
        && super::validate_offline_container_daemon_env_map(
            Some("podman"),
            |_| None,
            None,
            "shell_exec_podman_probe",
        )
        .is_err()
    {
        return false;
    }
    let mut cmd = std::process::Command::new(runtime);
    crate::safety::process_env::sanitize_std_command_env_preserve(
        &mut cmd,
        crate::safety::process_env::CONTAINER_RUNTIME_ENV,
    );
    if offline {
        scrub_offline_std_container_daemon_env(&mut cmd);
    }
    cmd.args(["info", "--format", "{{.Host.Security.Rootless}}"]);
    if let Some(out) = run_std_probe_bounded(cmd, true, SYNC_RUNTIME_PROBE_TIMEOUT) {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let trimmed = text.trim();
            if trimmed == "true" {
                return true;
            }
            if trimmed == "false" {
                return false;
            }
        }
    }
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() != 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub(crate) fn resolve_container_runtime_with_probe<F>(
    env_override: Option<&std::collections::BTreeMap<String, String>>,
    mut probe: F,
) -> Result<Option<(&'static str, std::path::PathBuf)>>
where
    F: FnMut(&'static str, &std::path::Path, Option<&str>) -> bool,
{
    let offline = is_offline_active_with_btree_env(env_override);
    if offline {
        super::validate_offline_container_daemon_env_map(
            None,
            |k| env_override.and_then(|m| m.get(k).cloned()),
            None,
            "shell_exec_container_probe",
        )?;
    }

    let override_val = env_override
        .and_then(|m| {
            m.get(crate::tools::container::CONTAINER_RUNTIME_OVERRIDE_ENV)
                .cloned()
        })
        .or_else(|| std::env::var(crate::tools::container::CONTAINER_RUNTIME_OVERRIDE_ENV).ok());

    let pref = crate::tools::container::resolve_runtime_preference(None, override_val.as_deref())?;
    let candidates: &[&'static str] = match pref {
        crate::tools::container::RuntimePreference::Auto => &["docker", "podman"],
        crate::tools::container::RuntimePreference::Docker => &["docker"],
        crate::tools::container::RuntimePreference::Podman => &["podman"],
    };

    let path_val = env_override.and_then(|m| m.get("PATH")).map(String::as_str);
    for &candidate in candidates {
        if offline {
            super::validate_offline_container_daemon_env_map(
                Some(candidate),
                |k| env_override.and_then(|m| m.get(k).cloned()),
                None,
                "shell_exec_container_probe",
            )?;
        }
        let bin = if let Some(p) = path_val {
            let Some(found) = find_executable_in_path(candidate, p) else {
                continue;
            };
            found
        } else {
            std::path::PathBuf::from(candidate)
        };
        if probe(candidate, &bin, path_val) {
            return Ok(Some((candidate, bin)));
        }
    }
    Ok(None)
}

pub(crate) fn resolve_container_runtime_checked_with_env(
    env_override: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<Option<(&'static str, std::path::PathBuf)>> {
    let offline = is_offline_active_with_btree_env(env_override);
    resolve_container_runtime_with_probe(env_override, |_candidate, bin, path_val| {
        let mut cmd = std::process::Command::new(bin);
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            crate::safety::process_env::CONTAINER_RUNTIME_ENV,
        );
        if let Some(overrides) = env_override {
            for &key in crate::safety::process_env::CONTAINER_RUNTIME_ENV
                .iter()
                .chain(&["HOME", "PODMAN_HOST"])
            {
                if let Some(val) = overrides.get(key) {
                    cmd.env(key, val);
                }
            }
        }
        if let Some(p) = path_val {
            cmd.env("PATH", p);
        }
        if offline {
            scrub_offline_std_container_daemon_env(&mut cmd);
        }
        cmd.arg("info");
        run_std_probe_bounded(cmd, false, SYNC_RUNTIME_PROBE_TIMEOUT)
            .is_some_and(|out| out.status.success())
    })
}

/// Detect an available responsive container runtime (`docker` or `podman`) using
/// an optional `env_override` `PATH`, returning both the runtime name and
/// resolved executable path.
pub(crate) fn resolve_container_runtime_with_env(
    env_override: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<(&'static str, std::path::PathBuf)> {
    resolve_container_runtime_checked_with_env(env_override)
        .ok()
        .flatten()
}

/// Detect an available responsive container runtime (`docker` or `podman`) using
/// an optional `env_override` `PATH`.
#[allow(dead_code)]
pub(crate) fn detect_container_runtime_with_env(
    env_override: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<&'static str> {
    resolve_container_runtime_with_env(env_override).map(|(name, _)| name)
}

/// Detect an available responsive container runtime (`docker` or `podman`) on PATH.
pub fn detect_container_runtime() -> Option<&'static str> {
    detect_container_runtime_with_env(None)
}

/// Build the hardened, network-isolated container `run` command shared by
/// `ShellExec::execute`, `schedule::runner::run_due_schedules`, and CLI `/sandbox run`.
pub(crate) fn build_sandbox_container_command(
    runtime: &str,
    image: &str,
    mount_dir: &Path,
    command: &str,
    env: &HashMap<String, String>,
) -> Result<(tokio::process::Command, tempfile::TempDir)> {
    let validated_image = validate_sandbox_image(image)?;
    let is_podman = Path::new(runtime).file_name().and_then(|s| s.to_str()) == Some("podman");
    let offline = is_offline_active_with_hash_env(env);
    if offline {
        let prog = if is_podman { "podman" } else { "docker" };
        super::validate_offline_container_daemon_env_map(
            Some(prog),
            |k| env.get(k).cloned(),
            Some(mount_dir),
            "shell_exec_sandbox",
        )?;
    }
    let mut c = tokio::process::Command::new(runtime);
    crate::safety::process_env::sanitize_command_env_preserve(
        &mut c,
        crate::safety::process_env::CONTAINER_RUNTIME_ENV,
    );
    if offline {
        scrub_offline_tokio_container_daemon_env(&mut c);
    }
    let selinux = crate::tools::container::is_selinux_enforcing();

    c.args([
        "run",
        "--rm",
        "--network",
        "none",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--memory",
        "4g",
        "--cpus",
        "2",
        "--pids-limit",
        "256",
    ]);
    if offline {
        c.arg("--pull=never");
    }
    if is_podman && is_podman_rootless_sync(runtime) {
        c.arg("--userns=keep-id");
    }
    if selinux {
        if is_podman {
            c.args([
                "--mount",
                &format!(
                    "type=bind,source={},destination=/workspace,relabel=private",
                    mount_dir.display()
                ),
            ]);
        } else {
            c.args(["-v", &format!("{}:/workspace:Z", mount_dir.display())]);
        }
    } else {
        c.args([
            "--mount",
            &format!(
                "type=bind,source={},destination=/workspace",
                mount_dir.display()
            ),
        ]);
    }
    c.args(["-w", "/workspace"]);

    let mask_guard = tempfile::tempdir()
        .map_err(|e| anyhow::anyhow!("Failed to create sandbox mask directory: {e}"))?;
    let mask_mounts = crate::tools::container::private_dir_mask_mounts_for_host(
        mount_dir,
        "/workspace",
        mask_guard.path(),
        selinux,
    )?;
    for mask in &mask_mounts {
        c.args(["-v", mask]);
    }

    for (k, v) in env {
        c.arg("-e").arg(format!("{k}={v}"));
    }
    if offline {
        for &(k, v) in super::OFFLINE_CHILD_ENV_VARS {
            if !env.contains_key(k) {
                c.arg("-e").arg(format!("{k}={v}"));
            }
        }
    }
    c.arg(validated_image).arg("sh").arg("-c").arg(command);
    Ok((c, mask_guard))
}

/// A `sed -i 's/old/new/[g]' file` invocation simple enough to intercept.
struct SedSubstitution {
    file: String,
    old_str: String,
    new_str: String,
    global: bool,
    /// `-i.bak` / `--in-place=.bak` backup suffix, if any.
    backup_suffix: Option<String>,
}

/// Attempt to parse a straightforward `sed -i 's/old/new/g' file` substitution.
/// Returns the parsed substitution if it is in the safe literal subset we can
/// faithfully reproduce, or `None` for anything that must run through the real
/// sed binary: empty patterns, regex metacharacters in the pattern, `&`/`\`
/// escapes in the replacement, flags other than ``/`g`, multiple files, extra
/// sed flags, or unquoted scripts.
fn try_parse_sed_substitution(command: &str) -> Option<SedSubstitution> {
    let trimmed = command.trim();

    // First token must be exactly `sed`.
    let after_sed = trimmed.strip_prefix("sed")?;
    if !after_sed.is_empty() && !after_sed.starts_with(char::is_whitespace) {
        return None;
    }

    // Find the quoted substitution expression: look for 's... or "s...
    let (quote_idx, quote_char) = trimmed
        .char_indices()
        .find(|(_, c)| *c == '\'' || *c == '"')?;

    // Between `sed` and the opening quote only in-place flags may appear;
    // anything else (addresses, -e, -n, -r, unquoted script, ...) → real sed.
    let mut saw_in_place = false;
    let mut backup_suffix: Option<String> = None;
    for token in trimmed["sed".len()..quote_idx].split_whitespace() {
        if token == "-i" || token == "--in-place" {
            if saw_in_place {
                return None;
            }
            saw_in_place = true;
        } else if token.starts_with("-i") && token.len() > 2 {
            if saw_in_place {
                return None;
            }
            // GNU attached-suffix form: -i.bak
            saw_in_place = true;
            backup_suffix = Some(token[2..].to_string());
        } else {
            let suffix = token.strip_prefix("--in-place=")?;
            if saw_in_place {
                return None;
            }
            saw_in_place = true;
            backup_suffix = Some(suffix.to_string());
        }
    }
    if !saw_in_place {
        return None;
    }
    // A backup suffix using shell globbing is beyond the safe subset.
    if backup_suffix
        .as_deref()
        .is_some_and(|s| s.contains('*') || s.is_empty())
    {
        return None;
    }

    let after_quote = &trimmed[quote_idx + 1..];
    let sub_end = after_quote.find(quote_char)?;
    let sub_expr = &after_quote[..sub_end]; // e.g. "s/old/new/g"

    // In double quotes, `$` (`$VAR`, `${VAR}`, `$(...)`) and `` ` `` undergo
    // shell expansion before sed ever sees the script (`T-7`). Skip host
    // interception so we never write `$VAR` literally while claiming equivalence.
    if quote_char == '"' && sub_expr.contains(['$', '`']) {
        return None;
    }

    if !sub_expr.starts_with('s') {
        return None; // y///, d, etc. → real sed
    }
    let delimiter = sub_expr.chars().nth(1)?;
    // sed forbids alphanumeric, backslash and whitespace delimiters.
    if delimiter.is_alphanumeric() || delimiter == '\\' || delimiter.is_whitespace() {
        return None;
    }
    let rest = &sub_expr[1 + delimiter.len_utf8()..];
    let mut parts = rest.split(delimiter);
    let old_str = parts.next()?;
    let new_str = parts.next()?;
    // Unterminated `s` command (no flags segment) — real sed errors on it;
    // don't improvise.
    let flags = parts.next()?;
    if parts.next().is_some() {
        return None; // extra unescaped delimiters → real sed's error
    }
    if !flags.is_empty() && flags != "g" {
        return None; // numeric / p / w / i flags → real sed
    }
    let global = flags == "g";

    // Empty pattern: sed reuses the previous regex (none exists here, so real
    // sed errors). Outside the safe subset — let real sed report it.
    if old_str.is_empty() {
        return None;
    }
    // Only intercept literal patterns (no regex metacharacters).
    if old_str.contains([
        '.', '*', '+', '?', '^', '$', '[', ']', '(', ')', '{', '}', '|', '\\',
    ]) {
        return None;
    }
    // Only intercept literal replacements (no `&` expansion or `\` escapes).
    if new_str.contains(['&', '\\']) {
        return None;
    }

    // Extract filename: text after the closing quote, trimmed
    let after_sub = after_quote[sub_end + 1..].trim();
    if after_sub.is_empty() {
        return None;
    }
    let file_tokens: Vec<&str> = after_sub.split_whitespace().collect();
    if file_tokens.len() != 1 {
        return None; // Multiple files or extra args — too complex
    }
    let file = file_tokens[0];
    if file.starts_with('-')
        || file.contains([
            '\'', '"', '$', '`', '*', '?', '~', ';', '|', '&', '<', '>', '(', ')', '\\',
        ])
    {
        return None;
    }

    Some(SedSubstitution {
        file: file.to_string(),
        old_str: old_str.to_string(),
        new_str: new_str.to_string(),
        global,
        backup_suffix,
    })
}

/// Resolve the sed target path the way the real command would: a relative path
/// is interpreted against the call's `cwd`, not the agent's process cwd.
fn resolve_sed_path(file: &str, cwd: Option<&str>) -> String {
    if Path::new(file).is_absolute() {
        return file.to_string();
    }
    match cwd {
        Some(dir) => Path::new(dir).join(file).to_string_lossy().into_owned(),
        // No explicit cwd: the command runs in the workspace root.
        None => crate::tools::workspace_root::anchor(file),
    }
}

/// Replace the first occurrence of `old` on EACH line — real sed's non-`g`
/// `s///` semantics operate per line, not on the whole file at once.
/// Returns the new content and the number of lines changed.
fn replace_first_per_line(content: &str, old: &str, new: &str) -> (String, usize) {
    let mut changed = 0usize;
    let out = content
        .split_inclusive('\n')
        .map(|segment| {
            let (body, newline) = match segment.strip_suffix('\n') {
                Some(body) => (body, "\n"),
                None => (segment, ""),
            };
            if body.contains(old) {
                changed += 1;
                format!("{}{}", body.replacen(old, new, 1), newline)
            } else {
                segment.to_string()
            }
        })
        .collect();
    (out, changed)
}

/// Apply a parsed sed substitution with stale-guard protection, mirroring real
/// GNU sed semantics for the intercepted literal subset: without `g` the first
/// match ON EACH LINE is replaced, `-i<suffix>` keeps a backup of the original
/// at `<file><suffix>`, and a no-match substitution exits 0 without touching
/// the file.
async fn apply_sed_substitution(file: &str, sub: &SedSubstitution) -> anyhow::Result<Value> {
    // Path validation (write-mode: sed -i mutates the target file).
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path_for_write(file, &safety)
        .map_err(|e| anyhow::anyhow!("sed interception path validation failed: {}", e))?;

    // Stale-guard
    if let Some(true) = is_file_stale(file) {
        anyhow::bail!(
            "File {} changed on disk since you last read it. Re-read the file and try again.",
            file
        );
    }

    let (content, _) = crate::tools::file::read_file_checked(
        file,
        &safety,
        Some(crate::tools::file::MAX_READ_SIZE),
    )
    .await?;

    let (new_content, replacements) = if sub.global {
        let count = content.matches(&sub.old_str).count();
        (content.replace(&sub.old_str, &sub.new_str), count)
    } else {
        replace_first_per_line(&content, &sub.old_str, &sub.new_str)
    };

    if replacements > 0 {
        let checker = crate::safety::SafetyChecker::with_working_dir(
            &safety,
            crate::tools::workspace_root::current_path(),
        );
        let check_write = |target: &str, body: &str| -> anyhow::Result<()> {
            let call = crate::api::types::ToolCall {
                id: "sed-intercept".to_string(),
                call_type: "function".to_string(),
                function: crate::api::types::ToolFunction {
                    name: "file_write".to_string(),
                    arguments: serde_json::json!({
                        "path": target,
                        "content": body,
                    })
                    .to_string(),
                },
            };
            checker.check_tool_call(&call)?;
            Ok(())
        };
        check_write(file, &new_content)?;

        // Honor `-i<suffix>`: keep a backup of the original, like real sed.
        if let Some(suffix) = &sub.backup_suffix {
            if !suffix.is_empty() {
                let backup_path = format!("{}{}", file, suffix);
                crate::tools::file::validate_tool_path_for_write(&backup_path, &safety)
                    .map_err(|e| anyhow::anyhow!("sed backup path validation failed: {}", e))?;
                check_write(&backup_path, &content)?;
                crate::tools::file::write_atomic_checked(
                    Path::new(&backup_path),
                    &content,
                    &safety,
                )
                .await?;
            }
        }
        crate::tools::file::write_atomic_checked(Path::new(file), &new_content, &safety).await?;
        crate::tools::file::clear_file_snapshot(file);
    }
    // A no-match substitution is NOT an error: real sed exits 0 and leaves the
    // file untouched. Report the zero replacements honestly instead of either
    // corrupting the file or inventing a failure.

    Ok(serde_json::json!({
        "exit_code": 0,
        "stdout": "",
        "stderr": "",
        "stdout_pagination": {"offset":0,"limit":10000,"total_chars":0,"has_more":false},
        "stderr_pagination": {"offset":0,"limit":10000,"total_chars":0,"has_more":false},
        "truncated": false,
        "capture_truncated": false,
        "stdout_capture_truncated": false,
        "stderr_capture_truncated": false,
        "stdout_total_bytes": 0_u64,
        "stderr_total_bytes": 0_u64,
        "stdout_omitted_bytes": 0_u64,
        "stderr_omitted_bytes": 0_u64,
        "duration_ms": 0,
        "timed_out": false,
        "intercepted": true,
        "replacements": replacements,
        "tool": "file_edit"
    }))
}

/// Resolve and validate the host working directory for a non-sandboxed `shell_exec`
/// invocation. When spawning `cmd.exe` on Windows, validates BOTH explicit `cwd` and
/// inherited workspace/`process_cwd()` (`explicit_cwd == None`) via
/// [`crate::tools::workspace_root::prepare_windows_cmd_exe_workdir`] so UNC or
/// unshortenable `>= 248`-char directories fail closed instead of silently falling
/// back to `C:\Windows`.
pub(crate) fn resolve_host_shell_launch_cwd(
    shell: &str,
    explicit_cwd: Option<&str>,
    workspace_cwd: &Path,
    is_windows: bool,
) -> Result<Option<std::path::PathBuf>> {
    if is_windows && crate::tools::workspace_root::is_windows_cmd_exe_shell(shell) {
        let target = explicit_cwd.map(Path::new).unwrap_or(workspace_cwd);
        let safe_dir = crate::tools::workspace_root::prepare_windows_cmd_exe_workdir(target)
            .map_err(anyhow::Error::msg)?;
        return Ok(Some(safe_dir));
    }
    Ok(explicit_cwd
        .map(|cwd| crate::tools::workspace_root::simplify_windows_verbatim_path(Path::new(cwd))))
}

/// Returns the platform-appropriate shell and flag for command execution.
///
/// On Windows, returns `("cmd", "/C")`. On Unix-like systems, returns `("sh", "-c")`.
pub fn default_shell() -> (&'static str, &'static str) {
    if cfg!(target_os = "windows") {
        ("cmd", "/C")
    } else {
        ("sh", "-c")
    }
}

/// Heuristic: does `command` invoke a build/test/compile that routinely exceeds
/// the 60s shell default on large projects? Used to raise the timeout floor so
/// the command can finish and report instead of being killed with empty output.
fn command_is_long_running_build(command: &str) -> bool {
    let c = command.to_lowercase();
    const MARKERS: &[&str] = &[
        "cargo build",
        "cargo check",
        "cargo test",
        "cargo clippy",
        "cargo bench",
        "cargo install",
        "cargo doc",
        "cargo run",
        "cmake",
        "ninja",
        "npm run build",
        "npm install",
        "npm ci",
        "yarn build",
        "pnpm build",
        "go build",
        "go test",
        "gradle",
        "bazel",
        "pip install",
    ];
    MARKERS.iter().any(|m| c.contains(m))
}

/// Maximum bytes captured per stream from a shell command. Output beyond this
/// is still drained (so the child never blocks on a full pipe) but discarded,
/// so a runaway process can't OOM the agent before the timeout reaps it.
const MAX_CAPTURE_BYTES: usize = 10 * 1024 * 1024; // 10 MiB

/// Read a child pipe to EOF, keeping at most `MAX_CAPTURE_BYTES` in memory while
/// still consuming the rest so the process isn't blocked on a full pipe.
///
/// Shares incremental progress via `partial` so even if an escaped descendant holds
/// the pipe open past `DRAIN_AFTER_KILL` and the drain task is aborted, captured
/// bytes and `total_bytes` survive intact.
async fn drain_capped<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    partial: std::sync::Arc<std::sync::Mutex<crate::tools::process_guard::DrainStats>>,
) -> crate::tools::process_guard::DrainStats {
    use tokio::io::AsyncReadExt;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if let Ok(mut guard) = partial.lock() {
                    guard.1 = guard.1.saturating_add(n as u64);
                    if guard.0.len() < MAX_CAPTURE_BYTES {
                        let take = n.min(MAX_CAPTURE_BYTES - guard.0.len());
                        guard.0.extend_from_slice(&chunk[..take]);
                    }
                    guard.2 = guard.1 > MAX_CAPTURE_BYTES as u64;
                }
                // Beyond the cap: keep reading to drain the pipe, discard excess.
            }
        }
    }
    take_partial_drain(&partial)
}

fn take_partial_drain(
    partial: &std::sync::Mutex<crate::tools::process_guard::DrainStats>,
) -> crate::tools::process_guard::DrainStats {
    match partial.lock() {
        Ok(mut guard) => std::mem::take(&mut *guard),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

/// Reject mount-spec delimiters (`:` outside a Windows drive prefix, `,`, `"`,
/// NUL, CR/LF) so a sandbox working directory can never be split or quoted into
/// extra container `--mount` CSV options.
fn has_disallowed_sandbox_mount_chars(s: &str) -> bool {
    if s.contains([',', '"', '\0', '\n', '\r']) {
        return true;
    }
    let bytes = s.as_bytes();
    let rest = if cfg!(windows)
        && bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        &s[2..]
    } else {
        s
    };
    rest.contains(':')
}

/// Validate and canonicalize the host directory bind-mounted at `/workspace`
/// when container sandbox mode is active.
pub(crate) fn validate_sandbox_mount_dir(
    cwd: Option<&str>,
    workspace_root: &Path,
) -> Result<std::path::PathBuf> {
    let canon_workspace = workspace_root.canonicalize().map_err(|e| {
        anyhow::anyhow!(
            "Sandbox workspace root '{}' cannot be canonicalized: {}",
            workspace_root.display(),
            e
        )
    })?;

    let canon_mount = if let Some(raw) = cwd {
        if raw.trim().is_empty() {
            anyhow::bail!("Sandbox cwd must not be empty");
        }
        if has_disallowed_sandbox_mount_chars(raw) {
            anyhow::bail!(
                "Sandbox cwd must not contain ':' or ',' mount delimiters or control characters: {}",
                raw
            );
        }
        let raw_path = Path::new(raw);
        for component in raw_path.components() {
            if matches!(component, std::path::Component::ParentDir) {
                anyhow::bail!("cwd must not contain path traversal (..): {}", raw);
            }
        }
        if crate::safety::source_context::path_contains_private_discovery_state(raw_path) {
            anyhow::bail!(
                "Sandbox cwd must not enter private or VCS directory: {}",
                raw
            );
        }

        // Walk component-by-component pushing each `Component::Normal(seg)` onto
        // `cursor` (which strips trailing path separators) and calling
        // `symlink_metadata` at every step so trailing slashes like `inner_link/`
        // cannot force `lstat` to dereference a symlink and bypass the refusal.
        let (mut cursor, walk_path) = if raw_path.is_absolute() {
            if let Ok(rel) = raw_path.strip_prefix(&canon_workspace) {
                (canon_workspace.clone(), rel)
            } else if let Ok(rel) = raw_path.strip_prefix(workspace_root) {
                (canon_workspace.clone(), rel)
            } else {
                (std::path::PathBuf::new(), raw_path)
            }
        } else {
            (canon_workspace.clone(), raw_path)
        };

        for component in walk_path.components() {
            match component {
                std::path::Component::Prefix(prefix) => cursor.push(prefix.as_os_str()),
                std::path::Component::RootDir => cursor.push(component.as_os_str()),
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    anyhow::bail!("cwd must not contain path traversal (..): {}", raw);
                }
                std::path::Component::Normal(seg) => {
                    cursor.push(seg);
                    let meta = std::fs::symlink_metadata(&cursor).map_err(|e| {
                        anyhow::anyhow!("Sandbox cwd '{}' cannot be inspected: {}", raw, e)
                    })?;
                    if meta.file_type().is_symlink() {
                        anyhow::bail!("Sandbox cwd must not be or traverse a symlink: {}", raw);
                    }
                }
            }
        }
        let requested = cursor;

        let canon = requested
            .canonicalize()
            .map_err(|e| anyhow::anyhow!("Sandbox cwd '{}' cannot be canonicalized: {}", raw, e))?;
        if !canon.is_dir() {
            anyhow::bail!("Sandbox cwd '{}' is not a directory", raw);
        }
        if !canon.starts_with(&canon_workspace) {
            anyhow::bail!(
                "Sandbox cwd '{}' resolves outside workspace root '{}'",
                raw,
                canon_workspace.display()
            );
        }
        canon
    } else {
        if !canon_workspace.is_dir() {
            anyhow::bail!(
                "Sandbox workspace root '{}' is not a directory",
                canon_workspace.display()
            );
        }
        canon_workspace.clone()
    };

    if let Ok(rel) = canon_mount.strip_prefix(&canon_workspace) {
        if crate::safety::source_context::path_contains_private_discovery_state(rel) {
            anyhow::bail!(
                "Sandbox cwd '{}' resolves inside a private or VCS directory",
                canon_mount.display()
            );
        }
    }

    let canon_str = canon_mount.to_string_lossy();
    if has_disallowed_sandbox_mount_chars(&canon_str) {
        anyhow::bail!(
            "Sandbox mount path '{}' contains disallowed mount delimiter (':' or ',')",
            canon_str
        );
    }

    let mount_safe = crate::tools::workspace_root::sync_scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(canon_workspace.clone()),
        || crate::tools::container::is_safe_host_mount(&canon_str),
    );
    if !mount_safe {
        anyhow::bail!(
            "Sandbox mount source '{}' is blocked by container host-mount safety policy",
            canon_str
        );
    }

    Ok(canon_mount)
}

/// Shell command execution tool.
pub struct ShellExec;

#[async_trait]
impl Tool for ShellExec {
    fn name(&self) -> &str {
        "shell_exec"
    }

    fn description(&self) -> &str {
        "Execute shell command. Use for builds, tests, and system operations. Runs with timeout."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "Command to execute"},
                "cwd": {"type": "string", "description": "Working directory"},
                "timeout_secs": {"type": "integer", "default": 60, "description": "Timeout in seconds"},
                "env": {"type": "object", "additionalProperties": {"type": "string"}},
                "output_offset": {"type": "integer", "default": 0, "description": "Character offset for paginated output"},
                "output_limit": {"type": "integer", "default": 10000, "description": "Maximum characters per output page"}
            },
            "required": ["command"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            /// `cmd` is accepted as an alias: models frequently emit it for
            /// shell commands, and it previously failed with
            /// "missing field 'command'".
            #[serde(alias = "cmd")]
            command: String,
            cwd: Option<String>,
            #[serde(default = "default_timeout")]
            timeout_secs: u64,
            #[serde(default)]
            env: HashMap<String, String>,
            #[serde(default)]
            output_offset: usize,
            #[serde(default = "default_output_limit")]
            output_limit: usize,
        }

        fn default_timeout() -> u64 {
            60
        }

        fn default_output_limit() -> usize {
            10000
        }

        let mut args: Args = serde_json::from_value(args)?;

        // Known build and test commands receive a 600s timeout floor so slow
        // compilations finish instead of being killed blind and retried.
        if command_is_long_running_build(&args.command) {
            args.timeout_secs = args.timeout_secs.max(600);
        }

        // Cap timeout to prevent indefinite hangs (1 hour max)
        const MAX_TIMEOUT_SECS: u64 = 3600;
        args.timeout_secs = args.timeout_secs.min(MAX_TIMEOUT_SECS);

        // Command length limit to prevent abuse
        const MAX_COMMAND_LENGTH: usize = 10_000;
        if args.command.len() > MAX_COMMAND_LENGTH {
            anyhow::bail!(
                "Command exceeds maximum length of {} characters",
                MAX_COMMAND_LENGTH
            );
        }

        // Validate cwd: no path traversal; relative paths resolve against the workspace root.
        let raw_cwd = args.cwd.clone();
        if let Some(cwd) = args.cwd.clone() {
            let cwd_path = Path::new(&cwd);
            for component in cwd_path.components() {
                if let std::path::Component::ParentDir = component {
                    anyhow::bail!("cwd must not contain path traversal (..): {}", cwd);
                }
            }
            if !cwd_path.is_absolute() {
                let resolved = crate::tools::workspace_root::current_path().join(cwd_path);
                args.cwd = Some(resolved.to_string_lossy().into_owned());
            }
        }

        // Validate environment variable names and values
        for (name, value) in &args.env {
            if name.contains('=') {
                anyhow::bail!("Environment variable name must not contain '=': {}", name);
            }
            if name.contains('\0') {
                anyhow::bail!(
                    "Environment variable name must not contain null bytes: {}",
                    name
                );
            }
            if value.contains('\0') {
                anyhow::bail!(
                    "Environment variable value must not contain null bytes (var: {})",
                    name
                );
            }
            // The structured env map must not smuggle what the command-string
            // DANGEROUS_ENV_VARS check would block (loader injection,
            // interpreter startup hooks, PATH hijack). Both enforce the same
            // shared list — see DENIED_ENV_VARS for what's deliberately NOT
            // denied (ENV, LD_DEBUG, HOME, …).
            let upper = name.to_ascii_uppercase();
            // Git config passed through the environment would replace the
            // untrusted-repository neutralisation set below.
            if crate::safety::git_exec::is_git_config_env(name) {
                anyhow::bail!(
                    "Environment variable '{}' is not allowed in shell_exec env (it would \
                     override the git hardening of this shell)",
                    name
                );
            }
            if crate::safety::checker::validation::DENIED_ENV_VARS.contains(&upper.as_str()) {
                anyhow::bail!(
                    "Environment variable '{}' is not allowed in shell_exec env (injection risk)",
                    name
                );
            }
        }

        // Enforce `--offline` loopback-only zero internet egress before dangerous-pattern, sed interception, or spawning (`DC-1`).
        if crate::boot::offline_fallback::is_process_offline_mode() {
            super::enforce_offline_shell_command(
                &args.command,
                &args.env,
                args.cwd.as_deref().map(Path::new),
                "shell_exec",
            )?;
        }

        // Block dangerous patterns that are common in reverse shells and
        // data exfiltration payloads. This is defense-in-depth; the safety
        // checker provides the primary validation layer.
        if let Some(pattern) = super::find_dangerous_shell_pattern(&args.command) {
            anyhow::bail!("Blocked potentially dangerous shell pattern: {}", pattern);
        }

        // Intercept simple sed -i substitutions and route through file tools
        // for stale-guard protection — ONLY when container sandbox mode is NOT
        // active. When sandbox mode is active, `sed -i` must flow through
        // `validate_sandbox_mount_dir`, `detect_container_runtime`, and the
        // isolated container runtime instead of writing the host file directly.
        let sed_sub = (!is_container_sandbox_enabled())
            .then(|| try_parse_sed_substitution(&args.command))
            .flatten();
        if let Some(sub) = sed_sub {
            // Real sed resolves relative paths against the command's cwd; the
            // interception must do the same or it would edit the wrong file.
            let resolved = resolve_sed_path(&sub.file, args.cwd.as_deref());
            // Intercept only when the resolved path passes write validation;
            // otherwise let the real sed run under the shell like any command.
            let safety = crate::tools::file::resolve_safety_config(None);
            if crate::tools::file::validate_tool_path_for_write(&resolved, &safety).is_ok() {
                return apply_sed_substitution(&resolved, &sub).await;
            }
        }

        let (mut cmd, _sandbox_mask_guard) = if is_container_sandbox_enabled() {
            let workspace_root = crate::tools::workspace_root::current_path();
            let mount_dir = validate_sandbox_mount_dir(raw_cwd.as_deref(), &workspace_root)?;
            let image = validated_container_sandbox_image()?;
            let (runtime, _runtime_path) = resolve_container_runtime_checked_with_env(None)?
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Container sandbox mode is enabled (--sandbox, /sandbox on, or SELFWARE_SANDBOX=1), \
                         but no responsive docker or podman runtime was found (check daemon status or SELFWARE_CONTAINER_RUNTIME)"
                    )
                })?;
            let (c, guard) = build_sandbox_container_command(
                runtime,
                &image,
                &mount_dir,
                &args.command,
                &args.env,
            )?;
            (c, Some(guard))
        } else {
            let (shell, flag) = default_shell();
            let mut c = tokio::process::Command::new(shell);
            // Clear inherited environment immediately after spawn setup to prevent
            // secret leakage, then re-add the shared non-sensitive allowlist
            // (see safety::process_env); task-specific env vars are layered below.
            crate::safety::process_env::sanitize_command_env(&mut c);
            #[cfg(windows)]
            {
                if shell.eq_ignore_ascii_case("cmd") && !args.command.contains(['\r', '\n', '\0']) {
                    use std::os::windows::process::CommandExt;
                    c.args(["/D", "/S", flag]);
                    c.as_std_mut().raw_arg(format!("\"{}\"", args.command));
                } else {
                    c.arg(flag).arg(&args.command);
                }
            }
            #[cfg(not(windows))]
            c.arg(flag).arg(&args.command);

            // Run in the agent's workspace root (an explicit `cwd` overrides it).
            // On Windows `cmd.exe`, validate both explicit `args.cwd` AND inherited
            // `current_path()` / `process_cwd()` so UNC or >=248-char working directories
            // fail closed before spawn instead of falling back to `C:\Windows`.
            crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut c);
            let workspace_cwd = crate::tools::workspace_root::current_path();
            if let Some(clean_cwd) = resolve_host_shell_launch_cwd(
                shell,
                args.cwd.as_deref(),
                &workspace_cwd,
                cfg!(windows),
            )? {
                c.current_dir(clean_cwd);
            }

            c.envs(&args.env);
            super::apply_offline_child_env(&mut c);
            // Every git this shell runs (directly or from a script) must not
            // execute what an untrusted repository configured (fsmonitor,
            // textconv, external diff, filters, hooks, pager).
            let git_dir = args
                .cwd
                .as_ref()
                .map(std::path::PathBuf::from)
                .unwrap_or_else(crate::tools::workspace_root::current_path);
            crate::safety::git_exec::apply_shell_git_env(&mut c, &git_dir);
            (c, None)
        };

        cmd.kill_on_drop(true);
        // Run the child in its own process group so a timeout can reap the
        // ENTIRE process tree (grandchildren included, e.g. cargo -> rustc), not
        // just the direct shell — `kill_on_drop`/`child.kill()` only signal the
        // immediate child, so a backgrounded subprocess would otherwise orphan
        // into a defunct zombie holding target/ locks.
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let start = std::time::Instant::now();
        let mut child = cmd.spawn()?;
        let mut pg_guard = crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&child);
        if let Err(err) = pg_guard.ensure_containment_or_kill() {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            return Err(err.into());
        }

        // Drain stdout/stderr concurrently (bounded) so a chatty process can't
        // deadlock on a full pipe or OOM the agent with unbounded output.
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_partial = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0_u64, false)));
        let stderr_partial = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0_u64, false)));
        let stdout_partial_task = std::sync::Arc::clone(&stdout_partial);
        let stderr_partial_task = std::sync::Arc::clone(&stderr_partial);

        struct ShellDrainAbortGuard {
            stdout_task: Option<tokio::task::JoinHandle<(Vec<u8>, u64, bool)>>,
            stderr_task: Option<tokio::task::JoinHandle<(Vec<u8>, u64, bool)>>,
        }
        impl Drop for ShellDrainAbortGuard {
            fn drop(&mut self) {
                if let Some(ref h) = self.stdout_task {
                    h.abort();
                }
                if let Some(ref h) = self.stderr_task {
                    h.abort();
                }
            }
        }
        let mut drain_guard = ShellDrainAbortGuard {
            stdout_task: Some(tokio::spawn(async move {
                match stdout_pipe {
                    Some(s) => drain_capped(s, stdout_partial_task).await,
                    None => (Vec::new(), 0_u64, false),
                }
            })),
            stderr_task: Some(tokio::spawn(async move {
                match stderr_pipe {
                    Some(s) => drain_capped(s, stderr_partial_task).await,
                    None => (Vec::new(), 0_u64, false),
                }
            })),
        };

        // One absolute deadline covering BOTH the process and the output
        // drain (review finding: a descendant holding the pipes open kept the
        // tool waiting past timeout_secs even after the parent exited).
        let deadline = std::time::Instant::now() + Duration::from_secs(args.timeout_secs);
        let wait_result = tokio::time::timeout(
            Duration::from_secs(args.timeout_secs),
            crate::tools::process_guard::wait_for_exit_without_reaping(&mut child),
        )
        .await;

        let (status_before_drain, mut timed_out) = match wait_result {
            Ok(Ok(status)) => (status, false),
            Ok(Err(e)) => {
                pg_guard.kill();
                return Err(e.into());
            }
            Err(_) => {
                // Timed out: kill the whole process group, but retain the
                // unreaped leader until drain cleanup has finished so its pgid
                // cannot be recycled underneath a later group signal.
                pg_guard.kill();
                let _ = child.start_kill();
                (None, true)
            }
        };

        // Await the drains only up to the same absolute deadline. A child that
        // backgrounded a pipe-holding descendant (`sleep 300 &`) must not hold
        // the tool past the budget — reap the group and report the timeout.
        //
        // Each drain has its own result slot (shared helper with
        // `run_command_bounded`): output a drain ALREADY captured survives a
        // timeout of the other one instead of being discarded with it.
        let (
            (stdout_bytes, stdout_total_bytes, stdout_capture_truncated),
            (stderr_bytes, stderr_total_bytes, stderr_capture_truncated),
        ) = {
            use crate::tools::process_guard::{collect_drains_until, DrainStats, DRAIN_AFTER_KILL};
            let mut stdout_slot: Option<DrainStats> = None;
            let mut stderr_slot: Option<DrainStats> = None;
            {
                let stdout_task = drain_guard.stdout_task.as_mut().expect("stdout_task");
                let stderr_task = drain_guard.stderr_task.as_mut().expect("stderr_task");
                collect_drains_until(
                    tokio::time::Instant::from_std(deadline),
                    (stdout_task, &mut stdout_slot),
                    (stderr_task, &mut stderr_slot),
                )
                .await;
            }
            if stdout_slot.is_none() || stderr_slot.is_none() {
                // A descendant still holds a pipe past the budget: reap the
                // group so the pipe closes, give the drain(s) a short bounded
                // chance to reach EOF, then abort only the unfinished ones.
                let _ = pg_guard.kill_and_wait_bounded(DRAIN_AFTER_KILL);
                timed_out = true;
                let stdout_task = drain_guard.stdout_task.as_mut().expect("stdout_task");
                let stderr_task = drain_guard.stderr_task.as_mut().expect("stderr_task");
                collect_drains_until(
                    tokio::time::Instant::now() + DRAIN_AFTER_KILL,
                    (stdout_task, &mut stdout_slot),
                    (stderr_task, &mut stderr_slot),
                )
                .await;
                if stdout_slot.is_none() {
                    if let Some(h) = drain_guard.stdout_task.take() {
                        h.abort();
                    }
                    let (buf, total, cap_trunc) = take_partial_drain(&stdout_partial);
                    stdout_slot = Some((buf, total, cap_trunc));
                }
                if stderr_slot.is_none() {
                    if let Some(h) = drain_guard.stderr_task.take() {
                        h.abort();
                    }
                    let (buf, total, cap_trunc) = take_partial_drain(&stderr_partial);
                    stderr_slot = Some((buf, total, cap_trunc));
                }
            }
            let _ = drain_guard.stdout_task.take();
            let _ = drain_guard.stderr_task.take();
            (
                stdout_slot.unwrap_or_default(),
                stderr_slot.unwrap_or_default(),
            )
        };
        let duration_ms = start.elapsed().as_millis() as u64;

        let status = match status_before_drain {
            Some(status) => status,
            None => child.wait().await?,
        };

        // Even if stdout/stderr pipes closed on child exit, verify zero detached
        // descendants remain active (and job accounting succeeded) in the Windows
        // Job Object (`P1.3`) BEFORE disarming!
        let lingering_job_descendants =
            !timed_out && pg_guard.has_active_job_processes_after_grace(Duration::from_millis(150));
        if lingering_job_descendants {
            let _ = pg_guard.kill_and_wait_bounded(Duration::from_secs(2));
            pg_guard.kill();
        }

        let stdout_omitted_bytes = stdout_total_bytes.saturating_sub(stdout_bytes.len() as u64);
        let stderr_omitted_bytes = stderr_total_bytes.saturating_sub(stderr_bytes.len() as u64);
        let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
        let stderr = if timed_out {
            // Keep whatever stderr was captured before the kill, then the
            // timeout notice (always present so callers can key on it).
            let captured = String::from_utf8_lossy(&stderr_bytes);
            let notice = format!(
                "Command timed out after {}s and was killed (whole process group \
                 reaped). For long-running builds/tests (e.g. `cargo \
                 check`/`build`/`test`), retry the SAME command with a larger \
                 timeout, e.g. add \"timeout_secs\": 600 to the tool arguments.",
                args.timeout_secs
            );
            if captured.trim().is_empty() {
                notice
            } else {
                format!("{}\n{}", captured.trim_end(), notice)
            }
        } else if lingering_job_descendants {
            let captured = String::from_utf8_lossy(&stderr_bytes);
            let notice = "[shell_exec] Command left lingering descendant processes after shell exit; descendant process tree was terminated.".to_string();
            if captured.trim().is_empty() {
                notice
            } else {
                format!("{}\n{}", captured.trim_end(), notice)
            }
        } else {
            String::from_utf8_lossy(&stderr_bytes).into_owned()
        };

        let exit_code = if timed_out || lingering_job_descendants {
            -1
        } else {
            status.code().unwrap_or(-1)
        };

        let stdout = crate::safety::redact::redact_stream_before_truncation(
            &stdout,
            stdout_capture_truncated,
        );
        let stderr = crate::safety::redact::redact_stream_before_truncation(
            &stderr,
            stderr_capture_truncated,
        );

        let (stdout_page, mut stdout_pagination) =
            super::truncate_with_pagination(&stdout, args.output_offset, args.output_limit);
        stdout_pagination.capture_truncated = stdout_capture_truncated;
        let (stderr_page, mut stderr_pagination) =
            super::truncate_with_pagination(&stderr, args.output_offset, args.output_limit);
        stderr_pagination.capture_truncated = stderr_capture_truncated;

        let capture_truncated = stdout_capture_truncated || stderr_capture_truncated;
        let truncated =
            stdout_pagination.has_more || stderr_pagination.has_more || capture_truncated;

        if !timed_out && !lingering_job_descendants {
            pg_guard.disarm();
        }

        Ok(serde_json::json!({
            "exit_code": exit_code,
            "stdout": stdout_page,
            "stderr": stderr_page,
            "stdout_pagination": stdout_pagination,
            "stderr_pagination": stderr_pagination,
            "truncated": truncated,
            "capture_truncated": capture_truncated,
            "stdout_capture_truncated": stdout_capture_truncated,
            "stderr_capture_truncated": stderr_capture_truncated,
            "stdout_total_bytes": stdout_total_bytes,
            "stderr_total_bytes": stderr_total_bytes,
            "stdout_omitted_bytes": stdout_omitted_bytes,
            "stderr_omitted_bytes": stderr_omitted_bytes,
            "duration_ms": duration_ms,
            "timed_out": timed_out
        }))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/shell_exec/mod_test.rs"]
mod tests;

#[cfg(test)]
mod sandbox_sed_guard_tests {
    use super::*;

    #[tokio::test]
    async fn sed_in_place_does_not_bypass_container_sandbox_via_host_interception() {
        let ws = tempfile::tempdir().expect("tempdir");
        let victim = ws.path().join("victim.txt");
        std::fs::write(&victim, "old\n").expect("write victim");

        let args = serde_json::json!({
            "command": format!("sed -i 's/old/new/' {}", victim.display()),
            "cwd": "/etc",
            "timeout_secs": 5
        });

        let err = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            scope_test_container_sandbox_enabled(true, ShellExec.execute(args)),
        )
        .await
        .expect_err("sandbox mode must reject /etc cwd instead of intercepting sed -i on host");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("sandbox") || msg.contains("workspace") || msg.contains("/etc"),
            "unexpected sandbox rejection: {msg}"
        );
        assert_eq!(
            std::fs::read_to_string(&victim).expect("read victim"),
            "old\n",
            "host file must not be mutated by sed interception while container sandbox is active"
        );
    }

    #[tokio::test]
    async fn p1_3_shell_exec_redacts_secrets_and_pem_before_pagination_slicing() {
        let ws = tempfile::tempdir().expect("tempdir");
        // Emit a multi-line PEM private key + URL credential, then request `output_offset`
        // skipping past the `-----BEGIN` header line and `output_limit` cutting mid-token!
        let cmd = concat!(
            "printf '-----BEGIN RSA PRIVATE KEY-----\\n",
            "MIIEpAIBAAKCAQEAShellExecPageSlicePemSecret7777==\\n",
            "-----END RSA PRIVATE KEY-----\\n",
            "dsn=https://admin:ShellExecUrlSecret8888@db.internal/app\\n'"
        );
        let res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            scope_test_container_sandbox_enabled(
                false,
                ShellExec.execute(serde_json::json!({
                    "command": cmd,
                    "output_offset": 32,
                    "output_limit": 90,
                    "timeout_secs": 5
                })),
            ),
        )
        .await
        .expect("shell_exec must succeed");
        let page = res["stdout"].as_str().unwrap_or("");
        assert!(
            !page.contains("ShellExecPageSlicePemSecret7777")
                && !page.contains("ShellExecUrlSecret8888"),
            "page-sliced shell_exec stdout leaked secret across offset/limit boundary: {page}"
        );
    }

    #[tokio::test]
    async fn t7_sed_in_place_skips_host_interception_on_double_quoted_shell_expansions() {
        assert!(try_parse_sed_substitution(r#"sed -i "s/foo/$BAR/g" target.txt"#).is_none());
        assert!(try_parse_sed_substitution(r#"sed -i "s/foo/${BAR}/g" target.txt"#).is_none());
        assert!(try_parse_sed_substitution(r#"sed -i "s/foo/$(id)/g" target.txt"#).is_none());
        assert!(try_parse_sed_substitution("sed -i \"s/foo/`id`/g\" target.txt").is_none());
        assert!(try_parse_sed_substitution(r#"sed -i 's/foo/bar/g' "$FILE""#).is_none());
        // Single-quoted literal replacement without regex metacharacters still intercepts cleanly.
        assert!(try_parse_sed_substitution("sed -i 's/foo/bar/g' target.txt").is_some());
        // Duplicate `-i` / `--in-place` flags have divergent GNU vs BSD backup semantics and must
        // be refused by host interception (`None` -> real sed / opaque mutator).
        for dup in [
            "sed -i -i 's/foo/bar/g' target.txt",
            "sed -i.bak -i 's/foo/bar/g' target.txt",
            "sed -i -i.bak 's/foo/bar/g' target.txt",
            "sed -i.a -i.b 's/foo/bar/g' target.txt",
            "sed --in-place -i.bak 's/foo/bar/g' target.txt",
            "sed -i.bak --in-place=.orig 's/foo/bar/g' target.txt",
        ] {
            assert!(
                try_parse_sed_substitution(dup).is_none(),
                "duplicate in-place sed `{dup}` must not be intercepted as a covered edit"
            );
        }

        #[cfg(unix)]
        {
            let ws = tempfile::tempdir().expect("tempdir");
            let f = ws.path().join("expand.txt");
            std::fs::write(&f, "hello PLACEHOLDER\n").unwrap();
            // Portable across BSD/macOS and GNU sed via `-i.bak`.
            let res = crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
                scope_test_container_sandbox_enabled(
                    false,
                    ShellExec.execute(serde_json::json!({
                        "command": format!("sed -i.bak \"s/PLACEHOLDER/$BAR/g\" {}", f.display()),
                        "env": { "BAR": "EXPANDED_VALUE" },
                        "timeout_secs": 5
                    })),
                ),
            )
            .await
            .expect("shell sed must run");
            assert_eq!(res["exit_code"], 0, "{res}");
            assert!(
                res.get("intercepted").is_none(),
                "must not claim intercepted: {res}"
            );
            assert_eq!(
                std::fs::read_to_string(&f).unwrap(),
                "hello EXPANDED_VALUE\n"
            );
        }
    }

    #[test]
    fn resolve_host_shell_launch_cwd_blocks_unc_and_long_paths_for_windows_cmd_exe() {
        // Explicit UNC cwd rejected for cmd.exe.
        let unc_err = resolve_host_shell_launch_cwd(
            "cmd",
            Some(r"\\server\share\repo"),
            Path::new(r"C:\ws"),
            true,
        )
        .expect_err("explicit UNC cwd must fail closed for cmd.exe");
        assert!(unc_err
            .to_string()
            .contains("silently falls back to C:\\Windows"));

        // Inherited UNC process_cwd (`explicit_cwd == None`) ALSO rejected for cmd.exe!
        let inherited_unc_err = resolve_host_shell_launch_cwd(
            "cmd.exe",
            None,
            Path::new(r"\\?\UNC\server\share\repo"),
            true,
        )
        .expect_err("inherited UNC workspace/process cwd must fail closed for cmd.exe");
        assert!(inherited_unc_err
            .to_string()
            .contains("silently falls back to C:\\Windows"));

        // Inherited >= 248-char unshortenable cwd rejected for cmd.exe.
        let long_ws = std::path::PathBuf::from(format!(r"C:\{}", "x".repeat(250)));
        let long_err = resolve_host_shell_launch_cwd("cmd", None, &long_ws, true)
            .expect_err("inherited >=248-char cwd must fail closed for cmd.exe");
        assert!(long_err
            .to_string()
            .contains("silently falls back to C:\\Windows"));

        // Valid `< 248`-char `\\?\C:\repo` simplified and returned explicitly for cmd.exe.
        let ok_dir = resolve_host_shell_launch_cwd("cmd", None, Path::new(r"\\?\C:\repo"), true)
            .expect("valid <248 verbatim drive cwd must succeed");
        assert_eq!(ok_dir, Some(std::path::PathBuf::from(r"C:\repo")));
    }
}

#[cfg(all(test, unix))]
mod offline_container_probe_local_socket_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    fn spawn_daemon_tcp_canary() -> (u16, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind canary listener");
        let port = listener.local_addr().expect("canary addr").port();
        listener
            .set_nonblocking(true)
            .expect("nonblocking canary listener");
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_bg = Arc::clone(&hits);
        let stop_bg = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((_sock, _)) => {
                        hits_bg.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (port, hits, stop)
    }

    fn write_fake_runtime_binary(
        bin_dir: &Path,
        name: &str,
        invocations_log: &Path,
    ) -> std::path::PathBuf {
        let bin_path = bin_dir.join(name);
        let script = format!(
            "#!/bin/sh\nprintf '%s %s\\n' '{name}' \"$*\" >> '{}'\nif [ \"$1\" = \"info\" ]; then\n  echo \"true\"\n  exit 0\nfi\nexit 0\n",
            invocations_log.display()
        );
        std::fs::write(&bin_path, script).expect("write fake runtime script");
        let mut perms = std::fs::metadata(&bin_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin_path, perms).unwrap();
        bin_path
    }

    #[tokio::test]
    async fn offline_container_probes_and_sandbox_reject_remote_and_tcp_daemons_before_spawn() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let env_guard = crate::test_support::EnvGuard::capture(&[
            "PATH",
            "HOME",
            "XDG_CONFIG_HOME",
            "SELFWARE_CONTAINER_RUNTIME",
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "DOCKER_CONFIG",
            "DOCKER_MACHINE_NAME",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
            "PODMAN_HOST",
            "CONTAINERS_CONF",
            "CONTAINERS_CONF_OVERRIDE",
            "PODMAN_CONNECTIONS_CONF",
        ]);
        let clear_daemon_vars = || {
            for k in [
                "XDG_CONFIG_HOME",
                "SELFWARE_CONTAINER_RUNTIME",
                "DOCKER_HOST",
                "DOCKER_CONTEXT",
                "DOCKER_CONFIG",
                "DOCKER_MACHINE_NAME",
                "CONTAINER_HOST",
                "CONTAINER_CONNECTION",
                "PODMAN_HOST",
                "CONTAINERS_CONF",
                "CONTAINERS_CONF_OVERRIDE",
                "PODMAN_CONNECTIONS_CONF",
            ] {
                env_guard.remove(k);
            }
        };
        clear_daemon_vars();

        let (canary_port, canary_hits, stop_canary) = spawn_daemon_tcp_canary();
        let canon_tmp = tmp.path().canonicalize().expect("canonicalize tmp");
        let home_dir = canon_tmp.join("home");
        let ws_dir = canon_tmp.join("ws");
        let bin_dir = canon_tmp.join("bin");
        std::fs::create_dir_all(&home_dir).unwrap();
        std::fs::create_dir_all(&ws_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        env_guard.set("HOME", &home_dir);

        let invocations_log = canon_tmp.join("runtime_invocations.log");
        let _fake_docker = write_fake_runtime_binary(&bin_dir, "docker", &invocations_log);
        let fake_podman = write_fake_runtime_binary(&bin_dir, "podman", &invocations_log);
        let orig_path = std::env::var_os("PATH").unwrap_or_default();
        let joined_path = std::env::join_paths(
            std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&orig_path)),
        )
        .unwrap();
        env_guard.set("PATH", &joined_path);

        let remote_docker_cfg = canon_tmp.join("remote_docker_cfg");
        std::fs::create_dir_all(&remote_docker_cfg).unwrap();
        std::fs::write(
            remote_docker_cfg.join("config.json"),
            r#"{"currentContext":"remote"}"#,
        )
        .unwrap();

        let corrupt_docker_cfg = canon_tmp.join("corrupt_docker_cfg");
        std::fs::create_dir_all(&corrupt_docker_cfg).unwrap();
        std::fs::write(corrupt_docker_cfg.join("config.json"), "{corrupt-json").unwrap();

        let remote_containers_conf = canon_tmp.join("remote_containers.conf");
        std::fs::write(
            &remote_containers_conf,
            "[engine]\nactive_service = \"prod\"\n[engine.service_destinations.prod]\nuri = \"ssh://user@198.51.100.1:22/run/podman/podman.sock\"\n",
        )
        .unwrap();

        let remote_podman_conns = canon_tmp.join("podman-connections.json");
        std::fs::write(
            &remote_podman_conns,
            r#"{"Connection":{"Default":"remote","Connections":{"remote":{"URI":"ssh://user@198.51.100.1:22/run/podman/podman.sock"}}}}"#,
        )
        .unwrap();

        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let loopback_tcp = format!("tcp://127.0.0.1:{canary_port}");
        let loopback_http = format!("http://127.0.0.1:{canary_port}");
        let loopback_bare = format!("127.0.0.1:{canary_port}");
        let remote_cfg_str = remote_docker_cfg.to_string_lossy().into_owned();
        let corrupt_cfg_str = corrupt_docker_cfg.to_string_lossy().into_owned();
        let remote_cconf_str = remote_containers_conf.to_string_lossy().into_owned();
        let remote_pconns_str = remote_podman_conns.to_string_lossy().into_owned();

        let cases: &[(&str, &str)] = &[
            ("DOCKER_HOST", &loopback_tcp),
            ("DOCKER_HOST", "tcp://198.51.100.1:2375"),
            ("DOCKER_HOST", "ssh://remote"),
            ("DOCKER_HOST", &loopback_http),
            ("DOCKER_HOST", "fd://"),
            ("DOCKER_HOST", &loopback_bare),
            ("DOCKER_HOST", "unix://remote/var/run/docker.sock"),
            ("DOCKER_HOST", "unix://relative/docker.sock"),
            ("CONTAINER_HOST", "ssh://user@remote/run/podman/podman.sock"),
            ("PODMAN_HOST", &loopback_tcp),
            ("DOCKER_CONTEXT", "remote"),
            ("CONTAINER_CONNECTION", "remote"),
            ("DOCKER_MACHINE_NAME", "remote"),
            ("DOCKER_CONFIG", &remote_cfg_str),
            ("DOCKER_CONFIG", &corrupt_cfg_str),
            ("CONTAINERS_CONF", &remote_cconf_str),
            ("PODMAN_CONNECTIONS_CONF", &remote_pconns_str),
        ];

        for &(bad_key, bad_val) in cases {
            clear_daemon_vars();
            env_guard.set(bad_key, bad_val);

            // 1. `is_podman_rootless_sync` refuses BEFORE spawning `podman` (returns `false`, 0 invocations).
            assert!(
                !is_podman_rootless_sync(fake_podman.to_str().unwrap()),
                "is_podman_rootless_sync must fail closed for {bad_key}={bad_val}"
            );

            // 2. `resolve_container_runtime_with_probe` refuses BEFORE calling probe closure.
            let mut probe_calls = 0usize;
            let probe_err = resolve_container_runtime_with_probe(None, |_, _, _| {
                probe_calls += 1;
                true
            })
            .expect_err(&format!(
                "resolve_container_runtime_with_probe must fail closed for {bad_key}={bad_val}"
            ));
            assert_eq!(
                probe_calls, 0,
                "probe closure must never be called when {bad_key}={bad_val}"
            );
            assert!(
                format!("{probe_err:#}").contains("offline_egress_blocked"),
                "expected offline_egress_blocked for {bad_key}={bad_val}, got: {probe_err:#}"
            );

            // 3. `resolve_container_runtime_checked_with_env` & `detect_container_runtime` refuse BEFORE spawning.
            let checked_err = resolve_container_runtime_checked_with_env(None).expect_err(&format!(
                "resolve_container_runtime_checked_with_env must fail closed for {bad_key}={bad_val}"
            ));
            assert!(
                format!("{checked_err:#}").contains("offline_egress_blocked"),
                "expected offline_egress_blocked for {bad_key}={bad_val}, got: {checked_err:#}"
            );
            assert_eq!(
                detect_container_runtime(),
                None,
                "detect_container_runtime must return None for {bad_key}={bad_val}"
            );

            // 4. `build_sandbox_container_command` & sandboxed `ShellExec::execute` refuse BEFORE spawning.
            let build_err = build_sandbox_container_command(
                fake_podman.to_str().unwrap(),
                "alpine:latest",
                &ws_dir,
                "echo should-not-run",
                &HashMap::new(),
            )
            .expect_err(&format!(
                "build_sandbox_container_command must fail closed for {bad_key}={bad_val}"
            ));
            assert!(
                format!("{build_err:#}").contains("offline_egress_blocked"),
                "expected offline_egress_blocked for {bad_key}={bad_val}, got: {build_err:#}"
            );

            let exec_err = crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(&ws_dir),
                scope_test_container_sandbox_enabled(
                    true,
                    ShellExec.execute(serde_json::json!({
                        "command": "echo should-not-run",
                        "timeout_secs": 5
                    })),
                ),
            )
            .await
            .expect_err(&format!(
                "ShellExec sandbox mode must fail closed for {bad_key}={bad_val}"
            ));
            assert!(
                format!("{exec_err:#}").contains("offline_egress_blocked"),
                "expected offline_egress_blocked for {bad_key}={bad_val}, got: {exec_err:#}"
            );

            assert!(
                !invocations_log.exists(),
                "0 runtime binary invocations allowed for {bad_key}={bad_val}, but saw: {:?}",
                std::fs::read_to_string(&invocations_log).ok()
            );
            assert_eq!(
                canary_hits.load(Ordering::SeqCst),
                0,
                "0 TCP canary connections allowed for {bad_key}={bad_val}"
            );
        }

        // Also verify `env_override` BTreeMap alone triggers the same fail-closed pre-spawn refusal.
        clear_daemon_vars();
        let mut override_map = std::collections::BTreeMap::new();
        override_map.insert("DOCKER_HOST".to_string(), loopback_tcp.clone());
        let mut override_probes = 0usize;
        let override_err = resolve_container_runtime_with_probe(Some(&override_map), |_, _, _| {
            override_probes += 1;
            true
        })
        .expect_err("env_override DOCKER_HOST=tcp://127.0.0.1 must fail closed");
        assert_eq!(override_probes, 0);
        assert!(format!("{override_err:#}").contains("offline_egress_blocked"));
        assert!(!invocations_log.exists());
        assert_eq!(canary_hits.load(Ordering::SeqCst), 0);

        // Positive control: local Unix socket `unix:///var/run/docker.sock` + `DOCKER_CONTEXT=default`
        // succeeds under offline mode and enforces `--network none` + `--pull=never` on sandbox runs.
        clear_daemon_vars();
        env_guard.set("DOCKER_HOST", "unix:///var/run/docker.sock");
        env_guard.set("CONTAINER_HOST", "unix:///run/user/1000/podman/podman.sock");
        env_guard.set("DOCKER_CONTEXT", "default");
        assert!(is_podman_rootless_sync(fake_podman.to_str().unwrap()));
        let (rt_name, _rt_bin) = resolve_container_runtime_checked_with_env(None)
            .expect("local unix socket probe must not error")
            .expect("fake docker on PATH must resolve");
        assert_eq!(rt_name, "docker");
        let (sandbox_cmd, _mask) = build_sandbox_container_command(
            "docker",
            "alpine:latest",
            &ws_dir,
            "echo offline-local-ok",
            &HashMap::new(),
        )
        .expect("local unix socket sandbox command must build");
        let built_args: Vec<String> = sandbox_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            built_args.iter().any(|a| a == "--pull=never"),
            "offline sandbox run must enforce --pull=never: {built_args:?}"
        );
        assert_eq!(canary_hits.load(Ordering::SeqCst), 0);

        stop_canary.store(true, Ordering::SeqCst);
    }
}
