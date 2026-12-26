//! `llama-server` boot/teardown and selfware subprocess invocation.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use super::catalog::QuantSpec;
use crate::bench_harness::subprocess::{apply_env_allowlist, run_with_group_timeout};
use crate::safety::process_env::SanitizedEnvExt;

#[derive(Clone, Debug)]
pub struct LlamaServerOpts {
    pub port: u16,
    pub ctx: u32,
    pub parallel: u32,
    pub binary: PathBuf,
    pub models_dir: PathBuf,
    /// `--tensor-split` value.  When `None`, the flag is omitted entirely
    /// and llama-server picks defaults itself.
    pub tensor_split: Option<String>,
    pub boot_timeout: Duration,
    pub host: String,
}

impl Default for LlamaServerOpts {
    fn default() -> Self {
        Self {
            port: 8000,
            ctx: 262_144,
            parallel: 2,
            binary: resolve_llama_binary(),
            models_dir: resolve_models_dir(),
            // Preserve the user's working setup as the default so existing
            // invocations keep working without flags.  CLI/env overrides set
            // this to `None` (auto) when explicitly requested.
            tensor_split: Some("24,24".into()),
            boot_timeout: Duration::from_secs(180),
            // Loopback by default: the harness client (selfware) runs on the
            // same machine, and 0.0.0.0 needlessly exposed the model server on
            // every network interface.
            host: "127.0.0.1".into(),
        }
    }
}

/// Resolve the `llama-server` binary path with this priority:
///   1. `LLAMA_SERVER_BIN` environment variable.
///   2. `which llama-server` on `$PATH`.
///   3. Hard-coded fallback the user's machine ships with.
pub fn resolve_llama_binary() -> PathBuf {
    if let Ok(p) = std::env::var("LLAMA_SERVER_BIN") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(out) = Command::new("which")
        .sanitized_env()
        .arg("llama-server")
        .output()
    {
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() {
                return PathBuf::from(path);
            }
        }
    }
    PathBuf::from("/home/ivo/llama.cpp/build/bin/llama-server")
}

/// Resolve the models directory with this priority:
///   1. `SWEBENCH_MODELS_DIR` environment variable.
///   2. `~/models/qwen36-quants` (existing user default).
pub fn resolve_models_dir() -> PathBuf {
    if let Ok(p) = std::env::var("SWEBENCH_MODELS_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join("models").join("qwen36-quants")
}

/// Build the argv passed to `llama-server`.  Extracted into its own function so
/// unit tests can exercise the wiring of `ctx`/`parallel`/`tensor_split` without
/// actually spawning the process.
///
/// Returns the args in the same order they would be passed; the first element
/// is *not* the binary path (callers should set that on the `Command`).
pub fn build_llama_server_args(
    spec: &QuantSpec,
    opts: &LlamaServerOpts,
    gguf: &Path,
    mmproj: Option<&Path>,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-m".into(),
        gguf.to_string_lossy().into_owned(),
        "--jinja".into(),
        "-c".into(),
        opts.ctx.to_string(),
        "-ngl".into(),
        "99".into(),
    ];
    if let Some(ts) = opts.tensor_split.as_ref() {
        if !ts.trim().is_empty() {
            args.push("--tensor-split".into());
            args.push(ts.clone());
        }
    }
    args.extend([
        "-ctk".into(),
        "q8_0".into(),
        "-ctv".into(),
        "q8_0".into(),
        "--parallel".into(),
        opts.parallel.to_string(),
        "--cont-batching".into(),
        "--host".into(),
        opts.host.clone(),
        "--port".into(),
        opts.port.to_string(),
        "--alias".into(),
        spec.alias.clone(),
    ]);
    if let Some(p) = mmproj {
        args.push("--mmproj".into());
        args.push(p.to_string_lossy().into_owned());
    }
    args
}

pub struct LlamaServer {
    pub child: Option<Child>,
    pub alias: String,
    pub port: u16,
}

impl LlamaServer {
    /// Best-effort kill of a stale `llama-server` bound to `port`.
    ///
    /// Scoped to the harness's own port: it inspects each running process and
    /// kills only `llama-server` instances whose command line targets
    /// `--port <port>` as adjacent tokens. The previous implementation ran
    /// `pkill -f llama-server`, which killed every llama-server the user was
    /// running — including unrelated local servers on other ports.
    pub fn stop_existing(port: u16) {
        use sysinfo::{ProcessesToUpdate, System};
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        for proc_ in sys.processes().values() {
            if !proc_.name().to_string_lossy().contains("llama-server") {
                continue;
            }
            let cmd: Vec<String> = proc_
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            if cmd_targets_port(&cmd, port) {
                proc_.kill();
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }

    /// Boot llama-server for the given quant; block until it answers
    /// `/v1/models` or `boot_timeout` elapses.
    pub fn boot(spec: &QuantSpec, opts: &LlamaServerOpts) -> Result<Self> {
        let gguf = opts.models_dir.join(&spec.gguf);
        let mmproj = opts.models_dir.join(&spec.mmproj);
        let gguf = gguf
            .canonicalize()
            .with_context(|| format!("missing GGUF: {}", gguf.display()))?;

        let canon_mmproj = mmproj.canonicalize().ok();
        let argv = build_llama_server_args(spec, opts, &gguf, canon_mmproj.as_deref());
        let mut cmd = Command::new(&opts.binary);
        cmd.sanitized_env().args(&argv);

        let log_dir = std::env::temp_dir().join("selfware-llama-logs");
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&log_dir)
            .with_context(|| format!("validating llama log dir {}", log_dir.display()))?;
        std::fs::create_dir_all(&log_dir)
            .with_context(|| format!("creating llama log dir {}", log_dir.display()))?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&log_dir)
            .with_context(|| format!("re-validating llama log dir {}", log_dir.display()))?;
        let safe_alias: String = spec
            .alias
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let log_path = log_dir.join(format!(
            "llama-{}-{}.log",
            safe_alias,
            uuid::Uuid::new_v4().simple()
        ));
        let log = open_log_file_no_symlink(&log_path)
            .with_context(|| format!("opening log file {}", log_path.display()))?;
        let log_err = log.try_clone()?;

        cmd.stdout(Stdio::from(log)).stderr(Stdio::from(log_err));
        // Use a fresh process group so killing the parent doesn't tear down
        // the bench mid-run.  Mirror Python's `start_new_session=True`.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let child = cmd
            .spawn()
            .with_context(|| format!("spawning {}", opts.binary.display()))?;
        let pid = child.id();

        let port = opts.port;
        let alias = spec.alias.clone();
        let server = LlamaServer {
            child: Some(child),
            alias: alias.clone(),
            port,
        };

        let deadline = Instant::now() + opts.boot_timeout;
        let mut probe_delay = Duration::from_millis(100);
        while Instant::now() < deadline {
            if probe_endpoint(port) {
                return Ok(server);
            }
            std::thread::sleep(probe_delay);
            probe_delay = (probe_delay * 2).min(Duration::from_secs(2));
        }

        // Boot failed — drop the server and propagate.
        drop(server);
        bail!("llama-server boot timed out (alias={}, pid={})", alias, pid);
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Whether a process command line targets `--port <port>` as ADJACENT tokens.
/// Matching the exact token pair avoids the substring hazard where port 80
/// would otherwise match `--port 8000`.
fn cmd_targets_port(cmd: &[String], port: u16) -> bool {
    let p = port.to_string();
    cmd.windows(2).any(|w| w[0] == "--port" && w[1] == p)
}

fn probe_endpoint(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{}/v1/models", port);
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(1))
        .build()
        .ok()
        .and_then(|client| client.get(&url).send().ok())
        .map(|response| response.status().is_success())
        .unwrap_or(false)
}

/// Parse the final JSON object from stdout text.
///
/// The agent may emit intermediate progress lines (in stream-json mode) or
/// diagnostic text; we scan from the last non-empty line backward until we
/// find a line that parses as `SessionResult`.
fn parse_session_result_from_stdout(text: &str) -> Option<crate::cli::headless::SessionResult> {
    for line in text
        .lines()
        .rev()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
    {
        if let Ok(result) = serde_json::from_str::<crate::cli::headless::SessionResult>(line) {
            return Some(result);
        }
    }
    None
}

fn open_log_file_no_symlink(log_path: &Path) -> Result<std::fs::File> {
    let parent = log_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
        .with_context(|| format!("validating log directory {}", parent.display()))?;

    match std::fs::symlink_metadata(log_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "refusing symlink or non-regular log path: {}",
                    log_path.display()
                );
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    bail!(
                        "refusing multi-link log path {} (nlink={})",
                        log_path.display(),
                        meta.nlink()
                    );
                }
                let euid = unsafe { libc::geteuid() };
                if meta.uid() != euid {
                    bail!(
                        "refusing log path {} not owned by current user",
                        log_path.display()
                    );
                }
            }
            std::fs::remove_file(log_path)
                .with_context(|| format!("removing previous regular log {}", log_path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting log path {}", log_path.display()));
        }
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts
        .open(log_path)
        .with_context(|| format!("exclusively creating log {}", log_path.display()))?;
    let opened_meta = file.metadata()?;
    if !opened_meta.file_type().is_file() {
        bail!("log path {} is not a regular file", log_path.display());
    }
    Ok(file)
}

/// Run `selfware -p PROMPT -C WORKDIR --yolo --no-tui --quiet --output-format json`
/// with a wall-clock timeout.  Mirrors `run_selfware()` in run.py.
///
/// `result_dir` is exported as `SELFWARE_RESULT_DIR` so the agent's
/// `failure_mode.json` lands next to this trial's `result.json` instead of
/// under `~/.selfware/checkpoints/...`.
pub fn run_selfware(
    selfware_bin: &Path,
    workdir: &Path,
    prompt: &str,
    alias: &str,
    endpoint: &str,
    timeout: Duration,
    log_path: &Path,
    result_dir: &Path,
) -> Result<RunOutcome> {
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(result_dir)
        .with_context(|| format!("validating result dir {}", result_dir.display()))?;
    std::fs::create_dir_all(result_dir)
        .with_context(|| format!("creating result dir {}", result_dir.display()))?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(result_dir)
        .with_context(|| format!("re-validating result dir {}", result_dir.display()))?;
    let result_dir = if result_dir.is_absolute() {
        result_dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(result_dir)
    };
    let log = open_log_file_no_symlink(log_path)
        .with_context(|| format!("opening agent log {}", log_path.display()))?;
    let bench_config_path = result_dir.join("selfware_bench.toml");
    write_bench_selfware_config(&bench_config_path, endpoint, alias)
        .with_context(|| format!("writing {}", bench_config_path.display()))?;

    let mut cmd = Command::new(selfware_bin);
    // Environment allowlist: pass only the vars the agent needs to run and to
    // reach its model endpoint; drop the operator's other secrets. The explicit
    // SELFWARE_* .env() calls below still set the bench-specific vars.
    apply_env_allowlist(&mut cmd);
    if crate::boot::offline_fallback::is_process_offline_mode() {
        cmd.arg("--offline").env("SELFWARE_OFFLINE", "1");
    }
    cmd.arg("-p")
        .arg(prompt)
        .arg("-C")
        .arg(workdir)
        .arg("--yolo")
        .arg("--no-tui")
        .arg("--quiet")
        .arg("--output-format")
        .arg("json")
        .env("SELFWARE_CONFIG", &bench_config_path)
        .env("SELFWARE_ENDPOINT", endpoint)
        .env("SELFWARE_MODEL", alias)
        .env("SELFWARE_RESULT_DIR", &result_dir)
        .stdin(Stdio::null())
        .stderr(Stdio::from(log));

    // Spawn in its own process group under a wall-clock timeout; on timeout the
    // whole group (agent + any git/cargo/tool processes it spawned) is killed.
    // stdout is captured by the shared helper.
    let outcome = run_with_group_timeout(cmd, timeout)?;
    let parsed_result = (!outcome.timed_out)
        .then(|| parse_session_result_from_stdout(&outcome.stdout))
        .flatten();
    Ok(reconcile_swebench_run_outcome(
        outcome.exit_code,
        outcome.timed_out,
        outcome.wall_secs,
        &outcome.stdout,
        parsed_result,
        &result_dir,
    ))
}

/// Reconcile subprocess exit, structured [`crate::cli::headless::SessionResult`],
/// `failure_mode.json`, and `task_telemetry.json` so turn/step/task timeouts are
/// never greenwashed into `task_succeeded` (`P1.4`).
pub(crate) fn reconcile_swebench_run_outcome(
    raw_exit_code: i32,
    outer_timed_out: bool,
    raw_wall_secs: f64,
    stdout: &str,
    parsed_result: Option<crate::cli::headless::SessionResult>,
    result_dir: &Path,
) -> RunOutcome {
    use crate::errors::TaskExecutionStatus;

    let task_telemetry: Option<crate::errors::TaskEffectsTelemetry> =
        std::fs::read_to_string(result_dir.join("task_telemetry.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());

    let fm_timed_out = std::fs::read_to_string(result_dir.join("failure_mode.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_string))
        .is_some_and(|k| matches!(k.as_str(), "Timeout" | "CallTimeCap"));

    let session_timed_out = parsed_result.as_ref().is_some_and(|r| {
        r.partial.is_some()
            || r.failure_mode
                .as_deref()
                .is_some_and(|fm| matches!(fm, "TIMEOUT" | "CALL_TIME_CAP"))
            || crate::errors::is_timeout_error_text(&r.stop_reason)
    });

    let telemetry_timed_out = task_telemetry
        .as_ref()
        .is_some_and(|t| t.task_status == TaskExecutionStatus::TaskTimedOut);

    let exit_code = if outer_timed_out {
        -1
    } else if let Some(ref r) = parsed_result {
        r.exit_status
    } else {
        raw_exit_code
    };

    let stdout_timed_out = exit_code != 0 && crate::errors::is_timeout_error_text(stdout);
    let timed_out = outer_timed_out
        || fm_timed_out
        || session_timed_out
        || telemetry_timed_out
        || stdout_timed_out;

    let wall_secs = if outer_timed_out {
        raw_wall_secs
    } else if let Some(ref r) = parsed_result {
        r.duration_ms as f64 / 1000.0
    } else {
        raw_wall_secs
    };

    let task_status = if timed_out {
        TaskExecutionStatus::TaskTimedOut
    } else if let Some(ref t) = task_telemetry {
        t.task_status
    } else if exit_code == 0 {
        TaskExecutionStatus::TaskSucceeded
    } else if parsed_result
        .as_ref()
        .is_some_and(|r| r.patch_bytes > 0 || r.files_changed > 0)
    {
        TaskExecutionStatus::TaskPartial
    } else {
        TaskExecutionStatus::TaskFailed
    };

    RunOutcome {
        exit_code,
        timed_out,
        wall_secs,
        parsed_result,
        runner_process_finished: true,
        task_status,
        task_telemetry,
    }
}

fn toml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn write_bench_selfware_config(path: &Path, endpoint: &str, alias: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;
    let offline_line = if crate::boot::offline_fallback::is_process_offline_mode() {
        "offline_mode = true\n"
    } else {
        ""
    };
    let content = format!(
        "endpoint = {}\n\
         model = {}\n\
         temperature = 0.7\n\
         max_tokens = 32768\n\n\
         [agent]\n\
         {offline_line}native_function_calling = false\n\
         streaming = true\n\
         read_loop_policy = \"force_mutation\"\n\
         disable_turn_artifacts = false\n",
        toml_string(endpoint),
        toml_string(alias)
    );
    crate::session::checkpoint::write_bytes_atomically(path, content.as_bytes(), 0o644)?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct RunOutcome {
    pub exit_code: i32,
    pub timed_out: bool,
    pub wall_secs: f64,
    /// Parsed `SessionResult` when `--output-format json` was used and parsing
    /// succeeded.  `None` when the agent ran in text mode or JSON parsing failed.
    pub parsed_result: Option<crate::cli::headless::SessionResult>,
    /// True once the `selfware` runner subprocess finished or was reaped (`P1.4`).
    pub runner_process_finished: bool,
    /// Reconciled task outcome (`task_succeeded | task_partial | task_failed | task_timed_out`).
    pub task_status: crate::errors::TaskExecutionStatus,
    /// Structured filesystem vs Git telemetry emitted by the agent into `SELFWARE_RESULT_DIR`.
    pub task_telemetry: Option<crate::errors::TaskEffectsTelemetry>,
}

/// Capture `git diff` from `workdir`, including newly added files and excluding
/// selfware-internal scratch directories.
///
/// Mirrors the Python harness's exclusion list exactly so a Rust run produces
/// the same patch as `scripts/swebench_pro/run.py`:
///   `.selfware/`, `.claude/`, `__pycache__/`, `selfware.toml`, `*.bak`,
///   `**/*.bak`.
///
/// Also excludes selfware harness artifacts defensively. The harness normally
/// writes these outside the cloned repo, but stale relative paths must never
/// become submitted model patches.
pub fn capture_patch(workdir: &Path) -> Result<String> {
    // Stage changes into a temporary index so we do not mutate the user's real
    // git index. This makes capture_patch safe to call during a live benchmark.
    let tmp_index = workdir
        .join(".git")
        .join(format!("selfware-tmp-index-{}", std::process::id()));

    // After the agent ran, the workdir's `.git/config` is agent-writable:
    // neutralise repo-configured programs (filters, fsmonitor, textconv).
    let add_status = Command::new("git")
        .sanitized_env()
        .args(crate::safety::git_exec::hardening_args(
            workdir,
            crate::safety::git_exec::GitScope::Internal,
        ))
        .envs(crate::safety::git_exec::hardening_config_env(
            workdir,
            crate::safety::git_exec::GitScope::Internal,
        ))
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["-C"])
        .arg(workdir)
        .args(["add", "-A"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("failed to spawn git add -A for patch capture")?;
    if !add_status.success() {
        let _ = std::fs::remove_file(&tmp_index);
        anyhow::bail!("git add -A failed during patch capture: {}", add_status);
    }

    let out = Command::new("git")
        .sanitized_env()
        .args(crate::safety::git_exec::hardening_args(
            workdir,
            crate::safety::git_exec::GitScope::Internal,
        ))
        .envs(crate::safety::git_exec::hardening_config_env(
            workdir,
            crate::safety::git_exec::GitScope::Internal,
        ))
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["-C"])
        .arg(workdir)
        .args([
            "diff",
            "--cached",
            "--binary",
            "HEAD",
            "--",
            ".",
            ":(exclude).selfware/**",
            ":(exclude).claude/**",
            ":(exclude)__pycache__/**",
            ":(exclude)**/__pycache__/**",
            ":(exclude)selfware.toml",
            ":(exclude)reports/swebench_pro/**",
            ":(exclude)trace.jsonl",
            ":(exclude)**/trace.jsonl",
            ":(exclude)failure_mode.json",
            ":(exclude)**/failure_mode.json",
            ":(exclude)*.bak",
            ":(exclude)**/*.bak",
        ])
        .output()
        .with_context(|| format!("running git diff in {}", workdir.display()))?;

    let _ = std::fs::remove_file(&tmp_index);

    if !out.status.success() {
        bail!(
            "git diff failed (status={:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    String::from_utf8(out.stdout).map_err(|e| anyhow!("non-UTF8 patch: {}", e))
}

/// Shallow-clone `repo` at `base_commit` into `dest`.  Mirrors the
/// fetch-then-fall-back-to-clone strategy in run.py.
pub fn clone_instance(repo: &str, base_commit: &str, dest: &Path) -> Result<()> {
    if !super::dataset::is_safe_repo_slug(repo) {
        bail!(
            "unsafe repo slug {:?}: must be '<owner>/<repo>' with safe path components",
            repo
        );
    }
    if !super::dataset::is_safe_git_revision(base_commit) {
        bail!(
            "unsafe base_commit {:?}: must be a non-flag git revision token",
            base_commit
        );
    }

    let url = format!("https://github.com/{}.git", repo);
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(&url)?;

    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
            .with_context(|| format!("validating {}", parent.display()))?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            bail!("refusing symlink clone destination {}", dest.display());
        }
        std::fs::remove_dir_all(dest)
            .with_context(|| format!("removing existing dest {}", dest.display()))?;
    }
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
            .with_context(|| format!("re-validating {}", parent.display()))?;
    }

    use crate::safety::git_exec::{GitScope, SanitizedGitExt};
    // First strategy: init + fetch a single SHA.
    let init = Command::new("git")
        .sanitized_git(dest, GitScope::Internal)
        .arg("init")
        .arg(dest)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| "git init")?;

    if init.success() {
        let add_remote = Command::new("git")
            .sanitized_git(dest, GitScope::Internal)
            .args(["-C"])
            .arg(dest)
            .args(["remote", "add", "origin", &url])
            .status()?;
        let fetch = Command::new("git")
            .sanitized_git(dest, GitScope::Internal)
            .args(["-C"])
            .arg(dest)
            .args(["fetch", "--depth", "1", "origin", base_commit])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        let checkout = Command::new("git")
            .sanitized_git(dest, GitScope::Internal)
            .args(["-C"])
            .arg(dest)
            .args(["checkout", "FETCH_HEAD"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;

        if add_remote.success() && fetch.success() && checkout.success() {
            return Ok(());
        }
    }

    // Fallback: full shallow clone, then checkout.
    if dest.exists() {
        let _ = std::fs::remove_dir_all(dest);
    }
    let clone_status = Command::new("git")
        .sanitized_git(dest, GitScope::Internal)
        .args(["clone", "--filter=blob:none", "--depth", "200", &url])
        .arg(dest)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| "git clone fallback")?;
    if !clone_status.success() {
        bail!(
            "git clone fallback failed for {} (status={:?})",
            url,
            clone_status.code()
        );
    }
    let checkout_status = Command::new("git")
        .sanitized_git(dest, GitScope::Internal)
        .args(["-C"])
        .arg(dest)
        .args(["checkout", base_commit])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| "git checkout fallback")?;
    if !checkout_status.success() {
        bail!(
            "git checkout fallback failed for {}@{} (status={:?})",
            url,
            base_commit,
            checkout_status.code()
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/bench_harness/swebench_pro/harness/harness_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn run_selfware_rejects_planted_log_symlinks_and_symlinked_result_ancestors() {
        let tmp = tempfile::tempdir().unwrap();
        let workdir = tmp.path().join("workdir");
        std::fs::create_dir(&workdir).unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.log");
        std::fs::write(&outside_file, b"OUTSIDE_LOG_SENTINEL").unwrap();

        let sym_anc = tmp.path().join("sym_anc");
        symlink(&outside_dir, &sym_anc).unwrap();

        // 1. Symlinked result_dir ancestor -> fails before create_dir_all.
        let bad_result_dir = sym_anc.join("trial_1");
        let clean_log = tmp.path().join("agent.log");
        assert!(run_selfware(
            Path::new("/usr/bin/true"),
            &workdir,
            "noop",
            "q1",
            "http://127.0.0.1:8000/v1",
            Duration::from_secs(2),
            &clean_log,
            &bad_result_dir,
        )
        .is_err());
        assert!(!outside_dir.join("trial_1").exists());

        // 2. Planted symlink at log_path -> fails without truncating outside_file.
        let real_result_dir = tmp.path().join("real_result_dir");
        std::fs::create_dir(&real_result_dir).unwrap();
        let planted_log = real_result_dir.join("agent.log");
        symlink(&outside_file, &planted_log).unwrap();
        assert!(run_selfware(
            Path::new("/usr/bin/true"),
            &workdir,
            "noop",
            "q1",
            "http://127.0.0.1:8000/v1",
            Duration::from_secs(2),
            &planted_log,
            &real_result_dir,
        )
        .is_err());
        assert_eq!(
            std::fs::read(&outside_file).unwrap(),
            b"OUTSIDE_LOG_SENTINEL"
        );
    }

    #[test]
    fn a_p2_21_swebench_harness_refuses_remote_endpoint_and_github_clone_in_offline_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let clone_err = clone_instance(
            "architehc/selfware",
            "0123456789abcdef0123456789abcdef01234567",
            &tmp.path().join("cloned"),
        )
        .expect_err("GitHub clone must fail closed in --offline mode");
        assert!(clone_err.to_string().contains("offline_egress_blocked"));
        assert!(!tmp.path().join("cloned").exists());

        let workdir = tmp.path().join("work");
        let res_dir = tmp.path().join("res");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::create_dir_all(&res_dir).unwrap();
        let run_err = run_selfware(
            Path::new("/usr/bin/true"),
            &workdir,
            "noop",
            "q1",
            "https://api.example.com/v1",
            Duration::from_secs(2),
            &res_dir.join("agent.log"),
            &res_dir,
        )
        .expect_err("remote endpoint must fail closed in --offline mode");
        assert!(run_err.to_string().contains("offline_egress_blocked"));
    }

    #[test]
    fn p1_4_reconcile_swebench_run_outcome_never_greenwashes_timeout_checkpoints_or_failure_mode() {
        use crate::errors::TaskExecutionStatus;

        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("failure_mode.json"),
            r#"{"kind":"Timeout","evidence":"wall-clock timeout","advice":"increase wall time"}"#,
        )
        .unwrap();

        // Even if the subprocess returned exit_code 0, a recorded Timeout failure_mode
        // or timed-out telemetry checkpoint MUST reconcile to `timed_out == true` and
        // `TaskExecutionStatus::TaskTimedOut`, never `TaskSucceeded`.
        let reconciled = reconcile_swebench_run_outcome(0, false, 12.0, "", None, tmp.path());
        assert!(reconciled.runner_process_finished);
        assert!(reconciled.timed_out);
        assert_eq!(reconciled.task_status, TaskExecutionStatus::TaskTimedOut);
    }
}
