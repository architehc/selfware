//! Browser Automation Tools
//!
//! Tools for web automation using headless browsers.
//! Supports Chromium via chrome/chromium CLI or playwright if available.

use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;

use super::Tool;
use crate::config::is_local_endpoint;
use crate::safety::checker::validation::contains_outbound_credential_shape;
use crate::safety::process_env::SanitizedEnvExt;
use crate::tools::net_policy::{host_for_socket_resolution, GuardedProxy};

fn reject_browser_bound_credential_shapes(args: &Value, fields: &[&str]) -> Result<()> {
    for field in fields {
        if let Some(text) = args.get(*field).and_then(Value::as_str) {
            if contains_outbound_credential_shape(text) {
                anyhow::bail!("Refusing browser operation: credential-shaped value in {field}");
            }
        }
    }
    Ok(())
}

// ============================================================================
// Tracked browser processes
// ============================================================================

/// Run a headless browser (Chrome, or Node driving Playwright) as a tracked,
/// bounded process, with `Command::output` semantics. The browser leads its
/// own process group, so when the caller's timeout drops this future the
/// whole tree (renderer/GPU helpers included) is SIGKILLed instead of
/// outliving the call; while it runs it is recorded in the resource registry
/// and the entry is released once the process has been reaped.
async fn run_browser_process(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    use crate::resources::{NewResource, ResourceHandle, ResourceKind, ResourceRegistry};
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let mut group_guard = crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&child);
    if let Err(err) = group_guard.ensure_containment_or_kill() {
        let _ = child.kill().await;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
        return Err(err);
    }
    let registry = ResourceRegistry::global();
    let entry = pid.and_then(|pid| {
        match registry.register(NewResource::new(
            ResourceKind::Browser,
            ResourceHandle::Process {
                pid,
                pgid: cfg!(unix).then_some(pid),
                start_time: crate::resources::driver::process_start_time(pid),
                managed_id: None,
            },
            format!("headless browser ({program})"),
        )) {
            Ok(id) => Some(id),
            Err(err) => {
                tracing::warn!(error = %err, "Failed to persist headless browser resource");
                None
            }
        }
    });

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    struct BrowserDrainAbortGuard {
        stdout_task: Option<tokio::task::JoinHandle<crate::tools::process_guard::DrainStats>>,
        stderr_task: Option<tokio::task::JoinHandle<crate::tools::process_guard::DrainStats>>,
    }
    impl Drop for BrowserDrainAbortGuard {
        fn drop(&mut self) {
            if let Some(ref h) = self.stdout_task {
                h.abort();
            }
            if let Some(ref h) = self.stderr_task {
                h.abort();
            }
        }
    }
    let max_bytes = crate::tools::process_guard::MAX_GROUPED_OUTPUT_BYTES;
    let mut drain_guard = BrowserDrainAbortGuard {
        stdout_task: Some(tokio::spawn(async move {
            match stdout_pipe {
                Some(s) => crate::tools::process_guard::drain_capped_with_stats(s, max_bytes).await,
                None => (Vec::new(), 0, false),
            }
        })),
        stderr_task: Some(tokio::spawn(async move {
            match stderr_pipe {
                Some(s) => crate::tools::process_guard::drain_capped_with_stats(s, max_bytes).await,
                None => (Vec::new(), 0, false),
            }
        })),
    };

    let status_before_reap =
        match crate::tools::process_guard::wait_for_exit_without_reaping(&mut child).await {
            Ok(st) => st,
            Err(err) => {
                let _ = group_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
                let _ = child.kill().await;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                if let Some(ref id) = entry {
                    registry.release(id, "browser process wait failed");
                }
                return Err(err);
            }
        };

    // Keep `group_guard` ARMED across bounded post-exit stdout/stderr drains (`P1.3`).
    // Multi-process Chromium/Playwright trees (`Browser` + `chrome_crashpad_handler` +
    // `GPU` + `NetworkService` + `Renderer` helpers) close inherited Mach/Mojo pipes
    // asynchronously after the leader exits (`~100-200ms` idle, `>500ms` on loaded VMs);
    // `collect_drains_until` returns immediately on pipe EOF with zero idle delay while
    // still failing closed if any leaked daemon holds pipes past `BROWSER_DRAIN_GRACE`.
    const BROWSER_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
    const BROWSER_JOB_RUNDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
    let mut stdout_slot: Option<crate::tools::process_guard::DrainStats> = None;
    let mut stderr_slot: Option<crate::tools::process_guard::DrainStats> = None;
    {
        let stdout_task = drain_guard.stdout_task.as_mut().expect("stdout_task");
        let stderr_task = drain_guard.stderr_task.as_mut().expect("stderr_task");
        crate::tools::process_guard::collect_drains_until(
            tokio::time::Instant::now() + BROWSER_DRAIN_GRACE,
            (stdout_task, &mut stdout_slot),
            (stderr_task, &mut stderr_slot),
        )
        .await;
    }

    let pipes_held_open = stdout_slot.is_none() || stderr_slot.is_none();
    if pipes_held_open {
        let _ = group_guard.kill_and_wait_bounded(std::time::Duration::from_secs(2));
        let _ = child.kill().await;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
        drop(drain_guard);
        if let Some(ref id) = entry {
            registry.release(id, "browser process tree terminated");
        }
        return Err(std::io::Error::other(
            "headless browser left lingering descendant processes holding pipes open after exit; process tree terminated",
        ));
    }
    let _ = drain_guard.stdout_task.take();
    let _ = drain_guard.stderr_task.take();
    drop(drain_guard);

    let status = match status_before_reap {
        Some(st) => st,
        None => child.wait().await?,
    };

    if group_guard.has_active_job_processes_after_grace(BROWSER_JOB_RUNDOWN_GRACE) {
        let _ = group_guard.kill_and_wait_bounded(std::time::Duration::from_secs(2));
        group_guard.kill();
        if let Some(ref id) = entry {
            registry.release(id, "browser job tree terminated");
        }
        return Err(std::io::Error::other(
            "headless browser left lingering descendant processes or unverified job accounting in job object after exit; process tree terminated",
        ));
    }

    let (stdout, _, stdout_truncated) = stdout_slot.unwrap_or_default();
    let (stderr, _, stderr_truncated) = stderr_slot.unwrap_or_default();
    if stdout_truncated || stderr_truncated {
        let _ = group_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
        if let Some(ref id) = entry {
            registry.release(id, "browser process output cap exceeded");
        }
        return Err(std::io::Error::other(format!(
            "headless browser output exceeded {max_bytes}-byte limit"
        )));
    }

    group_guard.disarm();
    if let Some(ref id) = entry {
        // Reaped: the browser process tree is confirmed gone.
        registry.release(id, "browser process reaped");
    }
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

// ============================================================================
// Browser Detection
// ============================================================================

/// Detected browser for automation
#[derive(Debug, Clone)]
pub enum BrowserType {
    Chrome(String), // Path to chrome/chromium
    Playwright,     // Use playwright CLI
    Curl,           // Fallback to curl for simple fetches
    NativeHttp,     // Built-in Rust HTTP client (reqwest + rustls + PinnedDnsResolver)
}

#[derive(Debug, Clone)]
struct PinnedTarget {
    url: String,
    host: String,
    port: u16,
    ip: IpAddr,
    host_is_ip: bool,
    resolver_rule: String,
}

/// Fast pre-filter before spawning `--version` probes so non-existent candidates
/// do not burn blocking threads or process spawns under heavy test/CI concurrency.
fn executable_candidate_exists(bin: &str) -> bool {
    if bin.contains('/') || bin.contains('\\') {
        return Path::new(bin).is_file();
    }
    let Some(path_os) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_os).any(|dir| {
        let found = dir.join(bin).is_file();
        #[cfg(windows)]
        let found = found || (!bin.ends_with(".exe") && dir.join(format!("{bin}.exe")).is_file());
        found
    })
}

/// Detect available browser for automation
async fn detect_browser() -> Result<BrowserType> {
    if playwright_runtime_available().await {
        return Ok(BrowserType::Playwright);
    }

    async fn probe_version_ok(bin: String) -> bool {
        if !executable_candidate_exists(&bin) {
            return false;
        }
        tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&bin);
            cmd.sanitized_env().arg("--version");
            // Allow 20s for macOS/Linux Chromium dynamic framework cold start under
            // heavy parallel CPU/disk load so installed Chrome does not spuriously
            // time out and fall through to Curl/NativeHttp.
            crate::tools::process_guard::std_output_bounded_in_process_group(
                &mut cmd,
                std::time::Duration::from_secs(20),
                64 * 1024,
            )
            .map(|o| o.status.success())
            .unwrap_or(false)
        })
        .await
        .unwrap_or(false)
    }

    for env_key in [
        "SELFWARE_CHROME_EXECUTABLE_PATH",
        "SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH",
    ] {
        if let Ok(explicit_bin) = std::env::var(env_key) {
            if !explicit_bin.is_empty() && probe_version_ok(explicit_bin.clone()).await {
                return Ok(BrowserType::Chrome(explicit_bin));
            }
        }
    }

    // Try Chrome/Chromium/Edge first
    for &browser in chrome_candidates() {
        if probe_version_ok(browser.to_string()).await {
            return Ok(BrowserType::Chrome(browser.to_string()));
        }
    }

    // Fallback to curl when available
    if probe_version_ok("curl".to_string()).await {
        return Ok(BrowserType::Curl);
    }

    // Built-in native Rust HTTP fallback (always available on Windows/macOS/Linux)
    Ok(BrowserType::NativeHttp)
}

fn chrome_candidates() -> &'static [&'static str] {
    &[
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "chrome",
        "chrome.exe",
        "msedge",
        "msedge.exe",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ]
}

fn playwright_chromium_executable() -> Option<String> {
    for env_key in [
        "SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH",
        "SELFWARE_CHROME_EXECUTABLE_PATH",
    ] {
        if let Ok(path) = std::env::var(env_key) {
            if Path::new(&path).exists() {
                return Some(path);
            }
        }
    }

    chrome_candidates()
        .iter()
        .find(|candidate| Path::new(candidate).exists())
        .map(|candidate| (*candidate).to_string())
}

fn configure_playwright_command(cmd: &mut Command) {
    if let Ok(node_path) = std::env::var("SELFWARE_PLAYWRIGHT_NODE_PATH") {
        let mut paths = vec![std::path::PathBuf::from(&node_path)];
        if let Some(existing) = std::env::var_os("NODE_PATH").filter(|v| !v.is_empty()) {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("NODE_PATH", joined);
        } else {
            cmd.env("NODE_PATH", node_path);
        }
    }

    if let Some(executable) = playwright_chromium_executable() {
        cmd.env("SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH", executable);
    }
}

async fn playwright_runtime_available() -> bool {
    if !executable_candidate_exists("node") {
        return false;
    }
    let mut cmd = Command::new("node");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    configure_playwright_command(&mut cmd);
    cmd.args([
        "-e",
        "try { require('playwright'); console.log('playwright-ok'); } catch (_) { try { require('playwright-core'); console.log('playwright-core-ok'); } catch (err) { process.exit(1); } }",
    ]);

    crate::tools::process_guard::run_command_bounded(
        cmd,
        std::time::Duration::from_secs(5),
        64 * 1024,
    )
    .await
    .map(|out| out.success())
    .unwrap_or(false)
}

/// Chromium switches that keep every transport of a page behind the guarded
/// proxy. Shared by the Chrome CLI and the one-shot Playwright launches; the
/// page_control bridge (`scripts/playwright-bridge.js`) carries the same list.
const CHROMIUM_PROXY_ARGS: &[&str] = &[
    // Chromium bypasses loopback proxies by default; disable that implicit
    // exception so localhost subresources reach the guarded proxy too.
    "--proxy-bypass-list=<-loopback>",
    // QUIC uses UDP and would bypass an HTTP CONNECT proxy.
    "--disable-quic",
    // WebRTC ICE (STUN/TURN) also uses UDP sockets the proxy never sees. Under
    // the default IP-handling policy a page can have the host send datagrams
    // straight to private, link-local or loopback addresses; this policy only
    // allows WebRTC traffic that goes through the proxy.
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
];

fn playwright_launch_prelude(extra_args: &str, proxy_url: &str) -> String {
    let proxy_args = CHROMIUM_PROXY_ARGS
        .iter()
        .map(|arg| format!("'{}'", escape_js_string(arg)))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"
const fs = require('fs');
let pw;
try {{
    pw = require('playwright');
}} catch (_) {{
    pw = require('playwright-core');
}}
const executablePath = process.env.SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
const launchOptions = {{
    headless: true,
    args: [{}, ...{}],
    proxy: {{ server: '{}' }},
}};
if (executablePath && fs.existsSync(executablePath)) {{
    launchOptions.executablePath = executablePath;
}}
const browser = await pw.chromium.launch(launchOptions);
"#,
        proxy_args,
        extra_args,
        escape_js_string(proxy_url)
    )
}

fn configure_chromium_proxy(cmd: &mut Command, proxy: &GuardedProxy) {
    cmd.arg(format!("--proxy-server={}", proxy.url()))
        .args(CHROMIUM_PROXY_ARGS);
}

const HEADLESS_CHROMIUM_ISOLATION_ARGS: &[&str] = &[
    "--headless",
    "--disable-gpu",
    "--disable-dev-shm-usage",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-sync",
    "--disable-extensions",
    "--disable-component-update",
    "--disable-breakpad",
    "--disable-crash-reporter",
    "--metrics-recording-only",
    "--no-service-autorun",
    "--password-store=basic",
    "--use-mock-keychain",
];

/// Attach an isolated ephemeral `--user-data-dir` and headless Crashpad/background
/// suppression flags so one-shot Chromium CLI launches never touch or contend on the
/// operator's real profile (`SingletonLock` / `Crashpad` DB) across concurrent runs.
fn configure_isolated_headless_chrome_cli(
    cmd: &mut Command,
    timeout_secs: u64,
    no_sandbox: bool,
) -> Result<tempfile::TempDir> {
    let profile_dir = tempfile::Builder::new()
        .prefix("selfware-chrome-profile-")
        .tempdir()
        .context("Failed to create isolated headless Chrome profile dir")?;
    cmd.args(HEADLESS_CHROMIUM_ISOLATION_ARGS);
    cmd.arg(format!("--user-data-dir={}", profile_dir.path().display()));
    cmd.arg(format!("--timeout={}", timeout_secs.saturating_mul(1000)));
    if no_sandbox {
        cmd.arg("--no-sandbox");
    }
    Ok(profile_dir)
}

async fn guarded_proxy_for_target(target: &PinnedTarget) -> Result<GuardedProxy> {
    let parsed = url::Url::parse(&target.url).context("Invalid browser target URL")?;
    let allow_private = !crate::boot::offline_fallback::is_process_offline_mode()
        && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    GuardedProxy::start(allow_private, Some(&parsed)).await
}

fn should_stage_chrome_output_for_home(output_path: &Path, home_dir: Option<&Path>) -> bool {
    output_path.is_absolute() && home_dir.is_some_and(|home| !output_path.starts_with(home))
}

#[allow(dead_code)]
fn should_stage_chrome_output(output_path: &Path) -> bool {
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    should_stage_chrome_output_for_home(output_path, home_dir.as_deref())
}

fn chrome_staging_output_path(requested_output: &Path) -> Result<PathBuf> {
    let base_dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| {
            anyhow::anyhow!("Failed to determine a staging directory for Chrome output")
        })?;

    let file_name = requested_output
        .file_name()
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("browser-output"));

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    Ok(base_dir
        .join(".selfware")
        .join("browser-output")
        .join(format!(
            "{}-{}-{}",
            std::process::id(),
            unique,
            uuid::Uuid::new_v4().simple()
        ))
        .join(file_name))
}

/// Stage every browser artifact write (Chrome CLI and Playwright alike) into an
/// isolated private staging file so external browser processes never open
/// `output_path` directly (`T-2`), then commit via `write_bytes_atomic_checked`.
async fn prepare_chrome_output_path(output_path: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let requested_output = PathBuf::from(output_path);
    let staged_output = chrome_staging_output_path(&requested_output)?;
    if let Some(parent) = staged_output.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create Chrome staging dir {}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }

    Ok((staged_output.clone(), Some(staged_output)))
}

fn validate_browser_output_path(output_path: &str, tool_name: &str) -> Result<()> {
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path_for_write(output_path, &safety)
        .with_context(|| format!("{tool_name} output_path validation failed"))
}

async fn finalize_chrome_output_path(
    requested_output: &str,
    staged_output: Option<&Path>,
) -> Result<(bool, Option<u64>)> {
    let requested_output_buf = PathBuf::from(requested_output);
    let safety = crate::tools::file::resolve_safety_config(None);

    if let Some(staged_output) = staged_output {
        let staged_dir = staged_output.parent().map(Path::to_path_buf);
        let commit_res: Result<()> = async {
            let staged_meta = match tokio::fs::symlink_metadata(staged_output).await {
                Ok(meta) => meta,
                Err(_) => {
                    return Err(anyhow::anyhow!("Browser capture produced no output file"));
                }
            };
            if staged_meta.file_type().is_symlink() || !staged_meta.is_file() {
                anyhow::bail!(
                    "Browser capture staged output is not a regular file: {}",
                    staged_output.display()
                );
            }
            if staged_meta.len() == 0 {
                return Err(anyhow::anyhow!("Browser capture produced no output file"));
            }

            let staged_owned = staged_output.to_path_buf();
            let staged_bytes = crate::tools::workspace_root::spawn_blocking(move || {
                crate::tools::file::read_regular_single_link_bytes_capped(
                    &staged_owned,
                    crate::tools::file::MAX_READ_SIZE,
                )
            })
            .await??;
            if staged_bytes.is_empty() {
                return Err(anyhow::anyhow!("Browser capture produced no output file"));
            }

            crate::tools::file::write_bytes_atomic_checked(
                &requested_output_buf,
                &staged_bytes,
                &safety,
            )
            .await
            .with_context(|| {
                format!(
                    "Failed to atomically commit staged browser output from {} to {}",
                    staged_output.display(),
                    requested_output_buf.display()
                )
            })?;
            Ok(())
        }
        .await;

        let _ = tokio::fs::remove_file(staged_output).await;
        if let Some(dir) = staged_dir {
            let _ = tokio::fs::remove_dir(&dir).await;
        }
        commit_res?;
    }

    let meta = tokio::fs::symlink_metadata(&requested_output_buf)
        .await
        .ok();
    let file_exists = meta.is_some();
    let file_size = meta.map(|m| m.len());

    Ok((file_exists, file_size))
}

/// Verify that a captured screenshot file on disk is a non-empty, single-link,
/// non-symlink regular file with valid image magic bytes.
pub(crate) fn verify_captured_screenshot_file(output_path: &Path) -> Result<u64> {
    use std::io::Read;
    let file =
        crate::tools::file::open_regular_single_link_nofollow(output_path).with_context(|| {
            format!(
                "Screenshot output file missing or unsafe: {}",
                output_path.display()
            )
        })?;
    let size = file
        .metadata()
        .with_context(|| {
            format!(
                "Failed to inspect screenshot output file: {}",
                output_path.display()
            )
        })?
        .len();
    if size == 0 {
        anyhow::bail!(
            "Screenshot capture produced an empty 0-byte file: {}",
            output_path.display()
        );
    }
    let mut header = [0u8; 16];
    let n = (&file).read(&mut header).with_context(|| {
        format!(
            "Failed to read screenshot header: {}",
            output_path.display()
        )
    })?;
    crate::tools::vision::validate_image_magic(&header[..n], &output_path.to_string_lossy())?;
    Ok(size)
}

/// Verify that a captured PDF file on disk is a non-empty, single-link,
/// non-symlink regular file with a `%PDF-` header.
pub(crate) fn verify_captured_pdf_file(output_path: &Path) -> Result<u64> {
    use std::io::Read;
    let file =
        crate::tools::file::open_regular_single_link_nofollow(output_path).with_context(|| {
            format!(
                "PDF output file missing or unsafe: {}",
                output_path.display()
            )
        })?;
    let size = file
        .metadata()
        .with_context(|| {
            format!(
                "Failed to inspect PDF output file: {}",
                output_path.display()
            )
        })?
        .len();
    if size == 0 {
        anyhow::bail!(
            "PDF capture produced an empty 0-byte file: {}",
            output_path.display()
        );
    }
    let mut header = [0u8; 5];
    let n = (&file)
        .read(&mut header)
        .with_context(|| format!("Failed to read PDF header: {}", output_path.display()))?;
    if n < 5 || &header[..5] != b"%PDF-" {
        anyhow::bail!(
            "Captured PDF output does not have valid %PDF- magic bytes: {}",
            output_path.display()
        );
    }
    Ok(size)
}

pub(crate) struct RawFetchResult {
    pub success: bool,
    pub status: Option<u16>,
    pub http_error: bool,
    pub browser: &'static str,
    pub url: String,
    pub resolved_ip: String,
    pub html: String,
    pub html_total_bytes: u64,
    pub html_download_truncated: bool,
    pub stderr: String,
    pub stderr_total_bytes: u64,
    pub stderr_stream_truncated: bool,
    pub note: Option<&'static str>,
}

/// Extract the final origin HTTP status code from a `curl -D` header dump,
/// skipping `HTTP/1.x 200 Connection established` proxy tunnel banners.
pub(crate) fn parse_curl_final_http_status(raw_headers: &str) -> Option<u16> {
    let mut last_status = None;
    for line in raw_headers.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("HTTP/") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(_ver) = parts.next() else {
            continue;
        };
        let Some(code_str) = parts.next() else {
            continue;
        };
        let Ok(code) = code_str.parse::<u16>() else {
            continue;
        };
        let reason = parts.collect::<Vec<_>>().join(" ");
        if code == 200 && reason.eq_ignore_ascii_case("connection established") {
            continue;
        }
        if (100..600).contains(&code) {
            last_status = Some(code);
        }
    }
    last_status
}

/// Lightweight local forwarder placed in front of [`GuardedProxy`] for headless
/// Chrome `--dump-dom` fetches so plaintext HTTP navigations record the main
/// document's exact HTTP status code without opening a second upstream connection
/// or misclassifying `/favicon.ico` 404s.
struct ChromeStatusObserverProxy {
    address: std::net::SocketAddr,
    observed_status: std::sync::Arc<std::sync::Mutex<Option<u16>>>,
    shutdown: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl ChromeStatusObserverProxy {
    async fn start(upstream_proxy: &GuardedProxy, target_url: &str) -> Result<Self> {
        let upstream_parsed =
            url::Url::parse(&upstream_proxy.url()).context("Invalid GuardedProxy URL")?;
        let upstream_host = upstream_parsed
            .host_str()
            .context("GuardedProxy URL missing host")?;
        let upstream_port = upstream_parsed
            .port_or_known_default()
            .context("GuardedProxy URL missing port")?;
        let upstream_addr: std::net::SocketAddr = format!("{upstream_host}:{upstream_port}")
            .parse()
            .context("Invalid GuardedProxy socket address")?;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .context("Failed to bind Chrome status observer proxy")?;
        let address = listener.local_addr()?;
        let tracked_url =
            std::sync::Arc::new(std::sync::Mutex::new(url::Url::parse(target_url).ok()));
        let observed_status = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (shutdown, mut shutdown_rx) = tokio::sync::watch::channel(false);

        let tracked_for_task = std::sync::Arc::clone(&tracked_url);
        let status_for_task = std::sync::Arc::clone(&observed_status);
        let task = tokio::spawn(async move {
            loop {
                let accept = tokio::select! {
                    _ = shutdown_rx.changed() => break,
                    accept = listener.accept() => accept,
                };
                let Ok((downstream, _)) = accept else {
                    break;
                };
                let tracked_conn = std::sync::Arc::clone(&tracked_for_task);
                let status_conn = std::sync::Arc::clone(&status_for_task);
                let mut conn_shutdown = shutdown_rx.clone();
                tokio::spawn(async move {
                    if *conn_shutdown.borrow() {
                        return;
                    }
                    tokio::select! {
                        _ = conn_shutdown.changed() => {}
                        _ = observe_chrome_proxy_conn(downstream, upstream_addr, tracked_conn, status_conn) => {}
                    }
                });
            }
        });

        Ok(Self {
            address,
            observed_status,
            shutdown,
            task,
        })
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn status(&self) -> Option<u16> {
        *self
            .observed_status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }
}

impl Drop for ChromeStatusObserverProxy {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.task.abort();
    }
}

fn urls_match_navigation(a: &url::Url, b: &url::Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str()
            .zip(b.host_str())
            .is_some_and(|(ha, hb)| ha.eq_ignore_ascii_case(hb))
        && a.port_or_known_default() == b.port_or_known_default()
        && a.path() == b.path()
        && a.query() == b.query()
}

async fn observe_chrome_proxy_conn(
    mut downstream: tokio::net::TcpStream,
    upstream_addr: std::net::SocketAddr,
    tracked_url: std::sync::Arc<std::sync::Mutex<Option<url::Url>>>,
    observed_status: std::sync::Arc<std::sync::Mutex<Option<u16>>>,
) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut req_buf = Vec::with_capacity(4096);
    let header_end = loop {
        if req_buf.len() >= 64 * 1024 {
            anyhow::bail!("observer proxy request headers too large");
        }
        let mut chunk = [0u8; 4096];
        let n = downstream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        req_buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let headers_str = std::str::from_utf8(&req_buf[..header_end]).unwrap_or("");
    let first_line = headers_str.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("");

    let mut upstream = tokio::net::TcpStream::connect(upstream_addr).await?;
    if method.eq_ignore_ascii_case("CONNECT") {
        upstream.write_all(&req_buf).await?;
        let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
        return Ok(());
    }

    let is_tracked = url::Url::parse(raw_target).ok().is_some_and(|req_u| {
        tracked_url
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|tracked| urls_match_navigation(&req_u, tracked))
    });

    let mut rewritten = Vec::with_capacity(req_buf.len() + 32);
    for (idx, line) in headers_str.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        if idx > 0 {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("connection:") || lower.starts_with("proxy-connection:") {
                continue;
            }
        }
        rewritten.extend_from_slice(line.as_bytes());
        rewritten.extend_from_slice(b"\r\n");
    }
    rewritten.extend_from_slice(b"Connection: close\r\n\r\n");
    rewritten.extend_from_slice(&req_buf[header_end..]);
    upstream.write_all(&rewritten).await?;

    let mut resp_head = Vec::with_capacity(4096);
    loop {
        if resp_head.len() >= 64 * 1024 {
            break;
        }
        let mut chunk = [0u8; 4096];
        let n = upstream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        downstream.write_all(&chunk[..n]).await?;
        resp_head.extend_from_slice(&chunk[..n]);
        if resp_head.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }

    if is_tracked {
        let head_end = resp_head
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|p| p + 4)
            .unwrap_or(resp_head.len());
        let head_text = String::from_utf8_lossy(&resp_head[..head_end]);
        if let Some(status_line) = head_text.lines().next() {
            if let Some(code) = status_line
                .strip_prefix("HTTP/")
                .and_then(|r| r.split_whitespace().nth(1))
                .and_then(|c| c.parse::<u16>().ok())
            {
                *observed_status.lock().unwrap_or_else(|p| p.into_inner()) = Some(code);
                if (300..400).contains(&code) {
                    if let Some(loc) = head_text.lines().skip(1).find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("location")
                            .then_some(v.trim())
                    }) {
                        let mut guard = tracked_url.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(base) = guard.as_ref() {
                            if let Ok(next_url) = base.join(loc) {
                                *guard = Some(next_url);
                            }
                        }
                    }
                }
            }
        }
    }

    let _ = tokio::io::copy(&mut upstream, &mut downstream).await;
    Ok(())
}

impl BrowserFetch {
    pub(crate) async fn fetch_raw(&self, args: &Value) -> Result<RawFetchResult> {
        // Enforce the outbound-content policy at request construction as
        // well as in SafetyChecker so direct Tool invocations cannot bypass
        // it. The user agent is an HTTP header; wait_for is forwarded into
        // the remote page's browser process.
        reject_browser_bound_credential_shapes(args, &["url", "user_agent", "wait_for"])?;
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("url is required"))?;
        crate::tools::enforce_offline_loopback_url(url, "browser_fetch")?;

        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(30);
        let user_agent = args.get("user_agent").and_then(|v| v.as_str());
        let javascript = args.get("javascript").and_then(|v| v.as_bool());
        let wait_for = args
            .get("wait_for")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let pinned_target = resolve_and_pin_target(url)?;
        let proxy = guarded_proxy_for_target(&pinned_target).await?;

        let browser = detect_browser().await?;

        match browser {
            BrowserType::Chrome(chrome_path) => {
                if wait_for.is_some() {
                    anyhow::bail!(
                        "browser_fetch `wait_for` selector requires the Playwright backend (headless Chrome `--dump-dom` CLI cannot wait on CSS selectors)"
                    );
                }
                if javascript == Some(false) {
                    // Headless Chrome CLI executes scripts unconditionally under `--dump-dom`;
                    // fetch via the DNS-pinned native HTTP client so `javascript: false` is honored honestly (`T-4`).
                    let mut raw =
                        fetch_with_native_http(&pinned_target, timeout_secs, user_agent).await?;
                    raw.note = Some(
                        "JavaScript disabled (`javascript: false` fetched via native HTTP without script execution)",
                    );
                    return Ok(raw);
                }
                fetch_with_chrome(
                    &chrome_path,
                    &pinned_target,
                    timeout_secs,
                    user_agent,
                    &proxy,
                )
                .await
            }
            BrowserType::Playwright => {
                fetch_with_playwright(
                    &pinned_target,
                    timeout_secs,
                    user_agent,
                    javascript,
                    wait_for,
                    &proxy,
                )
                .await
            }
            BrowserType::Curl => {
                if wait_for.is_some() {
                    anyhow::bail!(
                        "browser_fetch `wait_for` selector requires the Playwright backend (curl fallback cannot wait on CSS selectors)"
                    );
                }
                if javascript == Some(true) {
                    anyhow::bail!(
                        "browser_fetch `javascript: true` requested, but no JavaScript-capable browser backend (Playwright/Chrome) is available"
                    );
                }
                fetch_with_curl(&pinned_target, timeout_secs, user_agent, &proxy).await
            }
            BrowserType::NativeHttp => {
                if wait_for.is_some() {
                    anyhow::bail!(
                        "browser_fetch `wait_for` selector requires the Playwright backend (native HTTP fallback cannot wait on CSS selectors)"
                    );
                }
                if javascript == Some(true) {
                    anyhow::bail!(
                        "browser_fetch `javascript: true` requested, but no JavaScript-capable browser backend (Playwright/Chrome) is available"
                    );
                }
                fetch_with_native_http(&pinned_target, timeout_secs, user_agent).await
            }
        }
    }
}

fn format_browser_fetch_json(raw: RawFetchResult) -> Value {
    let text_content = extract_text_from_html(&raw.html);
    let html_meta = crate::tools::truncate_output_meta(
        &raw.html,
        10_000,
        raw.html_total_bytes,
        raw.html_download_truncated,
    );
    let text_meta = crate::tools::truncate_output_meta(
        &text_content,
        5_000,
        text_content.len() as u64,
        raw.html_download_truncated,
    );
    let stderr_meta = crate::tools::truncate_output_meta(
        &raw.stderr,
        8_192,
        raw.stderr_total_bytes,
        raw.stderr_stream_truncated,
    );
    let truncated = html_meta.truncated || text_meta.truncated || stderr_meta.truncated;
    let http_error = raw.http_error || raw.status.is_some_and(|s| s >= 400);
    let success = raw.success && !http_error;
    let mut out = json!({
        "success": success,
        "http_error": http_error,
        "status": raw.status,
        "browser": raw.browser,
        "url": raw.url,
        "resolved_ip": raw.resolved_ip,
        "html": html_meta.text,
        "text": text_meta.text,
        "html_length": html_meta.total_bytes,
        "text_length": text_meta.total_bytes,
        "truncated": truncated,
        "html_truncated": html_meta.truncated,
        "text_truncated": text_meta.truncated,
        "stderr_truncated": stderr_meta.truncated,
        "html_total_bytes": html_meta.total_bytes,
        "html_omitted_bytes": html_meta.omitted_bytes,
        "text_total_bytes": text_meta.total_bytes,
        "text_omitted_bytes": text_meta.omitted_bytes,
        "stderr_total_bytes": stderr_meta.total_bytes,
        "stderr_omitted_bytes": stderr_meta.omitted_bytes,
        "stderr": if raw.stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
    });
    if let Some(note) = raw.note {
        out["note"] = Value::String(note.to_string());
    }
    out
}

/// Fetch a web page and return its content
pub struct BrowserFetch;

#[async_trait]
impl Tool for BrowserFetch {
    fn name(&self) -> &str {
        "browser_fetch"
    }

    fn description(&self) -> &str {
        "Fetch a web page and return its HTML and extracted text content (uses headless Chrome/Edge/Playwright, curl, or built-in native HTTP client). \
         To search the web without a known URL, pass `https://html.duckduckgo.com/html/?q=<url_encoded_query>`. \
         Localhost/loopback URLs are allowed by default; set SELFWARE_ALLOW_PRIVATE_NETWORK=1 for private LAN hosts."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL to fetch"
                },
                "wait_for": {
                    "type": "string",
                    "description": "CSS selector to wait for before returning (Playwright backend only; fails closed on backends that cannot wait on selectors)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                },
                "javascript": {
                    "type": "boolean",
                    "description": "Enable JavaScript rendering (default: true when a browser backend is available; false disables page script execution)"
                },
                "user_agent": {
                    "type": "string",
                    "description": "Custom user agent string"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let raw = self.fetch_raw(&args).await?;
        Ok(format_browser_fetch_json(raw))
    }
}

async fn fetch_with_chrome(
    chrome_path: &str,
    target: &PinnedTarget,
    timeout_secs: u64,
    user_agent: Option<&str>,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
    let no_sandbox = std::env::var("SELFWARE_BROWSER_NO_SANDBOX").unwrap_or_default() == "1";
    let mut cmd = Command::new(chrome_path);
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    let _profile_dir = configure_isolated_headless_chrome_cli(&mut cmd, timeout_secs, no_sandbox)?;
    let observer_proxy = ChromeStatusObserverProxy::start(proxy, &target.url).await?;
    cmd.arg(format!("--proxy-server={}", observer_proxy.url()))
        .args(CHROMIUM_PROXY_ARGS);

    if let Some(ua) = user_agent {
        cmd.arg(format!("--user-agent={}", ua));
    }
    if !target.host_is_ip {
        cmd.arg(format!("--host-resolver-rules={}", target.resolver_rule));
    }

    // Use dump-dom to get rendered HTML
    cmd.arg("--dump-dom");
    cmd.arg(&target.url);

    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs + 10),
        run_browser_process(&mut cmd),
    )
    .await
    .context("Browser fetch timed out")?
    .context("Failed to run Chrome")?;

    let html = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    let html_total_bytes = html.len() as u64;
    let stderr_total_bytes = stderr.len() as u64;
    let status = observer_proxy.status();
    let http_error = status.is_some_and(|code| code >= 400);
    let chrome_net_error = html.contains("chrome-error://chromewebdata/");

    Ok(RawFetchResult {
        success: output.status.success() && !http_error && !chrome_net_error,
        status,
        http_error,
        browser: "chrome",
        url: target.url.clone(),
        resolved_ip: target.ip.to_string(),
        html,
        html_total_bytes,
        html_download_truncated: false,
        stderr,
        stderr_total_bytes,
        stderr_stream_truncated: false,
        note: None,
    })
}

/// Escape a string for safe embedding in a JavaScript single-quoted string literal.
fn escape_js_string(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            '\'' => escaped.push_str("\\'"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\0' => escaped.push_str("\\0"),
            '\u{2028}' => escaped.push_str("\\u2028"),
            '\u{2029}' => escaped.push_str("\\u2029"),
            '`' => escaped.push_str("\\`"),
            '$' => escaped.push_str("\\$"),
            other => escaped.push(other),
        }
    }
    escaped
}

async fn fetch_with_playwright(
    target: &PinnedTarget,
    timeout_secs: u64,
    user_agent: Option<&str>,
    javascript: Option<bool>,
    wait_for: Option<&str>,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
    let safe_url = escape_js_string(&target.url);
    let mut ctx_opts: Vec<String> = Vec::new();
    if let Some(ua) = user_agent {
        ctx_opts.push(format!("userAgent: '{}'", escape_js_string(ua)));
    }
    if javascript == Some(false) {
        ctx_opts.push("javaScriptEnabled: false".to_string());
    }
    let ctx_opts_js = ctx_opts.join(", ");
    let wait_for_js = match wait_for {
        Some(sel) => format!(
            "await page.waitForSelector('{}', {{ timeout: {} }});",
            escape_js_string(sel),
            timeout_secs * 1000
        ),
        None => String::new(),
    };
    let launch_args = if target.host_is_ip {
        "[]".to_string()
    } else {
        format!(
            "['--host-resolver-rules={}']",
            escape_js_string(&target.resolver_rule)
        )
    };
    let status_dir = tempfile::Builder::new()
        .prefix("sw_pw_status_")
        .tempdir()
        .context("Failed to create Playwright status temp dir")?;
    let status_file = status_dir.path().join("status.txt");
    let safe_status_file = escape_js_string(&status_file.to_string_lossy());
    let launch_prelude = playwright_launch_prelude(&launch_args, &proxy.url());
    let script = format!(
        r#"
(async () => {{
    {}
    const context = await browser.newContext({{
        {}
    }});
    const page = await context.newPage();
    const response = await page.goto('{}', {{ timeout: {} }});
    if (response) {{
        fs.writeFileSync('{}', String(response.status()), 'utf8');
    }}
    {}
    const html = await page.content();
    console.log(html);
    await browser.close();
}})();
"#,
        launch_prelude,
        ctx_opts_js,
        safe_url,
        timeout_secs * 1000,
        safe_status_file,
        wait_for_js
    );

    let mut cmd = Command::new("node");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    configure_playwright_command(&mut cmd);
    cmd.arg("-e");
    cmd.arg(&script);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs + 10),
        run_browser_process(&mut cmd),
    )
    .await
    .context("Playwright fetch timed out")?
    .context("Failed to run Playwright")?;

    let html = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let html_total_bytes = html.len() as u64;
    let stderr_total_bytes = stderr.len() as u64;
    let status = std::fs::read_to_string(&status_file)
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|&code| code > 0);
    let http_error = status.is_some_and(|code| code >= 400);
    let status_ok = status.is_some_and(|code| (200..400).contains(&code));

    Ok(RawFetchResult {
        success: output.status.success() && status_ok && !http_error,
        status,
        http_error,
        browser: "playwright",
        url: target.url.clone(),
        resolved_ip: target.ip.to_string(),
        html,
        html_total_bytes,
        html_download_truncated: false,
        stderr,
        stderr_total_bytes,
        stderr_stream_truncated: false,
        note: if javascript == Some(false) {
            Some("JavaScript disabled (Playwright javaScriptEnabled=false)")
        } else {
            None
        },
    })
}

async fn fetch_with_curl(
    target: &PinnedTarget,
    timeout_secs: u64,
    user_agent: Option<&str>,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
    let header_dir = tempfile::Builder::new()
        .prefix("sw_curl_hdr_")
        .tempdir()
        .context("Failed to create curl header dump temp dir")?;
    let header_file = header_dir.path().join("headers.txt");

    let mut cmd = Command::new("curl");
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    let timeout_arg = timeout_secs.to_string();
    let proxy_url = proxy.url();
    cmd.args([
        "-s",
        "-L",
        "--max-redirs",
        "5",
        "--proto",
        "=https,http",
        "--max-time",
        &timeout_arg,
        "--proxy",
        &proxy_url,
        "--noproxy",
        "",
    ]);
    cmd.arg("-D").arg(&header_file);
    if !target.host_is_ip {
        cmd.args([
            "--resolve",
            &format!("{}:{}:{}", target.host, target.port, target.ip),
        ]);
    }

    if let Some(ua) = user_agent {
        cmd.args(["-A", ua]);
    } else {
        cmd.args(["-A", "Mozilla/5.0 (compatible; Selfware/1.0)"]);
    }

    cmd.arg(&target.url);

    let output = match crate::tools::process_guard::run_command_bounded(
        cmd,
        std::time::Duration::from_secs(timeout_secs.saturating_add(5)),
        2 * 1024 * 1024,
    )
    .await
    {
        Ok(out) if out.status.success() => out,
        _ => {
            // On Windows, C:\Windows\System32\curl.exe uses Schannel TLS which
            // fails when tunneling HTTPS through the local HTTP GuardedProxy
            // with --resolve. Fall back to the built-in rustls + PinnedDnsResolver
            // HTTP client so browser_fetch works reliably out of the box.
            return fetch_with_native_http(target, timeout_secs, user_agent).await;
        }
    };

    let raw_headers = std::fs::read_to_string(&header_file).unwrap_or_default();
    let status = parse_curl_final_http_status(&raw_headers);
    let http_error = status.is_some_and(|code| code >= 400);
    let status_ok = status.is_some_and(|code| (200..400).contains(&code));
    let html = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    Ok(RawFetchResult {
        success: output.status.success() && status_ok && !http_error,
        status,
        http_error,
        browser: "curl",
        url: target.url.clone(),
        resolved_ip: target.ip.to_string(),
        html,
        html_total_bytes: output.stdout_total_bytes,
        html_download_truncated: output.stdout_truncated,
        stderr,
        stderr_total_bytes: output.stderr_total_bytes,
        stderr_stream_truncated: output.stderr_truncated,
        note: Some("JavaScript not rendered (curl fallback)"),
    })
}

async fn fetch_with_native_http(
    target: &PinnedTarget,
    timeout_secs: u64,
    user_agent: Option<&str>,
) -> Result<RawFetchResult> {
    crate::tools::enforce_offline_loopback_url(&target.url, "browser_fetch")?;
    let parsed_url = reqwest::Url::parse(&target.url).context("Invalid URL")?;
    let allow_private = !crate::boot::offline_fallback::is_process_offline_mode()
        && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    let policy = crate::tools::net_policy::validate_url_target(&parsed_url, allow_private)?;
    let ua = user_agent.unwrap_or("Mozilla/5.0 (compatible; Selfware/1.0)");

    let mut builder = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs.min(300)))
        .user_agent(ua)
        .dns_resolver(std::sync::Arc::new(
            crate::safety::PinnedDnsResolver::with_localhost(
                policy.allow_private,
                policy.allow_localhost,
            ),
        ));
    if crate::boot::offline_fallback::is_process_offline_mode() {
        builder = builder.no_proxy();
    }
    if !target.host_is_ip {
        builder = builder.resolve(
            &target.host,
            std::net::SocketAddr::new(target.ip, target.port),
        );
    }

    let client = builder
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 {
                return attempt.error("Too many redirects");
            }
            if let Err(err) =
                crate::tools::enforce_offline_loopback_url(attempt.url().as_str(), "browser_fetch")
            {
                return attempt.error(err);
            }
            if let Err(err) =
                crate::tools::net_policy::validate_redirect_target(attempt.url(), &policy)
            {
                return attempt.error(err);
            }
            attempt.follow()
        }))
        .build()
        .context("Failed to build native HTTP client for browser_fetch")?;

    let mut response = client
        .get(&target.url)
        .send()
        .await
        .context("Failed to fetch URL via native HTTP client")?;
    let status_code = response.status().as_u16();
    let http_error = status_code >= 400;
    let status_ok = (200..400).contains(&status_code);

    const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
    let advertised_len = response.content_length().unwrap_or(0);
    let mut buf = Vec::new();
    let mut observed_bytes: u64 = 0;
    let mut html_download_truncated = false;
    while let Some(chunk) = response
        .chunk()
        .await
        .context("Failed reading HTTP response body")?
    {
        observed_bytes = observed_bytes.saturating_add(chunk.len() as u64);
        if buf.len() + chunk.len() > MAX_HTML_BYTES {
            buf.extend_from_slice(&chunk[..MAX_HTML_BYTES - buf.len()]);
            html_download_truncated = true;
            break;
        }
        buf.extend_from_slice(&chunk);
    }

    let html = String::from_utf8_lossy(&buf).into_owned();
    let html_total_bytes = observed_bytes.max(advertised_len).max(html.len() as u64);

    Ok(RawFetchResult {
        success: status_ok && !http_error,
        status: Some(status_code),
        http_error,
        browser: "native_http",
        url: target.url.clone(),
        resolved_ip: target.ip.to_string(),
        html,
        html_total_bytes,
        html_download_truncated,
        stderr: String::new(),
        stderr_total_bytes: 0,
        stderr_stream_truncated: false,
        note: Some("JavaScript not rendered (native HTTP fallback)"),
    })
}

// ============================================================================
// Browser Screenshot
// ============================================================================

/// Take a screenshot of a web page
pub struct BrowserScreenshot;

#[async_trait]
impl Tool for BrowserScreenshot {
    fn name(&self) -> &str {
        "browser_screenshot"
    }

    fn description(&self) -> &str {
        "Take a screenshot of a web page (requires Chrome/Chromium)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL to screenshot"
                },
                "output_path": {
                    "type": "string",
                    "description": "Path to save screenshot (default: .selfware/browser-output/screenshot.png)"
                },
                "width": {
                    "type": "integer",
                    "description": "Viewport width (default: 1920)"
                },
                "height": {
                    "type": "integer",
                    "description": "Viewport height (default: 1080)"
                },
                "full_page": {
                    "type": "boolean",
                    "description": "Capture full page (default: false)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_browser_bound_credential_shapes(&args, &["url"])?;
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("url is required"))?;
        crate::tools::enforce_offline_loopback_url(url, self.name())?;
        let pinned_target = resolve_and_pin_target(url)?;
        let proxy = guarded_proxy_for_target(&pinned_target).await?;

        // A relative output path resolves against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["output_path"]);
        let default_output = default_output_path("screenshot.png");
        let output_path = args
            .get("output_path")
            .and_then(|v| v.as_str())
            .unwrap_or(&default_output);
        validate_browser_output_path(output_path, self.name())?;
        let (chrome_output_path, staged_output_path) =
            prepare_chrome_output_path(output_path).await?;

        let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(1920);
        let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(1080);
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(30);

        let browser = detect_browser().await?;

        match browser {
            BrowserType::Chrome(chrome_path) => {
                let no_sandbox =
                    std::env::var("SELFWARE_BROWSER_NO_SANDBOX").unwrap_or_default() == "1";
                let mut cmd = Command::new(&chrome_path);
                crate::safety::process_env::sanitize_command_env(&mut cmd);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
                let _profile_dir =
                    configure_isolated_headless_chrome_cli(&mut cmd, timeout_secs, no_sandbox)?;
                cmd.args([
                    &format!("--window-size={},{}", width, height),
                    &format!("--screenshot={}", chrome_output_path.display()),
                ]);
                configure_chromium_proxy(&mut cmd, &proxy);
                if !pinned_target.host_is_ip {
                    cmd.arg(format!(
                        "--host-resolver-rules={}",
                        pinned_target.resolver_rule
                    ));
                }
                cmd.arg(&pinned_target.url);

                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());

                let output = tokio::time::timeout(
                    std::time::Duration::from_secs(timeout_secs + 10),
                    run_browser_process(&mut cmd),
                )
                .await
                .context("Screenshot timed out")?
                .context("Failed to take screenshot")?;

                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let stderr_meta =
                    crate::tools::truncate_output_meta(&stderr, 8_192, stderr.len() as u64, false);

                let (file_exists, raw_file_size) =
                    finalize_chrome_output_path(output_path, staged_output_path.as_deref()).await?;
                let verify_path = PathBuf::from(output_path);
                let verified = crate::tools::workspace_root::spawn_blocking(move || {
                    verify_captured_screenshot_file(&verify_path)
                })
                .await?;
                let (captured_ok, file_size, verify_error) = match verified {
                    Ok(sz) => (true, Some(sz), None),
                    Err(e) => (false, raw_file_size, Some(e.to_string())),
                };

                let mut resp = json!({
                    "success": output.status.success() && captured_ok,
                    "browser": "chrome",
                    "url": pinned_target.url,
                    "resolved_ip": pinned_target.ip.to_string(),
                    "output_path": output_path,
                    "file_exists": file_exists,
                    "file_size": file_size,
                    "dimensions": format!("{}x{}", width, height),
                    "truncated": stderr_meta.truncated,
                    "stderr_truncated": stderr_meta.truncated,
                    "stderr_total_bytes": stderr_meta.total_bytes,
                    "stderr_omitted_bytes": stderr_meta.omitted_bytes,
                    "stderr": if stderr.is_empty() { None } else { Some(stderr_meta.text) }
                });
                if let Some(err_msg) = verify_error {
                    resp["error"] = json!(err_msg);
                }
                Ok(resp)
            }
            BrowserType::Playwright => {
                let safe_url = escape_js_string(&pinned_target.url);
                let safe_output_path = escape_js_string(&chrome_output_path.to_string_lossy());
                let full_page = args
                    .get("full_page")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let launch_args = if pinned_target.host_is_ip {
                    "[]".to_string()
                } else {
                    format!(
                        "['--host-resolver-rules={}']",
                        escape_js_string(&pinned_target.resolver_rule)
                    )
                };
                let launch_prelude = playwright_launch_prelude(&launch_args, &proxy.url());
                let script = format!(
                    r#"
(async () => {{
    {}
    const page = await browser.newPage({{ viewport: {{ width: {}, height: {} }} }});
    await page.goto('{}', {{ timeout: {} }});
    await page.screenshot({{ path: '{}', fullPage: {} }});
    await browser.close();
    console.log('Screenshot saved');
}})();
"#,
                    launch_prelude,
                    width,
                    height,
                    safe_url,
                    timeout_secs * 1000,
                    safe_output_path,
                    full_page
                );

                let mut cmd = Command::new("node");
                crate::safety::process_env::sanitize_command_env(&mut cmd);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
                configure_playwright_command(&mut cmd);
                cmd.arg("-e");
                cmd.arg(&script);
                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());

                let output = tokio::time::timeout(
                    std::time::Duration::from_secs(timeout_secs + 10),
                    run_browser_process(&mut cmd),
                )
                .await
                .context("Screenshot timed out")?
                .context("Failed to take screenshot")?;

                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let stderr_meta =
                    crate::tools::truncate_output_meta(&stderr, 8_192, stderr.len() as u64, false);
                let (file_exists, raw_file_size) =
                    finalize_chrome_output_path(output_path, staged_output_path.as_deref()).await?;
                let verify_path = PathBuf::from(output_path);
                let verified = crate::tools::workspace_root::spawn_blocking(move || {
                    verify_captured_screenshot_file(&verify_path)
                })
                .await?;
                let (captured_ok, file_size, verify_error) = match verified {
                    Ok(sz) => (true, Some(sz), None),
                    Err(e) => (false, raw_file_size, Some(e.to_string())),
                };

                let mut resp = json!({
                    "success": output.status.success() && captured_ok,
                    "browser": "playwright",
                    "url": pinned_target.url,
                    "resolved_ip": pinned_target.ip.to_string(),
                    "output_path": output_path,
                    "file_exists": file_exists,
                    "file_size": file_size,
                    "dimensions": format!("{}x{}", width, height),
                    "truncated": stderr_meta.truncated,
                    "stderr_truncated": stderr_meta.truncated,
                    "stderr_total_bytes": stderr_meta.total_bytes,
                    "stderr_omitted_bytes": stderr_meta.omitted_bytes,
                    "stderr": if stderr.is_empty() { None } else { Some(stderr_meta.text) }
                });
                if let Some(err_msg) = verify_error {
                    resp["error"] = json!(err_msg);
                }
                Ok(resp)
            }
            BrowserType::Curl | BrowserType::NativeHttp => Err(anyhow::anyhow!(
                "browser automation unavailable: no Playwright/Chrome backend found; \
                 install a browser backend to use browser_screenshot"
            )),
        }
    }
}

// ============================================================================
// Browser PDF
// ============================================================================

/// Save a web page as PDF
pub struct BrowserPdf;

#[async_trait]
impl Tool for BrowserPdf {
    fn name(&self) -> &str {
        "browser_pdf"
    }

    fn description(&self) -> &str {
        "Save a web page as PDF (requires Chrome/Chromium)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL to save as PDF"
                },
                "output_path": {
                    "type": "string",
                    "description": "Path to save PDF (default: .selfware/browser-output/page.pdf)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_browser_bound_credential_shapes(&args, &["url"])?;
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("url is required"))?;
        crate::tools::enforce_offline_loopback_url(url, self.name())?;
        let pinned_target = resolve_and_pin_target(url)?;
        let proxy = guarded_proxy_for_target(&pinned_target).await?;

        // A relative output path resolves against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["output_path"]);
        let default_output = default_output_path("page.pdf");
        let output_path = args
            .get("output_path")
            .and_then(|v| v.as_str())
            .unwrap_or(&default_output);
        validate_browser_output_path(output_path, self.name())?;
        let (chrome_output_path, staged_output_path) =
            prepare_chrome_output_path(output_path).await?;

        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(30);

        let browser = detect_browser().await?;

        match browser {
            BrowserType::Chrome(chrome_path) => {
                let no_sandbox =
                    std::env::var("SELFWARE_BROWSER_NO_SANDBOX").unwrap_or_default() == "1";
                let mut cmd = Command::new(&chrome_path);
                crate::safety::process_env::sanitize_command_env(&mut cmd);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
                let _profile_dir =
                    configure_isolated_headless_chrome_cli(&mut cmd, timeout_secs, no_sandbox)?;
                cmd.arg(format!("--print-to-pdf={}", chrome_output_path.display()));
                configure_chromium_proxy(&mut cmd, &proxy);
                if !pinned_target.host_is_ip {
                    cmd.arg(format!(
                        "--host-resolver-rules={}",
                        pinned_target.resolver_rule
                    ));
                }
                cmd.arg(&pinned_target.url);

                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());

                let output = tokio::time::timeout(
                    std::time::Duration::from_secs(timeout_secs + 10),
                    run_browser_process(&mut cmd),
                )
                .await
                .context("PDF generation timed out")?
                .context("Failed to generate PDF")?;

                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let stderr_meta =
                    crate::tools::truncate_output_meta(&stderr, 8_192, stderr.len() as u64, false);
                let (file_exists, raw_file_size) =
                    finalize_chrome_output_path(output_path, staged_output_path.as_deref()).await?;
                let verify_path = PathBuf::from(output_path);
                let verified = crate::tools::workspace_root::spawn_blocking(move || {
                    verify_captured_pdf_file(&verify_path)
                })
                .await?;
                let (captured_ok, file_size, verify_error) = match verified {
                    Ok(sz) => (true, Some(sz), None),
                    Err(e) => (false, raw_file_size, Some(e.to_string())),
                };

                let mut resp = json!({
                    "success": output.status.success() && captured_ok,
                    "browser": "chrome",
                    "url": pinned_target.url,
                    "resolved_ip": pinned_target.ip.to_string(),
                    "output_path": output_path,
                    "file_exists": file_exists,
                    "file_size": file_size,
                    "truncated": stderr_meta.truncated,
                    "stderr_truncated": stderr_meta.truncated,
                    "stderr_total_bytes": stderr_meta.total_bytes,
                    "stderr_omitted_bytes": stderr_meta.omitted_bytes,
                    "stderr": if stderr.is_empty() { None } else { Some(stderr_meta.text) }
                });
                if let Some(err_msg) = verify_error {
                    resp["error"] = json!(err_msg);
                }
                Ok(resp)
            }
            BrowserType::Playwright => {
                let safe_url = escape_js_string(&pinned_target.url);
                let safe_output_path = escape_js_string(&chrome_output_path.to_string_lossy());
                let launch_args = if pinned_target.host_is_ip {
                    "[]".to_string()
                } else {
                    format!(
                        "['--host-resolver-rules={}']",
                        escape_js_string(&pinned_target.resolver_rule)
                    )
                };
                let launch_prelude = playwright_launch_prelude(&launch_args, &proxy.url());
                let script = format!(
                    r#"
(async () => {{
    {}
    const page = await browser.newPage();
    await page.goto('{}', {{ timeout: {} }});
    await page.pdf({{ path: '{}', format: 'A4' }});
    await browser.close();
    console.log('PDF saved');
}})();
"#,
                    launch_prelude,
                    safe_url,
                    timeout_secs * 1000,
                    safe_output_path
                );

                let mut cmd = Command::new("node");
                crate::safety::process_env::sanitize_command_env(&mut cmd);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
                configure_playwright_command(&mut cmd);
                cmd.arg("-e");
                cmd.arg(&script);
                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());

                let output = tokio::time::timeout(
                    std::time::Duration::from_secs(timeout_secs + 10),
                    run_browser_process(&mut cmd),
                )
                .await
                .context("PDF generation timed out")?
                .context("Failed to generate PDF")?;

                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let stderr_meta =
                    crate::tools::truncate_output_meta(&stderr, 8_192, stderr.len() as u64, false);
                let (file_exists, raw_file_size) =
                    finalize_chrome_output_path(output_path, staged_output_path.as_deref()).await?;
                let verify_path = PathBuf::from(output_path);
                let verified = crate::tools::workspace_root::spawn_blocking(move || {
                    verify_captured_pdf_file(&verify_path)
                })
                .await?;
                let (captured_ok, file_size, verify_error) = match verified {
                    Ok(sz) => (true, Some(sz), None),
                    Err(e) => (false, raw_file_size, Some(e.to_string())),
                };

                let mut resp = json!({
                    "success": output.status.success() && captured_ok,
                    "browser": "playwright",
                    "url": pinned_target.url,
                    "resolved_ip": pinned_target.ip.to_string(),
                    "output_path": output_path,
                    "file_exists": file_exists,
                    "file_size": file_size,
                    "truncated": stderr_meta.truncated,
                    "stderr_truncated": stderr_meta.truncated,
                    "stderr_total_bytes": stderr_meta.total_bytes,
                    "stderr_omitted_bytes": stderr_meta.omitted_bytes,
                    "stderr": if stderr.is_empty() { None } else { Some(stderr_meta.text) }
                });
                if let Some(err_msg) = verify_error {
                    resp["error"] = json!(err_msg);
                }
                Ok(resp)
            }
            BrowserType::Curl | BrowserType::NativeHttp => Err(anyhow::anyhow!(
                "browser automation unavailable: no Playwright/Chrome backend found; \
                 install a browser backend to use browser_pdf"
            )),
        }
    }
}

// ============================================================================
// Browser Execute JavaScript
// ============================================================================

/// Execute JavaScript on a page and return result
pub struct BrowserEval;

#[async_trait]
impl Tool for BrowserEval {
    fn name(&self) -> &str {
        "browser_eval"
    }

    fn description(&self) -> &str {
        "Load a page and execute JavaScript, returning the result"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL to load"
                },
                "script": {
                    "type": "string",
                    "description": "JavaScript code to execute (should return a value)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                }
            },
            "required": ["url", "script"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_browser_bound_credential_shapes(&args, &["url", "script"])?;
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("url is required"))?;
        crate::tools::enforce_offline_loopback_url(url, self.name())?;
        let pinned_target = resolve_and_pin_target(url)?;
        let proxy = guarded_proxy_for_target(&pinned_target).await?;

        let script = args
            .get("script")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("script is required"))?;

        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(30);

        let browser = detect_browser().await?;

        match browser {
            BrowserType::Playwright => {
                // Pass user script as a JSON-encoded string and evaluate via
                // new Function() to avoid interpolating untrusted code into the
                // Node source template.
                let safe_url = escape_js_string(&pinned_target.url);
                let script_json = serde_json::to_string(script)
                    .context("Failed to JSON-encode script")?;
                let launch_args = if pinned_target.host_is_ip {
                    "[]".to_string()
                } else {
                    format!(
                        "['--host-resolver-rules={}']",
                        escape_js_string(&pinned_target.resolver_rule)
                    )
                };
                let launch_prelude = playwright_launch_prelude(&launch_args, &proxy.url());

                let node_script = format!(
                    r#"
(async () => {{
    {}
    const page = await browser.newPage();
    await page.goto('{}', {{ timeout: {} }});
    const userScript = {};
    const result = await page.evaluate((s) => {{
        return new Function(s)();
    }}, userScript);
    console.log(JSON.stringify(result));
    await browser.close();
}})();
"#,
                    launch_prelude,
                    safe_url,
                    timeout_secs * 1000,
                    script_json
                );

                let mut cmd = Command::new("node");
                crate::safety::process_env::sanitize_command_env(&mut cmd);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
                configure_playwright_command(&mut cmd);
                cmd.arg("-e");
                cmd.arg(&node_script);
                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());

                let output = tokio::time::timeout(
                    std::time::Duration::from_secs(timeout_secs + 10),
                    run_browser_process(&mut cmd),
                )
                .await
                .context("Script execution timed out")?
                .context("Failed to execute script")?;

                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let stderr_meta =
                    crate::tools::truncate_output_meta(&stderr, 8_192, stderr.len() as u64, false);

                // Try to parse result as JSON
                let result: Value = serde_json::from_str(stdout.trim()).unwrap_or(json!(stdout.trim()));

                Ok(json!({
                    "success": output.status.success(),
                    "browser": "playwright",
                    "url": pinned_target.url,
                    "resolved_ip": pinned_target.ip.to_string(),
                    "result": result,
                    "truncated": stderr_meta.truncated,
                    "stderr_truncated": stderr_meta.truncated,
                    "stderr_total_bytes": stderr_meta.total_bytes,
                    "stderr_omitted_bytes": stderr_meta.omitted_bytes,
                    "stderr": if stderr.is_empty() { None } else { Some(stderr_meta.text) }
                }))
            }
            BrowserType::Chrome(_) => {
                Err(anyhow::anyhow!(
                    "JavaScript evaluation requires Playwright. Chrome headless has limited eval support."
                ))
            }
            BrowserType::Curl | BrowserType::NativeHttp => {
                Err(anyhow::anyhow!(
                    "browser automation unavailable: no Playwright/Chrome backend found; \
                     install a browser backend to use browser_eval"
                ))
            }
        }
    }
}

// ============================================================================
// Browser Extract Links
// ============================================================================

/// Extract all links from a web page
pub struct BrowserLinks;

#[async_trait]
impl Tool for BrowserLinks {
    fn name(&self) -> &str {
        "browser_links"
    }

    fn description(&self) -> &str {
        "Extract all links from a web page"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL to extract links from"
                },
                "filter": {
                    "type": "string",
                    "description": "Filter links containing this string"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(url) = args.get("url").and_then(|v| v.as_str()) {
            crate::tools::enforce_offline_loopback_url(url, self.name())?;
        }
        // Fetch un-truncated HTML directly via `BrowserFetch::fetch_raw` so links in the
        // middle of pages > 10 KB are never dropped by `BrowserFetch`'s display truncation.
        let fetch_tool = BrowserFetch;
        let raw = fetch_tool.fetch_raw(&args).await?;
        let filter = args.get("filter").and_then(|v| v.as_str());
        let links = extract_links_from_html(&raw.html, filter);
        let stderr_meta = crate::tools::truncate_output_meta(
            &raw.stderr,
            8_192,
            raw.stderr_total_bytes,
            raw.stderr_stream_truncated,
        );

        let http_error = raw.http_error || raw.status.is_some_and(|s| s >= 400);
        let success = raw.success && !http_error;

        Ok(json!({
            "success": success,
            "http_error": http_error,
            "status": raw.status,
            "url": args.get("url").and_then(|v| v.as_str()),
            "links": links,
            "count": links.len(),
            "filter": filter,
            "truncated": raw.html_download_truncated || stderr_meta.truncated,
            "html_download_truncated": raw.html_download_truncated,
            "html_total_bytes": raw.html_total_bytes,
            "stderr_truncated": stderr_meta.truncated,
            "stderr": if raw.stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
        }))
    }
}

pub(crate) fn extract_links_from_html(html: &str, filter: Option<&str>) -> Vec<String> {
    let mut links: Vec<String> = LINK_HREF_REGEX
        .captures_iter(html)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
        .filter(|link| {
            if let Some(f) = filter {
                link.contains(f)
            } else {
                true
            }
        })
        .collect();
    links.sort();
    links.dedup();
    links
}

// ============================================================================
// Helper Functions
// ============================================================================

fn resolve_and_pin_target(url: &str) -> Result<PinnedTarget> {
    crate::tools::enforce_offline_loopback_url(url, "browser")?;
    let parsed = url::Url::parse(url).context("Invalid URL")?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        anyhow::bail!("Only HTTP and HTTPS URLs are allowed");
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("URL host is required"))?
        .to_string();
    // Unconditional cloud-metadata hostname block before any DNS lookup (`T-10`),
    // matching `http_request` / `net_policy::validate_url_target`.
    if crate::tools::net_policy::is_cloud_metadata_hostname(&host) {
        anyhow::bail!("Blocked request to cloud metadata endpoint: {}", host);
    }
    let resolver_host = host_for_socket_resolution(&host);
    let port = parsed.port_or_known_default().unwrap_or(80);
    let parsed_ip = crate::tools::net_policy::parse_host_ip_with_zone(&host);
    let host_is_ip = parsed_ip.is_some();
    let offline = crate::boot::offline_fallback::is_process_offline_mode();
    let allow_private =
        !offline && std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    let allow_localhost = if offline {
        crate::boot::offline_fallback::is_offline_loopback_url(url)
    } else {
        is_local_endpoint(url) || is_trusted_local_browser_host(&host)
    };

    let ip = if let Some((ip, has_zone)) = parsed_ip {
        if crate::tools::net_policy::is_cloud_metadata_ip(&ip) {
            anyhow::bail!("Blocked request to cloud metadata address: {}", host);
        }
        if has_zone {
            anyhow::bail!("Blocked IPv6 zone-ID literal in URL host: {}", host);
        }
        ip
    } else {
        let addrs: Vec<_> = (resolver_host, port)
            .to_socket_addrs()
            .with_context(|| format!("Failed to resolve host {}", host))?
            .collect();

        if addrs.is_empty() {
            anyhow::bail!("Host {} did not resolve to any addresses", host);
        }

        for addr in &addrs {
            if crate::tools::net_policy::is_cloud_metadata_ip(&addr.ip()) {
                anyhow::bail!(
                    "Blocked request to cloud metadata address: {} -> {}",
                    host,
                    addr.ip()
                );
            }
        }

        if !allow_private
            && !allow_localhost
            && addrs.iter().any(|addr| is_private_network_ip(&addr.ip()))
        {
            anyhow::bail!(
                "DNS rebinding blocked: {} resolves to private/internal address",
                host
            );
        }

        addrs[0].ip()
    };

    if crate::tools::net_policy::is_cloud_metadata_ip(&ip) {
        anyhow::bail!("Blocked request to cloud metadata address: {}", ip);
    }
    if offline && !ip.is_loopback() {
        return Err(anyhow::Error::new(
            crate::boot::offline_fallback::OfflineEgressBlockedError::for_endpoint("browser", url),
        ));
    }

    if !allow_private && !allow_localhost && is_private_network_ip(&ip) {
        anyhow::bail!(
            "Blocked request to private/internal network address: {}",
            ip
        );
    }
    if allow_private && is_private_network_ip(&ip) {
        tracing::warn!(
            "Allowing browser request to private network (SELFWARE_ALLOW_PRIVATE_NETWORK=1): {} -> {}",
            host,
            ip
        );
    }

    Ok(PinnedTarget {
        url: url.to_string(),
        host: host.clone(),
        port,
        ip,
        host_is_ip,
        resolver_rule: format!("MAP {} {},EXCLUDE localhost", host, ip),
    })
}

fn is_trusted_local_browser_host(host: &str) -> bool {
    crate::tools::net_policy::is_trusted_local_network_host(host)
}

/// Same classifier as the URL check, the redirect check and the pinned DNS
/// resolver, so the browser pin cannot admit an address (NAT64, CGNAT,
/// IPv4-mapped) that the other layers refuse.
fn is_private_network_ip(ip: &IpAddr) -> bool {
    crate::tools::net_policy::is_private_or_internal_ip(ip)
}

static LINK_HREF_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"href=["']([^"']+)["']"#).expect("href regex is valid"));
static SCRIPT_TAG_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script[^>]*>.*?</script>").expect("script regex is valid"));
static STYLE_TAG_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style[^>]*>.*?</style>").expect("style regex is valid"));
static HTML_TAG_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<[^>]+>").expect("html tag regex is valid"));
static WHITESPACE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+").expect("whitespace regex is valid"));

/// Extract text content from HTML (simple implementation)
fn extract_text_from_html(html: &str) -> String {
    // Regexes are precompiled in LazyLock statics to avoid repeated allocation.
    let text = SCRIPT_TAG_REGEX.replace_all(html, "");
    let text = STYLE_TAG_REGEX.replace_all(&text, "");
    let text = HTML_TAG_REGEX.replace_all(&text, " ");
    let text = WHITESPACE_REGEX.replace_all(&text, " ");

    // Decode common HTML entities
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Truncate output to max length (kept for unit tests).
#[cfg(test)]
fn truncate_output(output: &str, max_len: usize) -> String {
    super::truncate_output(output, max_len)
}

// ============================================================================
// Tests
// ============================================================================

/// Default location for browser output when the call names no
/// `output_path`, anchored to the agent's workspace root. It is applied after
/// `anchor_json`, so a bare relative default used to resolve against the
/// process cwd instead of the workspace.
fn default_output_path(file_name: &str) -> String {
    crate::tools::workspace_root::anchor(&format!(".selfware/browser-output/{file_name}"))
}

#[cfg(test)]
mod shard_r2_t2_t10_tests {
    use super::*;

    #[test]
    fn t10_resolve_and_pin_target_blocks_cloud_metadata_hosts_and_ips_unconditionally() {
        for meta_url in [
            "http://169.254.169.254/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://metadata.azure.com/metadata/instance",
        ] {
            let err = resolve_and_pin_target(meta_url)
                .expect_err("cloud metadata target must be refused unconditionally");
            assert!(
                err.to_string().contains("cloud metadata"),
                "expected cloud metadata refusal for `{meta_url}`, got: {err}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn t2_browser_output_uses_validate_for_write_and_atomic_nofollow_commit() {
        let _lock = crate::test_support::state_lock();
        crate::tools::file::reset_safety_config_for_tests();
        let ws = tempfile::tempdir().unwrap();
        let ws_canon = ws.path().canonicalize().unwrap();
        let safety = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", ws_canon.display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        crate::tools::file::init_safety_config(&safety);

        // 1. `.selfware/tool_results/` is readable under `validate_tool_path` but MUST be rejected
        //    by `validate_browser_output_path` (`validate_for_write`) so spilled tool outputs cannot be forged.
        let spill_dir = ws_canon.join(".selfware").join("tool_results");
        std::fs::create_dir_all(&spill_dir).unwrap();
        let forged_spill = spill_dir.join("forged.png");
        let err = crate::tools::workspace_root::sync_scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            || validate_browser_output_path(&forged_spill.to_string_lossy(), "browser_screenshot"),
        )
        .expect_err(
            "browser output validation must use validate_for_write and reject tool_results",
        );
        assert!(err.to_string().contains("validation failed"), "{err}");

        // 2. `finalize_chrome_output_path` never follows a symlink at `requested_output`.
        let victim = ws_canon.join("victim.txt");
        std::fs::write(&victim, b"DO_NOT_OVERWRITE").unwrap();
        let symlink_out = ws_canon.join("shot.png");
        std::os::unix::fs::symlink(&victim, &symlink_out).unwrap();

        let (staged_path, staged_opt) = prepare_chrome_output_path(&symlink_out.to_string_lossy())
            .await
            .unwrap();
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52,
        ];
        std::fs::write(&staged_path, png_bytes).unwrap();

        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            finalize_chrome_output_path(&symlink_out.to_string_lossy(), staged_opt.as_deref()),
        )
        .await
        .expect("atomic commit replaces symlink itself without following it");

        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"DO_NOT_OVERWRITE",
            "symlink target must never be overwritten"
        );
        let out_meta = std::fs::symlink_metadata(&symlink_out).unwrap();
        assert!(
            !out_meta.file_type().is_symlink() && out_meta.is_file(),
            "output path must now be a regular file"
        );
        assert_eq!(std::fs::read(&symlink_out).unwrap(), png_bytes);
        crate::tools::file::reset_safety_config_for_tests();
    }

    #[tokio::test]
    async fn t4_browser_fetch_javascript_false_never_executes_scripts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let body = "<html><body><div id='out'>STATIC_ONLY</div><script>document.getElementById('out').textContent='JS_RAN';</script></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let res = BrowserFetch
            .execute(json!({
                "url": format!("http://127.0.0.1:{}/", addr.port()),
                "javascript": false,
                "timeout_secs": 10
            }))
            .await
            .expect("browser_fetch with javascript: false must succeed on loopback");
        let text = res["text"].as_str().unwrap_or("");
        assert!(
            text.contains("STATIC_ONLY") && !text.contains("JS_RAN"),
            "javascript: false must never execute inline page scripts: {res}"
        );
        srv.abort();
    }

    #[tokio::test]
    async fn p2_8_finalize_chrome_output_path_rejects_missing_or_empty_staged_file_with_stale_destination(
    ) {
        let _lock = crate::test_support::state_lock();
        crate::tools::file::reset_safety_config_for_tests();
        let ws = tempfile::tempdir().unwrap();
        let ws_canon = ws.path().canonicalize().unwrap();
        let safety = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", ws_canon.display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        crate::tools::file::init_safety_config(&safety);

        // Pre-existing valid PNG and PDF at destination paths:
        let stale_png = ws_canon.join("stale_shot.png");
        let valid_png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52,
        ];
        std::fs::write(&stale_png, valid_png_bytes).unwrap();
        assert!(verify_captured_screenshot_file(&stale_png).is_ok());

        let stale_pdf = ws_canon.join("stale_doc.pdf");
        let valid_pdf_bytes: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
        std::fs::write(&stale_pdf, valid_pdf_bytes).unwrap();
        assert!(verify_captured_pdf_file(&stale_pdf).is_ok());

        // 1. Missing staged PNG must return Err rather than succeeding against stale_png.
        let (_staged_png, staged_png_opt) =
            prepare_chrome_output_path(&stale_png.to_string_lossy())
                .await
                .unwrap();
        let missing_png_err = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            finalize_chrome_output_path(&stale_png.to_string_lossy(), staged_png_opt.as_deref()),
        )
        .await
        .expect_err("missing staged PNG must fail even when stale PNG exists at destination");
        assert!(
            missing_png_err
                .to_string()
                .contains("Browser capture produced no output file"),
            "unexpected error: {missing_png_err:#}"
        );

        // 2. Missing staged PDF must return Err rather than succeeding against stale_pdf.
        let (_staged_pdf, staged_pdf_opt) =
            prepare_chrome_output_path(&stale_pdf.to_string_lossy())
                .await
                .unwrap();
        let missing_pdf_err = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            finalize_chrome_output_path(&stale_pdf.to_string_lossy(), staged_pdf_opt.as_deref()),
        )
        .await
        .expect_err("missing staged PDF must fail even when stale PDF exists at destination");
        assert!(
            missing_pdf_err
                .to_string()
                .contains("Browser capture produced no output file"),
            "unexpected error: {missing_pdf_err:#}"
        );

        // 3. 0-byte staged file must also fail immediately with the same error.
        let (empty_staged, empty_staged_opt) =
            prepare_chrome_output_path(&stale_png.to_string_lossy())
                .await
                .unwrap();
        std::fs::write(&empty_staged, b"").unwrap();
        let empty_err = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon),
            finalize_chrome_output_path(&stale_png.to_string_lossy(), empty_staged_opt.as_deref()),
        )
        .await
        .expect_err("0-byte staged file must fail immediately");
        assert!(
            empty_err
                .to_string()
                .contains("Browser capture produced no output file"),
            "unexpected error: {empty_err:#}"
        );

        crate::tools::file::reset_safety_config_for_tests();
    }

    #[test]
    fn configure_isolated_headless_chrome_cli_creates_unique_ephemeral_profile_and_disables_crashpad(
    ) {
        let mut cmd_a = Command::new("google-chrome");
        let dir_a = configure_isolated_headless_chrome_cli(&mut cmd_a, 30, true).unwrap();
        let path_a = dir_a.path().to_path_buf();
        assert!(path_a.is_dir());

        let mut cmd_b = Command::new("google-chrome");
        let dir_b = configure_isolated_headless_chrome_cli(&mut cmd_b, 45, false).unwrap();
        let path_b = dir_b.path().to_path_buf();
        assert!(path_b.is_dir());
        assert_ne!(path_a, path_b);

        let args_a: Vec<String> = cmd_a
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for required in [
            "--headless",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-breakpad",
            "--disable-crash-reporter",
            "--no-sandbox",
            "--timeout=30000",
        ] {
            assert!(
                args_a.iter().any(|a| a == required),
                "missing {required} in {args_a:?}"
            );
        }
        let expected_udd = format!("--user-data-dir={}", path_a.display());
        assert!(args_a.contains(&expected_udd));

        let args_b: Vec<String> = cmd_b
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args_b.iter().any(|a| a == "--no-sandbox"));

        drop(dir_a);
        drop(dir_b);
        assert!(!path_a.exists());
        assert!(!path_b.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_browser_process_allows_sub_second_helper_pipe_teardown() {
        // Simulate `chrome_crashpad_handler` holding `stderr` open for ~750ms
        // after the browser leader exits (exceeding the 500ms single-binary
        // `DRAIN_GRACE` under CI CPU load, while finishing well inside
        // `BROWSER_DRAIN_GRACE`).
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "(sleep 0.75; echo helper-shutdown >&2) & printf 'browser-ok'; exit 0",
        ]);
        let output = run_browser_process(&mut cmd)
            .await
            .expect("helper closing stderr within BROWSER_DRAIN_GRACE must succeed");
        assert!(output.status.success());
        assert_eq!(output.stdout, b"browser-ok");
        assert_eq!(output.stderr, b"helper-shutdown\n");
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/browser/browser_test.rs"]
mod tests;
