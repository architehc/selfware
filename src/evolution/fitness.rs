//! Fitness Function — Meta-SAB Scoring Engine
//!
//! Wraps the existing SAB (Selfware Agentic Benchmark) as a fitness function
//! for evolutionary evaluation. This module is PROTECTED — the evolution
//! daemon cannot modify it, preventing reward hacking.

use super::{FitnessMetrics, FitnessWeights, GenerationRating};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// SAB evaluation configuration
#[derive(Debug, Clone)]
pub struct SabConfig {
    /// Path to the SAB runner script
    pub runner_script: PathBuf,
    /// LLM endpoint for SAB evaluation
    pub endpoint: String,
    /// Model name
    pub model: String,
    /// Maximum parallel scenarios
    pub max_parallel: usize,
    /// Timeout per scenario
    pub scenario_timeout: Duration,
    /// Which scenarios to run (None = all 12)
    pub scenario_filter: Option<Vec<String>>,
    /// How many completed report directories to retain (default 10)
    pub report_retention: usize,
    /// Promoted or baseline report directories that must not be deleted
    pub exempt_reports: Vec<PathBuf>,
}

impl Default for SabConfig {
    fn default() -> Self {
        Self {
            runner_script: PathBuf::from("system_tests/projecte2e/run_full_sab.sh"),
            endpoint: "http://localhost:8000/v1".to_string(),
            model: "Qwen/Qwen3-Coder-Next-FP8".to_string(),
            max_parallel: 6,
            scenario_timeout: Duration::from_secs(3600),
            scenario_filter: None,
            report_retention: 10,
            exempt_reports: Vec::new(),
        }
    }
}

/// Host-side watchdog on a whole SAB run.
///
/// The runner enforces per-scenario ceilings (a 300 s stall kill, and an
/// absolute ceiling of the scenario timeout × 3), but nothing on this side
/// bounded the *runner*: a wedged `timeout` child or a stuck container left the
/// `try_wait` poll below sleeping forever, hanging the daemon until SIGTERM.
/// The default is deliberately generous — it exists to bound the run, not to
/// pace it — so it only fires once the runner's own ceilings have failed.
/// Override with [`SAB_DEADLINE_ENV`]; `0` disables the watchdog.
const DEFAULT_SAB_DEADLINE: Duration = Duration::from_secs(4 * 3600);

/// Env override for [`DEFAULT_SAB_DEADLINE`], in seconds (`0` disables).
const SAB_DEADLINE_ENV: &str = "SELFWARE_SAB_DEADLINE_SECS";

fn sab_deadline() -> Option<Duration> {
    parse_sab_deadline(std::env::var(SAB_DEADLINE_ENV).ok().as_deref())
}

/// Pure parsing core of [`sab_deadline`]: unset or unparseable falls back to the
/// default, and `0` disables the watchdog.
fn parse_sab_deadline(value: Option<&str>) -> Option<Duration> {
    match value {
        None => Some(DEFAULT_SAB_DEADLINE),
        Some(raw) => match raw.trim().parse::<u64>() {
            Ok(0) => None,
            Ok(secs) => Some(Duration::from_secs(secs)),
            Err(_) => {
                tracing::warn!("ignoring unparseable {SAB_DEADLINE_ENV}={raw:?}");
                Some(DEFAULT_SAB_DEADLINE)
            }
        },
    }
}

/// Result of a full SAB evaluation
#[derive(Debug, Clone)]
pub struct SabResult {
    pub aggregate_score: f64,
    pub scenario_scores: Vec<ScenarioScore>,
    /// `None` unless EVERY scenario reported usage. A partial sum is not a
    /// total, and presenting one as a total understates cost.
    pub total_tokens_used: Option<u64>,
    pub wall_clock: Duration,
    pub rating: GenerationRating,
    /// SHA-256 of the executable the runner actually ran.
    pub binary_sha256: String,
    /// Measured byte length of `pinned_selfware_bin` captured inside `run_sab`
    /// while `LeaseGuard` is held (`None` when constructed from raw report JSON alone).
    pub pinned_binary_bytes: Option<u64>,
    /// Target model identifier reported by the benchmark runner.
    pub model: Option<String>,
    /// Target endpoint URL reported by the benchmark runner.
    pub endpoint: Option<String>,
    pub run_id: String,
    pub report_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ScenarioScore {
    pub name: String,
    pub difficulty: Difficulty,
    pub score: f64,
    pub tests_passed: bool,
    pub broken_tests_fixed: bool,
    pub clean_exit: bool,
    /// `None` when the runner did not observe token usage.
    ///
    /// This was `u64` defaulting to 0, and zero tokens reads as perfect
    /// efficiency to the fitness weights — an unmeasured run scored better than
    /// a measured one.
    pub tokens_used: Option<u64>,
    pub duration: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Difficulty {
    Easy,
    Medium,
    Hard,
    Expert,
}

/// Bounded report GC: retain at most `keep_count` newest completed, unleased directories matching `prefix`.
/// Exempts directories in `exempt_paths` (e.g. promoted generation winners or active baselines).
pub fn prune_report_dirs(
    reports_dir: &Path,
    prefix: &str,
    keep_count: usize,
    exempt_paths: &[PathBuf],
) {
    if !reports_dir.exists() {
        return;
    }
    let entries = match std::fs::read_dir(reports_dir) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::warn!(
                "Failed to read report directory for pruning {}: {err}",
                reports_dir.display()
            );
            return;
        }
    };
    let mut eligible_dirs: Vec<(
        std::time::SystemTime,
        std::path::PathBuf,
        Option<std::fs::File>,
    )> = entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|s| s.starts_with(prefix))
                .unwrap_or(false)
                && e.path().is_dir()
        })
        .filter_map(|e| {
            let path = e.path();
            let mtime = e.metadata().ok()?.modified().ok()?;
            // 1. Check if exempt (e.g. promoted generation winner or baseline report)
            if exempt_paths.iter().any(|exempt| {
                let is_file = exempt.is_file()
                    || (!exempt.is_dir() && exempt.extension().is_some_and(|ext| ext == "json"));
                let exempt_dir = if is_file {
                    exempt.parent().unwrap_or(exempt)
                } else {
                    exempt
                };
                if exempt_dir == reports_dir {
                    return path == *exempt;
                }
                path == *exempt
                    || path == exempt_dir
                    || path.starts_with(exempt)
                    || path.starts_with(exempt_dir)
                    || exempt.starts_with(&path)
            }) {
                return None;
            }
            // 2. Check if active/leased by an in-flight run.
            // Treat the flock as authoritative: NEVER unlink a lease based solely on
            // recorded PID liveness, because surviving child processes can still hold the lock.
            let lease_path = path.join(".lease");
            let lease_pid_path = path.join(".lease_pid");
            // Check for completion marker or valid structured report
            let is_completed = path.join(".completed").exists()
                || path.join("sab_report.json").exists()
                || path.join("report.json").exists();

            let age = std::time::SystemTime::now()
                .duration_since(mtime)
                .unwrap_or_default();
            let is_recent = age < Duration::from_secs(7200);

            // If not completed and less than 2 hours old, consider it in-flight and protect it
            // without touching `.lease` or `.lease_pid`.
            if !is_completed && is_recent {
                return None;
            }

            #[cfg(unix)]
            let mut held_lease: Option<std::fs::File> = None;
            #[cfg(not(unix))]
            let held_lease: Option<std::fs::File> = None;
            if std::fs::symlink_metadata(&lease_path).is_ok() {
                #[cfg(unix)]
                {
                    match try_lock_verified_lease(&lease_path) {
                        Ok(locked_file) => held_lease = Some(locked_file),
                        Err(()) => return None,
                    }
                }
            }
            let _ = &lease_pid_path;
            Some((mtime, path, held_lease))
        })
        .collect();

    eligible_dirs.sort_by_key(|(mtime, _, _)| std::cmp::Reverse(*mtime));
    for (idx, (_, path, held_lease)) in eligible_dirs.into_iter().enumerate() {
        if idx < keep_count {
            unlock_and_drop_lease(held_lease);
            continue;
        }
        prune_leased_report_dir(&path, held_lease, |_, _| {});
    }
}

fn prune_leased_report_dir(
    path: &Path,
    held_lease: Option<std::fs::File>,
    mut before_unlock: impl FnMut(Option<&std::fs::File>, &Path),
) {
    let lease_path = path.join(".lease");
    #[cfg(unix)]
    let mut held_lease = held_lease;
    #[cfg(unix)]
    if held_lease.is_none() && std::fs::symlink_metadata(&lease_path).is_ok() {
        match try_lock_verified_lease(&lease_path) {
            Ok(locked_file) => held_lease = Some(locked_file),
            Err(()) => return,
        }
    }
    #[cfg(unix)]
    let locked_dev_ino = if let Some(ref f) = held_lease {
        use std::os::unix::fs::MetadataExt;
        match (f.metadata(), std::fs::symlink_metadata(&lease_path)) {
            (Ok(fm), Ok(pm)) if fm.dev() == pm.dev() && fm.ino() == pm.ino() => {
                Some((fm.dev(), fm.ino()))
            }
            _ => {
                unlock_and_drop_lease(held_lease);
                return;
            }
        }
    } else {
        None
    };

    tracing::info!("Pruning old benchmark report directory: {:?}", path);
    if let Err(e) = remove_report_dir_contents_preserving_lease(path) {
        tracing::warn!("Failed to remove pruned report contents {:?}: {}", path, e);
        unlock_and_drop_lease(held_lease);
        return;
    }

    before_unlock(held_lease.as_ref(), path);
    unlock_and_drop_lease(held_lease);

    #[cfg(unix)]
    if let Some((dev, ino)) = locked_dev_ino {
        unlink_if_same_unlocked_inode(&lease_path, dev, ino);
    }
    #[cfg(not(unix))]
    if lease_path.exists() {
        let _ = std::fs::remove_file(&lease_path);
    }

    match std::fs::remove_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
        Err(e) => {
            tracing::warn!("Failed to remove pruned report directory {:?}: {}", path, e);
        }
    }
}

fn remove_report_dir_contents_preserving_lease(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == ".lease" {
            continue;
        }
        let entry_path = entry.path();
        let meta = std::fs::symlink_metadata(&entry_path)?;
        if meta.file_type().is_dir() {
            std::fs::remove_dir_all(&entry_path)?;
        } else {
            std::fs::remove_file(&entry_path)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn try_lock_verified_lease(lease_path: &Path) -> std::result::Result<std::fs::File, ()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(lease_path)
        .map_err(|_| ())?;
    let rc = unsafe { nix::libc::flock(file.as_raw_fd(), nix::libc::LOCK_EX | nix::libc::LOCK_NB) };
    if rc != 0 {
        return Err(());
    }
    let same_inode = match (file.metadata(), std::fs::symlink_metadata(lease_path)) {
        (Ok(f_meta), Ok(p_meta)) => {
            !p_meta.file_type().is_symlink()
                && f_meta.dev() == p_meta.dev()
                && f_meta.ino() == p_meta.ino()
        }
        _ => false,
    };
    if !same_inode {
        unsafe {
            nix::libc::flock(file.as_raw_fd(), nix::libc::LOCK_UN);
        }
        return Err(());
    }
    Ok(file)
}

/// Verify via `lstat` + `O_NOFOLLOW` open + `fstat` (without holding any flock)
/// that `lease_path` resolves to the exact `(expected_dev, expected_ino)` regular
/// file with `nlink == 1`.
#[cfg(unix)]
fn verify_nofollow_same_single_link_regular_inode(
    lease_path: &Path,
    expected_dev: u64,
    expected_ino: u64,
) -> bool {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let Ok(pm_before) = std::fs::symlink_metadata(lease_path) else {
        return false;
    };
    if pm_before.file_type().is_symlink()
        || !pm_before.is_file()
        || pm_before.dev() != expected_dev
        || pm_before.ino() != expected_ino
        || pm_before.nlink() != 1
    {
        return false;
    }
    let Ok(nofollow_fd) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(lease_path)
    else {
        return false;
    };
    let matches = match (
        nofollow_fd.metadata(),
        std::fs::symlink_metadata(lease_path),
    ) {
        (Ok(fm), Ok(pm)) => {
            !pm.file_type().is_symlink()
                && pm.is_file()
                && fm.is_file()
                && fm.dev() == expected_dev
                && fm.ino() == expected_ino
                && pm.dev() == expected_dev
                && pm.ino() == expected_ino
                && fm.nlink() == 1
                && pm.nlink() == 1
        }
        _ => false,
    };
    drop(nofollow_fd);
    matches
}

/// Probe `lock_path` with `O_NOFOLLOW` + non-blocking `LOCK_EX | LOCK_NB`.
///
/// Returns `Ok(Some((dev, ino)))` when `lock_path` is an unheld regular file (unlocking
/// and closing the probe fd before returning), `Ok(None)` when `lock_path` does not
/// exist, and `Err(())` when actively locked, non-regular/symlinked, or concurrently
/// replaced during the probe.
#[cfg(unix)]
pub(crate) fn probe_unheld_lock_dev_ino(
    lock_path: &Path,
) -> std::result::Result<Option<(u64, u64)>, ()> {
    use std::os::unix::fs::MetadataExt;

    match std::fs::symlink_metadata(lock_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
        Ok(pm) if pm.file_type().is_symlink() || !pm.is_file() => return Err(()),
        Ok(_) => {}
    }
    let file = match try_lock_verified_lease(lock_path) {
        Ok(f) => f,
        Err(()) => {
            return match std::fs::symlink_metadata(lock_path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                _ => Err(()),
            };
        }
    };
    let dev_ino = file.metadata().ok().map(|m| (m.dev(), m.ino()));
    unlock_and_drop_lease(Some(file));
    dev_ino.map(Some).ok_or(())
}

/// Probe `lease_path` with `O_NOFOLLOW` + `LOCK_EX | LOCK_NB` to verify no other fd
/// holds an active flock on `(expected_dev, expected_ino)`, release and close that
/// probe fd (`LOCK_UN` + `drop`) BEFORE calling `remove_file`, and unlink only if a
/// fresh `O_NOFOLLOW` stat still confirms the exact same `(dev, ino)` regular file
/// with `nlink == 1`. If another process holds `LOCK_EX` or replaced the inode, leave
/// `lease_path` untouched.
#[cfg(unix)]
pub(crate) fn unlink_if_same_unlocked_inode(
    lease_path: &Path,
    expected_dev: u64,
    expected_ino: u64,
) -> bool {
    use std::os::unix::fs::MetadataExt;

    if !verify_nofollow_same_single_link_regular_inode(lease_path, expected_dev, expected_ino) {
        return false;
    }
    let Ok(recheck) = try_lock_verified_lease(lease_path) else {
        return false;
    };
    let matches_while_locked = match (recheck.metadata(), std::fs::symlink_metadata(lease_path)) {
        (Ok(fm), Ok(pm)) => {
            !pm.file_type().is_symlink()
                && pm.is_file()
                && fm.is_file()
                && fm.dev() == expected_dev
                && fm.ino() == expected_ino
                && pm.dev() == expected_dev
                && pm.ino() == expected_ino
                && fm.nlink() == 1
                && pm.nlink() == 1
        }
        _ => false,
    };
    // Release the flock BEFORE firing hooks or unlinking (so zero flock is held at
    // remove_file time), while keeping `recheck`'s open fd alive until remove_file
    // returns so Linux ext4/tmpfs cannot recycle `expected_ino` to a newly created
    // replacement file in the post-unlock window.
    unlock_lease_keep_fd(&recheck);
    if !matches_while_locked {
        drop(recheck);
        return false;
    }

    #[cfg(all(test, unix))]
    {
        let hook = UNLINK_AFTER_PROBE_UNLOCK_HOOK.with(|cell| cell.borrow_mut().take());
        if let Some(cb) = hook {
            cb(lease_path);
        }
    }

    if !verify_nofollow_same_single_link_regular_inode(lease_path, expected_dev, expected_ino) {
        drop(recheck);
        return false;
    }
    let removed = std::fs::remove_file(lease_path).is_ok();
    drop(recheck);
    removed
}

fn unlock_lease_keep_fd(file: &std::fs::File) {
    #[cfg(unix)]
    unsafe {
        use std::os::fd::AsRawFd;
        nix::libc::flock(file.as_raw_fd(), nix::libc::LOCK_UN);
    }
    #[cfg(not(unix))]
    let _ = file;
}

fn unlock_and_drop_lease(mut lease: Option<std::fs::File>) {
    if let Some(file) = lease.take() {
        unlock_lease_keep_fd(&file);
        drop(file);
    }
}

#[cfg(all(test, unix))]
type LeaseDropHook = Box<dyn FnOnce(&Path)>;

#[cfg(all(test, unix))]
std::thread_local! {
    static LEASE_DROP_AFTER_UNLOCK_HOOK: std::cell::RefCell<Option<LeaseDropHook>> =
        const { std::cell::RefCell::new(None) };
    static UNLINK_AFTER_PROBE_UNLOCK_HOOK: std::cell::RefCell<Option<LeaseDropHook>> =
        const { std::cell::RefCell::new(None) };
}

/// RAII lease guard to ensure `.lease_pid` and `.lease` are cleaned up on all exit paths,
/// including early returns and error conditions, without unlinking an inode currently
/// locked by a concurrent pruner or replaced on disk.
pub(crate) struct LeaseGuard {
    pub(crate) dir: PathBuf,
    pub(crate) lease_file: Option<std::fs::File>,
    #[cfg(unix)]
    pub(crate) locked_dev_ino: Option<(u64, u64)>,
}

impl LeaseGuard {
    pub(crate) fn new(dir: PathBuf, lease_file: std::fs::File) -> Self {
        #[cfg(unix)]
        let locked_dev_ino = {
            use std::os::unix::fs::MetadataExt;
            let lease_path = dir.join(".lease");
            match (
                lease_file.metadata(),
                std::fs::symlink_metadata(&lease_path),
            ) {
                (Ok(fm), Ok(pm))
                    if !pm.file_type().is_symlink()
                        && fm.dev() == pm.dev()
                        && fm.ino() == pm.ino() =>
                {
                    Some((fm.dev(), fm.ino()))
                }
                _ => None,
            }
        };
        Self {
            dir,
            lease_file: Some(lease_file),
            #[cfg(unix)]
            locked_dev_ino,
        }
    }
}

impl Drop for LeaseGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dir.join(".lease_pid"));
        let lease_path = self.dir.join(".lease");
        // Release LOCK_EX immediately while keeping the unlocked fd alive across
        // `unlink_if_same_unlocked_inode` so ext4/tmpfs cannot recycle `locked_dev_ino`
        // to a concurrent replacement `.lease` before our post-unlock inode check completes.
        let pinned_unlocked_fd = self.lease_file.take();
        if let Some(ref f) = pinned_unlocked_fd {
            unlock_lease_keep_fd(f);
        }

        #[cfg(all(test, unix))]
        {
            let hook = LEASE_DROP_AFTER_UNLOCK_HOOK.with(|cell| cell.borrow_mut().take());
            if let Some(cb) = hook {
                cb(&lease_path);
            }
        }

        #[cfg(unix)]
        if let Some((dev, ino)) = self.locked_dev_ino {
            let _ = unlink_if_same_unlocked_inode(&lease_path, dev, ino);
        }
        #[cfg(not(unix))]
        let _ = std::fs::remove_file(&lease_path);
        drop(pinned_unlocked_fd);
    }
}

/// RAII guard to terminate child benchmark process and its entire process group
/// (or Windows Job Object descendant tree) on drop, ensuring that cancellation
/// or early returns clean up running benchmark subprocesses.
struct SabProcessGroupGuard {
    child: Option<std::process::Child>,
    pg_guard: crate::tools::process_guard::ProcessGroupGuard,
}

impl SabProcessGroupGuard {
    #[cfg(all(test, unix))]
    fn new(child: std::process::Child) -> Self {
        let pg_guard = crate::tools::process_guard::ProcessGroupGuard::from_std_child(&child);
        Self::from_contained(child, pg_guard)
    }

    fn from_contained(
        child: std::process::Child,
        pg_guard: crate::tools::process_guard::ProcessGroupGuard,
    ) -> Self {
        Self {
            child: Some(child),
            pg_guard,
        }
    }

    /// Observe normal completion without releasing the leader pid, verify zero
    /// lingering Windows Job Object descendants remain (or fail closed), terminate
    /// any Unix process-group stragglers while that pgid is still pinned, then reap.
    fn try_finish(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };

        #[cfg(unix)]
        let status = {
            match crate::tools::process_guard::process_has_exited_without_reaping(child.id()) {
                Ok(false) => return Ok(None),
                Ok(true) => {}
                Err(error) => {
                    // Do not leave a retained pgid armed if another waiter
                    // already reaped the leader. If it is still running, Drop
                    // can safely terminate the group.
                    if !matches!(child.try_wait(), Ok(None)) {
                        self.pg_guard.disarm();
                        self.child = None;
                    }
                    return Err(error);
                }
            }
            if self
                .pg_guard
                .has_active_job_processes_after_grace(Duration::from_millis(150))
            {
                signal_sab_group(child.id(), nix::sys::signal::Signal::SIGKILL);
                let _ = self.pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
                self.pg_guard.kill();
                let _ = child.wait();
                self.child = None;
                return Err(std::io::Error::other(
                    "SAB runner left lingering descendant processes or unverified job accounting after exit; process tree terminated",
                ));
            }
            signal_sab_group(child.id(), nix::sys::signal::Signal::SIGKILL);
            child.wait()?
        };
        #[cfg(not(unix))]
        let status = match child.try_wait()? {
            Some(status) => {
                if self
                    .pg_guard
                    .has_active_job_processes_after_grace(Duration::from_millis(150))
                {
                    let _ = self.pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
                    self.pg_guard.kill();
                    self.child = None;
                    return Err(std::io::Error::other(
                        "SAB runner left lingering descendant processes or unverified job accounting after exit; process tree terminated",
                    ));
                }
                status
            }
            None => return Ok(None),
        };

        self.pg_guard.disarm();
        self.child = None;
        Ok(Some(status))
    }
}

impl Drop for SabProcessGroupGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            {
                // The child has not been reaped while held by the guard, so
                // its pid still pins the process-group identity for both
                // signals. SIGKILL reaches descendants that ignore SIGTERM.
                signal_sab_group(child.id(), nix::sys::signal::Signal::SIGTERM);
                std::thread::sleep(Duration::from_millis(100));
                signal_sab_group(child.id(), nix::sys::signal::Signal::SIGKILL);
            }
            self.pg_guard.kill();
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(unix)]
fn signal_sab_group(pgid: u32, signal: nix::sys::signal::Signal) {
    if let Ok(raw) = i32::try_from(pgid) {
        if raw > 1 {
            let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(raw), signal);
        }
    }
}

/// Run the full SAB benchmark and return structured results
pub fn run_sab(selfware_binary: &Path, config: &SabConfig) -> Result<SabResult, FitnessError> {
    let start = Instant::now();

    let reports_dir = config
        .runner_script
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("reports");
    prune_report_dirs(
        &reports_dir,
        "sab-",
        config.report_retention,
        &config.exempt_reports,
    );

    let unique_out_dir = reports_dir.join(format!("sab-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&unique_out_dir)
        .map_err(|e| FitnessError::SabRunFailed(e.to_string()))?;

    // Hold an exclusive non-blocking lock on .lease for the duration of the run
    let lease_path = unique_out_dir.join(".lease");
    #[cfg(unix)]
    let lease_file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(&lease_path)
            .map_err(|e| FitnessError::SabRunFailed(e.to_string()))?
    };
    #[cfg(not(unix))]
    let lease_file = std::fs::File::create(&lease_path)
        .map_err(|e| FitnessError::SabRunFailed(e.to_string()))?;
    #[cfg(unix)]
    unsafe {
        use std::os::fd::AsRawFd;
        let rc = nix::libc::flock(
            lease_file.as_raw_fd(),
            nix::libc::LOCK_EX | nix::libc::LOCK_NB,
        );
        if rc != 0 {
            return Err(FitnessError::SabRunFailed(format!(
                "failed to acquire exclusive lease lock: rc={rc}"
            )));
        }
    }
    let _ = crate::session::checkpoint::write_bytes_atomically(
        &unique_out_dir.join(".lease_pid"),
        std::process::id().to_string().as_bytes(),
        0o600,
    );
    let lease_guard = LeaseGuard::new(unique_out_dir.clone(), lease_file);

    if !selfware_binary.exists() {
        return Err(FitnessError::BinaryNotFound(selfware_binary.to_path_buf()));
    }

    // Pin the requested binary into unique_out_dir before launching the runner.
    // This decouples the evaluation from host builds (e.g. `cargo build --release`),
    // preventing concurrent builds from overwriting the binary mid-run during long suites.
    let pinned_binary = unique_out_dir.join("pinned_selfware_bin");
    std::fs::copy(selfware_binary, &pinned_binary).map_err(|e| {
        FitnessError::SabRunFailed(format!(
            "failed to pin binary '{}' into '{}': {e}",
            selfware_binary.display(),
            pinned_binary.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&pinned_binary) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&pinned_binary, perms);
        }
    }

    // Set up environment for SAB runner. Sanitize FIRST (before the
    // task-specific vars below): the runner script is project-controlled and
    // a bare child would inherit every credential on the box. Only the vars
    // the runner explicitly needs (scores, endpoint, model, pinned binary,
    // timeouts) are re-added; nothing else from the parent env crosses over.
    let mut cmd = Command::new("bash");
    crate::safety::process_env::sanitize_std_command_env_preserve(&mut cmd, &[]);
    cmd.arg(&config.runner_script)
        .env("OUT_DIR", &unique_out_dir)
        .env("SELFWARE_LEASE_HELD", "1")
        .env("ENDPOINT", &config.endpoint)
        .env("MODEL", &config.model)
        .env("MAX_PARALLEL", config.max_parallel.to_string())
        .env("SELFWARE_BINARY", pinned_binary.to_string_lossy().as_ref())
        .env("TIMEOUT", config.scenario_timeout.as_secs().to_string());
    if let Some(ref filter) = config.scenario_filter {
        if !filter.is_empty() {
            let filter_str = filter.join(",");
            cmd.env("SAB_FILTER", &filter_str);
            cmd.arg(&filter_str);
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let stdout_path = unique_out_dir.join("sab_stdout.log");
    let stderr_path = unique_out_dir.join("sab_stderr.log");
    let stdout_file = std::fs::File::create(&stdout_path)
        .map_err(|e| FitnessError::SabRunFailed(format!("failed to create stdout log: {e}")))?;
    let stderr_file = std::fs::File::create(&stderr_path)
        .map_err(|e| FitnessError::SabRunFailed(format!("failed to create stderr log: {e}")))?;

    cmd.stdin(std::process::Stdio::null())
        .stdout(stdout_file)
        .stderr(stderr_file);

    let (child, pg_guard) =
        crate::tools::process_guard::spawn_std_command_in_job_suspended(&mut cmd)
            .map_err(|e| FitnessError::SabRunFailed(e.to_string()))?;

    let mut child_guard = SabProcessGroupGuard::from_contained(child, pg_guard);

    let deadline = sab_deadline().map(|window| start + window);
    let exit_status = loop {
        match child_guard.try_finish() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(FitnessError::SabRunFailed(e.to_string())),
        }
        if crate::is_shutdown_requested() {
            return Err(FitnessError::SabRunFailed(
                "cancelled by shutdown signal".to_string(),
            ));
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                // Returning drops `child_guard`, whose Drop kills the runner's
                // whole process group — so the hung tree goes with us.
                return Err(FitnessError::SabRunFailed(format!(
                    "SAB run exceeded the host watchdog deadline of {}s; the runner's own \
                     per-scenario ceilings should have fired first (override with {SAB_DEADLINE_ENV}, \
                     0 disables)",
                    (deadline - start).as_secs()
                )));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }?;

    let wall_clock = start.elapsed();

    let stdout = crate::tools::file::read_to_string_capped(&stdout_path, 64 * 1024 * 1024)
        .unwrap_or_default();
    let stderr = crate::tools::file::read_to_string_capped(&stderr_path, 64 * 1024 * 1024)
        .unwrap_or_default();

    if !exit_status.success() {
        return Err(FitnessError::SabRunFailed(stderr));
    }

    if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
        &unique_out_dir.join(".completed"),
        b"",
        0o600,
    ) {
        tracing::warn!(
            "Failed to write .completed marker to {}: {e}",
            unique_out_dir.display()
        );
    }

    // Parse SAB output and record `pinned_binary_bytes` of `pinned_selfware_bin`
    // while `lease_guard` is still held so concurrent report pruning cannot
    // delete or replace the pinned binary or report before measurement finishes.
    let result = parse_sab_output(&stdout, wall_clock, &pinned_binary);
    drop(lease_guard);
    result
}

/// SHA-256 and positive byte length of a file from a single read, ensuring the
/// digest and byte size bound to `SabResult` describe the exact same bytes.
pub(crate) fn sha256_and_len_of(path: &Path) -> Result<(String, Option<u64>), FitnessError> {
    use sha2::{Digest, Sha256};
    let bytes =
        std::fs::read(path).map_err(|_| FitnessError::BinaryNotFound(path.to_path_buf()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let len = (!bytes.is_empty()).then_some(bytes.len() as u64);
    Ok((format!("{:x}", hasher.finalize()), len))
}

/// SHA-256 of a file, so a report can be checked against the binary requested.
pub(crate) fn sha256_of(path: &Path) -> Result<String, FitnessError> {
    sha256_and_len_of(path).map(|(digest, _)| digest)
}

/// Parse SAB runner output into structured results.
///
/// The runner prints `SAB_REPORT_JSON=<path>`; that file is the only accepted
/// source. The previous version searched stdout for any line containing
/// "reports/" and ".json", and when it found none fell back to scraping
/// `name: NN/100` lines out of the text and INVENTING outcomes from score
/// thresholds — `tests_passed = score >= 70`, `clean_exit = score >= 10`. Those
/// flags then fed promotion decisions. A parser that manufactures the facts it
/// reports cannot establish which scenarios passed, so it is gone: a run that
/// produces no structured report is an error, not a low score.
fn parse_sab_output(
    output: &str,
    wall_clock: Duration,
    requested_binary: &Path,
) -> Result<SabResult, FitnessError> {
    let report_path = output
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("SAB_REPORT_JSON="))
        .ok_or_else(|| {
            FitnessError::ReportParseFailed(
                "runner printed no SAB_REPORT_JSON= line; refusing to guess scores from text"
                    .into(),
            )
        })?;

    let content = crate::tools::file::read_to_string_capped(
        Path::new(report_path),
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    )
    .map_err(|e| FitnessError::ReportParseFailed(format!("{report_path}: {e}")))?;

    let (requested, pinned_binary_bytes) = sha256_and_len_of(requested_binary)?;
    let mut result = parse_sab_report_content(&content, Some(&requested))?;
    result.wall_clock = wall_clock;
    result.report_path = PathBuf::from(report_path);
    result.pinned_binary_bytes = pinned_binary_bytes;
    Ok(result)
}

/// Parse and strictly validate SAB report JSON content according to `sab-report/1` schema.
///
/// Shared canonical parser used across candidate evaluation (`fitness.rs`) and
/// investigative review / audit verification (`investigate.rs`).
pub fn parse_sab_report_content(
    content: &str,
    expected_binary_sha: Option<&str>,
) -> Result<SabResult, FitnessError> {
    let json: serde_json::Value = serde_json::from_str(content)
        .map_err(|e| FitnessError::ReportParseFailed(format!("corrupted JSON: {e}")))?;

    match json.get("schema").and_then(|v| v.as_str()) {
        Some("sab-report/1") => {}
        Some(other) => {
            return Err(FitnessError::ReportParseFailed(format!(
                "schema mismatch (found '{other}', expected 'sab-report/1')"
            )));
        }
        None => {
            return Err(FitnessError::ReportParseFailed(
                "corrupted: missing schema and scenarios array".into(),
            ));
        }
    }

    // Did the runner score the build we asked it to score?
    let evaluated = json
        .get("binary_sha256")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if let Some(expected) = expected_binary_sha {
        let expected = expected.trim();
        if !expected.is_empty()
            && (evaluated.is_empty() || !evaluated.eq_ignore_ascii_case(expected))
        {
            return Err(FitnessError::WrongBinaryEvaluated {
                requested: expected.to_string(),
                evaluated: evaluated.to_string(),
            });
        }
    }

    let expected = json["scenarios_expected"]
        .as_u64()
        .ok_or_else(|| FitnessError::IncompleteReport("scenarios_expected".into()))?;
    let scenarios = json["scenarios"]
        .as_array()
        .ok_or_else(|| FitnessError::IncompleteReport("scenarios".into()))?;
    if scenarios.is_empty() {
        return Err(FitnessError::IncompleteReport(
            "no scenarios in report; a suite with 0 scenarios is incomplete".into(),
        ));
    }
    if scenarios.len() as u64 != expected {
        return Err(FitnessError::IncompleteReport(format!(
            "{} of {expected} scenarios reported; a partial suite is not a score",
            scenarios.len()
        )));
    }

    let scenario_scores = scenarios
        .iter()
        .map(|s| {
            let field = |name: &str| -> Result<&serde_json::Value, FitnessError> {
                s.get(name)
                    .ok_or_else(|| FitnessError::IncompleteReport(name.to_string()))
            };
            Ok(ScenarioScore {
                name: field("name")?.as_str().unwrap_or("unknown").to_string(),
                difficulty: match s
                    .get("difficulty")
                    .and_then(|v| v.as_str())
                    .unwrap_or("medium")
                {
                    "easy" => Difficulty::Easy,
                    "medium" => Difficulty::Medium,
                    "hard" => Difficulty::Hard,
                    "expert" => Difficulty::Expert,
                    _ => Difficulty::Medium,
                },
                score: field("score")?
                    .as_f64()
                    .ok_or_else(|| FitnessError::IncompleteReport("score".into()))?,
                // Measured, not derived from a score threshold.
                tests_passed: field("tests_passed")?
                    .as_bool()
                    .ok_or_else(|| FitnessError::IncompleteReport("tests_passed".into()))?,
                broken_tests_fixed: field("broken_tests_fixed")?
                    .as_bool()
                    .ok_or_else(|| FitnessError::IncompleteReport("broken_tests_fixed".into()))?,
                clean_exit: field("clean_exit")?
                    .as_bool()
                    .ok_or_else(|| FitnessError::IncompleteReport("clean_exit".into()))?,
                // Explicit null means the runner did not observe it.
                tokens_used: s.get("tokens_used").and_then(|v| v.as_u64()),
                duration: Duration::from_secs(
                    field("duration_secs")?
                        .as_u64()
                        .ok_or_else(|| FitnessError::IncompleteReport("duration_secs".into()))?,
                ),
            })
        })
        .collect::<Result<Vec<_>, FitnessError>>()?;

    let mut seen_names = std::collections::HashSet::new();
    for s in &scenario_scores {
        if s.name.trim().is_empty() || s.name == "unknown" {
            return Err(FitnessError::ReportParseFailed(
                "scenario has missing or invalid name".into(),
            ));
        }
        if !s.score.is_finite() || !(0.0..=100.0).contains(&s.score) {
            return Err(FitnessError::ReportParseFailed(format!(
                "scenario {} has invalid score: {}",
                s.name, s.score
            )));
        }
        if !seen_names.insert(&s.name) {
            return Err(FitnessError::ReportParseFailed(format!(
                "duplicate scenario name in report: {}",
                s.name
            )));
        }
    }

    let aggregate =
        scenario_scores.iter().map(|s| s.score).sum::<f64>() / scenario_scores.len() as f64;

    if let Some(agg_score) = json.get("aggregate_score").and_then(|v| v.as_f64()) {
        if (agg_score - aggregate).abs() > 0.05 {
            return Err(FitnessError::ReportParseFailed(format!(
                "aggregate score mismatch (reported {agg_score:.2}, scenario average {aggregate:.2})"
            )));
        }
    }

    // A total only exists if every scenario reported. Summing the ones that did
    // and calling it the total understates cost by however many were missing.
    let total_tokens_used = scenario_scores
        .iter()
        .map(|s| s.tokens_used)
        .try_fold(0u64, |acc, t| t.map(|t| acc + t));

    let rating = match aggregate as u32 {
        85..=100 => GenerationRating::Bloom,
        60..=84 => GenerationRating::Grow,
        30..=59 => GenerationRating::Wilt,
        _ => GenerationRating::Frost,
    };

    let model = json
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let endpoint = json
        .get("endpoint")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(SabResult {
        aggregate_score: aggregate,
        scenario_scores,
        total_tokens_used,
        wall_clock: Duration::ZERO,
        rating,
        binary_sha256: evaluated.to_string(),
        pinned_binary_bytes: None,
        model,
        endpoint,
        run_id: json["run_id"].as_str().unwrap_or("unknown").to_string(),
        report_path: PathBuf::new(),
    })
}

/// DarwinX Non-Regression Invariant Violation
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DarwinXViolation {
    IdentityMismatch {
        baseline_model: Option<String>,
        candidate_model: Option<String>,
        baseline_endpoint: Option<String>,
        candidate_endpoint: Option<String>,
    },
    SuiteMismatch {
        missing_in_candidate: Vec<String>,
        unexpected_in_candidate: Vec<String>,
    },
    Regression {
        regressed_scenarios: Vec<String>,
    },
    UncleanExit {
        unclean_scenarios: Vec<String>,
    },
}

impl std::fmt::Display for DarwinXViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DarwinXViolation::IdentityMismatch {
                baseline_model,
                candidate_model,
                baseline_endpoint,
                candidate_endpoint,
            } => write!(
                f,
                "DarwinX Evaluation Identity violated: model/endpoint mismatch between baseline ({:?}, {:?}) and candidate ({:?}, {:?})",
                baseline_model, baseline_endpoint, candidate_model, candidate_endpoint
            ),
            DarwinXViolation::SuiteMismatch {
                missing_in_candidate,
                unexpected_in_candidate,
            } => write!(
                f,
                "DarwinX Suite Identity violated: missing in candidate: {:?}, unexpected: {:?}",
                missing_in_candidate, unexpected_in_candidate
            ),
            DarwinXViolation::Regression {
                regressed_scenarios,
            } => write!(
                f,
                "DarwinX Non-Regression invariant violated: {} baseline-passed scenario(s) failed in candidate: {:?}",
                regressed_scenarios.len(),
                regressed_scenarios
            ),
            DarwinXViolation::UncleanExit { unclean_scenarios } => write!(
                f,
                "DarwinX Clean-Exit invariant violated: {} paired scenario(s) exited uncleanly (clean_exit=false) in candidate: {:?}",
                unclean_scenarios.len(),
                unclean_scenarios
            ),
        }
    }
}

impl std::error::Error for DarwinXViolation {}

impl SabResult {
    /// DarwinX non-regression invariant:
    /// Passed(baseline) ∩ Failed(candidate) = ∅
    ///
    /// Any scenario that passed in the baseline MUST NOT fail in the candidate,
    /// the suite of scenarios evaluated must be identical, and the evaluation
    /// target identity (model and endpoint) must match.
    pub fn check_darwinx_non_regression(
        &self,
        candidate: &SabResult,
    ) -> Result<(), DarwinXViolation> {
        let is_valid_ident = |val: &Option<String>| -> bool {
            match val {
                Some(s) => !s.trim().is_empty(),
                None => false,
            }
        };

        if !is_valid_ident(&self.model)
            || !is_valid_ident(&candidate.model)
            || !is_valid_ident(&self.endpoint)
            || !is_valid_ident(&candidate.endpoint)
            || self.model != candidate.model
            || self.endpoint != candidate.endpoint
        {
            return Err(DarwinXViolation::IdentityMismatch {
                baseline_model: self.model.clone(),
                candidate_model: candidate.model.clone(),
                baseline_endpoint: self.endpoint.clone(),
                candidate_endpoint: candidate.endpoint.clone(),
            });
        }
        let baseline_names: std::collections::HashSet<&str> = self
            .scenario_scores
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        let candidate_names: std::collections::HashSet<&str> = candidate
            .scenario_scores
            .iter()
            .map(|s| s.name.as_str())
            .collect();

        let missing: Vec<String> = baseline_names
            .difference(&candidate_names)
            .map(|s| s.to_string())
            .collect();
        let unexpected: Vec<String> = candidate_names
            .difference(&baseline_names)
            .map(|s| s.to_string())
            .collect();

        if !missing.is_empty() || !unexpected.is_empty() {
            return Err(DarwinXViolation::SuiteMismatch {
                missing_in_candidate: missing,
                unexpected_in_candidate: unexpected,
            });
        }

        let candidate_scenarios: std::collections::HashMap<&str, &ScenarioScore> = candidate
            .scenario_scores
            .iter()
            .map(|s| (s.name.as_str(), s))
            .collect();

        let mut regressed = Vec::new();
        let mut unclean = Vec::new();
        for baseline_scenario in &self.scenario_scores {
            match candidate_scenarios.get(baseline_scenario.name.as_str()) {
                Some(cand_scenario) => {
                    if baseline_scenario.tests_passed && !cand_scenario.tests_passed {
                        regressed.push(baseline_scenario.name.clone());
                    }
                    if !cand_scenario.clean_exit {
                        unclean.push(baseline_scenario.name.clone());
                    }
                }
                None => {
                    if baseline_scenario.tests_passed {
                        regressed.push(baseline_scenario.name.clone());
                    }
                }
            }
        }

        if !regressed.is_empty() {
            Err(DarwinXViolation::Regression {
                regressed_scenarios: regressed,
            })
        } else if !unclean.is_empty() {
            Err(DarwinXViolation::UncleanExit {
                unclean_scenarios: unclean,
            })
        } else {
            Ok(())
        }
    }
}

/// Build a complete FitnessMetrics from SAB result + system measurements.
///
/// Binary size is computed strictly from `sab.pinned_binary_bytes` captured on
/// `pinned_selfware_bin` inside `run_sab` before `LeaseGuard` returns (`0.0` /
/// unmeasured when `None`). `_binary_path` is never stat'd after `run_sab`
/// returns because a concurrent rebuild can overwrite the caller's path.
pub fn build_fitness_metrics(
    sab: &SabResult,
    token_budget: u64,
    timeout_secs: f64,
    _binary_path: &Path,
    test_count: usize,
    total_tests: usize,
    max_binary_mb: f64,
) -> FitnessMetrics {
    let binary_size_mb = sab
        .pinned_binary_bytes
        .filter(|&bytes| bytes > 0)
        .map(|bytes| bytes as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);

    // Test pass percentage from pass rate
    let test_pass_pct = if total_tests > 0 {
        (test_count as f64 / total_tests as f64) * 100.0
    } else {
        0.0
    };

    FitnessMetrics {
        sab_score: sab.aggregate_score,
        tokens_used: sab.total_tokens_used,
        token_budget,
        wall_clock_secs: sab.wall_clock.as_secs_f64(),
        full_evaluation_secs: Some(sab.wall_clock.as_secs_f64()),
        timeout_secs,
        test_pass_pct,
        binary_size_mb,
        max_binary_size_mb: max_binary_mb,
        tests_passed: test_count,
        tests_total: total_tests,
        visual_score: 0.0,
        compile_verified: None,
        test_verified: None,
        clippy_verified: None,
        rustfmt_verified: None,
    }
}

/// Compare two fitness snapshots and return the delta
pub fn fitness_delta(
    baseline: &FitnessMetrics,
    candidate: &FitnessMetrics,
    weights: &FitnessWeights,
) -> f64 {
    weights.composite(candidate) - weights.composite(baseline)
}

#[derive(Debug)]
pub enum FitnessError {
    SabRunFailed(String),
    ReportParseFailed(String),
    BinaryNotFound(PathBuf),
    /// The runner scored a different executable than the one requested.
    ///
    /// The reason this exists: the runner ignored `SELFWARE_BINARY` and always
    /// built and ran its OWN repository's release binary, so every candidate
    /// was evaluated using the baseline build. Fitness could not tell the two
    /// apart. A mismatch must fail loudly rather than produce a number.
    WrongBinaryEvaluated {
        requested: String,
        evaluated: String,
    },
    /// The report omitted a field whose absence cannot be defaulted.
    IncompleteReport(String),
}

impl std::fmt::Display for FitnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SabRunFailed(msg) => write!(f, "SAB run failed: {}", msg),
            Self::ReportParseFailed(msg) => write!(f, "Failed to parse SAB report: {}", msg),
            Self::BinaryNotFound(p) => write!(f, "Binary not found: {}", p.display()),
            Self::WrongBinaryEvaluated {
                requested,
                evaluated,
            } => write!(
                f,
                "SAB scored the wrong executable: asked for {requested}, runner ran {evaluated}. \
                 The score describes a different build and must not be used."
            ),
            Self::IncompleteReport(msg) => {
                write!(f, "SAB report is missing required data: {msg}")
            }
        }
    }
}

impl std::error::Error for FitnessError {}

#[cfg(test)]
#[path = "../../tests/unit/evolution/fitness/fitness_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod lease_flock_discipline_tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn retained_report_dir_keeps_stable_lease_inode_and_replaced_locked_inode_blocks_prune() {
        let tmp = tempfile::tempdir().unwrap();
        let kept_dir = tmp.path().join("sab-kept");
        std::fs::create_dir(&kept_dir).unwrap();
        std::fs::File::create(kept_dir.join(".completed")).unwrap();
        std::fs::File::create(kept_dir.join(".lease")).unwrap();
        let before_ino = std::fs::symlink_metadata(kept_dir.join(".lease"))
            .unwrap()
            .ino();

        prune_report_dirs(tmp.path(), "sab-", 1, &[]);
        assert!(kept_dir.exists());
        let after_meta = std::fs::symlink_metadata(kept_dir.join(".lease"))
            .expect("retained dir must not unlink .lease while probing");
        assert_eq!(after_meta.ino(), before_ino);
    }

    #[test]
    fn pruned_report_dir_keeps_lease_linked_while_flocked_and_unlocks_before_unlink() {
        use std::os::fd::AsRawFd;

        let tmp = tempfile::tempdir().unwrap();
        let pruned_dir = tmp.path().join("sab-pruned");
        std::fs::create_dir_all(pruned_dir.join("sub")).unwrap();
        std::fs::write(pruned_dir.join(".completed"), b"done").unwrap();
        std::fs::write(pruned_dir.join("sab_report.json"), b"{}").unwrap();
        std::fs::write(pruned_dir.join("sub/log.txt"), b"log").unwrap();
        let lease_path = pruned_dir.join(".lease");
        std::fs::File::create(&lease_path).unwrap();

        let locked = try_lock_verified_lease(&lease_path).expect("acquire pruning lease");
        let mut observed_while_locked = false;
        prune_leased_report_dir(&pruned_dir, Some(locked), |lease_opt, dir| {
            observed_while_locked = true;
            let lease_file = lease_opt.expect("lease FD must still be open before unlock");
            let fd_meta = lease_file.metadata().unwrap();
            assert!(
                fd_meta.nlink() >= 1,
                "open .lease inode must remain linked (nlink >= 1) while flocked, got {}",
                fd_meta.nlink()
            );
            let path_meta = std::fs::symlink_metadata(dir.join(".lease"))
                .expect(".lease directory entry must still exist while flock FD is open");
            assert_eq!(path_meta.ino(), fd_meta.ino());
            assert!(!dir.join("sab_report.json").exists());
            assert!(!dir.join(".completed").exists());
            assert!(!dir.join("sub").exists());

            let probe = std::fs::File::open(dir.join(".lease")).unwrap();
            let rc = unsafe {
                nix::libc::flock(probe.as_raw_fd(), nix::libc::LOCK_EX | nix::libc::LOCK_NB)
            };
            assert_ne!(rc, 0, "pruning flock must still block concurrent lockers");
        });

        assert!(observed_while_locked);
        assert!(
            !pruned_dir.exists(),
            "pruned dir and .lease removed after unlock"
        );
    }

    #[test]
    fn unlink_if_same_unlocked_inode_releases_probe_flock_before_remove_file() {
        use std::os::fd::AsRawFd;

        let tmp = tempfile::tempdir().unwrap();

        // 1. At the exact pre-unlink instant (after probe check), ZERO fd holds a flock
        //    and the directory entry is STILL linked (nlink == 1).
        let lease_path = tmp.path().join(".lease");
        std::fs::write(&lease_path, b"1").unwrap();
        let meta = std::fs::symlink_metadata(&lease_path).unwrap();
        let (dev, ino) = (meta.dev(), meta.ino());

        let observed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed_clone = std::sync::Arc::clone(&observed);
        UNLINK_AFTER_PROBE_UNLOCK_HOOK.with(|cell| {
            *cell.borrow_mut() = Some(Box::new(move |path| {
                let pm = std::fs::symlink_metadata(path)
                    .expect(".lease must still be linked on disk after probe unlock");
                assert_eq!((pm.dev(), pm.ino()), (dev, ino));
                assert_eq!(pm.nlink(), 1, "inode must remain linked before remove_file");

                let probe = std::fs::File::open(path).unwrap();
                let rc = unsafe {
                    nix::libc::flock(probe.as_raw_fd(), nix::libc::LOCK_EX | nix::libc::LOCK_NB)
                };
                assert_eq!(
                    rc, 0,
                    "probe flock must be LOCK_UN'd and closed BEFORE remove_file"
                );
                unsafe {
                    nix::libc::flock(probe.as_raw_fd(), nix::libc::LOCK_UN);
                }
                drop(probe);
                observed_clone.store(true, std::sync::atomic::Ordering::SeqCst);
            }));
        });

        assert!(unlink_if_same_unlocked_inode(&lease_path, dev, ino));
        assert!(observed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!lease_path.exists());

        // 2. If the inode is replaced right after probe unlock, post-unlock O_NOFOLLOW
        //    verification leaves the replacement inode untouched.
        let replaced_path = tmp.path().join("replaced.lock");
        std::fs::write(&replaced_path, b"old").unwrap();
        let old_meta = std::fs::symlink_metadata(&replaced_path).unwrap();
        let new_dev_ino = std::sync::Arc::new(std::sync::Mutex::new(None));
        let new_dev_ino_clone = std::sync::Arc::clone(&new_dev_ino);
        UNLINK_AFTER_PROBE_UNLOCK_HOOK.with(|cell| {
            *cell.borrow_mut() = Some(Box::new(move |path| {
                std::fs::remove_file(path).unwrap();
                std::fs::write(path, b"new").unwrap();
                let nm = std::fs::symlink_metadata(path).unwrap();
                *new_dev_ino_clone.lock().unwrap() = Some((nm.dev(), nm.ino()));
            }));
        });

        assert!(!unlink_if_same_unlocked_inode(
            &replaced_path,
            old_meta.dev(),
            old_meta.ino()
        ));
        let final_meta = std::fs::symlink_metadata(&replaced_path)
            .expect("replacement lock file must remain untouched");
        assert_eq!(
            Some((final_meta.dev(), final_meta.ino())),
            *new_dev_ino.lock().unwrap()
        );
    }
}
