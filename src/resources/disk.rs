//! Disk resource management

use crate::config::DiskConfig;
use crate::errors::ResourceError;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::fs;
use tracing::{debug, info, warn};

/// Create a state directory at the point of first write.
///
/// `DiskManager::new` deliberately does NOT create its checkpoints/logs/models
/// directories up front: every CLI command (even read-only ones like
/// `selfware config show` or `selfware unpack --scan`) constructs a
/// `DiskManager` via the resource monitor, and eager creation polluted the
/// user's working directory with empty `checkpoints/`, `logs/`, `models/`
/// dirs. Creation happens here instead, only when something actually writes.
#[cfg_attr(not(test), allow(dead_code))]
async fn ensure_dir(path: &Path) -> Result<(), ResourceError> {
    crate::session::checkpoint::ensure_private_checkpoint_dir(path).map_err(|e| {
        ResourceError::DiskExhausted(format!(
            "Failed to create directory {}: {}",
            path.display(),
            e
        ))
    })
}

/// Disk manager for storage management
pub struct DiskManager {
    config: DiskConfig,
    checkpoints_path: PathBuf,
    logs_path: PathBuf,
    models_path: PathBuf,
    /// Cache for models directory size: (calculated_at, size_in_bytes)
    // Monotonic `Instant`, not `SystemTime`: a wall-clock step backwards
    // made `elapsed()` fail and silently invalidated a fresh cache entry.
    models_size_cache: std::sync::Mutex<Option<(std::time::Instant, u64)>>,
}

/// Disk usage statistics
#[derive(Debug, Clone, Default)]
pub struct DiskUsage {
    pub used: u64,
    pub total: u64,
    pub available: u64,
    pub percent: f32,
}

impl DiskUsage {
    /// True only when a non-zero filesystem capacity was measured.
    pub fn is_measured(&self) -> bool {
        self.total > 0
    }
}

/// Storage estimate for planning
#[derive(Debug, Clone)]
pub struct StorageEstimate {
    pub checkpoints: u64,
    pub logs: u64,
    pub models: u64,
    pub buffer: u64,
}

impl StorageEstimate {
    /// Total estimated storage needed
    pub fn total(&self) -> u64 {
        self.checkpoints + self.logs + self.models + self.buffer
    }
}

impl DiskManager {
    /// Create a new disk manager.
    ///
    /// Resolves the state-directory paths (env overrides or
    /// `~/.selfware/{checkpoints,logs,models}` defaults) but does NOT create
    /// them: directories are created lazily at the point of first write (see
    /// `ensure_dir`), so read-only commands never pollute the working
    /// directory and maintenance never mutates project `./logs` or
    /// `./checkpoints` directories in CWD.
    pub async fn new(config: &DiskConfig) -> Result<Self, ResourceError> {
        let base = dirs::home_dir()
            .map(|h| h.join(".selfware"))
            .unwrap_or_else(|| PathBuf::from(".selfware"));

        let checkpoints_path = std::env::var("SELFWARE_CHECKPOINT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| base.join("checkpoints"));

        let logs_path = std::env::var("SELFWARE_LOG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| base.join("logs"));

        let models_path = std::env::var("SELFWARE_MODEL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| base.join("models"));

        info!(
            checkpoints = %checkpoints_path.display(),
            logs = %logs_path.display(),
            models = %models_path.display(),
            "Disk manager initialized"
        );

        Ok(Self::with_paths(
            config,
            checkpoints_path,
            logs_path,
            models_path,
        ))
    }

    /// Construct a manager over explicit state-directory paths.
    ///
    /// The directories are not created here; see [`ensure_dir`].
    fn with_paths(
        config: &DiskConfig,
        checkpoints_path: PathBuf,
        logs_path: PathBuf,
        models_path: PathBuf,
    ) -> Self {
        Self {
            config: config.clone(),
            checkpoints_path,
            logs_path,
            models_path,
            models_size_cache: std::sync::Mutex::new(None),
        }
    }

    /// Get disk usage
    pub async fn get_usage(&self) -> Result<DiskUsage, ResourceError> {
        use sysinfo::Disks;

        let disks = Disks::new_with_refreshed_list();

        // Find the disk containing checkpoints
        for disk in disks.list() {
            if crate::boot::model::path_matches_disk_mount(
                &self.checkpoints_path,
                disk.mount_point(),
            ) {
                let total = disk.total_space();
                if total == 0 {
                    continue;
                }
                let available = disk.available_space();
                let used = total.saturating_sub(available);

                return Ok(DiskUsage {
                    used,
                    total,
                    available,
                    percent: used as f32 / total as f32,
                });
            }
        }

        // Fallback: use current directory
        let current = std::env::current_dir().map_err(|e| {
            ResourceError::DiskExhausted(format!("Failed to get current directory: {}", e))
        })?;

        for disk in disks.list() {
            if crate::boot::model::path_matches_disk_mount(&current, disk.mount_point()) {
                let total = disk.total_space();
                if total == 0 {
                    continue;
                }
                let available = disk.available_space();
                let used = total.saturating_sub(available);

                return Ok(DiskUsage {
                    used,
                    total,
                    available,
                    percent: used as f32 / total as f32,
                });
            }
        }

        Err(ResourceError::DiskExhausted(
            "Could not determine disk usage".to_string(),
        ))
    }

    /// Perform maintenance tasks. Called hourly from the resource monitor
    /// loop (`ResourceManager::monitor_loop`) and by the disk tests.
    pub(super) async fn perform_maintenance(&self) -> Result<(), ResourceError> {
        debug!("Starting disk maintenance");

        // Check disk usage
        let usage = self.get_usage().await?;

        if usage.percent > self.config.max_usage_percent {
            warn!(percent = usage.percent, "Disk usage high, cleaning up");
            self.cleanup_old_files().await?;
        }

        // Compress old checkpoints
        self.compress_old_checkpoints().await?;

        // Clean up orphaned files
        self.cleanup_orphaned_files().await?;

        debug!("Disk maintenance completed");
        Ok(())
    }

    /// Clean up old files
    async fn cleanup_old_files(&self) -> Result<u64, ResourceError> {
        let mut deleted = 0u64;

        // Clean old logs
        if let Ok(mut entries) = fs::read_dir(&self.logs_path).await {
            let cutoff = std::time::SystemTime::now() - Duration::from_secs(7 * 24 * 3600);

            while let Ok(Some(entry)) = entries.next_entry().await {
                let Ok(file_type) = entry.file_type().await else {
                    continue;
                };
                if !file_type.is_file() || file_type.is_symlink() {
                    continue;
                }
                if let Ok(metadata) = entry.metadata().await {
                    if let Ok(modified) = metadata.modified() {
                        if modified < cutoff {
                            if let Err(e) = fs::remove_file(entry.path()).await {
                                debug!(path = %entry.path().display(), error = %e, "Failed to delete old log");
                            } else {
                                deleted += 1;
                            }
                        }
                    }
                }
            }
        }

        // Prune checkpoints exceeding the 500-checkpoint retention cap (counting
        // both `.json` and `.chk.zst` archives) when disk usage is high (`A-P2-3`).
        if self.checkpoints_path.exists() {
            crate::session::checkpoint::CheckpointManager::prune_dir_with_cap(
                &self.checkpoints_path,
                500,
            );
        }

        info!(deleted_files = deleted, "Old files cleaned up");
        Ok(deleted)
    }

    /// Compress old checkpoints
    async fn compress_old_checkpoints(&self) -> Result<u64, ResourceError> {
        let mut compressed = 0u64;

        let compress_after =
            Duration::from_secs(self.config.compress_after_days as u64 * 24 * 3600);
        let cutoff = std::time::SystemTime::now()
            .checked_sub(compress_after)
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);

        if let Ok(mut entries) = fs::read_dir(&self.checkpoints_path).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let Ok(file_type) = entry.file_type().await else {
                    continue;
                };
                if !file_type.is_file() || file_type.is_symlink() {
                    continue;
                }
                let path = entry.path();

                // Only compress primary checkpoint JSON files (never .hmac_key,
                // .bak, .jsonl delta logs, .lock, .tmp, or already compressed .zst).
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext != "json" {
                    continue;
                }
                if path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| stem.ends_with(".bak") || stem.ends_with(".tmp"))
                {
                    continue;
                }

                if let Ok(metadata) = entry.metadata().await {
                    if let Ok(modified) = metadata.modified() {
                        if modified < cutoff {
                            // Compress the file while holding the task's advisory lock and
                            // verifying file identity + absence of active delta modifications (`SM-8`).
                            if let Err(e) =
                                self.compress_file_guarded(&path, Some(cutoff), None::<fn()>)
                            {
                                debug!(path = %path.display(), error = %e, "Skipped or failed compressing checkpoint");
                            } else {
                                compressed += 1;
                            }
                        }
                    }
                }
            }
        }

        // Enforce the 500-checkpoint retention cap across `.json` AND `.chk.zst`
        // archives after compression so compressed archives never grow unbounded (`A-P2-3`).
        if self.checkpoints_path.exists() {
            crate::session::checkpoint::CheckpointManager::prune_dir_with_cap(
                &self.checkpoints_path,
                500,
            );
        }

        info!(compressed_files = compressed, "Old checkpoints compressed");
        Ok(compressed)
    }

    /// Compress a single checkpoint `.json` file to `.chk.zst` while holding the
    /// task's non-blocking advisory [`crate::session::checkpoint::FileLock`] and
    /// verifying `(dev, ino, len, mtime)` immediately before `O_NOFOLLOW` unlink (`SM-8`).
    #[cfg_attr(not(test), allow(dead_code))]
    async fn compress_file(&self, path: &Path) -> Result<(), ResourceError> {
        self.compress_file_guarded(path, None, None::<fn()>)
    }

    fn compress_file_guarded<F>(
        &self,
        path: &Path,
        cutoff: Option<std::time::SystemTime>,
        before_unlink_hook: Option<F>,
    ) -> Result<(), ResourceError>
    where
        F: FnOnce(),
    {
        use std::io::Read;

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct CheckpointFileStamp {
            #[cfg(unix)]
            dev_ino: (u64, u64),
            len: u64,
            modified: Option<std::time::SystemTime>,
        }

        impl CheckpointFileStamp {
            fn from_metadata(meta: &std::fs::Metadata) -> Self {
                #[cfg(unix)]
                let dev_ino = {
                    use std::os::unix::fs::MetadataExt;
                    (meta.dev(), meta.ino())
                };
                Self {
                    #[cfg(unix)]
                    dev_ino,
                    len: meta.len(),
                    modified: meta.modified().ok(),
                }
            }
        }

        // Pre-validate regular non-symlink target BEFORE touching `<path>.lock`
        // so symlinked inputs fail closed without creating a lock file beside them.
        drop(
            crate::session::checkpoint::open_regular_checkpoint_file(path, "checkpoint file")
                .map_err(|e| ResourceError::DiskExhausted(format!("Failed to read file: {}", e)))?,
        );

        // Acquire the task's non-blocking exclusive advisory lock (`<task>.json.lock`)
        // synchronously (zero `.await` points while `FileLock` is alive!) so an active
        // writer's checkpoint is never compressed or unlinked concurrently (`SM-8`).
        let lock = crate::session::checkpoint::FileLock::try_acquire(path).map_err(|e| {
            ResourceError::DiskExhausted(format!(
                "Skipping checkpoint compression while task advisory lock is busy for {}: {}",
                path.display(),
                e
            ))
        })?;
        if !lock.is_held() {
            return Err(ResourceError::DiskExhausted(format!(
                "Skipping checkpoint compression while task advisory lock is reentrantly held on current thread for {}",
                path.display()
            )));
        }

        let file =
            crate::session::checkpoint::open_regular_checkpoint_file(path, "checkpoint file")
                .map_err(|e| ResourceError::DiskExhausted(format!("Failed to read file: {}", e)))?;
        let before_meta = file.metadata().map_err(|e| {
            ResourceError::DiskExhausted(format!("Failed to stat opened file: {}", e))
        })?;
        let before_stamp = CheckpointFileStamp::from_metadata(&before_meta);

        // Re-verify modification cutoff under the advisory lock, and also skip if
        // sibling `<stem>.delta.jsonl` / `<stem>.delta.jsonl.bak` has newer activity.
        if let Some(cutoff_time) = cutoff {
            if before_stamp.modified.is_none_or(|m| m >= cutoff_time) {
                return Err(ResourceError::DiskExhausted(format!(
                    "Skipping checkpoint compression for {}: modified since scan cutoff",
                    path.display()
                )));
            }
            if let (Some(parent), Some(stem)) =
                (path.parent(), path.file_stem().and_then(|s| s.to_str()))
            {
                for suffix in ["delta.jsonl", "delta.jsonl.bak"] {
                    let sibling = parent.join(format!("{stem}.{suffix}"));
                    if let Ok(sib_meta) = std::fs::symlink_metadata(&sibling) {
                        if sib_meta.modified().ok().is_none_or(|m| m >= cutoff_time) {
                            return Err(ResourceError::DiskExhausted(format!(
                                "Skipping checkpoint compression for {}: active delta sibling {}",
                                path.display(),
                                sibling.display()
                            )));
                        }
                    }
                }
            }
        }

        let mut data = Vec::with_capacity(before_meta.len() as usize);
        file.take(crate::session::checkpoint::MAX_CHECKPOINT_FILE_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|e| ResourceError::DiskExhausted(format!("Failed to read file: {}", e)))?;
        if data.len() as u64 > crate::session::checkpoint::MAX_CHECKPOINT_FILE_BYTES {
            return Err(ResourceError::DiskExhausted(format!(
                "Refusing to compress oversized checkpoint file (exceeded {} byte limit): {}",
                crate::session::checkpoint::MAX_CHECKPOINT_FILE_BYTES,
                path.display()
            )));
        }

        let compressed = zstd::encode_all(&data[..], 6)
            .map_err(|e| ResourceError::DiskExhausted(format!("Failed to compress: {}", e)))?;

        let mut new_path = path.to_path_buf();
        new_path.set_extension("chk.zst");

        // Lazy state-dir creation: the target directory is created at the
        // point of first write, never at startup.
        if let Some(parent) = new_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            crate::session::checkpoint::ensure_private_checkpoint_dir(parent).map_err(|e| {
                ResourceError::DiskExhausted(format!(
                    "Failed to create directory {}: {}",
                    parent.display(),
                    e
                ))
            })?;
        }

        crate::session::checkpoint::write_bytes_atomically(&new_path, &compressed, 0o600).map_err(
            |e| ResourceError::DiskExhausted(format!("Failed to write compressed file: {}", e)),
        )?;

        if let Some(hook) = before_unlink_hook {
            hook();
        }

        // Immediately re-verify `(dev, ino, len, mtime)` via `O_NOFOLLOW` BEFORE
        // unlinking `path` under `O_NOFOLLOW` (`unlinkat`), aborting and cleaning up
        // `new_path` if an uncooperative writer modified or replaced `path` (`SM-8`).
        let verify_res = (|| -> Result<(), String> {
            let reopened =
                crate::session::checkpoint::open_regular_checkpoint_file(path, "checkpoint file")
                    .map_err(|e| e.to_string())?;
            let after_meta = reopened.metadata().map_err(|e| e.to_string())?;
            let after_stamp = CheckpointFileStamp::from_metadata(&after_meta);
            if after_stamp != before_stamp {
                return Err(format!(
                    "checkpoint {} changed during compression ({:?} -> {:?})",
                    path.display(),
                    before_stamp,
                    after_stamp
                ));
            }
            Ok(())
        })();

        if let Err(reason) = verify_res {
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&new_path);
            return Err(ResourceError::DiskExhausted(format!(
                "Aborted checkpoint unlink to preserve concurrent writer update ({reason})"
            )));
        }

        crate::session::checkpoint::unlink_regular_file_nofollow(path).map_err(|e| {
            let _ = crate::session::checkpoint::unlink_regular_file_nofollow(&new_path);
            ResourceError::DiskExhausted(format!("Failed to remove original file: {}", e))
        })?;

        drop(lock);
        Ok(())
    }

    /// Clean up superseded `.chk.zst` archives (where a newer regular `.json`
    /// primary already exists for the same task stem) and enforce the retention
    /// cap across `.json` and `.chk.zst` checkpoints (`A-P2-3`).
    async fn cleanup_orphaned_files(&self) -> Result<u64, ResourceError> {
        if !self.checkpoints_path.exists() {
            return Ok(0);
        }
        let mut removed = 0u64;
        if let Ok(entries) = std::fs::read_dir(&self.checkpoints_path) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_file() || ft.is_symlink() {
                    continue;
                }
                let zst_path = entry.path();
                let Some(name) = zst_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some(stem) = name.strip_suffix(".chk.zst").filter(|s| !s.is_empty()) else {
                    continue;
                };
                let primary_json = self.checkpoints_path.join(format!("{stem}.json"));
                let Ok(json_meta) = std::fs::symlink_metadata(&primary_json) else {
                    continue;
                };
                if !json_meta.file_type().is_file() || json_meta.len() == 0 {
                    continue;
                }
                let Ok(zst_meta) = entry.metadata() else {
                    continue;
                };
                let json_newer = match (json_meta.modified(), zst_meta.modified()) {
                    (Ok(jm), Ok(zm)) => jm >= zm,
                    _ => false,
                };
                if !json_newer {
                    continue;
                }
                let Ok(lock) = crate::session::checkpoint::FileLock::try_acquire(&primary_json)
                else {
                    continue;
                };
                if !lock.is_held() {
                    continue;
                }
                if crate::session::checkpoint::unlink_regular_file_nofollow(&zst_path).is_ok() {
                    removed += 1;
                }
                drop(lock);
            }
        }
        crate::session::checkpoint::CheckpointManager::prune_dir_with_cap(
            &self.checkpoints_path,
            500,
        );
        Ok(removed)
    }

    /// Measure total on-disk checkpoint storage bytes across `.json` primaries,
    /// `.chk.zst` compressed archives, backups, delta logs, and task subdirs (`A-P2-3`).
    pub fn get_checkpoints_size(&self) -> u64 {
        if !self.checkpoints_path.exists() {
            return 0;
        }
        self.calculate_dir_size(&self.checkpoints_path, 0)
    }

    /// Count distinct retained checkpoints in `checkpoints_path`, including both
    /// `.json` primaries and `.chk.zst` compressed archives (plus orphan `.json.bak`) (`A-P2-3`).
    pub fn count_retained_checkpoints(&self) -> usize {
        let Ok(entries) = std::fs::read_dir(&self.checkpoints_path) else {
            return 0;
        };
        let mut stems = std::collections::HashSet::new();
        for entry in entries.flatten() {
            if !entry
                .file_type()
                .map(|t| t.is_file() && !t.is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.starts_with('.') || name.ends_with(".lock") {
                continue;
            }
            if let Some(stem) = name
                .strip_suffix(".json.bak")
                .or_else(|| name.strip_suffix(".chk.zst"))
                .or_else(|| name.strip_suffix(".json"))
            {
                if !stem.is_empty() && !stem.ends_with(".tmp") && !stem.ends_with(".bak") {
                    stems.insert(stem.to_string());
                }
            }
        }
        stems.len()
    }

    /// Estimate storage needs for a run
    pub fn estimate_storage_needs(&self, days: u32) -> StorageEstimate {
        let daily_checkpoint_size = 500 * 1024 * 1024u64; // 500MB/day
        let daily_log_size = 100 * 1024 * 1024u64; // 100MB/day

        StorageEstimate {
            checkpoints: daily_checkpoint_size * days as u64,
            logs: daily_log_size * days as u64,
            models: self.get_models_size(),
            buffer: daily_checkpoint_size * 2, // 2-day buffer
        }
    }

    /// Get total size of models directory.
    ///
    /// Recursively calculates the total file size under the models directory.
    /// Results are cached for a short TTL to avoid repeated expensive traversals.
    ///
    /// # Behavior
    ///
    /// - If the models directory exists, its size is calculated by walking the
    ///   directory tree and summing regular file sizes.
    /// - Symlinks are **skipped** to avoid counting mount points twice or
    ///   entering cycles.
    /// - If the directory does not exist or cannot be read, a fallback estimate
    ///   of 10 GB is returned so that storage planning is not blocked.
    /// - Results are cached for 60 seconds to amortize the cost of repeated
    ///   calls during a single estimation pass.
    ///
    /// # Returns
    ///
    /// Total size in bytes of all regular files under the models directory,
    /// or a 10 GB fallback (`10_000_000_000`) when the directory is absent.
    fn get_models_size(&self) -> u64 {
        const CACHE_TTL: Duration = Duration::from_secs(60);
        const FALLBACK_SIZE: u64 = 10_000_000_000;

        // Return cached value if still fresh
        if let Ok(cache) = self.models_size_cache.lock() {
            if let Some((cached_at, cached_size)) = *cache {
                if cached_at.elapsed() < CACHE_TTL {
                    debug!(size = cached_size, "Returning cached models directory size");
                    return cached_size;
                }
            }
        }

        // Calculate actual directory size
        let size = self.calculate_dir_size(&self.models_path, 0);

        let size = if size == 0 && !self.models_path.exists() {
            warn!(
                path = %self.models_path.display(),
                "Models directory does not exist, returning 10GB fallback estimate"
            );
            FALLBACK_SIZE
        } else {
            debug!(
                size,
                path = %self.models_path.display(),
                "Calculated models directory size"
            );
            size
        };

        // Update cache
        if let Ok(mut cache) = self.models_size_cache.lock() {
            *cache = Some((std::time::Instant::now(), size));
        }

        size
    }

    /// Recursively calculate the total size of all regular files under `path`.
    ///
    /// Symlinks are skipped to avoid cycles and double-counting across mount
    /// points.  Errors on individual entries are silently skipped so that a
    /// single unreadable file does not abort the entire traversal.
    fn calculate_dir_size(&self, path: &PathBuf, depth: usize) -> u64 {
        const MAX_MODELS_DIR_DEPTH: usize = 32;
        if depth > MAX_MODELS_DIR_DEPTH {
            return 0;
        }
        let mut total = 0u64;

        let entries = match std::fs::read_dir(path) {
            Ok(e) => e,
            Err(_) => return 0,
        };

        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };

            // Skip symlinks to avoid cycles and double-counting mount points
            if file_type.is_symlink() {
                continue;
            }

            if file_type.is_file() {
                if let Ok(metadata) = entry.metadata() {
                    total += metadata.len();
                }
            } else if file_type.is_dir() {
                total += self.calculate_dir_size(&entry.path(), depth + 1);
            }
        }

        total
    }

    /// Get available space
    pub async fn available_space(&self) -> Result<u64, ResourceError> {
        let usage = self.get_usage().await?;
        Ok(usage.available)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/resource/disk/disk_test.rs"]
mod tests;

#[cfg(test)]
mod sm8_disk_reclaimer_tests {
    use super::*;

    #[tokio::test]
    async fn sm8_compress_file_respects_advisory_lock_and_aborts_unlink_when_primary_changes() {
        let root = tempfile::tempdir().unwrap();
        let checkpoints = root.path().join("checkpoints");
        std::fs::create_dir_all(&checkpoints).unwrap();
        let config = DiskConfig::default();
        let dm = DiskManager::with_paths(
            &config,
            checkpoints.clone(),
            root.path().join("logs"),
            root.path().join("models"),
        );

        // 1. Active writer holds `<task>.json.lock` on another thread -> reclaimer skips without
        //    creating `.chk.zst` or unlinking the active writer's primary `.json`.
        let locked_primary = checkpoints.join("active_writer.json");
        std::fs::write(&locked_primary, br#"{"version":1,"status":"in_progress"}"#).unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let lock_path_clone = locked_primary.clone();
        let holder = std::thread::spawn(move || {
            let _guard = crate::session::checkpoint::FileLock::acquire(&lock_path_clone).unwrap();
            ready_tx.send(()).unwrap();
            done_rx.recv().unwrap();
        });
        ready_rx.recv().unwrap();

        let locked_err = dm
            .compress_file(&locked_primary)
            .await
            .expect_err("reclaimer must skip checkpoint locked by an active writer");
        assert!(locked_err.to_string().contains("advisory lock"));
        assert!(
            locked_primary.exists(),
            "locked primary must never be unlinked"
        );
        assert!(
            !checkpoints.join("active_writer.chk.zst").exists(),
            "locked primary must not produce stale .chk.zst"
        );
        done_tx.send(()).unwrap();
        holder.join().unwrap();

        // 2. If an uncooperative writer replaces or modifies `path` (changing `(dev, ino, len, mtime)`)
        //    between read/compress and unlink, reclaimer aborts unlink, removes stale `.chk.zst`,
        //    and preserves the newer primary `.json` intact!
        let raced_primary = checkpoints.join("raced_writer.json");
        std::fs::write(&raced_primary, br#"{"version":1}"#).unwrap();
        let raced_clone = raced_primary.clone();
        let newer_payload = br#"{"version":2,"newer_primary":true}"#;
        let race_err = dm
            .compress_file_guarded(
                &raced_primary,
                None,
                Some(move || {
                    crate::session::checkpoint::write_bytes_atomically(
                        &raced_clone,
                        newer_payload,
                        0o600,
                    )
                    .unwrap();
                }),
            )
            .expect_err("changed primary stamp before unlink must abort unlink");
        assert!(race_err.to_string().contains("changed during compression"));
        assert!(
            raced_primary.exists(),
            "newer primary must survive mid-compression update"
        );
        assert_eq!(
            std::fs::read(&raced_primary).unwrap(),
            newer_payload,
            "newer primary bytes must remain completely intact"
        );
        assert!(
            !checkpoints.join("raced_writer.chk.zst").exists(),
            "stale .chk.zst must be cleaned up when primary changed"
        );
    }

    #[tokio::test]
    async fn a_p2_3_disk_sweep_accounts_for_chk_zst_and_cleans_superseded_archives() {
        let root = tempfile::tempdir().unwrap();
        let checkpoints = root.path().join("checkpoints");
        std::fs::create_dir_all(&checkpoints).unwrap();
        let config = DiskConfig::default();
        let dm = DiskManager::with_paths(
            &config,
            checkpoints.clone(),
            root.path().join("logs"),
            root.path().join("models"),
        );

        let archived_only = checkpoints.join("cold_task.chk.zst");
        let zst_bytes = zstd::encode_all(&b"{\"task_id\":\"cold_task\"}"[..], 1).unwrap();
        std::fs::write(&archived_only, &zst_bytes).unwrap();

        let stale_zst = checkpoints.join("active_task.chk.zst");
        std::fs::write(&stale_zst, &zst_bytes).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let newer_json = checkpoints.join("active_task.json");
        std::fs::write(&newer_json, br#"{"task_id":"active_task","version":2}"#).unwrap();

        assert_eq!(dm.count_retained_checkpoints(), 2);
        assert!(dm.get_checkpoints_size() >= (zst_bytes.len() as u64) * 2);

        let cleaned = dm.cleanup_orphaned_files().await.unwrap();
        assert_eq!(cleaned, 1, "superseded .chk.zst must be removed");
        assert!(
            !stale_zst.exists() && newer_json.exists(),
            "stale .chk.zst must be unlinked while newer .json remains intact"
        );
        assert!(
            archived_only.exists(),
            "standalone .chk.zst archive within retention cap must be preserved"
        );
        assert_eq!(dm.count_retained_checkpoints(), 2);
    }
}
