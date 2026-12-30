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
    let mut nested_git_dirs = Vec::new();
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
                if !crate::safety::source_context::is_private_discovery_dir_name(&file_name)
                    && path.exists()
                {
                    if let Some(safety) = safety {
                        validate_tool_path(&path.to_string_lossy(), safety)?;
                    }
                }
                walk.truncated = true;
                walk.files_skipped = walk.files_skipped.saturating_add(1);
                continue;
            }
            if file_type.is_file() {
                if crate::safety::source_context::is_private_discovery_dir_name(&file_name) {
                    walk.truncated = true;
                    walk.files_skipped = walk.files_skipped.saturating_add(1);
                    continue;
                }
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
                if !crate::safety::source_context::broad_discovery_file_is_safe(&path) {
                    walk.truncated = true;
                    walk.files_skipped = walk.files_skipped.saturating_add(1);
                    continue;
                }
                if is_code(&path) {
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
                }
            } else if file_type.is_dir() {
                // Use the original name: lossy UTF-8 would miss a private or dot dir.
                if crate::safety::source_context::is_private_discovery_dir_name(&file_name)
                    || crate::evolve::graph::is_dot_directory_name(&file_name)
                {
                    let is_active_worktree_git =
                        file_type.is_dir() && depth == 0 && file_name == ".git";
                    if !is_active_worktree_git {
                        walk.truncated = true;
                        walk.files_skipped = walk.files_skipped.saturating_add(1);
                    }
                    continue;
                }
                if path.join("pyvenv.cfg").is_file() {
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
                if std::fs::symlink_metadata(path.join(".git")).is_ok() {
                    nested_git_dirs.push(path.clone());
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
            } else {
                walk.truncated = true;
                walk.files_skipped = walk.files_skipped.saturating_add(1);
            }
        }
    }

    // .gitignore: inside a git work tree, retain only what `git ls-files`
    // considers visible — including when every walked source file is ignored
    // (an all-ignored tree yields zero files with `gitignore_applied = true`,
    // matching `RepoInventory::scan`).
    // NOTE(fixer S): single `git ls-files` spawn, via the inventory helper
    // (sanitized env); route through the shared git-spawn helper.
    let in_git_tree = target
        .ancestors()
        .any(|a| std::fs::symlink_metadata(a.join(".git")).is_ok());
    if !walk.files.is_empty() || !nested_git_dirs.is_empty() || in_git_tree {
        let probe = crate::analysis::repo_inventory::probe_git_visible_files_detailed(target);
        apply_git_visible_detailed_filter(
            &mut walk,
            target,
            probe,
            walk_saw_non_utf8,
            &nested_git_dirs,
        );
    }
    walk.files.sort();
    Ok(walk)
}

#[cfg_attr(not(all(test, unix)), allow(dead_code))]
pub(crate) fn apply_git_visible_filter(
    walk: &mut SourceWalk,
    target: &Path,
    probe: crate::analysis::repo_inventory::GitVisibleProbe,
    walk_saw_non_utf8: bool,
) {
    let detailed = match probe {
        crate::analysis::repo_inventory::GitVisibleProbe::Visible {
            files,
            invalid_utf8_paths,
        } => crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible {
            files,
            invalid_utf8_paths,
            omitted_nested_roots: Vec::new(),
        },
        crate::analysis::repo_inventory::GitVisibleProbe::NotAGitRepository => {
            crate::analysis::repo_inventory::GitVisibleDetailedProbe::NotAGitRepository
        }
        crate::analysis::repo_inventory::GitVisibleProbe::GitCommandFailed(reason) => {
            crate::analysis::repo_inventory::GitVisibleDetailedProbe::GitCommandFailed(reason)
        }
    };
    apply_git_visible_detailed_filter(walk, target, detailed, walk_saw_non_utf8, &[]);
}

pub(crate) fn apply_git_visible_detailed_filter(
    walk: &mut SourceWalk,
    target: &Path,
    probe: crate::analysis::repo_inventory::GitVisibleDetailedProbe,
    walk_saw_non_utf8: bool,
    nested_git_dirs: &[PathBuf],
) {
    match probe {
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible {
            files: visible,
            invalid_utf8_paths,
            omitted_nested_roots,
        } => {
            if !invalid_utf8_paths.is_empty() {
                walk.truncated = true;
                if !walk_saw_non_utf8 {
                    walk.files_skipped =
                        walk.files_skipped.saturating_add(invalid_utf8_paths.len());
                }
            }
            let mut all_omitted_nested_roots: std::collections::BTreeSet<String> =
                omitted_nested_roots.into_iter().collect();
            for nd in nested_git_dirs {
                if let Ok(rel) = nd.strip_prefix(target) {
                    match crate::analysis::repo_inventory::strict_slash_path(rel) {
                        Ok(slashed) if !slashed.is_empty() => {
                            all_omitted_nested_roots.insert(slashed);
                        }
                        Ok(_) => {}
                        Err(_) => {
                            walk.truncated = true;
                            walk.files_skipped = walk.files_skipped.saturating_add(1);
                        }
                    }
                }
            }
            let mut kept = Vec::with_capacity(walk.files.len());
            let mut skipped_in_nested = 0usize;
            for p in &walk.files {
                match p.strip_prefix(target) {
                    Ok(rel) => match crate::analysis::repo_inventory::strict_slash_path(rel) {
                        Ok(slashed) => {
                            let in_omitted_nested = all_omitted_nested_roots.iter().any(|prefix| {
                                slashed == *prefix
                                    || slashed
                                        .strip_prefix(prefix.as_str())
                                        .is_some_and(|rest| rest.starts_with('/'))
                            });
                            if in_omitted_nested {
                                skipped_in_nested = skipped_in_nested.saturating_add(1);
                            } else if visible.contains(&slashed) {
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
            if !all_omitted_nested_roots.is_empty() {
                walk.truncated = true;
                walk.files_skipped = walk
                    .files_skipped
                    .saturating_add(skipped_in_nested.max(all_omitted_nested_roots.len()));
            }
            walk.files = kept;
            walk.gitignore_applied = true;
        }
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::NotAGitRepository => {
            if !nested_git_dirs.is_empty() {
                let before = walk.files.len();
                walk.files
                    .retain(|p| !nested_git_dirs.iter().any(|nd| p.starts_with(nd)));
                let dropped = before.saturating_sub(walk.files.len());
                walk.truncated = true;
                walk.files_skipped = walk
                    .files_skipped
                    .saturating_add(dropped.max(nested_git_dirs.len()));
            }
        }
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::GitCommandFailed(reason) => {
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

    #[tokio::test]
    async fn embedded_git_repo_and_stage_160000_gitlink_mark_omissions_and_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        write_fixture(root, ".gitignore", "ignored_top.rs\n");
        write_fixture(root, "ignored_top.rs", "pub fn top_ignored() {}\n");
        write_fixture(root, "plain/u.rs", "pub fn plain_untracked() {}\n");

        // 1. Untracked embedded git repo (`git ls-files` emits `nested/`).
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&nested)
            .status()
            .unwrap()
            .success());
        write_fixture(&nested, "child.rs", "pub fn nested_hidden_symbol() {}\n");

        // 2. Stage-160000 submodule gitlink (`git ls-files -s` emits mode `160000`).
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        write_fixture(&sub, "lib.rs", "pub fn sub_hidden_symbol() {}\n");
        assert!(std::process::Command::new("git")
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,sub",
            ])
            .current_dir(root)
            .status()
            .unwrap()
            .success());

        let walked = source_files(root, None, MAX_WALK_DEPTH).unwrap();
        assert!(walked.gitignore_applied, "{walked:?}");
        assert!(walked.truncated, "{walked:?}");
        assert!(walked.files_skipped >= 2, "{walked:?}");
        assert_eq!(walked.files, vec![root.join("plain/u.rs")]);

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.to_string_lossy())],
            ..SafetyConfig::default()
        };
        let queried = CodeQuery::with_safety_config(safety)
            .execute(json!({
                "query": "sub_hidden_symbol",
                "scope": root.to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(queried["truncated"], true, "{queried}");
        assert_eq!(queried["incomplete_corpus"], true, "{queried}");

        let inv = crate::analysis::repo_inventory::RepoInventory::scan(root).unwrap();
        assert!(inv.truncated(), "{inv:?}");
        assert!(inv
            .refused_files()
            .iter()
            .any(|r| r == "nested (nested git repository / gitlink omitted)"));
        assert!(inv
            .refused_files()
            .iter()
            .any(|r| r == "sub (nested git repository / gitlink omitted)"));

        let census = crate::evolve::graph::repository_file_census_walk(root).unwrap();
        assert!(census.truncated, "{census:?}");
        assert_eq!(census.omitted_nested_git_roots, vec!["nested", "sub"]);

        let graph_inv =
            crate::evolve::graph::repository_source_inventory_with_omissions(root).unwrap();
        assert!(graph_inv.omissions.has_omissions(), "{graph_inv:?}");
        assert_eq!(graph_inv.omissions.nested_git_repositories_omitted, 2);
    }

    #[tokio::test]
    async fn pruned_child_private_discovery_dir_marks_truncated_while_active_git_stays_clean() {
        // 1. Clean git repository (`src/lib.rs` + `.git/` + `target/` + `pyvenv.cfg` venv) stays `!truncated`.
        let clean_dir = tempfile::tempdir().unwrap();
        let clean_root = clean_dir.path();
        if std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(clean_root)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            write_fixture(clean_root, "src/lib.rs", "pub fn visible_entry() {}\n");
            write_fixture(clean_root, "target/gen.rs", "pub fn target_gen() {}\n");
            write_fixture(clean_root, "custom_venv/pyvenv.cfg", "home = /usr/bin\n");
            write_fixture(clean_root, "custom_venv/venv.rs", "pub fn venv_fn() {}\n");

            let clean_walk = source_files(clean_root, None, MAX_WALK_DEPTH).unwrap();
            assert_eq!(clean_walk.files, vec![clean_root.join("src/lib.rs")]);
            assert!(!clean_walk.truncated, "{clean_walk:?}");
            assert_eq!(clean_walk.files_skipped, 0, "{clean_walk:?}");
        }

        // 2. Tree with `src/lib.rs` + `.claude/notes.rs` prunes `.claude` AND marks truncated / incomplete_corpus.
        let priv_dir = tempfile::tempdir().unwrap();
        let priv_root = priv_dir.path();
        write_fixture(priv_root, "src/lib.rs", "pub fn public_symbol() {}\n");
        write_fixture(priv_root, ".claude/notes.rs", "pub fn note() {}\n");

        let walked = source_files(priv_root, None, MAX_WALK_DEPTH).unwrap();
        assert_eq!(walked.files, vec![priv_root.join("src/lib.rs")]);
        assert!(walked.truncated, "{walked:?}");
        assert_eq!(walked.files_skipped, 1, "{walked:?}");

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", priv_root.to_string_lossy())],
            ..SafetyConfig::default()
        };
        let introspected: IntrospectResult = serde_json::from_value(
            CodeIntrospect::with_safety_config(safety.clone())
                .execute(json!({"target": priv_root.to_string_lossy(), "max_tokens": 8000}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(introspected.truncated, "{introspected:?}");
        assert_eq!(introspected.coverage.files_skipped, 1);
        assert!(!introspected.content.contains("pub fn note"));

        let queried = CodeQuery::with_safety_config(safety)
            .execute(json!({
                "query": "note",
                "scope": priv_root.to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(queried["total_matches"], 0, "{queried}");
        assert_eq!(queried["truncated"], true, "{queried}");
        assert_eq!(queried["incomplete_corpus"], true, "{queried}");
        assert_eq!(queried["files_skipped"], 1, "{queried}");
    }

    #[tokio::test]
    async fn gitignored_nested_repo_gitfile_and_dot_directories_mark_introspection_truncated() {
        // 1. Gitignored nested git repo AND nested `.git` gitfile (`gitdir: ...`) inside a git worktree
        // must union into `omitted_nested_roots` on the `Visible` path and set `truncated = true`.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        write_fixture(root, ".gitignore", "ignored_nested/\ngitfile_sub/\n");
        write_fixture(root, "src/lib.rs", "pub fn top_visible() {}\n");

        let ignored_nested = root.join("ignored_nested");
        std::fs::create_dir_all(&ignored_nested).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&ignored_nested)
            .status()
            .unwrap()
            .success());
        write_fixture(&ignored_nested, "inner.rs", "pub fn hidden_nested_a() {}\n");

        let gitfile_sub = root.join("gitfile_sub");
        std::fs::create_dir_all(&gitfile_sub).unwrap();
        write_fixture(
            &gitfile_sub,
            ".git",
            "gitdir: ../.git/modules/gitfile_sub\n",
        );
        write_fixture(&gitfile_sub, "inner.rs", "pub fn hidden_nested_b() {}\n");

        let walked = source_files(root, None, MAX_WALK_DEPTH).unwrap();
        assert!(walked.gitignore_applied, "{walked:?}");
        assert_eq!(walked.files, vec![root.join("src/lib.rs")]);
        assert!(walked.truncated, "{walked:?}");
        assert!(walked.files_skipped >= 2, "{walked:?}");

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.to_string_lossy())],
            ..SafetyConfig::default()
        };
        let queried = CodeQuery::with_safety_config(safety)
            .execute(json!({
                "query": "hidden_nested_b",
                "scope": root.to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(queried["total_matches"], 0, "{queried}");
        assert_eq!(queried["truncated"], true, "{queried}");
        assert_eq!(queried["incomplete_corpus"], true, "{queried}");

        // 2. Both excluded dot-dirs (`.venv`, `.worktrees`) and non-excluded dot-dirs (`src/.hidden`)
        // prune descent and set `truncated = true` (`files_skipped >= 1`).
        for dot_rel in [".venv", ".worktrees", "src/.hidden"] {
            let dot_dir = tempfile::tempdir().unwrap();
            let dot_root = dot_dir.path();
            write_fixture(dot_root, "src/lib.rs", "pub fn visible_sym() {}\n");
            if dot_rel == ".venv" {
                write_fixture(dot_root, ".venv/pyvenv.cfg", "home = /usr/bin\n");
            }
            write_fixture(
                dot_root,
                &format!("{dot_rel}/hidden.rs"),
                "pub fn dot_hidden_sym() {}\n",
            );

            let dot_walk = source_files(dot_root, None, MAX_WALK_DEPTH).unwrap();
            assert_eq!(
                dot_walk.files,
                vec![dot_root.join("src/lib.rs")],
                "{dot_rel}: {dot_walk:?}"
            );
            assert!(dot_walk.truncated, "{dot_rel}: {dot_walk:?}");
            assert_eq!(dot_walk.files_skipped, 1, "{dot_rel}: {dot_walk:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_and_non_code_hardlinks_mark_introspection_and_code_query_incomplete() {
        // 1. Single-link non-code `.env` and `secrets.json` stay clean (`!truncated`).
        let clean_dir = tempfile::tempdir().unwrap();
        let clean_root = clean_dir.path();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(clean_root)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        write_fixture(clean_root, ".gitignore", ".env\nsecrets.json\n");
        write_fixture(clean_root, "src/lib.rs", "pub fn visible_entry() {}\n");
        write_fixture(clean_root, ".env", "API_KEY=plain\n");
        write_fixture(clean_root, "secrets.json", "{\"k\":\"v\"}\n");

        let clean_walk = source_files(clean_root, None, MAX_WALK_DEPTH).unwrap();
        assert_eq!(clean_walk.files, vec![clean_root.join("src/lib.rs")]);
        assert!(!clean_walk.truncated, "{clean_walk:?}");
        assert_eq!(clean_walk.files_skipped, 0, "{clean_walk:?}");

        // 2. Hard-linked `.env` and `secrets.json` (even when gitignored) set `truncated = true`,
        // increment `files_skipped`, and mark `CodeQuery` `incomplete_corpus = true`.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success());
        write_fixture(root, ".gitignore", ".env\nsecrets.json\n");
        write_fixture(root, "src/lib.rs", "pub fn visible_entry() {}\n");

        let outside = tempfile::tempdir().unwrap();
        let ext_env = outside.path().join("ext.env");
        let ext_sec = outside.path().join("ext_secrets.json");
        std::fs::write(&ext_env, "SECRET=1\n").unwrap();
        std::fs::write(&ext_sec, "{\"secret\":1}\n").unwrap();

        std::fs::hard_link(&ext_env, root.join(".env")).unwrap();
        std::fs::hard_link(&ext_sec, root.join("secrets.json")).unwrap();

        let walked = source_files(root, None, MAX_WALK_DEPTH).unwrap();
        assert_eq!(walked.files, vec![root.join("src/lib.rs")]);
        assert!(walked.truncated, "{walked:?}");
        assert_eq!(walked.files_skipped, 2, "{walked:?}");

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", root.to_string_lossy())],
            ..SafetyConfig::default()
        };
        let queried = CodeQuery::with_safety_config(safety)
            .execute(json!({
                "query": "missing_symbol",
                "scope": root.to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(queried["total_matches"], 0, "{queried}");
        assert_eq!(queried["truncated"], true, "{queried}");
        assert_eq!(queried["incomplete_corpus"], true, "{queried}");
        assert_eq!(queried["files_skipped"], 2, "{queried}");
    }

    #[tokio::test]
    async fn depth_one_gitfile_and_git_symlink_mark_introspect_and_code_query_truncated() {
        // 1. Depth-1 `.git` regular file (separate-git-dir worktree) marks `SourceWalk.truncated`,
        // `CodeIntrospect`, and `CodeQuery` incomplete/truncated.
        let sep_store = tempfile::tempdir().unwrap();
        let wt_gitfile = tempfile::tempdir().unwrap();
        let git_ok = std::process::Command::new("git")
            .args([
                "init",
                "-q",
                "--separate-git-dir",
                sep_store.path().join("gitdir").to_str().unwrap(),
            ])
            .current_dir(wt_gitfile.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        write_fixture(
            wt_gitfile.path(),
            "src/lib.rs",
            "pub fn gitfile_root_fn() {}\n",
        );

        let gf_walk = source_files(wt_gitfile.path(), None, MAX_WALK_DEPTH).unwrap();
        assert_eq!(gf_walk.files, vec![wt_gitfile.path().join("src/lib.rs")]);
        assert!(gf_walk.truncated, "{gf_walk:?}");
        assert_eq!(gf_walk.files_skipped, 1, "{gf_walk:?}");

        let gf_safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", wt_gitfile.path().to_string_lossy())],
            ..SafetyConfig::default()
        };
        let gf_introspected: IntrospectResult = serde_json::from_value(
            CodeIntrospect::with_safety_config(gf_safety.clone())
                .execute(json!({
                    "target": wt_gitfile.path().to_string_lossy(),
                    "max_tokens": 8000
                }))
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(gf_introspected.truncated, "{gf_introspected:?}");
        assert_eq!(gf_introspected.coverage.files_skipped, 1);

        let gf_queried = CodeQuery::with_safety_config(gf_safety)
            .execute(json!({
                "query": "gitfile_root_fn",
                "scope": wt_gitfile.path().to_string_lossy()
            }))
            .await
            .unwrap();
        assert_eq!(gf_queried["truncated"], true, "{gf_queried}");
        assert_eq!(gf_queried["incomplete_corpus"], true, "{gf_queried}");
        assert_eq!(gf_queried["files_skipped"], 1, "{gf_queried}");

        // 2. Live depth-1 `.git` symlink skips without failing path policy and marks
        // `CodeIntrospect` + `CodeQuery` truncated / incomplete_corpus.
        #[cfg(unix)]
        {
            let wt_symlink = tempfile::tempdir().unwrap();
            write_fixture(
                wt_symlink.path(),
                "src/lib.rs",
                "pub fn gitsym_root_fn() {}\n",
            );
            std::os::unix::fs::symlink(
                sep_store.path().join("gitdir"),
                wt_symlink.path().join(".git"),
            )
            .unwrap();

            let sym_safety = SafetyConfig {
                allowed_paths: vec![format!("{}/**", wt_symlink.path().to_string_lossy())],
                ..SafetyConfig::default()
            };
            let sym_walk =
                source_files(wt_symlink.path(), Some(&sym_safety), MAX_WALK_DEPTH).unwrap();
            assert_eq!(sym_walk.files, vec![wt_symlink.path().join("src/lib.rs")]);
            assert!(sym_walk.truncated, "{sym_walk:?}");
            assert_eq!(sym_walk.files_skipped, 1, "{sym_walk:?}");

            let sym_introspected: IntrospectResult = serde_json::from_value(
                CodeIntrospect::with_safety_config(sym_safety.clone())
                    .execute(json!({
                        "target": wt_symlink.path().to_string_lossy(),
                        "max_tokens": 8000
                    }))
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert!(sym_introspected.truncated, "{sym_introspected:?}");
            assert_eq!(sym_introspected.coverage.files_skipped, 1);

            let sym_queried = CodeQuery::with_safety_config(sym_safety)
                .execute(json!({
                    "query": "gitsym_root_fn",
                    "scope": wt_symlink.path().to_string_lossy()
                }))
                .await
                .unwrap();
            assert_eq!(sym_queried["truncated"], true, "{sym_queried}");
            assert_eq!(sym_queried["incomplete_corpus"], true, "{sym_queried}");
            assert_eq!(sym_queried["files_skipped"], 1, "{sym_queried}");
        }
    }
}
