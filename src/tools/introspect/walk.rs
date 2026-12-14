//! The one source-file walk behind every introspection tool
//! (`code_introspect`, `code_query`, `code_plan`).
//!
//! Review 2026-09-27 (on v0.9.4): the skip list lived inside each walker's
//! recursive helper only, so `code_introspect {"target":"."}` sent the
//! top-level `node_modules`/`.venv`/`target` straight into the deep walk and
//! — with path-sorted output — those files consumed the budget first. The
//! three walkers also each had their own list (`code_query`'s lacked
//! `.venv`), and all of them followed directory symlinks, so an in-workspace
//! `link -> ..` recursed until ELOOP failed the tool. This module is the
//! single walk:
//!
//! - one skip predicate ([`is_skipped_dir`]) for every directory at every
//!   level, the target's direct children included — the repository
//!   inventory's exclusions plus `scratchpad` and any Python virtualenv
//!   (a directory holding `pyvenv.cfg`, whatever its name);
//! - no symlink traversal: symlinked files and directories never become
//!   implicit source inputs;
//! - `.gitignore` respected through the repository inventory's
//!   `git ls-files` listing when the target is inside a git work tree.

use anyhow::Result;
use std::path::{Path, PathBuf};

use crate::config::SafetyConfig;
use crate::tools::file::validate_tool_path;

/// Directory names no introspection walk descends into: build output,
/// dependency trees, VCS metadata, caches, virtualenvs — the repository
/// inventory's list (`evolve::graph`) plus `scratchpad` (agent working
/// copies would duplicate the tree).
pub(crate) fn is_skipped_dir(name: &str, path: &Path) -> bool {
    name == "scratchpad"
        || crate::evolve::graph::is_excluded_repository_directory(std::ffi::OsStr::new(name))
        || path.join("pyvenv.cfg").is_file()
}

/// What a walk found.
#[derive(Debug, Default)]
pub(crate) struct SourceWalk {
    /// Code files (by the inventory's language table), sorted.
    pub files: Vec<PathBuf>,
    /// Directories below the depth bound that were not entered.
    pub dirs_not_walked: usize,
    /// Walk entries or source files skipped due to symlinks, hard links,
    /// discovery-gate refusals, private/unreadable roots, or `DirEntry` errors.
    pub files_skipped: usize,
    /// Whether any omission, depth cap, refusal, or git-probe error made the
    /// walk incomplete.
    pub truncated: bool,
    /// Whether the `git ls-files` listing filtered the result.
    pub gitignore_applied: bool,
    /// When `git ls-files` failed (rather than `target` not being in a git
    /// work tree), records the failure reason so callers never report an
    /// unfiltered git-repo walk as complete or "not a git repository".
    pub gitignore_error: Option<String>,
}

/// Walk `target` for code files.
///
/// `safety`: when given, every file the caller will read and every
/// directory before descent is validated against the workspace path policy
/// (a refusal fails the walk, as before). `max_depth` bounds directory
/// nesting below `target`; directories it cuts off are counted.
pub(crate) fn source_files(
    target: &Path,
    safety: Option<&SafetyConfig>,
    max_depth: usize,
) -> Result<SourceWalk> {
    let mut walk = SourceWalk::default();
    if crate::safety::source_context::discovery_root_is_private(target) {
        walk.truncated = true;
        walk.files_skipped = 1;
        return Ok(walk);
    }
    let is_code = super::CodeIntrospect::is_source_file;
    let Ok(target_metadata) = std::fs::symlink_metadata(target) else {
        walk.truncated = true;
        walk.files_skipped = 1;
        return Ok(walk);
    };
    if target_metadata.file_type().is_symlink() {
        if target.exists() {
            if let Some(safety) = safety {
                validate_tool_path(&target.to_string_lossy(), safety)?;
            }
        }
        walk.truncated = true;
        walk.files_skipped = 1;
        return Ok(walk);
    }
    if target_metadata.is_file() {
        if is_code(target) {
            let Some(target_str) = target.to_str() else {
                walk.truncated = true;
                walk.files_skipped = 1;
                return Ok(walk);
            };
            if let Some(safety) = safety {
                validate_tool_path(target_str, safety)?;
            }
            walk.files.push(target.to_path_buf());
        }
        return Ok(walk);
    }
    if !target_metadata.is_dir() {
        walk.truncated = true;
        walk.files_skipped = 1;
        return Ok(walk);
    }

    let mut walk_saw_non_utf8 = false;
    // Explicit stack: (directory, its depth below target).
    let mut stack = vec![(target.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let mut entries = Vec::new();
        for entry_res in std::fs::read_dir(&dir)? {
            match entry_res {
                Ok(entry) => entries.push(entry),
                Err(_) => {
                    walk.truncated = true;
                    walk.files_skipped = walk.files_skipped.saturating_add(1);
                }
            }
        }
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let file_name = entry.file_name();
            let valid_name = file_name.to_str();
            let Ok(file_type) = entry.file_type() else {
                walk.truncated = true;
                walk.files_skipped = walk.files_skipped.saturating_add(1);
                continue;
            };
            if file_type.is_symlink() {
                // Preserve the established fail-closed path-policy behavior
                // for a live link that escapes the workspace, but never read
                // or descend through any symlink (including an allowed one).
                if path.exists() {
                    if let Some(safety) = safety {
                        validate_tool_path(&path.to_string_lossy(), safety)?;
                    }
                }
                walk.truncated = true;
                walk.files_skipped = walk.files_skipped.saturating_add(1);
                continue;
            }
            if file_type.is_file() {
                // A private component can sit on a path the descent check did
                // not see (the root, or a non-utf8 name). Do not open it.
                if crate::safety::source_context::path_contains_private_discovery_state(&path) {
                    if is_code(&path) {
                        walk.truncated = true;
                        walk.files_skipped = walk.files_skipped.saturating_add(1);
                    }
                    continue;
                }
                let rel_valid = path
                    .strip_prefix(target)
                    .ok()
                    .and_then(|rel| crate::analysis::repo_inventory::strict_slash_path(rel).ok());
                if valid_name.is_none() || rel_valid.is_none() {
                    walk.truncated = true;
                    walk.files_skipped = walk.files_skipped.saturating_add(1);
                    walk_saw_non_utf8 = true;
                    continue;
                }
                if is_code(&path) {
                    if crate::safety::source_context::broad_discovery_file_is_safe(&path) {
                        if let Some(safety) = safety {
                            let Some(path_str) = path.to_str() else {
                                walk.truncated = true;
                                walk.files_skipped = walk.files_skipped.saturating_add(1);
                                walk_saw_non_utf8 = true;
                                continue;
                            };
                            validate_tool_path(path_str, safety)?;
                        }
                        walk.files.push(path);
                    } else {
                        walk.truncated = true;
                        walk.files_skipped = walk.files_skipped.saturating_add(1);
                    }
                }
            } else if file_type.is_dir() {
                // Use the original name: lossy UTF-8 would miss a private dir.
                if crate::safety::source_context::is_private_discovery_dir_name(&file_name)
                    || path.join("pyvenv.cfg").is_file()
                {
                    continue;
                }
                let Some(name) = valid_name else {
                    walk.truncated = true;
                    walk.files_skipped = walk.files_skipped.saturating_add(1);
                    walk_saw_non_utf8 = true;
                    continue;
                };
                if is_skipped_dir(name, &path) {
                    continue;
                }
                if let Some(safety) = safety {
                    if let Some(path_str) = path.to_str() {
                        validate_tool_path(path_str, safety)?;
                    } else {
                        walk.truncated = true;
                        walk.files_skipped = walk.files_skipped.saturating_add(1);
                        walk_saw_non_utf8 = true;
                        continue;
                    }
                }
                if depth + 1 > max_depth {
                    walk.truncated = true;
                    walk.dirs_not_walked += 1;
                    continue;
                }
                stack.push((path, depth + 1));
            }
        }
    }

    // .gitignore: inside a git work tree, retain only what `git ls-files`
    // considers visible — including when every walked source file is ignored
    // (an all-ignored tree yields zero files with `gitignore_applied = true`,
    // matching `RepoInventory::scan`).
    // NOTE(fixer S): single `git ls-files` spawn, via the inventory helper
    // (sanitized env); route through the shared git-spawn helper.
    if !walk.files.is_empty() || std::fs::symlink_metadata(target.join(".git")).is_ok() {
        let probe = crate::analysis::repo_inventory::probe_git_visible_files(target);
        apply_git_visible_filter(&mut walk, target, probe, walk_saw_non_utf8);
    }
    walk.files.sort();
    Ok(walk)
}

pub(crate) fn apply_git_visible_filter(
    walk: &mut SourceWalk,
    target: &Path,
    probe: crate::analysis::repo_inventory::GitVisibleProbe,
    walk_saw_non_utf8: bool,
) {
    match probe {
        crate::analysis::repo_inventory::GitVisibleProbe::Visible {
            files: visible,
            invalid_utf8_paths,
        } => {
            if !invalid_utf8_paths.is_empty() {
                walk.truncated = true;
                if !walk_saw_non_utf8 {
                    walk.files_skipped =
                        walk.files_skipped.saturating_add(invalid_utf8_paths.len());
                }
            }
            let mut kept = Vec::with_capacity(walk.files.len());
            for p in &walk.files {
                match p.strip_prefix(target) {
                    Ok(rel) => match crate::analysis::repo_inventory::strict_slash_path(rel) {
                        Ok(slashed) => {
                            if visible.contains(&slashed) {
                                kept.push(p.clone());
                            }
                        }
                        Err(_) => {
                            walk.truncated = true;
                            walk.files_skipped = walk.files_skipped.saturating_add(1);
                        }
                    },
                    Err(_) => kept.push(p.clone()),
                }
            }
            walk.files = kept;
            walk.gitignore_applied = true;
        }
        crate::analysis::repo_inventory::GitVisibleProbe::NotAGitRepository => {}
        crate::analysis::repo_inventory::GitVisibleProbe::GitCommandFailed(reason) => {
            walk.truncated = true;
            walk.gitignore_error = Some(reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::introspect::{CodeIntrospect, CodeQuery, IntrospectResult, MAX_WALK_DEPTH};
    use crate::tools::Tool;
    use serde_json::json;

    fn write_fixture(root: &Path, rel: &str, body: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[tokio::test]
    async fn all_gitignored_work_tree_yields_empty_walk_with_gitignore_applied() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }

        // Case 1: `.gitignore` ignores `*` so `git ls-files` returns 0 paths.
        write_fixture(root, ".gitignore", "*\n");
        write_fixture(
            root,
            "src/ignored.rs",
            "pub fn leaked_ignored_symbol() {}\n",
        );

        let walked = source_files(root, None, MAX_WALK_DEPTH).unwrap();
        assert!(walked.files.is_empty(), "{walked:?}");
        assert!(walked.gitignore_applied, "{walked:?}");
        assert!(!walked.truncated, "{walked:?}");
        assert!(walked.gitignore_error.is_none(), "{walked:?}");

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.to_string_lossy())],
            ..SafetyConfig::default()
        };
        let introspected: IntrospectResult = serde_json::from_value(
            CodeIntrospect::with_safety_config(safety.clone())
                .execute(json!({"target": root.to_string_lossy(), "max_tokens": 8000}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(introspected.coverage.files_total, 0);
        assert_eq!(introspected.coverage.files_included, 0);
        assert!(introspected.coverage.gitignore_applied);
        assert!(!introspected.truncated);
        assert!(!introspected.content.contains("leaked_ignored_symbol"));

        let queried = CodeQuery::with_safety_config(safety)
            .execute(json!({
                "query": "leaked_ignored_symbol",
                "scope": root.to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(queried["total_matches"], 0, "{queried}");
        assert_eq!(queried["truncated"], false, "{queried}");
        assert_eq!(queried["incomplete_corpus"], false, "{queried}");

        // Case 2: non-source files are visible in `git ls-files`, while every
        // walked code file is gitignored (`kept` is empty, `visible` is non-empty).
        write_fixture(root, ".gitignore", "*.rs\n");
        write_fixture(root, "README.md", "# visible non-code\n");
        let walked_code_ignored = source_files(root, None, MAX_WALK_DEPTH).unwrap();
        assert!(
            walked_code_ignored.files.is_empty(),
            "{walked_code_ignored:?}"
        );
        assert!(walked_code_ignored.gitignore_applied);
        assert!(!walked_code_ignored.truncated);
    }
}
