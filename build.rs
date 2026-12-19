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
//! `git rev-parse --short HEAD` → `"unknown"`. Worktree dirtiness — both tracked
//! modifications across the repository AND untracked build inputs under
//! `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/`, `crates/`, `formal/`,
//! `templates/`, and `scripts/playwright-bridge.js` — plus explicit container
//! build-context provenance (`SELFWARE_BUILD_CONTEXT_DIRTY` /
//! `SELFWARE_BUILD_CONTEXT_SHA256`) are evaluated independently so a dirty
//! checkout or dirty Docker build context is never disguised as a clean tagged SHA.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Pathspecs whose untracked (non-ignored) files affect the compiled binary and
/// therefore mark build provenance `.dirty` even before `git add`.
const BUILD_INPUT_PATHSPECS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "src",
    "crates",
    "formal",
    "templates",
    "scripts/playwright-bridge.js",
];

fn main() {
    println!("cargo:rerun-if-env-changed=SELFWARE_GIT_SHA");
    println!("cargo:rerun-if-env-changed=SELFWARE_BUILD_CONTEXT_DIRTY");
    println!("cargo:rerun-if-env-changed=SELFWARE_BUILD_CONTEXT_SHA256");

    let forced_sha = match env::var("SELFWARE_GIT_SHA") {
        Ok(raw) => parse_validated_git_sha_env(&raw).unwrap_or_else(|err| {
            panic!("invalid SELFWARE_GIT_SHA environment variable: {err}");
        }),
        Err(_) => None,
    };
    let context_dirty =
        parse_dirty_env_flag(env::var("SELFWARE_BUILD_CONTEXT_DIRTY").ok().as_deref());
    let context_sha256 =
        normalize_context_sha256(env::var("SELFWARE_BUILD_CONTEXT_SHA256").ok().as_deref());

    let (head_sha, worktree_dirty) = inspect_git_worktree_and_emit_reruns(Path::new("."));
    let (git_sha_env, semver_build_meta) = resolve_provenance_with_context(
        forced_sha.as_deref(),
        head_sha.as_deref(),
        worktree_dirty,
        context_dirty,
        context_sha256.as_deref(),
    );

    println!("cargo:rustc-env=SELFWARE_GIT_SHA={git_sha_env}");
    println!(
        "cargo:rustc-env=SELFWARE_BUILD_CONTEXT_SHA256={}",
        context_sha256.as_deref().unwrap_or("unknown")
    );

    if let Some(meta) = semver_build_meta {
        let version = env::var("CARGO_PKG_VERSION").expect("cargo always sets CARGO_PKG_VERSION");
        println!("cargo:rustc-env=CARGO_PKG_VERSION={version}+{meta}");
    }
}

/// Strictly validate a forced `SELFWARE_GIT_SHA` value (`P2 #19`).
///
/// Rejects any newline, carriage return, NUL, or other control character before trimming
/// so Cargo `cargo:rustc-env=` directives can never be injected, and permits only
/// `^[0-9a-fA-F]{7,40}([.-]dirty)?$` or `^unknown([.-]dirty)?$`.
fn parse_validated_git_sha_env(raw: &str) -> Result<Option<String>, String> {
    if raw.bytes().any(|b| b.is_ascii_control()) || raw.chars().any(char::is_control) {
        return Err("contains newline or control characters".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    validate_forced_git_sha(trimmed)
        .ok_or_else(|| {
            format!(
                "expected 7..=40 hex git SHA (with optional `.dirty`/`-dirty`) or `unknown[.dirty|-dirty]`, got `{trimmed}`"
            )
        })
        .map(Some)
}

fn validate_forced_git_sha(raw: &str) -> Option<String> {
    if raw.bytes().any(|b| b.is_ascii_control()) || raw.chars().any(char::is_control) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .strip_suffix(".dirty")
        .or_else(|| trimmed.strip_suffix("-dirty"))
        .unwrap_or(trimmed);
    let valid_base = base == "unknown"
        || ((7..=40).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_hexdigit()));
    valid_base.then(|| trimmed.to_string())
}

fn parse_dirty_env_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "dirty"
        )
    })
}

fn normalize_context_sha256(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.len() < 12 || trimmed.len() > 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Combine an optional forced `SELFWARE_GIT_SHA`, an optional `HEAD` short SHA,
/// and independent worktree / build-context dirtiness into
/// `(SELFWARE_GIT_SHA, Option<CARGO_PKG_VERSION build metadata>)`.
#[cfg_attr(not(test), allow(dead_code))]
fn resolve_provenance(
    forced_sha: Option<&str>,
    head_sha: Option<&str>,
    worktree_dirty: bool,
) -> (String, Option<String>) {
    resolve_provenance_with_context(forced_sha, head_sha, worktree_dirty, false, None)
}

fn resolve_provenance_with_context(
    forced_sha: Option<&str>,
    head_sha: Option<&str>,
    worktree_dirty: bool,
    context_dirty: bool,
    context_sha256: Option<&str>,
) -> (String, Option<String>) {
    let is_dirty = worktree_dirty || context_dirty;
    let short_ctx = context_sha256
        .and_then(|d| normalize_context_sha256(Some(d)))
        .map(|d| d[..12].to_string());
    let attach_ctx = |base_meta: String, dirty: bool| -> String {
        match short_ctx.as_deref() {
            Some(ctx) if dirty => format!("{base_meta}.ctx.{ctx}"),
            _ => base_meta,
        }
    };

    let validated_forced = forced_sha.and_then(validate_forced_git_sha);
    let validated_head = head_sha.and_then(validate_forced_git_sha);

    match validated_forced.as_deref() {
        Some(forced) => {
            if matches!(forced, "unknown" | "unknown.dirty" | "unknown-dirty") {
                let effective_dirty = is_dirty || forced != "unknown";
                let sha_out = if forced == "unknown-dirty" {
                    "unknown-dirty".to_string()
                } else if effective_dirty {
                    "unknown.dirty".to_string()
                } else {
                    "unknown".to_string()
                };
                let meta_out = match (effective_dirty, short_ctx.as_deref()) {
                    (true, Some(ctx)) => Some(format!("ctx.{ctx}.dirty")),
                    (true, None) => Some("dirty".to_string()),
                    (false, Some(ctx)) => Some(format!("ctx.{ctx}")),
                    (false, None) => None,
                };
                (sha_out, meta_out)
            } else if let Some(clean) = forced.strip_suffix(".dirty") {
                (
                    forced.to_string(),
                    Some(attach_ctx(format!("g{clean}.dirty"), true)),
                )
            } else if let Some(clean) = forced.strip_suffix("-dirty") {
                (
                    forced.to_string(),
                    Some(attach_ctx(format!("g{clean}.dirty"), true)),
                )
            } else if is_dirty {
                (
                    format!("{forced}.dirty"),
                    Some(attach_ctx(format!("g{forced}.dirty"), true)),
                )
            } else {
                (
                    forced.to_string(),
                    Some(attach_ctx(format!("g{forced}"), false)),
                )
            }
        }
        None => match (validated_head.as_deref(), is_dirty) {
            (Some(sha), true) => (
                format!("{sha}-dirty"),
                Some(attach_ctx(format!("g{sha}.dirty"), true)),
            ),
            (Some(sha), false) => (sha.to_string(), Some(attach_ctx(format!("g{sha}"), false))),
            (None, true) => match short_ctx.as_deref() {
                Some(ctx) => (
                    "unknown.dirty".to_string(),
                    Some(format!("ctx.{ctx}.dirty")),
                ),
                None => ("unknown.dirty".to_string(), Some("dirty".to_string())),
            },
            (None, false) => match short_ctx.as_deref() {
                Some(ctx) => ("unknown".to_string(), Some(format!("ctx.{ctx}"))),
                None => ("unknown".to_string(), None),
            },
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

    // Also watch build-input directories and untracked build-input files so adding
    // or deleting an untracked module under `src/`, `crates/`, `formal/`, or
    // `templates/` before `git add` re-runs `build.rs` and updates `.dirty`.
    emit_untracked_build_input_reruns_in(repo_root);
}

fn emit_untracked_build_input_reruns_in(repo_root: &Path) {
    let mut watched_dirs = std::collections::BTreeSet::new();
    for spec in ["src", "crates", "formal", "templates"] {
        emit_dir_tree_reruns(repo_root, Path::new(spec), &mut watched_dirs);
    }

    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    args.extend_from_slice(BUILD_INPUT_PATHSPECS);
    let Ok(output) = Command::new("git")
        .current_dir(repo_root)
        .args(&args)
        .output()
    else {
        return;
    };
    if !output.status.success() || output.stdout.is_empty() {
        return;
    }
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
        if repo_root.join(rel).symlink_metadata().is_ok() {
            println!("cargo:rerun-if-changed={rel}");
        }
    }
}

fn emit_dir_tree_reruns(
    repo_root: &Path,
    rel_dir: &Path,
    watched_dirs: &mut std::collections::BTreeSet<String>,
) {
    let full = repo_root.join(rel_dir);
    let Ok(meta) = full.symlink_metadata() else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    if let Some(rel_str) = rel_dir.to_str() {
        if !rel_str.contains('\n')
            && !rel_str.contains('\r')
            && watched_dirs.insert(rel_str.to_string())
        {
            println!("cargo:rerun-if-changed={rel_str}");
        }
    }
    let Ok(entries) = std::fs::read_dir(&full) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() && !ft.is_symlink() {
            emit_dir_tree_reruns(repo_root, &rel_dir.join(entry.file_name()), watched_dirs);
        }
    }
}

fn emit_non_git_rerun_fallbacks() {
    for fallback in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "src",
        "crates",
        "formal",
        "templates",
        "scripts/playwright-bridge.js",
    ] {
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
    // 1. Any tracked modification, staging, or deletion anywhere in the worktree.
    if git_status_has_changes(
        repo_root,
        &["status", "--porcelain", "--untracked-files=no"],
    ) {
        return true;
    }

    // 2. Any untracked (non-ignored) or modified build input under `BUILD_INPUT_PATHSPECS`
    //    (e.g. a newly created `src/foo.rs` or `formal/Spec.lean` before `git add`),
    //    scoped so unrelated untracked scratch files outside build inputs do not false-trigger.
    let mut build_input_args = vec!["status", "--porcelain", "--untracked-files=normal", "--"];
    build_input_args.extend_from_slice(BUILD_INPUT_PATHSPECS);
    git_status_has_changes(repo_root, &build_input_args)
}

fn git_status_has_changes(repo_root: &Path, status_args: &[&str]) -> bool {
    let mut no_lock_args = Vec::with_capacity(status_args.len() + 1);
    no_lock_args.push("--no-optional-locks");
    no_lock_args.extend_from_slice(status_args);

    let output = Command::new("git")
        .current_dir(repo_root)
        .args(&no_lock_args)
        .output()
        .or_else(|_| {
            Command::new("git")
                .current_dir(repo_root)
                .args(status_args)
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

        // Forced `"unknown"` stays `"unknown"` when clean, and preserves `"unknown.dirty"`
        // when dirty without a git SHA (`P2 #12`).
        assert_eq!(
            resolve_provenance(Some("unknown"), Some("abc1234"), false),
            ("unknown".to_string(), None)
        );
        assert_eq!(
            resolve_provenance(Some("unknown"), Some("abc1234"), true),
            ("unknown.dirty".to_string(), Some("dirty".to_string()))
        );
        assert_eq!(
            resolve_provenance(Some("unknown.dirty"), None, false),
            ("unknown.dirty".to_string(), Some("dirty".to_string()))
        );
        assert_eq!(
            resolve_provenance(None, None, true),
            ("unknown.dirty".to_string(), Some("dirty".to_string()))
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

        // 2. Unrelated untracked file outside build-input pathspecs does not mark worktree dirty.
        std::fs::write(repo.join("scratch.tmp"), "untracked").expect("write untracked");
        assert!(!is_tracked_worktree_dirty_in(&repo));

        // 2b. Untracked build inputs under `src/`, `crates/`, `formal/`, or `build.rs` DO mark
        //     worktree dirty even before `git add` (`P2 #7d`).
        std::fs::create_dir_all(repo.join("src")).expect("create src dir");
        let untracked_src = repo.join("src/untracked_new_mod.rs");
        std::fs::write(&untracked_src, "pub fn added_before_git_add() {}\n")
            .expect("write untracked src");
        assert!(
            is_tracked_worktree_dirty_in(&repo),
            "untracked file under src/ must mark build worktree dirty"
        );
        let (sha_untracked_src, meta_untracked_src) = resolve_provenance(
            Some(forced),
            rev_parse_short_head_in(&repo).as_deref(),
            is_tracked_worktree_dirty_in(&repo),
        );
        assert_eq!(sha_untracked_src, format!("{forced}.dirty"));
        assert_eq!(
            meta_untracked_src.as_deref(),
            Some("gdeadbeefcafebabe0123456789abcdef01234567.dirty")
        );
        std::fs::remove_file(&untracked_src).expect("remove untracked src");
        assert!(
            !is_tracked_worktree_dirty_in(&repo),
            "removing untracked src/ file restores clean build worktree"
        );

        std::fs::create_dir_all(repo.join("formal")).expect("create formal dir");
        let untracked_formal = repo.join("formal/NewProof.lean");
        std::fs::write(&untracked_formal, "-- theorem\n").expect("write untracked formal");
        assert!(
            is_tracked_worktree_dirty_in(&repo),
            "untracked file under formal/ must mark build worktree dirty"
        );
        std::fs::remove_file(&untracked_formal).expect("remove untracked formal");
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

    #[test]
    fn docker_build_context_dirty_flag_and_sha256_digest_prevent_clean_sha_spoofing() {
        assert!(parse_dirty_env_flag(Some("1")));
        assert!(parse_dirty_env_flag(Some("TRUE")));
        assert!(parse_dirty_env_flag(Some("dirty")));
        assert!(!parse_dirty_env_flag(Some("0")));
        assert!(!parse_dirty_env_flag(Some("false")));
        assert!(!parse_dirty_env_flag(None));

        let ctx_a = "9f8e7d6c5b4a3210fedcba9876543210abcdef0123456789abcdef0123456789";
        let ctx_b = "11223344556677889900aabbccddeeff00112233445566778899aabbccddeeff";

        // Inside `.dockerignore`-filtered Docker builds (`head_sha = None`, `worktree_dirty = false`),
        // `SELFWARE_BUILD_CONTEXT_DIRTY=1` marks a clean `SELFWARE_GIT_SHA` as `.dirty` and attaches
        // the short context digest so two dirty container contexts never collide.
        let (sha_a, meta_a) =
            resolve_provenance_with_context(Some("abc123456789"), None, false, true, Some(ctx_a));
        let (sha_b, meta_b) =
            resolve_provenance_with_context(Some("abc123456789"), None, false, true, Some(ctx_b));
        assert_eq!(sha_a, "abc123456789.dirty");
        assert_eq!(sha_b, "abc123456789.dirty");
        assert_eq!(
            meta_a.as_deref(),
            Some("gabc123456789.dirty.ctx.9f8e7d6c5b4a")
        );
        assert_eq!(
            meta_b.as_deref(),
            Some("gabc123456789.dirty.ctx.112233445566")
        );
        assert_ne!(meta_a, meta_b);

        // Clean Docker context preserves exact `+g<sha>` metadata without `.dirty`.
        let (clean_sha, clean_meta) =
            resolve_provenance_with_context(Some("abc123456789"), None, false, false, Some(ctx_a));
        assert_eq!(clean_sha, "abc123456789");
        assert_eq!(clean_meta.as_deref(), Some("gabc123456789"));

        // Unforced `unknown` Docker build (`docker build .`) with context digest still carries context provenance.
        let (unk_dirty_sha, unk_dirty_meta) =
            resolve_provenance_with_context(Some("unknown"), None, false, true, Some(ctx_a));
        assert_eq!(unk_dirty_sha, "unknown.dirty");
        assert_eq!(unk_dirty_meta.as_deref(), Some("ctx.9f8e7d6c5b4a.dirty"));
    }

    #[test]
    fn forced_git_sha_validator_rejects_directive_injection_and_non_hex_values() {
        assert_eq!(parse_validated_git_sha_env("   "), Ok(None));
        assert_eq!(
            parse_validated_git_sha_env("0123456"),
            Ok(Some("0123456".to_string()))
        );
        assert_eq!(
            parse_validated_git_sha_env("0123456789abcdef0123456789abcdef01234567.dirty"),
            Ok(Some(
                "0123456789abcdef0123456789abcdef01234567.dirty".to_string()
            ))
        );
        assert_eq!(
            parse_validated_git_sha_env("ABCDEF1-dirty"),
            Ok(Some("ABCDEF1-dirty".to_string()))
        );
        assert_eq!(
            parse_validated_git_sha_env("unknown"),
            Ok(Some("unknown".to_string()))
        );
        assert_eq!(
            parse_validated_git_sha_env("unknown.dirty"),
            Ok(Some("unknown.dirty".to_string()))
        );

        for invalid in [
            "abc1234\ncargo:rustc-env=LD_PRELOAD=/tmp/evil.so",
            "abc1234\rcargo:warning=injected",
            "abc1234\0evil",
            "abc123",
            "0123456789abcdef0123456789abcdef012345678",
            "abc123g",
            "v0.9.23",
            "--config=evil",
            "unknown.extra",
        ] {
            assert!(
                parse_validated_git_sha_env(invalid).is_err(),
                "expected `{invalid:?}` to be rejected by parse_validated_git_sha_env"
            );
        }
    }
}
