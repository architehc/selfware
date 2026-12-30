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

/// A boxed future that yields a `DoctorCheck`. Used so we can collect
/// heterogeneous async checks into a single `Vec` for `join_all`.
type CheckFut = Pin<Box<dyn std::future::Future<Output = DoctorCheck> + Send>>;

/// Maximum time to wait for a single tool check (measured after acquiring a probe slot).
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Bound concurrent doctor subprocess probes across the process so `join_all`
/// over ~35 checks never creates a 100-thread fork storm under 2-4 vCPU load.
static DOCTOR_PROBE_SEMAPHORE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

/// Maximum stdout/stderr bytes captured per stream for a doctor `--version` probe.
const DOCTOR_PROBE_MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// PowerShell is an optional platform helper on Windows (`selfware.exe` is a standalone native binary).
#[cfg(any(target_os = "windows", test))]
pub(crate) const WINDOWS_POWERSHELL_REQUIRED: bool = false;

/// Project minimum supported Rust version, sourced from `Cargo.toml`'s
/// `rust-version` field by Cargo.
pub const MSRV: &str = env!("CARGO_PKG_RUST_VERSION");

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Category of a doctor check.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Warning,
    Missing,
}

impl CheckStatus {
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Ok => "pass",
            Self::Warning => "warn",
            Self::Missing => "fail",
        }
    }
}

/// A single diagnostic check result.
#[derive(Debug, Clone, serde::Serialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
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
/// Outcome of a bounded local binary probe (`CT-6`), distinguishing a truly
/// uninstalled binary (`NotFound`) from an installed binary that timed out or
/// exited non-zero (`TimedOut` / `Failed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CmdProbeOutcome {
    Ok(String),
    NotFound,
    TimedOut,
    Failed { status: Option<i32>, detail: String },
}

async fn run_cmd(program: &str, args: &[&str]) -> Option<String> {
    match run_cmd_outcome_with_preserve(program, args, &[]).await {
        CmdProbeOutcome::Ok(out) => Some(out),
        _ => None,
    }
}

async fn run_cmd_outcome(program: &str, args: &[&str]) -> CmdProbeOutcome {
    run_cmd_outcome_with_preserve(program, args, &[]).await
}

async fn run_container_probe_cmd_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    match run_cmd_outcome_with_preserve_and_semaphore(
        program,
        args,
        crate::safety::process_env::CONTAINER_RUNTIME_ENV,
        timeout,
        &DOCTOR_PROBE_SEMAPHORE,
    )
    .await
    {
        CmdProbeOutcome::Ok(out) => Some(out),
        _ => None,
    }
}

tokio::task_local! {
    static DOCTOR_SCOPE_OFFLINE: bool;
}

fn is_doctor_offline_active() -> bool {
    DOCTOR_SCOPE_OFFLINE.try_with(|v| *v).unwrap_or(false)
        || crate::boot::offline_fallback::is_process_offline_mode()
}

async fn run_cmd_outcome_with_preserve(
    program: &str,
    args: &[&str],
    preserve: &[&str],
) -> CmdProbeOutcome {
    run_cmd_outcome_with_preserve_and_semaphore(
        program,
        args,
        preserve,
        CHECK_TIMEOUT,
        &DOCTOR_PROBE_SEMAPHORE,
    )
    .await
}

async fn run_cmd_outcome_with_preserve_and_semaphore(
    program: &str,
    args: &[&str],
    preserve: &[&str],
    timeout: Duration,
    semaphore: &'static tokio::sync::Semaphore,
) -> CmdProbeOutcome {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    if crate::is_shutdown_requested() {
        return CmdProbeOutcome::Failed {
            status: None,
            detail: "probe cancelled by shutdown".to_string(),
        };
    }
    let Some(dir) = probe_dir() else {
        return CmdProbeOutcome::Failed {
            status: None,
            detail: "probe scratch directory unavailable".to_string(),
        };
    };
    let program_owned = program.to_string();
    let args_owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let preserve_owned: Vec<String> = preserve.iter().map(|s| (*s).to_string()).collect();
    let offline_active = is_doctor_offline_active();

    let probe_permit = tokio::select! {
        biased;
        _ = crate::shutdown_requested() => {
            return CmdProbeOutcome::Failed {
                status: None,
                detail: "probe cancelled by shutdown".to_string(),
            };
        }
        permit = semaphore.acquire() => permit.ok(),
    };

    struct CancelProbeOnDrop {
        flag: Arc<AtomicBool>,
        armed: bool,
    }
    impl Drop for CancelProbeOnDrop {
        fn drop(&mut self) {
            if self.armed {
                self.flag.store(true, Ordering::Release);
            }
        }
    }

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut drop_guard = CancelProbeOnDrop {
        flag: Arc::clone(&cancel_flag),
        armed: true,
    };
    let worker_cancel = Arc::clone(&cancel_flag);

    // Move `probe_permit` inside the blocking worker so the concurrency slot is held
    // until `std_output_bounded_in_process_group_cancellable` kills the entire process
    // group AND reaps the leader process on completion, timeout, cancellation, or drop.
    let mut join_handle = tokio::task::spawn_blocking(move || {
        let _held_permit = probe_permit;
        let mut cmd = std::process::Command::new(&program_owned);
        if preserve_owned.is_empty() {
            crate::safety::process_env::sanitize_std_command_env(&mut cmd);
        } else {
            let preserve_refs: Vec<&str> = preserve_owned.iter().map(String::as_str).collect();
            crate::safety::process_env::sanitize_std_command_env_preserve(&mut cmd, &preserve_refs);
        }
        if matches!(
            program_owned.as_str(),
            "rustc" | "cargo" | "rustfmt" | "rust-analyzer" | "rustup"
        ) {
            crate::safety::process_env::pin_std_rustup_toolchain(&mut cmd);
        }
        crate::tools::apply_offline_child_env_std_when(&mut cmd, offline_active);
        cmd.args(&args_owned).current_dir(dir);
        crate::tools::process_guard::std_output_bounded_in_process_group_cancellable(
            &mut cmd,
            timeout,
            DOCTOR_PROBE_MAX_OUTPUT_BYTES,
            &|| worker_cancel.load(Ordering::Acquire) || crate::is_shutdown_requested(),
        )
    });

    let join_res = tokio::select! {
        biased;
        res = &mut join_handle => {
            drop_guard.armed = false;
            res
        }
        _ = crate::shutdown_requested() => {
            cancel_flag.store(true, Ordering::Release);
            drop_guard.armed = false;
            join_handle.await
        }
    };

    let result = match join_res {
        Err(join_err) => {
            return CmdProbeOutcome::Failed {
                status: None,
                detail: format!("probe task failed: {join_err}"),
            };
        }
        Ok(Err(io_err)) if io_err.kind() == std::io::ErrorKind::NotFound => {
            return CmdProbeOutcome::NotFound;
        }
        Ok(Err(io_err)) if io_err.kind() == std::io::ErrorKind::TimedOut => {
            return CmdProbeOutcome::TimedOut;
        }
        Ok(Err(io_err)) if io_err.kind() == std::io::ErrorKind::Interrupted => {
            return CmdProbeOutcome::Failed {
                status: None,
                detail: "probe cancelled by shutdown".to_string(),
            };
        }
        Ok(Err(io_err)) => {
            return CmdProbeOutcome::Failed {
                status: None,
                detail: crate::safety::redact::redact_secrets(&io_err.to_string()).into_owned(),
            };
        }
        Ok(Ok(out)) => out,
    };

    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let stdout = String::from_utf8_lossy(&result.stdout);
        let raw_line = stderr
            .lines()
            .chain(stdout.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("non-zero exit");
        let redacted = crate::safety::redact::redact_secrets(raw_line);
        let preview: String = redacted.chars().take(160).collect();
        return CmdProbeOutcome::Failed {
            status: result.status.code(),
            detail: preview,
        };
    }

    let stdout = String::from_utf8_lossy(&result.stdout);
    let trimmed_stdout = stdout.trim();
    if !trimmed_stdout.is_empty() {
        CmdProbeOutcome::Ok(trimmed_stdout.to_string())
    } else {
        // Some tools print version to stderr even on exit 0 (e.g. java -version)
        let stderr = String::from_utf8_lossy(&result.stderr);
        CmdProbeOutcome::Ok(stderr.trim().to_string())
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
        "docker" => {
            if cfg!(target_os = "macos") {
                Some("macOS: install Docker Desktop (https://docker.com) or `brew install --cask docker`, or use Podman (`brew install podman`).")
            } else if cfg!(target_os = "linux") {
                Some("Linux: `sudo apt install docker.io` (Debian/Ubuntu) / `sudo dnf install docker-ce` (Fedora) or install Podman (`sudo apt install podman`).")
            } else {
                Some("Windows: install Docker Desktop (https://docker.com) or Podman (`winget install RedHat.Podman`).")
            }
        }
        "podman" => {
            if cfg!(target_os = "macos") {
                Some("macOS: `brew install podman && podman machine init && podman machine start`")
            } else if cfg!(target_os = "linux") {
                Some("Linux: `sudo apt install podman` (Debian/Ubuntu) / `sudo dnf install podman` (Fedora) / `sudo pacman -S podman` (Arch)")
            } else {
                Some("Windows: `winget install RedHat.Podman && podman machine init && podman machine start`")
            }
        }
        "docker-compose" => Some(
            "Install Docker Compose v2 plugin (`docker compose`) or standalone `docker-compose`.",
        ),
        "podman-compose" => Some(
            "Use Podman 4.7+ built-in `podman compose`, or install `podman-compose` (`pip install podman-compose` / `brew install podman-compose`).",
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

pub(crate) fn container_daemon_hint(bin: &str) -> String {
    match bin {
        "podman" => {
            if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
                "Start the Podman machine: `podman machine start` (or `podman machine init && podman machine start`).".to_string()
            } else {
                "Ensure rootless/user socket is available (`systemctl --user start podman.socket` or check `podman info`).".to_string()
            }
        }
        _ => {
            if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
                "Start Docker Desktop (or switch to Podman with `SELFWARE_CONTAINER_RUNTIME=podman`).".to_string()
            } else {
                "Start the Docker daemon: `sudo systemctl start docker` (or add your user to the `docker` group).".to_string()
            }
        }
    }
}

pub(crate) fn evaluate_container_runtime_probe(
    name: &str,
    bin: &str,
    version_output: Option<String>,
    info_output: Option<String>,
) -> DoctorCheck {
    match version_output {
        None => DoctorCheck {
            name: name.to_string(),
            category: Category::ContainerTools,
            status: CheckStatus::Warning,
            version: None,
            message: "Not found (optional)".to_string(),
            fix_hint: install_hint_for(name, &[bin]),
        },
        Some(ver_out) => {
            let version = extract_version(&ver_out);
            let first_line = ver_out.lines().next().unwrap_or(&ver_out);
            match info_output {
                Some(_) => DoctorCheck {
                    name: name.to_string(),
                    category: Category::ContainerTools,
                    status: CheckStatus::Ok,
                    version,
                    message: format!("Found: {first_line} (daemon responsive)"),
                    fix_hint: None,
                },
                None => DoctorCheck {
                    name: name.to_string(),
                    category: Category::ContainerTools,
                    status: CheckStatus::Warning,
                    version,
                    message: format!(
                        "CLI found ({first_line}), but daemon/machine is not responsive"
                    ),
                    fix_hint: Some(container_daemon_hint(bin)),
                },
            }
        }
    }
}

async fn check_container_runtime(name: &str, bin: &str) -> DoctorCheck {
    // Keep daemon `info` probe bounded to 2s so an installed `docker` CLI with
    // Docker Desktop stopped never stalls `selfware doctor` for 15+ seconds.
    const CONTAINER_DAEMON_INFO_TIMEOUT: Duration = Duration::from_secs(2);
    let version_output =
        run_container_probe_cmd_with_timeout(bin, &["--version"], CONTAINER_DAEMON_INFO_TIMEOUT)
            .await;
    let info_output = if version_output.is_some() {
        run_container_probe_cmd_with_timeout(bin, &["info"], CONTAINER_DAEMON_INFO_TIMEOUT).await
    } else {
        None
    };
    evaluate_container_runtime_probe(name, bin, version_output, info_output)
}

async fn check_container_compose(
    name: &str,
    primary: (&str, &[&str]),
    fallback_name: &str,
    fallback: (&str, &[&str]),
    hint_key: &str,
) -> DoctorCheck {
    const COMPOSE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
    if let Some(output) =
        run_container_probe_cmd_with_timeout(primary.0, primary.1, COMPOSE_PROBE_TIMEOUT).await
    {
        return DoctorCheck {
            name: name.to_string(),
            category: Category::ContainerTools,
            status: CheckStatus::Ok,
            version: extract_version(&output),
            message: format!("Found: {}", output.lines().next().unwrap_or(&output)),
            fix_hint: None,
        };
    }
    if let Some(output) =
        run_container_probe_cmd_with_timeout(fallback.0, fallback.1, COMPOSE_PROBE_TIMEOUT).await
    {
        return DoctorCheck {
            name: fallback_name.to_string(),
            category: Category::ContainerTools,
            status: CheckStatus::Ok,
            version: extract_version(&output),
            message: format!("Found: {}", output.lines().next().unwrap_or(&output)),
            fix_hint: None,
        };
    }
    DoctorCheck {
        name: fallback_name.to_string(),
        category: Category::ContainerTools,
        status: CheckStatus::Warning,
        version: None,
        message: "Not found (optional)".to_string(),
        fix_hint: install_hint_for(hint_key, &[hint_key]),
    }
}

/// Check a tool by running `program --version` (or custom args).
async fn check_tool(
    name: &str,
    category: Category,
    required: bool,
    programs: &[&str],
    version_args: &[&str],
) -> DoctorCheck {
    let mut first_failure: Option<(&str, CmdProbeOutcome)> = None;
    for program in programs {
        match run_cmd_outcome(program, version_args).await {
            CmdProbeOutcome::Ok(output) => {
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
            CmdProbeOutcome::NotFound => {}
            failure @ (CmdProbeOutcome::TimedOut | CmdProbeOutcome::Failed { .. }) => {
                if first_failure.is_none() {
                    first_failure = Some((*program, failure));
                }
            }
        }
    }

    if let Some((program, failure)) = first_failure {
        let message = match failure {
            CmdProbeOutcome::TimedOut => format!(
                "Probe failed / timed out (`{} {}` exceeded {}s)",
                program,
                version_args.join(" "),
                CHECK_TIMEOUT.as_secs()
            ),
            CmdProbeOutcome::Failed { status, detail } => {
                let code_note = status
                    .map(|c| format!("exit {c}"))
                    .unwrap_or_else(|| "error".to_string());
                format!("Probe failed ({code_note}): {detail}")
            }
            CmdProbeOutcome::Ok(_) | CmdProbeOutcome::NotFound => unreachable!(),
        };
        return DoctorCheck {
            name: name.to_string(),
            category,
            status: if required {
                CheckStatus::Missing
            } else {
                CheckStatus::Warning
            },
            version: None,
            message,
            fix_hint: Some(format!(
                "`{}` is present on PATH, but `{} {}` did not succeed. Run it manually to inspect toolchain, shim, or permission configuration.",
                program,
                program,
                version_args.join(" ")
            )),
        };
    }

    let fix_hint = install_hint_for(name, programs);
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

/// Check a tool that uses direct `<tool> --version` or `npx --no-install <tool> --version`.
async fn check_npx_tool(name: &str, category: Category, tool: &str) -> DoctorCheck {
    const NPX_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
    if let CmdProbeOutcome::Ok(output) = run_cmd_outcome_with_preserve_and_semaphore(
        tool,
        &["--version"],
        &[],
        NPX_PROBE_TIMEOUT,
        &DOCTOR_PROBE_SEMAPHORE,
    )
    .await
    {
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
    let npx_args: &[&str] = if is_doctor_offline_active() {
        &["--offline", "--no-install", tool, "--version"]
    } else {
        &["--no-install", tool, "--version"]
    };
    let npx_output = match run_cmd_outcome_with_preserve_and_semaphore(
        "npx",
        npx_args,
        &[],
        NPX_PROBE_TIMEOUT,
        &DOCTOR_PROBE_SEMAPHORE,
    )
    .await
    {
        CmdProbeOutcome::Ok(out) => Some(out),
        _ => None,
    };
    if let Some(output) = npx_output {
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
        let message = if cfg!(target_os = "macos") {
            "Display enumerated (macOS Screen Recording TCC permission checked on first capture)"
                .to_string()
        } else {
            backend.doctor_message().to_string()
        };
        DoctorCheck {
            name: format!("screen capture ({})", backend.doctor_name()),
            category: Category::ComputerControl,
            status: CheckStatus::Ok,
            version: None,
            message,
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
            WINDOWS_POWERSHELL_REQUIRED,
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

/// Evaluate a `rustc` or `cargo` probe result for a workspace.
///
/// Rust toolchains are required ONLY when `Cargo.toml` is present in the target
/// workspace (`is_rust_workspace == true`); non-Rust workspaces report an
/// optional pass when Rust is not installed.
pub fn evaluate_rust_core_tool_probe(
    name: &str,
    program: &str,
    version_output: Option<String>,
    is_rust_workspace: bool,
) -> DoctorCheck {
    match version_output {
        Some(output) => DoctorCheck {
            name: name.to_string(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: extract_version(&output),
            message: format!("Found: {}", output.lines().next().unwrap_or(&output)),
            fix_hint: None,
        },
        None if is_rust_workspace => DoctorCheck {
            name: name.to_string(),
            category: Category::Core,
            status: CheckStatus::Missing,
            version: None,
            message: format!(
                "REQUIRED for Rust workspace (Cargo.toml present) — install `{program}`"
            ),
            fix_hint: install_hint_for(name, &[program]),
        },
        None => DoctorCheck {
            name: name.to_string(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: Some("optional — non-Rust workspace".to_string()),
            message: "Not installed (optional — no Cargo.toml in workspace)".to_string(),
            fix_hint: None,
        },
    }
}

/// Evaluate the `rustc` MSRV probe for a workspace.
pub fn evaluate_msrv_probe(version_output: Option<String>, is_rust_workspace: bool) -> DoctorCheck {
    match version_output {
        None if is_rust_workspace => DoctorCheck {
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
        None => DoctorCheck {
            name: MSRV_CHECK_NAME.to_string(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: Some("optional — non-Rust workspace".to_string()),
            message: "Skipped (optional — no Cargo.toml in workspace)".to_string(),
            fix_hint: None,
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
            Some(v) if is_rust_workspace => DoctorCheck {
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
            Some(v) => DoctorCheck {
                name: MSRV_CHECK_NAME.to_string(),
                category: Category::Core,
                status: CheckStatus::Ok,
                version: Some(format!("{v} (optional — non-Rust workspace)")),
                message: format!(
                    "rustc {} detected (MSRV >= {} applies only to Rust workspaces)",
                    v, MSRV
                ),
                fix_hint: None,
            },
            None => DoctorCheck {
                name: MSRV_CHECK_NAME.to_string(),
                category: Category::Core,
                status: if is_rust_workspace {
                    CheckStatus::Warning
                } else {
                    CheckStatus::Ok
                },
                version: if is_rust_workspace {
                    None
                } else {
                    Some("optional — non-Rust workspace".to_string())
                },
                message: "Could not parse rustc version".to_string(),
                fix_hint: None,
            },
        },
    }
}

async fn check_rust_core_tool(
    name: &'static str,
    program: &'static str,
    is_rust_workspace: bool,
) -> DoctorCheck {
    let output = run_cmd(program, &["--version"]).await;
    evaluate_rust_core_tool_probe(name, program, output, is_rust_workspace)
}

/// Check that the installed `rustc` meets the project MSRV when in a Rust workspace.
async fn check_msrv(is_rust_workspace: bool) -> DoctorCheck {
    let output = run_cmd("rustc", &["--version"]).await;
    evaluate_msrv_probe(output, is_rust_workspace)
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
            let cwd_local = std::env::current_dir()
                .ok()
                .map(|d| d.join("selfware.toml"));
            let path_is_cwd_local = cwd_local.as_ref().is_some_and(|local| {
                let path_canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                let local_canon = std::fs::canonicalize(local).unwrap_or_else(|_| local.clone());
                path_canon == local_canon
            });
            let shadows_global = layered_home.is_none()
                && path_is_cwd_local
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
        None => {
            let defaults = crate::config::Config::default();
            let has_explicit_provider = !matches!(
                config.source_of("endpoint"),
                crate::config::ConfigSource::Default
            ) || !matches!(
                config.source_of("model"),
                crate::config::ConfigSource::Default
            ) || config.endpoint != defaults.endpoint
                || config.model != defaults.model;
            if has_explicit_provider {
                out.push(DoctorCheck {
                    name: "config file".to_string(),
                    category: Category::Configuration,
                    status: CheckStatus::Warning,
                    version: Some("none found — explicit CLI/env overrides".to_string()),
                    message: "none found — using explicit CLI/env overrides without a config file"
                        .to_string(),
                    fix_hint: Some(
                        "Run `selfware init` to create a config, or write ~/.config/selfware/config.toml."
                            .to_string(),
                    ),
                });
            } else {
                out.push(DoctorCheck {
                    name: "config file".to_string(),
                    category: Category::Configuration,
                    status: CheckStatus::Missing,
                    version: Some("none found — unconfigured".to_string()),
                    message: "no config file found and no explicit provider configured".to_string(),
                    fix_hint: Some(
                        "Run `selfware init` or `selfware guide --use lfm3 --yes` to create a config, or write ~/.config/selfware/config.toml."
                            .to_string(),
                    ),
                });
            }
        }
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
                "{} {}",
                config.safety.allowed_paths.len(),
                if config.safety.allowed_paths.len() == 1 {
                    "entry resolves"
                } else {
                    "entries resolve"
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

/// Pre-validate a candidate config file on disk so `Config::load(None)` never
/// silently skips an unreadable, directory, symlinked, or oversized file and
/// falls back to `Config::default()`.
fn inspect_existing_config_candidate(path: &Path, must_exist: bool) -> Result<(), DoctorCheck> {
    const MAX_DOCTOR_CONFIG_BYTES: u64 = 1024 * 1024;
    let display = crate::config::display_config_path(path);
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must_exist => return Ok(()),
        Err(e) => {
            return Err(DoctorCheck {
                name: "config load".to_string(),
                category: Category::Configuration,
                status: CheckStatus::Missing,
                version: None,
                message: format!("cannot access config file '{}': {}", display, e),
                fix_hint: Some(
                    "Verify the `-c/--config` or `SELFWARE_CONFIG` path exists and is readable."
                        .to_string(),
                ),
            });
        }
    };

    if meta.file_type().is_symlink() {
        return Err(DoctorCheck {
            name: "config load".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!(
                "refusing symlinked config file '{}' (config files must be regular files)",
                display
            ),
            fix_hint: Some(format!(
                "Replace symlink '{}' with a regular file (`chmod 600`).",
                display
            )),
        });
    }
    if !meta.file_type().is_file() {
        return Err(DoctorCheck {
            name: "config load".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!("config path '{}' is not a regular file", display),
            fix_hint: Some(format!(
                "Point `-c/--config` at a regular TOML file instead of '{}'.",
                display
            )),
        });
    }
    if meta.len() > MAX_DOCTOR_CONFIG_BYTES {
        return Err(DoctorCheck {
            name: "config load".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!(
                "config file '{}' exceeds 1 MiB limit ({} bytes)",
                display,
                meta.len()
            ),
            fix_hint: Some("Reduce config file size below 1 MiB.".to_string()),
        });
    }
    if let Err(e) = std::fs::read_to_string(path) {
        return Err(DoctorCheck {
            name: "config load".to_string(),
            category: Category::Configuration,
            status: CheckStatus::Missing,
            version: None,
            message: format!("cannot read config file '{}': {}", display, e),
            fix_hint: Some(format!(
                "Ensure '{}' is readable UTF-8 (`chmod 600 {}`).",
                display, display
            )),
        });
    }
    Ok(())
}

/// Explicit CLI session overrides (`--endpoint`, `--model`, `--profile`, `--offline`)
/// applied to the loaded [`crate::config::Config`] BEFORE `config_checks` and
/// `Config::validate()` run so `checks[]` (`"endpoint URL"`, `"api_key"`,
/// `"config validation"`) and `llm_endpoint` stay 100% consistent when
/// `selfware doctor --endpoint <URL>` / `--model <MODEL>` is invoked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoctorCliOverrides {
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub profile: Option<String>,
    pub offline: bool,
}

impl DoctorCliOverrides {
    /// Extract `--endpoint`, `--model`, `--profile`, and `--offline` overrides
    /// from an arbitrary argv sequence (skipping `argv[0]` and stopping at `--`).
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let mut out = Self::default();
        let mut iter = args.into_iter();
        let _ = iter.next(); // skip argv[0]

        while let Some(raw) = iter.next() {
            let Some(s) = raw.as_ref().to_str() else {
                continue;
            };
            if s == "--" {
                break;
            }
            if s == "--offline" {
                out.offline = true;
            } else if s == "--endpoint" {
                if let Some(val) = iter.next() {
                    out.endpoint = Some(val.as_ref().to_string_lossy().into_owned());
                }
            } else if let Some(val) = s.strip_prefix("--endpoint=") {
                out.endpoint = Some(val.to_string());
            } else if s == "--model" {
                if let Some(val) = iter.next() {
                    out.model = Some(val.as_ref().to_string_lossy().into_owned());
                }
            } else if let Some(val) = s.strip_prefix("--model=") {
                out.model = Some(val.to_string());
            } else if s == "--profile" {
                if let Some(val) = iter.next() {
                    out.profile = Some(val.as_ref().to_string_lossy().into_owned());
                }
            } else if let Some(val) = s.strip_prefix("--profile=") {
                out.profile = Some(val.to_string());
            } else if matches!(
                s,
                "-c" | "--config"
                    | "-p"
                    | "--prompt"
                    | "-m"
                    | "--mode"
                    | "-C"
                    | "--workdir"
                    | "--theme"
                    | "--output-format"
                    | "--sandbox-image"
                    | "--max-turns"
                    | "--max-iterations"
                    | "--max-budget-tokens"
                    | "--max-wall-secs"
                    | "--max-cost-usd"
                    | "--log-format"
                    | "--resume"
                    | "--fork-of"
            ) {
                // Consume the value belonging to another option so e.g. `-p "--endpoint ..."`
                // is never misinterpreted as a global `--endpoint` flag.
                let _ = iter.next();
            }
        }
        out
    }

    /// Extract active CLI overrides from `std::env::args_os()`.
    pub fn from_process_args() -> Self {
        Self::from_args(std::env::args_os())
    }
}

fn replace_or_push_config_check(checks: &mut Vec<DoctorCheck>, replacement: DoctorCheck) {
    if let Some(existing) = checks.iter_mut().find(|c| c.name == replacement.name) {
        *existing = replacement;
    } else {
        checks.push(replacement);
    }
}

/// Load and validate configuration explicitly for `selfware doctor` without
/// ever silently falling back to `Config::default()` when an explicit or
/// discovered config file is corrupt, unreadable, invalid, or untrusted.
pub fn load_and_check_doctor_config(
    config_path: Option<&str>,
    cli_explicit: bool,
    workspace_root: &Path,
) -> (Option<crate::config::Config>, Vec<DoctorCheck>) {
    load_and_check_doctor_config_with_overrides(
        config_path,
        cli_explicit,
        workspace_root,
        &DoctorCliOverrides::default(),
    )
}

/// Variant of [`load_and_check_doctor_config`] applying explicit CLI
/// `--endpoint` / `--model` / `--profile` / `--offline` overrides BEFORE
/// running [`config_checks`] and `Config::validate()`.
pub fn load_and_check_doctor_config_with_overrides(
    config_path: Option<&str>,
    cli_explicit: bool,
    workspace_root: &Path,
    overrides: &DoctorCliOverrides,
) -> (Option<crate::config::Config>, Vec<DoctorCheck>) {
    let env_cfg = std::env::var("SELFWARE_CONFIG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(explicit) = config_path {
        if let Err(fail_check) = inspect_existing_config_candidate(Path::new(explicit), true) {
            return (None, vec![fail_check]);
        }
    } else if let Some(ref env_path) = env_cfg {
        if let Err(fail_check) = inspect_existing_config_candidate(Path::new(env_path), true) {
            return (None, vec![fail_check]);
        }
    } else {
        let local_toml = workspace_root.join("selfware.toml");
        if let Err(fail_check) = inspect_existing_config_candidate(&local_toml, false) {
            return (None, vec![fail_check]);
        }
        if !local_toml.exists() {
            if let Some(home_toml) =
                dirs::home_dir().map(|h| h.join(".config/selfware/config.toml"))
            {
                if let Err(fail_check) = inspect_existing_config_candidate(&home_toml, false) {
                    return (None, vec![fail_check]);
                }
            }
        }
    }

    let line_was_suppressed = crate::config::config_line_suppressed();
    crate::config::set_config_line_suppressed(true);
    let loaded = match (config_path, cli_explicit) {
        (Some(path), true) => crate::config::Config::load_explicit_cli_path(path),
        _ => crate::config::Config::load_with_cli_endpoint(
            config_path,
            overrides.endpoint.as_deref(),
        ),
    };
    crate::config::set_config_line_suppressed(line_was_suppressed);

    match loaded {
        Ok(mut cfg) => {
            if overrides.offline || crate::boot::offline_fallback::is_process_offline_mode() {
                cfg.agent.offline_mode = true;
            }

            if let Some(ref raw_endpoint) = overrides.endpoint {
                let endpoint = raw_endpoint.trim();
                if endpoint.is_empty() {
                    cfg.endpoint.clear();
                    let mut checks = config_checks(&cfg);
                    replace_or_push_config_check(
                        &mut checks,
                        DoctorCheck {
                            name: "endpoint URL".to_string(),
                            category: Category::Configuration,
                            status: CheckStatus::Missing,
                            version: None,
                            message: "--endpoint must not be empty — it overrides the `endpoint` key in the configuration".to_string(),
                            fix_hint: Some(
                                "Pass a valid http(s) URL to `--endpoint`, e.g. `--endpoint http://127.0.0.1:8000/v1`."
                                    .to_string(),
                            ),
                        },
                    );
                    return (None, checks);
                }
                if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(endpoint)
                    .is_some()
                {
                    cfg.endpoint = endpoint.to_string();
                    let mut checks = config_checks(&cfg);
                    replace_or_push_config_check(
                        &mut checks,
                        DoctorCheck {
                            name: "endpoint URL".to_string(),
                            category: Category::Configuration,
                            status: CheckStatus::Missing,
                            version: None,
                            message: format!(
                                "Refused link-local, metadata, zone-ID, or nonstandard-loopback SSRF endpoint URL: {}",
                                crate::config::redact_endpoint(endpoint)
                            ),
                            fix_hint: Some(
                                "Pass a standard loopback (`http://127.0.0.1:<port>/v1`) or routable `https://` endpoint URL."
                                    .to_string(),
                            ),
                        },
                    );
                    return (None, checks);
                }
                cfg.endpoint = endpoint.to_string();
                cfg.sources.set(
                    "endpoint",
                    crate::config::ConfigSource::CliArg("--endpoint".into()),
                );
                crate::config::normalize_legacy_model_override(&cfg.endpoint, &mut cfg.model);
                cfg.resolve_credentials_for_switched_endpoint_with_keyring(!cfg!(test));
            }

            if let Some(ref raw_model) = overrides.model {
                let model = raw_model.trim();
                if model.is_empty() {
                    let mut checks = config_checks(&cfg);
                    checks.push(DoctorCheck {
                        name: "cli model override".to_string(),
                        category: Category::Configuration,
                        status: CheckStatus::Missing,
                        version: None,
                        message: "--model must not be empty — it overrides the `model` key in the configuration".to_string(),
                        fix_hint: Some(
                            "Pass a valid `--model` name or verify `[models.*]` in selfware.toml."
                                .to_string(),
                        ),
                    });
                    return (None, checks);
                }
                cfg.apply_cli_model_override(model.to_string());
            }

            if let Some(ref raw_profile) = overrides.profile {
                let profile_name = raw_profile.trim();
                let pm = crate::profiles::ProfileManager::new();
                match pm.apply_profile(&mut cfg, profile_name) {
                    Ok(()) => {
                        cfg.sync_default_model_profile();
                    }
                    Err(e) => {
                        let mut checks = config_checks(&cfg);
                        checks.push(DoctorCheck {
                            name: "cli model override".to_string(),
                            category: Category::Configuration,
                            status: CheckStatus::Missing,
                            version: None,
                            message: crate::observability::telemetry::redact_secrets(&format!(
                                "Unknown --profile '{profile_name}': {e}. Available profiles: architect, swarm-8, batch-16, batch-32, visual, quick, mobile."
                            )),
                            fix_hint: Some(
                                "Pass a valid `--model` / `--profile` name or verify `[models.*]` in selfware.toml."
                                    .to_string(),
                            ),
                        });
                        return (None, checks);
                    }
                }
            }

            let mut checks = config_checks(&cfg);
            if let Err(val_err) = cfg.validate() {
                checks.push(DoctorCheck {
                    name: "config validation".to_string(),
                    category: Category::Configuration,
                    status: CheckStatus::Missing,
                    version: None,
                    message: crate::observability::telemetry::redact_secrets(&format!(
                        "{val_err:#}"
                    )),
                    fix_hint: Some(
                        "Fix invalid settings in selfware.toml or verify with `selfware --validate-config`."
                            .to_string(),
                    ),
                });
                return (None, checks);
            }
            if !cli_explicit && env_cfg.is_none() {
                if let Some(loaded_path) = cfg.loaded_config_path() {
                    let home_cfg = dirs::home_dir().map(|h| h.join(".config/selfware/config.toml"));
                    let is_home_cfg = home_cfg.as_deref() == Some(loaded_path);
                    if !is_home_cfg && !crate::config::trust::is_config_trusted(loaded_path) {
                        let shown = crate::config::display_config_path(loaded_path);
                        checks.push(DoctorCheck {
                            name: "config trust".to_string(),
                            category: Category::Configuration,
                            status: CheckStatus::Warning,
                            version: None,
                            message: format!(
                                "{shown} is untrusted (privileged hooks/MCP/permissions are restricted)"
                            ),
                            fix_hint: Some(format!(
                                "Review {shown} and run `selfware trust` to enable privileged project settings."
                            )),
                        });
                    }
                }
            }
            (Some(cfg), checks)
        }
        Err(e) => {
            let detail = crate::observability::telemetry::redact_secrets(&format!("{e:#}"));
            let hint = if detail.contains("selfware trust") || detail.contains("not trusted") {
                "Review the repository's `selfware.toml` and run `selfware trust`, or pass `-c <path>` explicitly."
            } else {
                "Fix the error in your config file, or run `selfware init` to generate a fresh `selfware.toml`."
            };
            (
                None,
                vec![DoctorCheck {
                    name: "config load".to_string(),
                    category: Category::Configuration,
                    status: CheckStatus::Missing,
                    version: None,
                    message: format!("could not load config: {detail}"),
                    fix_hint: Some(hint.to_string()),
                }],
            )
        }
    }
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
    run_doctor_scoped_with_provenance(config_path, false, all)
        .await
        .0
}

/// Run all diagnostic checks with explicit CLI `--config` provenance and
/// return both the [`DoctorReport`] and the validated [`crate::config::Config`]
/// (when config loading and validation succeeded).
///
/// Automatically applies active process CLI overrides (`--endpoint`, `--model`,
/// `--profile`, `--offline`) before running configuration checks so `checks[]`
/// (`"endpoint URL"`, `"api_key"`) and live `llm_endpoint` probes always agree.
pub async fn run_doctor_scoped_with_provenance(
    config_path: Option<&str>,
    cli_explicit: bool,
    all: bool,
) -> (DoctorReport, Option<crate::config::Config>) {
    let cli_overrides = DoctorCliOverrides::from_process_args();
    run_doctor_scoped_with_overrides(config_path, cli_explicit, all, &cli_overrides).await
}

/// Variant of [`run_doctor_scoped_with_provenance`] accepting explicit
/// [`DoctorCliOverrides`] (for programmatic callers and unit tests).
pub async fn run_doctor_scoped_with_overrides(
    config_path: Option<&str>,
    cli_explicit: bool,
    all: bool,
    overrides: &DoctorCliOverrides,
) -> (DoctorReport, Option<crate::config::Config>) {
    let workspace_root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let detected_languages = detect_project_languages(&workspace_root);
    let is_rust_workspace = detected_languages.contains(&ProjectLanguage::Rust);
    let (loaded_config, cfg_checks) = load_and_check_doctor_config_with_overrides(
        config_path,
        cli_explicit,
        &workspace_root,
        overrides,
    );
    let doctor_offline = overrides.offline
        || crate::boot::offline_fallback::is_process_offline_mode()
        || loaded_config
            .as_ref()
            .is_some_and(crate::boot::offline_fallback::is_offline_forced);

    DOCTOR_SCOPE_OFFLINE
        .scope(doctor_offline, async move {
            let core: Vec<CheckFut> = vec![
                Box::pin(check_rust_core_tool("rustc", "rustc", is_rust_workspace)),
                Box::pin(check_rust_core_tool("cargo", "cargo", is_rust_workspace)),
                ck("git", Category::Core, true, &["git"], &["--version"]),
                Box::pin(check_msrv(is_rust_workspace)),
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
                Box::pin(check_container_runtime("docker", "docker")),
                Box::pin(check_container_runtime("podman", "podman")),
                Box::pin(check_container_compose(
                    "docker compose (v2)",
                    ("docker", &["compose", "version"]),
                    "docker-compose",
                    ("docker-compose", &["--version"]),
                    "docker-compose",
                )),
                Box::pin(check_container_compose(
                    "podman compose",
                    ("podman", &["compose", "version"]),
                    "podman-compose",
                    ("podman-compose", &["--version"]),
                    "podman-compose",
                )),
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

            let mut container_checks: Vec<DoctorCheck> = container_results;
            {
                let docker_ok = container_checks
                    .iter()
                    .any(|c| c.name == "docker" && c.status == CheckStatus::Ok);
                let podman_ok = container_checks
                    .iter()
                    .any(|c| c.name == "podman" && c.status == CheckStatus::Ok);
                let env_raw =
                    std::env::var(crate::tools::container::CONTAINER_RUNTIME_OVERRIDE_ENV)
                        .ok()
                        .filter(|s| !s.trim().is_empty());
                let active_check = match crate::tools::container::resolve_runtime_preference(
            None,
            env_raw.as_deref(),
        ) {
            Err(e) => DoctorCheck {
                name: "container runtime (active)".to_string(),
                category: Category::ContainerTools,
                status: CheckStatus::Warning,
                version: None,
                message: format!("Invalid runtime configuration: {e}"),
                fix_hint: Some(
                    "Set SELFWARE_CONTAINER_RUNTIME to 'auto', 'docker', or 'podman', or unset it."
                        .to_string(),
                ),
            },
            Ok(crate::tools::container::RuntimePreference::Docker) => DoctorCheck {
                name: "container runtime (active)".to_string(),
                category: Category::ContainerTools,
                status: if docker_ok {
                    CheckStatus::Ok
                } else {
                    CheckStatus::Warning
                },
                version: None,
                message: if docker_ok {
                    "Active: docker (pinned via SELFWARE_CONTAINER_RUNTIME=docker)".to_string()
                } else {
                    "Pinned runtime 'docker' is not responsive".to_string()
                },
                fix_hint: if docker_ok {
                    None
                } else {
                    Some(container_daemon_hint("docker"))
                },
            },
            Ok(crate::tools::container::RuntimePreference::Podman) => DoctorCheck {
                name: "container runtime (active)".to_string(),
                category: Category::ContainerTools,
                status: if podman_ok {
                    CheckStatus::Ok
                } else {
                    CheckStatus::Warning
                },
                version: None,
                message: if podman_ok {
                    "Active: podman (pinned via SELFWARE_CONTAINER_RUNTIME=podman)".to_string()
                } else {
                    "Pinned runtime 'podman' is not responsive".to_string()
                },
                fix_hint: if podman_ok {
                    None
                } else {
                    Some(container_daemon_hint("podman"))
                },
            },
            Ok(crate::tools::container::RuntimePreference::Auto) => {
                if docker_ok {
                    DoctorCheck {
                        name: "container runtime (active)".to_string(),
                        category: Category::ContainerTools,
                        status: CheckStatus::Ok,
                        version: None,
                        message: "Active: docker (auto)".to_string(),
                        fix_hint: None,
                    }
                } else if podman_ok {
                    DoctorCheck {
                        name: "container runtime (active)".to_string(),
                        category: Category::ContainerTools,
                        status: CheckStatus::Ok,
                        version: None,
                        message: "Active: podman (auto fallback)".to_string(),
                        fix_hint: None,
                    }
                } else {
                    DoctorCheck {
                        name: "container runtime (active)".to_string(),
                        category: Category::ContainerTools,
                        status: CheckStatus::Warning,
                        version: None,
                        message: "No responsive container runtime (docker/podman)".to_string(),
                        fix_hint: install_hint_for("docker", &["docker"]),
                    }
                }
            }
        };
                container_checks.push(active_check);
            }

            // Assemble all checks in category order.
            let mut checks = Vec::new();
            checks.extend(core_results);
            checks.extend(platform_results);
            #[cfg(target_os = "windows")]
            {
                checks.push(windows_gui_note());
            }
            checks.extend(cfg_checks);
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

            let (checks, skipped_other_languages) =
                scope_checks_to_languages(checks, &detected_languages, all);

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

            (
                DoctorReport {
                    checks,
                    health,
                    languages: detected_languages,
                    skipped_other_languages,
                },
                loaded_config,
            )
        })
        .await
}

// ---------------------------------------------------------------------------
// Pretty-printing
// ---------------------------------------------------------------------------

impl DoctorReport {
    /// Local setup/config/toolchain exit code: `0` if no FAIL (`Missing`) status,
    /// `2` ([`crate::errors::EXIT_CONFIG_ERROR`]) when local setup, configuration,
    /// or shadowing checks failed (`CHANGELOG.md` unified doctor exit contract).
    pub fn exit_code(&self) -> i32 {
        if self.checks.iter().any(|c| c.status == CheckStatus::Missing) {
            i32::from(crate::errors::EXIT_CONFIG_ERROR)
        } else {
            i32::from(crate::errors::EXIT_SUCCESS)
        }
    }

    /// Cause-preserving process exit code combining local `DoctorReport` checks
    /// with an optional live LLM endpoint diagnostic section:
    /// - `0` when all required local checks pass and the LLM endpoint is healthy
    /// - `2` ([`crate::errors::EXIT_CONFIG_ERROR`]) for local setup/config/shadowing/unconfigured failure
    /// - `4` ([`crate::errors::EXIT_ENDPOINT_ERROR`]) when local setup/config is valid
    ///   but the configured LLM endpoint is dead, unreachable, or fails auth/capability checks
    /// - `5` ([`crate::errors::EXIT_SAFETY_ERROR`]) when `--offline` zero-egress policy blocks a remote endpoint
    pub fn combined_exit_code(&self, llm_endpoint: Option<&serde_json::Value>) -> i32 {
        let failure_class = llm_endpoint
            .and_then(|v| v.get("failure_class"))
            .and_then(serde_json::Value::as_str);
        let status = llm_endpoint
            .and_then(|v| v.get("status"))
            .and_then(serde_json::Value::as_str);
        if failure_class == Some("offline_egress_blocked")
            || status == Some("offline_egress_blocked")
        {
            return i32::from(crate::errors::EXIT_SAFETY_ERROR);
        }
        let local_code = self.exit_code();
        if local_code != 0 {
            return local_code;
        }
        let llm_healthy = llm_endpoint
            .and_then(|v| v.get("healthy"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        if llm_healthy {
            return i32::from(crate::errors::EXIT_SUCCESS);
        }
        if failure_class == Some("unconfigured") || status == Some("unconfigured") {
            i32::from(crate::errors::EXIT_CONFIG_ERROR)
        } else {
            i32::from(crate::errors::EXIT_ENDPOINT_ERROR)
        }
    }

    /// Serialize the diagnostic report (and optional live LLM endpoint probe)
    /// as a structured JSON value for `selfware doctor --output-format json` / `--json`.
    pub fn to_json_value(&self, llm_endpoint: Option<serde_json::Value>) -> serde_json::Value {
        let total = self.checks.len();
        let passed = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Ok)
            .count();
        let warnings = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Warning)
            .count();
        let failed = self
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Missing)
            .count();
        let resolved_exit_code = self.combined_exit_code(llm_endpoint.as_ref());
        let ok = resolved_exit_code == 0;
        // `CT-7` (`AGENTS.md` Rule 3): Never emit `"health": "healthy"` when `ok` is `false`
        // or when required / LLM checks failed or degraded.
        let effective_health = if self.exit_code() != 0 || self.health == OverallHealth::Broken {
            OverallHealth::Broken
        } else if !ok {
            let llm_is_degraded = llm_endpoint
                .as_ref()
                .and_then(|v| v.get("status"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| s == "degraded");
            if llm_is_degraded {
                OverallHealth::Degraded
            } else {
                OverallHealth::Broken
            }
        } else {
            self.health
        };

        serde_json::json!({
            "ok": ok,
            "health": effective_health,
            "exit_code": resolved_exit_code,
            "is_rust_workspace": self.languages.contains(&ProjectLanguage::Rust),
            "workspace_languages": self.languages,
            "skipped_other_languages": self.skipped_other_languages,
            "summary": {
                "total": total,
                "passed": passed,
                "warnings": warnings,
                "failed": failed,
            },
            "checks": self.checks.iter().map(|c| {
                serde_json::json!({
                    "name": c.name,
                    "category": c.category,
                    "category_label": c.category.to_string(),
                    "status": c.status.badge(),
                    "passed": c.status == CheckStatus::Ok,
                    "version": c.version,
                    "message": c.message,
                    "fix_hint": c.fix_hint,
                })
            }).collect::<Vec<_>>(),
            "llm_endpoint": llm_endpoint,
        })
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

#[cfg(test)]
mod delivery_contract_tests {
    use super::*;

    #[test]
    fn non_rust_workspace_treats_missing_rustc_and_cargo_as_optional_pass() {
        let rustc_non_rust = evaluate_rust_core_tool_probe("rustc", "rustc", None, false);
        assert_eq!(rustc_non_rust.status, CheckStatus::Ok);
        assert_eq!(
            rustc_non_rust.version.as_deref(),
            Some("optional — non-Rust workspace")
        );

        let cargo_non_rust = evaluate_rust_core_tool_probe("cargo", "cargo", None, false);
        assert_eq!(cargo_non_rust.status, CheckStatus::Ok);

        let msrv_non_rust = evaluate_msrv_probe(None, false);
        assert_eq!(msrv_non_rust.status, CheckStatus::Ok);

        // Conversely, a Rust workspace (Cargo.toml present) requires rustc, cargo, and MSRV.
        let rustc_rust = evaluate_rust_core_tool_probe("rustc", "rustc", None, true);
        assert_eq!(rustc_rust.status, CheckStatus::Missing);

        let cargo_rust = evaluate_rust_core_tool_probe("cargo", "cargo", None, true);
        assert_eq!(cargo_rust.status, CheckStatus::Missing);

        let msrv_rust = evaluate_msrv_probe(None, true);
        assert_eq!(msrv_rust.status, CheckStatus::Missing);
    }

    #[test]
    fn load_and_check_doctor_config_fails_closed_on_corrupt_symlink_or_missing_config() {
        let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_CONFIG"]);
        std::env::remove_var("SELFWARE_CONFIG");

        let dir = tempfile::tempdir().unwrap();

        // 1. Corrupt TOML via explicit `-c` -> must report `config load` FAIL, never default Config.
        let broken_toml = dir.path().join("broken.toml");
        std::fs::write(&broken_toml, "endpoint = [not valid toml\n").unwrap();
        let (cfg, checks) =
            load_and_check_doctor_config(Some(broken_toml.to_str().unwrap()), true, dir.path());
        assert!(cfg.is_none());
        assert!(checks
            .iter()
            .any(|c| c.name == "config load" && c.status == CheckStatus::Missing));

        // 2. Directory named `selfware.toml` in workspace (where Config::load(None) previously
        //    logged a warning and silently fell back to Config::default()) -> must report FAIL!
        let ws_dir_cfg = tempfile::tempdir().unwrap();
        std::fs::create_dir(ws_dir_cfg.path().join("selfware.toml")).unwrap();
        let (cfg_dir, checks_dir) = load_and_check_doctor_config(None, false, ws_dir_cfg.path());
        assert!(cfg_dir.is_none());
        assert!(checks_dir
            .iter()
            .any(|c| c.name == "config load" && c.status == CheckStatus::Missing));

        // 3. Symlinked `selfware.toml` in workspace -> must report FAIL, never default Config!
        #[cfg(unix)]
        {
            let ws_sym = tempfile::tempdir().unwrap();
            let target = dir.path().join("real.toml");
            std::fs::write(&target, "endpoint = \"http://127.0.0.1:8000/v1\"\n").unwrap();
            std::os::unix::fs::symlink(&target, ws_sym.path().join("selfware.toml")).unwrap();
            let (cfg_sym, checks_sym) = load_and_check_doctor_config(None, false, ws_sym.path());
            assert!(cfg_sym.is_none());
            assert!(checks_sym
                .iter()
                .any(|c| c.name == "config load" && c.status == CheckStatus::Missing));
        }

        // 4. Report JSON serialization includes explicit fail status and exit_code = 2 (EXIT_CONFIG_ERROR).
        let report = DoctorReport {
            checks,
            health: OverallHealth::Broken,
            languages: vec![ProjectLanguage::Python],
            skipped_other_languages: 4,
        };
        let json = report.to_json_value(None);
        assert_eq!(json["ok"], false);
        assert_eq!(json["health"], "broken");
        assert_eq!(
            json["exit_code"],
            i32::from(crate::errors::EXIT_CONFIG_ERROR)
        );
        assert_eq!(json["is_rust_workspace"], false);
        assert_eq!(json["summary"]["failed"], 1);
    }

    #[tokio::test]
    async fn powershell_platform_check_is_optional_warning_when_missing() {
        const {
            assert!(
                !WINDOWS_POWERSHELL_REQUIRED,
                "PowerShell must be optional in doctor on Windows"
            );
        };
        let check = check_tool(
            "powershell",
            Category::Platform,
            WINDOWS_POWERSHELL_REQUIRED,
            &["__selfware_nonexistent_powershell_probe__"],
            &["-Command", "$PSVersionTable.PSVersion.ToString()"],
        )
        .await;
        assert_eq!(check.status, CheckStatus::Warning);
        assert_eq!(check.message, "Not found (optional)");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_cmd_bounded_probe_reaps_forked_descendants_and_caps_output() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("orphan.pid");
        let fork_probe = dir.path().join("fork_version.sh");
        std::fs::write(
            &fork_probe,
            format!(
                "#!/bin/sh\n(sleep 30 </dev/null >/dev/null 2>&1 & echo $! > '{}')\nsleep 0.05\necho 'tool 1.2.3'\n",
                pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fork_probe, std::fs::Permissions::from_mode(0o755)).unwrap();

        let out = run_cmd(fork_probe.to_str().unwrap(), &["--version"]).await;
        assert_eq!(out.as_deref(), Some("tool 1.2.3"));

        let pid_raw = std::fs::read_to_string(&pid_file)
            .expect("forked grandchild should have recorded its PID");
        let child_pid: i32 = pid_raw.trim().parse().expect("valid grandchild PID");
        let mut killed = false;
        for _ in 0..40 {
            use nix::sys::signal::kill;
            use nix::unistd::Pid;
            if kill(Pid::from_raw(child_pid), None).is_err() {
                killed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            killed,
            "doctor version probe must kill backgrounded descendants in process group (PID {child_pid})"
        );

        let flood_probe = dir.path().join("flood_version.sh");
        std::fs::write(
            &flood_probe,
            "#!/bin/sh\ndd if=/dev/zero bs=1024 count=256 2>/dev/null | tr '\\0' 'A'\n",
        )
        .unwrap();
        std::fs::set_permissions(&flood_probe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let flood_out = run_cmd(flood_probe.to_str().unwrap(), &["--version"]).await;
        assert!(
            flood_out.is_none(),
            "runaway >64 KiB version output must be rejected by bounded doctor probe"
        );
    }

    #[test]
    fn to_json_value_never_reports_healthy_when_ok_is_false_or_llm_check_fails() {
        let report = DoctorReport {
            checks: vec![DoctorCheck {
                name: "rustc".to_string(),
                category: Category::RustTools,
                status: CheckStatus::Ok,
                version: Some("1.86.0".to_string()),
                message: "Found: rustc 1.86.0".to_string(),
                fix_hint: None,
            }],
            health: OverallHealth::Healthy,
            languages: vec![ProjectLanguage::Rust],
            skipped_other_languages: 0,
        };

        let failed_llm = report.to_json_value(Some(serde_json::json!({
            "healthy": false,
            "status": "failed",
            "detail": "connection refused"
        })));
        assert_eq!(failed_llm["ok"], false);
        assert_ne!(failed_llm["health"], "healthy");
        assert_eq!(failed_llm["health"], "broken");
        assert_eq!(
            failed_llm["exit_code"],
            i32::from(crate::errors::EXIT_ENDPOINT_ERROR),
            "valid local setup + dead/unreachable LLM endpoint must exit 4 (EXIT_ENDPOINT_ERROR)"
        );

        let degraded_llm = report.to_json_value(Some(serde_json::json!({
            "healthy": false,
            "status": "degraded",
            "detail": "models listed, tool calling unverified"
        })));
        assert_eq!(degraded_llm["ok"], false);
        assert_eq!(degraded_llm["health"], "degraded");
        assert_eq!(
            degraded_llm["exit_code"],
            i32::from(crate::errors::EXIT_ENDPOINT_ERROR),
            "valid local setup + degraded LLM capability below first_task_verified must exit 4"
        );

        let unconfigured_llm = report.to_json_value(Some(serde_json::json!({
            "healthy": false,
            "status": "unconfigured",
            "failure_class": "unconfigured",
            "detail": "No config file or explicit `--endpoint` configured"
        })));
        assert_eq!(unconfigured_llm["ok"], false);
        assert_eq!(
            unconfigured_llm["exit_code"],
            i32::from(crate::errors::EXIT_CONFIG_ERROR),
            "unconfigured provider setup must exit 2 (EXIT_CONFIG_ERROR)"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn check_tool_distinguishes_not_found_from_nonzero_exit_probe_failure() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let broken_tool = dir.path().join("broken_shim.sh");
        std::fs::write(
            &broken_tool,
            "#!/bin/sh\necho 'pyenv: version not configured' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&broken_tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        let check = check_tool(
            "python3",
            Category::Languages,
            false,
            &[broken_tool.to_str().unwrap()],
            &["--version"],
        )
        .await;
        assert_eq!(check.status, CheckStatus::Warning);
        assert!(
            check.message.contains("Probe failed (exit 1)")
                && check.message.contains("pyenv: version not configured"),
            "installed failing binary must report probe failure instead of Not found: {:?}",
            check.message
        );
        assert!(
            !check.message.contains("Not found"),
            "must not claim tool is missing when binary exists: {:?}",
            check.message
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn doctor_probe_cancels_process_group_on_shutdown_and_holds_permit_until_exit() {
        use std::os::unix::fs::PermissionsExt;

        let _exec = crate::test_support::ExecGuard::hold();
        struct ResetShutdownOnDrop;
        impl Drop for ResetShutdownOnDrop {
            fn drop(&mut self) {
                crate::reset_shutdown_for_test();
            }
        }
        let _reset = ResetShutdownOnDrop;
        crate::reset_shutdown_for_test();

        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pids.txt");
        let slow_tool = dir.path().join("slow_group_probe.sh");
        std::fs::write(
            &slow_tool,
            format!(
                "#!/bin/sh\nsleep 30 &\nchild=$!\nprintf '%s %s\\n' \"$$\" \"$child\" > '{}'\nwait\n",
                pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&slow_tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        static TEST_PROBE_SEMAPHORE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        assert_eq!(TEST_PROBE_SEMAPHORE.available_permits(), 1);
        let tool_path = slow_tool.to_str().unwrap().to_string();
        let started = std::time::Instant::now();
        let mut probe_fut = Box::pin(run_cmd_outcome_with_preserve_and_semaphore(
            &tool_path,
            &["--version"],
            &[],
            Duration::from_secs(15),
            &TEST_PROBE_SEMAPHORE,
        ));

        // Poll the probe future until both the leader and backgrounded grandchild PIDs are recorded.
        let (leader_pid, grandchild_pid) = loop {
            tokio::select! {
                biased;
                out = &mut probe_fut => panic!("slow probe exited unexpectedly before shutdown: {out:?}"),
                _ = tokio::time::sleep(Duration::from_millis(15)) => {}
            }
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                let mut parts = raw.split_whitespace();
                if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
                    if let (Ok(lp), Ok(gp)) = (a.parse::<i32>(), b.parse::<i32>()) {
                        break (lp, gp);
                    }
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "timed out waiting for slow probe process group to record PIDs"
            );
        };

        assert_eq!(
            TEST_PROBE_SEMAPHORE.available_permits(),
            0,
            "semaphore permit must remain held while probe subprocess is running"
        );

        // Request graceful shutdown and verify prompt process-group cleanup + permit release only after exit.
        let cancel_at = std::time::Instant::now();
        crate::request_shutdown();
        let outcome = probe_fut.await;
        crate::reset_shutdown_for_test();

        assert!(
            cancel_at.elapsed() < Duration::from_secs(3),
            "doctor probe did not abort promptly on graceful shutdown: {:?}",
            cancel_at.elapsed()
        );
        assert!(
            matches!(
                outcome,
                CmdProbeOutcome::Failed { status: None, ref detail }
                    if detail.contains("cancelled by shutdown")
            ),
            "expected shutdown cancellation outcome, got: {outcome:?}"
        );
        assert_eq!(
            TEST_PROBE_SEMAPHORE.available_permits(),
            1,
            "semaphore permit must be released once child process exits"
        );

        // Direct leader was reaped by `child.wait()` before `probe_fut` returned.
        assert_eq!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(leader_pid), None),
            Err(nix::errno::Errno::ESRCH),
            "leader process {leader_pid} must be reaped before doctor probe returns"
        );

        // Reparented grandchild in the killed process group was delivered `SIGKILL` before
        // `leader_pid` was reaped, and may briefly appear as an adopted zombie (`Z`) until
        // PID 1 / subreaper reaps it. Poll up to 2s for `ESRCH` or zombie `'Z'` state.
        let grandchild_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let grandchild_terminated = loop {
            match nix::sys::signal::kill(nix::unistd::Pid::from_raw(grandchild_pid), None) {
                Err(nix::errno::Errno::ESRCH) => break true,
                _ => {
                    let is_zombie = std::process::Command::new("ps")
                        .args(["-o", "state=", "-p", &grandchild_pid.to_string()])
                        .output()
                        .ok()
                        .is_some_and(|out| {
                            let st = String::from_utf8_lossy(&out.stdout);
                            let trimmed = st.trim();
                            trimmed.is_empty() || trimmed.starts_with('Z')
                        });
                    if is_zombie {
                        break true;
                    }
                }
            }
            if std::time::Instant::now() >= grandchild_deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        assert!(
            grandchild_terminated,
            "grandchild process {grandchild_pid} in doctor probe process group must be terminated"
        );
    }
}
