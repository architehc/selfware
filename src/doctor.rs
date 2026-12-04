//! Selfware Doctor — system diagnostics and dependency checker.
//!
//! Checks that all required and optional tools are available on the system,
//! verifies platform-specific binaries, the project Rust MSRV, and validates
//! the loaded configuration. Each check carries a `fix_hint` so the user gets
//! actionable remediation advice without having to read documentation.
//!
//! Run via `selfware doctor`. Exits non-zero if any required check FAILs.

use std::fmt;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use colored::Colorize;
use futures::future::join_all;
use tokio::process::Command;

/// A boxed future that yields a `DoctorCheck`. Used so we can collect
/// heterogeneous async checks into a single `Vec` for `join_all`.
type CheckFut = Pin<Box<dyn std::future::Future<Output = DoctorCheck> + Send>>;

/// Maximum time to wait for a single tool check.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Project minimum supported Rust version, sourced from `Cargo.toml`'s
/// `rust-version` field by Cargo.
pub const MSRV: &str = env!("CARGO_PKG_RUST_VERSION");

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Category of a doctor check.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Category {
    Core,
    Platform,
    Languages,
    RustTools,
    PythonTools,
    NodeTools,
    GoTools,
    ComputerControl,
    ContainerTools,
    BrowserAutomation,
    Security,
    Configuration,
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Category::Core => write!(f, "Core (Required)"),
            Category::Platform => write!(f, "Platform Tools"),
            Category::Languages => write!(f, "Languages (Optional)"),
            Category::RustTools => write!(f, "Rust Tools"),
            Category::PythonTools => write!(f, "Python Tools"),
            Category::NodeTools => write!(f, "Node Tools"),
            Category::GoTools => write!(f, "Go Tools"),
            Category::ComputerControl => write!(f, "Computer Control / Image Processing"),
            Category::ContainerTools => write!(f, "Container Tools"),
            Category::BrowserAutomation => write!(f, "Browser Automation"),
            Category::Security => write!(f, "Security"),
            Category::Configuration => write!(f, "Configuration"),
        }
    }
}

/// Result status of a single check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Missing,
}

/// A single diagnostic check result.
#[derive(Debug, Clone)]
pub struct DoctorCheck {
    pub name: String,
    pub category: Category,
    pub status: CheckStatus,
    pub version: Option<String>,
    pub message: String,
    /// Optional one-line "How to fix:" hint shown beneath FAIL/WARN entries.
    pub fix_hint: Option<String>,
}

/// Overall health of the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverallHealth {
    Healthy,
    Degraded,
    Broken,
}

impl fmt::Display for OverallHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverallHealth::Healthy => write!(f, "healthy"),
            OverallHealth::Degraded => write!(f, "degraded"),
            OverallHealth::Broken => write!(f, "broken"),
        }
    }
}

/// Full diagnostic report.
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    pub health: OverallHealth,
    /// Languages detected in the workspace (drive which optional
    /// toolchains are checked).
    pub languages: Vec<ProjectLanguage>,
    /// Optional checks for languages NOT detected in the workspace, left
    /// out of `checks` (and of the health verdict) unless `--all`.
    pub skipped_other_languages: usize,
}

/// A language whose optional toolchain doctor can check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectLanguage {
    Rust,
    Python,
    Node,
    Go,
}

impl fmt::Display for ProjectLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ProjectLanguage::Rust => "Rust",
            ProjectLanguage::Python => "Python",
            ProjectLanguage::Node => "Node",
            ProjectLanguage::Go => "Go",
        })
    }
}

/// Languages present in the workspace at `root`, from their manifest files
/// at the top level (Cargo.toml, pyproject.toml / setup.py /
/// requirements.txt / Pipfile, package.json, go.mod).
pub fn detect_project_languages(root: &Path) -> Vec<ProjectLanguage> {
    let has = |names: &[&str]| names.iter().any(|n| root.join(n).is_file());
    let mut out = Vec::new();
    if has(&["Cargo.toml"]) {
        out.push(ProjectLanguage::Rust);
    }
    if has(&["pyproject.toml", "setup.py", "requirements.txt", "Pipfile"]) {
        out.push(ProjectLanguage::Python);
    }
    if has(&["package.json"]) {
        out.push(ProjectLanguage::Node);
    }
    if has(&["go.mod"]) {
        out.push(ProjectLanguage::Go);
    }
    out
}

/// The language an OPTIONAL check belongs to, or `None` for checks every
/// workspace gets (core, platform, config, containers, browser, ...).
pub fn check_language(check: &DoctorCheck) -> Option<ProjectLanguage> {
    match check.category {
        Category::RustTools => Some(ProjectLanguage::Rust),
        Category::PythonTools => Some(ProjectLanguage::Python),
        Category::NodeTools => Some(ProjectLanguage::Node),
        Category::GoTools => Some(ProjectLanguage::Go),
        Category::Languages => match check.name.as_str() {
            "node" | "npm" => Some(ProjectLanguage::Node),
            "python" | "pip" => Some(ProjectLanguage::Python),
            "go" => Some(ProjectLanguage::Go),
            _ => None,
        },
        Category::Security => match check.name.as_str() {
            "cargo-audit" => Some(ProjectLanguage::Rust),
            "safety" => Some(ProjectLanguage::Python),
            _ => None,
        },
        _ => None,
    }
}

/// Keep the checks relevant to `languages` (every check when `all`);
/// returns the kept checks and how many language-specific ones were left
/// out. A Rust workspace used to get 17 WARN lines for Go/Node/Python
/// linters it never uses (0.9.1 field finding).
pub fn scope_checks_to_languages(
    checks: Vec<DoctorCheck>,
    languages: &[ProjectLanguage],
    all: bool,
) -> (Vec<DoctorCheck>, usize) {
    if all {
        return (checks, 0);
    }
    let before = checks.len();
    let kept: Vec<DoctorCheck> = checks
        .into_iter()
        .filter(|c| check_language(c).is_none_or(|l| languages.contains(&l)))
        .collect();
    let skipped = before - kept.len();
    (kept, skipped)
}

// ---------------------------------------------------------------------------
// Check helpers
// ---------------------------------------------------------------------------

/// Directory the probes run in: the operator's home, never the workspace.
///
/// cargo reads `.cargo/config.toml` (an `[alias]` may shadow `clippy`,
/// `fmt`, … with `run`) and rustup reads `rust-toolchain.toml` (a `path`
/// override names the `rustc`/`cargo` to execute) from the cwd and its
/// parents, so a `--version` probe started inside an untrusted checkout
/// would build and run whatever the checkout shipped. The home directory
/// and its parents hold only the operator's own configuration.
fn probe_dir() -> Option<std::path::PathBuf> {
    dirs::home_dir()
        .filter(|home| home.is_dir())
        .or_else(|| Some(std::env::temp_dir()).filter(|tmp| tmp.is_dir()))
}

/// Run a command with a timeout, returning stdout on success.
///
/// The probe gets the same scrubbed environment as every other child
/// (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, … but no credentials): a
/// version probe never needs `SELFWARE_API_KEY`, and the tool that runs is
/// only as trustworthy as `PATH`. Runs from [`probe_dir`], and is killed
/// when the timeout drops the future instead of outliving the report.
async fn run_cmd(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    cmd.args(args).current_dir(probe_dir()?);
    let result = tokio::time::timeout(
        CHECK_TIMEOUT,
        crate::tools::process_guard::output_in_process_group(&mut cmd),
    )
    .await
    .ok()?
    .ok()?;

    if !result.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&result.stdout);
    let trimmed_stdout = stdout.trim();
    if !trimmed_stdout.is_empty() {
        Some(trimmed_stdout.to_string())
    } else {
        // Some tools print version to stderr even on exit 0 (e.g. java -version)
        let stderr = String::from_utf8_lossy(&result.stderr);
        Some(stderr.trim().to_string())
    }
}

/// Extract a version-like string from output (first token matching semver-ish).
fn extract_version(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        let cleaned = token.trim_start_matches('v').trim_end_matches(',');
        // Accept tokens that start with a digit and contain at least one dot.
        if cleaned
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
            && cleaned.contains('.')
        {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// Compare two semver-ish version strings — returns true if `actual >= required`.
pub(crate) fn version_at_least(actual: &str, required: &str) -> bool {
    fn parts(s: &str) -> Vec<u64> {
        s.split('.')
            .map(|x| {
                x.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .filter_map(|x| x.parse::<u64>().ok())
            .collect()
    }
    let a = parts(actual);
    let r = parts(required);
    for i in 0..r.len().max(a.len()) {
        let av = a.get(i).copied().unwrap_or(0);
        let rv = r.get(i).copied().unwrap_or(0);
        if av > rv {
            return true;
        }
        if av < rv {
            return false;
        }
    }
    true
}

/// Suggest a per-OS install command for a missing binary.
///
/// Returns a single human-readable line; the caller prefixes "How to fix: ".
pub(crate) fn install_hint_for(_name: &str, programs: &[&str]) -> Option<String> {
    let primary = programs.first().copied().unwrap_or("");

    let s: Option<&'static str> = match primary {
        "rustc" | "cargo" => Some(
            "Install via rustup: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`",
        ),
        "git" => {
            if cfg!(target_os = "linux") {
                Some("Linux: `sudo apt install git` (Debian/Ubuntu) / `sudo dnf install git` (Fedora) / `sudo pacman -S git` (Arch)")
            } else if cfg!(target_os = "macos") {
                Some("macOS: `brew install git` or install Xcode Command Line Tools (`xcode-select --install`)")
            } else {
                Some("Windows: install Git for Windows from https://git-scm.com/download/win")
            }
        }
        "wmctrl" => Some(
            "Linux: `sudo apt install wmctrl` (Debian/Ubuntu) / `sudo dnf install wmctrl` (Fedora) / `sudo pacman -S wmctrl` (Arch)",
        ),
        "xdotool" => Some(
            "Linux: `sudo apt install xdotool` (Debian/Ubuntu) / `sudo dnf install xdotool` (Fedora) / `sudo pacman -S xdotool` (Arch)",
        ),
        "osascript" => Some(
            "macOS only — ships with the OS. If missing, your install is broken; reinstall macOS tools.",
        ),
        "powershell" | "pwsh" => Some(
            "Windows: PowerShell ships with Windows 7+. Install PowerShell 7 with `winget install --id Microsoft.Powershell`.",
        ),
        "docker" => Some(
            "Install Docker Desktop (https://docker.com) or `sudo apt install docker.io` on Linux.",
        ),
        "node" | "nodejs" => Some(
            "Install Node.js LTS: https://nodejs.org or use a version manager (`nvm`, `fnm`).",
        ),
        "python3" | "python" => Some(
            "Install Python 3 from https://python.org or your distro: `sudo apt install python3`.",
        ),
        _ => None,
    };

    s.map(|x| x.to_string())
}

/// Check a tool by running `program --version` (or custom args).
async fn check_tool(
    name: &str,
    category: Category,
    required: bool,
    programs: &[&str],
    version_args: &[&str],
) -> DoctorCheck {
    let fix_hint = install_hint_for(name, programs);
    for program in programs {
        if let Some(output) = run_cmd(program, version_args).await {
            let version = extract_version(&output);
            return DoctorCheck {
                name: name.to_string(),
                category,
                status: CheckStatus::Ok,
                version,
                message: format!("Found: {}", output.lines().next().unwrap_or(&output)),
                fix_hint: None,
            };
        }
    }
    DoctorCheck {
        name: name.to_string(),
        category,
        status: if required {
            CheckStatus::Missing
        } else {
            CheckStatus::Warning
        },
        version: None,
        message: if required {
            format!(
                "REQUIRED — install {}",
                programs
                    .iter()
                    .map(|s| format!("`{}`", s))
                    .collect::<Vec<_>>()
                    .join(" or ")
            )
        } else {
            "Not found (optional)".to_string()
        },
        fix_hint,
    }
}

/// Check a tool that uses `npx --no-install <tool> --version`.
async fn check_npx_tool(name: &str, category: Category, tool: &str) -> DoctorCheck {
    if let Some(output) = run_cmd("npx", &["--no-install", tool, "--version"]).await {
        let version = extract_version(&output);
        return DoctorCheck {
            name: name.to_string(),
            category,
            status: CheckStatus::Ok,
            version,
            message: format!("Found: {}", output.lines().next().unwrap_or(&output)),
            fix_hint: None,
        };
    }
    DoctorCheck {
        name: name.to_string(),
        category,
        status: CheckStatus::Warning,
        version: None,
        message: "Not found (optional)".to_string(),
        fix_hint: Some(format!(
            "Install Node.js, then `npm install -g {}` (or invoke via `npx {}`).",
            tool, tool
        )),
    }
}

// ---------------------------------------------------------------------------
// macOS accessibility check
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
async fn check_accessibility() -> DoctorCheck {
    // osascript returns 0 if system events are accessible
    let result = run_cmd(
        "osascript",
        &[
            "-e",
            "tell application \"System Events\" to return name of first process",
        ],
    )
    .await;
    match result {
        Some(_) => DoctorCheck {
            name: "Accessibility (macOS)".to_string(),
            category: Category::ComputerControl,
            status: CheckStatus::Ok,
            version: None,
            message: "Accessibility permissions granted".to_string(),
            fix_hint: None,
        },
        None => DoctorCheck {
            name: "Accessibility (macOS)".to_string(),
            category: Category::ComputerControl,
            status: CheckStatus::Warning,
            version: None,
            message: "Accessibility permissions not granted — needed for computer control"
                .to_string(),
            fix_hint: Some(
                "System Settings → Privacy & Security → Accessibility → enable your terminal/IDE."
                    .to_string(),
            ),
        },
    }
}

#[cfg(not(target_os = "macos"))]
async fn check_accessibility() -> DoctorCheck {
    DoctorCheck {
        name: "Accessibility".to_string(),
        category: Category::ComputerControl,
        status: CheckStatus::Ok,
        version: None,
        message: "Not applicable on this platform".to_string(),
        fix_hint: None,
    }
}

// ---------------------------------------------------------------------------
// xcap crate availability check
// ---------------------------------------------------------------------------

async fn check_xcap() -> DoctorCheck {
    let backend = tokio::task::spawn_blocking(crate::computer::ScreenCapture::available_backend)
        .await
        .ok()
        .flatten();

    if let Some(backend) = backend {
        DoctorCheck {
            name: format!("screen capture ({})", backend.doctor_name()),
            category: Category::ComputerControl,
            status: CheckStatus::Ok,
            version: None,
            message: backend.doctor_message().to_string(),
            fix_hint: None,
        }
    } else {
        DoctorCheck {
            name: "screen capture".to_string(),
            category: Category::ComputerControl,
            status: CheckStatus::Warning,
            version: None,
            message: "Screen capture unavailable — check display server / permissions".to_string(),
            fix_hint: Some(
                "Linux: ensure X11 or Wayland is running. macOS: grant Screen Recording in System Settings → Privacy & Security."
                    .to_string(),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Platform-specific binary checks
// ---------------------------------------------------------------------------

/// Per-OS GUI / window-management binary checks.
fn platform_checks() -> Vec<CheckFut> {
    #[cfg(target_os = "linux")]
    {
        vec![
            ck("wmctrl", Category::Platform, false, &["wmctrl"], &["-h"]),
            ck(
                "xdotool",
                Category::Platform,
                false,
                &["xdotool"],
                &["--version"],
            ),
        ]
    }

    #[cfg(target_os = "macos")]
    {
        vec![ck(
            "osascript",
            Category::Platform,
            false,
            &["osascript"],
            &["-e", "return 1"],
        )]
    }

    #[cfg(target_os = "windows")]
    {
        vec![ck(
            "powershell",
            Category::Platform,
            true,
            &["powershell", "pwsh"],
            &["-Command", "$PSVersionTable.PSVersion.ToString()"],
        )]
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Vec::new()
    }
}

/// Note explicitly stating Windows GUI tools are not supported on this platform.
#[cfg(target_os = "windows")]
fn windows_gui_note() -> DoctorCheck {
    DoctorCheck {
        name: "GUI computer-control tools".to_string(),
        category: Category::Platform,
        status: CheckStatus::Warning,
        version: None,
        message: "GUI window management (wmctrl/xdotool/osascript) is not supported on Windows"
            .to_string(),
        fix_hint: Some(
            "Use the Linux or macOS port for full computer-control. Selfware core features still work on Windows."
                .to_string(),
        ),
    }
}

// ---------------------------------------------------------------------------
// Rust MSRV check
// ---------------------------------------------------------------------------

/// Name of the MSRV check: what it compares, spelled out. It was
/// "rustc MSRV (1.96.0)" — the installed version, which read as the MSRV.
pub const MSRV_CHECK_NAME: &str = "rustc vs selfware MSRV (minimum supported Rust)";

/// Check that the installed `rustc` meets the project MSRV.
async fn check_msrv() -> DoctorCheck {
    let output = run_cmd("rustc", &["--version"]).await;
    match output {
        None => DoctorCheck {
            name: MSRV_CHECK_NAME.to_string(),
            category: Category::Core,
            status: CheckStatus::Missing,
            version: None,
            message: format!("rustc not found (MSRV >= {})", MSRV),
            fix_hint: Some(
                "Install Rust via rustup: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`"
                    .to_string(),
            ),
        },
        Some(out) => match extract_version(&out) {
            Some(v) if version_at_least(&v, MSRV) => DoctorCheck {
                name: MSRV_CHECK_NAME.to_string(),
                category: Category::Core,
                status: CheckStatus::Ok,
                // Shown as "(installed >= required)": the bare installed
                // version next to "MSRV" read as if it WERE the MSRV.
                version: Some(format!("{v} >= {MSRV}")),
                message: format!("rustc {} satisfies MSRV >= {}", v, MSRV),
                fix_hint: None,
            },
            Some(v) => DoctorCheck {
                name: MSRV_CHECK_NAME.to_string(),
                category: Category::Core,
                status: CheckStatus::Warning,
                version: Some(v.clone()),
                message: format!("rustc {} is below project MSRV {}", v, MSRV),
                fix_hint: Some(format!(
                    "Update Rust: `rustup update stable` (need >= {}).",
                    MSRV
                )),
            },
            None => DoctorCheck {
                name: MSRV_CHECK_NAME.to_string(),
                category: Category::Core,
                status: CheckStatus::Warning,
                version: None,
                message: "Could not parse rustc version".to_string(),
                fix_hint: None,
            },
        },
    }
}

// ---------------------------------------------------------------------------
// Selfware log health check (surfaces observability::log_analysis)
// ---------------------------------------------------------------------------

/// Directory where telemetry writes the daily-rolled `selfware.log` files
/// (kept in sync with the file appender in `observability::telemetry`).
#[cfg(feature = "log-analysis")]
fn selfware_log_dir() -> std::path::PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("selfware")
        .join("logs")
}

/// Locate the newest selfware log file in `dir`. The daily rolling appender
/// names files `selfware.log.YYYY-MM-DD`; a plain `*.log` extension is also
/// accepted.
#[cfg(feature = "log-analysis")]
fn newest_log_file(dir: &Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|p| {
            p.symlink_metadata()
                .map(|m| m.file_type().is_file() && !m.file_type().is_symlink())
                .unwrap_or(false)
                && p.file_name()
                    .map(|n| {
                        let n = n.to_string_lossy();
                        n.starts_with("selfware.log") || n.ends_with(".log")
                    })
                    .unwrap_or(false)
        })
        .max_by_key(|p| {
            p.symlink_metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        })
}

/// Count error-level entries and anomalies in a log file (last `max_lines`
/// lines). Reads at most the trailing 512 KiB so multi-megabyte log files do
/// not cause unbounded allocations during `selfware doctor`.
/// Returns `None` when the file can't be read — doctor treats that as
/// "no logs yet", not a failure.
#[cfg(feature = "log-analysis")]
fn analyze_log_file(path: &Path, max_lines: usize) -> Option<(usize, u64)> {
    use crate::observability::log_analysis::{LogAnalyzer, LogFormat};
    use std::io::{Read, Seek, SeekFrom};

    const MAX_LOG_TAIL_BYTES: u64 = 512 * 1024;
    let meta = path.symlink_metadata().ok()?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return None;
    }
    let mut open_opts = std::fs::OpenOptions::new();
    open_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = open_opts.open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let skip_partial_first_line = if file_len > MAX_LOG_TAIL_BYTES {
        file.seek(SeekFrom::End(-(MAX_LOG_TAIL_BYTES as i64)))
            .ok()?;
        true
    } else {
        false
    };
    let mut buf = Vec::with_capacity((file_len.min(MAX_LOG_TAIL_BYTES)) as usize);
    file.read_to_end(&mut buf).ok()?;
    let content = String::from_utf8_lossy(&buf);
    let mut lines_iter = content.lines();
    if skip_partial_first_line {
        let _ = lines_iter.next();
    }

    let analyzer = LogAnalyzer::new(LogFormat::Plain);
    let mut errors = 0usize;
    for line in lines_iter
        .rev()
        .take(max_lines)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if let Some(entry) = analyzer.process_line(line) {
            if entry.level.is_error() {
                errors += 1;
            }
        }
    }
    let summary = analyzer.summary();
    Some((errors, summary.anomalies.anomalies_detected))
}

/// Analyze the newest selfware log file for recent error lines and anomalies.
#[cfg(feature = "log-analysis")]
fn check_log_health() -> DoctorCheck {
    let no_logs = || DoctorCheck {
        name: "selfware log health".to_string(),
        category: Category::Core,
        status: CheckStatus::Ok,
        version: None,
        message: "no logs yet".to_string(),
        fix_hint: None,
    };

    let Some(path) = newest_log_file(&selfware_log_dir()) else {
        return no_logs();
    };
    let Some((errors, anomalies)) = analyze_log_file(&path, 500) else {
        return no_logs();
    };

    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    if errors > 0 {
        DoctorCheck {
            name: "selfware log health".to_string(),
            category: Category::Core,
            status: CheckStatus::Warning,
            version: None,
            message: format!(
                "{} error lines, {} anomalies in {}",
                errors, anomalies, file
            ),
            fix_hint: Some(format!(
                "Review recent errors: `tail -n 500 {}`",
                path.display()
            )),
        }
    } else {
        DoctorCheck {
            name: "selfware log health".to_string(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: None,
            message: format!(
                "{} error lines, {} anomalies in {}",
                errors, anomalies, file
            ),
            fix_hint: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Configuration sanity checks
// ---------------------------------------------------------------------------

/// Run sanity checks against a loaded `Config`. Pure (no I/O against the LLM).
///
/// Verifies that:
///   * the configured endpoint URL parses,
///   * `allowed_paths` glob roots resolve to existing directories
///     (or contain a glob — in which case we accept the literal prefix),
///   * an api_key is present when the endpoint looks remote.
pub fn config_checks(config: &crate::config::Config) -> Vec<DoctorCheck> {
    let mut out = Vec::new();

    // Which config file is in effect — the single most useful piece of
    // provenance when debugging "why is my config ignored". Flags the
    // cwd-shadows-global trap explicitly.
    match config.loaded_config_path() {
        Some(path) => {
            let layered_home = config.layered_home_config_path();
            let home_config = dirs::home_dir().map(|h| h.join(".config/selfware/config.toml"));
            let shadows_global = layered_home.is_none()
                && path.file_name() == Some(std::ffi::OsStr::new("selfware.toml"))
                && home_config.as_ref().map(|h| h.is_file()).unwrap_or(false)
                && Some(path) != home_config.as_deref();
            let shown = if let Some(h) = layered_home {
                format!(
                    "{} (untrusted, over {})",
                    crate::config::display_config_path(path),
                    crate::config::display_config_path(h)
                )
            } else if shadows_global {
                format!(
                    "{} (shadowing {})",
                    crate::config::display_config_path(path),
                    home_config
                        .as_deref()
                        .map(crate::config::display_config_path)
                        .unwrap_or_default()
                )
            } else {
                crate::config::display_config_path(path)
            };
            // The path rides in `version` so the [PASS] line shows it: this
            // row is the ONE place doctor names the config file (the
            // loader's startup line is suppressed for doctor).
            out.push(DoctorCheck {
                name: "config file".to_string(),
                category: Category::Configuration,
                status: CheckStatus::Ok,
                version: Some(shown.clone()),
                message: shown,
                fix_hint: None,
            });
        }
        None => out.push(DoctorCheck {
            name: "config file".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Ok,
            version: Some("none found — built-in defaults".to_string()),
            message: "none found — using built-in defaults".to_string(),
            fix_hint: Some(
                "Run `selfware init` to create a config, or write ~/.config/selfware/config.toml."
                    .to_string(),
            ),
        }),
    }

    // Endpoint URL parses and uses an HTTP(S) scheme with a host.
    let redacted_endpoint = crate::config::redact_endpoint(&config.endpoint);
    match url::Url::parse(&config.endpoint) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => {
            out.push(DoctorCheck {
                name: "endpoint URL".to_string(),
                category: Category::Configuration,
                status: CheckStatus::Ok,
                version: None,
                message: format!(
                    "{} (host: {})",
                    redacted_endpoint,
                    u.host_str().unwrap_or("?")
                ),
                fix_hint: None,
            });
        }
        Ok(u) => out.push(DoctorCheck {
            name: "endpoint URL".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!(
                "unsupported endpoint `{}` (scheme `{}` must be http or https with a host)",
                redacted_endpoint,
                u.scheme()
            ),
            fix_hint: Some(
                "Set a valid http(s) URL in selfware.toml `endpoint = \"http://127.0.0.1:8000/v1\"`."
                    .to_string(),
            ),
        }),
        Err(e) => out.push(DoctorCheck {
            name: "endpoint URL".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!("invalid endpoint `{}` ({})", redacted_endpoint, e),
            fix_hint: Some(
                "Set a valid URL in selfware.toml `endpoint = \"http://127.0.0.1:8000/v1\"`."
                    .to_string(),
            ),
        }),
    }

    // allowed_paths glob roots exist
    let mut bad_roots: Vec<String> = Vec::new();
    for raw in &config.safety.allowed_paths {
        let root = glob_root(raw);
        if root.is_empty() {
            continue; // pure relative-like patterns ("**") — skip
        }
        let p = Path::new(&root);
        if !p.exists() {
            bad_roots.push(raw.clone());
        }
    }
    if bad_roots.is_empty() {
        out.push(DoctorCheck {
            name: "allowed_paths roots".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Ok,
            version: None,
            message: format!(
                "{} entr{} resolve",
                config.safety.allowed_paths.len(),
                if config.safety.allowed_paths.len() == 1 {
                    "y"
                } else {
                    "ies"
                }
            ),
            fix_hint: None,
        });
    } else {
        out.push(DoctorCheck {
            name: "allowed_paths roots".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Warning,
            version: None,
            message: format!("missing root(s): {}", bad_roots.join(", ")),
            fix_hint: Some(
                "Edit selfware.toml `[safety] allowed_paths` to point at directories that exist."
                    .to_string(),
            ),
        });
    }

    // api_key required for remote endpoints. One source of truth with the
    // loader (`config::is_local_endpoint` / `config::is_keyless_endpoint`,
    // URL-parsed, userinfo-spoof safe); the doctor additionally accepts a
    // private-LAN IPv4 host (LM Studio / llama.cpp on another machine).
    // The old substring matcher took `http://localhost.evil.com` and
    // `http://10.example.com` for local (review, 0.9.1).
    let looks_local = endpoint_is_local_or_lan(&config.endpoint);
    let is_keyless_default = crate::config::is_keyless_endpoint(&config.endpoint);
    if config.api_key.is_none() && !looks_local && !is_keyless_default {
        out.push(DoctorCheck {
            name: "api_key".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: "endpoint appears remote but no api_key is set".to_string(),
            fix_hint: Some(
                "Set `SELFWARE_API_KEY=...` in your environment, or `api_key = \"...\"` in selfware.toml."
                    .to_string(),
            ),
        });
    } else if let Err(e) = crate::config::api_key::assert_credential_endpoint_safe(
        &config.endpoint,
        config.api_key.is_some(),
    ) {
        out.push(DoctorCheck {
            name: "api_key".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: e.to_string(),
            fix_hint: Some(
                "Use an https:// endpoint, remove URL userinfo, or set SELFWARE_ALLOW_PLAINTEXT_REMOTE=1 if intentional."
                    .to_string(),
            ),
        });
    } else {
        out.push(DoctorCheck {
            name: "api_key".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Ok,
            version: None,
            message: if config.api_key.is_some() {
                "api_key present".to_string()
            } else if is_keyless_default {
                "api_key not set (keyless selfware endpoint — OK)".to_string()
            } else {
                "api_key not set (endpoint is local — OK)".to_string()
            },
            fix_hint: None,
        });
    }

    out
}

/// Whether an endpoint needs no API key for the doctor's purposes: loopback
/// (`config::is_local_endpoint`) or a private-LAN IPv4 host, parsed from the
/// URL (never a substring match; userinfo is refused like the loader does).
fn endpoint_is_local_or_lan(endpoint: &str) -> bool {
    if crate::config::is_local_endpoint(endpoint) {
        return true;
    }
    let Ok(url) = url::Url::parse(endpoint) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_private())
}

/// Strip glob metacharacters from a pattern, returning the literal directory
/// prefix. Examples:
///   `./**`              -> `.`
///   `/srv/foo/**/*.rs`  -> `/srv/foo`
///   `~/code/*`          -> `~/code` (caller may expand `~`)
///   `**`                -> ``
pub(crate) fn glob_root(pattern: &str) -> String {
    let expanded = if pattern == "~" {
        if let Some(home) = dirs::home_dir() {
            home.to_string_lossy().into_owned()
        } else {
            pattern.to_string()
        }
    } else if let Some(rest) = pattern.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            home.join(rest).to_string_lossy().into_owned()
        } else {
            pattern.to_string()
        }
    } else {
        pattern.to_string()
    };

    let normalized = expanded.replace('\\', "/");
    let mut root = String::new();
    let starts_abs = normalized.starts_with('/');
    let segments: Vec<&str> = normalized.split('/').collect();
    for (i, seg) in segments.iter().enumerate() {
        if seg.contains('*') || seg.contains('?') || seg.contains('[') {
            break;
        }
        if i == 0 {
            if starts_abs {
                // first segment after leading '/' is empty — emit a single '/'
                root.push('/');
            } else {
                root.push_str(seg);
            }
            continue;
        }
        // For non-leading segments: separator is needed unless we already end in '/'
        if !root.ends_with('/') {
            root.push('/');
        }
        root.push_str(seg);
    }
    root
}

// ---------------------------------------------------------------------------
// Main doctor runner
// ---------------------------------------------------------------------------

/// Helper: wrap `check_tool` in a `CheckFut`.
fn ck(
    name: &'static str,
    category: Category,
    required: bool,
    programs: &'static [&'static str],
    version_args: &'static [&'static str],
) -> CheckFut {
    Box::pin(check_tool(name, category, required, programs, version_args))
}

/// Run the diagnostic checks for the current workspace: optional
/// toolchains only for the languages detected in it (see
/// [`run_doctor_scoped`]).
pub async fn run_doctor(config_path: Option<&str>) -> DoctorReport {
    run_doctor_scoped(config_path, false).await
}

/// Run all diagnostic checks and return a report. With `all = false`,
/// optional checks for languages not detected in the current directory are
/// left out and counted in `skipped_other_languages`.
pub async fn run_doctor_scoped(config_path: Option<&str>, all: bool) -> DoctorReport {
    // We group checks by category and run each category in parallel.
    // Within each category, checks also run in parallel via join_all.
    // All futures are boxed via `ck()` so they share a single type.

    let core: Vec<CheckFut> = vec![
        ck("rustc", Category::Core, true, &["rustc"], &["--version"]),
        ck("cargo", Category::Core, true, &["cargo"], &["--version"]),
        ck("git", Category::Core, true, &["git"], &["--version"]),
        Box::pin(check_msrv()),
        #[cfg(feature = "log-analysis")]
        Box::pin(async move { check_log_health() }),
    ];

    let platform: Vec<CheckFut> = platform_checks();

    let languages: Vec<CheckFut> = vec![
        ck(
            "node",
            Category::Languages,
            false,
            &["node", "nodejs"],
            &["--version"],
        ),
        ck("npm", Category::Languages, false, &["npm"], &["--version"]),
        ck(
            "python",
            Category::Languages,
            false,
            &["python3", "python"],
            &["--version"],
        ),
        ck(
            "pip",
            Category::Languages,
            false,
            &["pip3", "pip"],
            &["--version"],
        ),
        ck("go", Category::Languages, false, &["go"], &["version"]),
    ];

    let rust_tools: Vec<CheckFut> = vec![
        ck(
            "cargo-clippy",
            Category::RustTools,
            false,
            &["cargo"],
            &["clippy", "--version"],
        ),
        ck(
            "cargo-fmt",
            Category::RustTools,
            false,
            &["cargo"],
            &["fmt", "--version"],
        ),
        ck(
            "cargo-tarpaulin",
            Category::RustTools,
            false,
            &["cargo"],
            &["tarpaulin", "--version"],
        ),
    ];

    let python_tools: Vec<CheckFut> = vec![
        ck(
            "ruff",
            Category::PythonTools,
            false,
            &["ruff"],
            &["--version"],
        ),
        ck(
            "mypy",
            Category::PythonTools,
            false,
            &["mypy"],
            &["--version"],
        ),
        ck(
            "pytest",
            Category::PythonTools,
            false,
            &["pytest"],
            &["--version"],
        ),
        ck(
            "black",
            Category::PythonTools,
            false,
            &["black"],
            &["--version"],
        ),
        ck(
            "bandit",
            Category::PythonTools,
            false,
            &["bandit"],
            &["--version"],
        ),
    ];

    let node_tools: Vec<CheckFut> = vec![
        ck(
            "npx",
            Category::NodeTools,
            false,
            &["npx", "npx.cmd"],
            &["--version"],
        ),
        ck(
            "eslint",
            Category::NodeTools,
            false,
            &["eslint", "eslint.cmd"],
            &["--version"],
        ),
        ck(
            "prettier",
            Category::NodeTools,
            false,
            &["prettier", "prettier.cmd"],
            &["--version"],
        ),
        ck(
            "tsc",
            Category::NodeTools,
            false,
            &["tsc", "tsc.cmd"],
            &["--version"],
        ),
        ck(
            "vitest",
            Category::NodeTools,
            false,
            &["vitest", "vitest.cmd"],
            &["--version"],
        ),
    ];

    const GO_NULL_ARGS: &[&str] = if cfg!(windows) {
        &["-e", "NUL"]
    } else {
        &["-e", "/dev/null"]
    };
    let go_tools: Vec<CheckFut> = vec![
        ck(
            "golangci-lint",
            Category::GoTools,
            false,
            &["golangci-lint"],
            &["--version"],
        ),
        ck("gofmt", Category::GoTools, false, &["gofmt"], GO_NULL_ARGS),
    ];

    let container: Vec<CheckFut> = vec![
        ck(
            "docker",
            Category::ContainerTools,
            false,
            &["docker"],
            &["--version"],
        ),
        ck(
            "docker-compose",
            Category::ContainerTools,
            false,
            &["docker-compose"],
            &["--version"],
        ),
    ];

    let security: Vec<CheckFut> = vec![
        ck(
            "cargo-audit",
            Category::Security,
            false,
            &["cargo"],
            &["audit", "--version"],
        ),
        ck(
            "safety",
            Category::Security,
            false,
            &["safety"],
            &["--version"],
        ),
    ];

    let computer: Vec<CheckFut> = vec![
        ck(
            "ImageMagick",
            Category::ComputerControl,
            false,
            &["convert"],
            &["--version"],
        ),
        ck(
            "ffmpeg",
            Category::ComputerControl,
            false,
            &["ffmpeg"],
            &["-version"],
        ),
    ];

    let browser: Vec<CheckFut> = vec![
        ck(
            "chromium/chrome",
            Category::BrowserAutomation,
            false,
            &["chromium", "google-chrome", "chrome", "chromium-browser"],
            &["--version"],
        ),
        Box::pin(check_npx_tool(
            "playwright",
            Category::BrowserAutomation,
            "playwright",
        )),
    ];

    // Run all categories concurrently
    let (
        core_results,
        platform_results,
        lang_results,
        rust_results,
        py_results,
        node_results,
        go_results,
        container_results,
        security_results,
        computer_base,
        browser_results,
        xcap_result,
        accessibility_result,
    ) = tokio::join!(
        join_all(core),
        join_all(platform),
        join_all(languages),
        join_all(rust_tools),
        join_all(python_tools),
        join_all(node_tools),
        join_all(go_tools),
        join_all(container),
        join_all(security),
        join_all(computer),
        join_all(browser),
        check_xcap(),
        check_accessibility(),
    );

    // Also check `docker compose` (v2 plugin) if docker-compose was missing
    let mut container_checks: Vec<DoctorCheck> = container_results;
    {
        let dc_missing = container_checks
            .iter()
            .find(|c| c.name == "docker-compose")
            .map(|c| c.status != CheckStatus::Ok)
            .unwrap_or(true);
        if dc_missing {
            // Try `docker compose version` (v2 plugin)
            if let Some(output) = run_cmd("docker", &["compose", "version"]).await {
                let version = extract_version(&output);
                if let Some(existing) = container_checks
                    .iter_mut()
                    .find(|c| c.name == "docker-compose")
                {
                    existing.status = CheckStatus::Ok;
                    existing.version = version;
                    existing.message =
                        format!("Found: {}", output.lines().next().unwrap_or(&output));
                    existing.name = "docker compose (v2)".to_string();
                    existing.fix_hint = None;
                }
            }
        }
    }

    // Assemble all checks in category order.
    let mut checks = Vec::new();
    checks.extend(core_results);
    checks.extend(platform_results);
    #[cfg(target_os = "windows")]
    {
        checks.push(windows_gui_note());
    }
    // Best-effort: load and validate the user's config. The "config file"
    // row below reports the path, so the loader's own `config:` line is
    // held back (it also leaked into the REPL on `/doctor`).
    let line_was_suppressed = crate::config::config_line_suppressed();
    crate::config::set_config_line_suppressed(true);
    let loaded = crate::config::Config::load(config_path);
    crate::config::set_config_line_suppressed(line_was_suppressed);
    match loaded {
        Ok(cfg) => checks.extend(config_checks(&cfg)),
        Err(e) => checks.push(DoctorCheck {
            name: "config load".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!("could not load selfware.toml: {}", e),
            fix_hint: Some(
                "Run `selfware init`, or copy `selfware.example.toml` → `selfware.toml`."
                    .to_string(),
            ),
        }),
    }
    checks.extend(lang_results);
    checks.extend(rust_results);
    checks.extend(py_results);
    checks.extend(node_results);
    checks.extend(go_results);
    checks.extend(computer_base);
    checks.push(xcap_result);
    checks.push(accessibility_result);
    checks.extend(container_checks);
    checks.extend(browser_results);
    checks.extend(security_results);

    let languages = std::env::current_dir()
        .map(|d| detect_project_languages(&d))
        .unwrap_or_default();
    let (checks, skipped_other_languages) = scope_checks_to_languages(checks, &languages, all);

    // Determine overall health.
    let has_missing = checks.iter().any(|c| c.status == CheckStatus::Missing);
    let has_warning = checks.iter().any(|c| c.status == CheckStatus::Warning);
    let health = if has_missing {
        OverallHealth::Broken
    } else if has_warning {
        OverallHealth::Degraded
    } else {
        OverallHealth::Healthy
    };

    DoctorReport {
        checks,
        health,
        languages,
        skipped_other_languages,
    }
}

// ---------------------------------------------------------------------------
// Pretty-printing
// ---------------------------------------------------------------------------

impl DoctorReport {
    /// Process exit code: `0` if no FAIL (Missing) status, `1` otherwise.
    pub fn exit_code(&self) -> i32 {
        if self.checks.iter().any(|c| c.status == CheckStatus::Missing) {
            1
        } else {
            0
        }
    }

    /// Print a nicely formatted, colored report to stdout, using the unified
    /// `[PASS] / [WARN] / [FAIL]` tag format with per-FAIL "How to fix:" hints.
    pub fn print(&self) {
        println!();
        println!(
            "{}",
            "  Selfware Doctor — System Diagnostics".bold().underline()
        );
        println!();

        // Group by category, preserving insertion order.
        let mut current_category: Option<&Category> = None;

        for check in &self.checks {
            if current_category != Some(&check.category) {
                if current_category.is_some() {
                    println!(); // blank line between categories
                }
                current_category = Some(&check.category);
                println!("  {}:", check.category.to_string().bold());
            }

            let (tag, line) = match check.status {
                CheckStatus::Ok => {
                    let ver = check
                        .version
                        .as_deref()
                        .map(|v| format!(" ({})", v))
                        .unwrap_or_default();
                    (
                        "[PASS]".green().bold().to_string(),
                        format!("{}{}", check.name, ver).green().to_string(),
                    )
                }
                CheckStatus::Warning => (
                    "[WARN]".yellow().bold().to_string(),
                    format!("{} — {}", check.name, check.message)
                        .yellow()
                        .to_string(),
                ),
                CheckStatus::Missing => (
                    "[FAIL]".red().bold().to_string(),
                    format!("{} — {}", check.name, check.message)
                        .red()
                        .to_string(),
                ),
            };

            println!("  {} {}", tag, line);
            // Show "How to fix:" beneath FAIL/WARN entries.
            if check.status != CheckStatus::Ok {
                if let Some(hint) = &check.fix_hint {
                    println!("         {} {}", "How to fix:".bold().cyan(), hint);
                }
            }
        }

        if self.skipped_other_languages > 0 {
            let project = if self.languages.is_empty() {
                "none detected".to_string()
            } else {
                self.languages
                    .iter()
                    .map(|l| l.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!();
            println!(
                "  {}",
                format!(
                    "{} optional tools for other languages not checked (workspace languages: {}); use `selfware doctor --all`",
                    self.skipped_other_languages, project
                )
                .dimmed()
            );
        }

        println!();

        // Summary
        let total = self.checks.len();
        let ok_count = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Ok)
            .count();
        let warn_count = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Warning)
            .count();
        let missing_count = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Missing)
            .count();

        let summary_line = format!(
            "  {}/{} checks passed, {} warnings, {} missing",
            ok_count, total, warn_count, missing_count
        );

        match self.health {
            OverallHealth::Healthy => {
                println!("  {}", summary_line.green().bold());
                println!("  {}", "  Status: healthy — all systems go!".green().bold());
            }
            OverallHealth::Degraded => {
                println!("  {}", summary_line.yellow().bold());
                println!(
                    "  {}",
                    "  Status: degraded — some optional tools are missing"
                        .yellow()
                        .bold()
                );
            }
            OverallHealth::Broken => {
                println!("  {}", summary_line.red().bold());
                println!(
                    "  {}",
                    "  Status: broken — required tools are missing!"
                        .red()
                        .bold()
                );

                let missing: Vec<&str> = self
                    .checks
                    .iter()
                    .filter(|c| c.status == CheckStatus::Missing)
                    .map(|c| c.name.as_str())
                    .collect();
                println!();
                println!(
                    "  {}",
                    format!("  Missing required: {}", missing.join(", "))
                        .red()
                        .bold()
                );
            }
        }

        println!();
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../tests/unit/doctor/doctor_test.rs"]
mod tests;
