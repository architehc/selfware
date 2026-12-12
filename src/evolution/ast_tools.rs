//! AST-Aware Mutation Tools
//!
//! Uses the `syn` crate to manipulate Rust code at the AST level rather than
//! as raw strings. Every mutation is gated by a synchronous `cargo check` —
//! the compiler acts as the "laws of physics" that prune invalid mutations
//! before they waste context windows or evaluation cycles.

use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn redact_git_stderr(stderr: &[u8], trim: bool) -> String {
    let raw = String::from_utf8_lossy(stderr);
    let slice = if trim { raw.trim() } else { raw.as_ref() };
    crate::safety::redact::redact_secrets(slice).into_owned()
}

/// Create an isolated git worktree for mutation testing
pub fn create_shadow_worktree(repo_root: &Path) -> Result<PathBuf, WorktreeError> {
    let worktree_name = format!("evolution-{}", uuid_short());
    create_shadow_worktree_named(repo_root, &worktree_name)
}

/// Create an isolated git worktree with an explicit name at a specific commit or ref.
pub fn create_shadow_worktree_named_at(
    repo_root: &Path,
    worktree_name: &str,
    commit_or_ref: Option<&str>,
) -> Result<PathBuf, WorktreeError> {
    if worktree_name.is_empty()
        || worktree_name.starts_with('-')
        || worktree_name.contains('/')
        || worktree_name.contains('\\')
        || worktree_name.contains('\0')
        || worktree_name.contains("..")
    {
        return Err(WorktreeError::GitFailed(format!(
            "Invalid worktree name: '{worktree_name}'"
        )));
    }
    let worktree_path = repo_root.join(".worktrees").join(worktree_name);
    let target_ref = commit_or_ref.unwrap_or("HEAD");
    crate::tools::git::validate_git_ref_name(target_ref)
        .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;

    let output = Command::new("git")
        .sanitized_git(repo_root, GitScope::Internal)
        .env_remove("GIT_INDEX_FILE")
        .args(["worktree", "add", "--detach", "--"])
        .arg(&worktree_path)
        .arg(target_ref)
        .current_dir(repo_root)
        .output()
        .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;

    if !output.status.success() {
        return Err(WorktreeError::GitFailed(redact_git_stderr(
            &output.stderr,
            false,
        )));
    }
    crate::resources::record_worktree(&worktree_path, "evolution shadow worktree");

    Ok(worktree_path)
}

/// Create an isolated git worktree with an explicit name. Callers that share
/// the `.worktrees/` namespace with other features (e.g. apply staging vs.
/// mutation testing) MUST use a distinguishing prefix so lifecycle pruning
/// never reaps another feature's live worktree.
pub fn create_shadow_worktree_named(
    repo_root: &Path,
    worktree_name: &str,
) -> Result<PathBuf, WorktreeError> {
    create_shadow_worktree_named_at(repo_root, worktree_name, None)
}

/// Resolves the immutable base git commit associated with a parent attempt or baseline.
/// Returns None if the attempts file is absent or the parent does not define a base commit.
pub fn resolve_parent_base_commit(attempts_file: &Path, parent_id: Option<&str>) -> Option<String> {
    let pid = parent_id?;
    if pid.is_empty() {
        return None;
    }

    let content = crate::tools::file::read_to_string_capped(
        attempts_file,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    )
    .ok()?;
    let mut nodes_by_id = std::collections::HashMap::new();
    for line in content.lines() {
        if let Ok(node) = serde_json::from_str::<crate::evolution::tree_log::AttemptNode>(line) {
            nodes_by_id.insert(node.id.clone(), node);
        }
    }

    if pid == "att-baseline" {
        return nodes_by_id
            .get("att-baseline")
            .and_then(|n| n.base_commit.clone());
    }

    let mut current = pid.to_string();
    let mut visited = std::collections::HashSet::new();
    while let Some(node) = nodes_by_id.get(&current) {
        if !visited.insert(current.clone()) {
            break; // cycle protection
        }
        if let Some(ref cc) = node.committed_commit {
            return Some(cc.clone());
        }
        if let Some(ref bc) = node.base_commit {
            return Some(bc.clone());
        }
        match node.parent_id.as_deref() {
            None | Some("") => break,
            Some("att-baseline") => {
                return nodes_by_id
                    .get("att-baseline")
                    .and_then(|n| n.base_commit.clone());
            }
            Some(parent) => current = parent.to_string(),
        }
    }

    None
}

/// Returns the current git HEAD commit hash of the repository.
pub fn get_git_head_commit(repo_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .sanitized_git(repo_root, GitScope::Internal)
        .env_remove("GIT_INDEX_FILE")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if output.status.success() {
        let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !commit.is_empty() {
            return Some(commit);
        }
    }
    None
}

/// Remove a git worktree after evaluation
pub fn cleanup_worktree(repo_root: &Path, worktree_path: &Path) -> Result<(), WorktreeError> {
    // Canonical form while it still exists (matches the registry entry).
    let registered_path = worktree_path
        .canonicalize()
        .unwrap_or_else(|_| worktree_path.to_path_buf());
    let output = Command::new("git")
        .sanitized_git(repo_root, GitScope::Internal)
        .env_remove("GIT_INDEX_FILE")
        .args(["worktree", "remove", "--force"])
        .arg(worktree_path)
        .current_dir(repo_root)
        .output()
        .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;

    if !output.status.success() {
        // Force cleanup if normal removal fails
        let _ = std::fs::remove_dir_all(worktree_path);
        let _ = Command::new("git")
            .sanitized_git(repo_root, GitScope::Internal)
            .env_remove("GIT_INDEX_FILE")
            .args(["worktree", "prune"])
            .current_dir(repo_root)
            .output();
    }
    if !worktree_path.exists() {
        crate::resources::release_worktree(&registered_path);
    }

    Ok(())
}

fn uuid_short() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{:x}", t % 0xFFFF_FFFF)
}

#[derive(Debug)]
pub enum WorktreeError {
    GitFailed(String),
    IoError(std::io::Error),
    PatchApplicationFailed(String),
}

impl std::fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GitFailed(msg) => write!(f, "Git worktree operation failed: {}", msg),
            Self::IoError(e) => write!(f, "IO error: {}", e),
            Self::PatchApplicationFailed(msg) => write!(f, "Patch application failed: {}", msg),
        }
    }
}

impl std::error::Error for WorktreeError {}

fn write_temp_patch_file(dir: &Path, prefix: &str, patch: &str) -> Option<PathBuf> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    for _ in 0..8 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!("{prefix}-{}-{seq}.patch", uuid_short()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(mut file) => {
                if file.write_all(patch.as_bytes()).is_ok() {
                    return Some(candidate);
                }
                let _ = std::fs::remove_file(&candidate);
                return None;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Apply a patch strictly: supports JSON search-replace edits and strict `git apply`.
/// Does not fall back to fuzzy patching with `patch -p1 -F3`.
pub fn apply_strict_patch(dir: &Path, patch: &str) -> bool {
    // Check JSON search-replace format first
    if let Ok(edits) = serde_json::from_str::<Vec<serde_json::Value>>(patch) {
        if !edits.is_empty() && edits[0].get("search").is_some() {
            return crate::evolution::daemon::apply_edits(dir, patch);
        }
    }

    if crate::evolution::daemon::diff_contains_symlink_mode(patch) {
        return false;
    }

    for edited in crate::evolution::daemon::patch_edited_paths(patch) {
        if crate::evolution::is_protected(&edited)
            || crate::evolution::daemon::contained_nonsymlink_path(dir, &edited).is_none()
        {
            return false;
        }
    }

    // Unified diff format: strict git apply
    let Some(patch_file) = write_temp_patch_file(dir, ".restore-patch", patch) else {
        return false;
    };
    let status = Command::new("git")
        .sanitized_git(dir, GitScope::Internal)
        .env_remove("GIT_INDEX_FILE")
        .args(["apply", "--whitespace=nowarn", "--"])
        .arg(&patch_file)
        .current_dir(dir)
        .output();
    let _ = std::fs::remove_file(&patch_file);
    status.map(|o| o.status.success()).unwrap_or(false)
}

/// Restore a shadow worktree to the exact source state of a parent attempt
/// by looking up its ancestor chain in the attempts file and sequentially
/// applying their patches in forward chronological order.
pub fn restore_worktree_parent_state(
    worktree: &Path,
    attempts_file: &Path,
    parent_id: Option<&str>,
) -> Result<Vec<String>, WorktreeError> {
    let Some(pid) = parent_id else {
        return Ok(Vec::new());
    };
    if pid.is_empty() || pid == "att-baseline" {
        return Ok(Vec::new());
    }

    // If this worktree is a git repository/worktree and an immutable base commit is recorded,
    // ensure the worktree is detached at that base commit so today's HEAD commits do not bleed in.
    if worktree.join(".git").exists() {
        if let Some(ref bc) = resolve_parent_base_commit(attempts_file, parent_id) {
            crate::tools::git::validate_git_ref_name(bc)
                .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;
            let out = Command::new("git")
                .sanitized_git(worktree, GitScope::Internal)
                .env_remove("GIT_INDEX_FILE")
                .args(["checkout", "--detach", bc])
                .current_dir(worktree)
                .output()
                .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;
            if !out.status.success() {
                return Err(WorktreeError::GitFailed(format!(
                    "Failed to checkout base commit {bc}: {}",
                    redact_git_stderr(&out.stderr, true)
                )));
            }
        }
    }

    let content = crate::tools::file::read_to_string_capped(
        attempts_file,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    )
    .map_err(|e| WorktreeError::IoError(std::io::Error::other(e)))?;
    let mut nodes_by_id = std::collections::HashMap::new();
    for line in content.lines() {
        if let Ok(node) = serde_json::from_str::<crate::evolution::tree_log::AttemptNode>(line) {
            nodes_by_id.insert(node.id.clone(), node);
        }
    }

    let Some(parent_node) = nodes_by_id.get(pid) else {
        return Err(WorktreeError::GitFailed(format!(
            "Parent attempt '{pid}' not found in attempts ledger"
        )));
    };

    // If parent was already committed to the base repository, the worktree detached at its commit
    // already contains all its code cleanly in the commit history.
    if parent_node.committed_commit.is_some() {
        return Ok(vec![pid.to_string()]);
    }

    let mut ancestor_chain = Vec::new();
    let mut current = pid.to_string();
    let mut visited = std::collections::HashSet::new();

    while let Some(node) = nodes_by_id.get(&current) {
        if !visited.insert(current.clone()) {
            break; // cycle protection
        }
        if node.committed_commit.is_some() {
            // This ancestor was committed to the repository, so everything up to here is in git history
            break;
        }
        ancestor_chain.push(node.clone());
        match node.parent_id.as_deref() {
            None | Some("att-baseline") | Some("") => break,
            Some(parent) => {
                current = parent.to_string();
            }
        }
    }

    if ancestor_chain.is_empty() {
        return Ok(vec![pid.to_string()]);
    }

    // ancestor_chain is [pid, parent, ..., root_ancestor].
    // If any node in the chain has a successful evaluation, its patch is tested_diff
    // relative to its base commit, which already incorporates all its prior ancestors.
    // Prune ancestors older than the latest successfully evaluated attempt.
    let prune_idx = ancestor_chain
        .iter()
        .position(|n| n.is_successful_evaluation());

    if let Some(idx) = prune_idx {
        ancestor_chain.truncate(idx + 1);
    }

    // Apply from oldest ancestor down to the parent
    ancestor_chain.reverse();
    let mut restored_ids = Vec::new();
    let mut expected_parent_paths: Vec<PathBuf> = Vec::new();

    for ancestor in &ancestor_chain {
        if let Some(ref patch) = ancestor.patch {
            if !patch.trim().is_empty() {
                for p in crate::evolution::daemon::patch_edited_paths(patch) {
                    let norm = crate::evolution::daemon::normalize_rel_worktree_path(&p);
                    if !norm.as_os_str().is_empty() && !expected_parent_paths.contains(&norm) {
                        expected_parent_paths.push(norm);
                    }
                }
                let ok = apply_strict_patch(worktree, patch);
                if !ok && !is_patch_already_applied(worktree, patch) {
                    return Err(WorktreeError::PatchApplicationFailed(format!(
                        "Failed to apply ancestor patch from attempt '{}' while restoring parent '{pid}'",
                        ancestor.id
                    )));
                }
            }
        }
        restored_ids.push(ancestor.id.clone());
    }

    // Verify cryptographic diff fidelity against parent's expected diff if in a git repository.
    // Fails closed if any unexpected out-of-target dirty or untracked file exists, and stages
    // ONLY the parent lineage's target paths (`git add -A -- <targets>`) rather than `git add -A`.
    if worktree.join(".git").exists()
        && parent_node.status == crate::evolution::tree_log::AttemptStatus::Evaluated
        && parent_node.diff_sha256.len() == 64
    {
        crate::evolution::daemon::verify_worktree_dirty_within_targets(
            worktree,
            &expected_parent_paths,
            None,
        )
        .map_err(WorktreeError::PatchApplicationFailed)?;

        if !expected_parent_paths.is_empty() {
            let add_out = Command::new("git")
                .sanitized_git(worktree, GitScope::Internal)
                .env_remove("GIT_INDEX_FILE")
                .args(["add", "-A", "--"])
                .args(&expected_parent_paths)
                .current_dir(worktree)
                .output()
                .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;
            if !add_out.status.success() {
                return Err(WorktreeError::GitFailed(
                    "Failed to stage target changes for diff fidelity check".into(),
                ));
            }
        }

        let head_ok = Command::new("git")
            .sanitized_git(worktree, GitScope::Internal)
            .env_remove("GIT_INDEX_FILE")
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(worktree)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let diff_base = if head_ok {
            "HEAD"
        } else {
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
        };

        let diff_out = Command::new("git")
            .sanitized_git(worktree, GitScope::Internal)
            .env_remove("GIT_INDEX_FILE")
            .args(["diff", "--cached", "--binary", diff_base])
            .current_dir(worktree)
            .output()
            .map_err(|e| WorktreeError::GitFailed(e.to_string()))?;
        if !diff_out.status.success() {
            return Err(WorktreeError::GitFailed(format!(
                "Failed to compute staged diff for fidelity check: {}",
                redact_git_stderr(&diff_out.stderr, true)
            )));
        }
        let actual_diff = String::from_utf8_lossy(&diff_out.stdout);
        let actual_sha = crate::evolution::tree_log::compute_sha256(actual_diff.as_bytes());
        if actual_sha != parent_node.diff_sha256 {
            return Err(WorktreeError::PatchApplicationFailed(format!(
                "Restored worktree diff sha256 ({actual_sha}) does not match parent expected diff sha256 ({})",
                parent_node.diff_sha256
            )));
        }
    }

    Ok(restored_ids)
}

fn is_patch_already_applied(dir: &Path, patch: &str) -> bool {
    // Check JSON search-replace format
    if let Ok(edits) = serde_json::from_str::<Vec<serde_json::Value>>(patch) {
        if !edits.is_empty() && edits[0].get("search").is_some() {
            for edit in &edits {
                let Some(file) = edit["file"].as_str() else {
                    return false;
                };
                if crate::evolution::is_protected(Path::new(file)) {
                    return false;
                }
                let Some(target) =
                    crate::evolution::daemon::contained_nonsymlink_path(dir, Path::new(file))
                else {
                    return false;
                };
                let Some(search) = edit["search"].as_str() else {
                    return false;
                };
                let Some(replace) = edit["replace"].as_str() else {
                    return false;
                };
                let Ok(content) = crate::tools::file::read_to_string_capped(
                    &target,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                ) else {
                    return false;
                };
                if !content.contains(replace) || content.contains(search) {
                    return false;
                }
            }
            return true;
        }
    }

    if crate::evolution::daemon::diff_contains_symlink_mode(patch) {
        return false;
    }

    for edited in crate::evolution::daemon::patch_edited_paths(patch) {
        if crate::evolution::is_protected(&edited)
            || crate::evolution::daemon::contained_nonsymlink_path(dir, &edited).is_none()
        {
            return false;
        }
    }

    // Unified diff format: check with git apply -R --check
    if let Some(temp_patch) = write_temp_patch_file(dir, ".test-check", patch) {
        let status = std::process::Command::new("git")
            .sanitized_git(dir, GitScope::Internal)
            .env_remove("GIT_INDEX_FILE")
            .args(["apply", "-R", "--check", "--"])
            .arg(&temp_patch)
            .current_dir(dir)
            .output();
        let _ = std::fs::remove_file(&temp_patch);
        if let Ok(output) = status {
            return output.status.success();
        }
    }

    false
}

/// Create an isolated git worktree for mutation testing, restored to the code state of `parent_id`.
pub fn create_shadow_worktree_for_parent(
    repo_root: &Path,
    attempts_file: &Path,
    parent_id: Option<&str>,
) -> Result<PathBuf, WorktreeError> {
    let base_commit = resolve_parent_base_commit(attempts_file, parent_id);
    let worktree_name = format!("evolution-{}", uuid_short());
    let worktree_path =
        create_shadow_worktree_named_at(repo_root, &worktree_name, base_commit.as_deref())?;

    if let Err(e) = restore_worktree_parent_state(&worktree_path, attempts_file, parent_id) {
        let _ = cleanup_worktree(repo_root, &worktree_path);
        return Err(e);
    }

    Ok(worktree_path)
}

#[cfg(test)]
#[path = "../../tests/unit/evolution/ast_tools/ast_tools_test.rs"]
mod tests;
