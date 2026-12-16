//! Edit History & Time Machine
//!
//! Tracks all edits with checkpoints, enabling undo/redo
//! and timeline visualization for the agent's file operations.

// The undo/redo + timeline API is intentionally built ahead of its wiring
// (checkpoints are recorded; branch/redo/timeline views have no caller yet),
// so dead_code is allowed module-wide. Unused imports/variables are NOT
// blanket-allowed — fix those properly.
#![allow(dead_code)]

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Unique identifier for a checkpoint
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EditCheckpointId(pub u64);

impl EditCheckpointId {
    /// Create a new checkpoint ID
    pub fn new(id: u64) -> Self {
        Self(id)
    }
}

/// A snapshot of file content at a point in time
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSnapshot {
    /// Path to the file
    pub path: PathBuf,
    /// Content at this point
    pub content: String,
    /// File size in bytes
    pub size: usize,
    /// Content hash for comparison
    pub hash: String,
    /// Recorded Unix file mode (`mode & 0o777`) when captured from disk
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unix_mode: Option<u32>,
}

impl FileSnapshot {
    /// Create a new file snapshot (recording existing regular-file Unix permissions if present)
    pub fn new(path: PathBuf, content: String) -> Self {
        let size = content.len();
        let hash = compute_hash(&content);
        let unix_mode = read_regular_file_unix_mode(&path);
        Self {
            path,
            content,
            size,
            hash,
            unix_mode,
        }
    }

    /// Explicitly set the recorded Unix permission mode (`mode & 0o777`).
    pub fn with_unix_mode(mut self, mode: u32) -> Self {
        self.unix_mode = Some(mode & 0o777);
        self
    }

    /// Check if content changed from another snapshot
    pub fn changed_from(&self, other: &FileSnapshot) -> bool {
        self.hash != other.hash
    }
}

fn read_regular_file_unix_mode(path: &std::path::Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() {
            return None;
        }
        Some(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Action that caused an edit checkpoint
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EditAction {
    /// File was created
    FileCreate { path: PathBuf },
    /// File was edited
    FileEdit { path: PathBuf, tool: String },
    /// File was deleted
    FileDelete { path: PathBuf },
    /// Multiple files changed
    MultiFileEdit { paths: Vec<PathBuf>, tool: String },
    /// Git commit made
    GitCommit { hash: String, message: String },
    /// User manually created checkpoint
    Manual { description: String },
    /// Session started
    SessionStart,
    /// Session ended
    SessionEnd,
}

impl EditAction {
    /// Get a short description of the action
    pub fn description(&self) -> String {
        match self {
            EditAction::FileCreate { path } => {
                format!("Created {}", path.display())
            }
            EditAction::FileEdit { path, tool } => {
                format!("{} edited {}", tool, path.display())
            }
            EditAction::FileDelete { path } => {
                format!("Deleted {}", path.display())
            }
            EditAction::MultiFileEdit { paths, tool } => {
                format!("{} edited {} files", tool, paths.len())
            }
            EditAction::GitCommit { hash, message } => {
                format!(
                    "Commit {}: {}",
                    &hash[..7.min(hash.len())],
                    truncate(message, 30)
                )
            }
            EditAction::Manual { description } => {
                format!("Manual: {}", truncate(description, 40))
            }
            EditAction::SessionStart => "Session started".to_string(),
            EditAction::SessionEnd => "Session ended".to_string(),
        }
    }

    /// Get the icon for this action
    pub fn icon(&self) -> &'static str {
        match self {
            EditAction::FileCreate { .. } => "📄",
            EditAction::FileEdit { .. } => "✏️",
            EditAction::FileDelete { .. } => "🗑️",
            EditAction::MultiFileEdit { .. } => "📝",
            EditAction::GitCommit { .. } => "🔀",
            EditAction::Manual { .. } => "📌",
            EditAction::SessionStart => "🚀",
            EditAction::SessionEnd => "🏁",
        }
    }
}

/// An edit checkpoint in the history
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditCheckpoint {
    /// Unique identifier
    pub id: EditCheckpointId,
    /// When this checkpoint was created
    pub timestamp: DateTime<Utc>,
    /// What action caused this checkpoint
    pub action: EditAction,
    /// File snapshots at this point
    pub files: HashMap<PathBuf, FileSnapshot>,
    /// Optional git commit hash
    pub git_hash: Option<String>,
    /// Optional parent checkpoint
    pub parent: Option<EditCheckpointId>,
    /// Optional branch name (for what-if scenarios)
    pub branch: Option<String>,
    /// User-provided label
    pub label: Option<String>,
}

impl EditCheckpoint {
    /// Create a new checkpoint
    pub fn new(id: EditCheckpointId, action: EditAction) -> Self {
        Self {
            id,
            timestamp: Utc::now(),
            action,
            files: HashMap::new(),
            git_hash: None,
            parent: None,
            branch: None,
            label: None,
        }
    }

    /// Add a file snapshot
    pub fn add_file(&mut self, snapshot: FileSnapshot) {
        self.files.insert(snapshot.path.clone(), snapshot);
    }

    /// Set git hash
    pub fn with_git_hash(mut self, hash: String) -> Self {
        self.git_hash = Some(hash);
        self
    }

    /// Set parent checkpoint
    pub fn with_parent(mut self, parent: EditCheckpointId) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Set branch name
    pub fn with_branch(mut self, branch: String) -> Self {
        self.branch = Some(branch);
        self
    }

    /// Set label
    pub fn with_label(mut self, label: String) -> Self {
        self.label = Some(label);
        self
    }

    /// Get formatted timestamp, in the user's LOCAL time zone (the stored
    /// value is UTC; /timeline printed 19:07 while the TUI clock and the
    /// wall clock said 15:07 — 0.9.1 field finding).
    pub fn formatted_time(&self) -> String {
        self.timestamp
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string()
    }

    /// Get relative time (e.g., "2 minutes ago")
    pub fn relative_time(&self) -> String {
        let now = Utc::now();
        let duration = now.signed_duration_since(self.timestamp);

        if duration.num_seconds() < 60 {
            format!("{}s ago", duration.num_seconds())
        } else if duration.num_minutes() < 60 {
            format!("{}m ago", duration.num_minutes())
        } else if duration.num_hours() < 24 {
            format!("{}h ago", duration.num_hours())
        } else {
            format!("{}d ago", duration.num_days())
        }
    }
}

/// The edit history manager
pub struct EditHistory {
    /// All checkpoints
    checkpoints: Vec<EditCheckpoint>,
    /// Current position in history
    current: usize,
    /// Next checkpoint ID to assign
    next_id: u64,
    /// Maximum checkpoints to keep
    max_checkpoints: usize,
    /// Current branch (for what-if scenarios)
    current_branch: Option<String>,
}

impl EditHistory {
    /// Create a new edit history
    pub fn new() -> Self {
        Self {
            checkpoints: Vec::new(),
            current: 0,
            next_id: 1,
            max_checkpoints: 100,
            current_branch: None,
        }
    }

    /// Create with custom max checkpoints
    pub fn with_max_checkpoints(max: usize) -> Self {
        Self {
            max_checkpoints: max,
            ..Self::new()
        }
    }

    /// Create a new checkpoint
    pub fn create_checkpoint(&mut self, action: EditAction) -> EditCheckpointId {
        let id = EditCheckpointId::new(self.next_id);
        self.next_id += 1;

        let mut checkpoint = EditCheckpoint::new(id, action);

        // Set parent to current checkpoint
        if let Some(parent) = self.current_checkpoint() {
            checkpoint = checkpoint.with_parent(parent.id);
        }

        // Set branch if we're on one
        if let Some(ref branch) = self.current_branch {
            checkpoint = checkpoint.with_branch(branch.clone());
        }

        // Truncate future history if we're not at the end
        if self.current < self.checkpoints.len() {
            self.checkpoints.truncate(self.current);
            self.current = self.current.min(self.checkpoints.len());
        }

        self.checkpoints.push(checkpoint);
        self.current = self.checkpoints.len();

        // Prune old checkpoints if needed
        if self.checkpoints.len() > self.max_checkpoints {
            let remove_count = self.checkpoints.len() - self.max_checkpoints;
            self.checkpoints.drain(0..remove_count);
            self.current = self.current.saturating_sub(remove_count);
        }

        id
    }

    /// Add a file snapshot to the current checkpoint
    pub fn add_file_to_current(&mut self, snapshot: FileSnapshot) {
        if let Some(checkpoint) = self.checkpoints.last_mut() {
            checkpoint.add_file(snapshot);
        }
    }

    /// Get current checkpoint
    pub fn current_checkpoint(&self) -> Option<&EditCheckpoint> {
        if self.current == 0 {
            return None;
        }
        self.checkpoints.get(self.current - 1)
    }

    /// Get checkpoint by ID
    pub fn get(&self, id: EditCheckpointId) -> Option<&EditCheckpoint> {
        self.checkpoints.iter().find(|c| c.id == id)
    }

    /// Can undo?
    pub fn can_undo(&self) -> bool {
        // Multi-checkpoint histories move back one position as before. A lone
        // checkpoint is only undoable when it actually holds file snapshots —
        // i.e. the first EDIT (pre-edit content captured) can be reverted,
        // while a bare SessionStart marker cannot.
        self.current > 1
            || (self.current == 1
                && self
                    .checkpoints
                    .first()
                    .is_some_and(|c| !c.files.is_empty()))
    }

    /// Can redo?
    pub fn can_redo(&self) -> bool {
        self.current < self.checkpoints.len()
    }

    /// Undo to previous checkpoint
    pub fn undo(&mut self) -> Option<&EditCheckpoint> {
        if !self.can_undo() {
            return None;
        }
        // Restore the TIP checkpoint (it holds the pre-edit snapshot of the
        // last edit), then step back. Decrementing before reading used to
        // return the *previous* edit's checkpoint, reverting unrelated files
        // and making the first edit un-undoable.
        let index = self.current - 1;
        self.current -= 1;
        self.checkpoints.get(index)
    }

    /// Redo to next checkpoint
    pub fn redo(&mut self) -> Option<&EditCheckpoint> {
        if self.can_redo() {
            self.current += 1;
            self.current_checkpoint()
        } else {
            None
        }
    }

    /// Go to a specific checkpoint
    pub fn goto(&mut self, id: EditCheckpointId) -> Option<&EditCheckpoint> {
        if let Some(pos) = self.checkpoints.iter().position(|c| c.id == id) {
            self.current = pos + 1;
            self.current_checkpoint()
        } else {
            None
        }
    }

    /// Get all checkpoints
    pub fn all(&self) -> &[EditCheckpoint] {
        &self.checkpoints
    }

    /// Get checkpoint count
    pub fn len(&self) -> usize {
        self.checkpoints.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.checkpoints.is_empty()
    }

    /// Get current position
    pub fn position(&self) -> usize {
        self.current
    }

    /// Create a new branch at current position
    pub fn create_branch(&mut self, name: &str) {
        self.current_branch = Some(name.to_string());
    }

    /// Switch to main branch
    pub fn switch_to_main(&mut self) {
        self.current_branch = None;
    }

    /// Get current branch
    pub fn current_branch(&self) -> Option<&str> {
        self.current_branch.as_deref()
    }

    /// Get timeline data for visualization
    pub fn timeline(&self) -> Vec<TimelineEntry> {
        self.checkpoints
            .iter()
            .enumerate()
            .map(|(i, c)| TimelineEntry {
                id: c.id,
                is_current: i + 1 == self.current,
                action: c.action.clone(),
                timestamp: c.timestamp,
                label: c.label.clone(),
                branch: c.branch.clone(),
            })
            .collect()
    }

    /// Clear all history
    pub fn clear(&mut self) {
        self.checkpoints.clear();
        self.current = 0;
        self.next_id = 1;
    }
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new()
    }
}

/// Entry in the timeline visualization
#[derive(Debug, Clone)]
pub struct TimelineEntry {
    /// Checkpoint ID
    pub id: EditCheckpointId,
    /// Whether this is the current position
    pub is_current: bool,
    /// Action that caused this checkpoint
    pub action: EditAction,
    /// Timestamp
    pub timestamp: DateTime<Utc>,
    /// Optional label
    pub label: Option<String>,
    /// Branch name if on a branch
    pub branch: Option<String>,
}

impl TimelineEntry {
    /// Get display text for timeline
    pub fn display_text(&self) -> String {
        if let Some(ref label) = self.label {
            label.clone()
        } else {
            self.action.description()
        }
    }
}

/// Compute a SHA-256 hash of content for integrity checking.
///
/// Using a cryptographic hash instead of `DefaultHasher` ensures consistent,
/// deterministic results across Rust versions and platforms.
/// Hash file content for snapshot comparison (used by undo's drift check).
pub fn compute_hash(content: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(content.as_bytes()))
}

/// Truncate string with ellipsis
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        // Find a valid UTF-8 character boundary
        let mut end = max.saturating_sub(3);
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}...", &s[..end])
    }
}

#[cfg(test)]
#[path = "../../tests/unit/session/edit_history/edit_history_test.rs"]
mod tests;

/// Outcome of restoring one file from a checkpoint, reported per file so
/// callers can render honestly (never claim a restore that didn't happen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// Snapshot bytes written back atomically.
    Restored,
    /// The file already holds the snapshot's content — nothing to revert.
    AlreadyCurrent,
    /// The checkpoint's own snapshot failed its integrity hash.
    SkippedCorrupt,
    /// The atomic write failed.
    WriteFailed,
}

fn is_sensitive_restore_path(path: &std::path::Path) -> bool {
    for comp in path.components() {
        let std::path::Component::Normal(os) = comp else {
            continue;
        };
        let lower = os.to_string_lossy().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            ".selfware"
                | ".claude"
                | ".codex"
                | ".agents"
                | ".qwen"
                | ".superpowers"
                | ".ssh"
                | ".aws"
                | ".gnupg"
                | ".kube"
                | ".env"
                | "id_rsa"
                | "id_ed25519"
                | "credentials"
                | "credentials.json"
                | "credentials.toml"
        ) || lower.starts_with(".env.")
            || lower.ends_with(".env")
            || lower.ends_with(".pem")
            || lower.ends_with(".key")
        {
            return true;
        }
    }
    false
}

fn resolve_restore_unix_mode(
    path: &std::path::Path,
    snapshot: &FileSnapshot,
) -> std::io::Result<u32> {
    let existing_mode: Option<u32> = match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to restore snapshot over non-regular path: {}",
                    path.display()
                ),
            ));
        }
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(meta.permissions().mode() & 0o777)
            }
            #[cfg(not(unix))]
            {
                let _ = meta;
                None
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };

    let mut mode = match snapshot.unix_mode {
        Some(raw_recorded) => {
            let recorded = raw_recorded & 0o777;
            // Preserve recorded owner bits (including owner `+x` on executable scripts,
            // and `0o000` when the snapshot had no owner permissions) while intersecting
            // group/other bits against any live destination so restore reverts intermediate
            // widening (0o640 -> 0o644 => 0o640) without ever re-widening a file tightened
            // on disk (0o644 -> 0o600 => 0o600; 0o755 -> 0o600 => 0o700; 0o070 -> 0o600 => 0o000).
            match existing_mode {
                Some(existing) => (recorded & 0o700) | (recorded & existing & 0o077),
                None => recorded,
            }
        }
        None => {
            let default_mode = 0o600;
            // Intersect `0o600` against any live file's mode so a mode-less
            // snapshot tightens `0o644` -> `0o600` without ever adding owner
            // permissions a live `0o400` or `0o000` file does not have.
            match existing_mode {
                Some(existing) => default_mode & (existing & 0o777),
                None => default_mode,
            }
        }
    };

    if is_sensitive_restore_path(path) {
        mode &= 0o600;
    }
    Ok(mode)
}

#[cfg(unix)]
fn fchmod_regular_file_nofollow(path: &std::path::Path, target_mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to fchmod non-regular restore destination: {}",
                path.display()
            ),
        ));
    }
    file.set_permissions(std::fs::Permissions::from_mode(target_mode & 0o777))
}

fn write_restored_snapshot_atomically(
    destination: &std::path::Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    use std::io::Write;

    let target_mode = unix_mode & 0o777;
    // Reserve the sibling temp inode at `0o600` (`create_new` + `O_NOFOLLOW`), write the
    // snapshot bytes, and `fchmod` the open file handle (`file.set_permissions`) to
    // `target_mode` (bypassing umask with zero post-rename path-based `chmod` TOCTOU race)
    // BEFORE `replace_atomically` renames it over `destination`.
    let (temporary, mut file) =
        crate::session::checkpoint::create_atomic_temp_file(destination, 0o600)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(target_mode))?;
        }
        #[cfg(not(unix))]
        let _ = target_mode;
        file.sync_all()?;
        drop(file);
        crate::session::checkpoint::replace_atomically(&temporary, destination)?;
        #[cfg(unix)]
        {
            let parent = destination
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            std::fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    write_result
}

/// Restore a checkpoint's files with an integrity guard: the snapshot's
/// recorded hash must match its own content before it is written back
/// (temp file + rename, never a torn write). Files already holding the
/// snapshot content are reported as AlreadyCurrent instead of rewritten.
/// NOTE: there is deliberately no drift check — only pre-edit snapshots
/// exist, and comparing the current file against the pre-edit hash blocks
/// exactly the restore undo exists to perform (that was the old guard's
/// bug). Shared by the interactive /restore handler and agent undo/redo.
pub(crate) async fn restore_checkpoint_guarded(
    files: &std::collections::HashMap<PathBuf, FileSnapshot>,
) -> Vec<(PathBuf, RestoreOutcome)> {
    let mut sorted_files: Vec<(&PathBuf, &FileSnapshot)> = files.iter().collect();
    sorted_files.sort_by_key(|(a, _)| *a);
    let mut outcomes = Vec::with_capacity(sorted_files.len());
    for (path, snapshot) in sorted_files {
        // Snapshot integrity: the recorded hash must match the snapshot's
        // own content, or the checkpoint is corrupt and must not be trusted.
        if compute_hash(&snapshot.content) != snapshot.hash {
            outcomes.push((path.clone(), RestoreOutcome::SkippedCorrupt));
            continue;
        }
        let Ok(target_mode) = resolve_restore_unix_mode(path, snapshot) else {
            outcomes.push((path.clone(), RestoreOutcome::WriteFailed));
            continue;
        };
        if let Ok(current) = crate::tools::file::read_to_string_capped_async(
            path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        {
            if current == snapshot.content {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    match std::fs::symlink_metadata(path) {
                        Ok(meta) if !meta.file_type().is_file() => {
                            outcomes.push((path.clone(), RestoreOutcome::WriteFailed));
                            continue;
                        }
                        Ok(meta) if (meta.permissions().mode() & 0o777) != target_mode => {
                            if fchmod_regular_file_nofollow(path, target_mode).is_err() {
                                outcomes.push((path.clone(), RestoreOutcome::WriteFailed));
                                continue;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => {
                            outcomes.push((path.clone(), RestoreOutcome::WriteFailed));
                            continue;
                        }
                    }
                }
                outcomes.push((path.clone(), RestoreOutcome::AlreadyCurrent));
                continue;
            }
        }
        let written =
            write_restored_snapshot_atomically(path, snapshot.content.as_bytes(), target_mode)
                .is_ok();
        outcomes.push((
            path.clone(),
            if written {
                RestoreOutcome::Restored
            } else {
                RestoreOutcome::WriteFailed
            },
        ));
    }
    outcomes
}
