//! Embed the git commit SHA (and dirty tracked-worktree state) so two builds
//! never report the same version string (HARNESS_REVIEW P2-2: a stale or
//! locally modified binary must be distinguishable from a clean tagged commit).
//!
//! Emits:
//! - `cargo:rustc-env=SELFWARE_GIT_SHA=<short sha>[-dirty]` — `"unknown"`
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
//! SHA resolution order: `SELFWARE_GIT_SHA` env var (CI/Docker builds without
//! `.git`) → `git rev-parse --short HEAD` (+ `git status --porcelain
//! --untracked-files=no` dirty detection) → `"unknown"`.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SELFWARE_GIT_SHA");

    let (git_sha_env, semver_build_meta) = match env::var("SELFWARE_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(forced) => {
            let meta = if forced == "unknown" {
                None
            } else if let Some(clean) = forced.strip_suffix("-dirty") {
                Some(format!("g{clean}.dirty"))
            } else {
                Some(format!("g{forced}"))
            };
            (forced, meta)
        }
        None => match git_provenance() {
            Some((sha, true)) => (format!("{sha}-dirty"), Some(format!("g{sha}.dirty"))),
            Some((sha, false)) => (sha.clone(), Some(format!("g{sha}"))),
            None => ("unknown".to_string(), None),
        },
    };

    println!("cargo:rustc-env=SELFWARE_GIT_SHA={git_sha_env}");

    if let Some(meta) = semver_build_meta {
        let version = env::var("CARGO_PKG_VERSION").expect("cargo always sets CARGO_PKG_VERSION");
        println!("cargo:rustc-env=CARGO_PKG_VERSION={version}+{meta}");
    }
}

/// `(short_sha, is_dirty)` of `HEAD`, wiring change-tracking first so a commit,
/// branch switch, ref update, staged index update, OR unstaged edit to any
/// tracked file in the git worktree re-runs this script.
/// `None` when not in a git checkout.
fn git_provenance() -> Option<(String, bool)> {
    let Some((git_dir, common_dir)) = resolve_git_dirs() else {
        // Packaged crate (no `.git`): watch fallback manifest/source paths so
        // Cargo does not scan unrelated build directories, and skip dirty check.
        emit_non_git_rerun_fallbacks();
        return rev_parse_short_head().map(|sha| (sha, false));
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

    emit_tracked_worktree_rerun_paths();

    let sha = rev_parse_short_head()?;
    let dirty = is_tracked_worktree_dirty();
    Some((sha, dirty))
}

/// Emit `cargo:rerun-if-changed` for every tracked path reported by
/// `git ls-files -z` so unstaged edits (which do not touch `.git/index`)
/// immediately re-run `build.rs` and update `.dirty` build metadata.
/// Falls back to `Cargo.toml`, `Cargo.lock`, `build.rs`, and `src` when
/// `git ls-files` is unavailable (e.g. packaged `.crate` builds).
fn emit_tracked_worktree_rerun_paths() {
    let Ok(output) = Command::new("git").args(["ls-files", "-z"]).output() else {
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
        let path = Path::new(rel);
        if path.symlink_metadata().is_ok() {
            println!("cargo:rerun-if-changed={rel}");
            emitted_any = true;
        } else {
            // Tracked file deleted in worktree: watch its closest existing
            // parent directory (rather than a non-existent path, which would
            // force Cargo to re-run build.rs on every build) so restoring the
            // file updates the directory mtime and re-runs build.rs.
            let mut ancestor = path.parent();
            while let Some(dir) = ancestor {
                let dir_str = if dir.as_os_str().is_empty() {
                    "."
                } else {
                    match dir.to_str() {
                        Some(s) => s,
                        None => break,
                    }
                };
                if Path::new(dir_str).exists() {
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

/// `(git_dir, common_dir)` for this checkout. In a linked worktree `.git` is
/// a file (`gitdir: <main>/.git/worktrees/<name>`): HEAD and index live there,
/// refs in the common dir it names.
fn resolve_git_dirs() -> Option<(PathBuf, PathBuf)> {
    let dot_git = Path::new(".git");
    if dot_git.is_dir() {
        return Some((dot_git.to_path_buf(), dot_git.to_path_buf()));
    }
    let pointer = std::fs::read_to_string(dot_git).ok()?;
    let git_dir = PathBuf::from(pointer.strip_prefix("gitdir:")?.trim());
    let common_dir = std::fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|rel| git_dir.join(rel.trim()))
        .unwrap_or_else(|| git_dir.clone());
    Some((git_dir, common_dir))
}

fn rev_parse_short_head() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!sha.is_empty()).then_some(sha)
}

fn is_tracked_worktree_dirty() -> bool {
    let Ok(output) = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8(output.stdout)
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}
