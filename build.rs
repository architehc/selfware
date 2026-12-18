//! Embed the git commit SHA (and dirty tracked-worktree state) so two builds
//! never report the same version string (HARNESS_REVIEW P2-2: a stale or
//! locally modified binary must be distinguishable from a clean tagged commit).
//!
//! Emits:
//! - `cargo:rustc-env=SELFWARE_GIT_SHA=<sha>[.dirty|-dirty]` — `"unknown"`
//!   outside a git checkout (packaged `.crate` / crates.io-style installs), so
//!   `env!("SELFWARE_GIT_SHA")` always compiles.
//! - When the SHA is known, `cargo:rustc-env=CARGO_PKG_VERSION=<version>+g<sha>`
//!   (or `<version>+g<sha>.dirty` when tracked files in the git worktree are
//!   modified). The suffix is SemVer 2.0 build metadata: it does not affect
//!   precedence, and `cargo metadata` still reports the plain manifest version.
//!   clap's derived `--version` (`src/cli/args.rs` uses bare
//!   `#[command(version)]`) and the MCP/LSP version fields all read
//!   `env!("CARGO_PKG_VERSION")`, so they pick up the suffix automatically.
//!
//! SHA resolution order: `SELFWARE_GIT_SHA` env var (CI/Docker/packaging) →
//! `git rev-parse --short HEAD` → `"unknown"`. Worktree tracked-file dirtiness
//! (`git status --porcelain --untracked-files=no`) is always evaluated
//! independently whenever `.git` is accessible so a dirty checkout with a
//! forced `SELFWARE_GIT_SHA` still carries `.dirty`.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SELFWARE_GIT_SHA");

    let forced_sha = env::var("SELFWARE_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let (head_sha, worktree_dirty) = inspect_git_worktree_and_emit_reruns(Path::new("."));
    let (git_sha_env, semver_build_meta) =
        resolve_provenance(forced_sha.as_deref(), head_sha.as_deref(), worktree_dirty);

    println!("cargo:rustc-env=SELFWARE_GIT_SHA={git_sha_env}");

    if let Some(meta) = semver_build_meta {
        let version = env::var("CARGO_PKG_VERSION").expect("cargo always sets CARGO_PKG_VERSION");
        println!("cargo:rustc-env=CARGO_PKG_VERSION={version}+{meta}");
    }
}

/// Combine an optional forced `SELFWARE_GIT_SHA`, an optional `HEAD` short SHA,
/// and independent worktree tracked-file dirtiness into
/// `(SELFWARE_GIT_SHA, Option<CARGO_PKG_VERSION build metadata>)`.
fn resolve_provenance(
    forced_sha: Option<&str>,
    head_sha: Option<&str>,
    worktree_dirty: bool,
) -> (String, Option<String>) {
    match forced_sha.map(str::trim).filter(|s| !s.is_empty()) {
        Some(forced) => {
            if forced == "unknown" {
                ("unknown".to_string(), None)
            } else if let Some(clean) = forced.strip_suffix(".dirty") {
                (forced.to_string(), Some(format!("g{clean}.dirty")))
            } else if let Some(clean) = forced.strip_suffix("-dirty") {
                (forced.to_string(), Some(format!("g{clean}.dirty")))
            } else if worktree_dirty {
                (format!("{forced}.dirty"), Some(format!("g{forced}.dirty")))
            } else {
                (forced.to_string(), Some(format!("g{forced}")))
            }
        }
        None => match (head_sha, worktree_dirty) {
            (Some(sha), true) => (format!("{sha}-dirty"), Some(format!("g{sha}.dirty"))),
            (Some(sha), false) => (sha.to_string(), Some(format!("g{sha}"))),
            (None, _) => ("unknown".to_string(), None),
        },
    }
}

/// `(Option<short_sha>, is_dirty)` for `repo_root`, wiring Cargo change-tracking
/// unconditionally whenever `.git` is accessible so a commit, branch switch, ref
/// update, staged index update, OR unstaged edit to any tracked file re-runs
/// `build.rs` even when `SELFWARE_GIT_SHA` is supplied via the environment.
/// Falls back cleanly with `is_dirty == false` when `.git` is absent (e.g. inside
/// a packaged `.crate` tarball or `.dockerignore`-filtered container build).
fn inspect_git_worktree_and_emit_reruns(repo_root: &Path) -> (Option<String>, bool) {
    let Some((git_dir, common_dir)) = resolve_git_dirs_in(repo_root) else {
        // Packaged crate (no `.git`): watch fallback manifest/source paths so
        // Cargo does not scan unrelated build directories, and skip dirty check.
        emit_non_git_rerun_fallbacks();
        return (None, false);
    };

    let head = git_dir.join("HEAD");
    println!("cargo:rerun-if-changed={}", head.display());
    let head_log = git_dir.join("logs/HEAD");
    if head_log.exists() {
        println!("cargo:rerun-if-changed={}", head_log.display());
    }
    let index = git_dir.join("index");
    if index.exists() {
        println!("cargo:rerun-if-changed={}", index.display());
    }
    if let Ok(contents) = std::fs::read_to_string(&head) {
        if let Some(reference) = contents.strip_prefix("ref:") {
            // Branch checkout: also watch the ref HEAD points at. Refs live in
            // the common dir (the main repo's `.git` for a worktree) and may
            // start inside packed-refs before being unpacked on commit; watch
            // both the ref (or its parent dir) and packed-refs so unpacking a
            // packed ref on commit always re-runs build.rs.
            let ref_file = common_dir.join(reference.trim());
            if ref_file.exists() {
                println!("cargo:rerun-if-changed={}", ref_file.display());
            } else if let Some(parent) = ref_file.parent() {
                if parent.exists() {
                    println!("cargo:rerun-if-changed={}", parent.display());
                }
            }
            let packed = common_dir.join("packed-refs");
            if packed.exists() {
                println!("cargo:rerun-if-changed={}", packed.display());
            }
        }
        // Detached HEAD: HEAD itself is rewritten on every commit, so
        // watching it above already covers new commits.
    }

    emit_tracked_worktree_rerun_paths_in(repo_root);

    let sha = rev_parse_short_head_in(repo_root);
    let dirty = is_tracked_worktree_dirty_in(repo_root);
    (sha, dirty)
}

/// Emit `cargo:rerun-if-changed` for every tracked path reported by
/// `git ls-files -z` so unstaged edits (which do not touch `.git/index`)
/// immediately re-run `build.rs` and update `.dirty` build metadata.
/// Falls back to `Cargo.toml`, `Cargo.lock`, `build.rs`, and `src` when
/// `git ls-files` is unavailable (e.g. packaged `.crate` builds).
fn emit_tracked_worktree_rerun_paths_in(repo_root: &Path) {
    let Ok(output) = Command::new("git")
        .current_dir(repo_root)
        .args(["ls-files", "-z"])
        .output()
    else {
        emit_non_git_rerun_fallbacks();
        return;
    };
    if !output.status.success() || output.stdout.is_empty() {
        emit_non_git_rerun_fallbacks();
        return;
    }

    let mut emitted_any = false;
    let mut watched_missing_parents = std::collections::BTreeSet::new();
    for entry in output.stdout.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Ok(rel) = std::str::from_utf8(entry) else {
            continue;
        };
        if rel.contains('\n') || rel.contains('\r') {
            continue;
        }
        let path = repo_root.join(rel);
        if path.symlink_metadata().is_ok() {
            println!("cargo:rerun-if-changed={rel}");
            emitted_any = true;
        } else {
            // Tracked file deleted in worktree: watch its closest existing
            // parent directory (rather than a non-existent path, which would
            // force Cargo to re-run build.rs on every build) so restoring the
            // file updates the directory mtime and re-runs build.rs.
            let mut ancestor = Path::new(rel).parent();
            while let Some(dir) = ancestor {
                let dir_str = if dir.as_os_str().is_empty() {
                    "."
                } else {
                    match dir.to_str() {
                        Some(s) => s,
                        None => break,
                    }
                };
                if repo_root.join(dir_str).exists() {
                    if watched_missing_parents.insert(dir_str.to_string()) {
                        println!("cargo:rerun-if-changed={dir_str}");
                        emitted_any = true;
                    }
                    break;
                }
                ancestor = dir.parent();
            }
        }
    }

    if !emitted_any {
        emit_non_git_rerun_fallbacks();
    }
}

fn emit_non_git_rerun_fallbacks() {
    for fallback in ["Cargo.toml", "Cargo.lock", "build.rs", "src"] {
        if Path::new(fallback).exists() {
            println!("cargo:rerun-if-changed={fallback}");
        }
    }
}

/// `(git_dir, common_dir)` for `repo_root`. In a linked worktree `.git` is a
/// file (`gitdir: <main>/.git/worktrees/<name>`): HEAD and index live there,
/// refs in the common dir it names. Returns `None` when `.git` is absent or
/// points to an inaccessible directory (e.g. packaged `.crate` tarball).
fn resolve_git_dirs_in(repo_root: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = repo_root.join(".git");
    if dot_git.is_dir() {
        return Some((dot_git.clone(), dot_git));
    }
    let pointer = std::fs::read_to_string(&dot_git).ok()?;
    let raw_target = PathBuf::from(pointer.strip_prefix("gitdir:")?.trim());
    let git_dir = if raw_target.is_absolute() {
        raw_target
    } else {
        repo_root.join(raw_target)
    };
    if !git_dir.is_dir() {
        return None;
    }
    let common_dir = std::fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|rel| git_dir.join(rel.trim()))
        .unwrap_or_else(|| git_dir.clone());
    if !common_dir.is_dir() {
        return None;
    }
    Some((git_dir, common_dir))
}

fn rev_parse_short_head_in(repo_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!sha.is_empty()).then_some(sha)
}

fn is_tracked_worktree_dirty_in(repo_root: &Path) -> bool {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args([
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ])
        .output()
        .or_else(|_| {
            Command::new("git")
                .current_dir(repo_root)
                .args(["status", "--porcelain", "--untracked-files=no"])
                .output()
        });
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    !output.stdout.iter().all(u8::is_ascii_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn resolve_provenance_appends_dirty_to_forced_sha_without_double_suffixing() {
        let full_sha = "0123456789abcdef0123456789abcdef01234567";

        // Clean worktree + forced SHA stays clean.
        assert_eq!(
            resolve_provenance(Some(full_sha), Some("0123456"), false),
            (full_sha.to_string(), Some(format!("g{full_sha}")))
        );

        // Dirty worktree + clean forced SHA appends `.dirty` to both outputs.
        assert_eq!(
            resolve_provenance(Some(full_sha), Some("0123456"), true),
            (
                format!("{full_sha}.dirty"),
                Some(format!("g{full_sha}.dirty"))
            )
        );

        // Already-suffixed `.dirty` is preserved without double `.dirty`.
        assert_eq!(
            resolve_provenance(Some("abc1234.dirty"), Some("abc1234"), true),
            (
                "abc1234.dirty".to_string(),
                Some("gabc1234.dirty".to_string())
            )
        );
        assert_eq!(
            resolve_provenance(Some("abc1234.dirty"), None, false),
            (
                "abc1234.dirty".to_string(),
                Some("gabc1234.dirty".to_string())
            )
        );

        // Already-suffixed `-dirty` is preserved and normalized to SemVer `.dirty` metadata.
        assert_eq!(
            resolve_provenance(Some("abc1234-dirty"), Some("abc1234"), true),
            (
                "abc1234-dirty".to_string(),
                Some("gabc1234.dirty".to_string())
            )
        );

        // Forced `"unknown"` stays `"unknown"` with no SemVer build metadata.
        assert_eq!(
            resolve_provenance(Some("unknown"), Some("abc1234"), true),
            ("unknown".to_string(), None)
        );

        // Unforced fallback uses git HEAD + worktree dirtiness, or `"unknown"` outside git.
        assert_eq!(
            resolve_provenance(None, Some("abc1234"), false),
            ("abc1234".to_string(), Some("gabc1234".to_string()))
        );
        assert_eq!(
            resolve_provenance(None, Some("abc1234"), true),
            (
                "abc1234-dirty".to_string(),
                Some("gabc1234.dirty".to_string())
            )
        );
        assert_eq!(
            resolve_provenance(None, None, false),
            ("unknown".to_string(), None)
        );
    }

    #[test]
    fn worktree_dirtiness_evaluated_independently_and_non_git_crate_falls_back_cleanly() {
        let unique = format!(
            "selfware_build_rs_p2_9a_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        );
        let sandbox = env::temp_dir().join(unique);
        let repo = sandbox.join("repo");
        let packaged_crate = repo.join("target/package/selfware-0.0.0");
        std::fs::create_dir_all(&packaged_crate).expect("create temp dirs");

        let run_git = |args: &[&str]| {
            let status = Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .expect("spawn git");
            assert!(status.success(), "git {:?} failed", args);
        };

        run_git(&["init", "-q"]);
        run_git(&["config", "user.email", "test@selfware.local"]);
        run_git(&["config", "user.name", "Selfware Test"]);
        let tracked = repo.join("Cargo.toml");
        std::fs::write(&tracked, "[package]\nname = \"demo\"\n").expect("write tracked");
        run_git(&["add", "Cargo.toml"]);
        run_git(&["commit", "-q", "-m", "initial"]);

        // 1. Clean checkout with forced 40-char SHA stays clean.
        assert!(resolve_git_dirs_in(&repo).is_some());
        assert!(!is_tracked_worktree_dirty_in(&repo));
        let forced = "deadbeefcafebabe0123456789abcdef01234567";
        let (sha_clean, meta_clean) = resolve_provenance(
            Some(forced),
            rev_parse_short_head_in(&repo).as_deref(),
            is_tracked_worktree_dirty_in(&repo),
        );
        assert_eq!(sha_clean, forced);
        assert_eq!(
            meta_clean.as_deref(),
            Some("gdeadbeefcafebabe0123456789abcdef01234567")
        );

        // 2. Untracked file alone does not mark tracked worktree dirty.
        std::fs::write(repo.join("scratch.tmp"), "untracked").expect("write untracked");
        assert!(!is_tracked_worktree_dirty_in(&repo));

        // 3. Modifying a tracked file marks worktree dirty even when SELFWARE_GIT_SHA is forced.
        std::fs::write(&tracked, "[package]\nname = \"demo-modified\"\n").expect("modify tracked");
        assert!(is_tracked_worktree_dirty_in(&repo));
        let (sha_dirty, meta_dirty) = resolve_provenance(
            Some(forced),
            rev_parse_short_head_in(&repo).as_deref(),
            is_tracked_worktree_dirty_in(&repo),
        );
        assert_eq!(sha_dirty, format!("{forced}.dirty"));
        assert_eq!(
            meta_dirty.as_deref(),
            Some("gdeadbeefcafebabe0123456789abcdef01234567.dirty")
        );

        // 4. Packaged `.crate` directory without its own `.git` (even nested inside an outer dirty repo)
        //    falls back cleanly without inheriting outer repo dirtiness.
        assert!(resolve_git_dirs_in(&packaged_crate).is_none());
        let (pkg_head, pkg_dirty) = inspect_git_worktree_and_emit_reruns(&packaged_crate);
        assert!(pkg_head.is_none());
        assert!(!pkg_dirty);
        assert_eq!(
            resolve_provenance(Some(forced), pkg_head.as_deref(), pkg_dirty),
            (forced.to_string(), Some(format!("g{forced}")))
        );
        assert_eq!(
            resolve_provenance(None, pkg_head.as_deref(), pkg_dirty),
            ("unknown".to_string(), None)
        );

        let _ = std::fs::remove_dir_all(&sandbox);
    }
}
