//! Unified Phi Fox Arena profile, Debt Boss state machine, and Grounded Boss Drills.
//!
//! Shared across the native ratatui TUI (`src/ui/tui/phi_arena.rs`) and the Web
//! Policy Twin (`src/evolve/server/phi_activity.rs`) so both surfaces read and
//! write a single canonical `.selfware/phi/arena_profile.json` schema without
//! clobbering fields or duplicating boss/drill evaluation logic.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_PROFILE_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_SCAN_BYTES: u64 = 128 * 1024;

static TMP_PROFILE_SEQ: AtomicU64 = AtomicU64::new(0);
static FAILED_ARENA_PROFILE_LOADS: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
static FAILED_ARENA_PROFILE_SAVES: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
static ARENA_PROFILE_PROCESS_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<ProcessArenaLock>>>> =
    OnceLock::new();

#[derive(Default)]
struct ProcessArenaLock {
    locked: Mutex<bool>,
    cvar: std::sync::Condvar,
}

impl ProcessArenaLock {
    fn lock_owned(self: Arc<Self>) -> OwnedProcessArenaGuard {
        let mut guard = self.locked.lock().unwrap_or_else(|e| e.into_inner());
        while *guard {
            guard = self.cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        *guard = true;
        drop(guard);
        OwnedProcessArenaGuard { lock: self }
    }
}

struct OwnedProcessArenaGuard {
    lock: Arc<ProcessArenaLock>,
}

impl Drop for OwnedProcessArenaGuard {
    fn drop(&mut self) {
        let mut guard = self.lock.locked.lock().unwrap_or_else(|e| e.into_inner());
        *guard = false;
        self.lock.cvar.notify_one();
    }
}

fn process_arena_profile_lock(validated_root: &Path) -> Arc<ProcessArenaLock> {
    let registry = ARENA_PROFILE_PROCESS_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        guard
            .entry(validated_root.to_path_buf())
            .or_insert_with(|| Arc::new(ProcessArenaLock::default())),
    )
}

struct ArenaProfileLockGuard {
    // Declared BEFORE `_process_guard` so `ArenaProfileLockGuard::drop` unlocks `lock_file`
    // and closes its file descriptor BEFORE `_process_guard` releases the in-process lock.
    lock_file: File,
    _process_guard: OwnedProcessArenaGuard,
}

impl Drop for ArenaProfileLockGuard {
    fn drop(&mut self) {
        let _ = self.lock_file.unlock();
    }
}

fn acquire_arena_profile_lock(validated_root: &Path) -> std::io::Result<ArenaProfileLockGuard> {
    let process_guard = process_arena_profile_lock(validated_root).lock_owned();

    #[cfg(unix)]
    let lock_file = {
        use nix::libc;
        use std::os::fd::{AsRawFd, FromRawFd};

        let root_dir = open_root_dir_nofollow(validated_root)?;
        let selfware_dir = ensure_child_dir_nofollow(&root_dir, ".selfware")?;
        let phi_dir = ensure_child_dir_nofollow(&selfware_dir, "phi")?;
        let c_lock = std::ffi::CString::new("arena_profile.json.lock")?;
        let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
        let stat_rc = unsafe {
            libc::fstatat(
                phi_dir.as_raw_fd(),
                c_lock.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if stat_rc == 0 {
            if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing symlinked or non-regular arena_profile.json.lock",
                ));
            }
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(err);
            }
        }
        let flags = libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        let fd = unsafe { libc::openat(phi_dir.as_raw_fd(), c_lock.as_ptr(), flags, 0o600) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        unsafe { File::from_raw_fd(fd) }
    };
    #[cfg(not(unix))]
    let lock_file = {
        let selfware_path = validated_root.join(".selfware");
        let phi_path = selfware_path.join("phi");
        for dir in [&selfware_path, &phi_path] {
            match std::fs::symlink_metadata(dir) {
                Ok(m) if !m.file_type().is_symlink() && m.is_dir() => {}
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("refusing symlink or non-directory {}", dir.display()),
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir(dir)?;
                }
                Err(e) => return Err(e),
            }
        }
        let lock_path = phi_path.join("arena_profile.json.lock");
        if let Ok(m) = std::fs::symlink_metadata(&lock_path) {
            if m.file_type().is_symlink() || !m.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing symlinked or non-regular arena_profile.json.lock",
                ));
            }
        }
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)?
    };

    lock_file.lock()?;
    Ok(ArenaProfileLockGuard {
        lock_file,
        _process_guard: process_guard,
    })
}

fn failed_arena_profile_loads() -> &'static Mutex<HashMap<PathBuf, String>> {
    FAILED_ARENA_PROFILE_LOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn failed_arena_profile_saves() -> &'static Mutex<HashMap<PathBuf, String>> {
    FAILED_ARENA_PROFILE_SAVES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn latch_arena_profile_load_error(canon_root: &Path, reason: impl Into<String>) {
    let mut guard = failed_arena_profile_loads()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.insert(canon_root.to_path_buf(), reason.into());
}

fn clear_arena_profile_load_error(canon_root: &Path) {
    let mut guard = failed_arena_profile_loads()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.remove(canon_root);
}

fn latched_arena_profile_load_error(canon_root: &Path) -> Option<String> {
    failed_arena_profile_loads()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(canon_root)
        .cloned()
}

fn latch_arena_profile_save_error(canon_root: &Path, reason: impl Into<String>) {
    let mut guard = failed_arena_profile_saves()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.insert(canon_root.to_path_buf(), reason.into());
}

fn clear_arena_profile_save_error(canon_root: &Path) {
    let mut guard = failed_arena_profile_saves()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.remove(canon_root);
}

fn latched_arena_profile_save_error(canon_root: &Path) -> Option<String> {
    failed_arena_profile_saves()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(canon_root)
        .cloned()
}

/// Return any latched arena profile load or save error for `workspace_root`.
pub fn arena_profile_persistence_error(workspace_root: &Path) -> Option<String> {
    let key = arena_latch_key(workspace_root);
    latched_arena_profile_save_error(&key)
        .or_else(|| latched_arena_profile_save_error(workspace_root))
        .or_else(|| latched_arena_profile_load_error(&key))
        .or_else(|| latched_arena_profile_load_error(workspace_root))
}

fn default_schema_version() -> u32 {
    1
}

fn default_level() -> u32 {
    1
}

fn default_best_streak() -> f64 {
    1.0
}

/// Persistent Grounded XP & Achievements profile stored at `.selfware/phi/arena_profile.json`.
///
/// Every field carries `#[serde(default)]` so TUI and Web Arena updates are 100%
/// forward- and backward-compatible across sessions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhiArenaProfile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub xp: u64,
    #[serde(default = "default_level")]
    pub level: u32,
    #[serde(default = "default_best_streak")]
    pub best_streak: f64,
    #[serde(default)]
    pub bosses_slain: u32,
    #[serde(default)]
    pub drills_completed: u32,
    #[serde(default)]
    pub citations_inspected: u32,
    #[serde(default)]
    pub achievements: Vec<String>,
    /// Populated when `.selfware/phi/arena_profile.json` failed to load for a
    /// non-`NotFound` reason (symlink, non-directory, permission error,
    /// oversized/hard-linked file, or corrupt/unsupported JSON). Blocks
    /// [`save_arena_profile`] from overwriting the existing file with defaults.
    #[serde(skip)]
    pub load_error: Option<String>,
    /// Populated when the most recent [`save_arena_profile`] attempt for this
    /// workspace failed to persist or fsync `.selfware/phi/arena_profile.json`.
    #[serde(skip)]
    pub save_error: Option<String>,
}

impl Default for PhiArenaProfile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            xp: 0,
            level: 1,
            best_streak: 1.0,
            bosses_slain: 0,
            drills_completed: 0,
            citations_inspected: 0,
            achievements: Vec::new(),
            load_error: None,
            save_error: None,
        }
    }
}

impl PhiArenaProfile {
    pub fn recompute_level_and_achievements(
        &mut self,
        current_streak: f64,
        drained_hp: u64,
        cleared_failing_run: bool,
    ) {
        if current_streak > self.best_streak {
            self.best_streak = (current_streak * 100.0).round() / 100.0;
        }
        self.level = 1 + (self.xp / 100) as u32;

        if self.citations_inspected >= 1 {
            self.unlock("first_laser_lock");
        }
        if drained_hp >= 100 || self.xp >= 100 {
            self.unlock("debt_slayer_i");
        }
        if cleared_failing_run {
            self.unlock("hydra_hunter");
        }
        if self.best_streak >= 1.61 {
            self.unlock("golden_spiral");
        }
        if self.drills_completed >= 3 {
            self.unlock("drill_master");
        }
    }

    pub fn unlock(&mut self, id: &str) -> bool {
        if !self.achievements.iter().any(|a| a == id) {
            self.achievements.push(id.to_string());
            true
        } else {
            false
        }
    }

    /// Recompute level and unlock any newly earned badges, returning their JSON descriptors.
    pub fn refresh_badges(&mut self) -> Vec<Value> {
        self.level = 1 + (self.xp / 100) as u32;
        let mut unlocked = Vec::new();
        for (cond, id) in [
            (self.citations_inspected >= 1, "first_laser_lock"),
            (self.xp >= 100, "debt_slayer_i"),
            (self.bosses_slain >= 1, "hydra_hunter"),
            (self.best_streak >= 1.61, "golden_spiral"),
            (self.drills_completed >= 3, "drill_master"),
        ] {
            if cond && self.unlock(id) {
                unlocked.push(json!({
                    "id": id,
                    "title": achievement_badge_title(id),
                }));
            }
        }
        unlocked
    }

    /// Serialize to the public JSON shape consumed by `/api/phi/arena`.
    pub fn to_public_json(&self) -> Value {
        let badges: Vec<Value> = self
            .achievements
            .iter()
            .map(|id| {
                json!({
                    "id": id,
                    "title": achievement_badge_title(id),
                })
            })
            .collect();
        json!({
            "schema_version": self.schema_version,
            "xp": self.xp,
            "level": self.level,
            "best_streak": self.best_streak,
            "bosses_slain": self.bosses_slain,
            "citations_inspected": self.citations_inspected,
            "drills_completed": self.drills_completed,
            "achievements": self.achievements,
            "achievement_badges": badges,
            "load_error": self.load_error,
            "save_error": self.save_error,
            "persistence_degraded": self.load_error.is_some() || self.save_error.is_some(),
        })
    }
}

/// Human-readable title for each achievement ID.
pub fn achievement_badge_title(id: &str) -> &'static str {
    match id {
        "first_laser_lock" => "🏆 Optical Lock",
        "debt_slayer_i" => "🏆 Debt Slayer I",
        "hydra_hunter" => "🏆 Hydra Hunter",
        "golden_spiral" => "🏆 Golden Spiral (1.61x φ)",
        "drill_master" => "🏆 Drill Master",
        "formal_sentinel" => "🏆 Lean 4 Proof Sentinel",
        _ => "🏆 Grounded Sentinel",
    }
}

#[cfg(unix)]
fn open_child_nofollow(
    parent: &File,
    name: &std::ffi::OsStr,
    directory: bool,
) -> std::io::Result<File> {
    use nix::libc;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let c_name = std::ffi::CString::new(name.as_bytes())?;
    let flags = libc::O_RDONLY
        | libc::O_CLOEXEC
        | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: `parent` owns a live directory fd and `c_name` is NUL-terminated.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), c_name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn arena_latch_key(workspace_root: &Path) -> PathBuf {
    if workspace_root.is_absolute() {
        workspace_root.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(workspace_root))
            .unwrap_or_else(|_| workspace_root.to_path_buf())
    }
}

/// Validate `workspace_root` and every ancestor component with `symlink_metadata`,
/// refusing any symlink except macOS `/var -> private/var`, `/tmp -> private/tmp`,
/// and `/etc -> private/etc` firmlinks before any directory open or write.
fn validate_workspace_root_ancestors(workspace_root: &Path) -> std::io::Result<PathBuf> {
    let abs = if workspace_root.is_absolute() {
        workspace_root.to_path_buf()
    } else {
        std::env::current_dir()?.join(workspace_root)
    };
    let mut cur = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::Prefix(p) => {
                cur.push(p.as_os_str());
                continue;
            }
            std::path::Component::RootDir => {
                cur.push(comp.as_os_str());
                continue;
            }
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                cur.pop();
            }
            std::path::Component::Normal(part) => {
                cur.push(part);
            }
        }
        if cur.as_os_str().is_empty() {
            continue;
        }
        if is_macos_system_root_symlink(&cur) {
            let meta = std::fs::metadata(&cur)?;
            if !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("workspace ancestor {} is not a directory", cur.display()),
                ));
            }
            continue;
        }
        let meta = std::fs::symlink_metadata(&cur)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing symlink or non-directory workspace ancestor {}",
                    cur.display()
                ),
            ));
        }
    }
    Ok(cur)
}

#[cfg(unix)]
fn open_root_dir_nofollow(validated_root: &Path) -> std::io::Result<File> {
    use nix::libc;
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    let c_path = std::ffi::CString::new(validated_root.as_os_str().as_bytes())?;
    let nofollow = if is_macos_system_root_symlink(validated_root) {
        0
    } else {
        libc::O_NOFOLLOW
    };
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NONBLOCK | nofollow;
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn ensure_child_dir_nofollow(parent: &File, name: &str) -> std::io::Result<File> {
    use nix::libc;
    use std::os::fd::AsRawFd;

    let c_name = std::ffi::CString::new(name)?;
    // SAFETY: `parent` owns a live directory fd and `c_name` is NUL-terminated.
    let rc = unsafe { libc::mkdirat(parent.as_raw_fd(), c_name.as_ptr(), 0o700) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(err);
        }
    }
    open_child_nofollow(parent, std::ffi::OsStr::new(name), true)
}

/// Checked loader for `.selfware/phi/arena_profile.json` distinguishing genuine
/// `NotFound` (`Ok(PhiArenaProfile::default())` with `load_error == None`) from
/// symlinks, non-directories, permission/stat failures, hardlinks, oversized
/// files, and corrupt or unsupported JSON (`Err(...)`, latching overwrite refusal).
pub fn try_load_arena_profile(workspace_root: &Path) -> Result<PhiArenaProfile, String> {
    let raw_latch_key = arena_latch_key(workspace_root);
    let root_path = match validate_workspace_root_ancestors(workspace_root) {
        Ok(p) => p,
        Err(e) => {
            let msg = format!(
                "failed to validate workspace root {}: {e}",
                workspace_root.display()
            );
            latch_arena_profile_load_error(&raw_latch_key, msg.clone());
            return Err(msg);
        }
    };

    let res = (|| -> Result<PhiArenaProfile, String> {
        let selfware_path = root_path.join(".selfware");
        match std::fs::symlink_metadata(&selfware_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PhiArenaProfile::default());
            }
            Err(e) => {
                return Err(format!(
                    "failed to inspect {}: {e}",
                    selfware_path.display()
                ))
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(format!(
                        "refusing symlink or non-directory {}",
                        selfware_path.display()
                    ));
                }
            }
        }

        let phi_path = selfware_path.join("phi");
        match std::fs::symlink_metadata(&phi_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PhiArenaProfile::default());
            }
            Err(e) => return Err(format!("failed to inspect {}: {e}", phi_path.display())),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(format!(
                        "refusing symlink or non-directory {}",
                        phi_path.display()
                    ));
                }
            }
        }

        let target = phi_path.join("arena_profile.json");
        match std::fs::symlink_metadata(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PhiArenaProfile::default());
            }
            Err(e) => return Err(format!("failed to inspect {}: {e}", target.display())),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(format!(
                        "refusing symlink or non-regular {}",
                        target.display()
                    ));
                }
                if meta.len() > MAX_PROFILE_BYTES {
                    return Err(format!(
                        "{} exceeds {MAX_PROFILE_BYTES}-byte arena profile cap",
                        target.display()
                    ));
                }
            }
        }

        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::MetadataExt;
            let root_dir = open_root_dir_nofollow(&root_path)
                .map_err(|e| format!("failed to open {}: {e}", root_path.display()))?;
            let selfware_dir = open_child_nofollow(&root_dir, ".selfware".as_ref(), true)
                .map_err(|e| format!("failed to open .selfware without following symlinks: {e}"))?;
            let phi_dir =
                open_child_nofollow(&selfware_dir, "phi".as_ref(), true).map_err(|e| {
                    format!("failed to open .selfware/phi without following symlinks: {e}")
                })?;
            let file = open_child_nofollow(&phi_dir, "arena_profile.json".as_ref(), false)
                .map_err(|e| format!("failed to open arena_profile.json: {e}"))?;
            let meta = file
                .metadata()
                .map_err(|e| format!("failed to stat opened arena_profile.json: {e}"))?;
            if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_PROFILE_BYTES {
                return Err(format!(
                    "refusing non-regular, hard-linked (nlink={}), or oversized ({} bytes) arena_profile.json",
                    meta.nlink(),
                    meta.len()
                ));
            }
            file
        };
        #[cfg(not(unix))]
        let file = {
            #[cfg(windows)]
            {
                use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
                let f = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(
                        windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
                    )
                    .open(&target)
                    .map_err(|e| format!("failed to open {}: {e}", target.display()))?;
                let fm = f
                    .metadata()
                    .map_err(|e| format!("failed to stat {}: {e}", target.display()))?;
                if fm.file_attributes()
                    & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                    != 0
                    || !fm.is_file()
                    || fm.len() > MAX_PROFILE_BYTES
                {
                    return Err(
                        "refusing reparse point, non-regular, or oversized arena_profile.json"
                            .to_string(),
                    );
                }
                f
            }
            #[cfg(not(windows))]
            {
                File::open(&target)
                    .map_err(|e| format!("failed to open {}: {e}", target.display()))?
            }
        };

        let mut buf = Vec::new();
        file.take(MAX_PROFILE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read arena_profile.json: {e}"))?;
        if (buf.len() as u64) > MAX_PROFILE_BYTES {
            return Err(format!(
                "arena_profile.json exceeds {MAX_PROFILE_BYTES}-byte cap"
            ));
        }
        let mut parsed = serde_json::from_slice::<PhiArenaProfile>(&buf)
            .map_err(|e| format!("corrupt arena_profile.json: {e}"))?;
        if parsed.schema_version != 1 {
            return Err(format!(
                "unsupported arena_profile.json schema_version {}",
                parsed.schema_version
            ));
        }
        parsed.level = 1 + (parsed.xp / 100) as u32;
        parsed.load_error = None;
        Ok(parsed)
    })();

    match &res {
        Ok(_) => {
            clear_arena_profile_load_error(&root_path);
            clear_arena_profile_load_error(&raw_latch_key);
        }
        Err(reason) => {
            latch_arena_profile_load_error(&root_path, reason.clone());
            latch_arena_profile_load_error(&raw_latch_key, reason.clone());
        }
    }
    res
}

/// Safely load `.selfware/phi/arena_profile.json` rejecting symlinks, hardlinks, and oversized files.
///
/// Only genuine `NotFound` returns a clean default (`load_error == None`); any
/// stat, symlink, permission, size, or JSON failure populates `load_error` and
/// latches the workspace root so [`save_arena_profile`] refuses to overwrite it.
pub fn load_arena_profile(workspace_root: &Path) -> PhiArenaProfile {
    let raw_latch_key = arena_latch_key(workspace_root);
    let save_err = latched_arena_profile_save_error(&raw_latch_key)
        .or_else(|| latched_arena_profile_save_error(workspace_root));
    match try_load_arena_profile(workspace_root) {
        Ok(mut profile) => {
            profile.save_error = save_err;
            profile
        }
        Err(err) => PhiArenaProfile {
            load_error: Some(err),
            save_error: save_err,
            ..PhiArenaProfile::default()
        },
    }
}

/// Atomically persist `.selfware/phi/arena_profile.json` under an exclusive advisory
/// lock on `.selfware/phi/arena_profile.json.lock` when `.selfware/phi` is free of
/// symlinks and no prior load failure is latched against an existing file.
///
/// Propagates write, rename, and directory `fsync` errors, emitting `tracing::error!`
/// and latching degraded persistence status on failure.
pub fn save_arena_profile(workspace_root: &Path, profile: &PhiArenaProfile) -> std::io::Result<()> {
    let raw_latch_key = arena_latch_key(workspace_root);
    let result = save_arena_profile_inner(workspace_root, &raw_latch_key, profile);
    match &result {
        Ok(validated_root) => {
            clear_arena_profile_save_error(&raw_latch_key);
            clear_arena_profile_save_error(workspace_root);
            clear_arena_profile_save_error(validated_root);
        }
        Err(err) => {
            let msg = err.to_string();
            latch_arena_profile_save_error(&raw_latch_key, msg.clone());
            latch_arena_profile_save_error(workspace_root, msg);
            tracing::error!(
                workspace = %workspace_root.display(),
                error = %err,
                "failed to durably persist .selfware/phi/arena_profile.json"
            );
        }
    }
    result.map(|_| ())
}

/// Perform an atomic, serialized read-modify-write on `.selfware/phi/arena_profile.json`
/// while holding the exclusive advisory lock on `.selfware/phi/arena_profile.json.lock`,
/// preventing lost XP, streak, level, or badge updates across concurrent drill submissions.
pub fn update_arena_profile_locked<T, F>(
    workspace_root: &Path,
    mutate: F,
) -> std::io::Result<(PhiArenaProfile, T)>
where
    F: FnOnce(&mut PhiArenaProfile) -> T,
{
    let raw_latch_key = arena_latch_key(workspace_root);
    let result = (|| -> std::io::Result<(PathBuf, PhiArenaProfile, T)> {
        let root_path = validate_workspace_root_ancestors(workspace_root)?;
        check_latched_load_error_before_write(&root_path, &raw_latch_key)?;
        let _lock = acquire_arena_profile_lock(&root_path)?;
        check_latched_load_error_before_write(&root_path, &raw_latch_key)?;
        let mut profile = try_load_arena_profile(workspace_root).map_err(|reason| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("refusing to update arena_profile.json after failed load: {reason}"),
            )
        })?;
        let out = mutate(&mut profile);
        write_arena_profile_already_locked(&root_path, &profile)?;
        profile.save_error = None;
        Ok((root_path, profile, out))
    })();

    match result {
        Ok((validated_root, profile, out)) => {
            clear_arena_profile_save_error(&raw_latch_key);
            clear_arena_profile_save_error(workspace_root);
            clear_arena_profile_save_error(&validated_root);
            Ok((profile, out))
        }
        Err(err) => {
            let msg = err.to_string();
            latch_arena_profile_save_error(&raw_latch_key, msg.clone());
            latch_arena_profile_save_error(workspace_root, msg);
            tracing::error!(
                workspace = %workspace_root.display(),
                error = %err,
                "failed to durably update .selfware/phi/arena_profile.json under lock"
            );
            Err(err)
        }
    }
}

fn check_latched_load_error_before_write(
    root_path: &Path,
    raw_latch_key: &Path,
) -> std::io::Result<()> {
    let selfware_path = root_path.join(".selfware");
    let phi_path = selfware_path.join("phi");
    let target = phi_path.join("arena_profile.json");
    if let Some(latched_reason) = latched_arena_profile_load_error(root_path)
        .or_else(|| latched_arena_profile_load_error(raw_latch_key))
    {
        // Only lift a prior load-failure latch if the corrupt/blocked paths are now genuinely absent.
        let target_absent = matches!(
            std::fs::symlink_metadata(&target),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        );
        let dirs_clean =
            [&selfware_path, &phi_path]
                .into_iter()
                .all(|d| match std::fs::symlink_metadata(d) {
                    Ok(m) => !m.file_type().is_symlink() && m.is_dir(),
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                });
        if target_absent && dirs_clean {
            clear_arena_profile_load_error(root_path);
            clear_arena_profile_load_error(raw_latch_key);
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "refusing to overwrite arena_profile.json after failed load: {latched_reason}"
                ),
            ));
        }
    }
    Ok(())
}

fn save_arena_profile_inner(
    workspace_root: &Path,
    raw_latch_key: &Path,
    profile: &PhiArenaProfile,
) -> std::io::Result<PathBuf> {
    if let Some(ref reason) = profile.load_error {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("refusing to overwrite arena_profile.json after failed load: {reason}"),
        ));
    }
    let root_path = validate_workspace_root_ancestors(workspace_root)?;
    check_latched_load_error_before_write(&root_path, raw_latch_key)?;
    let _lock = acquire_arena_profile_lock(&root_path)?;
    check_latched_load_error_before_write(&root_path, raw_latch_key)?;
    write_arena_profile_already_locked(&root_path, profile)?;
    Ok(root_path)
}

fn write_arena_profile_already_locked(
    root_path: &Path,
    profile: &PhiArenaProfile,
) -> std::io::Result<()> {
    #[cfg(not(unix))]
    let (selfware_path, phi_path, target) = {
        let sw = root_path.join(".selfware");
        let phi = sw.join("phi");
        let tgt = phi.join("arena_profile.json");
        (sw, phi, tgt)
    };

    let seq = TMP_PROFILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".tmp-arena-profile-{}-{seq}.json", std::process::id());
    let payload = serde_json::to_vec_pretty(profile)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    #[cfg(unix)]
    {
        use nix::libc;
        use std::os::fd::{AsRawFd, FromRawFd};

        let root_dir = open_root_dir_nofollow(root_path)?;
        let selfware_dir = ensure_child_dir_nofollow(&root_dir, ".selfware")?;
        let phi_dir = ensure_child_dir_nofollow(&selfware_dir, "phi")?;

        let c_target = std::ffi::CString::new("arena_profile.json")?;
        let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
        // SAFETY: `phi_dir` owns a live directory fd and `c_target` is NUL-terminated.
        let stat_rc = unsafe {
            libc::fstatat(
                phi_dir.as_raw_fd(),
                c_target.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if stat_rc == 0 {
            if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing to overwrite symlinked or non-regular arena_profile.json",
                ));
            }
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(err);
            }
        }

        let c_tmp = std::ffi::CString::new(tmp_name.as_str())?;
        let flags =
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        // SAFETY: `phi_dir` owns a live directory fd and `c_tmp` is NUL-terminated.
        let fd = unsafe { libc::openat(phi_dir.as_raw_fd(), c_tmp.as_ptr(), flags, 0o600) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut f = unsafe { File::from_raw_fd(fd) };
        if let Err(e) = f.write_all(&payload).and_then(|()| f.sync_all()) {
            drop(f);
            unsafe {
                libc::unlinkat(phi_dir.as_raw_fd(), c_tmp.as_ptr(), 0);
            }
            return Err(e);
        }
        drop(f);

        let ren_rc = unsafe {
            libc::renameat(
                phi_dir.as_raw_fd(),
                c_tmp.as_ptr(),
                phi_dir.as_raw_fd(),
                c_target.as_ptr(),
            )
        };
        if ren_rc < 0 {
            let err = std::io::Error::last_os_error();
            unsafe {
                libc::unlinkat(phi_dir.as_raw_fd(), c_tmp.as_ptr(), 0);
            }
            return Err(err);
        }
        phi_dir.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        for dir in [&selfware_path, &phi_path] {
            if !dir.exists() {
                std::fs::create_dir(dir)?;
            }
        }
        let tmp_path = phi_path.join(&tmp_name);
        let mut f = File::create(&tmp_path)?;
        f.write_all(&payload)?;
        f.sync_all()?;
        if let Err(e) = std::fs::rename(&tmp_path, &target) {
            if let Err(rm_err) = std::fs::remove_file(&tmp_path) {
                if rm_err.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        tmp = %tmp_path.display(),
                        error = %rm_err,
                        "failed to remove temporary arena profile after rename error"
                    );
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Gamified Debt Boss state derived from `.selfware/phi/activity`.
#[derive(Debug, Clone)]
pub struct DebtBossState {
    pub boss_name: String,
    pub current_hp: u64,
    pub raw_hp: u64,
    pub max_hp: u64,
    pub debt_ratio: f64,
    pub status_label: String,
    pub trust_state: &'static str,
    pub quests: Vec<String>,
    pub emotion: String,
    pub failed_runs: u64,
    pub obs_complete: bool,
}

/// Pure Debt Boss archetype & HP calculation used by both `compute_debt_boss_state` and formal verification.
#[allow(clippy::too_many_arguments)]
pub fn classify_debt_boss_archetype(
    obs_available: bool,
    unreviewed: u64,
    untested: u64,
    outstanding: u64,
    failed_runs: u64,
    unknown_runs: u64,
    unknown_obl: u64,
    peak_hp: u64,
    drill_damage: u64,
) -> (&'static str, u64, u64) {
    classify_debt_boss_archetype_with_completeness(
        obs_available,
        true,
        unreviewed,
        untested,
        outstanding,
        failed_runs,
        unknown_runs,
        unknown_obl,
        peak_hp,
        drill_damage,
    )
}

/// Completeness-aware Debt Boss archetype & HP calculation. Withholds
/// `"Arena Clear (0 Observed Debt Obligations)"` whenever `obs_complete` is `false`
/// (e.g. rejected/truncated receipts or incomplete agent captures).
#[allow(clippy::too_many_arguments)]
pub fn classify_debt_boss_archetype_with_completeness(
    obs_available: bool,
    obs_complete: bool,
    unreviewed: u64,
    untested: u64,
    outstanding: u64,
    failed_runs: u64,
    unknown_runs: u64,
    unknown_obl: u64,
    peak_hp: u64,
    drill_damage: u64,
) -> (&'static str, u64, u64) {
    if !obs_available {
        return ("Dormant Fog (No Live Agent Captures)", 0, peak_hp.max(100));
    }
    let raw_hp = unreviewed
        + untested * 2
        + outstanding * 25
        + failed_runs * 50
        + unknown_runs * 20
        + unknown_obl * 40;
    let effective_hp = raw_hp.saturating_sub(drill_damage);
    let max_hp = peak_hp.max(raw_hp).max(100);
    let boss_name = if failed_runs > 0 {
        "Regression Hydra (Failing Command Runs)"
    } else if unknown_obl > 0 || unknown_runs > 0 || !obs_complete {
        "Phantom Specter (Unbounded / Uncertain Mutations)"
    } else if unreviewed > 0 || untested > 0 {
        "Boilerplate Golem (Unreviewed & Untested Diff)"
    } else if outstanding > 0 {
        "Sentinel Ward (Outstanding Obligations)"
    } else {
        "Arena Clear (0 Observed Debt Obligations)"
    };
    (boss_name, effective_hp, max_hp)
}

fn value_carries_nonempty_warnings(v: &Value) -> bool {
    v["warnings"].as_array().is_some_and(|arr| !arr.is_empty())
        || v["warning_count"].as_u64().unwrap_or(0) > 0
        || v["evidence"]["warnings"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
        || v["evidence"]["warning_count"].as_u64().unwrap_or(0) > 0
}

/// Compute Debt Boss state from the activity JSON returned by `read_workspace_activity`.
pub fn compute_debt_boss_state(activity: &Value, peak_hp: u64, drill_damage: u64) -> DebtBossState {
    let status = activity["status"].as_str().unwrap_or("unavailable");
    let had_stale_agents = activity["agents"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|a| a["status"].as_str() == Some("stale")));
    let agents: Vec<&Value> = activity["agents"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|a| a["status"].as_str() != Some("stale"))
                .collect()
        })
        .unwrap_or_default();

    if status == "unavailable" || agents.is_empty() {
        let reason = activity["reason"].as_str().unwrap_or(if had_stale_agents {
            "stale_only"
        } else {
            "no_capture"
        });
        let (boss_name, current_hp, max_hp) =
            classify_debt_boss_archetype(false, 0, 0, 0, 0, 0, 0, peak_hp, drill_damage);
        let prefix = if status == "incomplete" {
            "OBSERVATION INCOMPLETE"
        } else {
            "OBSERVATION ABSENT"
        };
        let trust_state = if status == "incomplete"
            || matches!(
                reason,
                "unsafe_path"
                    | "unsafe_capture"
                    | "unreadable_dir"
                    | "capture_read_failed"
                    | "workspace_unavailable"
                    | "capture_limit"
                    | "rejected_captures"
                    | "invalid_capture"
                    | "uncertain_evidence"
            ) {
            "degraded"
        } else if reason == "stale_only" || had_stale_agents {
            "warning"
        } else {
            "observed_signals"
        };
        return DebtBossState {
            boss_name: boss_name.to_string(),
            current_hp,
            raw_hp: 0,
            max_hp,
            debt_ratio: 0.0,
            status_label: format!("{prefix} ({reason}) — NOT VERIFIED"),
            trust_state,
            quests: vec![
                "Press [r] to probe workspace gates & status".to_string(),
                "Press [b] to launch a grounded Boss Battle code drill".to_string(),
                "Press [h] to lock Phi's optical laser onto a workspace symbol".to_string(),
            ],
            emotion: if status == "incomplete"
                || trust_state == "degraded"
                || trust_state == "warning"
            {
                "guard".to_string()
            } else {
                "curious".to_string()
            },
            failed_runs: 0,
            obs_complete: false,
        };
    }

    let mut obs_complete = status == "available"
        && activity["signal_state"].as_str() != Some("degraded")
        && activity["trust_state"].as_str() != Some("degraded")
        && activity["health"].as_str() != Some("degraded")
        && activity["degraded_rows"].as_u64().unwrap_or(0) == 0
        && activity["token_accounting_complete"].as_bool() != Some(false);
    let mut any_agent_warning = activity["signal_state"].as_str() == Some("warning")
        || activity["trust_state"].as_str() == Some("warning")
        || activity["health"].as_str() == Some("warning")
        || activity["warning_rows"].as_u64().unwrap_or(0) > 0
        || value_carries_nonempty_warnings(activity);
    let mut any_warning_phase = false;
    let mut unreviewed = 0u64;
    let mut untested = 0u64;
    let mut outstanding = 0u64;
    let mut removal_obligations = 0u64;
    let mut failed_runs = 0u64;
    let mut unknown_runs = 0u64;
    let mut unknown_obl = 0u64;
    let mut running = 0u64;

    const EXPECTED_EVIDENCE_COUNTERS: &[&str] = &[
        "unreviewed_lines",
        "untested_lines",
        "outstanding",
        "removal_obligations",
        "failed_runs",
        "unknown_runs",
        "possible_unrecorded_mutations",
        "unknown_size_obligations",
        "unattributed_mutations",
        "observed_runs",
        "passed_runs",
    ];

    for agent in &agents {
        if agent["phase"].as_str() == Some("running") {
            running += 1;
        }
        if matches!(
            agent["phase"].as_str(),
            Some("failed" | "partial" | "abandoned" | "completed_with_caveat" | "warning")
        ) {
            any_warning_phase = true;
        }
        let agent_status = agent["status"].as_str().unwrap_or("available");
        let missing_agent_total_tokens = agent["total_tokens"].as_u64() == Some(0)
            && (agent["prompt_tokens"].as_u64().unwrap_or(0) > 0
                || agent["completion_tokens"].as_u64().unwrap_or(0) > 0);
        if (agent_status != "available" && agent_status != "warning")
            || agent["signal_state"].as_str() == Some("degraded")
            || agent["trust_state"].as_str() == Some("degraded")
            || agent["health"].as_str() == Some("degraded")
            || agent["token_accounting_complete"].as_bool() == Some(false)
            || agent["usage_complete"].as_bool() == Some(false)
            || missing_agent_total_tokens
        {
            obs_complete = false;
        }
        if agent_status == "warning"
            || agent["signal_state"].as_str() == Some("warning")
            || agent["trust_state"].as_str() == Some("warning")
            || agent["health"].as_str() == Some("warning")
            || value_carries_nonempty_warnings(agent)
            || agent["caveat"]
                .as_str()
                .is_some_and(|c| !c.trim().is_empty())
            || agent["error"]
                .as_str()
                .is_some_and(|e| !e.trim().is_empty())
            || matches!(
                agent["fox_posture"]["emotion"].as_str(),
                Some("error" | "guard" | "unimpressed" | "skeptical" | "warning")
            )
        {
            any_agent_warning = true;
        }
        if agent["fox_posture"]["emotion"].as_str() == Some("degraded") {
            obs_complete = false;
        }
        if let Some(ev) = agent["evidence"].as_object() {
            let mut ev_malformed = false;
            for key in EXPECTED_EVIDENCE_COUNTERS {
                if let Some(val) = ev.get(*key) {
                    if val.as_u64().is_none() {
                        obs_complete = false;
                        ev_malformed = true;
                    }
                }
            }
            unreviewed += ev
                .get("unreviewed_lines")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            untested += ev
                .get("untested_lines")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            outstanding += ev.get("outstanding").and_then(Value::as_u64).unwrap_or(0);
            removal_obligations += ev
                .get("removal_obligations")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            failed_runs += ev.get("failed_runs").and_then(Value::as_u64).unwrap_or(0);
            let agent_unknown_runs = ev.get("unknown_runs").and_then(Value::as_u64).unwrap_or(0);
            let unrecorded = ev
                .get("possible_unrecorded_mutations")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if unrecorded > 0 {
                obs_complete = false;
            }
            let mut agent_unknown_obl = ev
                .get("unknown_size_obligations")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                + ev.get("unattributed_mutations")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                + unrecorded;
            if ((agent_status != "available" && agent_status != "warning") || ev_malformed)
                && agent_unknown_obl == 0
                && agent_unknown_runs == 0
            {
                agent_unknown_obl = 1;
            }
            unknown_runs += agent_unknown_runs;
            unknown_obl += agent_unknown_obl;
        } else {
            obs_complete = false;
            unknown_obl += 1;
        }
    }

    if !obs_complete && unknown_obl == 0 && unknown_runs == 0 {
        unknown_obl += 1;
    }

    let effective_outstanding = outstanding.saturating_add(removal_obligations);
    let raw_hp = unreviewed
        + untested * 2
        + effective_outstanding * 25
        + failed_runs * 50
        + unknown_runs * 20
        + unknown_obl * 40;
    let (boss_name, effective_hp, max_hp) = classify_debt_boss_archetype_with_completeness(
        true,
        obs_complete,
        unreviewed,
        untested,
        effective_outstanding,
        failed_runs,
        unknown_runs,
        unknown_obl,
        peak_hp,
        drill_damage,
    );

    let mut quests = Vec::new();
    if failed_runs > 0 {
        quests.push(format!(
            "Slay {failed_runs} failing command run(s) (+{} XP)",
            failed_runs * 50
        ));
    } else if unknown_obl > 0 || unknown_runs > 0 || !obs_complete {
        quests.push(format!(
            "Audit {} uncertain mutation(s) (+40 XP)",
            (unknown_obl + unknown_runs).max(1)
        ));
    } else if unreviewed > 0 || untested > 0 {
        if unreviewed > 0 {
            quests.push(format!(
                "Review {unreviewed} unreviewed line(s) (+{unreviewed} XP)"
            ));
        }
        if untested > 0 {
            quests.push(format!(
                "Cover {untested} untested line(s) (+{} XP)",
                untested * 2
            ));
        }
        if removal_obligations > 0 {
            quests.push(format!(
                "Verify dependents after {removal_obligations} removal obligation(s) (+{} XP)",
                removal_obligations * 25
            ));
        }
    } else if effective_outstanding > 0 {
        if removal_obligations > 0 {
            quests.push(format!(
                "Verify dependents after {removal_obligations} removal obligation(s) (+{} XP)",
                removal_obligations * 25
            ));
        }
        if outstanding > 0 {
            quests.push(format!(
                "Resolve {outstanding} verification obligation(s) (+{} XP)",
                outstanding * 25
            ));
        }
    } else if had_stale_agents || any_agent_warning || any_warning_phase {
        quests.push(
            "Inspect active warning / caveat signals before declaring clear (+25 XP)".to_string(),
        );
    } else {
        quests.push(
            "All observed agent obligations cleared — press [b] for a code drill".to_string(),
        );
    }

    let emotion_rank = |emo: &str| -> u8 {
        match emo {
            "error" => 5,
            "guard" | "degraded" => 4,
            "unimpressed" => 3,
            "skeptical" | "warning" => 2,
            "working" | "pouncing" | "scouting" => 1,
            _ => 0,
        }
    };
    let raw_agent_emotion = agents
        .iter()
        .filter_map(|a| a["fox_posture"]["emotion"].as_str())
        .max_by_key(|emo| emotion_rank(emo))
        .map(|emo| match emo {
            "degraded" => "guard",
            "warning" => "skeptical",
            other => other,
        });
    let has_warning_posture = failed_runs > 0
        || unreviewed > 0
        || untested > 0
        || outstanding > 0
        || removal_obligations > 0
        || unknown_obl > 0
        || unknown_runs > 0
        || had_stale_agents
        || any_agent_warning
        || any_warning_phase;
    let emotion = if failed_runs > 0 {
        "error".to_string()
    } else if !obs_complete || unknown_obl > 0 || unknown_runs > 0 {
        match raw_agent_emotion {
            Some(e @ ("error" | "unimpressed" | "skeptical" | "guard")) => e.to_string(),
            _ => "guard".to_string(),
        }
    } else if has_warning_posture {
        match raw_agent_emotion {
            Some(e @ ("error" | "unimpressed" | "skeptical" | "guard")) => e.to_string(),
            _ => "skeptical".to_string(),
        }
    } else if let Some(agent_emo) = raw_agent_emotion {
        agent_emo.to_string()
    } else if effective_hp > 0 {
        "skeptical".to_string()
    } else {
        "curious".to_string()
    };

    let trust_state = if !obs_complete {
        "degraded"
    } else if has_warning_posture {
        "warning"
    } else {
        "observed_signals"
    };

    // Honest status (`AGENTS.md` Rule 3): withhold `"Arena Clear (0 Observed Debt Obligations)"`
    // whenever `trust_state` is `"warning"` or `"degraded"`, even if counted HP obligations are 0.
    let final_boss_name = if boss_name == "Arena Clear (0 Observed Debt Obligations)" {
        match trust_state {
            "degraded" => "Phantom Specter (Unbounded / Uncertain Mutations)",
            "warning" => "Sentinel Ward (Active Warning Signals — Not Clear)",
            _ => boss_name,
        }
    } else {
        boss_name
    };

    let status_suffix = if !obs_complete {
        " · INCOMPLETE"
    } else if trust_state == "warning" {
        " · WARNING"
    } else {
        ""
    };
    let status_label = format!(
        "{} agent(s) observed ({running} running) · failed={failed_runs} · unreviewed={unreviewed} · untested={untested}{status_suffix}",
        agents.len()
    );

    DebtBossState {
        boss_name: final_boss_name.to_string(),
        current_hp: effective_hp,
        raw_hp,
        max_hp,
        debt_ratio: (effective_hp as f64 / (max_hp.max(1) as f64)).clamp(0.0, 1.0),
        status_label,
        trust_state,
        quests,
        emotion,
        failed_runs,
        obs_complete,
    }
}

/// A grounded multiple-choice codebase verification drill built from real workspace source files.
#[derive(Debug, Clone)]
pub struct BossBattleDrill {
    pub question: String,
    pub symbol_name: String,
    pub citation: String,
    pub code_snippet: String,
    pub options: [String; 3],
    pub correct_index: usize,
}

#[derive(Debug, Clone)]
pub struct LandmarkCandidate {
    pub rel_path: String,
    pub line_no: usize,
    pub symbol: String,
    pub line_text: String,
}

/// Scan `src/` for concrete Rust landmarks to power optical laser locks and Boss Battle drills.
/// Uses `read_broad_discovery_utf8` (`O_NOFOLLOW`, `nlink() == 1`, size cap) per `AGENTS.md` Rule 5.
pub fn collect_workspace_landmarks(workspace_root: &Path, limit: usize) -> Vec<LandmarkCandidate> {
    let mut out = Vec::new();
    let src_dir = workspace_root.join("src");
    let mut stack = vec![src_dir];

    while let Some(dir) = stack.pop() {
        if out.len() >= limit {
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();

        let mut subdirs = Vec::new();
        for path in paths {
            if out.len() >= limit {
                break;
            }
            let Ok(m) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                subdirs.push(path);
                continue;
            }
            if !m.is_file() || m.len() > MAX_SOURCE_SCAN_BYTES {
                continue;
            }
            if path.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            let Ok(rel) = path.strip_prefix(workspace_root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let Ok(content) = crate::evolve::graph::read_broad_discovery_utf8(&path) else {
                continue;
            };
            for (idx, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                for prefix in ["pub fn ", "pub async fn ", "pub struct ", "pub enum "] {
                    if let Some(rest) = trimmed.strip_prefix(prefix) {
                        let sym: String = rest
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                            .collect();
                        if sym.len() >= 4 {
                            out.push(LandmarkCandidate {
                                rel_path: rel_str.clone(),
                                line_no: idx + 1,
                                symbol: sym,
                                line_text: trimmed.chars().take(72).collect(),
                            });
                            break;
                        }
                    }
                }
                if out.len() >= limit {
                    break;
                }
            }
        }
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }
    out
}

/// Generate a grounded 3-option Boss Battle drill from real symbols in `workspace_root/src`.
pub fn generate_workspace_drill(workspace_root: &Path, seed: usize) -> BossBattleDrill {
    let landmarks = collect_workspace_landmarks(workspace_root, 24);
    if landmarks.len() >= 3 {
        let target_idx = seed % landmarks.len();
        let target = &landmarks[target_idx];
        let mut distractor_paths = Vec::new();
        for cand in &landmarks {
            if cand.rel_path != target.rel_path && !distractor_paths.contains(&cand.rel_path) {
                distractor_paths.push(cand.rel_path.clone());
                if distractor_paths.len() == 2 {
                    break;
                }
            }
        }
        while distractor_paths.len() < 2 {
            let fallback = if distractor_paths.is_empty() {
                "src/safety/redact.rs".to_string()
            } else {
                "src/evolve/ontology.rs".to_string()
            };
            if fallback != target.rel_path && !distractor_paths.contains(&fallback) {
                distractor_paths.push(fallback);
            } else {
                distractor_paths.push("src/main.rs".to_string());
            }
        }

        let correct_slot = seed % 3;
        let mut options = [String::new(), String::new(), String::new()];
        options[correct_slot] = format!("{}:{}", target.rel_path, target.line_no);
        options[(correct_slot + 1) % 3] = format!("{}:1", distractor_paths[0]);
        options[(correct_slot + 2) % 3] = format!("{}:1", distractor_paths[1]);

        return BossBattleDrill {
            question: format!(
                "BOSS DRILL: Which workspace file & line defines `{}`?",
                target.symbol
            ),
            symbol_name: target.symbol.clone(),
            citation: format!("{}:{}", target.rel_path, target.line_no),
            code_snippet: target.line_text.clone(),
            options,
            correct_index: correct_slot,
        };
    }

    let (fallback_span, _) = resolve_grounded_symbol_span_in_workspace(
        workspace_root,
        "src/evolve/server/phi_activity.rs",
        "observed_signals",
        0,
    );
    let fallback_citation =
        format_citation_with_span("src/evolve/server/phi_activity.rs", fallback_span);

    BossBattleDrill {
        question: "BOSS DRILL: What does `trust_state: \"observed_signals\"` guarantee?"
            .to_string(),
        symbol_name: "observed_signals".to_string(),
        citation: fallback_citation,
        code_snippet: "Honest status over optimistic success (AGENTS.md Rule 3)".to_string(),
        options: [
            "Observed telemetry only — never fabricates green for unrun checks".to_string(),
            "All unit and integration tests were executed and passed".to_string(),
            "Static types were skipped to save tokens".to_string(),
        ],
        correct_index: 0,
    }
}

/// Honest verification state for a Phi Arena drill citation against workspace files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DrillGroundingStatus {
    /// Target file is a readable regular non-symlink file inside `workspace_root`,
    /// an explicit in-bounds 1-based line span was supplied, and the cited lines
    /// contain a verified token/anchor match.
    Verified,
    /// Target file exists and is readable inside `workspace_root`, but no explicit
    /// line span was supplied, the span is out of bounds, or the cited lines do
    /// not match the target symbol/snippet.
    FileReadableUnverified,
    /// Target file is missing, unreadable, outside `workspace_root`, or rejected
    /// by symlink / hard-link discovery guards.
    Unverified,
}

impl DrillGroundingStatus {
    pub const fn is_grounded(self) -> bool {
        matches!(self, Self::Verified)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::FileReadableUnverified => "FileReadableUnverified",
            Self::Unverified => "Unverified",
        }
    }
}

fn format_citation_with_span(path: &str, span: Option<(usize, usize)>) -> String {
    match span {
        Some((start, end)) if start == end => format!("{path}:{start}"),
        Some((start, end)) => format!("{path}:{start}-{end}"),
        None => path.to_string(),
    }
}

fn parse_explicit_citation_span(citation: &str) -> (&str, Option<(usize, usize)>) {
    let trimmed = citation.trim();
    let Some((path, raw_span)) = trimmed.rsplit_once(':') else {
        return (trimmed, None);
    };
    if path.is_empty() || raw_span.is_empty() {
        return (trimmed, None);
    }
    if let Some((start_str, end_str)) = raw_span.split_once('-') {
        let Ok(start) = start_str.parse::<usize>() else {
            return (path, None);
        };
        let Ok(end) = end_str.parse::<usize>() else {
            return (path, None);
        };
        if start >= 1 && start <= end {
            (path, Some((start, end)))
        } else {
            (path, None)
        }
    } else {
        let Ok(line) = raw_span.parse::<usize>() else {
            return (path, None);
        };
        if line >= 1 {
            (path, Some((line, line)))
        } else {
            (path, None)
        }
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn line_contains_identifier_token(line: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let hay = line.as_bytes();
    let needle = ident.as_bytes();
    let mut offset = 0usize;
    while let Some(rel_idx) = line[offset..].find(ident) {
        let idx = offset + rel_idx;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !is_ident_byte(hay[idx - 1]);
        let after_ok = end == hay.len() || !is_ident_byte(hay[end]);
        if before_ok && after_ok {
            return true;
        }
        offset = idx + 1;
    }
    false
}

fn contains_verified_anchor(lines_slice: &[&str], anchor: &str) -> bool {
    let trimmed = anchor.trim();
    if trimmed.is_empty()
        || matches!(trimmed, "fn" | "pub" | "struct" | "enum" | "impl" | "trait")
        || lines_slice.is_empty()
    {
        return false;
    }
    let is_pure_ident = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if is_pure_ident {
        lines_slice
            .iter()
            .any(|line| line_contains_identifier_token(line, trimmed))
    } else {
        lines_slice.join("\n").contains(trimmed)
    }
}

fn verify_workspace_span_grounding(
    workspace_root: &Path,
    rel_path: &str,
    span: Option<(usize, usize)>,
    anchor: &str,
) -> DrillGroundingStatus {
    let Some(content) = read_workspace_relative_discovery_file(workspace_root, rel_path) else {
        return DrillGroundingStatus::Unverified;
    };
    let Some((start, end)) = span else {
        return DrillGroundingStatus::FileReadableUnverified;
    };
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() || start == 0 || end < start || end > lines.len() {
        return DrillGroundingStatus::FileReadableUnverified;
    }
    if contains_verified_anchor(&lines[(start - 1)..end], anchor) {
        DrillGroundingStatus::Verified
    } else {
        DrillGroundingStatus::FileReadableUnverified
    }
}

fn read_workspace_relative_discovery_file(workspace_root: &Path, rel_path: &str) -> Option<String> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return None;
    }
    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        return None;
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(workspace_root).ok()?;
    let root_meta = std::fs::symlink_metadata(workspace_root).ok()?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return None;
    }
    let mut current = workspace_root.to_path_buf();
    let comps: Vec<_> = rel.components().collect();
    if comps.is_empty() {
        return None;
    }
    for (idx, comp) in comps.iter().enumerate() {
        let std::path::Component::Normal(seg) = comp else {
            return None;
        };
        current.push(seg);
        if idx + 1 < comps.len() {
            let dir_meta = std::fs::symlink_metadata(&current).ok()?;
            if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
                return None;
            }
        }
    }
    crate::evolve::graph::read_broad_discovery_utf8(&current).ok()
}

fn resolve_grounded_symbol_span_in_workspace(
    workspace_root: &Path,
    rel_path: &str,
    target_symbol: &str,
    window_lines: usize,
) -> (Option<(usize, usize)>, DrillGroundingStatus) {
    let Some(content) = read_workspace_relative_discovery_file(workspace_root, rel_path) else {
        return (None, DrillGroundingStatus::Unverified);
    };
    let lines: Vec<&str> = content.lines().collect();
    let trimmed = target_symbol.trim();
    if lines.is_empty() || trimmed.is_empty() || trimmed == "fn" {
        return (None, DrillGroundingStatus::FileReadableUnverified);
    }
    if let Some(found_idx) = lines
        .iter()
        .position(|line| contains_verified_anchor(&[line], trimmed))
    {
        let start = found_idx + 1;
        let end = (start + window_lines).min(lines.len());
        if contains_verified_anchor(&lines[(start - 1)..end], trimmed) {
            return (Some((start, end)), DrillGroundingStatus::Verified);
        }
    }
    (None, DrillGroundingStatus::FileReadableUnverified)
}

/// Format an honest grading explanation for a graph drill JSON payload.
pub fn explain_graph_drill_verdict(drill_json: &Value, correct: bool) -> String {
    let sym = drill_json["symbol_name"].as_str().unwrap_or("symbol");
    let cite = drill_json["citation"].as_str().unwrap_or("");
    let status = match drill_json["verification_status"].as_str() {
        Some("Verified") if drill_json["grounded"].as_bool() == Some(true) => {
            DrillGroundingStatus::Verified
        }
        Some("FileReadableUnverified") => DrillGroundingStatus::FileReadableUnverified,
        _ => DrillGroundingStatus::Unverified,
    };
    if !correct {
        format!("Incorrect: `{sym}` is referenced at `{cite}`.")
    } else {
        match status {
            DrillGroundingStatus::Verified => format!("Verified: `{sym}` is defined at `{cite}`."),
            DrillGroundingStatus::FileReadableUnverified => format!(
                "FileReadableUnverified: `{sym}` matched `{cite}` (file readable, span/symbol unverified)."
            ),
            DrillGroundingStatus::Unverified => {
                format!("Unverified: `{sym}` matched `{cite}` (source unverified in workspace).")
            }
        }
    }
}

/// Generate a grounded 3-option Boss Battle drill JSON payload from a `CodeGraph`
/// using the current thread/task workspace root.
pub fn generate_graph_drill(graph: &crate::evolve::Graph, seed: usize) -> Value {
    let ws = crate::tools::workspace_root::current_path();
    generate_graph_drill_in_workspace(&ws, graph, seed)
}

/// Generate a grounded 3-option Boss Battle drill JSON payload from a `CodeGraph`
/// resolved strictly relative to `workspace_root` via `read_broad_discovery_utf8` (`O_NOFOLLOW`).
pub fn generate_graph_drill_in_workspace(
    workspace_root: &Path,
    graph: &crate::evolve::Graph,
    seed: usize,
) -> Value {
    let mut landmarks: Vec<(String, String, Option<(usize, usize)>, DrillGroundingStatus)> =
        Vec::new();
    for node in &graph.nodes {
        if !matches!(node.layer, crate::evolve::NodeLayer::Symbol) {
            continue;
        }
        let Some(ref path) = node.path else {
            continue;
        };
        let sym_name = node.id.rsplit("::").next().unwrap_or(&node.id);
        if sym_name.len() < 4 {
            continue;
        }
        let status =
            verify_workspace_span_grounding(workspace_root, path, node.line_range, sym_name);
        let verified_span = if status.is_grounded() {
            node.line_range
        } else {
            None
        };
        landmarks.push((sym_name.to_string(), path.clone(), verified_span, status));
        if landmarks.len() >= 48 {
            break;
        }
    }

    if landmarks.is_empty() {
        let (p_span, p_status) = resolve_grounded_symbol_span_in_workspace(
            workspace_root,
            "src/phi/policy.rs",
            "pub struct PhiPolicy",
            27,
        );
        landmarks.push((
            "PhiPolicy".to_string(),
            "src/phi/policy.rs".to_string(),
            p_span,
            p_status,
        ));
        let (d_span, d_status) = resolve_grounded_symbol_span_in_workspace(
            workspace_root,
            "src/evolve/dedup.rs",
            "pub struct DeduplicationAnalyzer",
            22,
        );
        landmarks.push((
            "DeduplicationAnalyzer".to_string(),
            "src/evolve/dedup.rs".to_string(),
            d_span,
            d_status,
        ));
        let (v_span, v_status) = resolve_grounded_symbol_span_in_workspace(
            workspace_root,
            "src/phi/viseme.rs",
            "pub enum Viseme",
            13,
        );
        landmarks.push((
            "Viseme".to_string(),
            "src/phi/viseme.rs".to_string(),
            v_span,
            v_status,
        ));
    }

    let target = &landmarks[seed % landmarks.len()];
    let (sym, path, verified_span, status) = target;
    let grounded = status.is_grounded();
    let citation = format_citation_with_span(path, *verified_span);
    let (start_line_val, end_line_val) = match (*verified_span, grounded) {
        (Some((s, e)), true) => (json!(s), json!(e)),
        _ => (Value::Null, Value::Null),
    };

    let mut distractors = Vec::new();
    for (_, cand_path, _, _) in &landmarks {
        if cand_path != path && !distractors.contains(cand_path) {
            distractors.push(cand_path.clone());
            if distractors.len() == 2 {
                break;
            }
        }
    }
    for fallback in [
        "src/safety/redact.rs",
        "src/evolve/ontology.rs",
        "src/main.rs",
    ] {
        if distractors.len() >= 2 {
            break;
        }
        if fallback != path && !distractors.iter().any(|d| d == fallback) {
            distractors.push(fallback.to_string());
        }
    }

    let correct_index = seed % 3;
    let options = match correct_index {
        0 => vec![
            citation.clone(),
            distractors[0].clone(),
            distractors[1].clone(),
        ],
        1 => vec![
            distractors[0].clone(),
            citation.clone(),
            distractors[1].clone(),
        ],
        _ => vec![
            distractors[0].clone(),
            distractors[1].clone(),
            citation.clone(),
        ],
    };

    let mut payload = json!({
        "seed": seed,
        "question": format!("Which workspace file defines the public symbol `{sym}`?"),
        "symbol_name": sym,
        "citation": citation,
        "path": path,
        "start_line": start_line_val,
        "end_line": end_line_val,
        "grounded": grounded,
        "verification_status": status.as_str(),
        "options": options,
        "correct_index": correct_index,
    });
    let explanation = explain_graph_drill_verdict(&payload, true);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("explanation".to_string(), json!(explanation));
    }
    payload
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormalRowCheck {
    Verified,
    Failed,
    Unevaluated,
}

/// Check live conformance of a single exported `[domain, spec, expected]` row against
/// the unconditionally compiled Phi / Arena / Evolve twins, classifying any row whose
/// subsystem domain is not evaluated here as [`FormalRowCheck::Unevaluated`].
pub(crate) fn check_formal_table_row(
    domain: &str,
    spec: &str,
    expected: &str,
    is_twin_table: bool,
) -> FormalRowCheck {
    if domain.trim().is_empty() || expected.trim().is_empty() {
        return FormalRowCheck::Failed;
    }
    let verdict = |ok: bool| {
        if ok {
            FormalRowCheck::Verified
        } else {
            FormalRowCheck::Failed
        }
    };
    let parse_kv = |raw: &str| -> std::collections::BTreeMap<String, String> {
        raw.split(',')
            .filter_map(|pair| {
                pair.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string()))
            })
            .collect()
    };

    if is_twin_table {
        if let Some(state_label) = domain.strip_prefix("phi_posture:") {
            use super::activity::ActivityPhase;
            use super::policy::{
                derive_fox_posture_from_counts, FoxEmotion, PhiPolicy, PresenceChannel,
            };
            let (outstanding, unreviewed_lines, passed_runs) = match state_label {
                "clean_verified" => (0usize, 0usize, 1usize),
                "clean_unverified" => (0usize, 0usize, 0usize),
                "medium_debt" => (1usize, 55usize, 0usize),
                "high_debt" => (1usize, 85usize, 0usize),
                _ => return FormalRowCheck::Failed,
            };
            let phase = match spec {
                "running" => ActivityPhase::Running,
                "completed" => ActivityPhase::Completed,
                "partial" => ActivityPhase::Partial,
                "failed" => ActivityPhase::Failed,
                "abandoned" => ActivityPhase::Abandoned,
                _ => return FormalRowCheck::Failed,
            };
            let policy = PhiPolicy {
                debt_gate_lines: 100,
                ..PhiPolicy::default()
            };
            let posture = derive_fox_posture_from_counts(
                outstanding,
                unreviewed_lines,
                0,
                0,
                passed_runs,
                phase,
                &policy,
                PresenceChannel::Ambient,
            );
            let actual = match posture.emotion {
                FoxEmotion::Greeting => "greeting",
                FoxEmotion::Working => "working",
                FoxEmotion::Error => "error",
                FoxEmotion::Flow => "flow",
                FoxEmotion::Skeptical => "skeptical",
                FoxEmotion::Unimpressed => "unimpressed",
                _ => "other",
            };
            return verdict(actual == expected);
        }
        if domain == "phi_steward" {
            use super::ledger::{Ledger, Outcome};
            use super::observer::ObservationRecord;
            use super::policy::{PhiSteward, ProposalKind};
            let steward = PhiSteward::new(4);
            let mut ledger = Ledger::new();
            let mut observations = Vec::new();
            match spec {
                "failed_run_plus_debt" => {
                    ledger.record_change(PathBuf::from("src/a.rs"), Some(20), 1, 1000);
                    observations.push(ObservationRecord {
                        turn: 1,
                        tool: "cargo_test".to_string(),
                        command: Some("cargo test --lib".to_string()),
                        kind: "run_finished".to_string(),
                        outcome: Some("Failed".to_string()),
                        may_have_mutated: true,
                        reason: None,
                        call_id: None,
                    });
                }
                "broken_removal_plus_debt" => {
                    ledger.record_change(PathBuf::from("src/a.rs"), Some(20), 1, 1000);
                    ledger.record_deletion(PathBuf::from("src/old.rs"), None, 2, 2000);
                }
                "unreviewed_plus_opaque" => {
                    ledger.record_change(PathBuf::from("src/a.rs"), Some(20), 1, 1000);
                    observations.push(ObservationRecord {
                        turn: 1,
                        tool: "shell_exec".to_string(),
                        command: Some("sed -i '' 's/a/b/' src/a.rs".to_string()),
                        kind: "run_finished".to_string(),
                        outcome: Some("Passed".to_string()),
                        may_have_mutated: true,
                        reason: None,
                        call_id: None,
                    });
                }
                "untested_plus_opaque" => {
                    ledger.record_change(PathBuf::from("src/a.rs"), Some(20), 1, 1000);
                    let snap = ledger.snapshot();
                    ledger.record_human_review(
                        snap,
                        vec![PathBuf::from("src/a.rs")],
                        Outcome::Passed,
                        None,
                        1500,
                    );
                    observations.push(ObservationRecord {
                        turn: 2,
                        tool: "shell_exec".to_string(),
                        command: Some("touch build.stamp".to_string()),
                        kind: "run_finished".to_string(),
                        outcome: Some("Passed".to_string()),
                        may_have_mutated: true,
                        reason: None,
                        call_id: None,
                    });
                }
                "opaque_only" => {
                    observations.push(ObservationRecord {
                        turn: 1,
                        tool: "shell_exec".to_string(),
                        command: Some("touch build.stamp".to_string()),
                        kind: "run_finished".to_string(),
                        outcome: Some("Passed".to_string()),
                        may_have_mutated: true,
                        reason: None,
                        call_id: None,
                    });
                }
                "all_clear" => {}
                _ => return FormalRowCheck::Failed,
            }
            let actual = match steward
                .propose(&ledger, &observations)
                .first()
                .map(|p| p.kind)
            {
                Some(ProposalKind::Repair) => "repair",
                Some(ProposalKind::Verify) => "verify",
                Some(ProposalKind::Repay) => "repay",
                Some(ProposalKind::Orient) => "orient",
                Some(ProposalKind::Explore) => "explore",
                None => "none",
            };
            return verdict(actual == expected);
        }
        return FormalRowCheck::Unevaluated;
    }

    if domain.starts_with("signal_emotion:") {
        let kv = parse_kv(spec);
        let (Some(fail), Some(debt), Some(unc), Some(run), Some(cit)) = (
            kv.get("fail").and_then(|v| v.parse::<bool>().ok()),
            kv.get("debt").and_then(|v| v.parse::<bool>().ok()),
            kv.get("unc").and_then(|v| v.parse::<bool>().ok()),
            kv.get("run").and_then(|v| v.parse::<bool>().ok()),
            kv.get("cit").and_then(|v| v.parse::<bool>().ok()),
        ) else {
            return FormalRowCheck::Failed;
        };
        let actual =
            crate::evolve::server::phi_activity::classify_signal_emotion(fail, debt, unc, run, cit);
        return verdict(actual == expected);
    }

    if domain.starts_with("trust_state:") {
        let kv = parse_kv(spec);
        let (Some(cit), Some(red), Some(sem)) = (
            kv.get("cit").and_then(|v| v.parse::<bool>().ok()),
            kv.get("red").and_then(|v| v.parse::<bool>().ok()),
            kv.get("sem").and_then(|v| v.parse::<bool>().ok()),
        ) else {
            return FormalRowCheck::Failed;
        };
        let actual = crate::evolve::assistant::derive_grounded_trust_state(
            cit,
            true,
            red,
            if sem { "performed" } else { "not_performed" },
        );
        return verdict(actual == expected);
    }

    if domain == "presence_route" {
        use super::policy::{PhiPolicy, PhiPresence, PresenceChannel, SignalSeverity};
        let policy = PhiPolicy {
            interrupt_budget: 1,
            quiet_after_activity_ms: 100,
            glance_cooldown_ms: 100,
            ..PhiPolicy::default()
        };
        let surface_label = |ch: PresenceChannel| -> &'static str {
            match ch {
                PresenceChannel::Silent => "silent",
                PresenceChannel::Ambient => "ambient",
                PresenceChannel::Glance => "chip",
                PresenceChannel::Interrupt => "interrupt",
            }
        };
        let mut presence = PhiPresence::new(&policy);
        let actual = match spec {
            "busy_user" => {
                presence.set_busy(true);
                surface_label(presence.route("sig", SignalSeverity::High, 500))
            }
            "unsettled_turn" => {
                presence.note_activity(450);
                surface_label(presence.route("sig", SignalSeverity::High, 500))
            }
            "dismissed_category" => {
                presence.dismiss("sig");
                surface_label(presence.route("sig", SignalSeverity::High, 500))
            }
            "already_seen" => {
                let _ = presence.route("sig", SignalSeverity::Medium, 500);
                surface_label(presence.route("sig", SignalSeverity::Medium, 520))
            }
            "ignored_twice" => {
                presence.ignore("sig");
                presence.ignore("sig");
                surface_label(presence.route("sig", SignalSeverity::High, 500))
            }
            "interrupt_ready" => {
                if presence.route("sig", SignalSeverity::High, 200) != PresenceChannel::Ambient
                    || presence.route("sig", SignalSeverity::High, 400) != PresenceChannel::Glance
                {
                    return FormalRowCheck::Failed;
                }
                for t in [600, 800, 1000] {
                    if presence.route("sig", SignalSeverity::High, t) != PresenceChannel::Ambient {
                        return FormalRowCheck::Failed;
                    }
                }
                surface_label(presence.route("sig", SignalSeverity::High, 1200))
            }
            "quota_exhausted_downgrades_to_chip" => {
                presence.budget = 0;
                let _ = presence.route("sig", SignalSeverity::High, 200);
                if presence.route("sig", SignalSeverity::High, 400) != PresenceChannel::Glance {
                    return FormalRowCheck::Failed;
                }
                for t in [600, 800, 1000] {
                    let _ = presence.route("sig", SignalSeverity::High, t);
                }
                surface_label(presence.route("sig", SignalSeverity::High, 1200))
            }
            "user_has_not_spoken_downgrades_to_chip" => {
                let _ = presence.route("sig", SignalSeverity::High, 200);
                surface_label(presence.route("sig", SignalSeverity::High, 400))
            }
            "ignored_once_downgrades_to_chip" => {
                if presence.route("sig", SignalSeverity::High, 200) != PresenceChannel::Ambient
                    || presence.route("sig", SignalSeverity::High, 400) != PresenceChannel::Glance
                {
                    return FormalRowCheck::Failed;
                }
                presence.ignore("sig");
                let mut last = PresenceChannel::Ambient;
                for step in 3..=12 {
                    last = presence.route("sig", SignalSeverity::High, step * 200);
                    if last != PresenceChannel::Ambient {
                        break;
                    }
                }
                surface_label(last)
            }
            "ambient_only_category" => {
                surface_label(presence.route("sig", SignalSeverity::Medium, 200))
            }
            _ => return FormalRowCheck::Failed,
        };
        return verdict(actual == expected);
    }

    if domain.starts_with("debt_boss:") {
        let kv = parse_kv(spec);
        let (
            Some(obs),
            Some(unrev),
            Some(untest),
            Some(out),
            Some(fail),
            Some(unk_r),
            Some(unk_o),
            Some(peak),
            Some(dmg),
        ) = (
            kv.get("obs").and_then(|v| v.parse::<bool>().ok()),
            kv.get("unrev").and_then(|v| v.parse::<u64>().ok()),
            kv.get("untest").and_then(|v| v.parse::<u64>().ok()),
            kv.get("out").and_then(|v| v.parse::<u64>().ok()),
            kv.get("fail").and_then(|v| v.parse::<u64>().ok()),
            kv.get("unkR").and_then(|v| v.parse::<u64>().ok()),
            kv.get("unkO").and_then(|v| v.parse::<u64>().ok()),
            kv.get("peak").and_then(|v| v.parse::<u64>().ok()),
            kv.get("dmg").and_then(|v| v.parse::<u64>().ok()),
        )
        else {
            return FormalRowCheck::Failed;
        };
        let (arch_name, hp, max_hp) =
            classify_debt_boss_archetype(obs, unrev, untest, out, fail, unk_r, unk_o, peak, dmg);
        return verdict(format!("{arch_name}:hp={hp}:max={max_hp}") == expected);
    }

    if domain.starts_with("dream_status:") {
        let kv = parse_kv(spec);
        let (Some(cf), Some(err), Some(rs), Some(ra)) = (
            kv.get("cf").and_then(|v| v.parse::<bool>().ok()),
            kv.get("err").and_then(|v| v.parse::<usize>().ok()),
            kv.get("raw_stored").and_then(|v| v.parse::<usize>().ok()),
            kv.get("raw_archived").and_then(|v| v.parse::<usize>().ok()),
        ) else {
            return FormalRowCheck::Failed;
        };
        let (ok, stored, archived) =
            crate::cognitive::dream_subprocess::evaluate_dream_status(cf, err, rs, ra);
        return verdict(format!("ok={ok}:stored={stored}:archived={archived}") == expected);
    }

    if domain.starts_with("arena_profile:") {
        let kv = parse_kv(spec);
        let Some(xp) = kv.get("xp").and_then(|v| v.parse::<u64>().ok()) else {
            return FormalRowCheck::Failed;
        };
        let mut profile = PhiArenaProfile {
            xp,
            ..Default::default()
        };
        profile.recompute_level_and_achievements(1.0, 0, false);
        return verdict(format!("level={}", profile.level) == expected);
    }

    #[cfg(feature = "self-improvement")]
    if domain.starts_with("apply_lifecycle:") {
        let kv = parse_kv(spec);
        let (Some(state), Some(event)) = (kv.get("state"), kv.get("event")) else {
            return FormalRowCheck::Failed;
        };
        return match crate::evolve::apply::evaluate_lifecycle_transition_in_git_tempdir(
            state, event,
        ) {
            Ok(status) => verdict(status.label() == expected),
            Err(_) => FormalRowCheck::Failed,
        };
    }

    if domain == "phi_viseme:lookup" {
        use super::viseme::{active_viseme_at, Viseme, VisemeSpan};
        let schedule = [
            VisemeSpan {
                start_ms: 100,
                end_ms: 250,
                viseme: Viseme::Mbp,
            },
            VisemeSpan {
                start_ms: 250,
                end_ms: 400,
                viseme: Viseme::Ai,
            },
            VisemeSpan {
                start_ms: 450,
                end_ms: 600,
                viseme: Viseme::O,
            },
        ];
        let elapsed_ms = match spec {
            "before_50ms" => 50,
            "span1_150ms" => 150,
            "boundary_250ms" => 250,
            "gap_420ms" => 420,
            "after_600ms" => 600,
            _ => return FormalRowCheck::Failed,
        };
        let actual = active_viseme_at(&schedule, elapsed_ms).code();
        return verdict(actual == expected);
    }

    if let Some(pl_op) = domain.strip_prefix("phi_ledger_posture:") {
        let eval = (|| -> Option<String> {
            match (pl_op, spec) {
                (
                    "ledger_obligation_discharge_and_deletion_retirement",
                    "record_change_spawns_two_unknown_cov_increments_and_deletion_retires_prior",
                ) => {
                    use super::ledger::{Ledger, Outcome, Scope};
                    let mut ledger = Ledger::new();
                    ledger.record_change("src/a.rs", Some(30), 1, 100);
                    let after_change = ledger.outstanding().len();
                    let snap1 = ledger.snapshot();
                    let ev_unk = ledger.record_test_run(
                        snap1,
                        Scope::WorkspaceCoverageUnknown,
                        Outcome::Passed,
                        Some("cargo test".to_string()),
                        110,
                    );
                    let dis_unk = ledger
                        .obligations()
                        .iter()
                        .filter(|o| o.satisfied_by == Some(ev_unk))
                        .count();
                    let unattributed_runs: usize = ledger
                        .outstanding()
                        .iter()
                        .map(|o| o.passing_runs_without_coverage)
                        .sum();
                    let snap2 = ledger.snapshot();
                    let ev_cov = ledger.record_test_run(
                        snap2,
                        Scope::WorkspaceWithCoverage(vec!["src/a.rs".into()]),
                        Outcome::Passed,
                        Some("lcov".to_string()),
                        120,
                    );
                    let dis_cov = ledger
                        .obligations()
                        .iter()
                        .filter(|o| o.satisfied_by == Some(ev_cov))
                        .count();
                    let after_cov_out = ledger.outstanding().len();
                    ledger.record_deletion("src/a.rs", None, 2, 130);
                    let after_del_out = ledger.outstanding().len();
                    let total_obs = ledger.obligations().len();
                    Some(format!(
                        "after_change={after_change}:unknown_cov_discharged={dis_unk}:unattributed_runs={unattributed_runs}:with_cov_discharged={dis_cov}:after_cov_out={after_cov_out}:after_del_out={after_del_out}:total_obs={total_obs}"
                    ))
                }
                (
                    "ledger_assess_unsatisfied_rejection_hierarchy",
                    "wrong_kind_dependents_unknown_failed_predates_raced_and_external_edit_guards",
                ) => {
                    use super::ledger::{Ledger, ObligationKind, Outcome, RunSnapshot, Scope};
                    let mut ledger = Ledger::new();
                    ledger.record_change("src/a.rs", Some(10), 1, 100);
                    let cov_ob = ledger
                        .obligations()
                        .iter()
                        .find(|o| o.kind == ObligationKind::UnconfirmedCoverage)?
                        .clone();

                    let snap_wrong = ledger.snapshot();
                    let ev_wrong_id = ledger.record_human_review(
                        snap_wrong,
                        vec!["src/a.rs".into()],
                        Outcome::Passed,
                        Some("review".to_string()),
                        110,
                    );
                    let ev_wrong = ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_wrong_id)?
                        .clone();
                    let wrong_kind = format!("{:?}", ledger.assess(&ev_wrong, &cov_ob).err()?);

                    ledger.record_deletion("src/del.rs", None, 2, 120);
                    let del_ob = ledger
                        .obligations()
                        .iter()
                        .find(|o| o.kind == ObligationKind::BrokenByRemoval)?
                        .clone();
                    let snap_pass = ledger.snapshot();
                    let ev_pass_id = ledger.record_test_run(
                        snap_pass,
                        Scope::WorkspaceWithCoverage(vec!["src/del.rs".into()]),
                        Outcome::Passed,
                        Some("test".to_string()),
                        130,
                    );
                    let ev_pass = ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_pass_id)?
                        .clone();
                    let deps_unknown = format!("{:?}", ledger.assess(&ev_pass, &del_ob).err()?);

                    let snap_fail = ledger.snapshot();
                    let ev_fail_id = ledger.record_test_run(
                        snap_fail,
                        Scope::Paths(vec!["src/a.rs".into()]),
                        Outcome::Failed,
                        Some("fail".to_string()),
                        140,
                    );
                    let ev_fail = ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_fail_id)?
                        .clone();
                    let failed = format!("{:?}", ledger.assess(&ev_fail, &cov_ob).err()?);

                    let ev_pred_id = ledger.record_test_run(
                        RunSnapshot { seq: 0 },
                        Scope::Paths(vec!["src/a.rs".into()]),
                        Outcome::Passed,
                        Some("predates".to_string()),
                        150,
                    );
                    let ev_pred = ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_pred_id)?
                        .clone();
                    let predates = format!("{:?}", ledger.assess(&ev_pred, &cov_ob).err()?);

                    let mut race_ledger = Ledger::new();
                    race_ledger.record_change("src/r.rs", Some(10), 1, 100);
                    let r_ob = race_ledger
                        .obligations()
                        .iter()
                        .find(|o| o.kind == ObligationKind::UnconfirmedCoverage)?
                        .clone();
                    let snap_before_race = race_ledger.snapshot();
                    race_ledger.record_change("src/r.rs", Some(5), 2, 110);
                    let ev_race_id = race_ledger.record_test_run(
                        snap_before_race,
                        Scope::Paths(vec!["src/r.rs".into()]),
                        Outcome::Passed,
                        Some("raced".to_string()),
                        120,
                    );
                    let ev_race = race_ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_race_id)?
                        .clone();
                    let raced = format!("{:?}", race_ledger.assess(&ev_race, &r_ob).err()?);

                    let mut ext_ledger = Ledger::new();
                    ext_ledger.record_change("src/e.rs", Some(10), 1, 100);
                    let e_ob = ext_ledger
                        .obligations()
                        .iter()
                        .find(|o| o.kind == ObligationKind::UnconfirmedCoverage)?
                        .clone();
                    ext_ledger.record_external_change("src/e.rs", 110);
                    let snap_ext = ext_ledger.snapshot();
                    let ev_ext_id = ext_ledger.record_test_run(
                        snap_ext,
                        Scope::Paths(vec!["src/e.rs".into()]),
                        Outcome::Passed,
                        Some("ext".to_string()),
                        120,
                    );
                    let ev_ext = ext_ledger
                        .evidence()
                        .iter()
                        .find(|e| e.id == ev_ext_id)?
                        .clone();
                    let rev_unknown = format!("{:?}", ext_ledger.assess(&ev_ext, &e_ob).err()?);

                    Some(format!(
                        "wrong_kind={wrong_kind}:deps_unknown={deps_unknown}:failed={failed}:predates={predates}:raced={raced}:rev_unknown={rev_unknown}"
                    ))
                }
                (
                    "observer_tool_call_classification_and_sizing",
                    "failed_mutation_unattributed_file_edit_max_lines_and_clippy_fix_opaque",
                ) => {
                    use super::observer::{classify, ObservedEvent, ToolCallRecord};
                    let args_edit = json!({
                        "path": "src/lib.rs",
                        "old_str": "a\nb",
                        "new_str": "a\nb\nc\nd"
                    });
                    let ev_fail = classify(&ToolCallRecord {
                        tool: "file_edit",
                        arguments: &args_edit,
                        turn_index: 1,
                        succeeded: false,
                        output: None,
                    });
                    let failed_tag = match ev_fail.first() {
                        Some(ObservedEvent::Unattributed { .. }) => "unattributed",
                        _ => "other",
                    };
                    let ev_ok = classify(&ToolCallRecord {
                        tool: "file_edit",
                        arguments: &args_edit,
                        turn_index: 2,
                        succeeded: true,
                        output: None,
                    });
                    let edit_lines = match ev_ok.first() {
                        Some(ObservedEvent::Changed { line_count, .. }) => line_count.unwrap_or(0),
                        _ => 0,
                    };
                    let empty_args = json!({});
                    let ev_check = classify(&ToolCallRecord {
                        tool: "cargo_check",
                        arguments: &empty_args,
                        turn_index: 3,
                        succeeded: true,
                        output: None,
                    });
                    let cargo_check_mut = match ev_check.first() {
                        Some(ObservedEvent::OpaqueRun {
                            may_have_mutated, ..
                        }) => *may_have_mutated,
                        _ => true,
                    };
                    let fix_true = json!({"fix": true});
                    let ev_clippy_fix = classify(&ToolCallRecord {
                        tool: "cargo_clippy",
                        arguments: &fix_true,
                        turn_index: 4,
                        succeeded: true,
                        output: None,
                    });
                    let clippy_fix_mut = match ev_clippy_fix.first() {
                        Some(ObservedEvent::OpaqueRun {
                            may_have_mutated, ..
                        }) => *may_have_mutated,
                        _ => false,
                    };
                    let fix_false = json!({"fix": false});
                    let ev_clippy_nofix = classify(&ToolCallRecord {
                        tool: "cargo_clippy",
                        arguments: &fix_false,
                        turn_index: 5,
                        succeeded: true,
                        output: None,
                    });
                    let clippy_nofix_mut = match ev_clippy_nofix.first() {
                        Some(ObservedEvent::OpaqueRun {
                            may_have_mutated, ..
                        }) => *may_have_mutated,
                        _ => true,
                    };
                    Some(format!(
                        "failed_edit={failed_tag}:edit_lines={edit_lines}:cargo_check_mut={cargo_check_mut}:clippy_fix_mut={clippy_fix_mut}:clippy_nofix_mut={clippy_nofix_mut}"
                    ))
                }
                (
                    "policy_debt_ratio_fox_posture_and_steward_priority",
                    "debt_ratio_clamp_emotion_thresholds_and_repair_verify_repay_orient_order",
                ) => {
                    use super::activity::ActivityPhase;
                    use super::ledger::Ledger;
                    use super::policy::{
                        derive_fox_posture_from_counts, FoxEmotion, PhiMediator, PhiPolicy,
                        PresenceChannel, ProposalKind,
                    };
                    let policy = PhiPolicy {
                        debt_gate_lines: 200,
                        ..Default::default()
                    };
                    let mut ledger = Ledger::new();
                    let empty_pct = (policy.measured_debt_ratio(&ledger) * 100.0).round() as usize;

                    ledger.record_change("src/a.rs", Some(100), 1, 100);
                    let change100_pct =
                        (policy.measured_debt_ratio(&ledger) * 100.0).round() as usize;

                    ledger.record_deletion("src/b.rs", None, 2, 200);
                    let with_del_pct =
                        (policy.measured_debt_ratio(&ledger) * 100.0).round() as usize;

                    let emo_high = derive_fox_posture_from_counts(
                        2,
                        180,
                        180,
                        0,
                        0,
                        ActivityPhase::Running,
                        &policy,
                        PresenceChannel::Ambient,
                    )
                    .emotion;
                    let emo_mid = derive_fox_posture_from_counts(
                        2,
                        100,
                        100,
                        0,
                        0,
                        ActivityPhase::Running,
                        &policy,
                        PresenceChannel::Ambient,
                    )
                    .emotion;
                    let emo_flow = derive_fox_posture_from_counts(
                        0,
                        0,
                        0,
                        0,
                        1,
                        ActivityPhase::Completed,
                        &policy,
                        PresenceChannel::Ambient,
                    )
                    .emotion;

                    let mut guard_ledger = Ledger::new();
                    guard_ledger.record_change("src/c.rs", Some(250), 1, 100);
                    let mediator = PhiMediator::new(policy.clone());
                    let emo_guard = if mediator
                        .evaluate_outbound("write more", &guard_ledger, 0)
                        .gate
                        .is_some()
                    {
                        FoxEmotion::Guard
                    } else {
                        FoxEmotion::Idle
                    };

                    let mut kinds = [
                        ProposalKind::Orient,
                        ProposalKind::Repay,
                        ProposalKind::Verify,
                        ProposalKind::Repair,
                    ];
                    kinds.sort_by_key(|k| k.rank());
                    let steward_order = kinds
                        .iter()
                        .map(|k| format!("{k:?}"))
                        .collect::<Vec<_>>()
                        .join(",");

                    Some(format!(
                        "empty_pct={empty_pct}:change100_pct={change100_pct}:with_del_pct={with_del_pct}:emo_high={emo_high:?}:emo_mid={emo_mid:?}:emo_flow={emo_flow:?}:emo_guard={emo_guard:?}:steward_order={steward_order}"
                    ))
                }
                (
                    "activity_capture_id_bounds_and_roundtrip",
                    "empty_or_over_128_ids_rejected_and_atomic_capture_roundtrip_preserves_state",
                ) => {
                    use super::activity::{ActivityCapture, ActivityPhase};
                    let tmp = tempfile::tempdir().ok()?;
                    let empty_sess = if ActivityCapture::new(tmp.path(), "", "agent-0").is_ok() {
                        "ok"
                    } else {
                        "err"
                    };
                    let over128_agent =
                        if ActivityCapture::new(tmp.path(), "sess-1", &"a".repeat(129)).is_ok() {
                            "ok"
                        } else {
                            "err"
                        };
                    let cap = ActivityCapture::new(tmp.path(), "sess-1", "agent-0").ok()?;
                    let empty_task = if cap
                        .write("", ActivityPhase::Completed, json!("Verified"), false)
                        .is_ok()
                    {
                        "ok"
                    } else {
                        "err"
                    };
                    let valid_write = if cap
                        .write("task-1", ActivityPhase::Completed, json!("Verified"), false)
                        .is_ok()
                    {
                        "ok"
                    } else {
                        "err"
                    };
                    let act_dir = tmp.path().join(".selfware/phi/activity");
                    let entry = std::fs::read_dir(&act_dir)
                        .ok()?
                        .filter_map(|e| e.ok())
                        .find(|e| e.file_name().to_str().is_some_and(|n| n.ends_with(".json")))?;
                    let rec: Value =
                        serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
                    let schema = rec["schema_version"].as_u64().unwrap_or(0);
                    let phase_str = match rec["phase"].as_str() {
                        Some("completed") => "Completed",
                        Some(other) => other,
                        None => "unknown",
                    };
                    let evidence_str = rec["evidence"].as_str().unwrap_or("");
                    let truncated = rec["observation_truncated"].as_bool().unwrap_or(true);
                    Some(format!(
                        "empty_sess={empty_sess}:over128_agent={over128_agent}:empty_task={empty_task}:valid_write={valid_write}:schema={schema}:phase={phase_str}:evidence={evidence_str}:truncated={truncated}"
                    ))
                }
                _ => None,
            }
        })();
        return match eval {
            Some(actual) => verdict(actual == expected),
            None => FormalRowCheck::Failed,
        };
    }

    FormalRowCheck::Unevaluated
}

/// Return the live Lean 4 formal verification table-conformance summary for PA1–PA68 and PT1–PT5.
///
/// Honest status (`AGENTS.md` Rule 3): `trust_state` is `"table_conformance_verified"` ONLY when
/// both exported JSON tables parse cleanly, are non-empty, and every counted row is evaluated and
/// passes (`failed_rows == 0 && unevaluated_rows == 0`). When `verified_rows > 0 && failed_rows == 0`
/// but `unevaluated_rows > 0`, `trust_state` is `"partial_table_conformance_unverified"`; otherwise
/// it degrades to `"unverified"` (corrupt/empty table) or `"degraded"` (row mismatch).
pub fn verify_phi_formal_invariants() -> Value {
    verify_phi_formal_invariants_from_tables(
        include_str!("../../formal/phi_arena_trust_table.json"),
        include_str!("../../formal/harness_twin_table.json"),
    )
}

pub fn verify_phi_formal_invariants_from_tables(arena_raw: &str, twin_raw: &str) -> Value {
    let inv = |id: &str, title: &str, theorems: &[&str], rust_citation: &str| -> Value {
        json!({
            "id": id,
            "title": title,
            "theorems": theorems,
            "rust_citation": rust_citation,
        })
    };

    let invariants: Vec<Value> = vec![
        inv(
            "PA1",
            "SignalEmotion 6-Tier Priority Lattice",
            &["error_dominates_all", "skeptical_dominates_non_error", "analytical_iff_clean_idle_with_citations"],
            "src/evolve/server/phi_activity.rs:586",
        ),
        inv(
            "PA2",
            "Grounded Citation TrustState Lattice",
            &["redaction_always_withholds", "structural_only_never_verified", "verified_iff_all_grounded"],
            "src/evolve/assistant.rs:803",
        ),
        inv(
            "PA3",
            "PhiPresence Attention-Economy Routing",
            &["busy_only_ambient", "ignored_twice_silences_when_ready", "interrupt_never_fires_when_quota_zero"],
            "src/phi/policy.rs:880",
        ),
        inv(
            "PA4",
            "DebtBoss Archetype Priority & HP Bounds",
            &["dormant_fog_when_obs_unavailable", "regression_hydra_dominates_observed", "max_hp_at_least_100"],
            "src/phi/arena.rs:689",
        ),
        inv(
            "PA5",
            "Dream Consolidation Honest Status",
            &["dream_honest_success_iff", "consolidate_failure_zeros_counters", "nonzero_errors_never_green"],
            "src/cognitive/dream_subprocess.rs:237",
        ),
        inv(
            "PA6",
            "KV-Prefix System Role Demotion",
            &["demote_preserves_first_message", "demoteTailRole_never_system", "demote_idempotent"],
            "src/agent/context_management.rs:1054",
        ),
        inv(
            "PA7",
            "Tool Cache Invalidation & Worktree Isolation",
            &["cacheable_and_invalidating_disjoint", "foreign_worktree_entry_always_retained", "tree_scoped_dropped_in_active_worktree"],
            "src/session/cache.rs:180",
        ),
        inv(
            "PA8",
            "EditHistory Undo/Redo & RestoreOutcome Honesty",
            &["recordEdit_clears_redo", "corrupt_snapshot_never_restores", "restored_iff_valid_dirty_and_written"],
            "src/session/edit_history.rs:505",
        ),
        inv(
            "PA9",
            "PhiArenaProfile XP-to-Level Monotonicity",
            &["level_at_least_one", "level_monotone"],
            "src/phi/arena.rs:72",
        ),
        inv(
            "PA10",
            "ContextTrust Provenance & Gate Decision Lattice",
            &["external_and_model_always_untrusted", "non_trusted_never_auto_allowed", "non_trusted_high_always_quarantined"],
            "src/evolve/context_trust.rs:481",
        ),
        inv(
            "PA11",
            "ContextFit Tier Ladder & Honest Fit Bounds",
            &["fits_implies_measured_le_budget", "overflow_reports_map_and_fits_false"],
            "src/evolve/context_fit.rs:233",
        ),
        inv(
            "PA12",
            "ApplyStatus Shadow Worktree & Compile-Gate Lifecycle",
            &["staged_from_running_iff_verified_and_compiled", "compile_failed_rejects_run", "terminal_apply_states_absorbing"],
            "src/evolve/apply.rs:69",
        ),
        inv(
            "PA13",
            "Safety Tool Metadata & Confirmation Gate",
            &["plan_mode_denies_mutating_tools", "auto_mode_prompts_destructive_protected_high_risk", "unclassified_tool_requires_confirmation"],
            "src/safety/tool_metadata.rs:234",
        ),
        inv(
            "PA14",
            "Supervision Circuit Breaker Threshold & Probe Recovery",
            &["cb_closed_trips_at_failure_threshold", "cb_half_open_single_failure_reopens", "cb_open_ignores_late_success"],
            "src/supervision/circuit_breaker.rs:169",
        ),
        inv(
            "PA15",
            "Evolve Ontology Graph Validation & Deletion Execution Gate",
            &["validate_graph_valid_iff_all_empty", "depends_on_excluded_from_cycle_check", "deletion_executable_iff_flag_and_zero_blockers"],
            "src/evolve/ontology.rs:89",
        ),
        inv(
            "PA16",
            "Phi Viseme Time-Window Lookup & Rest Fallback",
            &["active_viseme_inside_single_span", "active_viseme_outside_single_span_is_rest", "active_viseme_degenerate_span_is_rest"],
            "src/phi/viseme.rs:86",
        ),
        inv(
            "PA17",
            "Self-Healing Failure Classification Priority Lattice",
            &["context_overflow_prefix_dominates_all", "hook_error_never_llm_unreachable", "llm_unreachable_dominates_generic_timeout"],
            "src/self_healing/recovery_tree.rs:99",
        ),
        inv(
            "PA18",
            "Computer Control ActionRateLimiter Window & Clock-Skew Safety",
            &["rate_limiter_clock_skew_stays_in_current_window", "rate_limiter_new_window_resets_count_to_one", "rate_limiter_within_window_blocks_above_max"],
            "src/computer/mod.rs:62",
        ),
        inv(
            "PA19",
            "Hook Lifecycle Fail-Closed Semantics & SkipKind Provenance",
            &["pre_tool_use_never_continues_on_hook_error", "post_and_stop_hook_errors_non_fatal", "skip_kind_tags_disjoint"],
            "src/hooks/mod.rs:51",
        ),
        inv(
            "PA20",
            "SWL Guardrail Enforcer Honest Accounting & Fail-Closed Block",
            &["guardrail_eval_error_with_block_blocks", "guardrail_step_conserves_total", "guardrail_blocked_increments_iff_should_block"],
            "src/swl/guardrails/types.rs:371",
        ),
        inv(
            "PA21",
            "Safety Confirm-View 8-Tier RiskTag Lattice & Shell Fail-Closed Guard",
            &["risk_tag_join_severity_eq_max", "shell_exec_reads_iff_all_guards_hold", "unclassified_dominates_all_risk_tags"],
            "src/safety/confirm_view.rs:642",
        ),
        inv(
            "PA22",
            "Resource Pressure & Adaptive Quotas Governor Lattice",
            &["emergency_ratio_forces_critical", "overheating_or_disk_requires_action", "critical_clamps_context_and_queue"],
            "src/resources/hardware.rs:189",
        ),
        inv(
            "PA23",
            "Agent Loop Guard, Productive Streak & Budget Extension Bounds",
            &["approaching_limit_band_values", "restore_budget_never_shrinks_cap_and_clamps_grants", "intervening_mutation_excuses_duplicate"],
            "src/agent/loop_control.rs:340",
        ),
        inv(
            "PA24",
            "Memory Budget FIFO Eviction & Temporal Decay Monotonicity",
            &["derived_memory_cap_le_both_bounds", "evict_oldest_fits_when_new_entry_within_cap", "importance_decay_strictly_monotone"],
            "src/memory/mod.rs:293",
        ),
        inv(
            "PA25",
            "RSI Safety, DarwinX Non-Regression, Circuit-Breaker & Prompt Extension",
            &["darwinx_rejects_passed_to_failed", "rsi_no_eligible_mutation_preserves_breaker", "prompt_fresh_winner_not_immediately_best"],
            "src/cognitive/rsi_orchestrator.rs:433",
        ),
        inv(
            "PA26",
            "Evolution Fitness, Sabotage Guard & Promotion Lattice",
            &["sabotage_test_deletion_never_promotes", "within_noise_requires_composite_and_token_pass", "token_term_disagreement_is_inconclusive"],
            "src/evolution/daemon.rs:730",
        ),
        inv(
            "PA27",
            "Multi-Arm Winner Selection, Compiler Repair & Readiness Lattice",
            &["protected_or_regression_arm_never_passes", "zero_threshold_never_meets_consensus", "repair_loop_stops_at_fuel_ceiling"],
            "src/evolve/multi_arm_runner.rs:350",
        ),
        inv(
            "PA28",
            "Self-Healing Recovery, Escalation & Health Prediction State Machine",
            &[
                "disabled_engine_returns_none",
                "escalation_success_preserves_deferred_or_resets_retry_attempts",
                "health_prediction_monotone_in_unhealthy",
            ],
            "src/self_healing/mod.rs:1741",
        ),
        inv(
            "PA29",
            "Investigative 4-Check Static Governance & Safety Veto Lattice",
            &["protected_path_breach_always_vetoes", "unverified_attempt_never_promoted", "critical_finding_blocks_promotion"],
            "src/evolution/investigate.rs:1388",
        ),
        inv(
            "PA30",
            "Micro-Mode Small-Model Classification & Hypothesis Safety Gate",
            &["word_boundary_blocks_false_positive_micro", "protected_target_or_edit_rejected_in_micro", "oversized_search_or_replace_rejected_in_micro"],
            "src/evolution/micro_mode.rs:158",
        ),
        inv(
            "PA31",
            "Meta-Learning Strategy Priority Weighting & PDVR Cycle Lattice",
            &["cooldown_always_zeros_priority_weight", "exploration_bonus_strictly_boosts_under_three", "cycle_phase_four_step_period"],
            "src/cognitive/meta_learning.rs:150",
        ),
        inv(
            "PA32",
            "Swarm Coordinator Assigned-Agent Task Completion & Trust Lattice",
            &["unassigned_task_never_completes", "incomplete_reporting_preserves_status", "mixed_reports_yield_partial"],
            "src/orchestration/swarm/coordinator.rs:551",
        ),
        inv(
            "PA33",
            "Consolidation Temporal Decay, Access Reinforcement & Store Retention Gate",
            &["temporal_decay_score_bps_bounded", "effective_access_bonus_zero_when_unaccessed", "clamp_store_bounds_guaranteed"],
            "src/consolidation/temporal.rs:141",
        ),
        inv(
            "PA34",
            "SWL Guardrails Composite Condition & Summary Blocking Lattice",
            &["eval_composite_empty_always_passes", "step_composite_and_absorbs_fail_and_error", "step_guard_summary_full_conserves_total"],
            "src/swl/guardrails/engine.rs:37",
        ),
        inv(
            "PA35",
            "Safety Secret Redaction, Note Collision & Discovery Privacy Gate",
            &["discovery_root_raw_private_always_blocked", "rust_source_skips_only_bare_kv", "redaction_note_key_collision_avoidance"],
            "src/safety/source_context.rs:98",
        ),
        inv(
            "PA36",
            "Plan Mode Read-Only Gate & Workflow Effective-Input/Upstream Resume Lattice",
            &["plan_mode_planning_blocks_mutating_tools", "aggregate_loop_failure_dominates", "checkpoint_resume_requires_matching_fingerprint_and_completed"],
            "src/orchestration/workflows.rs:2560",
        ),
        inv(
            "W4",
            "Workflow Resume Input-Hash, Transitive Upstream Invalidation & Cumulative Budget Preservation",
            &["resume_skips_completed", "resume_keeps_pending", "resume_invalidates_changed_input_or_upstream_and_preserves_cumulative_budget"],
            "src/orchestration/workflows/checkpoint.rs:766",
        ),
        inv(
            "PA37",
            "Verification Scope Relevance, Asymmetric Clearing & Baseline Attribution Lattice",
            &["no_runner_never_blocks_or_reruns", "blocks_completion_and_awaits_rerun_disjoint", "narrow_cargo_pass_does_not_clear_full_suite"],
            "src/agent/verification_scope.rs:42",
        ),
        inv(
            "PA38",
            "Skill Admission Ledger, Process Env Scrubbing & LSP Settling Query Guard",
            &["unadmitted_candidate_always_gets_candidate_badge", "project_skill_requires_ledger_and_matching_hashes", "proxy_credentials_scrubbed_unless_opted_in"],
            "src/skills/mod.rs:348",
        ),
        inv(
            "PA39",
            "BM25 Upsert, Vector 30% Auto-Compaction, IndexHealth & CodeGraph BFS Lattice",
            &["bm25_result_count_bounded_by_limit", "vector_autocompact_triggers_strictly_above_30_pct", "vector_corrupt_issue_dominates_degraded"],
            "src/analysis/vector_store.rs:146",
        ),
        inv(
            "PA40",
            "Evolve Readiness 3-State Gate, Cyclomatic Quality, Dedup & Dead-Code Lattice",
            &["readiness_ready_iff_all_gates_pass", "structural_nodes_never_produce_duplicates", "dispatched_or_test_symbols_never_dead"],
            "src/evolve/readiness.rs:228",
        ),
        inv(
            "PA41",
            "Hook Registry Matching, Dispatch Precedence, Shell Quoting & Context Description",
            &["wildcard_hook_matches_same_event", "fire_hook_registry_pre_tool_error_fails_closed", "unsafe_quoting_blocks_pre_tool_use"],
            "src/hooks/mod.rs:145",
        ),
        inv(
            "PA42",
            "MCP Tool Discovery Prefixing, Call Normalization, Framing & Server Safety Gate",
            &["mcp_call_text_normalization_inverts_error", "mcp_framing_detection_partition", "mcp_default_gate_blocks_all_mutations"],
            "src/mcp/server.rs:300",
        ),
        inv(
            "PA43",
            "Evolution Failure Repairability, Guarded Ancestry, Adaptive Patience & Replay Readiness",
            &["evolution_failure_repairable_partition", "effective_patience_pos", "replay_promotion_ready_iff"],
            "src/evolution/replay.rs:195",
        ),
        inv(
            "PA44",
            "Observability Log Level Gate, Anomaly Alert Threshold, Root Cause Dedup & Telemetry Rotation",
            &["obs_log_level_error_iff", "anomaly_alert_gate_distinguishes_source_vs_spike", "telemetry_rotation_halves_at_threshold"],
            "src/observability/log_analysis.rs:140",
        ),
        inv(
            "PA45",
            "Supervision Run Status Terminal Partition, Sticky Registry & Health Aggregation Lattice",
            &["run_status_terminal_iff", "registry_update_terminal_sticky", "fatal_absorbs_health_join"],
            "src/supervision/run_registry.rs:58",
        ),
        inv(
            "PA46",
            "Session Checkpoint Forecast Bounds, Delta Hydration & Local-First Cache Invalidation",
            &["forecast_bounded_preserves_slowest_idx", "checkpoint_delta_rejects_cap_removal", "local_cache_hit_rate_bounded"],
            "src/session/checkpoint.rs:140",
        ),
        inv(
            "PA47",
            "Devops Process Manager Active-Remove Guard & Container Security Isolation Bounds",
            &["active_process_blocks_remove", "sealed_profile_strictly_more_flags_than_default_hardened", "docker_sock_mount_always_rejected"],
            "src/tools/container/validation.rs:10",
        ),
        inv(
            "PA48",
            "Phi Ledger Obligation Assessment, Observer Sizing, FoxPosture & Activity Capture Bounds",
            &["evidence_discharges_bijection", "workspace_unknown_cov_never_discharges", "high_debt_forces_unimpressed"],
            "src/phi/ledger.rs:478",
        ),
        inv(
            "PA49",
            "Config & CLI Endpoint Redaction, Context Budget & Validation Lattice",
            &["spoofed_userinfo_never_local", "derive_context_budget_guarantees_min_conversation"],
            "src/config/mod.rs:345",
        ),
        inv(
            "PA50",
            "Tool Call Extraction & Measured Token Accounting Invariants",
            &["closed_fence_blocks_and_unclosed_opener_recovers", "code_shaped_ge_64_strictly_boosted"],
            "src/token_count.rs:145",
        ),
        inv(
            "PA51",
            "LSP Language Detection & Computer Window/Input/Screen Guards",
            &["ctrl_alt_del_and_cmd_q_blocked", "unowned_or_above_visible_top_rejected_rule6"],
            "src/computer/window.rs:75",
        ),
        inv(
            "PA52",
            "UI Theme Palette, Spinner Honesty, Output Sink & Arena Drills",
            &["ui_theme_roundtrip", "json_mode_routes_diagnostics_to_stderr_and_blocks_hyperlinks"],
            "src/ui/theme.rs:110",
        ),
        inv(
            "PA53",
            "API Client Reasoning Step-Down, Side-Call Bounds & Usage Coverage Lattice",
            &["unhonored_effort_immediately_disables_thinking", "side_call_cap_never_exceeds_purpose_default", "usage_coverage_union_comm"],
            "src/api/client.rs:3147",
        ),
        inv(
            "PA54",
            "Evolve Context Fit & Content-Addressed Envelope Lattice",
            &["tier_measurement_ordering", "cascading_tier_fits_within_usable", "test_layer_only_in_full_extended"],
            "src/evolve/context_fit.rs:233",
        ),
        inv(
            "PA55",
            "Tool Argument Validation, Package Registry Guards & Line Numbers",
            &["git_ref_rejects_flag_dotdot_and_lock", "registry_spec_rejects_url_archive_traversal_and_flag", "zero_executed_tests_never_succeeds"],
            "src/tools/git.rs:43",
        ),
        inv(
            "PA56",
            "Session Encryption, ChatStore Collision & EditHistory Lattice",
            &["aes_gcm_ciphertext_overhead_is_28", "mismatched_internal_chat_name_fails_closed", "external_modification_blocks_unforced_restore"],
            "src/session/encryption.rs:161",
        ),
        inv(
            "PA57",
            "Safety Scanner, Secret Redaction & Permission/Quarantine Guards",
            &["scanner_severity_score_strictly_monotone", "comment_line_blocks_non_critical_secrets", "operator_home_candidate_never_selected"],
            "src/safety/scanner.rs:45",
        ),
        inv(
            "PA58",
            "Introspect Token/Depth Lattice & File/Patch Edit Guards",
            &["depth_downgrade_terminates_in_three_steps", "successful_try_allocate_conserves_sum", "quoted_or_control_diff_header_rejected"],
            "src/tools/introspect/budget.rs:35",
        ),
        inv(
            "PA59",
            "Agent Context Map, Compression Circuit Breaker & Failure/Compaction Lattice",
            &["all_modality_ratios_sum_to_100", "third_summary_failure_latches_disable", "success_implies_nonfailure_and_fake_is_failure"],
            "src/agent/context_map.rs:82",
        ),
        inv(
            "PA60",
            "Evolve Action Engine, Staged Apply Verification & Quality Metrics",
            &["only_extend_action_creates_branch", "protected_or_outside_scope_always_rejected", "digest_mismatch_or_moved_base_blocks_commit"],
            "src/evolve/apply.rs:241",
        ),
        inv(
            "PA61",
            "SWL Workflow State, Type Compatibility, Lowering & Map-Reduce Gate",
            &["swl_numeric_widening_only_int_to_float", "map_reduce_reducer_gated_on_completed", "agent_token_accounting_fallback_iff_zero"],
            "src/swl/runtime/mod.rs:1058",
        ),
        inv(
            "PA63",
            "Verification Suite, Language QA Stage & Rust Edition Gate",
            &["verification_passed_iff_all_and_nonempty", "language_qa_stops_on_first_blocking_failure", "rust_edition_fails_on_legacy_or_mismatch"],
            "src/testing/verification.rs:631",
        ),
        inv(
            "PA64",
            "Skill Frontmatter, Resource Pool Utilization & GPU Throttle Lattice",
            &["skill_frontmatter_requires_leading_delimiter_and_name", "gpu_throttle_monotone_in_temp", "gpu_critical_blocks_compute"],
            "src/resources/gpu.rs:180",
        ),
        inv(
            "PA65",
            "Benchmark Harness Config, Transport vs Eval Reporting, Long-Running Lattice & SWE-bench Pro Selector",
            &["bench_concurrency_clamped_pos_and_inference_latency_le", "green_requires_zero_failed_and_wrote_requires_over_two_lines", "frozen_selector_ignores_official_eval_and_prefers_smaller_source_only_patch"],
            "src/bench_harness/swebench_pro/candidate.rs:115",
        ),
        inv(
            "PA66",
            "Lifecycle State Machines, Cause Sanitization, TaskEdit Validation & Projection Queries",
            &["agent_stopped_is_absorbing_and_rejects_events", "only_interrupted_terminal_resumes_and_drainable_split", "task_edit_rejects_retroactive_turn_or_token_ceiling"],
            "src/lifecycle/control.rs:113",
        ),
        inv(
            "PA67",
            "Evolution AST Ancestry Pruning, Prefix-Observable Replay Simulator & Telemetry Formatting",
            &["prune_ancestry_truncates_after_first_evaluated_and_reverses", "refine_top1_replay_metrics_exact", "single_tree_or_tied_scores_never_claim_ranking_stability"],
            "src/evolution/replay.rs:340",
        ),
        inv(
            "PA68",
            "Multi-Agent Orchestration Config, Line Buffer, View Tabs & Workflow Budget/Dependency Gates",
            &["multiagent_concurrency_within_1_to_16", "wall_clock_budget_precedes_token_budget_and_measured_max", "iteration_scoped_dep_overrides_failed_top_level"],
            "src/orchestration/workflows.rs:210",
        ),
        inv(
            "PT1-PT5",
            "Revision-Keyed Ledger, Mediator, FoxPosture & Steward Priority",
            &["tests_never_discharge_review", "high_debt_always_unimpressed", "repair_dominates_steward"],
            "src/phi/policy.rs:774",
        ),
    ];

    let arena_parsed: Result<Vec<[String; 3]>, _> = serde_json::from_str(arena_raw);
    let twin_parsed: Result<Vec<[String; 3]>, _> = serde_json::from_str(twin_raw);

    let (arena_rows, twin_rows) = match (arena_parsed, twin_parsed) {
        (Ok(a), Ok(t)) => (a, t),
        (arena_res, twin_res) => {
            let err_msg = format!(
                "formal table parse failure (arena_ok={}, twin_ok={})",
                arena_res.is_ok(),
                twin_res.is_ok()
            );
            return json!({
                "trust_state": "unverified",
                "all_passed": false,
                "lean_models": [
                    "formal/PhiArenaAndTrustBounds.lean",
                    "formal/HarnessAndTwinBounds.lean",
                ],
                "verified_rows": 0,
                "unevaluated_rows": 0,
                "failed_rows": 1,
                "total_rows": 0,
                "parse_error": err_msg,
                "invariants": invariants,
            });
        }
    };

    let mut total_rows = 0usize;
    let mut verified_rows = 0usize;
    let mut failed_rows = 0usize;
    let mut unevaluated_rows = 0usize;
    let mut phi_twin_rows = 0usize;
    let mut unevaluated_domains = std::collections::BTreeSet::new();

    for [domain, spec, expected] in &arena_rows {
        total_rows += 1;
        match check_formal_table_row(domain, spec, expected, false) {
            FormalRowCheck::Verified => verified_rows += 1,
            FormalRowCheck::Failed => failed_rows += 1,
            FormalRowCheck::Unevaluated => {
                unevaluated_rows += 1;
                unevaluated_domains.insert(
                    domain
                        .split(':')
                        .next()
                        .unwrap_or(domain.as_str())
                        .to_string(),
                );
            }
        }
    }
    for [domain, spec, expected] in &twin_rows {
        if domain.starts_with("phi_posture:") || domain == "phi_steward" {
            phi_twin_rows += 1;
            total_rows += 1;
            match check_formal_table_row(domain, spec, expected, true) {
                FormalRowCheck::Verified => verified_rows += 1,
                FormalRowCheck::Failed => failed_rows += 1,
                FormalRowCheck::Unevaluated => {
                    unevaluated_rows += 1;
                    unevaluated_domains.insert(
                        domain
                            .split(':')
                            .next()
                            .unwrap_or(domain.as_str())
                            .to_string(),
                    );
                }
            }
        }
    }

    let all_passed = !arena_rows.is_empty()
        && phi_twin_rows > 0
        && total_rows > 0
        && verified_rows == total_rows
        && failed_rows == 0
        && unevaluated_rows == 0;
    let trust_state = if total_rows == 0 || arena_rows.is_empty() || phi_twin_rows == 0 {
        "unverified"
    } else if all_passed {
        "table_conformance_verified"
    } else if verified_rows > 0 && failed_rows == 0 && unevaluated_rows > 0 {
        "partial_table_conformance_unverified"
    } else {
        "degraded"
    };
    let unevaluated_domain_list: Vec<String> = unevaluated_domains.into_iter().collect();

    json!({
        "trust_state": trust_state,
        "all_passed": all_passed,
        "lean_models": [
            "formal/PhiArenaAndTrustBounds.lean",
            "formal/HarnessAndTwinBounds.lean",
        ],
        "verified_rows": verified_rows,
        "unevaluated_rows": unevaluated_rows,
        "unevaluated_domains": unevaluated_domain_list,
        "failed_rows": failed_rows,
        "total_rows": total_rows,
        "invariants": invariants,
    })
}

/// Safely read grounded RSI umbrella telemetry from `.selfware/` (`rsi_state.json`,
/// `active_policy.json`, `replay_validation_latest.json`) using `O_NOFOLLOW` and size caps.
///
/// Honest status (`AGENTS.md` Rule 3): reports `trust_state` / `signal_state`
/// across `"degraded"`, `"warning"`, and `"observed_signals"`, explicitly marks
/// whether each artifact is genuinely absent (`NotFound`), and fails closed
/// (`circuit_breaker_open: true`, `rsi_state_error: Some(...)`) on any symlink,
/// non-directory, permission, read, or JSON parse failure.
pub fn read_rsi_umbrella_summary(workspace_root: &Path) -> Value {
    enum ArtifactLoad {
        Absent,
        Loaded(Value),
        Failed(String),
    }

    let read_selfware_json = |file_name: &str| -> ArtifactLoad {
        let root_path = match validate_workspace_root_ancestors(workspace_root) {
            Ok(p) => p,
            Err(e) => {
                return ArtifactLoad::Failed(format!(
                    "failed to validate workspace root {}: {e}",
                    workspace_root.display()
                ));
            }
        };
        let selfware_path = root_path.join(".selfware");
        match std::fs::symlink_metadata(&selfware_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ArtifactLoad::Absent,
            Err(e) => {
                return ArtifactLoad::Failed(format!(
                    "failed to inspect {}: {e}",
                    selfware_path.display()
                ));
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return ArtifactLoad::Failed(format!(
                        "refusing symlink or non-directory {}",
                        selfware_path.display()
                    ));
                }
            }
        }
        let target = selfware_path.join(file_name);
        match std::fs::symlink_metadata(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ArtifactLoad::Absent,
            Err(e) => {
                return ArtifactLoad::Failed(format!(
                    "failed to inspect {}: {e}",
                    target.display()
                ));
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return ArtifactLoad::Failed(format!(
                        "refusing symlink or non-regular {}",
                        target.display()
                    ));
                }
                if meta.len() > MAX_PROFILE_BYTES {
                    return ArtifactLoad::Failed(format!(
                        "{} exceeds {MAX_PROFILE_BYTES}-byte telemetry cap",
                        target.display()
                    ));
                }
            }
        }

        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::MetadataExt;
            let root_dir = match open_root_dir_nofollow(&root_path) {
                Ok(f) => f,
                Err(e) => return ArtifactLoad::Failed(format!("failed to open root: {e}")),
            };
            let selfware_dir = match open_child_nofollow(&root_dir, ".selfware".as_ref(), true) {
                Ok(d) => d,
                Err(e) => return ArtifactLoad::Failed(format!("failed to open .selfware: {e}")),
            };
            let file = match open_child_nofollow(&selfware_dir, file_name.as_ref(), false) {
                Ok(f) => f,
                Err(e) => return ArtifactLoad::Failed(format!("failed to open {file_name}: {e}")),
            };
            let meta = match file.metadata() {
                Ok(m) => m,
                Err(e) => return ArtifactLoad::Failed(format!("failed to stat {file_name}: {e}")),
            };
            if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_PROFILE_BYTES {
                return ArtifactLoad::Failed(format!(
                    "refusing non-regular, hard-linked (nlink={}), or oversized {file_name}",
                    meta.nlink()
                ));
            }
            file
        };
        #[cfg(not(unix))]
        let file = match File::open(&target) {
            Ok(f) => f,
            Err(e) => return ArtifactLoad::Failed(format!("failed to open {file_name}: {e}")),
        };

        let mut buf = Vec::new();
        if let Err(e) = file.take(MAX_PROFILE_BYTES + 1).read_to_end(&mut buf) {
            return ArtifactLoad::Failed(format!("failed to read {file_name}: {e}"));
        }
        if (buf.len() as u64) > MAX_PROFILE_BYTES {
            return ArtifactLoad::Failed(format!(
                "{file_name} exceeds {MAX_PROFILE_BYTES}-byte cap"
            ));
        }
        match serde_json::from_slice::<Value>(&buf) {
            Ok(val) if val.is_object() => ArtifactLoad::Loaded(val),
            Ok(_) => ArtifactLoad::Failed(format!("{file_name} is not a JSON object")),
            Err(e) => ArtifactLoad::Failed(format!("corrupt {file_name}: {e}")),
        }
    };

    #[derive(Deserialize)]
    struct RsiStateSnapshot {
        total_iterations: usize,
        consecutive_failures: usize,
        #[allow(dead_code)]
        max_iterations: usize,
        max_consecutive_failures: usize,
    }

    let (
        rsi_state_present,
        rsi_state_error,
        total_iterations,
        consecutive_failures,
        max_consecutive_failures,
        circuit_breaker_open,
    ) = match read_selfware_json("rsi_state.json") {
        ArtifactLoad::Absent => (false, None, 0u64, 0u64, 5u64, false),
        ArtifactLoad::Loaded(val) => match serde_json::from_value::<RsiStateSnapshot>(val) {
            Ok(state) => {
                let cf = state.consecutive_failures as u64;
                let mcf = state.max_consecutive_failures as u64;
                let open = cf >= mcf;
                (true, None, state.total_iterations as u64, cf, mcf, open)
            }
            Err(e) => (
                false,
                Some(format!("invalid rsi_state.json schema: {e}")),
                0u64,
                0u64,
                5u64,
                true,
            ),
        },
        ArtifactLoad::Failed(err) => (false, Some(err), 0u64, 0u64, 5u64, true),
    };

    let (active_policy, active_policy_error) = match read_selfware_json("active_policy.json") {
        ArtifactLoad::Absent => (None, None),
        ArtifactLoad::Loaded(v) => (Some(v), None),
        ArtifactLoad::Failed(e) => (None, Some(e)),
    };
    let (replay_validation, replay_validation_error) =
        match read_selfware_json("replay_validation_latest.json") {
            ArtifactLoad::Absent => (None, None),
            ArtifactLoad::Loaded(v) => (Some(v), None),
            ArtifactLoad::Failed(e) => (None, Some(e)),
        };

    let active_policy_name = active_policy
        .as_ref()
        .and_then(|v| v["policy_name"].as_str().or_else(|| v["policy"].as_str()))
        .map(str::to_string);
    let kendall_w = replay_validation
        .as_ref()
        .and_then(|v| v["kendall_w"].as_f64())
        .or_else(|| active_policy.as_ref().and_then(|v| v["kendall_w"].as_f64()));

    let rsi_trust_state = if rsi_state_error.is_some()
        || active_policy_error.is_some()
        || replay_validation_error.is_some()
    {
        "degraded"
    } else if circuit_breaker_open || consecutive_failures > 0 {
        "warning"
    } else {
        "observed_signals"
    };

    json!({
        "trust_state": rsi_trust_state,
        "signal_state": rsi_trust_state,
        "rsi_state_present": rsi_state_present,
        "rsi_state_error": rsi_state_error,
        "total_iterations": total_iterations,
        "consecutive_failures": consecutive_failures,
        "max_consecutive_failures": max_consecutive_failures,
        "circuit_breaker_open": circuit_breaker_open,
        "active_policy_present": active_policy.is_some(),
        "active_policy_error": active_policy_error,
        "active_policy_name": active_policy_name,
        "replay_validation_present": replay_validation.is_some(),
        "replay_validation_error": replay_validation_error,
        "kendall_w": kendall_w,
    })
}

/// Generate a 3-option Lean 4 Formal Proof Drill for TUI (`PhiArenaPane`) and Web (`/api/phi/arena/drill`).
pub fn generate_formal_drill(seed: usize) -> BossBattleDrill {
    let ws = crate::tools::workspace_root::current_path();
    generate_formal_drill_in_workspace(&ws, seed)
}

/// Generate a 3-option Lean 4 Formal Proof Drill resolving source line spans strictly
/// relative to `workspace_root` via `read_broad_discovery_utf8` (`O_NOFOLLOW`).
pub fn generate_formal_drill_in_workspace(workspace_root: &Path, seed: usize) -> BossBattleDrill {
    struct ProofQuestion {
        id: &'static str,
        question: &'static str,
        citation: &'static str,
        snippet: &'static str,
        correct: &'static str,
        wrong_a: &'static str,
        wrong_b: &'static str,
    }
    const QUESTIONS: &[ProofQuestion] = &[
        ProofQuestion {
            id: "PA1:skeptical_dominates_non_error",
            question: "PROOF DRILL [PA1]: When `failure=false` and `debt=true`, which emotion does `classify_signal_emotion` guarantee?",
            citation: "src/evolve/server/phi_activity.rs:795",
            snippet: "theorem skeptical_dominates_non_error : classifySignalEmotion false true u r c = .skeptical",
            correct: "skeptical — debt overrides running/citations until reviewed",
            wrong_a: "working — active agents override unverified debt",
            wrong_b: "analytical — citations clear debt automatically",
        },
        ProofQuestion {
            id: "PA2:redaction_always_withholds",
            question: "PROOF DRILL [PA2]: Under `redaction_always_withholds`, what `TrustState` is returned if a cited span is redacted?",
            citation: "src/evolve/assistant.rs:803",
            snippet: "theorem redaction_always_withholds : deriveTrustState cit true sem = .withheld",
            correct: "withheld — redacted content is never surfaced or marked verified",
            wrong_a: "structural — valid line numbers override redaction",
            wrong_b: "verified — if semantic checks pass",
        },
        ProofQuestion {
            id: "PA4:regression_hydra_dominates_observed",
            question: "PROOF DRILL [PA4]: Under `regression_hydra_dominates_observed`, which Debt Boss spawns when `failed_runs > 0`?",
            citation: "src/phi/arena.rs:689",
            snippet: "theorem regression_hydra_dominates_observed (hFail : fail > 0) : ... = .regressionHydra",
            correct: "Regression Hydra (Failing Command Runs)",
            wrong_a: "Boilerplate Golem (Unreviewed & Untested Diff)",
            wrong_b: "Dormant Fog (No Live Agent Captures)",
        },
        ProofQuestion {
            id: "PA5:consolidate_failure_zeros_counters",
            question: "PROOF DRILL [PA5]: Under `consolidate_failure_zeros_counters`, what does `evaluate_dream_status` report if consolidation fails?",
            citation: "src/cognitive/dream_subprocess.rs:237",
            snippet: "st.success = false ∧ st.memoriesCreated = 0 ∧ st.sessionsArchived = 0",
            correct: "success=false, memories_consolidated=0, memories_pruned=0",
            wrong_a: "success=true with partial candidate counts",
            wrong_b: "success=false but retains raw candidate count as stored",
        },
        ProofQuestion {
            id: "PA6:demote_preserves_first_message",
            question: "PROOF DRILL [PA6]: How does `demote_mid_conversation_system_messages` protect KV-prefix cache stability?",
            citation: "src/agent/context_management.rs:1054",
            snippet: "theorem demote_preserves_first_message : (demoteMidConversationRoles (hd :: tl)).head? = some hd",
            correct: "Keeps leading system prompt intact and demotes later system banners to user notes",
            wrong_a: "Hoists all mid-conversation system banners into message[0]",
            wrong_b: "Drops the leading system prompt after turn 1",
        },
        ProofQuestion {
            id: "PA7:foreign_worktree_entry_always_retained",
            question: "PROOF DRILL [PA7]: Under `foreign_worktree_entry_always_retained`, what happens to another worktree's cache on `invalidate_path`?",
            citation: "src/session/cache.rs:180",
            snippet: "theorem foreign_worktree_entry_always_retained (hDiff : e.workspaceId ≠ activeWs) : ... = true",
            correct: "Retained — path invalidation is strictly scoped to the active workspace_root",
            wrong_a: "Evicted globally across all worktrees",
            wrong_b: "Only git_status is evicted in foreign worktrees",
        },
        ProofQuestion {
            id: "PA8:corrupt_snapshot_never_restores",
            question: "PROOF DRILL [PA8]: Under `corrupt_snapshot_never_restores`, what does `restore_checkpoint_guarded` return on hash mismatch?",
            citation: "src/session/edit_history.rs:505",
            snippet: "theorem corrupt_snapshot_never_restores : evaluateRestoreOutcome false m w = .skippedCorrupt",
            correct: "RestoreOutcome::SkippedCorrupt — refuses to write corrupt bytes to disk",
            wrong_a: "RestoreOutcome::AlreadyCurrent",
            wrong_b: "Overwrites the file and logs a warning",
        },
        ProofQuestion {
            id: "PA10:non_trusted_never_auto_allowed",
            question: "PROOF DRILL [PA10]: Under `non_trusted_never_auto_allowed`, what `GateDecision` can non-trusted provenance receive even with 0 findings?",
            citation: "src/evolve/context_trust.rs:481",
            snippet: "theorem non_trusted_never_auto_allowed (h : trust ≠ .trusted) : evaluateGateDecision any high trust ≠ .allow",
            correct: "Never Allow — non-trusted provenance requires at least Review (or Quarantine on high findings)",
            wrong_a: "Allow if scan_injection finds 0 patterns",
            wrong_b: "Allow for workspace config and data files",
        },
        ProofQuestion {
            id: "PA11:overflow_reports_map_and_fits_false",
            question: "PROOF DRILL [PA11]: Under `overflow_reports_map_and_fits_false`, what does `fit_tier` return if even `ContextMode::Map` exceeds budget?",
            citation: "src/evolve/context_fit.rs:233",
            snippet: "theorem overflow_reports_map_and_fits_false : mode = .map ∧ fits = false",
            correct: "mode=Map with fits=false so callers surface an honest warning instead of silent truncation",
            wrong_a: "mode=Map with fits=true after truncating nodes",
            wrong_b: "mode=Full with a fractional estimate",
        },
        ProofQuestion {
            id: "PA12:staged_from_running_iff_verified_and_compiled",
            question: "PROOF DRILL [PA12]: Under `staged_from_running_iff_verified_and_compiled`, when does an `ApplyRun` enter `ApplyStatus::Staged`?",
            citation: "src/evolve/apply.rs:69",
            snippet: "theorem staged_from_running_iff_verified_and_compiled : stepApplyStatus .running ev = .staged ↔ ev = .verifiedAndCompiled",
            correct: "Only when both shadow diff verification and `cargo check` succeed",
            wrong_a: "As soon as the agent subprocess exits 0",
            wrong_b: "Whenever a non-empty diff exists in the shadow worktree",
        },
        ProofQuestion {
            id: "PA13:auto_mode_prompts_destructive_protected_high_risk",
            question: "PROOF DRILL [PA13]: Under `auto_mode_prompts_destructive_protected_high_risk`, how does `PermissionChecker::check` treat `file_delete` in Auto mode?",
            citation: "src/safety/tool_metadata.rs:234",
            snippet: "theorem auto_mode_prompts_destructive_protected_high_risk : checkToolPermission { mode := .auto } spec = .prompt",
            correct: "Prompts for confirmation — destructive protected High-risk tools are never auto-approved in Auto mode",
            wrong_a: "Auto-approves all High-risk tools without prompting",
            wrong_b: "Denies the tool call outright like Plan mode",
        },
        ProofQuestion {
            id: "PA14:cb_half_open_single_failure_reopens",
            question: "PROOF DRILL [PA14]: Under `cb_half_open_single_failure_reopens`, what happens when a single probe fails in `CircuitState::HalfOpen`?",
            citation: "src/supervision/circuit_breaker.rs:265",
            snippet: "theorem cb_half_open_single_failure_reopens (hHalf : s.state = .halfOpen) : cbOnFailure cfg s = cbTransitionTo .openState",
            correct: "Immediately re-opens the circuit and resets counters regardless of failureThreshold",
            wrong_a: "Waits until failureThreshold failures accumulate in HalfOpen",
            wrong_b: "Transitions to Closed if successCount > 0",
        },
        ProofQuestion {
            id: "PA15:depends_on_excluded_from_cycle_check",
            question: "PROOF DRILL [PA15]: Under `depends_on_excluded_from_cycle_check`, which `EdgeType` is exempt from structural cycle detection in `validate_graph`?",
            citation: "src/evolve/ontology.rs:149",
            snippet: "theorem depends_on_excluded_from_cycle_check (k : OntologyEdgeKind) : participatesInCycleCheck k = false ↔ k = .dependsOn",
            correct: "EdgeType::DependsOn — only containment/implementation/lineage edges are checked for structural cycles",
            wrong_a: "EdgeType::Contains",
            wrong_b: "All edges are checked equally",
        },
        ProofQuestion {
            id: "PA16:active_viseme_outside_single_span_is_rest",
            question: "PROOF DRILL [PA16]: Under `active_viseme_outside_single_span_is_rest`, what does `active_viseme_at` return at `t = end_ms` of a `[start_ms, end_ms)` span?",
            citation: "src/phi/viseme.rs:94",
            snippet: "theorem active_viseme_outside_single_span_is_rest (hOut : t < span.startMs ∨ span.endMs ≤ t) : activeVisemeAt [span] t = .rest",
            correct: "Viseme::Rest — spans are half-open `[start_ms, end_ms)` so `t == end_ms` falls back to Rest (or the next span)",
            wrong_a: "Retains the previous span's Viseme indefinitely",
            wrong_b: "Always returns Viseme::Etc on boundary timestamps",
        },
        ProofQuestion {
            id: "PA17:context_overflow_prefix_dominates_all",
            question: "PROOF DRILL [PA17]: Under `context_overflow_prefix_dominates_all`, how is `\"Context overflow: 4035 tokens including 12 in the tools\"` classified?",
            citation: "src/self_healing/recovery_tree.rs:108",
            snippet: "theorem context_overflow_prefix_dominates_all : classifyFailureSignals true hk ht hllm ha hr htl hctx hcfg hdsk = .contextOverflow",
            correct: "FailureKind::ContextOverflow — prefix takes priority over '403' (AuthError) and 'tool' (ToolTimeout)",
            wrong_a: "FailureKind::AuthError because '4035' contains '403'",
            wrong_b: "FailureKind::ToolTimeout because it mentions 'tools'",
        },
        ProofQuestion {
            id: "PA18:rate_limiter_clock_skew_stays_in_current_window",
            question: "PROOF DRILL [PA18]: Under `rate_limiter_clock_skew_stays_in_current_window`, what happens if `now_ms <= last_ms` when the window is already at `max_actions`?",
            citation: "src/computer/mod.rs:62",
            snippet: "theorem rate_limiter_clock_skew_stays_in_current_window (hSkew : nowMs ≤ lastMs) : ...",
            correct: "Remains in the current window and blocks — saturating subtraction prevents clock skew from opening a new window",
            wrong_a: "Resets the window counter to 1 due to negative elapsed time",
            wrong_b: "Panics on unsigned underflow",
        },
        ProofQuestion {
            id: "PA19:pre_tool_use_never_continues_on_hook_error",
            question: "PROOF DRILL [PA19]: Under `pre_tool_use_never_continues_on_hook_error`, how does `HookRegistry::fire` handle a `PreToolUse` hook timeout/spawn error?",
            citation: "src/hooks/mod.rs:51",
            snippet: "theorem pre_tool_use_never_continues_on_hook_error : resolveHookStep .preToolUse .errorNonFatal = .skip .hookFailure",
            correct: "Fails closed as HookAction::Skip { kind: SkipKind::HookFailure } while tagging audit as 'hook_failure'",
            wrong_a: "Logs a warning and allows the tool to run like PostToolUse",
            wrong_b: "Reports a false 'hook_policy' block to the model",
        },
        ProofQuestion {
            id: "PA20:guardrail_eval_error_with_block_blocks",
            question: "PROOF DRILL [PA20]: Under `guardrail_eval_error_with_block_blocks`, what does `GuardrailSummary::should_block()` return when a `Block` guardrail returns `EvaluationResult::Error`?",
            citation: "src/swl/guardrails/types.rs:373",
            snippet: "theorem guardrail_eval_error_with_block_blocks : outcomeShouldBlock .evalError .block = true",
            correct: "true — Block guardrails fail closed on evaluation errors and conserve total = passed + failed + errors",
            wrong_a: "false — only EvaluationResult::Fail triggers ViolationAction::Block",
            wrong_b: "Omits evaluation errors from total_checked",
        },
        ProofQuestion {
            id: "PA21:shell_exec_unsafe_env_or_custom_shell_never_reads",
            question: "PROOF DRILL [PA21]: Under `shell_exec_unsafe_env_or_custom_shell_never_reads`, how does `classify_risk` tag `git diff` when `env` sets `GIT_EXTERNAL_DIFF`?",
            citation: "src/safety/confirm_view.rs:705",
            snippet: "theorem shell_exec_unsafe_env_or_custom_shell_never_reads : finalizeShellExecRisk seg obs rd env sh ≠ .reads",
            correct: "RiskTag::RunsCommand — unsafe env vars or custom shells upgrade observational reads so confirmation is required",
            wrong_a: "RiskTag::Reads because `git diff` is an observational subcommand",
            wrong_b: "RiskTag::DeletesFiles",
        },
        ProofQuestion {
            id: "PA22:critical_clamps_context_and_queue",
            question: "PROOF DRILL [PA22]: Under `critical_clamps_context_and_queue`, how does `AdaptiveQuotas::adjust_for_pressure` clamp quotas at `ResourcePressure::Critical`?",
            citation: "src/resources/quotas.rs:45",
            snippet: "theorem critical_clamps_context_and_queue : maxContextTokens = 8192 ∧ maxQueuedTasks = 10",
            correct: "Clamps max_concurrent_requests=1, max_context_tokens=8192, max_queued_tasks=10, and halves GPU memory quota",
            wrong_a: "Leaves context tokens unchanged and only logs a warning",
            wrong_b: "Halves max_concurrent_requests to 2",
        },
        ProofQuestion {
            id: "PA23:intervening_mutation_excuses_duplicate",
            question: "PROOF DRILL [PA23]: Under `intervening_mutation_excuses_duplicate`, when does `productive_streak` allow two turns to run the same `cargo_test` command?",
            citation: "src/agent/loop_control.rs:365",
            snippet: "theorem intervening_mutation_excuses_duplicate : productivePairStreak true true sig sig true = true",
            correct: "When an intervening mutating tool call (e.g. `file_edit`) occurred between the two test runs",
            wrong_a: "Whenever both `cargo_test` calls succeeded",
            wrong_b: "Never — any duplicate tool signature breaks a productive streak",
        },
        ProofQuestion {
            id: "PA24:evict_oldest_fits_when_new_entry_within_cap",
            question: "PROOF DRILL [PA24]: Under `evict_oldest_fits_when_new_entry_within_cap`, how does `AgentMemory::add_raw_entry` enforce `max_memory_tokens`?",
            citation: "src/memory/mod.rs:293",
            snippet: "theorem evict_oldest_fits_when_new_entry_within_cap : sumEntryTokens (addEntryWithEviction entries maxMem newTok) ≤ maxMem",
            correct: "Evicts oldest entries FIFO until `total_tokens + new_tokens <= max_memory_tokens` before appending",
            wrong_a: "Rejects the new entry when memory is full",
            wrong_b: "Clears all memory entries whenever `is_near_limit()` is true",
        },
        ProofQuestion {
            id: "PA25:rsi_no_eligible_mutation_preserves_breaker",
            question: "PROOF DRILL [PA25]: Under `rsi_no_eligible_mutation_preserves_breaker`, how does `RSIOrchestrator` treat `CycleOutcome::NoEligibleMutation`?",
            citation: "src/cognitive/rsi_orchestrator.rs:433",
            snippet: "theorem rsi_no_eligible_mutation_preserves_breaker : stepRsiBreaker failures maxFailures tripped .noEligibleMutation = (failures, tripped)",
            correct: "Stops the loop cleanly without incrementing `consecutive_failures` or tripping the circuit breaker",
            wrong_a: "Counts `NoEligibleMutation` as a failure toward the circuit breaker",
            wrong_b: "Resets `consecutive_failures` to 0 as if an improvement occurred",
        },
        ProofQuestion {
            id: "PA26:sabotage_test_deletion_never_promotes",
            question: "PROOF DRILL [PA26]: Under `sabotage_test_deletion_never_promotes`, what does `evaluate_candidate_promotion` return if `cand_tests < base_tests`?",
            citation: "src/evolution/daemon.rs:751",
            snippet: "theorem sabotage_test_deletion_never_promotes (hDel : candTests < baseTests) : (evaluateCandidatePromotion ...).isPromote = false",
            correct: "Always rejects the candidate (`PromotionDecision::Reject`) even if SAB and composite scores improved",
            wrong_a: "Promotes if `cand_sab > base_sab + noise_margin`",
            wrong_b: "Promotes if the remaining tests pass 100%",
        },
        ProofQuestion {
            id: "PA27:zero_threshold_never_meets_consensus",
            question: "PROOF DRILL [PA27]: Under `zero_threshold_never_meets_consensus`, when can `MultiArmEvolutionRunner` report `consensus_met = true`?",
            citation: "src/evolve/multi_arm_runner.rs:385",
            snippet: "theorem zero_threshold_never_meets_consensus : checkMultiArmConsensus 0 arms = false",
            correct: "Only when `consensus_threshold > 0` and `passing_arms >= consensus_threshold`",
            wrong_a: "Whenever `passing_arms >= consensus_threshold` even if `consensus_threshold == 0`",
            wrong_b: "Whenever at least 1 arm compiles",
        },
        ProofQuestion {
            id: "PA28:escalation_success_preserves_deferred_or_resets_retry_attempts",
            question: "PROOF DRILL [PA28]: Under `escalation_success_preserves_deferred_or_resets_retry_attempts`, what happens to `retry_attempt_count` when an escalated recovery succeeds?",
            citation: "src/self_healing/mod.rs:1741",
            snippet: "theorem escalation_success_preserves_deferred_or_resets_retry_attempts : stepSelfHealingError true c prev false true = some (true, true, if escalationStrategyIsDeferred c then prev else 0)",
            correct: "Deferred escalation strategies (`ParseError`) preserve `prev` until caller outcome confirmation; non-deferred escalations reset `retry_attempt_count` to 0",
            wrong_a: "Always resets `retry_attempt_count` to 0 for every error class including deferred `ParseError` escalations",
            wrong_b: "Increments `retry_attempt_count` by 2 on every escalated recovery",
        },
        ProofQuestion {
            id: "PA29:critical_finding_blocks_promotion",
            question: "PROOF DRILL [PA29]: Under `critical_finding_blocks_promotion`, what verdict can `simulate_10000_reviewer_governance` return when a Critical finding is present?",
            citation: "src/evolution/investigate.rs:1388",
            snippet: "theorem critical_finding_blocks_promotion (hCrit : inp.hasCriticalFinding = true) : (evaluateGovernance4Check inp).decision ≠ .approveForPromotion",
            correct: "Never `ApproveForPromotion` — critical findings quarantine Safety/Systems/SWE checks so approval cannot reach 85%",
            wrong_a: "ApproveForPromotion if all unit tests pass",
            wrong_b: "ConditionalClarification with 3/4 approvals",
        },
        ProofQuestion {
            id: "PA30:word_boundary_blocks_false_positive_micro",
            question: "PROOF DRILL [PA30]: Under `word_boundary_blocks_false_positive_micro`, how does `is_micro_model` classify `qwen3-32b` and `llama-13b`?",
            citation: "src/evolution/micro_mode.rs:18",
            snippet: "theorem word_boundary_blocks_false_positive_micro : classifyMicroModelName false hasMicro false nextOk = false",
            correct: "`false` — `2b` inside `32b` and `3b` inside `13b` are preceded by an ASCII digit, failing the word-boundary gate",
            wrong_a: "`true` because `32b` contains substring `2b`",
            wrong_b: "`true` whenever the model name is lowercase",
        },
        ProofQuestion {
            id: "PA31:cooldown_always_zeros_priority_weight",
            question: "PROOF DRILL [PA31]: Under `cooldown_always_zeros_priority_weight`, what does `StrategyScore::priority_weight()` return during post-failure cooldown?",
            citation: "src/cognitive/meta_learning.rs:150",
            snippet: "theorem cooldown_always_zeros_priority_weight : strategyPriorityWeightPct true attempts successes neg mag = 0",
            correct: "`0.0` — cooldown suppresses the category regardless of historical success rate or exploration bonus",
            wrong_a: "The exploration bonus `0.2`",
            wrong_b: "Half of its normal `success_rate`",
        },
        ProofQuestion {
            id: "PA32:incomplete_reporting_preserves_status",
            question: "PROOF DRILL [PA32]: Under `incomplete_reporting_preserves_status`, when does `Swarm::complete_task` transition a multi-agent task out of `InProgress`?",
            citation: "src/orchestration/swarm/coordinator.rs:551",
            snippet: "theorem incomplete_reporting_preserves_status (hWait : rep < assigned) : resolveSwarmTaskCompletion st assigned rep succ = st",
            correct: "Only after every assigned agent (`assigned_agents.iter().all(...)`) has submitted a result",
            wrong_a: "As soon as the first assigned agent reports `success = true`",
            wrong_b: "Whenever `results.len() >= assigned_agents.len()` even if an unassigned agent reported",
        },
        ProofQuestion {
            id: "PA33:temporal_decay_score_bps_bounded",
            question: "PROOF DRILL [PA33]: Under `temporal_decay_score_bps_bounded`, how does `TemporalRecord::decay_score_at` bound a Critical (2.0x) record with access bonus?",
            citation: "src/consolidation/temporal.rs:164",
            snippet: "theorem temporal_decay_score_bps_bounded (b a : Nat) (imp : RecordImportanceModel) : temporalDecayScoreBps b a imp ≤ 10000",
            correct: "Clamps `((base_decay + access_bonus) * importance_mult).min(1.0)` at `1.0` (`10000` bps)",
            wrong_a: "Allows Critical records to reach `2.0` (`20000` bps)",
            wrong_b: "Ignores `access_bonus` for Critical records",
        },
        ProofQuestion {
            id: "PA34:eval_composite_empty_always_passes",
            question: "PROOF DRILL [PA34]: Under `eval_composite_empty_always_passes` & `step_composite_or_absorbs_pass_and_error`, how does `Condition::Composite` evaluate?",
            citation: "src/swl/guardrails/engine.rs:37",
            snippet: "theorem eval_composite_empty_always_passes (op : CompositeOpKind) : evalCompositeList op [] = .pass",
            correct: "Empty conditions pass for both And/Or; Or short-circuits on the first Pass or EvaluationResult::Error",
            wrong_a: "Empty Or conditions fail",
            wrong_b: "Or ignores EvaluationResult::Error and continues scanning",
        },
        ProofQuestion {
            id: "PA35:discovery_root_io_error_fails_closed",
            question: "PROOF DRILL [PA35]: Under `discovery_root_io_error_fails_closed`, how does `discovery_root_is_private` treat a symlink loop or permission error on `canonicalize`?",
            citation: "src/safety/source_context.rs:98",
            snippet: "theorem discovery_root_io_error_fails_closed (rawHasPrivate : Bool) : discoveryRootIsPrivate rawHasPrivate .errOther = true",
            correct: "Returns `true` (fail-closed as private) for any non-NotFound `canonicalize` error",
            wrong_a: "Returns `false` (public) whenever `canonicalize` fails",
            wrong_b: "Panics on `canonicalize` failure",
        },
        ProofQuestion {
            id: "PA36:checkpoint_resume_requires_matching_fingerprint_and_completed",
            question: "PROOF DRILL [PA36]: Under `checkpoint_resume_requires_matching_fingerprint_and_completed` (`try_skip_resumed_step`), when does `execute_run` skip a completed step on `--resume`?",
            citation: "src/orchestration/workflows.rs:2560",
            snippet: "theorem checkpoint_resume_requires_matching_fingerprint_and_completed : shouldResumeSkipStep hasCp effectiveFpAndUpstreamOk .completed = true ↔ (hasCp = true ∧ effectiveFpAndUpstreamOk = true)",
            correct: "Only when completed in checkpoint with matching definition + effective input/variable hashes and no invalidated upstream dependency, while preserving cumulative budgets",
            wrong_a: "Whenever the raw step definition hash matches, even if workflow inputs or an upstream dependency changed",
            wrong_b: "Whenever the step ID exists in the checkpoint, resetting cumulative token and wall-clock budgets to zero",
        },
        ProofQuestion {
            id: "W4:workflow_resume_input_and_upstream_invalidation",
            question: "PROOF DRILL [W4]: In `WorkflowBounds.lean` & `checkpoint.rs`, how does workflow `--resume` handle changed inputs, upstream dependencies, and budgets?",
            citation: "src/orchestration/workflows/checkpoint.rs:766",
            snippet: "theorem resume_invalidates_changed_input_or_upstream_and_preserves_cumulative_budget : validOnResume ↔ (completed ∧ defMatch ∧ inputHashMatch ∧ !upstreamInvalidated)",
            correct: "Re-runs any step whose definition, effective input/variable SHA-256, or transitive upstream dependency changed, while preserving cumulative token/tool/wall-clock budgets",
            wrong_a: "Skips every previously completed step regardless of changed workflow inputs or upstream outputs",
            wrong_b: "Clears cumulative token, tool-call, and wall-clock budgets back to zero on `--resume`",
        },
        ProofQuestion {
            id: "PA37:narrow_cargo_pass_does_not_clear_full_suite",
            question: "PROOF DRILL [PA37]: Under `narrow_cargo_pass_does_not_clear_full_suite`, does a passing `cargo test --lib` clear a prior `cargo test` failure?",
            citation: "src/agent/verification_scope.rs:175",
            snippet: "theorem narrow_cargo_pass_does_not_clear_full_suite : cargoPassClearsFailure true false sameScope true false sameSel = false",
            correct: "Never — a narrow selector (`--lib`) only clears that selector, whereas an unrestricted `cargo test` clears narrow failures",
            wrong_a: "Yes, any passing `cargo test` invocation clears all prior test failures",
            wrong_b: "Neither clears the other unless the command strings are byte-for-byte identical",
        },
        ProofQuestion {
            id: "PA38:project_skill_requires_ledger_and_matching_hashes",
            question: "PROOF DRILL [PA38]: Under `project_skill_requires_ledger_and_matching_hashes`, when does `SkillRegistry::discover_dir` load a project skill?",
            citation: "src/skills/mod.rs:348",
            snippet: "theorem project_skill_requires_ledger_and_matching_hashes : loadedCount = 1 ↔ (inLed = true ∧ cMatch = true ∧ mMatch = true)",
            correct: "Only when admitted in the skill ledger AND both its body hash and sorted-tools metadata hash match",
            wrong_a: "Whenever the skill file has valid YAML frontmatter in `.selfware/skills/`",
            wrong_b: "Whenever `candidate: false` is set in the skill file",
        },
        ProofQuestion {
            id: "PA39:vector_autocompact_triggers_strictly_above_30_pct",
            question: "PROOF DRILL [PA39]: Under `vector_autocompact_triggers_strictly_above_30_pct`, when does `VectorIndex::remove` auto-compact?",
            citation: "src/analysis/vector_store.rs:146",
            snippet: "theorem vector_autocompact_triggers_strictly_above_30_pct : vectorShouldAutoCompact 3 10 = false ∧ vectorShouldAutoCompact 4 10 = true",
            correct: "Strictly above 30% deleted slots (`deleted.len() * 10 > embeddings.len() * 3`), so 4/10 compacts to 6 slots",
            wrong_a: "On every single `remove()` call",
            wrong_b: "Only when `compact()` is called manually",
        },
        ProofQuestion {
            id: "PA40:readiness_any_fail_gates_status_blocked",
            question: "PROOF DRILL [PA40]: Under `readiness_any_fail_gates_status_blocked`, how does `evolve::readiness::evaluate` aggregate `Pass`, `Fail`, and `Unknown` gates?",
            citation: "src/evolve/readiness.rs:228",
            snippet: "theorem readiness_any_fail_gates_status_blocked : [.pass, .fail, .unknown] -> .blocked ∧ [.pass, .pass, .unknown] -> .incomplete",
            correct: "`ready` iff all Pass; `blocked` if any gate is Fail; `incomplete` if no Fail but Unknown gates remain",
            wrong_a: "`ready` whenever no gate is Fail (`Unknown` treated as `Pass`)",
            wrong_b: "`blocked` whenever any gate is `Unknown`",
        },
        ProofQuestion {
            id: "PA41:unsafe_quoting_blocks_pre_tool_use",
            question: "PROOF DRILL [PA41]: Under `unsafe_quoting_blocks_pre_tool_use`, what happens when a `PreToolUse` shell hook expands `{path}` inside backticks or a heredoc?",
            citation: "src/hooks/shell_handler.rs:45",
            snippet: "theorem unsafe_quoting_blocks_pre_tool_use : classifyPlaceholdersHookOutcome .preToolUse q = .skip .hookFailure",
            correct: "Rejected before spawning a shell and fails closed as `HookAction::Skip { kind: SkipKind::HookFailure }`",
            wrong_a: "Expands `{path}` unescaped inside the backticks",
            wrong_b: "Silently ignores the hook and allows the tool call",
        },
        ProofQuestion {
            id: "PA42:mcp_default_gate_blocks_all_mutations",
            question: "PROOF DRILL [PA42]: Under `mcp_default_gate_blocks_all_mutations`, which `tools/call` invocations does `McpServer` allow when `SELFWARE_MCP_ALLOW_DESTRUCTIVE` is unset?",
            citation: "src/mcp/server.rs:300",
            snippet: "theorem mcp_default_gate_blocks_all_mutations : mcpToolCallAllowed false ro dyn = true ↔ (ro = true ∧ dyn = false)",
            correct: "Only tools with `read_only = true` and no dynamic mutation (rejecting POST requests and file-writing screenshots)",
            wrong_a: "All tools except `file_delete`",
            wrong_b: "Any tool whose name starts with `http_` or `page_`",
        },
        ProofQuestion {
            id: "PA43:replay_promotion_ready_iff",
            question: "PROOF DRILL [PA43]: Under `replay_promotion_ready_iff`, when does `ReplayValidationOutcome::promotion_readiness` return `PromotionReadiness::Ready`?",
            citation: "src/evolution/replay.rs:195",
            snippet: "theorem replay_promotion_ready_iff : evaluateReplayPromotionReadiness cand inc trees minTrees kw = .ready ↔ (cand > inc ∧ trees ≥ minTrees ∧ kw ≥ 700)",
            correct: "Only when the candidate strictly beats the incumbent, meets `min_trees_for_promotion`, and achieves Kendall's W >= 0.70",
            wrong_a: "Whenever the candidate score ties or beats the incumbent on at least 1 tree",
            wrong_b: "Whenever Kendall's W >= 0.70, even if the incumbent has a higher objective score",
        },
        ProofQuestion {
            id: "PA44:anomaly_alert_gate_distinguishes_source_vs_spike",
            question: "PROOF DRILL [PA44]: Under `anomaly_alert_gate_distinguishes_source_vs_spike`, why does `ErrorSpike` (0.8) open a `High` alert while `UnusualSource` (0.6) does not?",
            citation: "src/observability/log_analysis.rs:395",
            snippet: "theorem anomaly_alert_gate_distinguishes_source_vs_spike : classifyAnomalyAlert (some 600) = .anomalyOnly 600 ∧ classifyAnomalyAlert (some 800) = .anomalyWithHighAlert 800",
            correct: "`LogAnalyzer::process_entry` only correlates anomalies with `severity >= 0.7` into open `High` alerts",
            wrong_a: "`UnusualSource` anomalies are never recorded in `AnomalyDetector`",
            wrong_b: "All anomalies open `High` alerts regardless of severity",
        },
        ProofQuestion {
            id: "PA45:registry_update_terminal_sticky",
            question: "PROOF DRILL [PA45]: Under `registry_update_terminal_sticky`, what happens if `RunRegistry::update_status` receives `\"Failed\"` after a run already reached `\"Completed\"`?",
            citation: "src/supervision/run_registry.rs:145",
            snippet: "theorem registry_update_terminal_sticky (h : cur.isTerminal = true) : registryUpdateStatus cur curUpdated next nextUpdated = (cur, curUpdated)",
            correct: "Preserves the terminal `\"Completed\"` status and timestamp — terminal states in `RunRegistry` are sticky",
            wrong_a: "Overwrites `\"Completed\"` with `\"Failed\"`",
            wrong_b: "Resets the run status to `\"Stale\"`",
        },
        ProofQuestion {
            id: "PA46:checkpoint_delta_rejects_cap_removal",
            question: "PROOF DRILL [PA46]: Under `checkpoint_delta_rejects_cap_removal`, what does `TaskCheckpoint::compute_delta` return if `max_budget_tokens` was `Some(cap)` in `base` and `None` in `self`?",
            citation: "src/session/checkpoint.rs:425",
            snippet: "theorem checkpoint_delta_rejects_cap_removal : canComputeCheckpointDelta sameTask verAdvanced true idUnchanged prefixOk hasChange = false",
            correct: "Returns `None` (refuses delta compression) so removing a budget cap requires a full checkpoint snapshot",
            wrong_a: "Encodes `max_budget_tokens: None` as `Some(0)` in the delta",
            wrong_b: "Silently retains the old budget cap from `base`",
        },
        ProofQuestion {
            id: "PA47:docker_sock_mount_always_rejected",
            question: "PROOF DRILL [PA47]: Under `docker_sock_mount_always_rejected` & `active_process_blocks_remove`, how do container volume validation and `ProcessManager::remove` enforce isolation?",
            citation: "src/tools/container/validation.rs:65",
            snippet: "theorem docker_sock_mount_always_rejected : validateVolumeMountModel hasMeta opts abs trav true sys = false",
            correct: "`validate_volume_spec` always rejects `docker.sock`/root/traversal mounts, and `ProcessManager::remove` refuses active processes until stopped",
            wrong_a: "Allows `/var/run/docker.sock` if mounted `:ro`",
            wrong_b: "`ProcessManager::remove` deletes running entries without stopping them",
        },
        ProofQuestion {
            id: "PA48:workspace_unknown_cov_never_discharges",
            question: "PROOF DRILL [PA48]: Under `workspace_unknown_cov_never_discharges`, what does `Ledger::record_evidence` do when `TestsExecuted` has `Scope::WorkspaceCoverageUnknown`?",
            citation: "src/phi/ledger.rs:478",
            snippet: "theorem workspace_unknown_cov_never_discharges : assessObligation .testsExecuted .unconfirmedCoverage .unknown true passed snapSeq obSeq false false = .error .coverageUnknown",
            correct: "Discharges 0 `UnconfirmedCoverage` obligations (`CoverageUnknown`) and increments `passing_runs_without_coverage` instead",
            wrong_a: "Discharges all `UnconfirmedCoverage` obligations in the workspace",
            wrong_b: "Discharges `UnreviewedChange` obligations",
        },
        ProofQuestion {
            id: "PA49:spoofed_userinfo_never_local",
            question: "PROOF DRILL [PA49]: Under `spoofed_userinfo_never_local` & `http_with_userinfo_always_insecure_remote`, how does `is_local_endpoint` classify `http://localhost@evil.example/v1`?",
            citation: "src/config/api_key.rs:115",
            snippet: "theorem spoofed_userinfo_never_local (e : EndpointSecurityState) (h : e.hasUserinfo = true) : isLocalEndpointModel e = false",
            correct: "Returns `false` (and `is_insecure_remote_endpoint` returns `true`) because userinfo spoofing never qualifies as a local loopback endpoint",
            wrong_a: "Returns `true` because the URL begins with `http://localhost`",
            wrong_b: "Automatically rewrites the scheme to `https://`",
        },
        ProofQuestion {
            id: "PA50:code_shaped_ge_64_strictly_boosted",
            question: "PROOF DRILL [PA50]: Under `code_shaped_ge_64_strictly_boosted` (`AGENTS.md` Rule 4), how does `estimate_content_tokens` calibrate code-shaped inputs with `>= 64` raw BPE tokens?",
            citation: "src/token_count.rs:145",
            snippet: "theorem code_shaped_ge_64_strictly_boosted (raw : Nat) (h : raw ≥ 64) : estimateContentTokensModel raw true > raw",
            correct: "Applies the measured 1.10x ceiling calibration (`(raw * 110 + 99) / 100`) while keeping prose and short snippets uncalibrated",
            wrong_a: "Divides character length by 4",
            wrong_b: "Truncates token counts to 64",
        },
        ProofQuestion {
            id: "PA51:unowned_or_above_visible_top_rejected_rule6",
            question: "PROOF DRILL [PA51]: Under `unowned_or_above_visible_top_rejected_rule6` (`AGENTS.md` Rule 6), when does `WindowManager::move_resize` reject a window placement?",
            citation: "src/computer/window.rs:75",
            snippet: "theorem unowned_or_above_visible_top_rejected_rule6 (hAbove : y < minY) : checkWindowPlacementRule6Model false ... = false ∧ checkWindowPlacementRule6Model true ... = false",
            correct: "Whenever the window title lacks an owned prefix (e.g. `sw-`) or the target box falls outside the visible region (`y < 768` or `x + width > 7680`)",
            wrong_a: "Allows moving any desktop window if width and height are positive",
            wrong_b: "Allows `y = 0` on the top VGA strip for all windows",
        },
        ProofQuestion {
            id: "PA52:json_mode_routes_diagnostics_to_stderr",
            question: "PROOF DRILL [PA52]: Under `json_mode_routes_diagnostics_to_stderr_and_blocks_hyperlinks`, what do `diagnostic_sink_for(true)` and `hyperlinks_wanted(..., true, ...)` guarantee?",
            citation: "src/output/mod.rs:42",
            snippet: "theorem json_mode_routes_diagnostics_to_stderr_and_blocks_hyperlinks : diagnosticSinkForModel true = .stderr ∧ hyperlinksWantedModel styled true env dumb = false",
            correct: "JSON mode routes all diagnostics to `Stderr` and suppresses OSC-8 terminal hyperlinks so `Stdout` remains machine-parseable JSON",
            wrong_a: "Emits OSC-8 hyperlinks to `Stdout` when `SELFWARE_HYPERLINKS=1`",
            wrong_b: "Routes diagnostics to `Stdout` in JSON mode",
        },
        ProofQuestion {
            id: "PA53:unhonored_effort_immediately_disables_thinking",
            question: "PROOF DRILL [PA53]: Under `unhonored_effort_immediately_disables_thinking`, what does `apply_reasoning_step_down` do on a model (like `qwen3.8`) that ignores `reasoning_effort` when `enable_thinking` is true?",
            citation: "src/api/client.rs:3147",
            snippet: "theorem unhonored_effort_immediately_disables_thinking (isQwen : Bool) (lvl : ReasoningEffortLevel) : stepDownReasoningModel isQwen false lvl true = .thinkingDisabled",
            correct: "Immediately disables `chat_template_kwargs.enable_thinking` (`ThinkingDisabled`) instead of wasting retry steps lowering `reasoning_effort`",
            wrong_a: "Steps down through `high -> medium -> low` before disabling thinking",
            wrong_b: "Returns `None` on the first call without modifying the request body",
        },
        ProofQuestion {
            id: "PA54:lite_preserves_non_rust_verbatim",
            question: "PROOF DRILL [PA54]: Under `lite_preserves_non_rust_verbatim` (`AGENTS.md` Rule 4), how does `TierMeasurer::measure(&ContextMode::Lite)` account for non-Rust `Code` nodes (e.g., `.toml`, `.py`, `.js`)?",
            citation: "src/evolve/context_fit.rs:215",
            snippet: "theorem lite_preserves_non_rust_verbatim : measureTierTokensModel rc rit rcomp rsk nrc nrcomp tst .lite = rsk + nrc",
            correct: "Counts their full `code_tokens` verbatim because `build_envelope` ships non-`.rs` `Code` nodes verbatim in `Lite` mode",
            wrong_a: "Applies the 0.18 signature fraction to every file regardless of extension",
            wrong_b: "Counts non-Rust `Code` nodes as 0 tokens in `Lite` mode",
        },
        ProofQuestion {
            id: "PA55:zero_executed_tests_never_succeeds",
            question: "PROOF DRILL [PA55]: Under `zero_executed_tests_never_succeeds` (`AGENTS.md` Rule 3), what does `cargo::test_run_verdict(true, 0, 0, ...)` return when `cargo test` exits 0 with `0 passed; 0 failed`?",
            citation: "src/tools/cargo.rs:678",
            snippet: "theorem zero_executed_tests_never_succeeds (exitOk : Bool) : (cargoTestRunVerdictModel exitOk 0 0).1 = false",
            correct: "Returns `success = false` and `zero_tests_ran = true` with an explicit warning so an unmatched filter never masquerades as a green test run",
            wrong_a: "Returns `success = true` because the cargo process exited with status 0",
            wrong_b: "Automatically re-runs `cargo test` without filters",
        },
        ProofQuestion {
            id: "PA56:external_modification_blocks_unforced_restore",
            question: "PROOF DRILL [PA56]: Under `external_modification_blocks_unforced_restore`, what does `restore_checkpoint_guarded(checkpoint, false)` do when an edited file was modified on disk after the checkpoint?",
            citation: "src/session/edit_history.rs:505",
            snippet: "theorem external_modification_blocks_unforced_restore : canRestoreSnapshotGuarded false false = false ∧ canRestoreSnapshotGuarded false true = true",
            correct: "Rejects the unforced restore with an error before writing any file, preserving the external edit on disk",
            wrong_a: "Overwrites the external edit with `before_content` silently",
            wrong_b: "Deletes the file from disk to force a clean checkout",
        },
        ProofQuestion {
            id: "PA57:operator_home_candidate_never_selected",
            question: "PROOF DRILL [PA57]: Under `operator_home_candidate_never_selected`, can `select_arm_git` select a modern git 2.45 binary inside `operator_home` when system git is 2.39?",
            citation: "src/safety/quarantine.rs:206",
            snippet: "theorem operator_home_candidate_never_selected : selectArmGitVersion sMaj sMin cMaj cMin true = (sMaj, sMin, gitVersionSupportsAttrSource sMaj sMin)",
            correct: "Never — quarantined arms reject candidates inside `operator_home` and only promote non-home git >= 2.40 binaries",
            wrong_a: "Yes, any git >= 2.40 on the operator's PATH is selected regardless of directory",
            wrong_b: "Only when the operator home git is a symlink to `/usr/bin/git`",
        },
        ProofQuestion {
            id: "PA58:preexisting_artifacts_and_markup_tags_allowed",
            question: "PROOF DRILL [PA58]: Under `preexisting_artifacts_and_markup_tags_allowed`, when does `refuse_display_artifacts` reject an edit?",
            citation: "src/tools/file.rs:1667",
            snippet: "theorem preexisting_artifacts_and_markup_tags_allowed : refuseDisplayArtifactsModel true false false false false = true ∧ refuseDisplayArtifactsModel false false true false false = true",
            correct: "When the replacement introduces a fresh `[REDACTED:<kind>]` marker or introduces `&lt;` before a tool/special tag in a non-markup source file",
            wrong_a: "Whenever `&amp;` or `&quot;` appears in any file",
            wrong_b: "Whenever an HTML file contains `&lt;tool_result>`",
        },
        ProofQuestion {
            id: "PA59:third_summary_failure_latches_disable",
            question: "PROOF DRILL [PA59]: Under `third_summary_failure_latches_disable`, how many consecutive summary failures disable `ContextCompressor` summaries for the remainder of the task?",
            citation: "src/agent/context.rs:394",
            snippet: "theorem third_summary_failure_latches_disable : stepSummaryFailureStrike 0 = (1, false) ∧ stepSummaryFailureStrike 1 = (2, false) ∧ stepSummaryFailureStrike 2 = (3, true)",
            correct: "Exactly 3 failures (`MAX_SUMMARY_FAILURES_PER_TASK = 3`), reset only on `note_summary_accepted` or `reset_summary_state_for_task`",
            wrong_a: "1 failure disables summaries permanently across all future tasks",
            wrong_b: "Summaries are retried on every turn without a per-task failure cap",
        },
        ProofQuestion {
            id: "PA60:protected_or_outside_scope_always_rejected",
            question: "PROOF DRILL [PA60]: Under `protected_or_outside_scope_always_rejected`, what does `verify_staged_diff` return if a staged shadow worktree modifies `Cargo.toml` or `src/safety/guard.rs`?",
            citation: "src/evolve/apply.rs:241",
            snippet: "theorem protected_or_outside_scope_always_rejected : (verifyStagedPathGate sc sym false false path).isSome = true ∧ (verifyStagedPathGate sc sym inScope true path).isSome = true",
            correct: "Rejects the staged diff with `RejectReason::OutOfScope` (`diff_out_of_scope: ...`) before compilation or merge",
            wrong_a: "Stages `Cargo.toml` changes if `cargo check` passes",
            wrong_b: "Allows `src/safety/` edits when `src/lib.rs` is also modified",
        },
        ProofQuestion {
            id: "PA61:map_reduce_reducer_gated_on_completed",
            question: "PROOF DRILL [PA61]: Under `map_reduce_reducer_gated_on_completed`, when does `execute_map_reduce` invoke the reducer step?",
            citation: "src/swl/runtime/mod.rs:1058",
            snippet: "theorem map_reduce_reducer_gated_on_completed : (swlMapReduceDecision st red).1 = true ↔ st = .completed",
            correct: "Only when the map phase finishes with `ExecutionStatus::Completed` (`AGENTS.md` Rule 3)",
            wrong_a: "Even when map branches fail so partial results are merged",
            wrong_b: "Whenever a reducer block is syntactically present in the SWL file",
        },
        ProofQuestion {
            id: "PA63:verification_passed_iff_all_and_nonempty",
            question: "PROOF DRILL [PA63]: Under `verification_passed_iff_all_and_nonempty`, what does `VerificationGate::verify` report when `checks` is empty?",
            citation: "src/testing/verification.rs:631",
            snippet: "theorem verification_passed_iff_all_and_nonempty : verificationSuitePassed total passed = true ↔ (total > 0 ∧ passed = total)",
            correct: "Returns `passed = false` because vacuous 0-check suites never claim verified status (`AGENTS.md` Rule 3)",
            wrong_a: "Returns `passed = true` by vacuous truth (`all()` on an empty iterator)",
            wrong_b: "Skips verification and marks the checkpoint green",
        },
        ProofQuestion {
            id: "PA64:gpu_critical_blocks_compute",
            question: "PROOF DRILL [PA64]: Under `gpu_critical_blocks_compute`, what throttle action does `GpuMonitor` enforce when GPU temperature reaches `critical_temp_c` (90°C)?",
            citation: "src/resources/gpu.rs:180",
            snippet: "theorem gpu_critical_blocks_compute (hCrit : t ≥ 90) : gpuCanRunCompute (classifyGpuThrottle t u) = false",
            correct: "Enforces `ThrottleAction::Pause` and blocks new compute jobs (`can_run_compute() == false`)",
            wrong_a: "Reduces batch size by 25% while continuing to schedule GPU jobs",
            wrong_b: "Logs a warning without throttling compute dispatch",
        },
        ProofQuestion {
            id: "PA65:frozen_selector_ignores_official_eval_and_prefers_smaller_source_only_patch",
            question: "PROOF DRILL [PA65]: Under `frozen_selector_ignores_official_eval_and_prefers_smaller_source_only_patch`, how does `CandidatePool::select_frozen` rank SWE-bench Pro candidates?",
            citation: "src/bench_harness/swebench_pro/candidate.rs:115",
            snippet: "theorem frozen_selector_ignores_official_eval_and_prefers_smaller_source_only_patch : swebenchCandidateBetter true true 2 3 1 true true 4 2 2 = true",
            correct: "Prefers source-only, minimal-diff, syntax-passing patches while remaining 100% blind to `official_eval` test outcomes",
            wrong_a: "Selects whichever candidate has `official_eval.resolved == true`",
            wrong_b: "Always returns the largest patch with the most modified files",
        },
        ProofQuestion {
            id: "PA66:task_edit_rejects_retroactive_turn_or_token_ceiling",
            question: "PROOF DRILL [PA66]: Under `task_edit_rejects_retroactive_turn_or_token_ceiling`, what does `TaskEdit::validate` do when `max_turns` or `token_budget` is `<=` already-consumed usage?",
            citation: "src/lifecycle/control.rs:113",
            snippet: "theorem task_edit_rejects_retroactive_turn_or_token_ceiling (u : Nat) : validateTaskEditModel true u (some u) 100 none = false",
            correct: "Rejects the edit with a validation error so a live task cannot be retroactively placed into budget violation",
            wrong_a: "Accepts the edit and resets `turns_used` to 0",
            wrong_b: "Silently clamps the new ceiling up to `turns_used + 1`",
        },
        ProofQuestion {
            id: "PA67:single_tree_or_tied_scores_never_claim_ranking_stability",
            question: "PROOF DRILL [PA67]: Under `single_tree_or_tied_scores_never_claim_ranking_stability`, what does `ReplaySimulator::compute_ranking_stability` report when evaluated on only 1 tree?",
            citation: "src/evolution/replay.rs:340",
            snippet: "theorem single_tree_or_tied_scores_never_claim_ranking_stability : rankingStabilityGateModel 1 2 1000 1000 = some (0, false)",
            correct: "Returns `kendall_w = 0.0` and `is_stable = false` (`AGENTS.md` Rule 3 honesty gate)",
            wrong_a: "Returns `kendall_w = 1.0` and `is_stable = true` because a single tree has zero rank disagreement",
            wrong_b: "Panics unless at least 10 trees are provided",
        },
        ProofQuestion {
            id: "PA68:wall_clock_budget_precedes_token_budget_and_measured_max",
            question: "PROOF DRILL [PA68]: Under `wall_clock_budget_precedes_token_budget_and_measured_max`, how does `WorkflowBudget::exceeded` evaluate wall-clock vs token limits?",
            citation: "src/orchestration/workflows.rs:210",
            snippet: "theorem wall_clock_budget_precedes_token_budget_and_measured_max : checkWorkflowBudgetModel (some 10) (some 200) 10000 150 120 80 1 = .wallClock 10000 10000",
            correct: "Checks `WallClockBudget` first and compares `max_tokens` against `measured_tokens = max(total_tokens, prompt_tokens + completion_tokens)`",
            wrong_a: "Uses `total_tokens` even when `prompt_tokens + completion_tokens` is larger",
            wrong_b: "Checks `TokenBudget` before `WallClockBudget`",
        },
        ProofQuestion {
            id: "PT1:tests_never_discharge_review",
            question: "PROOF DRILL [PT1]: Under `tests_never_discharge_review` in `HarnessAndTwinBounds.lean`, can a green test clear `UnreviewedChange`?",
            citation: "src/phi/ledger.rs:1",
            snippet: "theorem tests_never_discharge_review : passing test runs only discharge UnconfirmedCoverage",
            correct: "Never — only human review discharges UnreviewedChange obligations",
            wrong_a: "Yes, if cargo test --lib passes with 0 warnings",
            wrong_b: "Yes, when diff size is under 50 lines",
        },
    ];

    let q = &QUESTIONS[seed % QUESTIONS.len()];
    let (raw_path, _) = q.citation.rsplit_once(':').unwrap_or((q.citation, ""));
    let target_sym = formal_drill_target_symbol(q.id);
    let (resolved_span, _) =
        resolve_grounded_symbol_span_in_workspace(workspace_root, raw_path, target_sym, 12);
    let resolved_citation = format_citation_with_span(raw_path, resolved_span);
    let correct_slot = seed % 3;
    let mut options = [String::new(), String::new(), String::new()];
    options[correct_slot] = q.correct.to_string();
    options[(correct_slot + 1) % 3] = q.wrong_a.to_string();
    options[(correct_slot + 2) % 3] = q.wrong_b.to_string();

    BossBattleDrill {
        question: q.question.to_string(),
        symbol_name: q.id.to_string(),
        citation: resolved_citation,
        code_snippet: q.snippet.to_string(),
        options,
        correct_index: correct_slot,
    }
}

fn formal_drill_target_symbol(id: &str) -> &'static str {
    match id {
        "PA1:skeptical_dominates_non_error" => "fn classify_signal_emotion",
        "PA2:redaction_always_withholds" => "fn derive_grounded_trust_state",
        "PA4:regression_hydra_dominates_observed" => "fn classify_debt_boss_archetype(",
        "PA5:consolidate_failure_zeros_counters" => "fn evaluate_dream_status",
        "PA6:demote_preserves_first_message" => "fn demote_mid_conversation_system_messages",
        "PA7:foreign_worktree_entry_always_retained" => "fn invalidate_path",
        "PA8:corrupt_snapshot_never_restores" => "fn restore_checkpoint_guarded",
        "PA10:non_trusted_never_auto_allowed" => "fn gate_decision",
        "PA11:overflow_reports_map_and_fits_false" => "fn fit_tier",
        "PA12:staged_from_running_iff_verified_and_compiled" => "enum ApplyStatus",
        "PA13:auto_mode_prompts_destructive_protected_high_risk" => "RiskLevel::High",
        "PA14:cb_half_open_single_failure_reopens" => "CircuitState::HalfOpen",
        "PA15:depends_on_excluded_from_cycle_check" => "EdgeType::DependsOn",
        "PA16:active_viseme_outside_single_span_is_rest" => "fn active_viseme_at",
        "PA17:context_overflow_prefix_dominates_all" => "FailureKind::ContextOverflow",
        "PA18:rate_limiter_clock_skew_stays_in_current_window" => "struct ActionRateLimiter",
        "PA19:pre_tool_use_never_continues_on_hook_error" => "enum SkipKind",
        "PA20:guardrail_eval_error_with_block_blocks" => "fn should_block",
        "PA21:shell_exec_unsafe_env_or_custom_shell_never_reads" => "GIT_EXTERNAL_DIFF",
        "PA22:critical_clamps_context_and_queue" => "fn adjust_for_pressure",
        "PA23:intervening_mutation_excuses_duplicate" => "fn productive_streak",
        "PA24:evict_oldest_fits_when_new_entry_within_cap" => "fn add_raw_entry",
        "PA25:rsi_no_eligible_mutation_preserves_breaker" => "CycleOutcome::NoEligibleMutation",
        "PA26:sabotage_test_deletion_never_promotes" => "fn evaluate_candidate_promotion",
        "PA27:zero_threshold_never_meets_consensus" => "consensus_threshold",
        "PA28:escalation_success_preserves_deferred_or_resets_retry_attempts" => {
            "if escalated_execution.deferred_to_caller {"
        }
        "PA29:critical_finding_blocks_promotion" => "fn simulate_10000_reviewer_governance",
        "PA30:word_boundary_blocks_false_positive_micro" => "fn is_micro_model",
        "PA31:cooldown_always_zeros_priority_weight" => "fn priority_weight",
        "PA32:incomplete_reporting_preserves_status" => "fn complete_task",
        "PA33:temporal_decay_score_bps_bounded" => "fn decay_score_at",
        "PA34:eval_composite_empty_always_passes" => "Condition::Composite",
        "PA35:discovery_root_io_error_fails_closed" => "fn discovery_root_is_private",
        "PA36:checkpoint_resume_requires_matching_fingerprint_and_completed" => {
            "step_effective_resume_fingerprint"
        }
        "W4:workflow_resume_input_and_upstream_invalidation" => {
            "fn step_effective_resume_fingerprint"
        }
        "PA37:narrow_cargo_pass_does_not_clear_full_suite" => "cargo test",
        "PA38:project_skill_requires_ledger_and_matching_hashes" => "fn discover_dir",
        "PA39:vector_autocompact_triggers_strictly_above_30_pct" => "fn remove(",
        "PA40:readiness_any_fail_gates_status_blocked" => "pub async fn evaluate",
        "PA41:unsafe_quoting_blocks_pre_tool_use" => "SkipKind::HookFailure",
        "PA42:mcp_default_gate_blocks_all_mutations" => "SELFWARE_MCP_ALLOW_DESTRUCTIVE",
        "PA43:replay_promotion_ready_iff" => "fn promotion_readiness",
        "PA44:anomaly_alert_gate_distinguishes_source_vs_spike" => "fn process_entry",
        "PA45:registry_update_terminal_sticky" => "fn update_status",
        "PA46:checkpoint_delta_rejects_cap_removal" => "fn compute_delta",
        "PA47:docker_sock_mount_always_rejected" => "fn validate_volume_spec",
        "PA48:workspace_unknown_cov_never_discharges" => "fn record_evidence(",
        "PA49:spoofed_userinfo_never_local" => "fn is_local_endpoint",
        "PA50:code_shaped_ge_64_strictly_boosted" => "fn estimate_content_tokens",
        "PA51:unowned_or_above_visible_top_rejected_rule6" => "fn placement_inside_region",
        "PA52:json_mode_routes_diagnostics_to_stderr" => "fn diagnostic_sink_for",
        "PA53:unhonored_effort_immediately_disables_thinking" => "fn apply_reasoning_step_down",
        "PA54:lite_preserves_non_rust_verbatim" => "ContextMode::Lite",
        "PA55:zero_executed_tests_never_succeeds" => "fn test_run_verdict",
        "PA56:external_modification_blocks_unforced_restore" => "fn restore_checkpoint_guarded",
        "PA57:operator_home_candidate_never_selected" => "fn select_arm_git",
        "PA58:preexisting_artifacts_and_markup_tags_allowed" => "fn refuse_display_artifacts",
        "PA59:third_summary_failure_latches_disable" => "MAX_SUMMARY_FAILURES_PER_TASK",
        "PA60:protected_or_outside_scope_always_rejected" => "fn verify_staged_diff",
        "PA61:map_reduce_reducer_gated_on_completed" => "fn execute_map_reduce",
        "PA63:verification_passed_iff_all_and_nonempty" => "pub struct VerificationGate",
        "PA64:gpu_critical_blocks_compute" => "pub async fn throttle_compute",
        "PA65:frozen_selector_ignores_official_eval_and_prefers_smaller_source_only_patch" => {
            "fn select_frozen"
        }
        "PA66:task_edit_rejects_retroactive_turn_or_token_ceiling" => {
            "pub fn validate(&self, current: &LiveTask)"
        }
        "PA67:single_tree_or_tied_scores_never_claim_ranking_stability" => {
            "fn compute_ranking_stability"
        }
        "PA68:wall_clock_budget_precedes_token_budget_and_measured_max" => "WallClockBudget",
        "PT1:tests_never_discharge_review" => "UnreviewedChange",
        _ => "",
    }
}

fn is_formal_drill_symbol(symbol_name: &str) -> bool {
    symbol_name.contains(':')
        && (symbol_name.starts_with("PA")
            || symbol_name.starts_with("PT")
            || symbol_name.starts_with("W"))
}

/// Locate the deterministic seed index for a formal proof drill whose `symbol_name`
/// matches or starts with `id_or_prefix` (case-insensitive, e.g. `"PA36"` or `"W4"`).
pub fn find_formal_drill_seed(id_or_prefix: &str) -> Option<usize> {
    let needle = id_or_prefix.trim();
    if needle.is_empty() {
        return None;
    }
    let needle_lower = needle.to_ascii_lowercase();
    let prefix_colon = format!("{needle_lower}:");
    for seed in 0..128 {
        let drill = generate_formal_drill(seed);
        let sym_lower = drill.symbol_name.to_ascii_lowercase();
        if sym_lower == needle_lower || sym_lower.starts_with(&prefix_colon) {
            return Some(seed);
        }
    }
    None
}

/// Classify the exact citation grounding status of `drill` inside `workspace_root`:
/// returns [`DrillGroundingStatus::Verified`] ONLY when the cited path is a readable
/// regular non-symlink single-link file inside `workspace_root`, carries an explicit
/// in-bounds 1-based line span, and those exact lines match the target symbol/anchor.
pub fn drill_grounding_status_in_workspace(
    workspace_root: &Path,
    drill: &BossBattleDrill,
) -> DrillGroundingStatus {
    let (path, explicit_span) = parse_explicit_citation_span(&drill.citation);
    let anchor = if is_formal_drill_symbol(&drill.symbol_name) {
        formal_drill_target_symbol(&drill.symbol_name)
    } else {
        drill.symbol_name.as_str()
    };
    verify_workspace_span_grounding(workspace_root, path, explicit_span, anchor)
}

/// Return `true` strictly when `drill.citation`'s target file exists inside
/// `workspace_root` as a regular non-symlink single-link file (`read_broad_discovery_utf8`),
/// carries an explicit in-bounds line span, and those lines contain the drill's
/// target symbol or code anchor (`AGENTS.md` Rule 3).
pub fn is_drill_citation_grounded_in_workspace(
    workspace_root: &Path,
    drill: &BossBattleDrill,
) -> bool {
    drill_grounding_status_in_workspace(workspace_root, drill).is_grounded()
}

/// Human-readable grounded explanation for a graded [`BossBattleDrill`].
pub fn explain_graded_drill(drill: &BossBattleDrill, correct: bool) -> String {
    let ws = crate::tools::workspace_root::current_path();
    explain_graded_drill_in_workspace(&ws, drill, correct)
}

/// Human-readable explanation for a graded [`BossBattleDrill`] evaluated against
/// `workspace_root`: emits `"Verified"` ONLY when `correct` and the cited target
/// span is verified in-bounds against the file contents inside `workspace_root`;
/// otherwise prints `"Correct (FileReadableUnverified)"` or `"Correct (Unverified)"`.
pub fn explain_graded_drill_in_workspace(
    workspace_root: &Path,
    drill: &BossBattleDrill,
    correct: bool,
) -> String {
    let status = drill_grounding_status_in_workspace(workspace_root, drill);
    let verdict = if !correct {
        "Incorrect"
    } else {
        match status {
            DrillGroundingStatus::Verified => "Verified",
            DrillGroundingStatus::FileReadableUnverified => "Correct (FileReadableUnverified)",
            DrillGroundingStatus::Unverified => "Correct (Unverified)",
        }
    };
    let correct_answer = &drill.options[drill.correct_index];
    format!(
        "{verdict} `{}` (`{}`): {correct_answer}. Formal/code anchor: `{}`.",
        drill.symbol_name, drill.citation, drill.code_snippet
    )
}

/// Serialize `generate_formal_drill(seed)` into the JSON shape consumed by `/api/phi/arena/drill`.
pub fn generate_formal_drill_json(seed: usize) -> Value {
    let ws = crate::tools::workspace_root::current_path();
    generate_formal_drill_json_in_workspace(&ws, seed)
}

/// Serialize `generate_formal_drill_in_workspace(workspace_root, seed)` into the JSON shape
/// consumed by `/api/phi/arena/drill`, resolving spans strictly relative to `workspace_root`.
pub fn generate_formal_drill_json_in_workspace(workspace_root: &Path, seed: usize) -> Value {
    let drill = generate_formal_drill_in_workspace(workspace_root, seed);
    let status = drill_grounding_status_in_workspace(workspace_root, &drill);
    let (path, explicit_span) = parse_explicit_citation_span(&drill.citation);
    let grounded = status.is_grounded();
    let (start_line, end_line) = match (explicit_span, grounded) {
        (Some((s, e)), true) => (json!(s), json!(e)),
        _ => (Value::Null, Value::Null),
    };
    let explanation = explain_graded_drill_in_workspace(workspace_root, &drill, true);
    json!({
        "seed": seed,
        "kind": "formal_proof",
        "question": drill.question,
        "symbol_name": drill.symbol_name,
        "citation": drill.citation,
        "code_snippet": drill.code_snippet,
        "explanation": explanation,
        "path": path,
        "start_line": start_line,
        "end_line": end_line,
        "grounded": grounded,
        "verification_status": status.as_str(),
        "options": drill.options,
        "correct_index": drill.correct_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_phi_formal_invariants_rejects_corrupt_empty_and_mismatched_tables() {
        let valid = verify_phi_formal_invariants();
        assert_eq!(valid["all_passed"], false);
        assert_eq!(valid["failed_rows"], 0);
        let verified = valid["verified_rows"].as_u64().unwrap();
        let unevaluated = valid["unevaluated_rows"].as_u64().unwrap();
        let total = valid["total_rows"].as_u64().unwrap();
        assert!(verified > 0);
        assert!(unevaluated > 0);
        assert_eq!(verified + unevaluated, total);
        assert_eq!(valid["trust_state"], "partial_table_conformance_unverified");
        assert!(valid["unevaluated_domains"]
            .as_array()
            .is_some_and(|d| !d.is_empty()));
        let uneval_names: Vec<&str> = valid["unevaluated_domains"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        for phi_dom in [
            "signal_emotion",
            "trust_state",
            "presence_route",
            "debt_boss",
            "dream_status",
            "arena_profile",
            "phi_viseme",
            "phi_ledger_posture",
            "phi_posture",
            "phi_steward",
        ] {
            assert!(
                !uneval_names.contains(&phi_dom),
                "Phi domain {phi_dom} must not remain unevaluated in verify_phi_formal_invariants"
            );
        }
        #[cfg(feature = "self-improvement")]
        assert!(
            !uneval_names.contains(&"apply_lifecycle"),
            "apply_lifecycle must be evaluated by check_formal_table_row when self-improvement is enabled"
        );

        let fully_evaluated = verify_phi_formal_invariants_from_tables(
            r#"[["signal_emotion:0","fail=true,debt=false,unc=false,run=false,cit=false","error"]]"#,
            r#"[["phi_steward","all_clear","none"]]"#,
        );
        assert_eq!(fully_evaluated["all_passed"], true);
        assert_eq!(fully_evaluated["verified_rows"], 2);
        assert_eq!(fully_evaluated["unevaluated_rows"], 0);
        assert_eq!(fully_evaluated["failed_rows"], 0);
        assert_eq!(fully_evaluated["trust_state"], "table_conformance_verified");

        let corrupt = verify_phi_formal_invariants_from_tables("{corrupt", "[]");
        assert_eq!(corrupt["all_passed"], false);
        assert_eq!(corrupt["trust_state"], "unverified");

        let empty = verify_phi_formal_invariants_from_tables("[]", "[]");
        assert_eq!(empty["all_passed"], false);
        assert_eq!(empty["trust_state"], "unverified");

        let bad_row = verify_phi_formal_invariants_from_tables(
            r#"[["signal_emotion:0","fail=true,debt=false,unc=false,run=false,cit=false","curious"]]"#,
            r#"[["phi_steward","all_clear","none"]]"#,
        );
        assert_eq!(bad_row["all_passed"], false);
        assert_eq!(bad_row["failed_rows"], 1);
        assert_eq!(bad_row["trust_state"], "degraded");
    }

    #[test]
    fn debt_boss_withholds_arena_clear_on_incomplete_captures_and_unrecorded_mutations() {
        let unrecorded_activity = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "incomplete",
                "phase": "completed",
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 2
                }
            }]
        });
        let boss = compute_debt_boss_state(&unrecorded_activity, 100, 0);
        assert_eq!(boss.current_hp, 80);
        assert!(boss.boss_name.contains("Phantom Specter"));
        assert!(!boss.boss_name.contains("Arena Clear"));
        assert!(boss.quests[0].contains("Audit 2 uncertain mutation(s)"));

        let truncated_activity = json!({
            "status": "incomplete",
            "reason": "capture_limit",
            "agents": [{
                "status": "available",
                "phase": "completed",
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let truncated_boss = compute_debt_boss_state(&truncated_activity, 100, 0);
        assert!(truncated_boss.current_hp >= 40);
        assert!(truncated_boss.boss_name.contains("Phantom Specter"));
        assert!(!truncated_boss.boss_name.contains("Arena Clear"));
        assert!(!truncated_boss.quests[0].contains("All observed agent obligations cleared"));

        let null_counter_activity = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": null,
                    "failed_runs": 0
                }
            }]
        });
        let null_boss = compute_debt_boss_state(&null_counter_activity, 100, 0);
        assert!(!null_boss.obs_complete);
        assert_eq!(null_boss.raw_hp, 40);
        assert!(null_boss.boss_name.contains("Phantom Specter"));
        assert!(!null_boss.boss_name.contains("Arena Clear"));
    }

    #[test]
    fn arena_profile_and_rsi_umbrella_fail_closed_on_corrupt_or_symlink_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        // 1. Genuine NotFound returns clean profile (no load_error) and closed absent RSI breaker.
        let clean_prof = load_arena_profile(ws);
        assert!(clean_prof.load_error.is_none());
        let absent_rsi = read_rsi_umbrella_summary(ws);
        assert_eq!(absent_rsi["rsi_state_present"], false);
        assert!(absent_rsi["rsi_state_error"].is_null());
        assert_eq!(absent_rsi["circuit_breaker_open"], false);

        // 2. Corrupt arena_profile.json surfaces `load_error` and blocks `save_arena_profile` overwrite.
        let phi_dir = ws.join(".selfware/phi");
        std::fs::create_dir_all(&phi_dir).unwrap();
        let prof_path = phi_dir.join("arena_profile.json");
        std::fs::write(&prof_path, "{corrupt-profile").unwrap();
        assert!(try_load_arena_profile(ws).is_err());
        let poisoned = load_arena_profile(ws);
        assert!(poisoned.load_error.is_some());
        assert!(
            save_arena_profile(ws, &poisoned).is_err(),
            "save_arena_profile must refuse to overwrite corrupt arena_profile.json"
        );
        assert!(
            save_arena_profile(ws, &PhiArenaProfile::default()).is_err(),
            "latched workspace must refuse default overwrite until corrupt file is resolved"
        );
        assert_eq!(
            std::fs::read_to_string(&prof_path).unwrap(),
            "{corrupt-profile"
        );

        // Removing the corrupt file clears the latch and allows fresh persistence.
        std::fs::remove_file(&prof_path).unwrap();
        let recovered = load_arena_profile(ws);
        assert!(recovered.load_error.is_none());
        save_arena_profile(ws, &recovered).unwrap();

        // 3. Corrupt or symlinked `.selfware/rsi_state.json` fails closed (`circuit_breaker_open: true`).
        let rsi_path = ws.join(".selfware/rsi_state.json");
        std::fs::write(&rsi_path, "{corrupt-rsi").unwrap();
        let corrupt_rsi = read_rsi_umbrella_summary(ws);
        assert_eq!(corrupt_rsi["rsi_state_present"], false);
        assert!(corrupt_rsi["rsi_state_error"].is_string());
        assert_eq!(
            corrupt_rsi["circuit_breaker_open"], true,
            "corrupt rsi_state.json must fail closed with circuit_breaker_open=true"
        );

        #[cfg(unix)]
        {
            std::fs::remove_file(&rsi_path).unwrap();
            std::os::unix::fs::symlink(ws.join("missing_rsi_target.json"), &rsi_path).unwrap();
            let linked_rsi = read_rsi_umbrella_summary(ws);
            assert!(linked_rsi["rsi_state_error"].is_string());
            assert_eq!(linked_rsi["circuit_breaker_open"], true);

            // 4. Non-system ancestor symlink of `workspace_root` must be refused by
            //    `try_load_arena_profile`, `save_arena_profile`, and `read_rsi_umbrella_summary`.
            let real_ws = dir.path().join("real_workspace_target");
            std::fs::create_dir_all(&real_ws).unwrap();
            let symlink_parent = dir.path().join("ancestor_link");
            std::os::unix::fs::symlink(&real_ws, &symlink_parent).unwrap();
            let via_symlink = symlink_parent.join("sub");
            std::fs::create_dir_all(real_ws.join("sub")).unwrap();

            assert!(
                try_load_arena_profile(&via_symlink).is_err(),
                "try_load_arena_profile must refuse non-system ancestor symlink"
            );
            assert!(
                save_arena_profile(&via_symlink, &PhiArenaProfile::default()).is_err(),
                "save_arena_profile must refuse non-system ancestor symlink"
            );
            assert!(
                !real_ws.join("sub/.selfware").exists(),
                "save_arena_profile must never create .selfware through an ancestor symlink"
            );
            let ancestor_rsi = read_rsi_umbrella_summary(&via_symlink);
            assert!(ancestor_rsi["rsi_state_error"].is_string());
            assert_eq!(ancestor_rsi["circuit_breaker_open"], true);
        }
    }

    #[test]
    fn every_formal_drill_and_fallback_landmark_cites_existing_file_and_target_symbol() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        // 1. Empty-graph fallback landmarks (`PhiPolicy`, `DeduplicationAnalyzer`, `Viseme`)
        let empty_graph = crate::evolve::Graph {
            nodes: Vec::new(),
            edges: Vec::new(),
        };
        for seed in 0..3 {
            let drill = generate_graph_drill(&empty_graph, seed);
            let rel = drill["path"].as_str().unwrap();
            let sym = drill["symbol_name"].as_str().unwrap();
            let start = drill["start_line"].as_u64().unwrap() as usize;
            let end = drill["end_line"].as_u64().unwrap() as usize;
            let full = repo_root.join(rel);
            assert!(
                full.is_file(),
                "fallback landmark file missing: {}",
                full.display()
            );
            let src = std::fs::read_to_string(&full).unwrap();
            let lines: Vec<&str> = src.lines().collect();
            assert!(
                start >= 1 && start <= end && end <= lines.len(),
                "invalid fallback span {rel}:{start}-{end} (len={})",
                lines.len()
            );
            let excerpt = lines[(start - 1)..end].join("\n");
            assert!(
                excerpt.contains(sym),
                "fallback span {rel}:{start}-{end} missing symbol `{sym}`:\n{excerpt}"
            );
        }

        // 2. Every ProofQuestion in `generate_formal_drill_json`
        let mut seen_ids = std::collections::HashSet::new();
        for seed in 0..128 {
            let drill = generate_formal_drill_json(seed);
            let qid = drill["symbol_name"].as_str().unwrap().to_string();
            let rel = drill["path"].as_str().unwrap();
            let start = drill["start_line"].as_u64().unwrap() as usize;
            let end = drill["end_line"].as_u64().unwrap() as usize;
            let target_sym = formal_drill_target_symbol(&qid);
            assert_ne!(
                target_sym, "fn ",
                "unmapped ProofQuestion target_symbol for {qid}"
            );
            let full = repo_root.join(rel);
            assert!(
                full.is_file(),
                "ProofQuestion {qid} cites nonexistent file {rel}"
            );
            let src = std::fs::read_to_string(&full).unwrap();
            let lines: Vec<&str> = src.lines().collect();
            assert!(
                start >= 1 && start <= end && end <= lines.len(),
                "ProofQuestion {qid} has invalid span {rel}:{start}-{end} (len={})",
                lines.len()
            );
            let excerpt = lines[(start - 1)..end].join("\n");
            assert!(
                excerpt.contains(target_sym),
                "ProofQuestion {qid} span {rel}:{start}-{end} does not contain `{target_sym}`:\n{excerpt}"
            );
            if qid == "PA28:escalation_success_preserves_deferred_or_resets_retry_attempts" {
                assert!(
                    excerpt.contains("if escalated_execution.deferred_to_caller")
                        && excerpt.contains("reset_retry_state(&escalation_key)"),
                    "PA28 excerpt must prove both deferred preservation guard and non-deferred reset:\n{excerpt}"
                );
                let lean_src =
                    std::fs::read_to_string(repo_root.join("formal/PhiArenaAndTrustBounds.lean"))
                        .unwrap();
                assert!(lean_src.contains(
                    "theorem escalation_success_preserves_deferred_or_resets_retry_attempts"
                ));
            }
            seen_ids.insert(qid);
        }
        assert!(
            !seen_ids.iter().any(|id| id.starts_with("PA62:")),
            "nonexistent PA62 episodic drill must not appear"
        );
        assert!(seen_ids.len() >= 65);
    }

    #[test]
    fn debt_boss_and_rsi_umbrella_preserve_warning_and_degraded_states_and_save_errors_latch() {
        // 1. Clean absent capture (`no_capture`) reports `observed_signals` with explicit ABSENT status,
        //    whereas unsafe/unreadable absent capture preserves `degraded`.
        let absent = json!({ "status": "unavailable", "reason": "no_capture", "agents": [] });
        let absent_boss = compute_debt_boss_state(&absent, 100, 0);
        assert_eq!(absent_boss.trust_state, "observed_signals");
        assert!(absent_boss.status_label.contains("OBSERVATION ABSENT"));

        let unsafe_absent =
            json!({ "status": "unavailable", "reason": "unsafe_path", "agents": [] });
        let unsafe_boss = compute_debt_boss_state(&unsafe_absent, 100, 0);
        assert_eq!(unsafe_boss.trust_state, "degraded");
        assert_eq!(unsafe_boss.emotion, "guard");

        // 2. Stale-only capture surfaces `warning` posture with `guard` emotion.
        let stale = json!({ "status": "unavailable", "reason": "stale_only", "agents": [] });
        let stale_boss = compute_debt_boss_state(&stale, 100, 0);
        assert_eq!(stale_boss.trust_state, "warning");
        assert_eq!(stale_boss.emotion, "guard");

        // 3. Incomplete capture overrides benign `flow` emotion to `guard` and reports `degraded`.
        let incomplete_with_flow = json!({
            "status": "incomplete",
            "reason": "capture_limit",
            "agents": [{
                "status": "available",
                "phase": "completed",
                "fox_posture": { "emotion": "flow" },
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let deg_boss = compute_debt_boss_state(&incomplete_with_flow, 100, 0);
        assert_eq!(deg_boss.trust_state, "degraded");
        assert_eq!(deg_boss.emotion, "guard");

        // 4. Available capture with `unknown_runs > 0` surfaces `warning` (not `observed_signals`).
        let warn_activity = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "fox_posture": { "emotion": "flow" },
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 1,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let warn_boss = compute_debt_boss_state(&warn_activity, 100, 0);
        assert_eq!(warn_boss.trust_state, "warning");
        assert_eq!(warn_boss.emotion, "guard");

        // 5. RSI umbrella preserves `warning` on consecutive failures / open circuit breaker
        //    and `degraded` on artifact load failures.
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join(".selfware")).unwrap();
        std::fs::write(
            ws.join(".selfware/rsi_state.json"),
            r#"{"total_iterations":4,"consecutive_failures":2,"max_iterations":10,"max_consecutive_failures":5}"#,
        )
        .unwrap();
        let warn_rsi = read_rsi_umbrella_summary(ws);
        assert_eq!(warn_rsi["trust_state"], "warning");
        assert_eq!(warn_rsi["signal_state"], "warning");

        std::fs::write(ws.join(".selfware/active_policy.json"), "{broken").unwrap();
        let deg_rsi = read_rsi_umbrella_summary(ws);
        assert_eq!(deg_rsi["trust_state"], "degraded");

        // 6. Failed `save_arena_profile` latches `arena_profile_persistence_error` and surfaces
        //    `save_error` + `persistence_degraded: true` on `load_arena_profile`, clearing on clean save.
        let phi_blocker = ws.join(".selfware/phi");
        std::fs::write(&phi_blocker, "regular file blocking phi dir").unwrap();
        assert!(save_arena_profile(ws, &PhiArenaProfile::default()).is_err());
        assert!(arena_profile_persistence_error(ws).is_some());
        let degraded_prof = load_arena_profile(ws);
        let pub_json = degraded_prof.to_public_json();
        assert_eq!(pub_json["persistence_degraded"], true);
        assert!(pub_json["save_error"].is_string());

        std::fs::remove_file(&phi_blocker).unwrap();
        let fresh = load_arena_profile(ws);
        assert!(fresh.load_error.is_none());
        save_arena_profile(ws, &fresh).unwrap();
        assert_eq!(arena_profile_persistence_error(ws), None);
        let clean_json = load_arena_profile(ws).to_public_json();
        assert_eq!(clean_json["persistence_degraded"], false);
        assert!(clean_json["save_error"].is_null());

        // 7. Available capture with `signal_state: "warning"` on a live agent OR a mixed
        //    stale + live workspace preserves `trust_state == "warning"` and withholds `"flow"`.
        let agent_signal_warning = json!({
            "status": "available",
            "signal_state": "warning",
            "reason": null,
            "agents": [{
                "status": "available",
                "signal_state": "warning",
                "phase": "partial",
                "fox_posture": { "emotion": "flow" },
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let sig_warn_boss = compute_debt_boss_state(&agent_signal_warning, 100, 0);
        assert_eq!(sig_warn_boss.trust_state, "warning");
        assert_eq!(sig_warn_boss.emotion, "skeptical");

        let mixed_stale_and_live = json!({
            "status": "available",
            "reason": null,
            "agents": [
                {
                    "status": "stale",
                    "signal_state": "degraded",
                    "phase": "running",
                    "evidence": null
                },
                {
                    "status": "available",
                    "signal_state": "observed_signals",
                    "phase": "completed",
                    "fox_posture": { "emotion": "flow" },
                    "evidence": {
                        "unreviewed_lines": 0,
                        "untested_lines": 0,
                        "outstanding": 0,
                        "failed_runs": 0,
                        "unknown_runs": 0,
                        "unknown_size_obligations": 0,
                        "unattributed_mutations": 0,
                        "possible_unrecorded_mutations": 0
                    }
                }
            ]
        });
        let mixed_boss = compute_debt_boss_state(&mixed_stale_and_live, 100, 0);
        assert_eq!(
            mixed_boss.trust_state, "warning",
            "stale sibling capture must preserve warning trust_state even when another agent is clean"
        );
        assert_ne!(mixed_boss.emotion, "flow");
    }

    #[test]
    fn update_arena_profile_locked_serializes_concurrent_drill_updates_without_lost_xp() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_path_buf();
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let mut handles = Vec::new();

        for _ in 0..16 {
            let ws_clone = ws.clone();
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                update_arena_profile_locked(&ws_clone, |prof| {
                    prof.drills_completed = prof.drills_completed.saturating_add(1);
                    prof.xp = prof.xp.saturating_add(35);
                    prof.best_streak = ((prof.best_streak + 0.25).min(3.0) * 100.0).round() / 100.0;
                    prof.refresh_badges()
                })
                .expect("serialized arena profile update must succeed");
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let final_prof = load_arena_profile(&ws);
        assert!(final_prof.load_error.is_none());
        assert_eq!(
            final_prof.drills_completed, 16,
            "all 16 concurrent drill completions must be preserved without lost updates"
        );
        assert_eq!(final_prof.xp, 16 * 35);
        assert_eq!(final_prof.level, 1 + (16 * 35) / 100);
        assert!((final_prof.best_streak - 3.0).abs() < 1e-9);
        assert!(ws.join(".selfware/phi/arena_profile.json.lock").is_file());
    }

    #[test]
    fn audit16_raw_snapshot_without_signal_state_preserves_warning_and_counts_removal_obligations()
    {
        let raw_removal_snapshot = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "fox_posture": { "emotion": "flow" },
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "removal_obligations": 2,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let boss = compute_debt_boss_state(&raw_removal_snapshot, 100, 0);
        assert_eq!(boss.raw_hp, 50);
        assert_eq!(boss.current_hp, 50);
        assert!(boss.boss_name.contains("Sentinel Ward"));
        assert!(boss.quests.iter().any(|q| q.contains("removal obligation")));
        assert_eq!(boss.trust_state, "warning");
        assert_ne!(boss.emotion, "flow");

        let raw_partial_snapshot = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "partial",
                "fox_posture": { "emotion": "flow" },
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let partial_boss = compute_debt_boss_state(&raw_partial_snapshot, 100, 0);
        assert_eq!(partial_boss.trust_state, "warning");
        assert_eq!(partial_boss.emotion, "skeptical");

        // Multi-agent fleet where `agents[0]` is a newer clean `"flow"` capture while
        // `agents[1]` carries a `"warning"` posture/emotion or `"status": "warning"` MUST
        // preserve `trust_state == "warning"` and warning emotion across the fleet.
        let mixed_clean_first_warning_second = json!({
            "status": "available",
            "reason": null,
            "agents": [
                {
                    "status": "available",
                    "signal_state": "observed_signals",
                    "phase": "completed",
                    "fox_posture": { "emotion": "flow" },
                    "evidence": {
                        "unreviewed_lines": 0,
                        "untested_lines": 0,
                        "outstanding": 0,
                        "failed_runs": 0,
                        "unknown_runs": 0,
                        "unknown_size_obligations": 0,
                        "unattributed_mutations": 0,
                        "possible_unrecorded_mutations": 0
                    }
                },
                {
                    "status": "warning",
                    "phase": "completed",
                    "fox_posture": { "emotion": "unimpressed" },
                    "evidence": {
                        "unreviewed_lines": 0,
                        "untested_lines": 0,
                        "outstanding": 0,
                        "failed_runs": 0,
                        "unknown_runs": 0,
                        "unknown_size_obligations": 0,
                        "unattributed_mutations": 0,
                        "possible_unrecorded_mutations": 0
                    }
                }
            ]
        });
        let fleet_warn_boss = compute_debt_boss_state(&mixed_clean_first_warning_second, 100, 0);
        assert_eq!(
            fleet_warn_boss.trust_state, "warning",
            "clean agents[0] must never mask a warning sibling in fleet aggregation"
        );
        assert_eq!(
            fleet_warn_boss.emotion, "unimpressed",
            "highest-severity warning emotion across fleet members must be preserved"
        );
    }

    #[test]
    fn pa36_and_w4_formal_drills_describe_input_hash_upstream_invalidation_and_cumulative_budgets()
    {
        for id in ["PA36", "W4"] {
            let seed = find_formal_drill_seed(id)
                .unwrap_or_else(|| panic!("expected formal drill seed for {id}"));
            let drill = generate_formal_drill(seed);
            let drill_json = generate_formal_drill_json(seed);
            let correct_opt = &drill.options[drill.correct_index];
            let lower = correct_opt.to_ascii_lowercase();
            assert!(
                lower.contains("input") && lower.contains("upstream") && lower.contains("cumulative"),
                "{id} drill correct answer must describe input-hash & upstream invalidation + cumulative budget preservation: {correct_opt}"
            );
            let explanation = drill_json["explanation"].as_str().unwrap();
            assert!(explanation.contains(&drill.symbol_name), "{explanation}");
            assert!(
                explanation.to_ascii_lowercase().contains("cumulative"),
                "{explanation}"
            );
        }
    }

    #[test]
    fn debt_boss_withholds_arena_clear_on_warning_or_degraded_and_drills_ground_in_workspace() {
        // 1. Non-empty `"warnings"` array with 0 counted debt obligations must keep `trust_state == "warning"`
        //    and NEVER claim `"Arena Clear (0 Observed Debt Obligations)"`.
        let warnings_array_snapshot = json!({
            "status": "available",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "warnings": ["lint check skipped"],
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "removal_obligations": 0,
                    "failed_runs": 0,
                    "unknown_runs": 0,
                    "unknown_size_obligations": 0,
                    "unattributed_mutations": 0,
                    "possible_unrecorded_mutations": 0
                }
            }]
        });
        let warn_boss = compute_debt_boss_state(&warnings_array_snapshot, 100, 0);
        assert_eq!(warn_boss.trust_state, "warning");
        assert_eq!(warn_boss.current_hp, 0);
        assert!(
            !warn_boss.boss_name.contains("Arena Clear"),
            "warning trust_state must withhold Arena Clear label: {}",
            warn_boss.boss_name
        );
        assert!(
            !warn_boss
                .quests
                .iter()
                .any(|q| q.contains("All observed debt obligations cleared")),
            "warning trust_state must withhold all-cleared quest: {:?}",
            warn_boss.quests
        );

        let degraded_zero_hp_snapshot = json!({
            "status": "available",
            "signal_state": "degraded",
            "reason": null,
            "agents": [{
                "status": "available",
                "phase": "completed",
                "evidence": {
                    "unreviewed_lines": 0,
                    "untested_lines": 0,
                    "outstanding": 0,
                    "failed_runs": 0
                }
            }]
        });
        let deg_boss = compute_debt_boss_state(&degraded_zero_hp_snapshot, 100, 0);
        assert_eq!(deg_boss.trust_state, "degraded");
        assert!(!deg_boss.boss_name.contains("Arena Clear"));

        // 2. Formal drill span resolution relative to `workspace_root` via `read_broad_discovery_utf8`:
        //    absent target file -> `grounded == false` and `"Correct"` (never `"Verified"`).
        let empty_ws = tempfile::tempdir().expect("tempdir");
        let w4_seed = find_formal_drill_seed("W4").expect("W4 seed");
        let ungrounded_json = generate_formal_drill_json_in_workspace(empty_ws.path(), w4_seed);
        assert_eq!(ungrounded_json["grounded"], false);
        let ungrounded_drill = generate_formal_drill_in_workspace(empty_ws.path(), w4_seed);
        let ungrounded_exp =
            explain_graded_drill_in_workspace(empty_ws.path(), &ungrounded_drill, true);
        assert!(
            ungrounded_exp.starts_with("Correct ") && !ungrounded_exp.starts_with("Verified "),
            "ungrounded workspace must emit Correct rather than Verified: {ungrounded_exp}"
        );

        // Present regular file inside `workspace_root` -> `grounded == true` and `"Verified"`.
        let cp_dir = empty_ws.path().join("src/orchestration/workflows");
        std::fs::create_dir_all(&cp_dir).unwrap();
        let cp_file = cp_dir.join("checkpoint.rs");
        std::fs::write(
            &cp_file,
            "// line 1\n// line 2\npub fn step_effective_resume_fingerprint() {}\n",
        )
        .unwrap();
        let grounded_json = generate_formal_drill_json_in_workspace(empty_ws.path(), w4_seed);
        assert_eq!(grounded_json["grounded"], true);
        assert_eq!(grounded_json["start_line"], 3);
        let grounded_drill = generate_formal_drill_in_workspace(empty_ws.path(), w4_seed);
        let grounded_exp =
            explain_graded_drill_in_workspace(empty_ws.path(), &grounded_drill, true);
        assert!(
            grounded_exp.starts_with("Verified "),
            "grounded workspace file must emit Verified: {grounded_exp}"
        );

        // Symlinked target file inside `workspace_root` -> rejected by `O_NOFOLLOW` -> `"Correct"`.
        #[cfg(unix)]
        {
            std::fs::remove_file(&cp_file).unwrap();
            let outside = tempfile::tempdir().expect("outside");
            let outside_cp = outside.path().join("checkpoint.rs");
            std::fs::write(
                &outside_cp,
                "pub fn step_effective_resume_fingerprint() {}\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(&outside_cp, &cp_file).unwrap();
            let sym_json = generate_formal_drill_json_in_workspace(empty_ws.path(), w4_seed);
            assert_eq!(
                sym_json["grounded"], false,
                "O_NOFOLLOW must reject symlinked formal drill target"
            );
            let sym_drill = generate_formal_drill_in_workspace(empty_ws.path(), w4_seed);
            let sym_exp = explain_graded_drill_in_workspace(empty_ws.path(), &sym_drill, true);
            assert!(sym_exp.starts_with("Correct "));
        }
    }

    #[test]
    fn process_arena_lock_serializes_contending_threads_and_drops_soundly_after_registry_eviction()
    {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let ws = tempfile::tempdir().expect("tempdir");
        let canon = std::fs::canonicalize(ws.path()).unwrap();

        // 1. Even if the global registry entry is evicted while a guard is live,
        //    `OwnedProcessArenaGuard` retains its own `Arc<ProcessArenaLock>` safely
        //    with zero `unsafe` or dangling borrows (`MD #19`).
        {
            let guard = acquire_arena_profile_lock(&canon).expect("acquire arena lock");
            if let Some(reg) = ARENA_PROFILE_PROCESS_LOCKS.get() {
                reg.lock().unwrap().remove(&canon);
            }
            drop(guard);
        }

        // 2. Multi-threaded contention serializes access strictly (active_in_cs <= 1)
        //    and releases cleanly for all 8 threads.
        let active_in_cs = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let root = canon.clone();
            let active = Arc::clone(&active_in_cs);
            let max_c = Arc::clone(&max_concurrent);
            let done = Arc::clone(&completed);
            handles.push(std::thread::spawn(move || {
                for _ in 0..6 {
                    let _guard = acquire_arena_profile_lock(&root).expect("contend lock");
                    let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_c.fetch_max(cur, Ordering::SeqCst);
                    std::thread::yield_now();
                    active.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        for h in handles {
            h.join().expect("thread join");
        }
        assert_eq!(completed.load(Ordering::SeqCst), 48);
        assert_eq!(
            max_concurrent.load(Ordering::SeqCst),
            1,
            "ArenaProfileLockGuard must enforce strict mutual exclusion across threads"
        );
    }

    #[test]
    fn graph_and_workspace_drills_require_explicit_in_bounds_verified_spans_never_fabricating_1_to_5(
    ) {
        let ws = tempfile::tempdir().expect("tempdir");
        let src_dir = ws.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let file_path = src_dir.join("demo.rs");
        std::fs::write(
            &file_path,
            "// header line 1\n// header line 2\n// header line 3\n// header line 4\n// header line 5\n// spacer line 6\npub fn verified_target_fn() -> usize {\n    42\n}\n",
        )
        .unwrap();

        // 1. Symbol node with `line_range: None` on a readable file MUST NOT fabricate `1..=5`
        //    and MUST NOT claim `grounded: true` or `"Verified"`.
        let mut no_span_node =
            crate::evolve::Node::code("crate::demo::verified_target_fn", "src/demo.rs");
        no_span_node.layer = crate::evolve::NodeLayer::Symbol;
        no_span_node.line_range = None;
        let no_span_graph = crate::evolve::Graph {
            nodes: vec![no_span_node],
            edges: Vec::new(),
        };
        let no_span_drill = generate_graph_drill_in_workspace(ws.path(), &no_span_graph, 0);
        assert_eq!(no_span_drill["grounded"], false, "{no_span_drill}");
        assert_eq!(
            no_span_drill["verification_status"],
            "FileReadableUnverified"
        );
        assert!(no_span_drill["start_line"].is_null(), "{no_span_drill}");
        assert!(no_span_drill["end_line"].is_null(), "{no_span_drill}");
        assert_eq!(no_span_drill["citation"], "src/demo.rs");
        assert!(
            no_span_drill["explanation"]
                .as_str()
                .unwrap()
                .starts_with("FileReadableUnverified:"),
            "{no_span_drill}"
        );

        // 2. Symbol node with explicit `1..=5` span where `verified_target_fn` is actually on line 7
        //    MUST be `grounded: false` and `FileReadableUnverified` (readable file != verified span).
        let wrong_span_node = crate::evolve::Node::symbol(
            "crate::demo::verified_target_fn",
            "crate::demo",
            "fn",
            "src/demo.rs",
            (1, 5),
            16,
        );
        let wrong_span_graph = crate::evolve::Graph {
            nodes: vec![wrong_span_node],
            edges: Vec::new(),
        };
        let wrong_span_drill = generate_graph_drill_in_workspace(ws.path(), &wrong_span_graph, 0);
        assert_eq!(wrong_span_drill["grounded"], false, "{wrong_span_drill}");
        assert_eq!(
            wrong_span_drill["verification_status"],
            "FileReadableUnverified"
        );
        assert!(wrong_span_drill["start_line"].is_null());
        assert!(wrong_span_drill["end_line"].is_null());

        // 3. Out-of-bounds span `(7, 50)` on a 9-line file MUST fail closed as `FileReadableUnverified`.
        let oob_node = crate::evolve::Node::symbol(
            "crate::demo::verified_target_fn",
            "crate::demo",
            "fn",
            "src/demo.rs",
            (7, 50),
            16,
        );
        let oob_graph = crate::evolve::Graph {
            nodes: vec![oob_node],
            edges: Vec::new(),
        };
        let oob_drill = generate_graph_drill_in_workspace(ws.path(), &oob_graph, 0);
        assert_eq!(oob_drill["grounded"], false, "{oob_drill}");
        assert_eq!(oob_drill["verification_status"], "FileReadableUnverified");

        // 4. Missing target file MUST report `grounded: false` and `"Unverified"`.
        let missing_node = crate::evolve::Node::symbol(
            "crate::missing::verified_target_fn",
            "crate::missing",
            "fn",
            "src/missing.rs",
            (1, 3),
            16,
        );
        let missing_graph = crate::evolve::Graph {
            nodes: vec![missing_node],
            edges: Vec::new(),
        };
        let missing_drill = generate_graph_drill_in_workspace(ws.path(), &missing_graph, 0);
        assert_eq!(missing_drill["grounded"], false);
        assert_eq!(missing_drill["verification_status"], "Unverified");
        assert!(missing_drill["explanation"]
            .as_str()
            .unwrap()
            .starts_with("Unverified:"));

        // 5. Substring mismatch (`verified_target` vs `verified_target_fn`) MUST NOT verify via token check.
        let substr_node = crate::evolve::Node::symbol(
            "crate::demo::verified_target",
            "crate::demo",
            "fn",
            "src/demo.rs",
            (7, 9),
            16,
        );
        let substr_graph = crate::evolve::Graph {
            nodes: vec![substr_node],
            edges: Vec::new(),
        };
        let substr_drill = generate_graph_drill_in_workspace(ws.path(), &substr_graph, 0);
        assert_eq!(substr_drill["grounded"], false);
        assert_eq!(
            substr_drill["verification_status"],
            "FileReadableUnverified"
        );

        // 6. Explicit in-bounds span `(7, 9)` containing the exact identifier `verified_target_fn`
        //    sets `grounded: true`, preserves `(7, 9)`, and renders `"Verified:"`.
        let ok_node = crate::evolve::Node::symbol(
            "crate::demo::verified_target_fn",
            "crate::demo",
            "fn",
            "src/demo.rs",
            (7, 9),
            16,
        );
        let ok_graph = crate::evolve::Graph {
            nodes: vec![ok_node],
            edges: Vec::new(),
        };
        let ok_drill = generate_graph_drill_in_workspace(ws.path(), &ok_graph, 0);
        assert_eq!(ok_drill["grounded"], true, "{ok_drill}");
        assert_eq!(ok_drill["verification_status"], "Verified");
        assert_eq!(ok_drill["start_line"], 7);
        assert_eq!(ok_drill["end_line"], 9);
        assert_eq!(ok_drill["citation"], "src/demo.rs:7-9");
        assert!(ok_drill["explanation"]
            .as_str()
            .unwrap()
            .starts_with("Verified:"));

        // 7. `BossBattleDrill` citation verification & `explain_graded_drill_in_workspace`
        //    distinguish `Verified`, `FileReadableUnverified`, and `Unverified`.
        let unspanned_boss_drill = BossBattleDrill {
            question: "Where is verified_target_fn?".to_string(),
            symbol_name: "verified_target_fn".to_string(),
            citation: "src/demo.rs".to_string(),
            code_snippet: "pub fn verified_target_fn() -> usize {".to_string(),
            options: [
                "src/demo.rs".to_string(),
                "src/a.rs".to_string(),
                "src/b.rs".to_string(),
            ],
            correct_index: 0,
        };
        assert_eq!(
            drill_grounding_status_in_workspace(ws.path(), &unspanned_boss_drill),
            DrillGroundingStatus::FileReadableUnverified
        );
        assert!(!is_drill_citation_grounded_in_workspace(
            ws.path(),
            &unspanned_boss_drill
        ));
        let unspanned_exp =
            explain_graded_drill_in_workspace(ws.path(), &unspanned_boss_drill, true);
        assert!(
            unspanned_exp.contains("FileReadableUnverified")
                && !unspanned_exp.starts_with("Verified "),
            "{unspanned_exp}"
        );

        let wrong_line_boss_drill = BossBattleDrill {
            citation: "src/demo.rs:1-5".to_string(),
            ..unspanned_boss_drill.clone()
        };
        assert_eq!(
            drill_grounding_status_in_workspace(ws.path(), &wrong_line_boss_drill),
            DrillGroundingStatus::FileReadableUnverified
        );

        let missing_file_boss_drill = BossBattleDrill {
            citation: "src/absent.rs:1".to_string(),
            ..unspanned_boss_drill.clone()
        };
        assert_eq!(
            drill_grounding_status_in_workspace(ws.path(), &missing_file_boss_drill),
            DrillGroundingStatus::Unverified
        );
        let missing_exp =
            explain_graded_drill_in_workspace(ws.path(), &missing_file_boss_drill, true);
        assert!(
            missing_exp.contains("Unverified") && !missing_exp.starts_with("Verified "),
            "{missing_exp}"
        );

        let verified_boss_drill = BossBattleDrill {
            citation: "src/demo.rs:7".to_string(),
            ..unspanned_boss_drill
        };
        assert_eq!(
            drill_grounding_status_in_workspace(ws.path(), &verified_boss_drill),
            DrillGroundingStatus::Verified
        );
        assert!(is_drill_citation_grounded_in_workspace(
            ws.path(),
            &verified_boss_drill
        ));
        let verified_exp = explain_graded_drill_in_workspace(ws.path(), &verified_boss_drill, true);
        assert!(verified_exp.starts_with("Verified "), "{verified_exp}");
    }
}
