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
    let mut group_guard = crate::tools::process_guard::ProcessGroupGuard::new(pid);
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
    let output = crate::tools::process_guard::wait_with_output_without_reaping(&mut child).await;
    if output.is_ok() {
        group_guard.disarm();
    }
    if let (Ok(_), Some(id)) = (&output, &entry) {
        // Reaped: the browser process is confirmed gone.
        registry.release(id, "browser process reaped");
    }
    output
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

/// Detect available browser for automation
async fn detect_browser() -> Result<BrowserType> {
    if playwright_runtime_available().await {
        return Ok(BrowserType::Playwright);
    }

    async fn probe_version_ok(bin: &'static str) -> bool {
        tokio::task::spawn_blocking(move || {
            for attempt in 0..2 {
                let mut cmd = std::process::Command::new(bin);
                cmd.sanitized_env().arg("--version");
                match crate::tools::process_guard::std_output_bounded_in_process_group(
                    &mut cmd,
                    std::time::Duration::from_secs(15),
                    64 * 1024,
                ) {
                    Ok(o) if o.status.success() => return true,
                    Err(e) if attempt == 0 && e.to_string().contains("timed out") => continue,
                    _ => return false,
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    // Try Chrome/Chromium/Edge first
    for &browser in chrome_candidates() {
        if probe_version_ok(browser).await {
            return Ok(BrowserType::Chrome(browser.to_string()));
        }
    }

    // Fallback to curl when available
    if probe_version_ok("curl").await {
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

async fn guarded_proxy_for_target(target: &PinnedTarget) -> Result<GuardedProxy> {
    let parsed = url::Url::parse(&target.url).context("Invalid browser target URL")?;
    let allow_private = std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    GuardedProxy::start(allow_private, Some(&parsed)).await
}

fn should_stage_chrome_output_for_home(output_path: &Path, home_dir: Option<&Path>) -> bool {
    output_path.is_absolute() && home_dir.is_some_and(|home| !output_path.starts_with(home))
}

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
        .join(format!("{}-{}", std::process::id(), unique))
        .join(file_name))
}

async fn prepare_chrome_output_path(output_path: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let requested_output = PathBuf::from(output_path);
    if !should_stage_chrome_output(&requested_output) {
        ensure_output_parent(&requested_output).await?;
        return Ok((requested_output, None));
    }

    let staged_output = chrome_staging_output_path(&requested_output)?;
    if let Some(parent) = staged_output.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create Chrome staging dir {}", parent.display()))?;
    }

    Ok((staged_output.clone(), Some(staged_output)))
}

fn validate_browser_output_path(output_path: &str, tool_name: &str) -> Result<()> {
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path(output_path, &safety)
        .with_context(|| format!("{tool_name} output_path validation failed"))
}

async fn ensure_output_parent(output_path: &Path) -> Result<()> {
    if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create browser output dir {}", parent.display()))?;
    }
    Ok(())
}

async fn finalize_chrome_output_path(
    requested_output: &str,
    staged_output: Option<&Path>,
) -> Result<(bool, Option<u64>)> {
    let requested_output = PathBuf::from(requested_output);

    if let Some(staged_output) = staged_output {
        if tokio::fs::symlink_metadata(staged_output).await.is_ok() {
            let staged_owned = staged_output.to_path_buf();
            let staged_bytes = crate::tools::workspace_root::spawn_blocking(move || {
                crate::tools::file::read_regular_single_link_bytes_capped(
                    &staged_owned,
                    crate::tools::file::MAX_READ_SIZE,
                )
            })
            .await??;

            if let Some(parent) = requested_output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                tokio::fs::create_dir_all(parent).await.with_context(|| {
                    format!("Failed to create browser output dir {}", parent.display())
                })?;
            }

            tokio::fs::write(&requested_output, &staged_bytes)
                .await
                .with_context(|| {
                    format!(
                        "Failed to write staged browser output from {} to {}",
                        staged_output.display(),
                        requested_output.display()
                    )
                })?;

            let _ = tokio::fs::remove_file(staged_output).await;
        }
    }

    let meta = tokio::fs::symlink_metadata(&requested_output).await.ok();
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

        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(30);
        let user_agent = args.get("user_agent").and_then(|v| v.as_str());
        let pinned_target = resolve_and_pin_target(url)?;
        let proxy = guarded_proxy_for_target(&pinned_target).await?;

        let browser = detect_browser().await?;

        match browser {
            BrowserType::Chrome(chrome_path) => {
                fetch_with_chrome(
                    &chrome_path,
                    &pinned_target,
                    timeout_secs,
                    user_agent,
                    args,
                    &proxy,
                )
                .await
            }
            BrowserType::Playwright => {
                fetch_with_playwright(&pinned_target, timeout_secs, user_agent, args, &proxy).await
            }
            BrowserType::Curl => {
                fetch_with_curl(&pinned_target, timeout_secs, user_agent, &proxy).await
            }
            BrowserType::NativeHttp => {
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
    let mut out = json!({
        "success": raw.success,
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
                    "description": "CSS selector to wait for before returning (Chrome only)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 30)"
                },
                "javascript": {
                    "type": "boolean",
                    "description": "Enable JavaScript rendering (default: true for Chrome, false for curl)"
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
    args: &Value,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
    let _wait_for = args.get("wait_for").and_then(|v| v.as_str());

    // Create a temporary file for output
    let temp_dir = std::env::temp_dir();
    let output_file = temp_dir.join(format!("browser_fetch_{}.html", std::process::id()));

    let no_sandbox = std::env::var("SELFWARE_BROWSER_NO_SANDBOX").unwrap_or_default() == "1";
    let mut cmd = Command::new(chrome_path);
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    cmd.args([
        "--headless",
        "--disable-gpu",
        "--disable-dev-shm-usage",
        "--disable-extensions",
        &format!("--timeout={}", timeout_secs * 1000),
    ]);
    if no_sandbox {
        cmd.arg("--no-sandbox");
    }
    configure_chromium_proxy(&mut cmd, proxy);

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

    // Clean up temp file if it exists
    let _ = tokio::fs::remove_file(&output_file).await;
    let html_total_bytes = html.len() as u64;
    let stderr_total_bytes = stderr.len() as u64;

    Ok(RawFetchResult {
        success: output.status.success(),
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
    _args: &Value,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
    let safe_url = escape_js_string(&target.url);
    let ua_option = user_agent
        .map(|ua| format!("userAgent: '{}'", escape_js_string(ua)))
        .unwrap_or_default();
    let launch_args = if target.host_is_ip {
        "[]".to_string()
    } else {
        format!(
            "['--host-resolver-rules={}']",
            escape_js_string(&target.resolver_rule)
        )
    };
    let launch_prelude = playwright_launch_prelude(&launch_args, &proxy.url());
    let script = format!(
        r#"
(async () => {{
    {}
    const context = await browser.newContext({{
        {}
    }});
    const page = await context.newPage();
    await page.goto('{}', {{ timeout: {} }});
    const html = await page.content();
    console.log(html);
    await browser.close();
}})();
"#,
        launch_prelude,
        ua_option,
        safe_url,
        timeout_secs * 1000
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

    Ok(RawFetchResult {
        success: output.status.success(),
        browser: "playwright",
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

async fn fetch_with_curl(
    target: &PinnedTarget,
    timeout_secs: u64,
    user_agent: Option<&str>,
    proxy: &GuardedProxy,
) -> Result<RawFetchResult> {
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

    let html = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    Ok(RawFetchResult {
        success: output.status.success(),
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
    let parsed_url = reqwest::Url::parse(&target.url).context("Invalid URL")?;
    let allow_private = std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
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
    let status_ok = response.status().is_success();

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
        success: status_ok,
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
                cmd.args([
                    "--headless",
                    "--disable-gpu",
                    "--disable-dev-shm-usage",
                    &format!("--window-size={},{}", width, height),
                    &format!("--screenshot={}", chrome_output_path.display()),
                    &format!("--timeout={}", timeout_secs * 1000),
                ]);
                if no_sandbox {
                    cmd.arg("--no-sandbox");
                }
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
                let safe_output_path = escape_js_string(output_path);
                ensure_output_parent(Path::new(output_path)).await?;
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
                let raw_meta = tokio::fs::symlink_metadata(output_path).await.ok();
                let file_exists = raw_meta.is_some();
                let raw_file_size = raw_meta.map(|m| m.len());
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
                cmd.args([
                    "--headless",
                    "--disable-gpu",
                    "--disable-dev-shm-usage",
                    &format!("--print-to-pdf={}", chrome_output_path.display()),
                    &format!("--timeout={}", timeout_secs * 1000),
                ]);
                if no_sandbox {
                    cmd.arg("--no-sandbox");
                }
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
                let safe_output_path = escape_js_string(output_path);
                ensure_output_parent(Path::new(output_path)).await?;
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
                let raw_meta = tokio::fs::symlink_metadata(output_path).await.ok();
                let file_exists = raw_meta.is_some();
                let raw_file_size = raw_meta.map(|m| m.len());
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

        Ok(json!({
            "success": raw.success,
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
    let parsed = url::Url::parse(url).context("Invalid URL")?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        anyhow::bail!("Only HTTP and HTTPS URLs are allowed");
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("URL host is required"))?
        .to_string();
    let resolver_host = host_for_socket_resolution(&host);
    let port = parsed.port_or_known_default().unwrap_or(80);
    let parsed_ip = crate::tools::net_policy::parse_host_ip_with_zone(&host);
    let host_is_ip = parsed_ip.is_some();
    let allow_private = std::env::var("SELFWARE_ALLOW_PRIVATE_NETWORK").unwrap_or_default() == "1";
    let allow_localhost = is_local_endpoint(url) || is_trusted_local_browser_host(&host);

    let ip = if let Some((ip, has_zone)) = parsed_ip {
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
#[path = "../../tests/unit/tools/browser/browser_test.rs"]
mod tests;
