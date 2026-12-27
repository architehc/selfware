use anyhow::Result;

use crate::agent::Agent;
use crate::config::Config;
use crate::ui::components::{render_header, WorkshopContext};
use crate::ui::style::{Glyphs, SelfwareStyle};

use super::ONE_SHOT_CONFIRM_TIMEOUT;

/// Decode a path as git renders it in porcelain / `--name-status` output:
/// paths containing special characters are C-style quoted with backslash
/// escapes (`"a b.txt"`, octal `\ooo` for control bytes and non-ASCII).
/// Unquoted paths pass through unchanged. The improve sweep must decode,
/// or a protected path containing a space (e.g. an instruction file with a
/// space) silently dodges it (2026-09-21 follow-up review finding).
pub(crate) fn decode_git_path(text: &str) -> String {
    let Some(inner) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return text.to_string();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b != b'\\' {
            out.push(b);
            i += 1;
            continue;
        }
        i += 1; // consume the backslash
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'v' => out.push(0x0b),
            b'?' => out.push(b'?'),
            oct @ b'0'..=b'7' => {
                // Up to three octal digits, the way git renders non-ASCII
                // and control bytes.
                let mut val = u32::from(oct - b'0');
                let mut consumed = 1;
                while consumed < 3 && i + 1 < bytes.len() && (b'0'..=b'7').contains(&bytes[i + 1]) {
                    i += 1;
                    val = val * 8 + u32::from(bytes[i] - b'0');
                    consumed += 1;
                }
                out.push(val as u8);
            }
            other => {
                out.push(b'\\');
                out.push(other);
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse `git status --porcelain` stdout into the working-tree paths it
/// reports (tracked modifications AND untracked files). Rename entries
/// (`R  orig -> new`) yield BOTH the source and the destination: renaming a
/// protected path to an unprotected name is still a modification of the
/// protected path, so the source must be swept too (2026-09-21 follow-up
/// review finding). Paths are decoded from git's C-style quoting. Kept pure
/// so the improve gate's protected-path sweep is unit-testable without a
/// real repository.
pub(crate) fn porcelain_paths(stdout: &[u8]) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(stdout).lines() {
        // Porcelain lines are `XY <path>` (path starts at byte 3).
        let Some(p) = line.get(3..) else { continue };
        if p.is_empty() {
            continue;
        }
        match p.split_once(" -> ") {
            Some((src, dest)) => {
                out.push(std::path::PathBuf::from(decode_git_path(src)));
                out.push(std::path::PathBuf::from(decode_git_path(dest)));
            }
            None => out.push(std::path::PathBuf::from(decode_git_path(p))),
        }
    }
    out
}

/// Parse `git diff --name-status --no-renames` stdout into the paths it
/// touches. Every status line is `<status>\t<path>` and deletions are listed
/// like any other change; `--no-renames` renders a rename as a delete + add
/// pair so BOTH the original and the new path appear in the sweep. Paths are
/// decoded from git's C-style quoting.
pub(crate) fn diff_name_status_paths(stdout: &[u8]) -> Vec<std::path::PathBuf> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| {
            let path = line.rsplit_once('\t').map(|(_, p)| p).unwrap_or(line);
            let path = path.trim();
            if path.is_empty() {
                None
            } else {
                Some(std::path::PathBuf::from(decode_git_path(path)))
            }
        })
        .collect()
}

/// The repository's current HEAD sha, or `None` when the checkout is not a
/// git repo or has an unborn HEAD. Used by the improve gate to sweep
/// changes the agent COMMITTED (they vanish from `git status --porcelain`).
pub(crate) async fn current_head_sha(project_root: &std::path::Path) -> Option<String> {
    let mut cmd = crate::safety::git_exec::git_command_async(
        project_root,
        crate::safety::git_exec::GitScope::Internal,
    );
    cmd.args(["rev-parse", "HEAD"]);
    let output = cmd.output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&output.stdout);
    let sha = sha.trim();
    if sha.is_empty() {
        None
    } else {
        Some(sha.to_string())
    }
}

/// Tail of a failed gate's output (the full `cargo clippy` stderr on a big
/// tree is hundreds of lines; the CLI message only needs the end).
pub(crate) fn gate_failure_tail(stderr: &[u8], max_lines: usize) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines.len().saturating_sub(max_lines);
    lines[tail..].join("\n")
}

/// Spawn a gate command with a SANITIZED environment and process-group
/// isolation, and wait for it with a deadline.
///
/// Sanitization: gate children run project-controlled code and must never
/// inherit the operator's credentials (`SELFWARE_API_KEY`, exported tokens),
/// exactly like the evolution daemon's cargo commands. The sanitizer is
/// applied BEFORE any task-specific env so the allowlist survives.
///
/// Timeout: the child is spawned in its own process group (`process_group(0)`)
/// and the WHOLE group — cargo plus its rustc/test grandchildren — is
/// SIGKILLed when the deadline passes; `kill_on_drop` kills the direct child
/// and the tokio runtime's SIGCHLD handler reaps the zombie, so a 600s gate
/// cannot leak subprocesses (2026-09-21 follow-up review finding).
pub(crate) async fn run_gate_command(
    program: &str,
    args: &[&str],
    project_root: &std::path::Path,
    within: std::time::Duration,
) -> anyhow::Result<std::process::Output> {
    run_gate_command_with_env(program, args, &[], project_root, within).await
}

fn finalize_improve_gate_guard(
    pg_guard: &mut crate::tools::process_guard::ProcessGroupGuard,
    program: &str,
    args: &[&str],
) -> anyhow::Result<()> {
    if pg_guard.has_active_job_processes_after_grace(std::time::Duration::from_millis(150)) {
        let _ = pg_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
        pg_guard.kill();
        anyhow::bail!(
            "'{program} {}' left lingering descendant processes or unverified job accounting after exit; process tree terminated",
            args.join(" ")
        );
    }
    pg_guard.disarm();
    Ok(())
}

pub(crate) async fn run_gate_command_with_env(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &std::ffi::OsStr)],
    project_root: &std::path::Path,
    within: std::time::Duration,
) -> anyhow::Result<std::process::Output> {
    // git runs after the agent had the repository to itself: its
    // `.git/config` may now name an fsmonitor, filter or textconv program.
    // The hardened spawn (`safety::git_exec`) neutralises them.
    let mut cmd = if program == "git" {
        crate::safety::git_exec::git_command_async(
            project_root,
            crate::safety::git_exec::GitScope::Internal,
        )
    } else {
        let mut cmd = tokio::process::Command::new(program);
        crate::safety::process_env::sanitize_command_env(&mut cmd);
        crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
        crate::tools::apply_offline_child_env(&mut cmd);
        cmd
    };
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.args(args)
        .current_dir(project_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("'{program} {}' failed to spawn: {e}", args.join(" ")))?;
    // Attach direct OS handle to Windows Job Object / verify Unix PGID fail-closed.
    // A dropped future (Ctrl-C of the gate) also kills the whole group/job.
    let mut pg_guard =
        match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
            Ok(guard) => guard,
            Err(e) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                anyhow::bail!(
                    "'{program} {}' failed process containment setup: {e}",
                    args.join(" ")
                );
            }
        };

    let wait_res = tokio::time::timeout(
        within,
        crate::tools::process_guard::wait_with_output_without_reaping(&mut child),
    )
    .await;

    match wait_res {
        Ok(Ok(output)) => {
            finalize_improve_gate_guard(&mut pg_guard, program, args)?;
            Ok(output)
        }
        Ok(Err(e)) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
            anyhow::bail!("'{program} {}' failed to run: {e}", args.join(" "))
        }
        Err(_) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
            anyhow::bail!(
                "'{program} {}' timed out after {}s — the process group was terminated",
                args.join(" "),
                within.as_secs()
            )
        }
    }
}

/// Pre-commit-style gate for `selfware improve`: the same checks the repo's
/// pre-commit hook enforces — `cargo fmt --check`, `cargo clippy --all-targets
/// -- -D warnings`, `cargo test --lib` — plus a protected-path sweep of the
/// working tree that covers UNCOMMITTED/untracked changes (`git status
/// --porcelain`) AND changes the agent COMMITTED since `pre_run_head` (`git
/// diff` against that tree — committed edits no longer appear in porcelain).
/// `improve` runs the agent on the LIVE checkout with no sandbox (2026-09-21
/// review, critical), so an Ok from the agent only means "task finished"; a
/// success claim is only printed after every check actually ran and passed
/// here, mirroring what the evolution daemon's candidate evaluation enforces
/// in its shadow worktree.
///
/// Returns Ok(()) only when every check ran and passed; otherwise the failing
/// gate's output.
pub(crate) async fn run_improvement_gates(
    project_root: &std::path::Path,
    pre_run_head: Option<&str>,
) -> anyhow::Result<()> {
    use std::time::Duration;

    async fn run_cargo_gate(
        project_root: &std::path::Path,
        args: &[&str],
        within: Duration,
    ) -> anyhow::Result<()> {
        let output = run_gate_command("cargo", args, project_root, within).await?;
        if !output.status.success() {
            let tail = gate_failure_tail(&output.stderr, 40);
            let tail = if tail.trim().is_empty() {
                String::from_utf8_lossy(&output.stdout).trim().to_string()
            } else {
                tail
            };
            anyhow::bail!(
                "'cargo {}' failed ({}):\n{}",
                args.join(" "),
                output.status,
                tail.trim()
            );
        }
        Ok(())
    }

    run_cargo_gate(
        project_root,
        &["fmt", "--", "--check"],
        Duration::from_secs(120),
    )
    .await?;
    run_cargo_gate(
        project_root,
        &["clippy", "--all-targets", "--", "-D", "warnings"],
        Duration::from_secs(300),
    )
    .await?;
    run_cargo_gate(project_root, &["test", "--lib"], Duration::from_secs(600)).await?;

    // Protected-path sweep #1: uncommitted / untracked working-tree changes.
    // `--untracked-files=all` enumerates untracked FILES; the default would
    // collapse an untracked directory to a single `?? newdir/` line, hiding
    // e.g. `newdir/AGENTS.md` from the sweep (2026-09-21 follow-up finding).
    let status = run_gate_command(
        "git",
        &["status", "--porcelain", "--untracked-files=all"],
        project_root,
        Duration::from_secs(30),
    )
    .await?;
    if !status.status.success() {
        anyhow::bail!("git status failed ({})", status.status);
    }
    let mut dirtied = porcelain_paths(&status.stdout);

    // Protected-path sweep #2: changes the agent COMMITTED during the run —
    // those no longer appear in `git status --porcelain`. A diff against the
    // pre-run HEAD tree captures them; an unborn/absent HEAD falls back to
    // the porcelain sweep alone.
    if let Some(head) = pre_run_head {
        let diff = run_gate_command(
            "git",
            &["diff", "--name-status", "--no-renames", head],
            project_root,
            Duration::from_secs(30),
        )
        .await?;
        if !diff.status.success() {
            anyhow::bail!("git diff against the pre-run HEAD failed ({})", diff.status);
        }
        dirtied.extend(diff_name_status_paths(&diff.stdout));
    }

    let touched: Vec<_> = dirtied
        .into_iter()
        .filter(|p| crate::evolution::is_protected(p))
        .collect();
    if let Some(p) = touched.first() {
        anyhow::bail!(
            "the agent modified protected path '{}' — the change is refused",
            p.display()
        );
    }

    // Protected-path sweep #3: refuse nested git repositories (`<subdir>/.git`)
    // created during the run. `git status --porcelain --untracked-files=all`
    // collapses an untracked directory containing `.git` to `?? <subdir>/`,
    // which would hide `<subdir>/AGENTS.md` or other protected paths inside it.
    match scan_embedded_git_repositories(project_root) {
        Ok(embedded) => {
            if let Some(first) = embedded.first() {
                anyhow::bail!(
                    "the agent created or left an embedded git repository at '{}' — nested repositories are refused",
                    first.display()
                );
            }
        }
        Err(err) => {
            anyhow::bail!("{err}");
        }
    }

    // Protected-path sweep #4: refuse `assume-unchanged` or `skip-worktree`
    // index flags set during the run, which hide working-tree mutations from
    // `git status --porcelain` and `git diff`.
    let index_flags_out = run_gate_command(
        "git",
        &["ls-files", "-v", "-z"],
        project_root,
        Duration::from_secs(30),
    )
    .await?;
    if !index_flags_out.status.success() {
        anyhow::bail!("git ls-files -v -z failed ({})", index_flags_out.status);
    }
    match parse_hidden_index_flags_nul_list(&index_flags_out.stdout) {
        Ok(flagged) => {
            if let Some((tag, path)) = flagged.first() {
                anyhow::bail!(
                    "the agent set hidden git index flag ({}) on '{}' — assume-unchanged and skip-worktree flags are refused",
                    describe_hidden_index_flag(*tag),
                    path.display()
                );
            }
        }
        Err(err) => anyhow::bail!("{err}"),
    }
    Ok(())
}

/// Parse `git ls-files --others --exclude-standard -z` stdout: the NUL-
/// separated list of non-ignored untracked files, relative to the repo root.
/// Pure so the rollback's untracked bookkeeping is unit-testable.
pub(crate) fn parse_untracked_nul_list(stdout: &[u8]) -> Vec<std::path::PathBuf> {
    String::from_utf8_lossy(stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .collect()
}

/// Untracked files present AFTER a run but not BEFORE it — what the agent
/// created. The rollback removes exactly these (and only these).
pub(crate) fn untracked_created_during_run(
    before: &[std::path::PathBuf],
    after: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let before: std::collections::BTreeSet<&std::path::Path> =
        before.iter().map(|p| p.as_path()).collect();
    let mut created: Vec<std::path::PathBuf> = after
        .iter()
        .filter(|p| !before.contains(p.as_path()))
        .cloned()
        .collect();
    created.sort();
    created.dedup();
    created
}

/// Pre-existing untracked files the agent deleted during the run. Their
/// content was never captured, so the rollback can only report them.
pub(crate) fn untracked_removed_during_run(
    before: &[std::path::PathBuf],
    after: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let after: std::collections::BTreeSet<&std::path::Path> =
        after.iter().map(|p| p.as_path()).collect();
    let mut removed: Vec<std::path::PathBuf> = before
        .iter()
        .filter(|p| !after.contains(p.as_path()))
        .cloned()
        .collect();
    removed.sort();
    removed.dedup();
    removed
}

/// True when `rel_path` is a real workspace file rather than git metadata,
/// cargo's `target/` build directory, or `.selfware/` internal runtime state.
pub(crate) fn is_workspace_improvement_path(rel_path: &std::path::Path) -> bool {
    let mut comps = rel_path.components();
    let Some(first) = comps.next() else {
        return false;
    };
    !matches!(
        first,
        std::path::Component::Normal(seg)
            if seg == ".git" || seg == ".selfware" || seg == "target"
    )
}

fn is_git_metadata_path(rel_path: &std::path::Path) -> bool {
    let Some(first) = rel_path.components().next() else {
        return true;
    };
    matches!(first, std::path::Component::Normal(seg) if seg == ".git")
}

fn is_selfware_dir_path(rel_path: &std::path::Path) -> bool {
    matches!(
        rel_path.components().next(),
        Some(std::path::Component::Normal(seg)) if seg == ".selfware"
    )
}

fn is_target_dir_path(rel_path: &std::path::Path) -> bool {
    matches!(
        rel_path.components().next(),
        Some(std::path::Component::Normal(seg)) if seg == "target"
    )
}

fn is_snapshot_cap_exceeded_error(err: &str) -> bool {
    err.contains("single-file snapshot limit")
        || err.contains("file snapshot limit")
        || err.contains("total snapshot limit")
}

/// Compute a deterministic SHA-256 content+kind+mode digest for a workspace file
/// without following symlinks.
fn compute_workspace_entry_digest(full_path: &std::path::Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let meta = std::fs::symlink_metadata(full_path).ok()?;
    let mut hasher = Sha256::new();
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(full_path).ok()?;
        hasher.update(b"symlink:");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            hasher.update(target.as_os_str().as_bytes());
        }
        #[cfg(not(unix))]
        {
            hasher.update(target.to_string_lossy().as_bytes());
        }
        return Some(hex::encode(hasher.finalize()));
    }
    if !meta.is_file() {
        return None;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(nix::libc::O_NOFOLLOW);
    }
    let mut file = opts.open(full_path).ok()?;
    let fmeta = file.metadata().ok()?;
    if !fmeta.is_file() {
        return None;
    }
    hasher.update(b"file:");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Include full 0o7777 permission bits (rwx + setuid/setgid/sticky) so
        // `chmod +x`, `chmod u+s`, `chmod g+s`, or `chmod +t` counts as a mutation.
        let mode_bits = (fmeta.permissions().mode() & 0o7777) as u16;
        hasher.update(mode_bits.to_le_bytes());
    }
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex::encode(hasher.finalize()))
}

fn collect_untracked_workspace_digests(
    project_root: &std::path::Path,
    untracked_paths: &[std::path::PathBuf],
) -> std::collections::BTreeMap<std::path::PathBuf, String> {
    let mut out = std::collections::BTreeMap::new();
    for rel in untracked_paths {
        let Ok(norm_rel) = normalize_rel_workspace_path(rel) else {
            continue;
        };
        if !is_workspace_improvement_path(&norm_rel) {
            continue;
        }
        let full = project_root.join(&norm_rel);
        if let Ok(meta) = std::fs::symlink_metadata(&full) {
            if meta.file_type().is_dir() {
                for entry in walkdir::WalkDir::new(&full)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
                    if entry.depth() == 0 {
                        continue;
                    }
                    if let Ok(child_rel) = entry.path().strip_prefix(project_root) {
                        if let Some(digest) = compute_workspace_entry_digest(entry.path()) {
                            out.insert(child_rel.to_path_buf(), digest);
                        }
                    }
                }
                continue;
            }
        }
        if let Some(digest) = compute_workspace_entry_digest(&full) {
            out.insert(norm_rel, digest);
        }
    }
    out
}

const MAX_SNAPSHOT_OPERATOR_FILES: usize = 1024;
const MAX_SNAPSHOT_OPERATOR_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SINGLE_SNAPSHOT_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EXCLUDED_DIR_INVENTORY_ENTRIES: usize = 16_384;
const MAX_EXCLUDED_HASH_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshottedWorkspaceFile {
    pub(crate) bytes: Vec<u8>,
    pub(crate) unix_mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExcludedEntryState {
    pub(crate) byte_len: Option<u64>,
    pub(crate) digest: String,
}

/// Compute a SHA-256 content+kind+full-mode digest for a non-byte-snapshotted
/// excluded entry (`target/` or over-cap `.selfware/`) within `remaining_hash_bytes`.
///
/// Never falls back to metadata-only (`len`/`mtime`/`mode`) comparison: if an entry
/// is a special file, unreadable, or exceeds `remaining_hash_bytes`, returns `None`
/// so the caller marks `excluded_inventory_complete = false` (or detects mutation).
fn compute_excluded_entry_state(
    full_path: &std::path::Path,
    remaining_hash_bytes: &mut u64,
) -> Option<ExcludedEntryState> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let meta = std::fs::symlink_metadata(full_path).ok()?;
    if meta.file_type().is_dir() {
        return None;
    }
    let mut hasher = Sha256::new();
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(full_path).ok()?;
        hasher.update(b"symlink:");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            hasher.update(target.as_os_str().as_bytes());
        }
        #[cfg(not(unix))]
        {
            hasher.update(target.to_string_lossy().as_bytes());
        }
        return Some(ExcludedEntryState {
            byte_len: None,
            digest: hex::encode(hasher.finalize()),
        });
    }
    if !meta.file_type().is_file() || meta.len() > *remaining_hash_bytes {
        return None;
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(nix::libc::O_NOFOLLOW);
    }
    let mut file = opts.open(full_path).ok()?;
    let fmeta = file.metadata().ok()?;
    if !fmeta.is_file() || fmeta.len() > *remaining_hash_bytes {
        return None;
    }

    hasher.update(b"file:");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fmeta.permissions().mode() & 0o7777;
        hasher.update(mode.to_le_bytes());
    }
    #[cfg(not(unix))]
    {
        hasher.update(0o600u32.to_le_bytes());
    }

    let mut hashed = 0u64;
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hashed = hashed.checked_add(n as u64)?;
        if hashed > *remaining_hash_bytes {
            return None;
        }
        hasher.update(&buf[..n]);
    }
    *remaining_hash_bytes -= hashed;
    Some(ExcludedEntryState {
        byte_len: Some(hashed),
        digest: hex::encode(hasher.finalize()),
    })
}

pub(crate) fn normalize_rel_workspace_path(
    rel: &std::path::Path,
) -> std::result::Result<std::path::PathBuf, String> {
    let mut out = std::path::PathBuf::new();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => out.push(seg),
            std::path::Component::CurDir => {}
            _ => {
                return Err(format!(
                    "non-normal workspace path component in '{}'",
                    rel.display()
                ));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err("empty workspace relative path".to_string());
    }
    Ok(out)
}

/// Scan the workspace (without following symlinks, skipping root `.git` and
/// cargo's top-level `target/` build cache) for nested `.git` entries
/// (`<subdir>/.git` directory, gitdir file, or symlink). Fails closed if any
/// scanned directory cannot be read.
pub(crate) fn scan_embedded_git_repositories(
    project_root: &std::path::Path,
) -> std::result::Result<Vec<std::path::PathBuf>, String> {
    let mut found = Vec::new();
    let mut it = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter();
    while let Some(res) = it.next() {
        let entry =
            res.map_err(|e| format!("cannot scan workspace for embedded git repositories: {e}"))?;
        if entry.depth() == 0 {
            continue;
        }
        if entry.depth() == 1 {
            let name = entry.file_name();
            if name == ".git" || name == "target" {
                if entry.file_type().is_dir() {
                    it.skip_current_dir();
                }
                continue;
            }
        }
        if entry.depth() >= 2 && entry.file_name() == ".git" {
            if let Some(parent) = entry.path().parent() {
                if let Ok(rel_parent) = parent.strip_prefix(project_root) {
                    if let Ok(norm) = normalize_rel_workspace_path(rel_parent) {
                        found.push(norm);
                    }
                }
            }
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// Parse `git ls-files --stage -z` output into `(tracked_files, gitlink_submodules)`.
pub(crate) fn parse_staged_nul_list(
    stdout: &[u8],
) -> (
    std::collections::BTreeSet<std::path::PathBuf>,
    Vec<std::path::PathBuf>,
) {
    let mut tracked = std::collections::BTreeSet::new();
    let mut gitlinks = Vec::new();
    for rec in String::from_utf8_lossy(stdout).split('\0') {
        if rec.is_empty() {
            continue;
        }
        let Some((meta, raw_path)) = rec.split_once('\t') else {
            continue;
        };
        let Ok(norm_path) = normalize_rel_workspace_path(std::path::Path::new(raw_path)) else {
            continue;
        };
        if meta.starts_with("160000 ") {
            gitlinks.push(norm_path.clone());
        }
        tracked.insert(norm_path);
    }
    gitlinks.sort();
    gitlinks.dedup();
    (tracked, gitlinks)
}

fn describe_hidden_index_flag(tag: char) -> &'static str {
    match tag {
        's' => "assume-unchanged+skip-worktree",
        'S' => "skip-worktree",
        _ => "assume-unchanged",
    }
}

/// Parse `git ls-files -v -z` output and return any tracked entries carrying
/// `assume-unchanged` (lowercase ASCII tag: `'h' | 'c' | 'm' | 'r' | 'k' | 's'`)
/// or `skip-worktree` (`'S' | 's'`) flags. Fails closed on malformed records.
pub(crate) fn parse_hidden_index_flags_nul_list(
    stdout: &[u8],
) -> std::result::Result<Vec<(char, std::path::PathBuf)>, String> {
    let mut flagged = Vec::new();
    for rec in stdout.split(|&b| b == 0) {
        if rec.is_empty() {
            continue;
        }
        let rec_str = String::from_utf8_lossy(rec);
        let mut chars = rec_str.chars();
        let Some(tag) = chars.next() else {
            continue;
        };
        if chars.next() != Some(' ') {
            return Err(format!("malformed `git ls-files -v -z` record '{rec_str}'"));
        }
        let raw_path = chars.as_str();
        let norm_path = normalize_rel_workspace_path(std::path::Path::new(raw_path))?;
        if tag.is_ascii_lowercase() || tag == 'S' {
            flagged.push((tag, norm_path));
        }
    }
    flagged.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    flagged.dedup_by(|a, b| a.1 == b.1 && a.0 == b.0);
    Ok(flagged)
}

fn read_regular_workspace_file_nofollow(
    project_root: &std::path::Path,
    rel_path: &std::path::Path,
    total_files: &mut usize,
    total_bytes: &mut u64,
) -> std::result::Result<(std::path::PathBuf, SnapshottedWorkspaceFile), String> {
    use std::io::Read;

    let norm = normalize_rel_workspace_path(rel_path)?;
    let mut cur = project_root.to_path_buf();
    if let Some(parent) = norm.parent() {
        for comp in parent.components() {
            let std::path::Component::Normal(seg) = comp else {
                return Err(format!(
                    "non-normal ancestor component in '{}'",
                    norm.display()
                ));
            };
            cur.push(seg);
            let anc_meta = std::fs::symlink_metadata(&cur).map_err(|e| {
                format!(
                    "cannot inspect workspace directory '{}' for '{}': {e}",
                    cur.display(),
                    norm.display()
                )
            })?;
            if anc_meta.file_type().is_symlink() || !anc_meta.is_dir() {
                return Err(format!(
                    "workspace ancestor '{}' of '{}' is a symlink or non-directory",
                    cur.display(),
                    norm.display()
                ));
            }
        }
    }

    let full = project_root.join(&norm);
    let meta = std::fs::symlink_metadata(&full)
        .map_err(|e| format!("cannot stat workspace path '{}': {e}", norm.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "workspace path '{}' is a symlink and cannot be byte-snapshotted",
            norm.display()
        ));
    }
    if meta.file_type().is_dir() {
        return Err(format!(
            "workspace path '{}' is a directory (collapsed or embedded repository) whose bytes cannot be snapshotted",
            norm.display()
        ));
    }
    if !meta.file_type().is_file() {
        return Err(format!(
            "workspace path '{}' is not a regular file",
            norm.display()
        ));
    }
    if meta.len() > MAX_SINGLE_SNAPSHOT_FILE_BYTES {
        return Err(format!(
            "workspace file '{}' ({} bytes) exceeds {} MiB single-file snapshot limit",
            norm.display(),
            meta.len(),
            MAX_SINGLE_SNAPSHOT_FILE_BYTES / (1024 * 1024)
        ));
    }
    if *total_files >= MAX_SNAPSHOT_OPERATOR_FILES {
        return Err(format!(
            "pre-run untracked/ignored operator files exceed {} file snapshot limit at '{}'",
            MAX_SNAPSHOT_OPERATOR_FILES,
            norm.display()
        ));
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(nix::libc::O_NOFOLLOW);
    }
    let file = opts
        .open(&full)
        .map_err(|e| format!("cannot open workspace file '{}': {e}", norm.display()))?;
    let fmeta = file
        .metadata()
        .map_err(|e| format!("cannot fstat workspace file '{}': {e}", norm.display()))?;
    if !fmeta.is_file() {
        return Err(format!(
            "workspace path '{}' changed to non-regular file during snapshot",
            norm.display()
        ));
    }

    let mut bytes = Vec::with_capacity(fmeta.len().min(64 * 1024) as usize);
    file.take(MAX_SINGLE_SNAPSHOT_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read workspace file '{}': {e}", norm.display()))?;
    if bytes.len() as u64 > MAX_SINGLE_SNAPSHOT_FILE_BYTES {
        return Err(format!(
            "workspace file '{}' grew past {} MiB single-file snapshot limit",
            norm.display(),
            MAX_SINGLE_SNAPSHOT_FILE_BYTES / (1024 * 1024)
        ));
    }
    let new_total = total_bytes.saturating_add(bytes.len() as u64);
    if new_total > MAX_SNAPSHOT_OPERATOR_BYTES {
        return Err(format!(
            "pre-run untracked/ignored operator files exceed {} MiB total snapshot limit at '{}'",
            MAX_SNAPSHOT_OPERATOR_BYTES / (1024 * 1024),
            norm.display()
        ));
    }

    *total_files += 1;
    *total_bytes = new_total;

    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt;
        fmeta.permissions().mode()
    };
    #[cfg(not(unix))]
    let unix_mode = 0o600;

    Ok((norm, SnapshottedWorkspaceFile { bytes, unix_mode }))
}

fn collect_fallback_workspace_digests(
    project_root: &std::path::Path,
) -> std::collections::BTreeMap<std::path::PathBuf, String> {
    let mut out = std::collections::BTreeMap::new();
    let walker = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            entry
                .path()
                .strip_prefix(project_root)
                .ok()
                .is_some_and(is_workspace_improvement_path)
        });
    for entry in walker.flatten() {
        if entry.depth() == 0 {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(project_root) else {
            continue;
        };
        if !is_workspace_improvement_path(rel) {
            continue;
        }
        if let Some(digest) = compute_workspace_entry_digest(entry.path()) {
            out.insert(rel.to_path_buf(), digest);
        }
    }
    out
}

/// Pre-run capture of the live checkout, so a failed `improve` cycle can
/// restore exactly the state the agent started from. `improve` runs on the
/// live checkout (no daemon-style worktree isolation — see the follow-up
/// note), so without this a gate failure or agent error left broken /
/// policy-violating edits dirty in the working tree with no rollback
/// (2026-09-21 follow-up review, W1a).
#[derive(Debug, Clone)]
pub(crate) struct ImproveTreeSnapshot {
    /// Result of `git stash create`: a DANGLING commit (never written to a
    /// ref, so history is not polluted) whose root tree IS the pre-run
    /// worktree state (`<stash>^2` is the index commit). `None` when nothing
    /// tracked was dirty.
    pub(crate) tracked_stash: Option<String>,
    /// Result of `git write-tree`: exact pre-run staged index tree SHA so
    /// rollback preserves partially staged hunks and staged new files instead
    /// of flattening the index to the worktree tree.
    pub(crate) pre_run_index_tree: Option<String>,
    /// HEAD at snapshot time: the fallback restore source when no stash was
    /// created (a clean pre-run tree), and the baseline for counting commits
    /// the agent left behind.
    pub(crate) pre_run_head: Option<String>,
    /// Tracked paths carrying `--assume-unchanged` or `--skip-worktree` flags
    /// (`git ls-files -v -z`), which `git status` and `git stash create` omit.
    pub(crate) hidden_index_flag_paths: Vec<std::path::PathBuf>,
    /// Non-ignored untracked files present before the run.
    pub(crate) untracked_before: Vec<std::path::PathBuf>,
    /// Ignored untracked files and directory roots (`git ls-files --others -i --exclude-standard --directory`)
    /// present before the run, so an agent edit to `.gitignore` can never expose pre-existing
    /// ignored operator files as "newly created" and delete them during rollback.
    pub(crate) ignored_before: Vec<std::path::PathBuf>,
    /// Every working-tree path porcelain reported at snapshot time, so the
    /// post-rollback protected-path sweep can ignore the operator's own
    /// pre-existing dirty files (restored faithfully, not agent damage).
    pub(crate) pre_run_dirty: Vec<std::path::PathBuf>,
    /// Content digests of pre-existing workspace untracked files, so edits to
    /// an already-untracked file are detected accurately while an untouched
    /// pre-run dirty/untracked file is not misreported as a new mutation.
    pub(crate) untracked_digests_before: std::collections::BTreeMap<std::path::PathBuf, String>,
    /// Full workspace file digests used only when neither `tracked_stash` nor
    /// `pre_run_head` is available (unborn git repository or non-git directory).
    pub(crate) fallback_digests_before:
        Option<std::collections::BTreeMap<std::path::PathBuf, String>>,
    /// Complete pre-run tracked file inventory (`git ls-files --stage -z`), so
    /// collapsed-directory cleanup during rollback never deletes tracked files.
    pub(crate) tracked_files_before: std::collections::BTreeSet<std::path::PathBuf>,
    /// Exact raw bytes + permission mode of every pre-existing workspace and
    /// `.selfware/` untracked file, restored byte-for-byte on rollback if
    /// modified, deleted, or replaced during a failed run.
    pub(crate) untracked_bytes_before:
        std::collections::BTreeMap<std::path::PathBuf, SnapshottedWorkspaceFile>,
    /// Exact raw bytes + permission mode of every pre-existing `.gitignore`-ignored
    /// workspace and `.selfware/` file (excluding `.git/` and `target/`), restored
    /// byte-for-byte on rollback.
    pub(crate) ignored_bytes_before:
        std::collections::BTreeMap<std::path::PathBuf, SnapshottedWorkspaceFile>,
    /// Pre-existing ignored workspace and `.selfware/` directory paths (including
    /// empty ones) so rollback never prunes pre-existing directories.
    pub(crate) ignored_dirs_before: std::collections::BTreeSet<std::path::PathBuf>,
    /// Pre-existing directory paths under `.selfware/` and `target/` (whether
    /// untracked, ignored, or empty).
    pub(crate) excluded_dirs_before: std::collections::BTreeSet<std::path::PathBuf>,
    /// Pre-run SHA-256 content+kind+mode digest inventory of un-snapshotted
    /// pre-existing files under `target/` (and any `.selfware/` files exceeding
    /// byte-snapshot caps), verified on rollback so deletions or in-place
    /// rewrites (even preserving length, mtime, and mode) never falsely report
    /// `rollback.is_complete() == true`.
    pub(crate) excluded_file_states_before:
        std::collections::BTreeMap<std::path::PathBuf, ExcludedEntryState>,
    /// True when every pre-existing `.selfware/` file fit within byte-snapshot caps.
    pub(crate) selfware_bytes_complete: bool,
    /// True when the pre-run `.selfware/` and `target/` SHA-256 inventory scan
    /// completed within `MAX_EXCLUDED_DIR_INVENTORY_ENTRIES` and
    /// `MAX_EXCLUDED_HASH_BYTES` with 0 read errors.
    pub(crate) excluded_inventory_complete: bool,
    /// Embedded git repositories or gitlink submodules (`<subdir>/.git` or mode `160000`)
    /// present before the run. Any non-empty entry blocks `improve` fail-closed because
    /// `git stash create` does not capture nested repository working trees.
    pub(crate) embedded_repos_before: Vec<std::path::PathBuf>,
    /// Specific failure message when byte-snapshotting, index-flag checking, or
    /// embedded-repo scanning fails.
    pub(crate) operator_snapshot_error: Option<String>,
    /// True only when pre-run `git stash create`, `git write-tree` (when `HEAD`
    /// exists), `git ls-files -v -z` (with zero hidden index flags), and
    /// `git status --porcelain` all succeeded cleanly.
    pub(crate) tracked_snapshot_valid: bool,
    /// True only when pre-run `git ls-files --stage -z` exited 0.
    pub(crate) tracked_files_snapshot_valid: bool,
    /// True only when pre-run `git ls-files --others --exclude-standard -z` exited 0.
    /// Prevents `rollback_improve_tree` from treating a failed pre-run untracked scan
    /// as empty and deleting the operator's pre-existing untracked files.
    pub(crate) untracked_snapshot_valid: bool,
    /// True only when every pre-existing workspace untracked file was byte-snapshotted
    /// as a regular non-symlink file within bounded memory caps.
    pub(crate) untracked_bytes_snapshot_valid: bool,
    /// True only when pre-run `git ls-files --others -i --exclude-standard --directory -z` exited 0.
    /// Prevents `.gitignore` edits during a run from causing pre-existing ignored operator files
    /// to be misclassified as newly created and deleted on rollback.
    pub(crate) ignored_snapshot_valid: bool,
    /// True only when every pre-existing non-internal ignored workspace file was
    /// byte-snapshotted as a regular non-symlink file within bounded memory caps.
    pub(crate) ignored_bytes_snapshot_valid: bool,
    /// True only when pre-run `git status --porcelain --untracked-files=all` exited 0.
    pub(crate) porcelain_snapshot_valid: bool,
    /// True only when the workspace embedded-git-repository scan completed with 0 read errors.
    pub(crate) embedded_repos_scan_valid: bool,
}

impl ImproveTreeSnapshot {
    pub(crate) fn is_rollback_safe(&self) -> bool {
        self.pre_run_head.is_some()
            && self.tracked_snapshot_valid
            && self.hidden_index_flag_paths.is_empty()
            && self.tracked_files_snapshot_valid
            && self.untracked_snapshot_valid
            && self.untracked_bytes_snapshot_valid
            && self.ignored_snapshot_valid
            && self.ignored_bytes_snapshot_valid
            && self.selfware_bytes_complete
            && self.porcelain_snapshot_valid
            && self.embedded_repos_scan_valid
            && self.embedded_repos_before.is_empty()
    }

    pub(crate) fn snapshot_failure_reason(&self) -> Option<String> {
        let mut failed: Vec<String> = Vec::new();
        if self.pre_run_head.is_none() {
            failed.push("missing git HEAD commit (unborn or non-git repository)".to_string());
        }
        if !self.tracked_snapshot_valid {
            failed.push("git stash create".to_string());
        }
        if !self.hidden_index_flag_paths.is_empty() && self.operator_snapshot_error.is_none() {
            let listed: Vec<String> = self
                .hidden_index_flag_paths
                .iter()
                .map(|p| format!("'{}'", p.display()))
                .collect();
            failed.push(format!(
                "workspace contains assume-unchanged or skip-worktree tracked file(s): {}",
                listed.join(", ")
            ));
        }
        if !self.tracked_files_snapshot_valid {
            failed.push("git ls-files --stage".to_string());
        }
        if !self.untracked_snapshot_valid {
            failed.push("git ls-files --others".to_string());
        }
        if !self.ignored_snapshot_valid {
            failed.push("git ls-files --others -i".to_string());
        }
        if !self.porcelain_snapshot_valid {
            failed.push("git status --porcelain".to_string());
        }
        if !self.embedded_repos_before.is_empty() {
            let listed: Vec<String> = self
                .embedded_repos_before
                .iter()
                .map(|p| format!("'{}'", p.display()))
                .collect();
            failed.push(format!(
                "workspace contains embedded git repository {} whose bytes are not tracked by git stash",
                listed.join(", ")
            ));
        }
        let mut pushed_operator_detail = false;
        if let Some(ref detail) = self.operator_snapshot_error {
            if !self.is_rollback_safe() {
                failed.push(detail.clone());
                pushed_operator_detail = true;
            }
        }
        if !pushed_operator_detail {
            if !self.embedded_repos_scan_valid {
                failed.push("embedded git repository scan failed".to_string());
            }
            if !self.untracked_bytes_snapshot_valid {
                failed.push("untracked operator file byte snapshot failed".to_string());
            }
            if !self.ignored_bytes_snapshot_valid {
                failed.push("ignored operator file byte snapshot failed".to_string());
            }
            if !self.selfware_bytes_complete {
                failed.push(".selfware/ file(s) exceed pre-run byte snapshot limits".to_string());
            }
        } else if !self.selfware_bytes_complete && !failed.iter().any(|f| f.contains(".selfware")) {
            failed.push(".selfware/ file(s) exceed pre-run byte snapshot limits".to_string());
        }
        if failed.is_empty() {
            None
        } else {
            Some(format!(
                "pre-run workspace snapshot failed ({}) — refusing to mutate live tree without a verified rollback baseline",
                failed.join(", ")
            ))
        }
    }
}

pub(crate) fn path_is_protected_by_pre_run_ignored(
    candidate: &std::path::Path,
    ignored_before: &[std::path::PathBuf],
) -> bool {
    ignored_before
        .iter()
        .any(|ig| candidate == ig.as_path() || candidate.starts_with(ig.as_path()))
}

pub(crate) async fn snapshot_improve_tree(
    project_root: &std::path::Path,
    pre_run_head: Option<&str>,
) -> ImproveTreeSnapshot {
    use std::time::Duration;
    let pre_run_head = pre_run_head.map(str::to_string);
    // Run `git status --porcelain` BEFORE `git stash create` so git refreshes
    // stat-dirty (newer mtime, identical content) index entries first; otherwise
    // `git stash create` exits 1 via internal `git update-index -q --refresh`.
    let porcelain_out = run_gate_command(
        "git",
        &["status", "--porcelain", "--untracked-files=all"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let porcelain_snapshot_valid = porcelain_out.is_some();
    let has_dirty_tracked_in_porcelain = porcelain_out.as_ref().is_some_and(|o| {
        String::from_utf8_lossy(&o.stdout).lines().any(|line| {
            !line.trim().is_empty() && !line.starts_with("?? ") && !line.starts_with("!! ")
        })
    });
    let pre_run_dirty = porcelain_out
        .map(|o| porcelain_paths(&o.stdout))
        .unwrap_or_default();

    let stash_out = run_gate_command(
        "git",
        &["stash", "create", "selfware-improve-pre-run"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let stash_cmd_ok = stash_out.is_some();
    let tracked_stash = stash_out.and_then(|o| {
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    });

    let untracked_out = run_gate_command(
        "git",
        &["ls-files", "--others", "--exclude-standard", "-z"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let untracked_snapshot_valid = untracked_out.is_some();
    let untracked_before = untracked_out
        .map(|o| parse_untracked_nul_list(&o.stdout))
        .unwrap_or_default();

    let ignored_out = run_gate_command(
        "git",
        &[
            "ls-files",
            "--others",
            "-i",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let ignored_snapshot_valid = ignored_out.is_some();
    let ignored_before = ignored_out
        .map(|o| parse_untracked_nul_list(&o.stdout))
        .unwrap_or_default();

    let mut operator_snapshot_error: Option<String> = None;

    let pre_run_index_tree = if pre_run_head.is_some() {
        let write_tree_out = run_gate_command(
            "git",
            &["write-tree"],
            project_root,
            Duration::from_secs(30),
        )
        .await
        .ok()
        .filter(|o| o.status.success());
        let tree_sha = write_tree_out.and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        });
        if tree_sha.is_none() && operator_snapshot_error.is_none() {
            operator_snapshot_error =
                Some("`git write-tree` failed to snapshot pre-run staged index".to_string());
        }
        tree_sha
    } else {
        None
    };
    let index_tree_ok = pre_run_head.is_none() || pre_run_index_tree.is_some();

    let ls_files_v_out = run_gate_command(
        "git",
        &["ls-files", "-v", "-z"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let mut hidden_index_flag_paths: Vec<std::path::PathBuf> = Vec::new();
    let ls_files_v_ok = match ls_files_v_out {
        Some(out) => match parse_hidden_index_flags_nul_list(&out.stdout) {
            Ok(flagged) => {
                if !flagged.is_empty() {
                    let listed: Vec<String> = flagged
                        .iter()
                        .map(|(tag, p)| {
                            format!("'{}' ({})", p.display(), describe_hidden_index_flag(*tag))
                        })
                        .collect();
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(format!(
                            "workspace contains tracked file(s) with hidden git index flags ({}) that git stash/restore cannot snapshot safely",
                            listed.join(", ")
                        ));
                    }
                    hidden_index_flag_paths = flagged.into_iter().map(|(_, p)| p).collect();
                    hidden_index_flag_paths.sort();
                    hidden_index_flag_paths.dedup();
                }
                true
            }
            Err(err) => {
                if operator_snapshot_error.is_none() {
                    operator_snapshot_error = Some(err);
                }
                false
            }
        },
        None => {
            if operator_snapshot_error.is_none() {
                operator_snapshot_error = Some(
                    "`git ls-files -v -z` failed while checking assume-unchanged / skip-worktree index flags"
                        .to_string(),
                );
            }
            false
        }
    };

    // `tracked_stash == None` is only a valid clean-tree baseline when `git stash create`
    // exited 0, `git write-tree` captured the staged index tree, `git ls-files -v -z`
    // confirmed zero assume-unchanged / skip-worktree flags, AND `git status --porcelain`
    // succeeded without reporting dirty tracked files.
    let tracked_snapshot_valid = stash_cmd_ok
        && porcelain_snapshot_valid
        && index_tree_ok
        && ls_files_v_ok
        && hidden_index_flag_paths.is_empty()
        && (tracked_stash.is_some() || !has_dirty_tracked_in_porcelain);

    let staged_out = run_gate_command(
        "git",
        &["ls-files", "--stage", "-z"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let tracked_files_snapshot_valid = staged_out.is_some();
    let (tracked_files_before, gitlink_repos) = staged_out
        .map(|o| parse_staged_nul_list(&o.stdout))
        .unwrap_or_default();

    let mut embedded_repos_before = gitlink_repos;
    let embedded_repos_scan_valid = match scan_embedded_git_repositories(project_root) {
        Ok(disk_repos) => {
            embedded_repos_before.extend(disk_repos);
            embedded_repos_before.sort();
            embedded_repos_before.dedup();
            tracked_files_snapshot_valid
        }
        Err(err) => {
            if operator_snapshot_error.is_none() {
                operator_snapshot_error = Some(err);
            }
            false
        }
    };

    let mut total_operator_files = 0usize;
    let mut total_operator_bytes = 0u64;
    let mut selfware_bytes_complete = true;
    let mut untracked_bytes_before = std::collections::BTreeMap::new();
    let mut untracked_bytes_snapshot_valid = untracked_snapshot_valid;
    if untracked_snapshot_valid {
        for rel in &untracked_before {
            let norm = match normalize_rel_workspace_path(rel) {
                Ok(n) => n,
                Err(err) => {
                    untracked_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(err);
                    }
                    break;
                }
            };
            if is_git_metadata_path(&norm) || is_target_dir_path(&norm) {
                continue;
            }
            match read_regular_workspace_file_nofollow(
                project_root,
                &norm,
                &mut total_operator_files,
                &mut total_operator_bytes,
            ) {
                Ok((key, snap_file)) => {
                    untracked_bytes_before.insert(key, snap_file);
                }
                Err(err) if is_selfware_dir_path(&norm) && is_snapshot_cap_exceeded_error(&err) => {
                    selfware_bytes_complete = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(err);
                    }
                }
                Err(err) => {
                    untracked_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(err);
                    }
                    break;
                }
            }
        }
    }

    let mut ignored_bytes_before = std::collections::BTreeMap::new();
    let mut ignored_dirs_before = std::collections::BTreeSet::new();
    let mut ignored_bytes_snapshot_valid =
        ignored_snapshot_valid && tracked_files_snapshot_valid && untracked_snapshot_valid;
    if ignored_bytes_snapshot_valid {
        'ignored_loop: for ig in &ignored_before {
            let norm_ig = match normalize_rel_workspace_path(ig) {
                Ok(n) => n,
                Err(err) => {
                    ignored_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(err);
                    }
                    break;
                }
            };
            if is_git_metadata_path(&norm_ig) || is_target_dir_path(&norm_ig) {
                continue;
            }
            let full_ig = project_root.join(&norm_ig);
            let meta = match std::fs::symlink_metadata(&full_ig) {
                Ok(m) => m,
                Err(e) => {
                    ignored_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(format!(
                            "cannot stat ignored workspace path '{}': {e}",
                            norm_ig.display()
                        ));
                    }
                    break;
                }
            };
            if meta.file_type().is_symlink() {
                ignored_bytes_snapshot_valid = false;
                if operator_snapshot_error.is_none() {
                    operator_snapshot_error = Some(format!(
                        "ignored workspace path '{}' is a symlink and cannot be byte-snapshotted",
                        norm_ig.display()
                    ));
                }
                break;
            }
            if meta.file_type().is_file() {
                if tracked_files_before.contains(&norm_ig)
                    || untracked_bytes_before.contains_key(&norm_ig)
                {
                    continue;
                }
                match read_regular_workspace_file_nofollow(
                    project_root,
                    &norm_ig,
                    &mut total_operator_files,
                    &mut total_operator_bytes,
                ) {
                    Ok((key, snap_file)) => {
                        ignored_bytes_before.insert(key, snap_file);
                    }
                    Err(err)
                        if is_selfware_dir_path(&norm_ig)
                            && is_snapshot_cap_exceeded_error(&err) =>
                    {
                        selfware_bytes_complete = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error = Some(err);
                        }
                    }
                    Err(err) => {
                        ignored_bytes_snapshot_valid = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error = Some(err);
                        }
                        break;
                    }
                }
            } else if meta.file_type().is_dir() {
                ignored_dirs_before.insert(norm_ig.clone());
                for entry_res in walkdir::WalkDir::new(&full_ig).follow_links(false) {
                    let entry = match entry_res {
                        Ok(e) => e,
                        Err(e) => {
                            ignored_bytes_snapshot_valid = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(format!(
                                    "cannot walk ignored workspace directory '{}': {e}",
                                    norm_ig.display()
                                ));
                            }
                            break 'ignored_loop;
                        }
                    };
                    if entry.depth() == 0 {
                        continue;
                    }
                    let Ok(rel_child) = entry.path().strip_prefix(project_root) else {
                        continue;
                    };
                    let norm_child = match normalize_rel_workspace_path(rel_child) {
                        Ok(n) => n,
                        Err(err) => {
                            ignored_bytes_snapshot_valid = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                            break 'ignored_loop;
                        }
                    };
                    if entry.file_name() == ".git" {
                        ignored_bytes_snapshot_valid = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error = Some(format!(
                                "ignored workspace directory '{}' contains an embedded git repository",
                                norm_ig.display()
                            ));
                        }
                        break 'ignored_loop;
                    }
                    if entry.file_type().is_symlink() {
                        ignored_bytes_snapshot_valid = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error = Some(format!(
                                "ignored workspace path '{}' is a symlink and cannot be byte-snapshotted",
                                norm_child.display()
                            ));
                        }
                        break 'ignored_loop;
                    }
                    if entry.file_type().is_dir() {
                        ignored_dirs_before.insert(norm_child);
                        continue;
                    }
                    if !entry.file_type().is_file() {
                        ignored_bytes_snapshot_valid = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error = Some(format!(
                                "ignored workspace path '{}' is not a regular file",
                                norm_child.display()
                            ));
                        }
                        break 'ignored_loop;
                    }
                    if tracked_files_before.contains(&norm_child)
                        || untracked_bytes_before.contains_key(&norm_child)
                    {
                        continue;
                    }
                    match read_regular_workspace_file_nofollow(
                        project_root,
                        &norm_child,
                        &mut total_operator_files,
                        &mut total_operator_bytes,
                    ) {
                        Ok((key, snap_file)) => {
                            ignored_bytes_before.insert(key, snap_file);
                        }
                        Err(err)
                            if is_selfware_dir_path(&norm_child)
                                && is_snapshot_cap_exceeded_error(&err) =>
                        {
                            selfware_bytes_complete = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                        }
                        Err(err) => {
                            ignored_bytes_snapshot_valid = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                            break 'ignored_loop;
                        }
                    }
                }
            } else {
                ignored_bytes_snapshot_valid = false;
                if operator_snapshot_error.is_none() {
                    operator_snapshot_error = Some(format!(
                        "ignored workspace path '{}' is not a regular file or directory",
                        norm_ig.display()
                    ));
                }
                break;
            }
        }
    }

    // Inventory pre-existing `.selfware/` and `target/` directories and any un-snapshotted
    // files inside them so deletions or mutations are never invisible on rollback.
    let mut excluded_dirs_before = std::collections::BTreeSet::new();
    let mut excluded_file_states_before = std::collections::BTreeMap::new();
    let mut excluded_inventory_complete = true;
    let mut excluded_inventory_entries = 0usize;
    let mut remaining_excluded_hash_bytes = MAX_EXCLUDED_HASH_BYTES;

    let selfware_root = project_root.join(".selfware");
    match std::fs::symlink_metadata(&selfware_root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            ignored_bytes_snapshot_valid = false;
            if operator_snapshot_error.is_none() {
                operator_snapshot_error =
                    Some(format!("cannot stat workspace path '.selfware': {e}"));
            }
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            ignored_bytes_snapshot_valid = false;
            if operator_snapshot_error.is_none() {
                operator_snapshot_error = Some(
                    "workspace path '.selfware' is a symlink and cannot be byte-snapshotted"
                        .to_string(),
                );
            }
        }
        Ok(meta) if meta.file_type().is_file() => {
            let rel = std::path::PathBuf::from(".selfware");
            if !tracked_files_before.contains(&rel)
                && !untracked_bytes_before.contains_key(&rel)
                && !ignored_bytes_before.contains_key(&rel)
            {
                if selfware_bytes_complete {
                    match read_regular_workspace_file_nofollow(
                        project_root,
                        &rel,
                        &mut total_operator_files,
                        &mut total_operator_bytes,
                    ) {
                        Ok((key, snap_file)) => {
                            ignored_bytes_before.insert(key, snap_file);
                        }
                        Err(err) if is_snapshot_cap_exceeded_error(&err) => {
                            selfware_bytes_complete = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                        }
                        Err(err) => {
                            ignored_bytes_snapshot_valid = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                        }
                    }
                }
                if !ignored_bytes_before.contains_key(&rel) && excluded_inventory_complete {
                    excluded_inventory_entries += 1;
                    if excluded_inventory_entries > MAX_EXCLUDED_DIR_INVENTORY_ENTRIES {
                        excluded_inventory_complete = false;
                    } else if let Some(st) = compute_excluded_entry_state(
                        &selfware_root,
                        &mut remaining_excluded_hash_bytes,
                    ) {
                        excluded_file_states_before.insert(rel, st);
                    } else {
                        excluded_inventory_complete = false;
                    }
                }
            }
        }
        Ok(meta) if meta.file_type().is_dir() => {
            let sw_rel = std::path::PathBuf::from(".selfware");
            excluded_dirs_before.insert(sw_rel.clone());
            ignored_dirs_before.insert(sw_rel);
            for entry_res in walkdir::WalkDir::new(&selfware_root).follow_links(false) {
                let entry = match entry_res {
                    Ok(e) => e,
                    Err(e) => {
                        ignored_bytes_snapshot_valid = false;
                        if operator_snapshot_error.is_none() {
                            operator_snapshot_error =
                                Some(format!("cannot walk '.selfware' directory: {e}"));
                        }
                        break;
                    }
                };
                if entry.depth() == 0 {
                    continue;
                }
                let Ok(rel_child) = entry.path().strip_prefix(project_root) else {
                    continue;
                };
                let Ok(norm_child) = normalize_rel_workspace_path(rel_child) else {
                    ignored_bytes_snapshot_valid = false;
                    break;
                };
                if entry.file_name() == ".git" || entry.file_type().is_symlink() {
                    ignored_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(format!(
                            "workspace path '{}' inside '.selfware' cannot be safely snapshotted",
                            norm_child.display()
                        ));
                    }
                    break;
                }
                if entry.file_type().is_dir() {
                    excluded_dirs_before.insert(norm_child.clone());
                    ignored_dirs_before.insert(norm_child);
                    continue;
                }
                if !entry.file_type().is_file() {
                    ignored_bytes_snapshot_valid = false;
                    if operator_snapshot_error.is_none() {
                        operator_snapshot_error = Some(format!(
                            "workspace path '{}' inside '.selfware' is not a regular file",
                            norm_child.display()
                        ));
                    }
                    break;
                }
                if tracked_files_before.contains(&norm_child)
                    || untracked_bytes_before.contains_key(&norm_child)
                    || ignored_bytes_before.contains_key(&norm_child)
                {
                    continue;
                }
                if selfware_bytes_complete {
                    match read_regular_workspace_file_nofollow(
                        project_root,
                        &norm_child,
                        &mut total_operator_files,
                        &mut total_operator_bytes,
                    ) {
                        Ok((key, snap_file)) => {
                            ignored_bytes_before.insert(key, snap_file);
                            continue;
                        }
                        Err(err) if is_snapshot_cap_exceeded_error(&err) => {
                            selfware_bytes_complete = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                        }
                        Err(err) => {
                            ignored_bytes_snapshot_valid = false;
                            if operator_snapshot_error.is_none() {
                                operator_snapshot_error = Some(err);
                            }
                            break;
                        }
                    }
                }
                if excluded_inventory_complete {
                    excluded_inventory_entries += 1;
                    if excluded_inventory_entries > MAX_EXCLUDED_DIR_INVENTORY_ENTRIES {
                        excluded_inventory_complete = false;
                    } else if let Some(st) = compute_excluded_entry_state(
                        entry.path(),
                        &mut remaining_excluded_hash_bytes,
                    ) {
                        excluded_file_states_before.insert(norm_child, st);
                    } else {
                        excluded_inventory_complete = false;
                    }
                }
            }
        }
        Ok(_) => {
            ignored_bytes_snapshot_valid = false;
            if operator_snapshot_error.is_none() {
                operator_snapshot_error =
                    Some("workspace path '.selfware' is not a regular file or directory".into());
            }
        }
    }

    let target_root = project_root.join("target");
    match std::fs::symlink_metadata(&target_root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            excluded_inventory_complete = false;
        }
        Ok(meta) if !meta.file_type().is_dir() => {
            let rel = std::path::PathBuf::from("target");
            if !tracked_files_before.contains(&rel) && excluded_inventory_complete {
                excluded_inventory_entries += 1;
                if excluded_inventory_entries > MAX_EXCLUDED_DIR_INVENTORY_ENTRIES {
                    excluded_inventory_complete = false;
                } else if let Some(st) =
                    compute_excluded_entry_state(&target_root, &mut remaining_excluded_hash_bytes)
                {
                    excluded_file_states_before.insert(rel, st);
                } else {
                    excluded_inventory_complete = false;
                }
            }
        }
        Ok(_) => {
            excluded_dirs_before.insert(std::path::PathBuf::from("target"));
            for entry_res in walkdir::WalkDir::new(&target_root).follow_links(false) {
                let Ok(entry) = entry_res else {
                    excluded_inventory_complete = false;
                    break;
                };
                if entry.depth() == 0 {
                    continue;
                }
                excluded_inventory_entries += 1;
                if excluded_inventory_entries > MAX_EXCLUDED_DIR_INVENTORY_ENTRIES {
                    excluded_inventory_complete = false;
                    break;
                }
                let Ok(rel_child) = entry.path().strip_prefix(project_root) else {
                    continue;
                };
                let Ok(norm_child) = normalize_rel_workspace_path(rel_child) else {
                    excluded_inventory_complete = false;
                    break;
                };
                if entry.file_type().is_dir() {
                    excluded_dirs_before.insert(norm_child);
                } else if !tracked_files_before.contains(&norm_child) {
                    if !excluded_inventory_complete {
                        break;
                    }
                    if let Some(st) = compute_excluded_entry_state(
                        entry.path(),
                        &mut remaining_excluded_hash_bytes,
                    ) {
                        excluded_file_states_before.insert(norm_child, st);
                    } else {
                        excluded_inventory_complete = false;
                        break;
                    }
                }
            }
        }
    }

    let untracked_digests_before =
        collect_untracked_workspace_digests(project_root, &untracked_before);
    let fallback_digests_before = if tracked_stash.is_none() && pre_run_head.is_none() {
        Some(collect_fallback_workspace_digests(project_root))
    } else {
        None
    };
    ImproveTreeSnapshot {
        tracked_stash,
        pre_run_index_tree,
        pre_run_head,
        hidden_index_flag_paths,
        untracked_before,
        ignored_before,
        pre_run_dirty,
        untracked_digests_before,
        fallback_digests_before,
        tracked_files_before,
        untracked_bytes_before,
        ignored_bytes_before,
        ignored_dirs_before,
        excluded_dirs_before,
        excluded_file_states_before,
        selfware_bytes_complete,
        excluded_inventory_complete,
        embedded_repos_before,
        operator_snapshot_error,
        tracked_snapshot_valid,
        tracked_files_snapshot_valid,
        untracked_snapshot_valid,
        untracked_bytes_snapshot_valid,
        ignored_snapshot_valid,
        ignored_bytes_snapshot_valid,
        porcelain_snapshot_valid,
        embedded_repos_scan_valid,
    }
}

/// Determine which workspace files actually changed relative to [`ImproveTreeSnapshot`].
///
/// Compares tracked files against the pre-run stash commit (when the pre-run tree
/// had tracked edits) or pre-run `HEAD` (covering unstaged, staged, AND committed
/// changes), and compares untracked workspace files by SHA-256 content digest.
/// Internal `.git/`, `.selfware/`, and `target/` artifacts are excluded so session
/// telemetry or cargo build outputs never count as a code improvement.
pub(crate) async fn detect_improve_workspace_changes(
    project_root: &std::path::Path,
    snapshot: &ImproveTreeSnapshot,
) -> anyhow::Result<Vec<std::path::PathBuf>> {
    use std::time::Duration;

    let mut changed: Vec<std::path::PathBuf> = Vec::new();
    if let Some(base_ref) = snapshot
        .tracked_stash
        .as_deref()
        .or(snapshot.pre_run_head.as_deref())
    {
        let diff = run_gate_command(
            "git",
            &["diff", "--name-status", "--no-renames", base_ref, "--"],
            project_root,
            Duration::from_secs(30),
        )
        .await?;
        if !diff.status.success() {
            anyhow::bail!("git diff against pre-run baseline failed ({})", diff.status);
        }
        changed.extend(
            diff_name_status_paths(&diff.stdout)
                .into_iter()
                .filter(|p| is_workspace_improvement_path(p)),
        );

        if let Some(ref idx_tree) = snapshot.pre_run_index_tree {
            let cached_diff = run_gate_command(
                "git",
                &[
                    "diff",
                    "--cached",
                    "--name-status",
                    "--no-renames",
                    idx_tree,
                    "--",
                ],
                project_root,
                Duration::from_secs(30),
            )
            .await?;
            if !cached_diff.status.success() {
                anyhow::bail!(
                    "git diff --cached against pre-run index tree failed ({})",
                    cached_diff.status
                );
            }
            changed.extend(
                diff_name_status_paths(&cached_diff.stdout)
                    .into_iter()
                    .filter(|p| is_workspace_improvement_path(p)),
            );
        }

        let untracked_out = run_gate_command(
            "git",
            &["ls-files", "--others", "--exclude-standard", "-z"],
            project_root,
            Duration::from_secs(30),
        )
        .await?;
        if !untracked_out.status.success() {
            anyhow::bail!("git ls-files --others failed ({})", untracked_out.status);
        }
        let untracked_after = parse_untracked_nul_list(&untracked_out.stdout);
        let untracked_digests_after =
            collect_untracked_workspace_digests(project_root, &untracked_after);

        for (path, digest_after) in &untracked_digests_after {
            if snapshot.untracked_digests_before.get(path) != Some(digest_after) {
                changed.push(path.clone());
            }
        }
        for path in snapshot.untracked_digests_before.keys() {
            if !untracked_digests_after.contains_key(path) {
                changed.push(path.clone());
            }
        }
    } else if let Some(ref before) = snapshot.fallback_digests_before {
        let after = collect_fallback_workspace_digests(project_root);
        for (path, digest_after) in &after {
            if before.get(path) != Some(digest_after) {
                changed.push(path.clone());
            }
        }
        for path in before.keys() {
            if !after.contains_key(path) {
                changed.push(path.clone());
            }
        }
    }

    changed.sort();
    changed.dedup();
    Ok(changed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImproveCycleVerdict {
    Applied {
        changed_files: Vec<std::path::PathBuf>,
    },
    NoChanges,
}

pub(crate) fn classify_improve_cycle_changes(
    changed_files: Vec<std::path::PathBuf>,
) -> ImproveCycleVerdict {
    if changed_files.is_empty() {
        ImproveCycleVerdict::NoChanges
    } else {
        ImproveCycleVerdict::Applied { changed_files }
    }
}

/// What a rollback did, for the CLI failure report.
#[derive(Debug, Default)]
pub(crate) struct ImproveRollback {
    pub(crate) restored_tracked: bool,
    pub(crate) restored_operator_files: Vec<std::path::PathBuf>,
    pub(crate) failed_restores: Vec<(std::path::PathBuf, String)>,
    pub(crate) removed_untracked: Vec<std::path::PathBuf>,
    pub(crate) failed_untracked: Vec<(std::path::PathBuf, String)>,
    pub(crate) deleted_pre_existing_untracked: Vec<std::path::PathBuf>,
    pub(crate) committed_since_head: usize,
    pub(crate) remaining_protected_paths: Vec<std::path::PathBuf>,
    pub(crate) unverified_components: Vec<String>,
    pub(crate) notes: Vec<String>,
}

impl ImproveRollback {
    /// True only when every tracked, untracked, ignored, commit-history, and
    /// protected-path rollback step ran and verified clean restoration.
    pub(crate) fn is_complete(&self) -> bool {
        self.restored_tracked
            && self.failed_restores.is_empty()
            && self.failed_untracked.is_empty()
            && self.deleted_pre_existing_untracked.is_empty()
            && self.committed_since_head == 0
            && self.remaining_protected_paths.is_empty()
            && self.unverified_components.is_empty()
    }

    /// True when rollback actually had to repair non-tracked side effects
    /// (writing back clobbered/deleted pre-existing `.selfware/`, gitignored, or
    /// untracked operator files, or deleting newly created files/repos).
    pub(crate) fn repaired_side_effects(&self) -> bool {
        !self.restored_operator_files.is_empty() || !self.removed_untracked.is_empty()
    }

    pub(crate) fn render(&self) -> String {
        let mut bits: Vec<String> = Vec::new();
        bits.push(if self.restored_tracked {
            "the tracked tree was restored to its pre-run state".to_string()
        } else {
            "the tracked tree was NOT restored".to_string()
        });
        if !self.restored_operator_files.is_empty() {
            let listed: Vec<String> = self
                .restored_operator_files
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            bits.push(format!(
                "{} modified/deleted pre-existing operator file(s) were restored: {}",
                self.restored_operator_files.len(),
                listed.join(", ")
            ));
        }
        if !self.failed_restores.is_empty() {
            let listed: Vec<String> = self
                .failed_restores
                .iter()
                .map(|(p, err)| format!("{} ({err})", p.display()))
                .collect();
            bits.push(format!(
                "WARNING: {} pre-existing operator file(s) could NOT be restored: {}",
                self.failed_restores.len(),
                listed.join(", ")
            ));
        }
        if !self.removed_untracked.is_empty() {
            let listed: Vec<String> = self
                .removed_untracked
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            bits.push(format!(
                "{} new untracked file(s) the agent created were removed: {}",
                self.removed_untracked.len(),
                listed.join(", ")
            ));
        }
        if !self.failed_untracked.is_empty() {
            let listed: Vec<String> = self
                .failed_untracked
                .iter()
                .map(|(p, err)| format!("{} ({err})", p.display()))
                .collect();
            bits.push(format!(
                "WARNING: {} new untracked path(s) the agent created could NOT be removed and remain on disk: {}",
                self.failed_untracked.len(),
                listed.join(", ")
            ));
        }
        if !self.deleted_pre_existing_untracked.is_empty() {
            let listed: Vec<String> = self
                .deleted_pre_existing_untracked
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            bits.push(format!(
                "{} pre-existing untracked file(s) the agent deleted could not be restored \
                 (their content was not captured): {}",
                self.deleted_pre_existing_untracked.len(),
                listed.join(", ")
            ));
        }
        if self.committed_since_head > 0 {
            bits.push(format!(
                "the agent left {} commit(s) since the pre-run HEAD — they are still in \
                 history (dropping them would rewrite it); review with `git log <pre-run-head>..HEAD`",
                self.committed_since_head
            ));
        }
        bits.extend(self.notes.iter().cloned());
        bits.join("; ")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReplayCorpusVerdict {
    ReadyBanner(String),
    BlockedBanner(String),
}

pub(crate) fn load_replay_attempt_trees(
    log_files: &[std::path::PathBuf],
) -> (
    Vec<(std::path::PathBuf, crate::evolution::tree_log::AttemptTree)>,
    Vec<(std::path::PathBuf, String)>,
) {
    use crate::evolution::tree_log::AttemptTree;
    let mut loaded_trees = Vec::new();
    let mut skipped_or_corrupt_trees = Vec::new();
    for f in log_files {
        match AttemptTree::load_from_jsonl(f) {
            Ok(t) if !t.is_empty() => loaded_trees.push((f.clone(), t)),
            Ok(_) => {
                eprintln!("   Warning: skipping empty attempt tree {}", f.display());
                skipped_or_corrupt_trees.push((f.clone(), "empty JSONL attempt tree".to_string()));
            }
            Err(e) => {
                eprintln!(
                    "   Warning: skipping corrupted attempt tree {}: {}",
                    f.display(),
                    e
                );
                skipped_or_corrupt_trees.push((f.clone(), e.to_string()));
            }
        }
    }
    (loaded_trees, skipped_or_corrupt_trees)
}

pub(crate) fn evaluate_replay_corpus_gate(
    winner_name: &str,
    validation_objective: f64,
    incumbent_objective: f64,
    kendall_w: f64,
    beta: f64,
    skipped_or_corrupt_trees: &[(std::path::PathBuf, String)],
) -> ReplayCorpusVerdict {
    use crate::ui::style::Glyphs;
    if !skipped_or_corrupt_trees.is_empty() {
        let listed: Vec<String> = skipped_or_corrupt_trees
            .iter()
            .map(|(p, reason)| format!("{} ({reason})", p.display()))
            .collect();
        return ReplayCorpusVerdict::BlockedBanner(format!(
            "\n   {} Promotion BLOCKED by incomplete replay corpus: Candidate '{}' won on loaded trees (Val Obj: {:.4} vs Incumbent {:.4}, W = {:.4}, Beta = {:.2}), but {} JSONL file(s) in .selfware/attempts/ were empty or corrupt: {}. Retaining incumbent without writing active_policy.json.",
            Glyphs::frost(),
            winner_name,
            validation_objective,
            incumbent_objective,
            kendall_w,
            beta,
            skipped_or_corrupt_trees.len(),
            listed.join(", "),
        ));
    }
    ReplayCorpusVerdict::ReadyBanner(format!(
        "\n   {} Policy '{}' won on held-out validation (Val Obj: {:.4} vs Incumbent {:.4}, W = {:.4}, Beta = {:.2}). Ready for promotion.",
        Glyphs::bloom(),
        winner_name,
        validation_objective,
        incumbent_objective,
        kendall_w,
        beta,
    ))
}

/// Validate `.selfware/attempts/` and return sorted `.jsonl` attempt tree paths.
///
/// Fails closed if the attempt history directory is missing, symlinked, not a
/// directory, contains symlinked log entries, or contains zero `.jsonl` files.
pub(crate) fn collect_validated_attempt_log_files(
    repo_root: &std::path::Path,
) -> Result<(std::path::PathBuf, Vec<std::path::PathBuf>)> {
    let attempts_dir = repo_root.join(".selfware").join("attempts");
    match std::fs::symlink_metadata(&attempts_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!(
                "No attempt history found at .selfware/attempts/ ({})",
                attempts_dir.display()
            );
        }
        Err(e) => {
            anyhow::bail!(
                "Cannot inspect attempt history directory {}: {e}",
                attempts_dir.display()
            );
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing symlinked attempt history directory {}",
                attempts_dir.display()
            );
        }
        Ok(meta) if !meta.is_dir() => {
            anyhow::bail!(
                "Invalid attempt history path {}: expected a directory",
                attempts_dir.display()
            );
        }
        Ok(_) => {}
    }

    let mut log_files: Vec<std::path::PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&attempts_dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            anyhow::bail!("Refusing symlinked attempt history file {}", path.display());
        }
        if meta.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
            log_files.push(path);
        }
    }
    log_files.sort();

    if log_files.is_empty() {
        anyhow::bail!(
            "No JSONL attempt trees found in .selfware/attempts/ ({})",
            attempts_dir.display()
        );
    }

    Ok((attempts_dir, log_files))
}

/// Fail-closed loader for `selfware evolve --workflow replay`.
///
/// Rejects missing, empty, or corrupt `.selfware/attempts/*.jsonl` history so
/// `evolve --workflow replay` never exits 0 on missing or corrupt attempt logs.
pub(crate) fn load_validated_replay_corpus(
    repo_root: &std::path::Path,
) -> Result<(
    std::path::PathBuf,
    Vec<(std::path::PathBuf, crate::evolution::tree_log::AttemptTree)>,
)> {
    let (attempts_dir, log_files) = collect_validated_attempt_log_files(repo_root)?;
    let (loaded_trees, skipped_or_corrupt_trees) = load_replay_attempt_trees(&log_files);
    if !skipped_or_corrupt_trees.is_empty() {
        let listed: Vec<String> = skipped_or_corrupt_trees
            .iter()
            .map(|(p, reason)| format!("{} ({reason})", p.display()))
            .collect();
        anyhow::bail!(
            "Attempt history in .selfware/attempts/ contains {} empty or corrupt JSONL file(s): {}",
            skipped_or_corrupt_trees.len(),
            listed.join(", ")
        );
    }
    if loaded_trees.is_empty() {
        anyhow::bail!("All JSONL attempt trees in .selfware/attempts/ were empty or corrupt");
    }
    Ok((attempts_dir, loaded_trees))
}

/// Observed telemetry from a single `RSIOrchestrator::run_loop()` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RsiRunSummary {
    pub(crate) iterations_run: usize,
    pub(crate) attempts_run: usize,
    pub(crate) trivial_skipped: usize,
    pub(crate) improvements_landed: usize,
    pub(crate) unrecorded_cycle_failures: usize,
    pub(crate) lifetime_limit_exhausted: bool,
    pub(crate) killswitch_reason: Option<String>,
    pub(crate) circuit_breaker_open: bool,
    pub(crate) shutdown_requested: bool,
    pub(crate) loop_error: Option<String>,
}

/// Honest terminal outcome for `selfware evolve --workflow rsi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RsiCliVerdict {
    Improved {
        iterations_run: usize,
        attempts_run: usize,
        improvements_landed: usize,
    },
    NoImprovementsLanded {
        iterations_run: usize,
        attempts_run: usize,
    },
    HaltedByKillswitch {
        reason: String,
    },
    HaltedByShutdown,
    HaltedByStopCondition {
        reason: String,
    },
    NoImprovementsAttempted {
        iterations_run: usize,
        trivial_skipped: usize,
        reason: String,
    },
}

pub(crate) fn evaluate_rsi_loop_outcome(summary: &RsiRunSummary) -> RsiCliVerdict {
    if let Some(ref reason) = summary.killswitch_reason {
        return RsiCliVerdict::HaltedByKillswitch {
            reason: reason.clone(),
        };
    }
    if summary.shutdown_requested {
        return RsiCliVerdict::HaltedByShutdown;
    }
    if let Some(ref err_msg) = summary.loop_error {
        return RsiCliVerdict::HaltedByStopCondition {
            reason: err_msg.clone(),
        };
    }
    if summary.circuit_breaker_open {
        return RsiCliVerdict::HaltedByStopCondition {
            reason: "circuit breaker open".to_string(),
        };
    }
    if summary.attempts_run == 0 && summary.unrecorded_cycle_failures > 0 {
        return RsiCliVerdict::HaltedByStopCondition {
            reason: format!(
                "{} cycle failure(s) occurred before any candidate reached evaluation",
                summary.unrecorded_cycle_failures
            ),
        };
    }
    if summary.iterations_run == 0 || summary.attempts_run == 0 {
        let reason = if summary.lifetime_limit_exhausted {
            "0 iterations executed because lifetime max_iterations limit was already reached"
                .to_string()
        } else if summary.trivial_skipped > 0 {
            format!(
                "0 non-trivial mutations evaluated ({} comment/doc-only candidate(s) skipped)",
                summary.trivial_skipped
            )
        } else {
            "no eligible improvement targets or mutations reached evaluation".to_string()
        };
        return RsiCliVerdict::NoImprovementsAttempted {
            iterations_run: summary.iterations_run,
            trivial_skipped: summary.trivial_skipped,
            reason,
        };
    }
    if summary.improvements_landed == 0 {
        return RsiCliVerdict::NoImprovementsLanded {
            iterations_run: summary.iterations_run,
            attempts_run: summary.attempts_run,
        };
    }
    RsiCliVerdict::Improved {
        iterations_run: summary.iterations_run,
        attempts_run: summary.attempts_run,
        improvements_landed: summary.improvements_landed,
    }
}

pub(crate) fn render_rsi_verdict_human(verdict: &RsiCliVerdict) -> String {
    match verdict {
        RsiCliVerdict::Improved {
            iterations_run,
            attempts_run,
            improvements_landed,
        } => format!(
            "\n   {} RSI loop completed successfully ({iterations_run} iteration(s), {attempts_run} attempt(s), {improvements_landed} improvement(s) landed).",
            Glyphs::bloom()
        ),
        RsiCliVerdict::NoImprovementsLanded {
            iterations_run,
            attempts_run,
        } => format!(
            "\n   {} RSI loop finished with no improvements landed ({iterations_run} iteration(s), {attempts_run} attempt(s) evaluated, 0 improvements).",
            Glyphs::leaf()
        ),
        RsiCliVerdict::HaltedByKillswitch { reason } => format!(
            "\n   {} RSI loop halted by killswitch: {reason}",
            Glyphs::frost()
        ),
        RsiCliVerdict::HaltedByShutdown => format!(
            "\n   {} RSI loop halted: shutdown requested",
            Glyphs::frost()
        ),
        RsiCliVerdict::HaltedByStopCondition { reason } => {
            format!("\n   {} RSI loop stopped: {reason}", Glyphs::frost())
        }
        RsiCliVerdict::NoImprovementsAttempted { reason, .. } => format!(
            "\n   {} RSI loop stopped: no improvements attempted ({reason})",
            Glyphs::frost()
        ),
    }
}

pub(crate) fn build_improve_cli_json_error(
    command: &str,
    workflow: Option<&str>,
    status: &str,
    raw_error: &str,
) -> serde_json::Value {
    let redacted = crate::observability::telemetry::redact_secrets(raw_error.trim());
    let mut map = serde_json::Map::new();
    map.insert("ok".into(), serde_json::Value::Bool(false));
    map.insert("command".into(), serde_json::Value::String(command.into()));
    if let Some(wf) = workflow {
        map.insert("workflow".into(), serde_json::Value::String(wf.into()));
    }
    map.insert("status".into(), serde_json::Value::String(status.into()));
    map.insert("error".into(), serde_json::Value::String(redacted));
    serde_json::Value::Object(map)
}

fn emit_json_payload(payload: &serde_json::Value) {
    if let Ok(text) = serde_json::to_string_pretty(payload) {
        println!("{text}");
    } else {
        println!("{payload}");
    }
}

fn emit_json_failure_if_active(
    command: &str,
    workflow: Option<&str>,
    status: &str,
    raw_error: &str,
) {
    if crate::output::is_json_mode() {
        let payload = build_improve_cli_json_error(command, workflow, status, raw_error);
        emit_json_payload(&payload);
        crate::mark_failure_reported();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvolveWorkflowKind {
    Default,
    Rsi,
    Replay,
    Arms,
    Investigate,
}

impl EvolveWorkflowKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Rsi => "rsi",
            Self::Replay => "replay",
            Self::Arms => "arms",
            Self::Investigate => "investigate",
        }
    }
}

pub(crate) fn parse_evolve_workflow(raw: &str) -> Result<EvolveWorkflowKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "default" => Ok(EvolveWorkflowKind::Default),
        "rsi" => Ok(EvolveWorkflowKind::Rsi),
        "replay" => Ok(EvolveWorkflowKind::Replay),
        "arms" => Ok(EvolveWorkflowKind::Arms),
        "investigate" => Ok(EvolveWorkflowKind::Investigate),
        other => Err(anyhow::Error::new(
            crate::config::BudgetValidationError::new(
                "workflow",
                format!(
                    "unknown evolve `--workflow '{other}'`: expected one of `default`, `rsi`, `replay`, `investigate`, or `arms`"
                ),
            ),
        )),
    }
}

fn prune_empty_ancestor_dirs(
    project_root: &std::path::Path,
    start_parent: Option<&std::path::Path>,
    protected_dirs: &std::collections::BTreeSet<std::path::PathBuf>,
) {
    let mut parent = start_parent;
    while let Some(dir) = parent {
        if dir == project_root {
            break;
        }
        if let Ok(rel) = dir.strip_prefix(project_root) {
            if let Ok(norm) = normalize_rel_workspace_path(rel) {
                if protected_dirs.contains(&norm) {
                    break;
                }
            }
        }
        let is_real_dir = std::fs::symlink_metadata(dir)
            .map(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
            .unwrap_or(false);
        if !is_real_dir {
            break;
        }
        let empty = std::fs::read_dir(dir)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if !empty {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        parent = dir.parent();
    }
}

/// Remove a file, symlink, or newly-created directory tree without ever
/// following symlinks or calling `std::fs::remove_dir_all`.
fn remove_path_nofollow(target: &std::path::Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if !meta.file_type().is_dir() => std::fs::remove_file(target),
        Ok(_) => {
            for entry in std::fs::read_dir(target)? {
                let entry = entry?;
                remove_path_nofollow(&entry.path())?;
            }
            std::fs::remove_dir(target)
        }
    }
}

/// Safely clean newly-created files inside a directory reported by
/// `git ls-files --others` without ever calling `remove_dir_all` or deleting
/// pre-existing tracked, untracked, or `.gitignore`-ignored operator files.
fn remove_newly_created_in_dir(
    project_root: &std::path::Path,
    rel_dir: &std::path::Path,
    is_protected_file: &dyn Fn(&std::path::Path) -> bool,
    protected_dirs: &std::collections::BTreeSet<std::path::PathBuf>,
    tracked_inventory_valid: bool,
    rollback: &mut ImproveRollback,
) {
    let Ok(norm_dir) = normalize_rel_workspace_path(rel_dir) else {
        return;
    };
    if !tracked_inventory_valid {
        rollback.failed_untracked.push((
            norm_dir,
            "refusing collapsed-directory cleanup without valid pre-run tracked file inventory"
                .to_string(),
        ));
        return;
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_dir_post_order(
        project_root: &std::path::Path,
        cur_rel: &std::path::Path,
        is_protected_file: &dyn Fn(&std::path::Path) -> bool,
        protected_dirs: &std::collections::BTreeSet<std::path::PathBuf>,
        rollback: &mut ImproveRollback,
    ) {
        let cur_full = project_root.join(cur_rel);
        let meta = match std::fs::symlink_metadata(&cur_full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                rollback
                    .failed_untracked
                    .push((cur_rel.to_path_buf(), e.to_string()));
                return;
            }
        };
        if !meta.file_type().is_dir() {
            if !is_protected_file(cur_rel) {
                match std::fs::remove_file(&cur_full) {
                    Ok(()) => rollback.removed_untracked.push(cur_rel.to_path_buf()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => rollback
                        .failed_untracked
                        .push((cur_rel.to_path_buf(), e.to_string())),
                }
            }
            return;
        }

        let entries = match std::fs::read_dir(&cur_full) {
            Ok(rd) => rd,
            Err(e) => {
                rollback
                    .failed_untracked
                    .push((cur_rel.to_path_buf(), e.to_string()));
                return;
            }
        };
        for entry_res in entries {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    rollback
                        .failed_untracked
                        .push((cur_rel.to_path_buf(), e.to_string()));
                    continue;
                }
            };
            let child_rel = cur_rel.join(entry.file_name());
            let child_full = project_root.join(&child_rel);
            match std::fs::symlink_metadata(&child_full) {
                Ok(m) if m.file_type().is_dir() => {
                    walk_dir_post_order(
                        project_root,
                        &child_rel,
                        is_protected_file,
                        protected_dirs,
                        rollback,
                    );
                }
                Ok(_) => {
                    if is_protected_file(&child_rel) {
                        continue;
                    }
                    match std::fs::remove_file(&child_full) {
                        Ok(()) => rollback.removed_untracked.push(child_rel),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => rollback.failed_untracked.push((child_rel, e.to_string())),
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => rollback.failed_untracked.push((child_rel, e.to_string())),
            }
        }

        if !protected_dirs.contains(cur_rel) {
            let empty = std::fs::read_dir(&cur_full)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if empty {
                let _ = std::fs::remove_dir(&cur_full);
            }
        }
    }

    walk_dir_post_order(
        project_root,
        &norm_dir,
        is_protected_file,
        protected_dirs,
        rollback,
    );
    let top_full = project_root.join(&norm_dir);
    if !top_full.exists() {
        prune_empty_ancestor_dirs(project_root, top_full.parent(), protected_dirs);
    }
}

/// Restore a single pre-existing untracked or ignored operator file from its
/// pre-run byte snapshot without following symlinks. Returns `Ok(true)` when
/// the file had been modified/deleted/replaced and was restored, `Ok(false)`
/// when the on-disk file already matched byte-for-byte and mode-for-mode.
fn restore_snapshotted_workspace_file(
    project_root: &std::path::Path,
    rel_path: &std::path::Path,
    snap: &SnapshottedWorkspaceFile,
) -> std::result::Result<bool, String> {
    use std::io::Read;

    let norm = normalize_rel_workspace_path(rel_path)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(project_root)
        .map_err(|e| format!("invalid workspace root '{}': {e}", project_root.display()))?;

    let full = project_root.join(&norm);
    let ancestors_clean = {
        let mut ok = true;
        let mut cur = project_root.to_path_buf();
        if let Some(parent) = norm.parent() {
            for comp in parent.components() {
                if let std::path::Component::Normal(seg) = comp {
                    cur.push(seg);
                    let valid_dir = std::fs::symlink_metadata(&cur)
                        .map(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
                        .unwrap_or(false);
                    if !valid_dir {
                        ok = false;
                        break;
                    }
                }
            }
        }
        ok
    };

    if ancestors_clean {
        if let Ok(meta) = std::fs::symlink_metadata(&full) {
            if !meta.file_type().is_symlink()
                && meta.file_type().is_file()
                && meta.len() == snap.bytes.len() as u64
            {
                #[cfg(unix)]
                let mode_matches = {
                    use std::os::unix::fs::PermissionsExt;
                    (meta.permissions().mode() & 0o7777) == (snap.unix_mode & 0o7777)
                };
                #[cfg(not(unix))]
                let mode_matches = true;

                if mode_matches {
                    let mut opts = std::fs::OpenOptions::new();
                    opts.read(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        opts.custom_flags(nix::libc::O_NOFOLLOW);
                    }
                    if let Ok(file) = opts.open(&full) {
                        let mut existing = Vec::with_capacity(snap.bytes.len());
                        if file
                            .take(snap.bytes.len() as u64 + 1)
                            .read_to_end(&mut existing)
                            .is_ok()
                            && existing == snap.bytes
                        {
                            return Ok(false);
                        }
                    }
                }
            }
        }
    }

    let mut cur = project_root.to_path_buf();
    if let Some(parent) = norm.parent() {
        for comp in parent.components() {
            let std::path::Component::Normal(seg) = comp else {
                return Err(format!(
                    "non-normal ancestor component in '{}'",
                    norm.display()
                ));
            };
            cur.push(seg);
            match std::fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() || !m.file_type().is_dir() => {
                    std::fs::remove_file(&cur).map_err(|e| {
                        format!(
                            "cannot remove non-directory blocker '{}' while restoring '{}': {e}",
                            cur.display(),
                            norm.display()
                        )
                    })?;
                    std::fs::create_dir(&cur).map_err(|e| {
                        format!(
                            "cannot recreate parent directory '{}' while restoring '{}': {e}",
                            cur.display(),
                            norm.display()
                        )
                    })?;
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir(&cur).map_err(|e| {
                        format!(
                            "cannot create parent directory '{}' while restoring '{}': {e}",
                            cur.display(),
                            norm.display()
                        )
                    })?;
                }
                Err(e) => {
                    return Err(format!(
                        "cannot inspect parent directory '{}' while restoring '{}': {e}",
                        cur.display(),
                        norm.display()
                    ));
                }
            }
        }
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&cur).map_err(|e| {
        format!(
            "refusing symlinked parent directory '{}' while restoring '{}': {e}",
            cur.display(),
            norm.display()
        )
    })?;

    match std::fs::symlink_metadata(&full) {
        Ok(m) if m.file_type().is_symlink() => {
            std::fs::remove_file(&full).map_err(|e| {
                format!(
                    "cannot unlink planted symlink at '{}' before restore: {e}",
                    norm.display()
                )
            })?;
        }
        Ok(m) if m.file_type().is_dir() => {
            remove_path_nofollow(&full).map_err(|e| {
                format!(
                    "cannot remove agent-created directory blocking file '{}' before restore: {e}",
                    norm.display()
                )
            })?;
        }
        Ok(m) if !m.file_type().is_file() => {
            std::fs::remove_file(&full).map_err(|e| {
                format!(
                    "cannot unlink non-regular file at '{}' before restore: {e}",
                    norm.display()
                )
            })?;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "cannot inspect destination '{}' before restore: {e}",
                norm.display()
            ));
        }
    }

    crate::session::checkpoint::write_bytes_atomically(&full, &snap.bytes, snap.unix_mode & 0o777)
        .map_err(|e| format!("failed to restore '{}': {e}", norm.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let post_meta = std::fs::symlink_metadata(&full)
            .map_err(|e| format!("cannot verify restored '{}': {e}", norm.display()))?;
        if post_meta.file_type().is_symlink() || !post_meta.file_type().is_file() {
            return Err(format!(
                "restored destination '{}' is not a regular file",
                norm.display()
            ));
        }
        if (post_meta.permissions().mode() & 0o7777) != (snap.unix_mode & 0o7777) {
            std::fs::set_permissions(
                &full,
                std::fs::Permissions::from_mode(snap.unix_mode & 0o7777),
            )
            .map_err(|e| format!("failed to restore mode on '{}': {e}", norm.display()))?;
            let verified_meta = std::fs::symlink_metadata(&full)
                .map_err(|e| format!("cannot re-verify mode on '{}': {e}", norm.display()))?;
            if verified_meta.file_type().is_symlink()
                || !verified_meta.file_type().is_file()
                || (verified_meta.permissions().mode() & 0o7777) != (snap.unix_mode & 0o7777)
            {
                return Err(format!(
                    "restored mode {:04o} on '{}' did not match baseline {:04o}",
                    verified_meta.permissions().mode() & 0o7777,
                    norm.display(),
                    snap.unix_mode & 0o7777
                ));
            }
        }
    }
    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImproveFailureStage {
    Gate,
    Agent,
}

pub(crate) fn format_improve_failure_with_rollback(
    stage: ImproveFailureStage,
    err_text: &str,
    rollback: &ImproveRollback,
) -> (&'static str, String) {
    let complete = rollback.is_complete();
    match (stage, complete) {
        (ImproveFailureStage::Gate, true) => (
            "gate_failed",
            format!(
                "improvement gate failed — the attempt was rolled back. {}; Gate error: {err_text}",
                rollback.render()
            ),
        ),
        (ImproveFailureStage::Gate, false) => (
            "gate_failed_rollback_incomplete",
            format!(
                "improvement gate failed — rollback was INCOMPLETE (working tree or history may still contain agent changes). {}; Gate error: {err_text}",
                rollback.render()
            ),
        ),
        (ImproveFailureStage::Agent, true) => (
            "agent_failed",
            format!(
                "improvement agent failed — the run did not complete and its changes were rolled back. {}; Agent error: {err_text}",
                rollback.render()
            ),
        ),
        (ImproveFailureStage::Agent, false) => (
            "agent_failed_rollback_incomplete",
            format!(
                "improvement agent failed — the run did not complete and rollback was INCOMPLETE (working tree or history may still contain agent changes). {}; Agent error: {err_text}",
                rollback.render()
            ),
        ),
    }
}

pub(crate) fn format_improve_no_changes_with_rollback(
    rollback: &ImproveRollback,
) -> (&'static str, String, String) {
    if !rollback.is_complete() {
        let rendered = rollback.render();
        let msg = format!(
            "no_changes_rollback_incomplete: improvement agent modified no workspace source files, and rollback of non-workspace side effects was INCOMPLETE (tree or history may still differ from baseline). {rendered}"
        );
        let human = format!(
            "   {} No improvement applied (no_changes_rollback_incomplete): rollback of non-workspace side effects was INCOMPLETE ({rendered}).",
            Glyphs::frost()
        );
        ("no_changes_rollback_incomplete", msg, human)
    } else if rollback.repaired_side_effects() {
        let rendered = rollback.render();
        let msg = format!(
            "no_changes: improvement agent modified no workspace source files; non-workspace side effects were rolled back to baseline ({rendered})"
        );
        let human = format!(
            "   {} No improvement applied (no_changes): non-workspace side effects were rolled back to baseline ({rendered}).",
            Glyphs::frost()
        );
        ("no_changes", msg, human)
    } else {
        let msg = "no_changes: improvement agent finished without modifying any workspace files"
            .to_string();
        let human = format!(
            "   {} No improvement applied (no_changes): working tree is unchanged relative to baseline.",
            Glyphs::frost()
        );
        ("no_changes", msg, human)
    }
}

pub(crate) fn format_no_eligible_targets_with_rollback(
    rollback: &ImproveRollback,
) -> (&'static str, String, String) {
    if !rollback.is_complete() {
        let rendered = rollback.render();
        let msg = format!(
            "no_changes_rollback_incomplete: no eligible non-protected improvement targets could be applied, and rollback of runtime side effects was INCOMPLETE. {rendered}"
        );
        let human = format!(
            "   {} No improvement applied (no_changes_rollback_incomplete): rollback of runtime side effects was INCOMPLETE ({rendered}).",
            Glyphs::frost()
        );
        ("no_changes_rollback_incomplete", msg, human)
    } else if rollback.repaired_side_effects() {
        let rendered = rollback.render();
        let msg = format!(
            "no_changes: no eligible non-protected improvement targets could be applied; non-workspace side effects were rolled back to baseline ({rendered})"
        );
        let human = format!(
            "   {} No improvement applied (no_changes): non-workspace side effects were rolled back to baseline ({rendered}).",
            Glyphs::frost()
        );
        ("no_changes", msg, human)
    } else {
        let msg = "no_changes: no eligible non-protected improvement targets could be applied; working tree is unchanged"
            .to_string();
        let human = format!(
            "   {} No improvement applied (no_changes): working tree is unchanged.",
            Glyphs::frost()
        );
        ("no_changes", msg, human)
    }
}

#[derive(Debug)]
pub(crate) enum ImprovePostGateOutcome {
    Applied {
        changed_files: Vec<std::path::PathBuf>,
    },
    NoChanges {
        rollback: Box<ImproveRollback>,
    },
}

#[derive(Debug)]
pub(crate) struct ImprovePostGateDiffError {
    pub(crate) status: &'static str,
    pub(crate) message: String,
}

impl std::fmt::Display for ImprovePostGateDiffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ImprovePostGateDiffError {}

/// Finalize a single `improve` cycle after `run_improvement_gates` passes:
/// classify real workspace diffs, and on `NoChanges` OR a post-gate diff error
/// ALWAYS execute `rollback_improve_tree` so clobbered `.selfware/` or
/// gitignored operator files (such as `api.secret`) are restored before
/// reporting an honest verdict.
pub(crate) async fn finalize_improve_cycle_after_gates(
    project_root: &std::path::Path,
    snapshot: &ImproveTreeSnapshot,
) -> anyhow::Result<ImprovePostGateOutcome> {
    let changed_files = match detect_improve_workspace_changes(project_root, snapshot).await {
        Ok(files) => files,
        Err(diff_err) => {
            let rollback = rollback_improve_tree(project_root, snapshot).await;
            let err_text = format!("post-gate workspace diff check failed: {diff_err:#}");
            let (status, message) = format_improve_failure_with_rollback(
                ImproveFailureStage::Gate,
                &err_text,
                &rollback,
            );
            return Err(anyhow::Error::new(ImprovePostGateDiffError {
                status,
                message,
            }));
        }
    };
    match classify_improve_cycle_changes(changed_files) {
        ImproveCycleVerdict::Applied { changed_files } => {
            Ok(ImprovePostGateOutcome::Applied { changed_files })
        }
        ImproveCycleVerdict::NoChanges => {
            let rollback = rollback_improve_tree(project_root, snapshot).await;
            Ok(ImprovePostGateOutcome::NoChanges {
                rollback: Box::new(rollback),
            })
        }
    }
}

async fn resolve_git_index_path(project_root: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::time::Duration;

    let out = run_gate_command(
        "git",
        &["rev-parse", "--git-path", "index"],
        project_root,
        Duration::from_secs(15),
    )
    .await
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8(out.stdout).ok()?;
    let trimmed = raw.trim_end_matches(&['\r', '\n'][..]);
    if trimmed.is_empty() {
        return None;
    }
    let p = std::path::Path::new(trimmed);
    let resolved = if p.is_absolute() {
        p.to_path_buf()
    } else {
        project_root.join(p)
    };
    let parent = resolved.parent()?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).ok()?;
    if let Ok(meta) = std::fs::symlink_metadata(&resolved) {
        if meta.file_type().is_symlink() || meta.file_type().is_dir() {
            return None;
        }
    }
    Some(resolved)
}

async fn restore_tracked_index_and_worktree(
    project_root: &std::path::Path,
    index_source: &str,
    worktree_source: &str,
) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static RESTORE_INDEX_SEQ: AtomicU64 = AtomicU64::new(1);

    // Build the restored index into a staged temporary `GIT_INDEX_FILE` inside
    // `.git/` and atomically rename it onto `.git/index` ONLY after `git read-tree`
    // succeeds. Because the temporary index file starts non-existent, git builds
    // a fresh index without carrying over any `--assume-unchanged` or
    // `--skip-worktree` bits set during the run — while never emptying or
    // clobbering the live `.git/index` (or partially staged blobs) if `read-tree`
    // fails.
    let Some(real_index_path) = resolve_git_index_path(project_root).await else {
        return false;
    };
    let Some(index_parent) = real_index_path.parent() else {
        return false;
    };
    let seq = RESTORE_INDEX_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged_index_path = index_parent.join(format!(
        "index.selfware_restore.{}.{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&staged_index_path);

    let read_ok = run_gate_command_with_env(
        "git",
        &["read-tree", "--reset", index_source],
        &[("GIT_INDEX_FILE", staged_index_path.as_os_str())],
        project_root,
        Duration::from_secs(60),
    )
    .await
    .map(|o| o.status.success())
    .unwrap_or(false);
    if !read_ok {
        let _ = std::fs::remove_file(&staged_index_path);
        return false;
    }

    // If `index_source` is the empty tree and git did not materialize the
    // non-existent `GIT_INDEX_FILE`, explicitly materialize a valid empty index
    // header into `staged_index_path` before the atomic rename.
    if std::fs::symlink_metadata(&staged_index_path).is_err() {
        let empty_ok = run_gate_command_with_env(
            "git",
            &["read-tree", "--empty"],
            &[("GIT_INDEX_FILE", staged_index_path.as_os_str())],
            project_root,
            Duration::from_secs(15),
        )
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
        if !empty_ok {
            let _ = std::fs::remove_file(&staged_index_path);
            return false;
        }
    }

    let staged_valid = std::fs::symlink_metadata(&staged_index_path)
        .map(|m| !m.file_type().is_symlink() && m.file_type().is_file())
        .unwrap_or(false);
    if !staged_valid {
        let _ = std::fs::remove_file(&staged_index_path);
        return false;
    }
    if crate::session::checkpoint::replace_atomically(&staged_index_path, &real_index_path).is_err()
    {
        let _ = std::fs::remove_file(&staged_index_path);
        return false;
    }

    let wt_ok = run_gate_command(
        "git",
        &[
            "restore",
            "--source",
            worktree_source,
            "--worktree",
            "--",
            ".",
        ],
        project_root,
        Duration::from_secs(60),
    )
    .await
    .map(|o| o.status.success())
    .unwrap_or(false);
    if wt_ok {
        return true;
    }

    // `git restore -- .` exits 1 when BOTH the restored index and the source
    // worktree commit contain zero tracked files (e.g., all tracked files had
    // been `git rm`'d before the run).
    let idx_empty = run_gate_command(
        "git",
        &["ls-tree", index_source],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .is_some_and(|o| o.status.success() && o.stdout.is_empty());
    let wt_empty = run_gate_command(
        "git",
        &["ls-tree", worktree_source],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .is_some_and(|o| o.status.success() && o.stdout.is_empty());
    idx_empty && wt_empty
}

/// Restore the live checkout to the pre-run snapshot captured by
/// [`snapshot_improve_tree`]:
///
/// 1. Any nested `<subdir>/.git` created during the run is removed safely
///    without following symlinks or touching sibling operator files.
/// 2. Tracked staged index is restored from `pre_run_index_tree` (or
///    `<stash>^2` / `pre_run_head`) and tracked worktree is restored separately
///    from `tracked_stash` (or `pre_run_head`), preserving partially staged
///    hunks and staged new files without moving any branch ref.
/// 3. Untracked and ignored files the agent created are deleted without ever
///    calling `remove_dir_all`, pre-existing untracked/ignored workspace and
///    `.selfware/` files are restored byte-for-byte, and un-snapshotted
///    `.selfware/` or `target/` deletions/mutations mark rollback incomplete.
/// 4. A post-rollback protected-path re-sweep runs; any protected path still
///    touched that was NOT already dirty pre-run is reported.
pub(crate) async fn rollback_improve_tree(
    project_root: &std::path::Path,
    snapshot: &ImproveTreeSnapshot,
) -> ImproveRollback {
    use std::time::Duration;

    let mut rollback = ImproveRollback::default();
    if !snapshot.hidden_index_flag_paths.is_empty() {
        rollback
            .unverified_components
            .push("hidden_index_flags".to_string());
    }
    if !snapshot.tracked_snapshot_valid {
        rollback
            .unverified_components
            .push("tracked_snapshot".to_string());
    }
    if !snapshot.tracked_files_snapshot_valid {
        rollback
            .unverified_components
            .push("tracked_files_snapshot".to_string());
    }
    if !snapshot.untracked_snapshot_valid {
        rollback
            .unverified_components
            .push("untracked_snapshot".to_string());
    }
    if !snapshot.untracked_bytes_snapshot_valid {
        rollback
            .unverified_components
            .push("untracked_bytes_snapshot".to_string());
    }
    if !snapshot.ignored_snapshot_valid {
        rollback
            .unverified_components
            .push("ignored_snapshot".to_string());
    }
    if !snapshot.ignored_bytes_snapshot_valid {
        rollback
            .unverified_components
            .push("ignored_bytes_snapshot".to_string());
    }
    if !snapshot.selfware_bytes_complete {
        rollback
            .unverified_components
            .push("selfware_bytes_incomplete".to_string());
        rollback.notes.push(
            "pre-run `.selfware/` file(s) exceeded byte-snapshot limits and could not be restored"
                .to_string(),
        );
    }
    if !snapshot.embedded_repos_scan_valid {
        rollback
            .unverified_components
            .push("embedded_repos_scan".to_string());
    }

    let mut protected_pre_run_files: std::collections::BTreeSet<std::path::PathBuf> =
        snapshot.tracked_files_before.clone();
    for p in &snapshot.hidden_index_flag_paths {
        if let Ok(norm) = normalize_rel_workspace_path(p) {
            protected_pre_run_files.insert(norm);
        }
    }
    for p in &snapshot.untracked_before {
        if let Ok(norm) = normalize_rel_workspace_path(p) {
            protected_pre_run_files.insert(norm);
        }
    }
    for p in snapshot.untracked_bytes_before.keys() {
        protected_pre_run_files.insert(p.clone());
    }
    for p in snapshot.ignored_bytes_before.keys() {
        protected_pre_run_files.insert(p.clone());
    }
    for p in snapshot.excluded_file_states_before.keys() {
        protected_pre_run_files.insert(p.clone());
    }

    let mut protected_pre_run_dirs: std::collections::BTreeSet<std::path::PathBuf> =
        snapshot.ignored_dirs_before.clone();
    for d in &snapshot.excluded_dirs_before {
        protected_pre_run_dirs.insert(d.clone());
    }
    for p in &protected_pre_run_files {
        let mut anc = p.parent();
        while let Some(dir) = anc {
            if dir.as_os_str().is_empty() {
                break;
            }
            protected_pre_run_dirs.insert(dir.to_path_buf());
            anc = dir.parent();
        }
    }
    for ig in &snapshot.ignored_before {
        if let Ok(norm) = normalize_rel_workspace_path(ig) {
            if !snapshot.ignored_bytes_snapshot_valid {
                protected_pre_run_dirs.insert(norm.clone());
            }
            let mut anc = norm.parent();
            while let Some(dir) = anc {
                if dir.as_os_str().is_empty() {
                    break;
                }
                protected_pre_run_dirs.insert(dir.to_path_buf());
                anc = dir.parent();
            }
        }
    }
    for emb in &snapshot.embedded_repos_before {
        if let Ok(norm) = normalize_rel_workspace_path(emb) {
            protected_pre_run_dirs.insert(norm);
        }
    }

    let is_protected_pre_run_file = |candidate: &std::path::Path| -> bool {
        let Ok(norm) = normalize_rel_workspace_path(candidate) else {
            return true;
        };
        if protected_pre_run_files.contains(&norm) {
            return true;
        }
        if !snapshot.excluded_inventory_complete
            && (is_target_dir_path(&norm)
                || (!snapshot.selfware_bytes_complete && is_selfware_dir_path(&norm)))
        {
            return true;
        }
        if !snapshot.ignored_bytes_snapshot_valid
            && path_is_protected_by_pre_run_ignored(&norm, &snapshot.ignored_before)
        {
            return true;
        }
        snapshot
            .embedded_repos_before
            .iter()
            .any(|emb| norm == emb.as_path() || norm.starts_with(emb.as_path()))
    };

    // 0. Remove any nested `<subdir>/.git` created during the run before
    //    `git restore` and `git ls-files --others` run, so `git init <subdir>`
    //    cannot collapse `<subdir>/` in `git ls-files --others` or block
    //    tracked restoration.
    if snapshot.pre_run_head.is_some() && snapshot.embedded_repos_scan_valid {
        let pre_embedded: std::collections::BTreeSet<&std::path::Path> = snapshot
            .embedded_repos_before
            .iter()
            .map(|p| p.as_path())
            .collect();
        match scan_embedded_git_repositories(project_root) {
            Ok(post_embedded) => {
                for repo_rel in post_embedded {
                    if pre_embedded.contains(repo_rel.as_path()) {
                        continue;
                    }
                    let git_rel = repo_rel.join(".git");
                    let git_full = project_root.join(&git_rel);
                    match remove_path_nofollow(&git_full) {
                        Ok(()) => {
                            rollback.removed_untracked.push(git_rel);
                            prune_empty_ancestor_dirs(
                                project_root,
                                git_full.parent(),
                                &protected_pre_run_dirs,
                            );
                        }
                        Err(e) => {
                            rollback.failed_untracked.push((git_rel, e.to_string()));
                        }
                    }
                }
            }
            Err(err) => {
                rollback
                    .unverified_components
                    .push("post_run_embedded_repos_scan".to_string());
                rollback.notes.push(err);
            }
        }
    }

    // 1. Tracked restore (index + worktree restored from their distinct pre-run trees).
    // Refuse `git restore` when `assume-unchanged` or `skip-worktree` flags were
    // present pre-run (`hidden_index_flag_paths` non-empty), and never fall back
    // to `pre_run_head` unless `tracked_snapshot_valid` proved `git stash create`,
    // `git write-tree`, `git ls-files -v`, and `git status --porcelain` succeeded
    // on a clean tracked tree.
    let worktree_source = if !snapshot.hidden_index_flag_paths.is_empty() {
        None
    } else if let Some(ref stash_sha) = snapshot.tracked_stash {
        Some(stash_sha.clone())
    } else if snapshot.tracked_snapshot_valid && snapshot.porcelain_snapshot_valid {
        snapshot.pre_run_head.clone()
    } else {
        None
    };
    let index_source = if worktree_source.is_none() {
        None
    } else if let Some(ref idx_tree) = snapshot.pre_run_index_tree {
        Some(idx_tree.clone())
    } else if let Some(ref stash_sha) = snapshot.tracked_stash {
        Some(format!("{stash_sha}^2"))
    } else {
        snapshot.pre_run_head.clone()
    };
    let mut needs_tracked_restore_retry = false;
    match (index_source.as_deref(), worktree_source.as_deref()) {
        (Some(idx_src), Some(wt_src)) => {
            let ok = restore_tracked_index_and_worktree(project_root, idx_src, wt_src).await;
            rollback.restored_tracked = ok;
            if !ok {
                needs_tracked_restore_retry = true;
            }
        }
        _ if !snapshot.hidden_index_flag_paths.is_empty() => {
            let listed: Vec<String> = snapshot
                .hidden_index_flag_paths
                .iter()
                .map(|p| format!("'{}'", p.display()))
                .collect();
            rollback.notes.push(format!(
                "pre-run workspace contains assume-unchanged or skip-worktree tracked file(s) ({}) — \
                 refusing `git restore` to protect hidden operator edits",
                listed.join(", ")
            ));
        }
        _ if snapshot.pre_run_head.is_some() && !snapshot.tracked_snapshot_valid => {
            rollback.notes.push(
                "pre-run `git stash create` / `git status` snapshot did not complete cleanly — \
                 refusing `git restore --source HEAD` to protect pre-run tracked edits"
                    .to_string(),
            );
        }
        _ => {
            rollback.notes.push(
                "no git snapshot and no pre-run HEAD — the tracked tree was left as-is".to_string(),
            );
        }
    }

    // 2. Untracked & ignored operator file bookkeeping and byte-for-byte restoration.
    // Refuse to diff/unlink untracked files if there was no pre-run git HEAD
    // (unborn or non-git workspace) or if pre-run/post-run `git ls-files` capture
    // failed; and never delete paths that existed before the run.
    if snapshot.pre_run_head.is_none() {
        rollback
            .unverified_components
            .push("missing_pre_run_head".to_string());
        rollback.notes.push(
            "no pre-run git HEAD — skipped untracked file cleanup to protect operator files"
                .to_string(),
        );
    } else if snapshot.untracked_snapshot_valid && snapshot.ignored_snapshot_valid {
        let untracked_after_out = run_gate_command(
            "git",
            &["ls-files", "--others", "--exclude-standard", "-z"],
            project_root,
            Duration::from_secs(30),
        )
        .await
        .ok()
        .filter(|o| o.status.success());
        if let Some(out) = untracked_after_out {
            let untracked_after = parse_untracked_nul_list(&out.stdout);
            let created_untracked =
                untracked_created_during_run(&snapshot.untracked_before, &untracked_after);
            for created in created_untracked {
                let Ok(norm_created) = normalize_rel_workspace_path(&created) else {
                    continue;
                };
                let full = project_root.join(&norm_created);
                match std::fs::symlink_metadata(&full) {
                    Ok(m) if m.file_type().is_dir() => {
                        remove_newly_created_in_dir(
                            project_root,
                            &norm_created,
                            &is_protected_pre_run_file,
                            &protected_pre_run_dirs,
                            snapshot.tracked_files_snapshot_valid,
                            &mut rollback,
                        );
                    }
                    Ok(_) => {
                        if is_protected_pre_run_file(&norm_created) {
                            continue;
                        }
                        match std::fs::remove_file(&full) {
                            Ok(()) => {
                                rollback.removed_untracked.push(created);
                                prune_empty_ancestor_dirs(
                                    project_root,
                                    full.parent(),
                                    &protected_pre_run_dirs,
                                );
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => {
                                rollback.failed_untracked.push((created, e.to_string()));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        rollback.failed_untracked.push((created, e.to_string()));
                    }
                }
            }
        } else {
            rollback
                .unverified_components
                .push("post_run_untracked_scan".to_string());
            rollback.notes.push(
                "post-run `git ls-files --others` failed — skipped untracked file cleanup \
                 to avoid misclassifying workspace files"
                    .to_string(),
            );
        }

        // Restore every byte-snapshotted pre-existing untracked and non-internal
        // ignored operator file before cleaning newly-created ignored files.
        if snapshot.untracked_bytes_snapshot_valid {
            for (rel, snap_file) in &snapshot.untracked_bytes_before {
                match restore_snapshotted_workspace_file(project_root, rel, snap_file) {
                    Ok(true) => rollback.restored_operator_files.push(rel.clone()),
                    Ok(false) => {}
                    Err(err) => rollback.failed_restores.push((rel.clone(), err)),
                }
            }
        }
        if snapshot.ignored_bytes_snapshot_valid {
            for (rel, snap_file) in &snapshot.ignored_bytes_before {
                match restore_snapshotted_workspace_file(project_root, rel, snap_file) {
                    Ok(true) => rollback.restored_operator_files.push(rel.clone()),
                    Ok(false) => {}
                    Err(err) => rollback.failed_restores.push((rel.clone(), err)),
                }
            }
        }

        // Remove any newly-created ignored workspace (and `.selfware/` or `target/`
        // when their pre-run inventory is complete) files.
        if snapshot.ignored_bytes_snapshot_valid && snapshot.tracked_files_snapshot_valid {
            let ignored_after_out = run_gate_command(
                "git",
                &[
                    "ls-files",
                    "--others",
                    "-i",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ],
                project_root,
                Duration::from_secs(30),
            )
            .await
            .ok()
            .filter(|o| o.status.success());
            if let Some(ig_out) = ignored_after_out {
                for ig_after in parse_untracked_nul_list(&ig_out.stdout) {
                    let Ok(norm_ig) = normalize_rel_workspace_path(&ig_after) else {
                        continue;
                    };
                    if is_git_metadata_path(&norm_ig) {
                        continue;
                    }
                    if is_target_dir_path(&norm_ig) && !snapshot.excluded_inventory_complete {
                        continue;
                    }
                    if is_selfware_dir_path(&norm_ig)
                        && !snapshot.selfware_bytes_complete
                        && !snapshot.excluded_inventory_complete
                    {
                        continue;
                    }
                    let full_ig = project_root.join(&norm_ig);
                    match std::fs::symlink_metadata(&full_ig) {
                        Ok(m) if m.file_type().is_dir() => {
                            remove_newly_created_in_dir(
                                project_root,
                                &norm_ig,
                                &is_protected_pre_run_file,
                                &protected_pre_run_dirs,
                                snapshot.tracked_files_snapshot_valid,
                                &mut rollback,
                            );
                        }
                        Ok(_) => {
                            if is_protected_pre_run_file(&norm_ig) {
                                continue;
                            }
                            match std::fs::remove_file(&full_ig) {
                                Ok(()) => {
                                    rollback.removed_untracked.push(norm_ig);
                                    prune_empty_ancestor_dirs(
                                        project_root,
                                        full_ig.parent(),
                                        &protected_pre_run_dirs,
                                    );
                                }
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                                Err(e) => {
                                    rollback.failed_untracked.push((norm_ig, e.to_string()));
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            rollback.failed_untracked.push((norm_ig, e.to_string()));
                        }
                    }
                }
            } else {
                rollback
                    .unverified_components
                    .push("post_run_ignored_scan".to_string());
            }
        }

        if snapshot.ignored_bytes_snapshot_valid {
            for dir_rel in &snapshot.ignored_dirs_before {
                if is_selfware_dir_path(dir_rel) && !snapshot.selfware_bytes_complete {
                    continue;
                }
                let target_dir = project_root.join(dir_rel);
                let already_real_dir = std::fs::symlink_metadata(&target_dir)
                    .map(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
                    .unwrap_or(false);
                if !already_real_dir {
                    match crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(
                        &target_dir,
                    ) {
                        Ok(()) => {
                            if let Err(e) = std::fs::create_dir_all(&target_dir) {
                                rollback
                                    .failed_restores
                                    .push((dir_rel.clone(), e.to_string()));
                            } else {
                                rollback.restored_operator_files.push(dir_rel.clone());
                            }
                        }
                        Err(e) => {
                            rollback
                                .failed_restores
                                .push((dir_rel.clone(), e.to_string()));
                        }
                    }
                }
            }
        }

        // Report any pre-existing untracked workspace file still missing after
        // the byte-restore attempt (e.g., if byte snapshotting was degraded or
        // an un-snapshotted `target/` file was deleted).
        let present_pre_untracked: Vec<std::path::PathBuf> = snapshot
            .untracked_before
            .iter()
            .filter(|pre_untracked| {
                normalize_rel_workspace_path(pre_untracked)
                    .map(|norm| {
                        is_git_metadata_path(&norm)
                            || std::fs::symlink_metadata(project_root.join(&norm)).is_ok()
                    })
                    .unwrap_or(true)
            })
            .cloned()
            .collect();
        rollback.deleted_pre_existing_untracked =
            untracked_removed_during_run(&snapshot.untracked_before, &present_pre_untracked);
    } else {
        rollback.notes.push(
            "pre-run `git ls-files --others` snapshot failed — skipped untracked file cleanup \
             to protect pre-existing operator files"
                .to_string(),
        );
    }

    // Verify pre-existing `.selfware/` and `target/` directories and un-snapshotted
    // files (`excluded_file_states_before` / `excluded_dirs_before`). Any deletion,
    // mutation, or truncated inventory marks rollback incomplete.
    let mut unrestored_excluded_damage = !snapshot.excluded_inventory_complete;
    let mut damaged_excluded_paths: Vec<std::path::PathBuf> = Vec::new();
    for (rel_path, pre_state) in &snapshot.excluded_file_states_before {
        let full = project_root.join(rel_path);
        match std::fs::symlink_metadata(&full) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                unrestored_excluded_damage = true;
                rollback
                    .deleted_pre_existing_untracked
                    .push(rel_path.clone());
            }
            Err(_) => {
                unrestored_excluded_damage = true;
                damaged_excluded_paths.push(rel_path.clone());
            }
            Ok(_) => {
                let mut file_budget = pre_state.byte_len.unwrap_or(0);
                if compute_excluded_entry_state(&full, &mut file_budget).as_ref() != Some(pre_state)
                {
                    unrestored_excluded_damage = true;
                    damaged_excluded_paths.push(rel_path.clone());
                }
            }
        }
    }
    for dir_rel in &snapshot.excluded_dirs_before {
        let full_dir = project_root.join(dir_rel);
        let dir_intact = std::fs::symlink_metadata(&full_dir)
            .map(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
            .unwrap_or(false);
        if !dir_intact {
            unrestored_excluded_damage = true;
            rollback
                .deleted_pre_existing_untracked
                .push(dir_rel.clone());
        }
    }
    rollback.deleted_pre_existing_untracked.sort();
    rollback.deleted_pre_existing_untracked.dedup();
    if unrestored_excluded_damage {
        rollback
            .unverified_components
            .push("unrestored_excluded_dir".to_string());
        if !snapshot.excluded_inventory_complete {
            rollback.notes.push(
                "pre-run `.selfware/` or `target/` inventory exceeded scan bounds or could not be read — \
                 cannot verify excluded directories are intact"
                    .to_string(),
            );
        }
        if !damaged_excluded_paths.is_empty() {
            let listed: Vec<String> = damaged_excluded_paths
                .iter()
                .take(10)
                .map(|p| p.display().to_string())
                .collect();
            rollback.notes.push(format!(
                "{} pre-existing excluded file(s) under `.selfware/` or `target/` were modified and could not be byte-restored: {}",
                damaged_excluded_paths.len(),
                listed.join(", ")
            ));
        }
    }

    // Retry tracked restore once if an agent-created untracked directory blocked
    // the initial `git restore`.
    if needs_tracked_restore_retry {
        if let (Some(idx_src), Some(wt_src)) = (index_source.as_deref(), worktree_source.as_deref())
        {
            let ok = restore_tracked_index_and_worktree(project_root, idx_src, wt_src).await;
            rollback.restored_tracked = ok;
            if !ok {
                rollback.notes.push(
                    "`git restore` of the tracked tree failed — the tree may still contain \
                     the agent's edits"
                        .to_string(),
                );
            }
        }
    }

    // 3. Commits the agent left on the branch (reported, not dropped: doing
    //    so would rewrite history the operator may have touched).
    if let Some(head) = &snapshot.pre_run_head {
        let range = format!("{head}..HEAD");
        let rev_count = run_gate_command(
            "git",
            &["rev-list", "--count", &range],
            project_root,
            Duration::from_secs(30),
        )
        .await
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<usize>()
                .ok()
        });
        match rev_count {
            Some(n) => rollback.committed_since_head = n,
            None => rollback
                .unverified_components
                .push("committed_since_head_check".to_string()),
        }
    }

    // 4. Post-rollback protected-path re-sweep: report anything still
    //    touched that was not already dirty pre-run (the operator's own
    //    pre-run dirty files were restored faithfully and are not damage).
    let porcelain_after = run_gate_command(
        "git",
        &["status", "--porcelain", "--untracked-files=all"],
        project_root,
        Duration::from_secs(30),
    )
    .await
    .ok()
    .filter(|o| o.status.success());
    let mut still_dirty = match porcelain_after {
        Some(o) => porcelain_paths(&o.stdout),
        None => {
            rollback
                .unverified_components
                .push("post_rollback_porcelain_check".to_string());
            Vec::new()
        }
    };
    if let Some(head) = &snapshot.pre_run_head {
        match run_gate_command(
            "git",
            &["diff", "--name-status", "--no-renames", head],
            project_root,
            Duration::from_secs(30),
        )
        .await
        .ok()
        .filter(|o| o.status.success())
        {
            Some(o) => still_dirty.extend(diff_name_status_paths(&o.stdout)),
            None => rollback
                .unverified_components
                .push("post_rollback_diff_check".to_string()),
        }
    }
    let pre_run_dirty: std::collections::BTreeSet<&std::path::Path> =
        snapshot.pre_run_dirty.iter().map(|p| p.as_path()).collect();
    let remaining_protected: Vec<std::path::PathBuf> = still_dirty
        .into_iter()
        .filter(|p| !pre_run_dirty.contains(p.as_path()) && crate::evolution::is_protected(p))
        .collect();
    if !remaining_protected.is_empty() {
        let listed: Vec<String> = remaining_protected
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        rollback.notes.push(format!(
            "protected path(s) still modified after rollback: {}",
            listed.join(", ")
        ));
        rollback.remaining_protected_paths = remaining_protected;
    }

    rollback
}

/// Write a report or policy artifact under `<repo_root>/.selfware/<rel_path>`,
/// refusing symlinks on any ancestor of `repo_root`, `.selfware`, any intermediate
/// directory, or the target file.
pub(crate) fn write_selfware_artifact_checked(
    repo_root: &std::path::Path,
    rel_path: &std::path::Path,
    contents: impl AsRef<[u8]>,
) -> Result<std::path::PathBuf> {
    if rel_path.as_os_str().is_empty() || rel_path.file_name().is_none() {
        anyhow::bail!(
            "Refusing empty or filename-less artifact path: {}",
            rel_path.display()
        );
    }
    for component in rel_path.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            anyhow::bail!(
                "Refusing relative/non-normal artifact component in {}",
                rel_path.display()
            );
        }
    }
    let selfware_dir = repo_root.join(".selfware");
    let mut target_parent = repo_root.to_path_buf();
    for component in std::path::Path::new(".selfware")
        .components()
        .chain(rel_path.parent().into_iter().flat_map(|p| p.components()))
    {
        let std::path::Component::Normal(part) = component else {
            anyhow::bail!(
                "Refusing relative/non-normal artifact component in {}",
                rel_path.display()
            );
        };
        target_parent.push(part);
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&target_parent)?;
    std::fs::create_dir_all(&target_parent)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&target_parent)?;
    let target = selfware_dir.join(rel_path);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "Refusing to overwrite symlinked artifact file: {}",
                target.display()
            );
        }
    }
    crate::session::checkpoint::write_bytes_atomically(&target, contents.as_ref(), 0o600)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&target_parent)?;
    Ok(target)
}

pub(crate) struct EvolveArmsArgs {
    pub(crate) repo_root: std::path::PathBuf,
    pub(crate) arms_file: Option<std::path::PathBuf>,
    pub(crate) consensus: usize,
    pub(crate) replicates: usize,
    pub(crate) parallel: usize,
    pub(crate) bench_cmd: Option<String>,
    pub(crate) arm_sandbox: bool,
    pub(crate) keep_arms: bool,
    pub(crate) dry_run: bool,
}

/// `selfware evolve --workflow arms`: build, test and benchmark candidate
/// arms against the baseline in quarantined snapshots and report the
/// verdict. Nothing is applied to the repository.
pub(crate) async fn run_evolve_arms(a: EvolveArmsArgs) -> Result<()> {
    use crate::evolve::multi_arm_runner::{
        MultiArmConfig, MultiArmEvolutionRunner, OptimizationArm,
    };
    use crate::safety::quarantine::{HostToolchain, QuarantineOptions, RegistryMode};
    use anyhow::Context as _;

    let arms_file = a
        .arms_file
        .ok_or_else(|| anyhow::anyhow!("--workflow arms needs --arms-file <arms.json>"))?;
    let arms_meta = std::fs::symlink_metadata(&arms_file)
        .with_context(|| format!("inspecting {}", arms_file.display()))?;
    if arms_meta.file_type().is_symlink() {
        anyhow::bail!(
            "Refusing to read symlinked arms file: {}",
            arms_file.display()
        );
    }
    const MAX_ARMS_FILE_BYTES: u64 = 16 * 1024 * 1024;
    if arms_meta.len() > MAX_ARMS_FILE_BYTES {
        anyhow::bail!(
            "Arms file '{}' is too large ({} bytes, max {} bytes)",
            arms_file.display(),
            arms_meta.len(),
            MAX_ARMS_FILE_BYTES
        );
    }
    let arms: Vec<OptimizationArm> = serde_json::from_str(
        &crate::tools::file::read_to_string_capped(&arms_file, MAX_ARMS_FILE_BYTES)
            .with_context(|| format!("reading {}", arms_file.display()))?,
    )
    .with_context(|| format!("parsing {}", arms_file.display()))?;
    let bench_command = match a.bench_cmd {
        Some(cmd) => Some(
            shlex::split(&cmd)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!("--bench-cmd `{cmd}` is not a valid command line")
                })?,
        ),
        None => None,
    };
    let config = MultiArmConfig {
        consensus_threshold: a.consensus,
        replicates: a.replicates,
        bench_command,
        parallel: a.parallel.max(1),
        quarantine: QuarantineOptions {
            registry: RegistryMode::CloneOrEmpty,
            sandbox: a.arm_sandbox,
        },
        keep_arms: a.keep_arms,
        ..Default::default()
    };
    let json_mode = crate::output::is_json_mode();
    let scratch = std::env::temp_dir().join("selfware-evolve-arms");
    if !json_mode {
        println!(
            "   {} arm(s) from {}; consensus {}; {} benchmark replicate(s); bench: {}; sandbox: {}",
            arms.len(),
            arms_file.display(),
            config.consensus_threshold,
            config.replicates,
            config.bench_command.as_ref().map_or(
                "none (no fitness is measured; no arm can pass)".to_string(),
                |c| c.join(" ")
            ),
            if a.arm_sandbox {
                "sandbox-exec"
            } else {
                "off (no filesystem sandbox)"
            },
        );
    }
    if arms.is_empty() {
        let msg = format!(
            "no improvements attempted: arms file '{}' contains 0 candidate arms",
            arms_file.display()
        );
        emit_json_failure_if_active("evolve", Some("arms"), "no_improvements_attempted", &msg);
        anyhow::bail!("{msg}");
    }
    if a.dry_run {
        if json_mode {
            emit_json_payload(&serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "arms",
                "status": "dry_run",
                "dry_run": true,
                "arms_count": arms.len(),
                "scratch_dir": scratch,
            }));
        } else {
            println!(
                "   Dry-run mode: nothing built. Arm directories would go under {}",
                scratch.display()
            );
        }
        return Ok(());
    }
    let host = HostToolchain::detect(&a.repo_root)?;
    let report = MultiArmEvolutionRunner::new(config.consensus_threshold, &scratch)
        .run_quarantined(&a.repo_root, "HEAD", &arms, &host, &config)
        .await?;
    let rel_report = std::path::PathBuf::from("evolve-arms").join(format!(
        "{}.json",
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ")
    ));
    let path = match write_selfware_artifact_checked(
        &a.repo_root,
        &rel_report,
        serde_json::to_string_pretty(&report)?,
    ) {
        Ok(p) => p,
        Err(e) => {
            let err_msg = format!("Failed to write evolve arms report: {e:#}");
            if !json_mode {
                eprintln!("   {err_msg}");
            }
            emit_json_failure_if_active("evolve", Some("arms"), "report_write_failed", &err_msg);
            anyhow::bail!("{err_msg}");
        }
    };
    let (arms_json, arms_err) = build_evolve_arms_cli_outcome(
        report.consensus_met,
        report.passing_arms,
        report.total_arms,
        &path,
    );
    if json_mode {
        emit_json_payload(&arms_json);
        if arms_err.is_some() {
            crate::mark_failure_reported();
        }
    } else {
        println!("{}", report.to_pr_markdown());
        println!(
            "   Report: {} (nothing was applied to the repository; the winning diff is in the report)",
            path.display()
        );
        if let Some(ref msg) = arms_err {
            eprintln!("   {msg}");
        }
    }
    if let Some(msg) = arms_err {
        anyhow::bail!("{msg}");
    }
    Ok(())
}

pub(crate) fn build_evolve_arms_cli_outcome(
    consensus_met: bool,
    passing_arms: usize,
    total_arms: usize,
    report_path: &std::path::Path,
) -> (serde_json::Value, Option<String>) {
    if consensus_met {
        (
            serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "arms",
                "status": "consensus_met",
                "consensus_met": true,
                "passing_arms": passing_arms,
                "total_arms": total_arms,
                "report_path": report_path,
            }),
            None,
        )
    } else {
        let msg = format!(
            "no consensus met across candidate arms ({passing_arms}/{total_arms} passing; nothing landed)"
        );
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "arms",
                "status": "no_consensus",
                "consensus_met": false,
                "passing_arms": passing_arms,
                "total_arms": total_arms,
                "report_path": report_path,
                "error": msg,
            }),
            Some(msg),
        )
    }
}

pub(crate) fn build_evolve_rsi_cli_outcome(
    verdict: &RsiCliVerdict,
) -> Option<(serde_json::Value, Option<String>)> {
    match verdict {
        RsiCliVerdict::Improved {
            iterations_run,
            attempts_run,
            improvements_landed,
        } => Some((
            serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "rsi",
                "status": "improved",
                "iterations_run": iterations_run,
                "attempts_run": attempts_run,
                "improvements_landed": improvements_landed,
            }),
            None,
        )),
        RsiCliVerdict::NoImprovementsLanded {
            iterations_run,
            attempts_run,
        } => {
            let msg = format!(
                "no improvements landed ({iterations_run} iteration(s), {attempts_run} attempt(s) evaluated, 0 improvements)"
            );
            Some((
                serde_json::json!({
                    "ok": false,
                    "command": "evolve",
                    "workflow": "rsi",
                    "status": "no_improvements_landed",
                    "iterations_run": iterations_run,
                    "attempts_run": attempts_run,
                    "improvements_landed": 0,
                    "error": msg,
                }),
                Some(msg),
            ))
        }
        _ => None,
    }
}

pub(crate) fn build_evolve_default_cli_outcome(
    outcome: &str,
    generations_run: usize,
    landed: usize,
    duration_secs: f64,
) -> (serde_json::Value, Option<String>) {
    if landed > 0 {
        (
            serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "default",
                "status": "improved",
                "outcome": outcome,
                "generations_run": generations_run,
                "improvements_landed": landed,
                "duration_secs": duration_secs,
            }),
            None,
        )
    } else {
        let msg = format!(
            "no improvements landed ({generations_run} generation(s) evaluated, 0 improvements)"
        );
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "default",
                "status": "no_improvements_landed",
                "outcome": outcome,
                "generations_run": generations_run,
                "improvements_landed": 0,
                "duration_secs": duration_secs,
                "error": msg,
            }),
            Some(msg),
        )
    }
}

pub(crate) fn build_evolve_replay_cli_outcome(
    dry_run: bool,
    replay_status: &str,
    trees_loaded: usize,
    total_attempts: usize,
    report_path: Option<&std::path::Path>,
    outcome: &crate::evolution::replay::ReplayValidationOutcome,
) -> (serde_json::Value, Option<String>) {
    if dry_run {
        let msg = format!(
            "dry-run: replay validation report and active policy were not written to disk (evaluated status: {replay_status})"
        );
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "replay",
                "status": "dry_run",
                "dry_run": true,
                "evaluated_status": replay_status,
                "trees_loaded": trees_loaded,
                "total_attempts": total_attempts,
                "report_path": serde_json::Value::Null,
                "active_policy_written": false,
                "outcome": outcome,
                "error": msg,
            }),
            Some(msg),
        )
    } else if let Some(path) = report_path {
        (
            serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "replay",
                "status": replay_status,
                "dry_run": false,
                "trees_loaded": trees_loaded,
                "total_attempts": total_attempts,
                "report_path": path,
                "outcome": outcome,
            }),
            None,
        )
    } else {
        let msg = "replay validation report was not written to disk".to_string();
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "replay",
                "status": "report_not_written",
                "dry_run": false,
                "trees_loaded": trees_loaded,
                "total_attempts": total_attempts,
                "report_path": serde_json::Value::Null,
                "outcome": outcome,
                "error": msg,
            }),
            Some(msg),
        )
    }
}

pub(crate) fn build_evolve_investigate_cli_outcome(
    dry_run: bool,
    attempts_analyzed: usize,
    report_path: Option<&std::path::Path>,
) -> (serde_json::Value, Option<String>) {
    if dry_run {
        let msg = "dry-run: investigative report was not written to disk".to_string();
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "investigate",
                "status": "dry_run",
                "dry_run": true,
                "attempts_analyzed": attempts_analyzed,
                "report_path": serde_json::Value::Null,
                "error": msg,
            }),
            Some(msg),
        )
    } else if let Some(path) = report_path {
        (
            serde_json::json!({
                "ok": true,
                "command": "evolve",
                "workflow": "investigate",
                "status": "completed",
                "dry_run": false,
                "attempts_analyzed": attempts_analyzed,
                "report_path": path,
            }),
            None,
        )
    } else {
        let msg = "investigative report was not written to disk".to_string();
        (
            serde_json::json!({
                "ok": false,
                "command": "evolve",
                "workflow": "investigate",
                "status": "report_not_written",
                "dry_run": false,
                "attempts_analyzed": attempts_analyzed,
                "report_path": serde_json::Value::Null,
                "error": msg,
            }),
            Some(msg),
        )
    }
}

pub(crate) async fn handle_improve_command(
    config: Config,
    ctx: &WorkshopContext,
    quiet: bool,
    dry_run: bool,
    continuous: bool,
    max_cycles: usize,
) -> Result<()> {
    use crate::cognitive::self_edit::SelfEditOrchestrator;

    let json_mode = crate::output::is_json_mode();
    if !quiet && !json_mode {
        println!("{}", render_header(ctx));
        println!(
            "\n{} {}\n",
            Glyphs::gear(),
            "Self-Improvement Analysis".workshop_title()
        );
    }

    let project_root = std::env::current_dir()?;
    if let Err(e) = crate::safety::killswitch::check_killswitch(Some(&project_root)) {
        let msg = format!("Killswitch active: {e}");
        if !json_mode {
            eprintln!("Killswitch active: autonomous improvement disabled ({e})");
        }
        emit_json_failure_if_active("improve", None, "halted_by_killswitch", &msg);
        return Err(anyhow::Error::new(crate::errors::SelfwareError::Safety(
            crate::errors::SafetyError::KillswitchActive {
                reason: e.to_string(),
            },
        )));
    }
    let orchestrator = SelfEditOrchestrator::new(project_root.clone());
    let targets = orchestrator.analyze_self();

    if targets.is_empty() {
        if dry_run {
            if json_mode {
                emit_json_payload(&serde_json::json!({
                    "ok": true,
                    "command": "improve",
                    "status": "dry_run",
                    "dry_run": true,
                    "targets_found": 0,
                    "changes_applied": 0,
                }));
            } else {
                println!(
                    "   {} No improvement targets found. The codebase looks good!",
                    Glyphs::bloom()
                );
            }
            return Ok(());
        }
        let msg = "no_changes: no improvement targets found; working tree is unchanged";
        if json_mode {
            emit_json_failure_if_active("improve", None, "no_changes", msg);
        } else {
            println!(
                "   {} No improvement targets found (no_changes): no changes applied.",
                Glyphs::leaf()
            );
        }
        return Err(anyhow::anyhow!("{msg}"));
    }

    if !json_mode {
        println!(
            "   {} Found {} improvement targets:\n",
            Glyphs::magnifier(),
            targets.len().to_string().emphasis()
        );

        for (i, target) in targets.iter().take(10).enumerate() {
            let file_info = target.file.as_deref().unwrap_or("(no specific file)");
            println!(
                "   {}. [{}] {} (priority: {:.2})",
                i + 1,
                target.category,
                target.description,
                target.priority
            );
            println!(
                "      File: {} | Source: {:?}",
                file_info.path_local(),
                target.source
            );
        }
    }

    if dry_run {
        if json_mode {
            emit_json_payload(&serde_json::json!({
                "ok": true,
                "command": "improve",
                "status": "dry_run",
                "dry_run": true,
                "targets_found": targets.len(),
                "changes_applied": 0,
            }));
        } else {
            println!("\n   {} Dry-run mode: no changes applied.", Glyphs::leaf());
        }
        return Ok(());
    }

    let cycles = if continuous { max_cycles } else { 1 };
    crate::cli::preflight_llm_endpoint(&config).await?;

    // Capture a pre-command baseline snapshot BEFORE `Agent::new` initializes
    // `.selfware/checkpoints`, so an early `NoChanges` / zero-eligible-target
    // exit can also restore `.selfware/` and any operator files cleanly.
    let initial_head = current_head_sha(&project_root).await;
    let initial_snapshot = snapshot_improve_tree(&project_root, initial_head.as_deref()).await;
    if !initial_snapshot.is_rollback_safe() {
        let reason = initial_snapshot
            .snapshot_failure_reason()
            .unwrap_or_else(|| {
                "pre-run workspace snapshot failed — refusing to mutate live tree".to_string()
            });
        if !json_mode {
            eprintln!("   {} {reason}", Glyphs::frost());
        }
        emit_json_failure_if_active("improve", None, "snapshot_failed", &reason);
        return Err(anyhow::anyhow!("{reason}"));
    }

    let mut agent = Agent::new(config)
        .await?
        .with_confirmation_timeout(ONE_SHOT_CONFIRM_TIMEOUT);

    let mut applied_cycles = 0usize;
    let mut all_changed_files: Vec<std::path::PathBuf> = Vec::new();
    let mut initial_snapshot_opt = Some((initial_head, initial_snapshot));

    for cycle in 0..cycles {
        if let Err(e) = crate::safety::killswitch::check_killswitch(Some(&project_root)) {
            let msg = format!("Killswitch active: {e}");
            if !json_mode {
                eprintln!("Killswitch tripped during improvement loop: {e}");
            }
            emit_json_failure_if_active("improve", None, "halted_by_killswitch", &msg);
            return Err(anyhow::Error::new(crate::errors::SelfwareError::Safety(
                crate::errors::SafetyError::KillswitchActive {
                    reason: e.to_string(),
                },
            )));
        }
        let targets = orchestrator.analyze_self();
        // Protected-path gate, shared with the evolution daemon
        // (evolution::is_protected): filter out protected targets BEFORE
        // calling select_target so a high-priority protected target does not
        // cause an infinite skip loop across cycles.
        let targets: Vec<_> = targets
            .into_iter()
            .filter(|t| {
                let is_protected = t
                    .file
                    .as_deref()
                    .is_some_and(|f| crate::evolution::is_protected(std::path::Path::new(f)));
                if is_protected && !json_mode {
                    println!(
                        "   {} Skipping target: '{}' is a protected path (self-modification \
                         safety policy) — the improvement agent must not edit it.",
                        Glyphs::frost(),
                        t.file.as_deref().unwrap_or("(no file)")
                    );
                }
                !is_protected
            })
            .collect();
        let Some(target) = orchestrator.select_target(&targets) else {
            if !json_mode {
                println!(
                    "\n   {} No more eligible improvement targets.",
                    Glyphs::leaf()
                );
            }
            break;
        };

        if !json_mode {
            println!(
                "\n   {} Cycle {}/{}: applying '{}'",
                Glyphs::gear(),
                cycle + 1,
                cycles,
                target.description
            );
        }

        // Capture the pre-run HEAD so the post-run gate can also see
        // changes the agent COMMITTED during the run (those vanish
        // from `git status --porcelain`; follow-up review finding),
        // and snapshot the whole pre-run tree so a failed or `NoChanges`
        // cycle can roll the live checkout back cleanly.
        let (pre_run_head, snapshot) = if let Some(init_pair) = initial_snapshot_opt.take() {
            init_pair
        } else {
            let head = current_head_sha(&project_root).await;
            let snap = snapshot_improve_tree(&project_root, head.as_deref()).await;
            if !snap.is_rollback_safe() {
                let reason = snap.snapshot_failure_reason().unwrap_or_else(|| {
                    "pre-run workspace snapshot failed — refusing to mutate live tree".to_string()
                });
                if !json_mode {
                    eprintln!("   {} {reason}", Glyphs::frost());
                }
                emit_json_failure_if_active("improve", None, "snapshot_failed", &reason);
                return Err(anyhow::anyhow!("{reason}"));
            }
            (head, snap)
        };

        let prompt = orchestrator.build_improvement_prompt(target);
        match agent.run_task(&prompt).await {
            Ok(()) => {
                // Ok from the agent means "task finished", not "the
                // codebase still passes the gates" or "an actual change landed".
                // Run pre-commit-style gates AND verify a real workspace diff
                // occurred relative to the pre-run baseline before claiming
                // `"Improvement applied successfully"`.
                match run_improvement_gates(&project_root, pre_run_head.as_deref()).await {
                    Ok(()) => {
                        match finalize_improve_cycle_after_gates(&project_root, &snapshot).await {
                            Ok(ImprovePostGateOutcome::Applied { changed_files }) => {
                                applied_cycles += 1;
                                if !json_mode {
                                    println!(
                                        "   {} Improvement applied successfully ({} file(s) changed).",
                                        Glyphs::bloom(),
                                        changed_files.len()
                                    );
                                }
                                all_changed_files.extend(changed_files);
                            }
                            Ok(ImprovePostGateOutcome::NoChanges { rollback }) => {
                                let (status, error_msg, human_line) =
                                    format_improve_no_changes_with_rollback(&rollback);
                                if !json_mode {
                                    println!("{human_line}");
                                }
                                emit_json_failure_if_active("improve", None, status, &error_msg);
                                return Err(anyhow::anyhow!("{error_msg}"));
                            }
                            Err(post_err) => {
                                let (status, msg) = if let Some(typed) =
                                    post_err.downcast_ref::<ImprovePostGateDiffError>()
                                {
                                    (typed.status, typed.message.clone())
                                } else {
                                    let rollback =
                                        rollback_improve_tree(&project_root, &snapshot).await;
                                    let err_text = format!("{post_err:#}");
                                    format_improve_failure_with_rollback(
                                        ImproveFailureStage::Gate,
                                        &err_text,
                                        &rollback,
                                    )
                                };
                                if !json_mode {
                                    eprintln!("   {} {msg}", Glyphs::frost());
                                }
                                emit_json_failure_if_active("improve", None, status, &msg);
                                return Err(anyhow::anyhow!("{msg}"));
                            }
                        }
                    }
                    Err(gate_err) => {
                        let rollback = rollback_improve_tree(&project_root, &snapshot).await;
                        let err_text = format!("{gate_err:#}");
                        let (status, msg) = format_improve_failure_with_rollback(
                            ImproveFailureStage::Gate,
                            &err_text,
                            &rollback,
                        );
                        emit_json_failure_if_active("improve", None, status, &msg);
                        return Err(anyhow::anyhow!("{msg}"));
                    }
                }
            }
            Err(e) => {
                if !json_mode {
                    println!("   {} Improvement failed: {}", Glyphs::frost(), e);
                }
                let rollback = rollback_improve_tree(&project_root, &snapshot).await;
                let err_text = format!("{e:#}");
                let (status, msg) = format_improve_failure_with_rollback(
                    ImproveFailureStage::Agent,
                    &err_text,
                    &rollback,
                );
                emit_json_failure_if_active("improve", None, status, &msg);
                return Err(anyhow::anyhow!("{msg}"));
            }
        }
    }

    if applied_cycles == 0 {
        let (status, msg, human_line) = if let Some((_, ref snap)) = initial_snapshot_opt {
            let rollback = rollback_improve_tree(&project_root, snap).await;
            format_no_eligible_targets_with_rollback(&rollback)
        } else {
            (
                "no_changes",
                "no_changes: no eligible non-protected improvement targets could be applied; working tree is unchanged"
                    .to_string(),
                format!(
                    "   {} No improvement applied (no_changes): working tree is unchanged.",
                    Glyphs::frost()
                ),
            )
        };
        if !json_mode {
            println!("{human_line}");
        }
        emit_json_failure_if_active("improve", None, status, &msg);
        return Err(anyhow::anyhow!("{msg}"));
    }

    all_changed_files.sort();
    all_changed_files.dedup();
    if json_mode {
        emit_json_payload(&serde_json::json!({
            "ok": true,
            "command": "improve",
            "status": "applied",
            "cycles_applied": applied_cycles,
            "changes_applied": all_changed_files.len(),
            "changed_files": all_changed_files,
        }));
    }

    Ok(())
}

pub(crate) struct EvolveCommandArgs {
    pub(crate) generations: usize,
    pub(crate) population: usize,
    pub(crate) parallel: usize,
    pub(crate) dry_run: bool,
    pub(crate) workflow: String,
    pub(crate) arms_file: Option<std::path::PathBuf>,
    pub(crate) consensus: usize,
    pub(crate) replicates: usize,
    pub(crate) bench_cmd: Option<String>,
    pub(crate) arm_sandbox: bool,
    pub(crate) keep_arms: bool,
}

pub(crate) async fn handle_evolve_command(
    config: &Config,
    ctx: &WorkshopContext,
    quiet: bool,
    args: EvolveCommandArgs,
) -> Result<()> {
    let EvolveCommandArgs {
        generations,
        population,
        parallel,
        dry_run,
        workflow,
        arms_file,
        consensus,
        replicates,
        bench_cmd,
        arm_sandbox,
        keep_arms,
    } = args;

    let workflow_kind = match parse_evolve_workflow(&workflow) {
        Ok(kind) => kind,
        Err(err) => {
            emit_json_failure_if_active(
                "evolve",
                Some(workflow.trim()),
                "invalid_workflow",
                &format!("{err:#}"),
            );
            return Err(err);
        }
    };
    let json_mode = crate::output::is_json_mode();

    if !quiet && !json_mode {
        println!("{}", render_header(ctx));
    }

    let repo_root = std::env::current_dir()?;
    if let Err(e) = crate::safety::killswitch::check_killswitch(Some(&repo_root)) {
        let msg = format!("Killswitch active: {e}");
        if !json_mode {
            eprintln!("Killswitch active: evolution disabled ({e})");
        }
        emit_json_failure_if_active(
            "evolve",
            Some(workflow_kind.as_str()),
            "halted_by_killswitch",
            &msg,
        );
        return Err(anyhow::Error::new(crate::errors::SelfwareError::Safety(
            crate::errors::SafetyError::KillswitchActive {
                reason: e.to_string(),
            },
        )));
    }

    match workflow_kind {
        EvolveWorkflowKind::Rsi => {
            // RSI Orchestrator workflow: recursive self-improvement with
            // circuit breaker, fitness measurement, meta-learning, and
            // state persistence across restarts.
            use crate::cognitive::rsi_orchestrator::RSIOrchestrator;
            use crate::cognitive::self_edit::{ProposalStatus, SelfEditOrchestrator};

            if !quiet && !json_mode {
                println!(
                    "\n{} {}\n",
                    Glyphs::gear(),
                    "RSI Orchestrator".workshop_title()
                );
            }

            if dry_run {
                if json_mode {
                    emit_json_payload(&serde_json::json!({
                        "ok": true,
                        "command": "evolve",
                        "workflow": "rsi",
                        "status": "dry_run",
                        "dry_run": true,
                        "project_root": repo_root,
                        "generations": generations,
                    }));
                } else {
                    println!("   RSI project root: {}", repo_root.display());
                    println!("\n   {} Dry-run mode: no RSI loop started.", Glyphs::leaf());
                }
                return Ok(());
            }

            let initial_history_len = SelfEditOrchestrator::new(repo_root.clone()).history().len();
            let mut orchestrator =
                RSIOrchestrator::new(repo_root.clone()).with_max_iterations_per_run(generations);
            let initial_state = orchestrator.load_state().ok();
            let initial_total_iterations = initial_state.as_ref().map_or(0, |s| s.total_iterations);
            let initial_decayed_failures = initial_state
                .as_ref()
                .map_or(0, |s| s.consecutive_failures / 2);

            if !quiet && !json_mode {
                // `-g/--generations` bounds the RSI workflow too: its
                // per-run iteration ceiling is what actually stops a run,
                // so ignoring the flag made `-g 1` a silent no-op here.
                println!(
                    "   RSI per-run ceiling: {} iteration(s) (from -g/--generations); \
                     --population/--parallel do not apply to this workflow.",
                    generations
                );
            }

            let loop_res = orchestrator.run_loop().await;
            let killswitch_reason = crate::safety::killswitch::check_killswitch(Some(&repo_root))
                .err()
                .map(|e| e.to_string())
                .or_else(|| match &loop_res {
                    Err(crate::errors::SelfwareError::Safety(
                        crate::errors::SafetyError::KillswitchActive { reason },
                    )) => Some(reason.clone()),
                    _ => None,
                });
            let loop_error = match &loop_res {
                Ok(()) => None,
                Err(crate::errors::SelfwareError::Safety(
                    crate::errors::SafetyError::KillswitchActive { .. },
                )) => None,
                Err(e) => Some(e.to_string()),
            };

            let after_state = orchestrator.load_state().ok();
            let iterations_run = after_state.as_ref().map_or(0, |s| {
                s.total_iterations.saturating_sub(initial_total_iterations)
            });
            let lifetime_limit_exhausted = iterations_run == 0
                && after_state
                    .as_ref()
                    .is_some_and(|s| s.total_iterations >= s.max_iterations);

            let post_history = SelfEditOrchestrator::new(repo_root.clone());
            let new_records = post_history
                .history()
                .get(initial_history_len..)
                .unwrap_or(&[]);
            let trivial_skipped = new_records
                .iter()
                .filter(|r| r.status == ProposalStatus::SkippedTrivial)
                .count();
            let attempts_run = new_records
                .iter()
                .filter(|r| {
                    matches!(
                        r.status,
                        ProposalStatus::VerificationFailed
                            | ProposalStatus::EvaluatedRegression
                            | ProposalStatus::EvaluatedSuccess
                    )
                })
                .count();
            let improvements_landed = new_records
                .iter()
                .filter(|r| {
                    r.status == ProposalStatus::EvaluatedSuccess && r.verified && !r.rolled_back
                })
                .count();
            let unrecorded_cycle_failures = if attempts_run == 0 {
                after_state.as_ref().map_or(0, |s| {
                    s.consecutive_failures
                        .saturating_sub(initial_decayed_failures)
                })
            } else {
                0
            };

            let summary = RsiRunSummary {
                iterations_run,
                attempts_run,
                trivial_skipped,
                improvements_landed,
                unrecorded_cycle_failures,
                lifetime_limit_exhausted,
                killswitch_reason,
                circuit_breaker_open: orchestrator.is_circuit_breaker_open(),
                shutdown_requested: crate::is_shutdown_requested(),
                loop_error,
            };
            let verdict = evaluate_rsi_loop_outcome(&summary);
            let human_line = render_rsi_verdict_human(&verdict);

            match verdict {
                RsiCliVerdict::Improved { .. } => {
                    let (payload, _) =
                        build_evolve_rsi_cli_outcome(&verdict).expect("Improved maps to JSON");
                    if json_mode {
                        emit_json_payload(&payload);
                    } else {
                        println!("{human_line}");
                    }
                    Ok(())
                }
                RsiCliVerdict::NoImprovementsLanded { .. } => {
                    let (payload, err_opt) = build_evolve_rsi_cli_outcome(&verdict)
                        .expect("NoImprovementsLanded maps to JSON");
                    let msg = err_opt.expect("NoImprovementsLanded carries error message");
                    if json_mode {
                        emit_json_payload(&payload);
                        crate::mark_failure_reported();
                    } else {
                        eprintln!("{human_line}");
                    }
                    Err(anyhow::anyhow!("{msg}"))
                }
                RsiCliVerdict::HaltedByKillswitch { reason } => {
                    if !json_mode {
                        eprintln!("{human_line}");
                    }
                    let msg = format!("RSI loop halted by killswitch: {reason}");
                    emit_json_failure_if_active(
                        "evolve",
                        Some("rsi"),
                        "halted_by_killswitch",
                        &msg,
                    );
                    Err(anyhow::Error::new(crate::errors::SelfwareError::Safety(
                        crate::errors::SafetyError::KillswitchActive { reason },
                    )))
                }
                RsiCliVerdict::HaltedByShutdown => {
                    if !json_mode {
                        eprintln!("{human_line}");
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("rsi"),
                        "interrupted",
                        "RSI loop halted: shutdown requested",
                    );
                    Err(crate::errors::AgentError::for_current_shutdown().into())
                }
                RsiCliVerdict::HaltedByStopCondition { reason } => {
                    if !json_mode {
                        eprintln!("{human_line}");
                    }
                    let msg = format!("RSI loop stopped: {reason}");
                    emit_json_failure_if_active("evolve", Some("rsi"), "stopped", &msg);
                    Err(anyhow::anyhow!("{msg}"))
                }
                RsiCliVerdict::NoImprovementsAttempted { reason, .. } => {
                    if !json_mode {
                        eprintln!("{human_line}");
                    }
                    let msg = format!("RSI loop stopped: no improvements attempted ({reason})");
                    emit_json_failure_if_active(
                        "evolve",
                        Some("rsi"),
                        "no_improvements_attempted",
                        &msg,
                    );
                    Err(anyhow::anyhow!("{msg}"))
                }
            }
        }
        EvolveWorkflowKind::Replay => {
            use crate::evolution::policy::{
                BreadthFirstPolicy, FixedPopulationPolicy, ParetoAdaptivePolicy, RefineTop1Policy,
            };
            use crate::evolution::replay::{
                PromotionReadiness, ReplaySimulator, SearchPolicyFactory,
            };
            use crate::evolution::tree_log::AttemptTree;

            if !quiet && !json_mode {
                println!(
                    "\n{} {}\n",
                    Glyphs::gear(),
                    "Dream-RSI Offline Policy Replay & Held-Out Validation".workshop_title()
                );
            }

            let (attempts_dir, loaded_trees) = match load_validated_replay_corpus(&repo_root) {
                Ok(v) => v,
                Err(err) => {
                    let msg = format!("{err:#}");
                    if !json_mode {
                        eprintln!("   {} {msg}", Glyphs::frost());
                    }
                    emit_json_failure_if_active("evolve", Some("replay"), "invalid_history", &msg);
                    return Err(err);
                }
            };
            let skipped_or_corrupt_trees: Vec<(std::path::PathBuf, String)> = Vec::new();

            let total_attempts: usize = loaded_trees.iter().map(|(_, t)| t.len()).sum();
            if !json_mode {
                println!(
                    "   Loaded {} attempt tree(s) with {} total attempts across {}\n",
                    loaded_trees.len(),
                    total_attempts,
                    attempts_dir.display()
                );
            }

            let (discovery_trees, validation_trees) = if loaded_trees.len() > 1 {
                let val_count = ((loaded_trees.len() as f64 * 0.30).round() as usize)
                    .clamp(1, loaded_trees.len() - 1);
                let split_idx = loaded_trees.len() - val_count;
                let disc: Vec<AttemptTree> = loaded_trees[..split_idx]
                    .iter()
                    .map(|(_, t)| t.clone())
                    .collect();
                let val: Vec<AttemptTree> = loaded_trees[split_idx..]
                    .iter()
                    .map(|(_, t)| t.clone())
                    .collect();
                (disc, val)
            } else {
                let (path, single_tree) = &loaded_trees[0];
                match single_tree.split_held_out(0.40) {
                    Ok((disc, val)) => (vec![disc], vec![val]),
                    Err(e) => {
                        let msg = format!(
                            "Attempt history in {} cannot be partitioned for held-out validation: {e}. Replay requires at least 2 independent branches or multiple trees.",
                            path.display()
                        );
                        if !json_mode {
                            eprintln!("   {} {msg}", Glyphs::frost());
                        }
                        emit_json_failure_if_active(
                            "evolve",
                            Some("replay"),
                            "insufficient_history",
                            &msg,
                        );
                        anyhow::bail!("{msg}");
                    }
                }
            };

            let disc_nodes: usize = discovery_trees.iter().map(|t| t.len()).sum();
            let val_nodes: usize = validation_trees.iter().map(|t| t.len()).sum();
            if !json_mode {
                println!(
                    "   Split: {} discovery attempts ({} trees) | {} held-out validation attempts ({} trees)\n",
                    disc_nodes,
                    discovery_trees.len(),
                    val_nodes,
                    validation_trees.len()
                );
            }

            let pop_size = population.max(2);
            let candidate_factories: Vec<(&'static str, SearchPolicyFactory)> = vec![
                (
                    "FixedPopulation (Incumbent)",
                    Box::new(move || Box::new(FixedPopulationPolicy::new(pop_size))),
                ),
                (
                    "BreadthFirstPolicy",
                    Box::new(|| Box::new(BreadthFirstPolicy::new(3))),
                ),
                (
                    "RefineTop1Policy",
                    Box::new(|| Box::new(RefineTop1Policy::new(3))),
                ),
                (
                    "ParetoAdaptivePolicy",
                    Box::new(|| Box::new(ParetoAdaptivePolicy::new())),
                ),
            ];

            let outcome = ReplaySimulator::evaluate_candidates_full_with_baseline(
                &discovery_trees,
                &validation_trees,
                None,
                parallel,
                &candidate_factories,
                0.2,
            )?;
            let summaries = &outcome.summaries;

            if !json_mode {
                println!("┌─────────────────────────────┬──────────────┬──────────────┬──────────────┬──────────────┬─────────────┐");
                println!("│ Policy                      │ Disc Probes  │ Disc Tokens  │ Val Score    │ Val Obj J    │ Incumbent?  │");
                println!("├─────────────────────────────┼──────────────┼──────────────┼──────────────┼──────────────┼─────────────┤");
                for s in summaries {
                    println!("{}", format_replay_summary_row(s));
                }
                println!("└─────────────────────────────┴──────────────┴──────────────┴──────────────┴──────────────┴─────────────┘");

                if let Some(ref stab) = outcome.discovery_stability {
                    let status_str = if stab.is_stable {
                        "STABLE (W >= 0.70)"
                    } else {
                        "VOLATILE (W < 0.70)"
                    };
                    println!(
                        "\n   {} Ranking Concordance across {} discovery tree(s): Kendall's W = {:.4} [{}]",
                        if stab.is_stable {
                            Glyphs::bloom()
                        } else {
                            Glyphs::frost()
                        },
                        stab.tree_count,
                        stab.kendall_w,
                        status_str
                    );
                }
                if let Some(ref stab) = outcome.validation_stability {
                    let status_str = if stab.is_stable {
                        "STABLE (W >= 0.70)"
                    } else {
                        "VOLATILE (W < 0.70)"
                    };
                    println!(
                        "   {} Ranking Concordance across {} validation tree(s): Kendall's W = {:.4} [{}]",
                        if stab.is_stable {
                            Glyphs::bloom()
                        } else {
                            Glyphs::frost()
                        },
                        stab.tree_count,
                        stab.kendall_w,
                        status_str
                    );
                }
            }

            let readiness = outcome.promotion_readiness();
            let mut replay_status = "retain_incumbent";
            match readiness {
                PromotionReadiness::Ready {
                    winner_name,
                    validation_objective,
                    incumbent_objective,
                    kendall_w,
                    beta,
                } => {
                    match evaluate_replay_corpus_gate(
                        &winner_name,
                        validation_objective,
                        incumbent_objective,
                        kendall_w,
                        beta,
                        &skipped_or_corrupt_trees,
                    ) {
                        ReplayCorpusVerdict::BlockedBanner(msg) => {
                            replay_status = "blocked_by_corpus";
                            if !json_mode {
                                println!("{msg}");
                            }
                        }
                        ReplayCorpusVerdict::ReadyBanner(msg) => {
                            replay_status = "ready_for_promotion";
                            if !json_mode {
                                println!("{msg}");
                            }
                            if outcome
                                .validation_stability
                                .as_ref()
                                .is_none_or(|s| s.tree_count != validation_trees.len())
                                || outcome
                                    .discovery_stability
                                    .as_ref()
                                    .is_some_and(|s| s.tree_count != discovery_trees.len())
                            {
                                let err_msg = "Promotion aborted: evaluated replay tree count does not match requested held-out validation set";
                                emit_json_failure_if_active(
                                    "evolve",
                                    Some("replay"),
                                    "promotion_aborted",
                                    err_msg,
                                );
                                anyhow::bail!("{err_msg}");
                            }
                            let mut tree_digests = Vec::new();
                            let mut tree_files = Vec::new();
                            for (p, _) in &loaded_trees {
                                match crate::tools::file::read_to_string_capped(p, 16 * 1024 * 1024)
                                {
                                    Ok(content) => {
                                        tree_digests.push(
                                            crate::evolution::tree_log::compute_sha256(
                                                content.as_bytes(),
                                            ),
                                        );
                                        tree_files.push(p.to_string_lossy().to_string());
                                    }
                                    Err(e) => {
                                        let err_msg = format!(
                                            "Promotion aborted: cannot read tree file {}: {}",
                                            p.display(),
                                            e
                                        );
                                        emit_json_failure_if_active(
                                            "evolve",
                                            Some("replay"),
                                            "promotion_aborted",
                                            &err_msg,
                                        );
                                        anyhow::bail!("{err_msg}");
                                    }
                                }
                            }
                            let report_digest = outcome.report_digest();
                            let evidence_hash =
                                crate::evolution::replay::compute_policy_evidence_hash(
                                    &winner_name,
                                    validation_objective,
                                    incumbent_objective,
                                    kendall_w,
                                    beta,
                                    &tree_digests,
                                    &report_digest,
                                );
                            let payload = serde_json::json!({
                                "policy_name": winner_name,
                                "promoted_at": std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs(),
                                "validation_objective": validation_objective,
                                "incumbent_objective": incumbent_objective,
                                "kendall_w": kendall_w,
                                "beta": beta,
                                "tree_files": tree_files,
                                "tree_digests": tree_digests,
                                "report_digest": report_digest,
                                "evidence_hash": evidence_hash,
                            });
                            if dry_run {
                                if !json_mode {
                                    println!(
                                        "   [dry-run] Skipping writing active policy to disk."
                                    );
                                }
                            } else {
                                let json_str = match serde_json::to_string_pretty(&payload) {
                                    Ok(s) => s,
                                    Err(e) => {
                                        let err_msg = format!(
                                            "Failed to serialize promoted active policy: {e}"
                                        );
                                        emit_json_failure_if_active(
                                            "evolve",
                                            Some("replay"),
                                            "persist_failed",
                                            &err_msg,
                                        );
                                        anyhow::bail!("{err_msg}");
                                    }
                                };
                                match write_selfware_artifact_checked(
                                    &repo_root,
                                    std::path::Path::new("active_policy.json"),
                                    json_str,
                                ) {
                                    Ok(active_policy_path) => {
                                        if !json_mode {
                                            println!(
                                                "   {} Persisted promoted policy to {}",
                                                Glyphs::leaf(),
                                                active_policy_path.display()
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        let err_msg = format!(
                                            "Failed to persist promoted active policy: {}",
                                            e
                                        );
                                        emit_json_failure_if_active(
                                            "evolve",
                                            Some("replay"),
                                            "persist_failed",
                                            &err_msg,
                                        );
                                        anyhow::bail!("{err_msg}");
                                    }
                                }
                            }
                        }
                    }
                }
                PromotionReadiness::BlockedByInstability {
                    winner_name,
                    validation_objective,
                    incumbent_objective,
                    kendall_w,
                } => {
                    replay_status = "blocked_by_instability";
                    if !json_mode {
                        println!(
                            "\n   {} Promotion BLOCKED by ranking instability: Candidate '{}' has higher mean score ({:.4} vs {:.4}) but volatile rankings across validation trees (Kendall's W = {:.4} < 0.70). Retaining incumbent.",
                            Glyphs::frost(),
                            winner_name,
                            validation_objective,
                            incumbent_objective,
                            kendall_w,
                        );
                    }
                }
                PromotionReadiness::RetainIncumbent {
                    incumbent_objective,
                    best_candidate_name,
                    best_candidate_objective,
                } => {
                    if !json_mode {
                        if let (Some(name), Some(score)) =
                            (best_candidate_name, best_candidate_objective)
                        {
                            println!(
                                "\n   {} Top candidate '{}' ({:.4}) did not beat incumbent baseline ({:.4}) on held-out validation. Retaining incumbent.",
                                Glyphs::leaf(),
                                name,
                                score,
                                incumbent_objective
                            );
                        } else {
                            println!(
                                "\n   {} Incumbent policy remains optimal on held-out validation (Val Obj: {:.4}). Retaining incumbent.",
                                Glyphs::bloom(),
                                incumbent_objective
                            );
                        }
                    }
                }
                PromotionReadiness::InsufficientEvidence { reason } => {
                    replay_status = "insufficient_evidence";
                    if !json_mode {
                        println!(
                            "\n   {} Insufficient evidence for promotion: {reason}. Retaining incumbent.",
                            Glyphs::leaf()
                        );
                    }
                }
            }

            // Persist evaluation outcome to .selfware/replay_validation_latest.json
            let report_json = serde_json::to_string_pretty(&outcome).map_err(|e| {
                let err_msg = format!("Failed to serialize replay validation report: {e}");
                emit_json_failure_if_active(
                    "evolve",
                    Some("replay"),
                    "report_write_failed",
                    &err_msg,
                );
                anyhow::anyhow!("{err_msg}")
            })?;
            if dry_run {
                let (dry_json, dry_err) = build_evolve_replay_cli_outcome(
                    true,
                    replay_status,
                    loaded_trees.len(),
                    total_attempts,
                    None,
                    &outcome,
                );
                let dry_msg = dry_err.expect("dry-run replay carries error");
                if json_mode {
                    emit_json_payload(&dry_json);
                    crate::mark_failure_reported();
                } else {
                    println!("   [dry-run] Skipping writing replay validation report to disk.");
                }
                anyhow::bail!("{dry_msg}");
            }

            let replay_report_path = match write_selfware_artifact_checked(
                &repo_root,
                std::path::Path::new("replay_validation_latest.json"),
                report_json,
            ) {
                Ok(report_path) => report_path,
                Err(e) => {
                    let err_msg = format!("Failed to write replay validation report: {e:#}");
                    if !json_mode {
                        eprintln!("   {err_msg}");
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("replay"),
                        "report_write_failed",
                        &err_msg,
                    );
                    anyhow::bail!("{err_msg}");
                }
            };

            let (live_json, live_err) = build_evolve_replay_cli_outcome(
                false,
                replay_status,
                loaded_trees.len(),
                total_attempts,
                Some(&replay_report_path),
                &outcome,
            );
            if json_mode {
                emit_json_payload(&live_json);
                if live_err.is_some() {
                    crate::mark_failure_reported();
                }
            }
            if let Some(msg) = live_err {
                anyhow::bail!("{msg}");
            }

            Ok(())
        }
        EvolveWorkflowKind::Arms => {
            run_evolve_arms(EvolveArmsArgs {
                repo_root,
                arms_file,
                consensus,
                replicates,
                parallel,
                bench_cmd,
                arm_sandbox,
                keep_arms,
                dry_run,
            })
            .await
        }
        EvolveWorkflowKind::Investigate => {
            use crate::evolution::investigate::investigate_attempts_file;
            use crate::evolution::tree_log::AttemptTree;

            if !quiet && !json_mode {
                println!(
                    "\n{} {}\n",
                    Glyphs::gear(),
                    "RSI Active Investigative Search & Review Interface".workshop_title()
                );
            }

            let (attempts_dir, log_files) = match collect_validated_attempt_log_files(&repo_root) {
                Ok(v) => v,
                Err(err) => {
                    let msg = format!("{err:#}");
                    if !json_mode {
                        eprintln!("   {} {msg}", Glyphs::frost());
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("investigate"),
                        "invalid_history",
                        &msg,
                    );
                    return Err(err);
                }
            };

            let latest_file = log_files.last().expect("validated non-empty log_files");
            let expected_tree = match AttemptTree::load_from_jsonl(latest_file) {
                Ok(tree) if !tree.is_empty() => tree,
                Ok(_) => {
                    let msg = format!("Latest attempt history {} is empty", latest_file.display());
                    if !json_mode {
                        eprintln!("   {} {msg}", Glyphs::frost());
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("investigate"),
                        "invalid_history",
                        &msg,
                    );
                    anyhow::bail!("{msg}");
                }
                Err(e) => {
                    let msg = format!("Corrupt attempt history in {}: {e}", latest_file.display());
                    if !json_mode {
                        eprintln!("   {} {msg}", Glyphs::frost());
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("investigate"),
                        "invalid_history",
                        &msg,
                    );
                    anyhow::bail!("{msg}");
                }
            };

            if !json_mode {
                if log_files.len() > 1 {
                    println!(
                        "   Found {} attempt log(s) across {}; analyzing latest: {}\n",
                        log_files.len(),
                        attempts_dir.display(),
                        latest_file.display()
                    );
                } else {
                    println!("   Investigating latest log: {}\n", latest_file.display());
                }
            }
            let dossiers = investigate_attempts_file(latest_file, &repo_root)?;

            if !json_mode {
                println!("   Analyzed {} attempts in latest run.\n", dossiers.len());

                for dossier in &dossiers {
                    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
                    println!("Attempt ID:  {}", dossier.attempt_id);
                    println!(
                        "Hypothesis:  {}",
                        dossier.degrees.degree_1_intent.description
                    );
                    println!(
                        "Files:       {:?}",
                        dossier.degrees.degree_2_syntax.files_touched
                    );
                    println!(
                        "Status:      {:?} (Score: {})",
                        dossier.degrees.degree_4_empirical.status,
                        format_investigative_score(
                            dossier.degrees.degree_4_empirical.composite_score
                        )
                    );
                    println!(
                        "{}",
                        format_investigative_consensus_line(&dossier.consensus)
                    );
                    if !dossier.findings.is_empty() {
                        println!(
                            "Findings:    {} opaque structure(s) flagged:",
                            dossier.findings.len()
                        );
                        for f in &dossier.findings {
                            println!("  - [{}] {}: {}", f.severity, f.category, f.title);
                            if f.citation.line_range == (0, 0) {
                                println!(
                                    "    Citation: {} [line range unmeasured/unavailable in recorded tree]",
                                    f.citation.file_path
                                );
                            } else {
                                println!(
                                    "    Citation: {} (L{}-L{})",
                                    f.citation.file_path,
                                    f.citation.line_range.0,
                                    f.citation.line_range.1
                                );
                            }
                        }
                    } else {
                        println!("Findings:    None (Transparent contracts)");
                    }
                }
            }

            // Write full investigative report covering ALL analyzed attempt dossiers
            // to .selfware/investigation_report_latest.md.
            if dossiers.is_empty() {
                let err_msg = "Investigative dossier export failed: 0 attempt dossiers produced";
                if !json_mode {
                    eprintln!("   {err_msg}");
                }
                emit_json_failure_if_active(
                    "evolve",
                    Some("investigate"),
                    "report_not_written",
                    err_msg,
                );
                anyhow::bail!("{err_msg}");
            }
            if dossiers.len() != expected_tree.len() {
                let err_msg = format!(
                    "Investigative dossier export failed: produced {} dossier(s) for {} attempt(s) in {}",
                    dossiers.len(),
                    expected_tree.len(),
                    latest_file.display()
                );
                if !json_mode {
                    eprintln!("   {err_msg}");
                }
                emit_json_failure_if_active(
                    "evolve",
                    Some("investigate"),
                    "incomplete_dossier_export",
                    &err_msg,
                );
                anyhow::bail!("{err_msg}");
            }
            let md = export_all_dossiers_markdown(&dossiers);
            if dry_run {
                let (dry_json, dry_err) =
                    build_evolve_investigate_cli_outcome(true, dossiers.len(), None);
                let dry_msg = dry_err.expect("dry-run investigate carries error");
                if json_mode {
                    emit_json_payload(&dry_json);
                    crate::mark_failure_reported();
                } else {
                    println!("\n   [dry-run] Skipping writing investigative report to disk.");
                }
                anyhow::bail!("{dry_msg}");
            }

            let exported_path = match write_selfware_artifact_checked(
                &repo_root,
                std::path::Path::new("investigation_report_latest.md"),
                md,
            ) {
                Ok(report_path) => {
                    if !json_mode {
                        println!(
                            "\n   {} Full investigative dossier exported to {}",
                            Glyphs::bloom(),
                            report_path.display()
                        );
                    }
                    report_path
                }
                Err(e) => {
                    let err_msg = format!("Failed to export investigative dossier: {e:#}");
                    if !json_mode {
                        eprintln!("   {err_msg}");
                    }
                    emit_json_failure_if_active(
                        "evolve",
                        Some("investigate"),
                        "report_write_failed",
                        &err_msg,
                    );
                    anyhow::bail!("{err_msg}");
                }
            };

            let (live_json, live_err) =
                build_evolve_investigate_cli_outcome(false, dossiers.len(), Some(&exported_path));
            if json_mode {
                emit_json_payload(&live_json);
                if live_err.is_some() {
                    crate::mark_failure_reported();
                }
            }
            if let Some(msg) = live_err {
                anyhow::bail!("{msg}");
            }

            Ok(())
        }
        EvolveWorkflowKind::Default => {
            // Default evolution daemon workflow
            use crate::evolution::daemon;
            use crate::evolution::{
                EvolutionConfig, FitnessWeights, LlmConfig, MutationTargets, SafetyConfig,
            };

            if !quiet && !json_mode {
                println!(
                    "\n{} {}\n",
                    Glyphs::gear(),
                    "Evolution Daemon".workshop_title()
                );
            }

            let evo_config = EvolutionConfig {
                generations,
                population_size: population,
                parallel_eval: parallel,
                checkpoint_interval: 5,
                fitness_weights: FitnessWeights::default(),
                mutation_targets: MutationTargets {
                    config_keys: config.evolution.config_keys.clone(),
                    prompt_logic: config
                        .evolution
                        .prompt_logic
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                    tool_code: config
                        .evolution
                        .tool_code
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                    cognitive: config
                        .evolution
                        .cognitive
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                },
                safety: SafetyConfig::default(),
                llm: {
                    // Use the hypothesis_model profile if configured, else fall back to default
                    let hypothesis_profile = config
                        .evolution
                        .hypothesis_model
                        .as_deref()
                        .and_then(|name| config.resolve_model(Some(name)));
                    if let Some(profile) = hypothesis_profile {
                        tracing::info!(
                            "Evolution using '{}' model profile for hypothesis generation: {}",
                            config
                                .evolution
                                .hypothesis_model
                                .as_deref()
                                .unwrap_or("default"),
                            profile.model
                        );
                        LlmConfig {
                            endpoint: profile.endpoint.clone(),
                            model: profile.model.clone(),
                            api_key: profile.api_key.as_ref().map(|k| k.expose().to_string()),
                            max_tokens: profile.max_tokens,
                            context_length: profile.context_length,
                            temperature: profile.temperature,
                        }
                    } else {
                        LlmConfig {
                            endpoint: config.endpoint.clone(),
                            model: config.model.clone(),
                            api_key: config.api_key.as_ref().map(|k| k.expose().to_string()),
                            max_tokens: config.max_tokens,
                            context_length: config.context_length,
                            temperature: config.temperature,
                        }
                    }
                },
            };

            if dry_run {
                if json_mode {
                    emit_json_payload(&serde_json::json!({
                        "ok": true,
                        "command": "evolve",
                        "workflow": "default",
                        "status": "dry_run",
                        "dry_run": true,
                        "generations": generations,
                        "population": population,
                        "parallel": parallel,
                    }));
                } else {
                    println!("   Evolution config: {:?}", evo_config);
                    println!(
                        "\n   {} Dry-run mode: no evolution started.",
                        Glyphs::leaf()
                    );
                }
                return Ok(());
            }

            // Catch panics from the daemon so an evolve bug (e.g. a
            // string-slice panic) surfaces as a clean error instead of
            // unwinding through the whole CLI. Worktree cleanup itself is
            // handled inside the daemon by drop guards, so no shadow
            // worktrees leak even when this fires.
            let result = futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(
                daemon::evolve(evo_config, &repo_root),
            ))
            .await;
            let result = match result {
                Ok(r) => r,
                Err(payload) => {
                    let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                        (*s).to_string()
                    } else if let Some(s) = payload.downcast_ref::<String>() {
                        s.clone()
                    } else {
                        "unknown panic payload".to_string()
                    };
                    if !json_mode {
                        eprintln!(
                            "\n   {} Evolution daemon panicked: {}",
                            Glyphs::frost(),
                            msg
                        );
                    }
                    let err_msg = format!("Evolution daemon panicked: {msg}");
                    emit_json_failure_if_active("evolve", Some("default"), "panicked", &err_msg);
                    anyhow::bail!("{err_msg}");
                }
            };

            if let Err(ks_err) = crate::safety::killswitch::check_killswitch(Some(&repo_root)) {
                let msg = format!("Evolution halted by killswitch: {ks_err}");
                if !json_mode {
                    eprintln!("\n   {} {msg}", Glyphs::frost());
                }
                emit_json_failure_if_active(
                    "evolve",
                    Some("default"),
                    "halted_by_killswitch",
                    &msg,
                );
                return Err(anyhow::Error::new(crate::errors::SelfwareError::Safety(
                    crate::errors::SafetyError::KillswitchActive {
                        reason: ks_err.to_string(),
                    },
                )));
            }

            if result.outcome == "killed" {
                if !json_mode {
                    eprintln!(
                        "\n   {} Evolution interrupted: shutdown requested ({} generations, {} improvements, duration {:.1}s)",
                        Glyphs::frost(),
                        result.generations_run,
                        result.improvements.len(),
                        result.total_duration.as_secs_f64(),
                    );
                }
                emit_json_failure_if_active(
                    "evolve",
                    Some("default"),
                    "interrupted",
                    "Evolution interrupted: shutdown requested",
                );
                // SIGTERM -> Terminated (143); SIGINT/ESC -> Cancelled (130).
                return Err(crate::errors::AgentError::for_current_shutdown().into());
            }

            if let Some(abort_reason) = result.aborted.as_deref().or_else(|| {
                matches!(result.outcome.as_str(), "aborted" | "failed").then(|| {
                    result
                        .stop_reason
                        .as_deref()
                        .unwrap_or("evolution run failed")
                })
            }) {
                if !json_mode {
                    eprintln!(
                        "\n   {} Evolution aborted: {}",
                        Glyphs::frost(),
                        abort_reason
                    );
                }
                let msg = format!("Evolution aborted: {abort_reason}");
                emit_json_failure_if_active("evolve", Some("default"), "aborted", &msg);
                anyhow::bail!("{msg}");
            }

            if result.generations_run == 0 {
                let msg = "Evolution stopped: no improvements attempted (0 generations executed)";
                if !json_mode {
                    eprintln!("\n   {} {msg}", Glyphs::frost());
                }
                emit_json_failure_if_active(
                    "evolve",
                    Some("default"),
                    "no_improvements_attempted",
                    msg,
                );
                anyhow::bail!("{msg}");
            }

            let landed = result.improvements.len();
            let (default_json, default_err) = build_evolve_default_cli_outcome(
                &result.outcome,
                result.generations_run,
                landed,
                result.total_duration.as_secs_f64(),
            );
            if json_mode {
                emit_json_payload(&default_json);
                if default_err.is_some() {
                    crate::mark_failure_reported();
                }
            } else {
                if result.outcome == "policy_stopped" {
                    let reason = result
                        .stop_reason
                        .as_deref()
                        .unwrap_or("search policy converged");
                    let glyph = if landed > 0 {
                        Glyphs::bloom()
                    } else {
                        Glyphs::leaf()
                    };
                    println!(
                        "\n   {} Evolution converged (policy stopped): {} ({} generations, {} improvements)",
                        glyph,
                        reason,
                        result.generations_run,
                        landed
                    );
                } else if landed == 0 {
                    println!(
                        "\n   {} Evolution finished (no improvements landed): {} generations, 0 improvements",
                        Glyphs::leaf(),
                        result.generations_run,
                    );
                } else {
                    println!(
                        "\n   {} Evolution complete: {} generations, {} improvements",
                        Glyphs::bloom(),
                        result.generations_run,
                        landed
                    );
                }
                println!("{}", format_evolve_score_summary_line(&result));
                println!("   Duration: {:.0}s", result.total_duration.as_secs_f64());
            }
            if let Some(msg) = default_err {
                anyhow::bail!("{msg}");
            }
            Ok(())
        }
    }
}

pub(crate) fn format_replay_summary_row(
    s: &crate::evolution::replay::PolicyValidationSummary,
) -> String {
    let disc_tokens = if s.discovery_tokens_measured {
        s.discovery_tokens.to_string()
    } else {
        "unmeasured".to_string()
    };
    let (val_score, val_obj, status) = if s.validation_score_measured {
        let status = if s.policy_name.contains("Incumbent") {
            "Baseline"
        } else if s.beats_incumbent {
            "★ Beats Inc"
        } else {
            "Sub-optimal"
        };
        (
            format!("{:.4}", s.validation_terminal_score),
            format!("{:.4}", s.validation_objective),
            status,
        )
    } else {
        (
            "unmeasured".to_string(),
            "unmeasured".to_string(),
            "Unmeasured",
        )
    };

    format!(
        "│ {:<27} │ {:>12} │ {:>12} │ {:>12} │ {:>12} │ {:<11} │",
        s.policy_name, s.discovery_probes, disc_tokens, val_score, val_obj, status
    )
}

pub(crate) fn format_evolve_score_summary_line(
    result: &crate::evolution::daemon::EvolutionResult,
) -> String {
    let label = if result.sab_evaluated {
        "SAB"
    } else {
        "Compile+Test Pass %"
    };
    if !result.sab_scores_measured {
        return format!("   {label}: unmeasured");
    }
    format!(
        "   {label}: {:.0} → {:.0} ({:+.1})",
        result.initial_sab_score,
        result.final_sab_score,
        result.final_sab_score - result.initial_sab_score
    )
}

fn format_investigative_score(composite_score: Option<f64>) -> String {
    match composite_score {
        Some(score) => format!("{score:.4}"),
        None => "unmeasured".to_string(),
    }
}

pub(crate) fn export_all_dossiers_markdown(
    dossiers: &[crate::evolution::investigate::InvestigativeDossier],
) -> String {
    use crate::evolution::investigate::export_markdown;

    if dossiers.is_empty() {
        return String::new();
    }
    if dossiers.len() == 1 {
        return export_markdown(&dossiers[0]);
    }

    let mut out = String::new();
    out.push_str(&format!(
        "# RSI Investigative Review Report ({} Attempts Analyzed)\n\n",
        dossiers.len()
    ));
    out.push_str("| # | Attempt ID | Timestamp | Status | Score | Findings | Consensus |\n");
    out.push_str("| :---: | :--- | :--- | :--- | :---: | :---: | :--- |\n");
    for (idx, d) in dossiers.iter().enumerate() {
        out.push_str(&format!(
            "| {} | `{}` | `{}` | `{:?}` | `{}` | {} | **{}** ({:.1}%) |\n",
            idx + 1,
            d.attempt_id,
            d.timestamp,
            d.degrees.degree_4_empirical.status,
            format_investigative_score(d.degrees.degree_4_empirical.composite_score),
            d.findings.len(),
            d.consensus.decision,
            d.consensus.consensus_score * 100.0,
        ));
    }
    out.push('\n');

    for (idx, dossier) in dossiers.iter().enumerate() {
        out.push_str("---\n\n");
        out.push_str(&format!(
            "<!-- Attempt Dossier {}/{} -->\n",
            idx + 1,
            dossiers.len()
        ));
        out.push_str(&export_markdown(dossier));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn format_investigative_consensus_line(
    consensus: &crate::evolution::investigate::ReviewerConsensus,
) -> String {
    let unmeasured_panels: Vec<&str> = consensus
        .perspectives
        .iter()
        .filter(|p| {
            p.assessment.starts_with("UNMEASURED:") || p.assessment.starts_with("UNVERIFIED:")
        })
        .map(|p| p.name.as_str())
        .collect();
    let panel_note = if unmeasured_panels.is_empty() {
        format!(
            "4-check governance panel: {}/{} approve, {} clarify, {} quarantine, {} veto",
            consensus.votes_approve,
            consensus.total_reviewers,
            consensus.votes_clarification,
            consensus.votes_quarantine,
            consensus.votes_veto
        )
    } else {
        format!(
            "4-check governance panel: {}/{} approve, {} unmeasured/unverified ({})",
            consensus.votes_approve,
            consensus.total_reviewers,
            unmeasured_panels.len(),
            unmeasured_panels.join(", ")
        )
    };
    format!(
        "Consensus:   {} ({:.1}% approval [{}])",
        consensus.decision,
        consensus.consensus_score * 100.0,
        panel_note
    )
}

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::write_selfware_artifact_checked;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    #[test]
    fn write_selfware_artifact_checked_rejects_repo_root_under_symlinked_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir_all(outside_dir.join("repo")).unwrap();
        let outside_file = tmp.path().join("outside_sentinel.json");
        std::fs::write(&outside_file, b"OUTSIDE_SENTINEL").unwrap();

        let sym_link = tmp.path().join("link");
        symlink(&outside_dir, &sym_link).unwrap();

        // repo_root = /tmp/.../link/repo must fail closed BEFORE create_dir_all
        // creates .selfware inside outside_dir/repo.
        let repo_via_link = sym_link.join("repo");
        assert!(write_selfware_artifact_checked(
            &repo_via_link,
            Path::new("evolve-arms/report.json"),
            b"{}"
        )
        .is_err());
        assert!(!outside_dir.join("repo").join(".selfware").exists());

        // Direct symlink on .selfware or target file is also rejected.
        let real_repo = tmp.path().join("real_repo");
        std::fs::create_dir_all(&real_repo).unwrap();
        symlink(&outside_dir, real_repo.join(".selfware")).unwrap();
        assert!(write_selfware_artifact_checked(
            &real_repo,
            Path::new("active_policy.json"),
            b"{}"
        )
        .is_err());

        std::fs::remove_file(real_repo.join(".selfware")).unwrap();
        let written = write_selfware_artifact_checked(
            &real_repo,
            Path::new("evolve-arms/report.json"),
            b"{\"ok\":true}\n",
        )
        .unwrap();
        assert_eq!(written, real_repo.join(".selfware/evolve-arms/report.json"));
        assert_eq!(std::fs::read(&written).unwrap(), b"{\"ok\":true}\n");

        let planted_file = real_repo.join(".selfware").join("planted.json");
        symlink(&outside_file, &planted_file).unwrap();
        assert!(
            write_selfware_artifact_checked(&real_repo, Path::new("planted.json"), b"bad").is_err()
        );
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"OUTSIDE_SENTINEL");
    }

    #[tokio::test]
    async fn rollback_improve_tree_reports_failed_untracked_unlinks_honestly() {
        use super::{
            current_head_sha, evaluate_replay_corpus_gate, load_replay_attempt_trees,
            rollback_improve_tree, snapshot_improve_tree, ImproveRollback, ReplayCorpusVerdict,
        };
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        // 1. Render contract: failed_untracked is never claimed as removed.
        let synthetic = ImproveRollback {
            restored_tracked: true,
            removed_untracked: vec![PathBuf::from("clean.txt")],
            failed_untracked: vec![(
                PathBuf::from("locked/stuck.txt"),
                "Permission denied".into(),
            )],
            ..Default::default()
        };
        let rendered = synthetic.render();
        assert!(
            rendered.contains("1 new untracked file(s) the agent created were removed: clean.txt")
        );
        assert!(rendered.contains("WARNING: 1 new untracked path(s) the agent created could NOT be removed and remain on disk: locked/stuck.txt (Permission denied)"));

        // 2. End-to-end filesystem unlink failure when non-root.
        if unsafe { nix::libc::geteuid() } != 0 {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["init"])
                .output()
                .unwrap();
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["config", "user.email", "test@selfware.local"])
                .output()
                .unwrap();
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["config", "user.name", "Test"])
                .output()
                .unwrap();
            std::fs::write(root.join("tracked.txt"), "v1\n").unwrap();
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["add", "tracked.txt"])
                .output()
                .unwrap();
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["commit", "-m", "init"])
                .output()
                .unwrap();

            let head = current_head_sha(root).await;
            let snapshot = snapshot_improve_tree(root, head.as_deref()).await;

            std::fs::write(root.join("removable.txt"), "bye\n").unwrap();
            let locked_dir = root.join("locked_dir");
            std::fs::create_dir_all(&locked_dir).unwrap();
            let stuck_file = locked_dir.join("stuck.txt");
            std::fs::write(&stuck_file, "still here\n").unwrap();
            std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

            let rb = rollback_improve_tree(root, &snapshot).await;
            std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

            assert_eq!(rb.removed_untracked, vec![PathBuf::from("removable.txt")]);
            assert!(!root.join("removable.txt").exists());
            assert!(stuck_file.exists());
            assert_eq!(rb.failed_untracked.len(), 1);
            assert_eq!(
                rb.failed_untracked[0].0,
                PathBuf::from("locked_dir/stuck.txt")
            );
            assert!(rb.render().contains("could NOT be removed"));
        }

        // 3. Replay corpus gate blocks "Ready for promotion" on empty or corrupt JSONL trees.
        let corpus = tempfile::tempdir().unwrap();
        let empty_jsonl = corpus.path().join("01_empty.jsonl");
        let corrupt_jsonl = corpus.path().join("02_corrupt.jsonl");
        std::fs::write(&empty_jsonl, "").unwrap();
        std::fs::write(&corrupt_jsonl, "{not-valid-json\n").unwrap();

        let (loaded, skipped) =
            load_replay_attempt_trees(&[empty_jsonl.clone(), corrupt_jsonl.clone()]);
        assert!(loaded.is_empty());
        assert_eq!(skipped.len(), 2);
        let verdict =
            evaluate_replay_corpus_gate("ParetoAdaptivePolicy", 0.91, 0.72, 0.88, 0.2, &skipped);
        match verdict {
            ReplayCorpusVerdict::BlockedBanner(msg) => {
                assert!(!msg.contains("Ready for promotion"), "{msg}");
                assert!(msg.contains("01_empty.jsonl"), "{msg}");
                assert!(msg.contains("02_corrupt.jsonl"), "{msg}");
            }
            other => panic!("expected BlockedBanner, got {other:?}"),
        }
        assert!(matches!(
            evaluate_replay_corpus_gate("ParetoAdaptivePolicy", 0.91, 0.72, 0.88, 0.2, &[]),
            ReplayCorpusVerdict::ReadyBanner(ref msg) if msg.contains("Ready for promotion.")
        ));
    }
}

#[cfg(test)]
mod investigative_cli_format_tests {
    use super::{format_investigative_consensus_line, format_investigative_score};

    #[test]
    fn investigative_cli_formats_unmeasured_score_and_unmeasured_governance_honestly() {
        use crate::evolution::investigate::investigate_attempt;
        use crate::evolution::tree_log::{compute_sha256, AttemptNode, AttemptStatus};

        assert_eq!(format_investigative_score(None), "unmeasured");
        assert_eq!(format_investigative_score(Some(0.875)), "0.8750");

        let unmeasured_node = AttemptNode {
            id: "att-cli-unmeasured".into(),
            parent_id: None,
            generation: 1,
            branch_id: "b1".into(),
            hypothesis_id: "h1".into(),
            description: "unmeasured attempt".into(),
            diff_sha256: compute_sha256(b""),
            patch: None,
            sab_report_path: None,
            metrics: None,
            composite_score: None,
            tokens_used: None,
            wall_time_ms: 0,
            status: AttemptStatus::CompileFailed,
            failure_class: None,
            failure_reason: None,
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-10-20T00:00:00Z".into(),
        };
        let tmp = tempfile::tempdir().unwrap();
        let fail_dossier = investigate_attempt(&unmeasured_node, tmp.path());
        assert_eq!(
            format_investigative_score(fail_dossier.degrees.degree_4_empirical.composite_score),
            "unmeasured"
        );
        let fail_consensus_line = format_investigative_consensus_line(&fail_dossier.consensus);
        assert!(
            !fail_consensus_line.contains("(compile, safety, complexity, provenance)"),
            "CLI consensus line must not claim compile/provenance model passed: {fail_consensus_line}"
        );

        let mut partial_eval = unmeasured_node;
        let patch = "--- a/src/foo.rs\n+++ b/src/foo.rs\n@@ -1 +1 @@\n-// a\n+// b\n";
        partial_eval.diff_sha256 = compute_sha256(patch.as_bytes());
        partial_eval.patch = Some(patch.into());
        partial_eval.status = AttemptStatus::Evaluated;
        partial_eval.composite_score = Some(0.82);
        partial_eval.wall_time_ms = 500;
        partial_eval.metrics = Some(crate::evolution::FitnessMetrics {
            sab_score: 82.0,
            tokens_used: Some(1000),
            token_budget: 100_000,
            wall_clock_secs: 0.5,
            timeout_secs: 60.0,
            full_evaluation_secs: Some(0.5),
            test_pass_pct: 100.0,
            binary_size_mb: 10.0,
            max_binary_size_mb: 50.0,
            tests_passed: 10,
            tests_total: 10,
            visual_score: 0.0,
            compile_verified: None,
            test_verified: Some(true),
            clippy_verified: None,
            rustfmt_verified: Some(true),
        });
        let partial_dossier = investigate_attempt(&partial_eval, tmp.path());
        let partial_line = format_investigative_consensus_line(&partial_dossier.consensus);
        assert!(
            partial_line.contains("unmeasured/unverified"),
            "CLI consensus line must flag unmeasured panels: {partial_line}"
        );
        assert!(
            partial_line.contains("Software Architecture & Code Quality")
                && partial_line.contains("Empirical Provenance & Reproducibility"),
            "CLI consensus line must name the unmeasured panels: {partial_line}"
        );
    }

    #[test]
    fn evolve_and_replay_cli_format_mode_labels_and_unmeasured_metrics_honestly() {
        use super::{format_evolve_score_summary_line, format_replay_summary_row};
        use crate::evolution::daemon::EvolutionResult;
        use crate::evolution::replay::PolicyValidationSummary;
        use std::time::Duration;

        // 1. Compile-test mode (`sab_evaluated = false`) prints `Compile+Test Pass %:`, never `SAB:`.
        let compile_test_res = EvolutionResult {
            generations_run: 2,
            improvements: vec![],
            final_sab_score: 100.0,
            initial_sab_score: 100.0,
            total_duration: Duration::from_secs(12),
            aborted: None,
            outcome: "completed".into(),
            stop_reason: None,
            sab_evaluated: false,
            sab_scores_measured: true,
        };
        let compile_line = format_evolve_score_summary_line(&compile_test_res);
        assert_eq!(compile_line, "   Compile+Test Pass %: 100 → 100 (+0.0)");
        assert!(!compile_line.contains("SAB:"));

        // 2. Full SAB mode (`sab_evaluated = true`) prints `SAB:`.
        let sab_res = EvolutionResult {
            sab_evaluated: true,
            initial_sab_score: 75.0,
            final_sab_score: 84.0,
            ..compile_test_res
        };
        let sab_line = format_evolve_score_summary_line(&sab_res);
        assert_eq!(sab_line, "   SAB: 75 → 84 (+9.0)");

        // 3. Replay table row renders `"unmeasured"` when discovery tokens or validation scores
        //    were not observed, instead of printing `"0"` or `"0.0000"`.
        let unmeasured_row = format_replay_summary_row(&PolicyValidationSummary {
            policy_name: "ParetoAdaptivePolicy".into(),
            discovery_probes: 3,
            discovery_tokens: 0,
            discovery_tokens_measured: false,
            discovery_objective: -0.15,
            validation_terminal_score: 0.0,
            validation_objective: -0.10,
            validation_score_measured: false,
            beats_incumbent: false,
        });
        assert!(
            unmeasured_row.contains("│   unmeasured │   unmeasured │   unmeasured │ Unmeasured  │"),
            "expected honest unmeasured columns, got: {unmeasured_row}"
        );
        assert!(!unmeasured_row.contains(" 0 "));

        let measured_row = format_replay_summary_row(&PolicyValidationSummary {
            policy_name: "ParetoAdaptivePolicy".into(),
            discovery_probes: 3,
            discovery_tokens: 1450,
            discovery_tokens_measured: true,
            discovery_objective: 0.80,
            validation_terminal_score: 0.85,
            validation_objective: 0.82,
            validation_score_measured: true,
            beats_incumbent: true,
        });
        assert!(
            measured_row.contains("│         1450 │       0.8500 │       0.8200 │ ★ Beats Inc │"),
            "got: {measured_row}"
        );
    }

    #[test]
    fn rsi_outcome_classifier_withholds_false_success_on_zero_attempts_killswitch_and_zero_landed()
    {
        use super::{
            build_improve_cli_json_error, evaluate_rsi_loop_outcome, parse_evolve_workflow,
            render_rsi_verdict_human, EvolveWorkflowKind, RsiCliVerdict, RsiRunSummary,
        };
        use crate::errors::{get_exit_code, EXIT_CONFIG_ERROR};

        // 0 attempts ran (no eligible targets / 0 iterations) -> NoImprovementsAttempted (error).
        let zero_attempts = RsiRunSummary {
            iterations_run: 1,
            attempts_run: 0,
            trivial_skipped: 0,
            improvements_landed: 0,
            unrecorded_cycle_failures: 0,
            lifetime_limit_exhausted: false,
            killswitch_reason: None,
            circuit_breaker_open: false,
            shutdown_requested: false,
            loop_error: None,
        };
        let v_zero = evaluate_rsi_loop_outcome(&zero_attempts);
        assert!(matches!(
            v_zero,
            RsiCliVerdict::NoImprovementsAttempted { .. }
        ));
        let line_zero = render_rsi_verdict_human(&v_zero);
        assert!(
            !line_zero.contains("RSI loop completed successfully"),
            "{line_zero}"
        );
        assert!(
            line_zero.contains("no improvements attempted"),
            "{line_zero}"
        );

        // Killswitch tripped mid-loop -> HaltedByKillswitch (wins even if earlier iteration landed).
        let ks_summary = RsiRunSummary {
            iterations_run: 1,
            attempts_run: 1,
            improvements_landed: 1,
            killswitch_reason: Some("emergency stop file present".into()),
            ..zero_attempts.clone()
        };
        let v_ks = evaluate_rsi_loop_outcome(&ks_summary);
        assert_eq!(
            v_ks,
            RsiCliVerdict::HaltedByKillswitch {
                reason: "emergency stop file present".into()
            }
        );
        let line_ks = render_rsi_verdict_human(&v_ks);
        assert!(
            !line_ks.contains("RSI loop completed successfully"),
            "{line_ks}"
        );
        assert!(line_ks.contains("halted by killswitch"), "{line_ks}");

        // Circuit breaker / unrecorded cycle failure -> HaltedByStopCondition.
        let cb_summary = RsiRunSummary {
            unrecorded_cycle_failures: 1,
            ..zero_attempts.clone()
        };
        let v_cb = evaluate_rsi_loop_outcome(&cb_summary);
        assert!(matches!(v_cb, RsiCliVerdict::HaltedByStopCondition { .. }));
        assert!(!render_rsi_verdict_human(&v_cb).contains("RSI loop completed successfully"));

        // 2 attempts ran, 0 improvements landed -> NoImprovementsLanded (never prints "completed successfully").
        let no_landed = RsiRunSummary {
            iterations_run: 2,
            attempts_run: 2,
            improvements_landed: 0,
            ..zero_attempts.clone()
        };
        let v_none = evaluate_rsi_loop_outcome(&no_landed);
        assert_eq!(
            v_none,
            RsiCliVerdict::NoImprovementsLanded {
                iterations_run: 2,
                attempts_run: 2,
            }
        );
        let line_none = render_rsi_verdict_human(&v_none);
        assert!(
            !line_none.contains("RSI loop completed successfully"),
            "{line_none}"
        );
        assert!(line_none.contains("no improvements landed"), "{line_none}");

        // Real evaluated improvement landed -> Improved (earns "RSI loop completed successfully").
        let landed = RsiRunSummary {
            iterations_run: 2,
            attempts_run: 2,
            improvements_landed: 1,
            ..zero_attempts
        };
        let v_ok = evaluate_rsi_loop_outcome(&landed);
        assert_eq!(
            v_ok,
            RsiCliVerdict::Improved {
                iterations_run: 2,
                attempts_run: 2,
                improvements_landed: 1,
            }
        );
        assert!(render_rsi_verdict_human(&v_ok).contains("RSI loop completed successfully"));

        // Structured JSON error helper produces `ok: false`.
        let err_json = build_improve_cli_json_error(
            "evolve",
            Some("rsi"),
            "no_improvements_attempted",
            "no improvements attempted",
        );
        assert_eq!(err_json["ok"], serde_json::Value::Bool(false));
        assert_eq!(err_json["workflow"], "rsi");
        assert_eq!(err_json["status"], "no_improvements_attempted");

        // Workflow parser accepts valid workflows and rejects unknown workflow names with EXIT_CONFIG_ERROR.
        assert_eq!(
            parse_evolve_workflow("RSI").unwrap(),
            EvolveWorkflowKind::Rsi
        );
        assert_eq!(
            parse_evolve_workflow(" replay ").unwrap(),
            EvolveWorkflowKind::Replay
        );
        let bad_wf = parse_evolve_workflow("bogus").unwrap_err();
        assert_eq!(get_exit_code(&bad_wf), EXIT_CONFIG_ERROR);
    }

    #[tokio::test]
    async fn detect_improve_workspace_changes_requires_real_diff_and_ignores_unchanged_or_internal_state(
    ) {
        use super::{
            classify_improve_cycle_changes, current_head_sha, detect_improve_workspace_changes,
            snapshot_improve_tree, ImproveCycleVerdict,
        };
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 41 }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "src/lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        // Pre-dirty a tracked file AND a pre-existing untracked file BEFORE taking the snapshot,
        // to verify pre-existing dirtiness does NOT produce a false-positive `Applied` verdict
        // when the agent makes zero changes during the run.
        std::fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 42 }\n").unwrap();
        std::fs::write(root.join("notes.txt"), "pre-existing untracked\n").unwrap();

        let head = current_head_sha(root).await;
        let snapshot = snapshot_improve_tree(root, head.as_deref()).await;

        // Writing internal `.selfware/` state or `target/` build output must NOT count as code change.
        std::fs::create_dir_all(root.join(".selfware/checkpoints")).unwrap();
        std::fs::write(root.join(".selfware/checkpoints/cp.json"), "{}").unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("target/debug/artifact"), "bin").unwrap();

        let unchanged = detect_improve_workspace_changes(root, &snapshot)
            .await
            .unwrap();
        assert!(
            unchanged.is_empty(),
            "unchanged workspace (with only .selfware/ and target/ noise) must report 0 changes, got: {unchanged:?}"
        );
        assert_eq!(
            classify_improve_cycle_changes(unchanged),
            ImproveCycleVerdict::NoChanges
        );

        // Now apply an actual tracked code edit AND a new untracked source file: both are detected.
        std::fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 43 }\n").unwrap();
        std::fs::write(root.join("src/helper.rs"), "pub fn helper() {}\n").unwrap();

        let changed = detect_improve_workspace_changes(root, &snapshot)
            .await
            .unwrap();
        assert_eq!(
            changed,
            vec![PathBuf::from("src/helper.rs"), PathBuf::from("src/lib.rs")]
        );
        assert_eq!(
            classify_improve_cycle_changes(changed.clone()),
            ImproveCycleVerdict::Applied {
                changed_files: changed
            }
        );
    }

    #[test]
    fn load_validated_replay_corpus_fails_closed_on_missing_empty_or_corrupt_history() {
        use super::{collect_validated_attempt_log_files, load_validated_replay_corpus};
        use crate::evolution::tree_log::{AttemptNode, AttemptStatus, AttemptTree};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // 1. Missing `.selfware/attempts/` directory fails closed.
        let missing_err = load_validated_replay_corpus(root).unwrap_err();
        assert!(
            missing_err
                .to_string()
                .contains("No attempt history found at .selfware/attempts/"),
            "{missing_err:#}"
        );
        assert!(collect_validated_attempt_log_files(root).is_err());

        // 2. Empty `.selfware/attempts/` directory (0 `.jsonl` files) fails closed.
        let attempts_dir = root.join(".selfware/attempts");
        std::fs::create_dir_all(&attempts_dir).unwrap();
        let empty_dir_err = load_validated_replay_corpus(root).unwrap_err();
        assert!(
            empty_dir_err
                .to_string()
                .contains("No JSONL attempt trees found"),
            "{empty_dir_err:#}"
        );

        // 3. Empty `.jsonl` file fails closed.
        let f1 = attempts_dir.join("01_run.jsonl");
        std::fs::write(&f1, "").unwrap();
        let empty_file_err = load_validated_replay_corpus(root).unwrap_err();
        assert!(
            empty_file_err
                .to_string()
                .contains("empty or corrupt JSONL"),
            "{empty_file_err:#}"
        );

        // 4. Valid `.jsonl` alongside a corrupt `.jsonl` STILL fails closed (no silent skip!).
        let mut tree = AttemptTree::new();
        tree.add_node(AttemptNode {
            id: "att-1".into(),
            parent_id: None,
            generation: 1,
            branch_id: "b1".into(),
            hypothesis_id: "h1".into(),
            description: "valid root".into(),
            diff_sha256: "abc".into(),
            patch: None,
            sab_report_path: None,
            metrics: None,
            composite_score: Some(0.80),
            tokens_used: Some(100),
            wall_time_ms: 50,
            status: AttemptStatus::Evaluated,
            failure_class: None,
            failure_reason: None,
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: None,
            git_tree_id: None,
            created_at: "2026-10-20T00:00:00Z".into(),
        })
        .unwrap();
        tree.save_to_jsonl(&f1).unwrap();

        let corrupt = attempts_dir.join("02_corrupt.jsonl");
        std::fs::write(&corrupt, "{corrupt-json-line\n").unwrap();
        let mixed_corrupt_err = load_validated_replay_corpus(root).unwrap_err();
        assert!(
            mixed_corrupt_err.to_string().contains("02_corrupt.jsonl"),
            "{mixed_corrupt_err:#}"
        );

        // 5. Removing the corrupt file leaves a clean corpus that loads cleanly.
        std::fs::remove_file(&corrupt).unwrap();
        let (_, loaded) = load_validated_replay_corpus(root).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].1.len(), 1);
    }

    #[tokio::test]
    async fn rollback_improve_tree_protects_operator_files_when_prerun_git_snapshots_fail() {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join("tracked.txt"), "committed baseline\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "tracked.txt"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        let head = current_head_sha(root).await;
        assert!(head.is_some());

        // Operator has BOTH pre-run uncommitted tracked edits AND a pre-run untracked file.
        std::fs::write(
            root.join("tracked.txt"),
            "committed baseline\nprecious operator edit\n",
        )
        .unwrap();
        std::fs::write(root.join("operator_notes.md"), "precious operator notes\n").unwrap();

        // Healthy capture marks all 3 validity flags true.
        let healthy = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(healthy.is_rollback_safe());
        assert!(healthy.snapshot_failure_reason().is_none());

        // Simulate a failed `git stash create` + failed `git ls-files` snapshot
        // (`tracked_stash: None`, `untracked_before: Vec::new()`, validity flags false).
        let mut degraded = healthy;
        degraded.tracked_stash = None;
        degraded.untracked_before.clear();
        degraded.tracked_snapshot_valid = false;
        degraded.untracked_snapshot_valid = false;
        assert!(!degraded.is_rollback_safe());
        let reason = degraded
            .snapshot_failure_reason()
            .expect("degraded snapshot must report failure reason");
        assert!(
            reason.contains("git stash create") && reason.contains("git ls-files --others"),
            "{reason}"
        );

        // Even if `rollback_improve_tree` is called directly with a degraded snapshot,
        // it MUST NOT run `git restore --source HEAD` over the operator's dirty tracked
        // file AND MUST NOT delete the operator's pre-run untracked file!
        let rb = rollback_improve_tree(root, &degraded).await;
        assert!(!rb.restored_tracked);
        assert!(rb.removed_untracked.is_empty());
        assert_eq!(
            std::fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "committed baseline\nprecious operator edit\n",
            "operator's pre-run dirty tracked edit must survive degraded rollback"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("operator_notes.md")).unwrap(),
            "precious operator notes\n",
            "operator's pre-run untracked file must survive degraded rollback"
        );
        assert!(
            rb.notes
                .iter()
                .any(|n| n.contains("refusing `git restore --source HEAD`"))
                && rb
                    .notes
                    .iter()
                    .any(|n| n.contains("pre-run `git ls-files --others` snapshot failed")),
            "expected explicit rollback notes, got: {:?}",
            rb.notes
        );
    }

    #[test]
    fn evolve_rsi_default_and_arms_fail_closed_with_ok_false_when_nothing_landed_or_no_consensus() {
        use super::{
            build_evolve_arms_cli_outcome, build_evolve_default_cli_outcome,
            build_evolve_rsi_cli_outcome, RsiCliVerdict,
        };
        use std::path::Path;

        // 1. RSI: NoImprovementsLanded -> ok: false + Err; Improved -> ok: true + None.
        let (rsi_fail_json, rsi_fail_err) =
            build_evolve_rsi_cli_outcome(&RsiCliVerdict::NoImprovementsLanded {
                iterations_run: 3,
                attempts_run: 2,
            })
            .unwrap();
        assert_eq!(rsi_fail_json["ok"], serde_json::json!(false));
        assert_eq!(rsi_fail_json["status"], "no_improvements_landed");
        assert_eq!(rsi_fail_json["improvements_landed"], 0);
        assert!(rsi_fail_err
            .as_deref()
            .is_some_and(|e| e.contains("no improvements landed")));

        let (rsi_ok_json, rsi_ok_err) = build_evolve_rsi_cli_outcome(&RsiCliVerdict::Improved {
            iterations_run: 3,
            attempts_run: 2,
            improvements_landed: 1,
        })
        .unwrap();
        assert_eq!(rsi_ok_json["ok"], serde_json::json!(true));
        assert_eq!(rsi_ok_json["status"], "improved");
        assert!(rsi_ok_err.is_none());

        // 2. Default evolve: landed == 0 -> ok: false + Err; landed > 0 -> ok: true + None.
        let (def_fail_json, def_fail_err) =
            build_evolve_default_cli_outcome("completed", 4, 0, 12.5);
        assert_eq!(def_fail_json["ok"], serde_json::json!(false));
        assert_eq!(def_fail_json["status"], "no_improvements_landed");
        assert_eq!(def_fail_json["improvements_landed"], 0);
        assert!(def_fail_err
            .as_deref()
            .is_some_and(|e| e.contains("no improvements landed")));

        let (def_ok_json, def_ok_err) = build_evolve_default_cli_outcome("completed", 4, 2, 12.5);
        assert_eq!(def_ok_json["ok"], serde_json::json!(true));
        assert_eq!(def_ok_json["status"], "improved");
        assert_eq!(def_ok_json["improvements_landed"], 2);
        assert!(def_ok_err.is_none());

        // 3. Arms: consensus_met == false -> ok: false + Err; consensus_met == true -> ok: true + None.
        let report_path = Path::new("/tmp/evolve-arms/report.json");
        let (arms_fail_json, arms_fail_err) =
            build_evolve_arms_cli_outcome(false, 1, 3, report_path);
        assert_eq!(arms_fail_json["ok"], serde_json::json!(false));
        assert_eq!(arms_fail_json["status"], "no_consensus");
        assert_eq!(arms_fail_json["consensus_met"], false);
        assert!(arms_fail_err
            .as_deref()
            .is_some_and(|e| e.contains("no consensus met")));

        let (arms_ok_json, arms_ok_err) = build_evolve_arms_cli_outcome(true, 2, 3, report_path);
        assert_eq!(arms_ok_json["ok"], serde_json::json!(true));
        assert_eq!(arms_ok_json["status"], "consensus_met");
        assert_eq!(arms_ok_json["consensus_met"], true);
        assert!(arms_ok_err.is_none());
    }

    #[tokio::test]
    async fn unborn_repo_and_gitignore_mutations_never_delete_operator_files_on_rollback() {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};

        // 1. Unborn git repository (`git init` with zero commits): `is_rollback_safe()` MUST be
        //    false so `improve` refuses to start the agent, AND `rollback_improve_tree` called
        //    directly on that snapshot MUST NOT delete pre-existing staged or untracked files.
        let unborn_tmp = tempfile::tempdir().unwrap();
        let unborn_root = unborn_tmp.path();
        crate::safety::git_exec::git_command(
            unborn_root,
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["init"])
        .output()
        .unwrap();
        std::fs::write(unborn_root.join("operator_staged.rs"), "pub fn keep() {}\n").unwrap();
        std::fs::write(unborn_root.join("operator_untracked.txt"), "keep me\n").unwrap();
        crate::safety::git_exec::git_command(
            unborn_root,
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["add", "operator_staged.rs"])
        .output()
        .unwrap();

        let unborn_head = current_head_sha(unborn_root).await;
        assert!(unborn_head.is_none());
        let unborn_snap = snapshot_improve_tree(unborn_root, unborn_head.as_deref()).await;
        assert!(
            !unborn_snap.is_rollback_safe(),
            "unborn repository without HEAD must never be classified rollback-safe"
        );
        assert!(unborn_snap
            .snapshot_failure_reason()
            .as_deref()
            .is_some_and(|r| r.contains("missing git HEAD commit")));
        // Simulate unstaging `operator_staged.rs` so it appears in `git ls-files --others`
        // while missing from `unborn_snap.untracked_before`.
        crate::safety::git_exec::git_command(
            unborn_root,
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["rm", "--cached", "operator_staged.rs"])
        .output()
        .unwrap();
        let unborn_rb = rollback_improve_tree(unborn_root, &unborn_snap).await;
        assert!(unborn_rb.removed_untracked.is_empty());
        assert!(unborn_root.join("operator_staged.rs").exists());
        assert!(unborn_root.join("operator_untracked.txt").exists());

        // 2. `.gitignore` mutation during a run (even when `.gitignore` is untracked or
        //    tracked restore cannot revert an untracked subdir `.gitignore`): pre-existing
        //    ignored operator files and directories MUST NEVER be treated as newly created
        //    and deleted during rollback, while genuinely new agent files ARE deleted.
        let repo_tmp = tempfile::tempdir().unwrap();
        let root = repo_tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "*.secret\nlocal_cache/\n").unwrap();
        std::fs::write(root.join("src.rs"), "pub fn base() {}\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "src.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "init"])
            .output()
            .unwrap();

        // Operator has pre-existing ignored files: root `api.secret`, nested `local_cache/data.db`,
        // AND a file ignored by an untracked subdirectory `sub/.gitignore` (`sub/private.key`).
        std::fs::write(root.join("api.secret"), "TOP_SECRET_OPERATOR_KEY\n").unwrap();
        std::fs::create_dir_all(root.join("local_cache")).unwrap();
        std::fs::write(root.join("local_cache/data.db"), "PRECIOUS_CACHE\n").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/.gitignore"), "private.key\n").unwrap();
        std::fs::write(root.join("sub/private.key"), "OPERATOR_PRIVATE_KEY\n").unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        // Agent edits tracked `.gitignore`, deletes untracked `sub/.gitignore` (which `git restore`
        // cannot restore because `sub/.gitignore` was untracked!), and creates `agent_junk.tmp`.
        std::fs::write(root.join(".gitignore"), "\n").unwrap();
        std::fs::remove_file(root.join("sub/.gitignore")).unwrap();
        std::fs::write(root.join("agent_junk.tmp"), "delete me\n").unwrap();

        let rb = rollback_improve_tree(root, &snap).await;
        assert!(rb.restored_tracked);
        assert!(!root.join("agent_junk.tmp").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("api.secret")).unwrap(),
            "TOP_SECRET_OPERATOR_KEY\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("local_cache/data.db")).unwrap(),
            "PRECIOUS_CACHE\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sub/private.key")).unwrap(),
            "OPERATOR_PRIVATE_KEY\n",
            "pre-existing file ignored via untracked sub/.gitignore must survive rollback even after sub/.gitignore was deleted"
        );
    }

    #[tokio::test]
    async fn evolve_investigate_and_replay_fail_closed_when_report_file_cannot_be_written() {
        use super::{handle_evolve_command, EvolveCommandArgs};
        use crate::config::Config;
        use crate::evolution::tree_log::{AttemptNode, AttemptStatus, AttemptTree};
        use crate::ui::components::WorkshopContext;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let _cwd = crate::test_support::CwdGuard::enter(root);
        let _out = crate::test_support::OutputStateGuard::hold();
        crate::output::set_json_mode(true);

        let attempts_dir = root.join(".selfware/attempts");
        std::fs::create_dir_all(&attempts_dir).unwrap();

        // Seed 2 valid attempt trees so both `replay` and `investigate` succeed through analysis
        // and reach the final report-export stage.
        for (idx, fname) in [(1usize, "01_run.jsonl"), (2usize, "02_run.jsonl")] {
            let mut tree = AttemptTree::new();
            tree.add_node(AttemptNode {
                id: format!("att-{idx}"),
                parent_id: None,
                generation: 1,
                branch_id: format!("b{idx}"),
                hypothesis_id: format!("h{idx}"),
                description: "valid attempt".into(),
                diff_sha256: "abc".into(),
                patch: None,
                sab_report_path: None,
                metrics: None,
                composite_score: Some(0.75),
                tokens_used: Some(100),
                wall_time_ms: 50,
                status: AttemptStatus::Evaluated,
                failure_class: None,
                failure_reason: None,
                output_tail: None,
                binary_sha256: None,
                base_commit: None,
                committed_commit: None,
                action_type: None,
                git_tree_id: None,
                created_at: "2026-10-20T00:00:00Z".into(),
            })
            .unwrap();
            tree.save_to_jsonl(&attempts_dir.join(fname)).unwrap();
        }

        // Plant directories at the target report paths (`investigation_report_latest.md` and
        // `replay_validation_latest.json`) so `write_selfware_artifact_checked` deterministically
        // fails to replace them with regular files across all OSes/users (even root).
        std::fs::create_dir_all(root.join(".selfware/investigation_report_latest.md")).unwrap();
        std::fs::create_dir_all(root.join(".selfware/replay_validation_latest.json")).unwrap();

        let cfg = Config::default();
        let ctx = WorkshopContext::from_config(&cfg.endpoint, &cfg.model);

        for wf in ["investigate", "replay"] {
            crate::reset_failure_reported_for_test();
            let err = handle_evolve_command(
                &cfg,
                &ctx,
                true,
                EvolveCommandArgs {
                    generations: 1,
                    population: 2,
                    parallel: 1,
                    dry_run: false,
                    workflow: wf.to_string(),
                    arms_file: None,
                    consensus: 2,
                    replicates: 1,
                    bench_cmd: None,
                    arm_sandbox: true,
                    keep_arms: false,
                },
            )
            .await
            .expect_err(&format!(
                "`evolve --workflow {wf}` must exit non-zero when report file write fails"
            ));
            assert!(
                err.to_string()
                    .contains("Failed to export investigative dossier")
                    || err
                        .to_string()
                        .contains("Failed to write replay validation report"),
                "unexpected error for {wf}: {err:#}"
            );
            assert!(
                crate::failure_reported(),
                "`evolve --workflow {wf}` in JSON mode must emit `ok: false` and mark failure reported"
            );
        }
    }

    #[tokio::test]
    async fn snapshot_and_rollback_restore_untracked_and_ignored_bytes_and_refuse_embedded_repos() {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};
        #[cfg(unix)]
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(
            root.join(".gitignore"),
            "*.secret\nlocal_cache/\ntarget/\n.selfware/\n",
        )
        .unwrap();
        std::fs::write(root.join("tracked.rs"), "pub fn base() -> u32 { 1 }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "tracked.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        // Pre-existing untracked files + pre-existing ignored operator files + internal target/.selfware
        std::fs::write(root.join("notes.txt"), "operator untracked v1\n").unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/local.sh"), "#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(
            root.join("scripts/local.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::write(root.join("api.secret"), "SECRET_KEY=operator-original\n").unwrap();
        std::fs::create_dir_all(root.join("local_cache")).unwrap();
        std::fs::write(root.join("local_cache/data.db"), b"\x00\x01PRECIOUS\xff").unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("target/debug/build.bin"), b"cargo-cache").unwrap();
        std::fs::create_dir_all(root.join(".selfware")).unwrap();
        std::fs::write(root.join(".selfware/state.json"), b"{}").unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(
            snap.is_rollback_safe(),
            "clean workspace with regular untracked & ignored operator files must be rollback-safe: {:?}",
            snap.snapshot_failure_reason()
        );

        // Simulate failed agent run mutating/deleting/replacing untracked and ignored operator files
        // and creating new untracked + new ignored workspace files.
        std::fs::write(root.join("tracked.rs"), "BROKEN\n").unwrap();
        std::fs::write(root.join("notes.txt"), "AGENT_OVERWROTE_UNTRACKED\n").unwrap();
        std::fs::remove_file(root.join("scripts/local.sh")).unwrap();
        // Replace deleted file with a directory to ensure rollback safely removes directory blocker.
        std::fs::create_dir_all(root.join("scripts/local.sh/blocker")).unwrap();
        std::fs::write(root.join("scripts/local.sh/blocker/x"), "junk").unwrap();
        // Overwrite one ignored file and delete another (replacing it with a symlink on unix).
        std::fs::write(root.join("api.secret"), "AGENT_CORRUPTED_SECRET\n").unwrap();
        std::fs::remove_file(root.join("local_cache/data.db")).unwrap();
        let outside_victim = tempfile::tempdir().unwrap();
        let outside_file = outside_victim.path().join("outside.txt");
        std::fs::write(&outside_file, "OUTSIDE_MUST_SURVIVE").unwrap();
        #[cfg(unix)]
        symlink(&outside_file, root.join("local_cache/data.db")).unwrap();
        // Create brand-new untracked and ignored workspace files.
        std::fs::write(root.join("agent_new.txt"), "new untracked\n").unwrap();
        std::fs::write(root.join("agent_leaked.secret"), "new ignored\n").unwrap();
        std::fs::write(
            root.join("local_cache/agent_extra.db"),
            "new ignored in dir\n",
        )
        .unwrap();

        let rb = rollback_improve_tree(root, &snap).await;
        assert!(
            rb.is_complete(),
            "rollback must report complete when tracked, untracked, and ignored files all restored: {}",
            rb.render()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("tracked.rs")).unwrap(),
            "pub fn base() -> u32 { 1 }\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("notes.txt")).unwrap(),
            "operator untracked v1\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("scripts/local.sh")).unwrap(),
            "#!/bin/sh\necho ok\n"
        );
        #[cfg(unix)]
        assert_eq!(
            std::fs::symlink_metadata(root.join("scripts/local.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        assert_eq!(
            std::fs::read_to_string(root.join("api.secret")).unwrap(),
            "SECRET_KEY=operator-original\n"
        );
        assert_eq!(
            std::fs::read(root.join("local_cache/data.db")).unwrap(),
            b"\x00\x01PRECIOUS\xff"
        );
        assert!(!std::fs::symlink_metadata(root.join("local_cache/data.db"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read_to_string(&outside_file).unwrap(),
            "OUTSIDE_MUST_SURVIVE"
        );
        assert!(!root.join("agent_new.txt").exists());
        assert!(!root.join("agent_leaked.secret").exists());
        assert!(!root.join("local_cache/agent_extra.db").exists());

        // Pre-existing symlinked untracked or ignored file MUST fail closed in `is_rollback_safe()`.
        #[cfg(unix)]
        {
            symlink(&outside_file, root.join("linked_note.txt")).unwrap();
            let sym_snap = snapshot_improve_tree(root, head.as_deref()).await;
            assert!(!sym_snap.is_rollback_safe());
            assert!(sym_snap
                .snapshot_failure_reason()
                .as_deref()
                .is_some_and(|r| r.contains("is a symlink")));
            std::fs::remove_file(root.join("linked_note.txt")).unwrap();

            symlink(&outside_file, root.join("linked.secret")).unwrap();
            let ig_sym_snap = snapshot_improve_tree(root, head.as_deref()).await;
            assert!(!ig_sym_snap.is_rollback_safe());
            assert!(ig_sym_snap
                .snapshot_failure_reason()
                .as_deref()
                .is_some_and(|r| r.contains("is a symlink")));
            std::fs::remove_file(root.join("linked.secret")).unwrap();
        }

        // Pre-existing embedded git repository (`nested/.git`) MUST fail closed in `is_rollback_safe()`.
        std::fs::create_dir_all(root.join("nested")).unwrap();
        crate::safety::git_exec::git_command(
            root.join("nested"),
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["init"])
        .output()
        .unwrap();
        std::fs::write(root.join("nested/inner.rs"), "pub fn inner() {}\n").unwrap();
        let emb_snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(
            !emb_snap.is_rollback_safe(),
            "workspace with pre-existing embedded git repo must refuse live improve"
        );
        let emb_reason = emb_snap.snapshot_failure_reason().unwrap();
        assert!(
            emb_reason.contains("embedded git repository") && emb_reason.contains("nested"),
            "expected embedded repo failure reason, got: {emb_reason}"
        );
    }

    #[tokio::test]
    async fn rollback_never_remove_dir_alls_operator_files_when_git_init_collapses_directory_and_reports_incomplete_honestly(
    ) {
        use super::{
            current_head_sha, format_improve_failure_with_rollback, rollback_improve_tree,
            snapshot_improve_tree, ImproveFailureStage, ImproveRollback,
        };
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "*.env\n").unwrap();
        std::fs::create_dir_all(root.join("tracked_sub")).unwrap();
        std::fs::write(root.join("tracked_sub/lib.rs"), "pub fn ok() {}\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "tracked_sub/lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "init"])
            .output()
            .unwrap();

        // `sub/` has NO tracked files — only pre-existing untracked `sub/keep.txt` and
        // pre-existing ignored `sub/secret.env`. When the agent runs `git init sub`,
        // `git ls-files --others --exclude-standard -z` collapses `sub/` to `"sub/"`.
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/keep.txt"), "PRECIOUS_UNTRACKED\n").unwrap();
        std::fs::write(root.join("sub/secret.env"), "PRECIOUS_IGNORED_ENV=1\n").unwrap();
        std::fs::write(root.join("tracked_sub/keep.txt"), "TRACKED_SUB_KEEP\n").unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        // 1. Healthy snapshot rollback after `git init sub` + `git init tracked_sub`.
        crate::safety::git_exec::git_command(
            root.join("sub"),
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["init"])
        .output()
        .unwrap();
        crate::safety::git_exec::git_command(
            root.join("tracked_sub"),
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["init"])
        .output()
        .unwrap();
        std::fs::write(root.join("sub/agent_junk.rs"), "bad\n").unwrap();
        std::fs::write(root.join("sub/keep.txt"), "AGENT_DAMAGED\n").unwrap();
        std::fs::remove_file(root.join("sub/secret.env")).unwrap();
        std::fs::write(root.join("tracked_sub/agent_junk.rs"), "bad\n").unwrap();

        let rb = rollback_improve_tree(root, &snap).await;
        assert!(
            rb.is_complete(),
            "expected complete rollback: {}",
            rb.render()
        );
        assert!(!root.join("sub/.git").exists());
        assert!(!root.join("tracked_sub/.git").exists());
        assert!(!root.join("sub/agent_junk.rs").exists());
        assert!(!root.join("tracked_sub/agent_junk.rs").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("sub/keep.txt")).unwrap(),
            "PRECIOUS_UNTRACKED\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sub/secret.env")).unwrap(),
            "PRECIOUS_IGNORED_ENV=1\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("tracked_sub/keep.txt")).unwrap(),
            "TRACKED_SUB_KEEP\n"
        );

        // 2. Defense-in-depth: even if `rollback_improve_tree` is called with byte snapshots
        //    and embedded-repo scan disabled (so `"sub/"` arrives collapsed directly into the
        //    `created_untracked` directory walker with zero byte snapshots), `sub/keep.txt`
        //    and `sub/secret.env` MUST NOT be deleted by `remove_dir_all`!
        let mut no_bytes_snap = snapshot_improve_tree(root, head.as_deref()).await;
        no_bytes_snap.embedded_repos_scan_valid = false;
        no_bytes_snap.untracked_bytes_before.clear();
        no_bytes_snap.untracked_bytes_snapshot_valid = false;
        no_bytes_snap.ignored_bytes_before.clear();
        no_bytes_snap.ignored_bytes_snapshot_valid = false;
        assert!(!no_bytes_snap.is_rollback_safe());

        crate::safety::git_exec::git_command(
            root.join("sub"),
            crate::safety::git_exec::GitScope::Internal,
        )
        .args(["init"])
        .output()
        .unwrap();
        std::fs::write(root.join("sub/agent_only.txt"), "remove me\n").unwrap();

        let degraded_rb = rollback_improve_tree(root, &no_bytes_snap).await;
        assert!(
            !degraded_rb.is_complete(),
            "rollback without verified byte snapshots must NOT claim is_complete()"
        );
        assert!(!root.join("sub/agent_only.txt").exists());
        assert!(!root.join("sub/.git").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("sub/keep.txt")).unwrap(),
            "PRECIOUS_UNTRACKED\n",
            "collapsed directory cleanup must never remove_dir_all pre-run untracked files"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sub/secret.env")).unwrap(),
            "PRECIOUS_IGNORED_ENV=1\n",
            "collapsed directory cleanup must never remove_dir_all pre-run ignored operator files"
        );

        // 3. Failure formatter only claims `"was rolled back"` when `rollback.is_complete()`.
        let (ok_gate_status, ok_gate_msg) =
            format_improve_failure_with_rollback(ImproveFailureStage::Gate, "clippy red", &rb);
        assert_eq!(ok_gate_status, "gate_failed");
        assert!(ok_gate_msg.contains("the attempt was rolled back"));

        let incomplete_rb = ImproveRollback {
            restored_tracked: true,
            committed_since_head: 1,
            failed_restores: vec![(PathBuf::from("api.secret"), "EACCES".into())],
            ..Default::default()
        };
        assert!(!incomplete_rb.is_complete());
        let (inc_gate_status, inc_gate_msg) = format_improve_failure_with_rollback(
            ImproveFailureStage::Gate,
            "clippy red",
            &incomplete_rb,
        );
        assert_eq!(inc_gate_status, "gate_failed_rollback_incomplete");
        assert!(inc_gate_msg.contains("rollback was INCOMPLETE"));
        assert!(!inc_gate_msg.contains("the attempt was rolled back"));

        let (inc_agent_status, inc_agent_msg) = format_improve_failure_with_rollback(
            ImproveFailureStage::Agent,
            "llm timeout",
            &incomplete_rb,
        );
        assert_eq!(inc_agent_status, "agent_failed_rollback_incomplete");
        assert!(inc_agent_msg.contains("rollback was INCOMPLETE"));
        assert!(!inc_agent_msg.contains("its changes were rolled back"));
    }

    #[tokio::test]
    async fn evolve_replay_and_investigate_dry_run_emit_ok_false_dry_run_status_and_exit_nonzero() {
        use super::{
            build_evolve_investigate_cli_outcome, build_evolve_replay_cli_outcome,
            handle_evolve_command, run_evolve_arms, EvolveArmsArgs, EvolveCommandArgs,
        };
        use crate::config::Config;
        use crate::evolution::tree_log::{AttemptNode, AttemptStatus, AttemptTree};
        use crate::ui::components::WorkshopContext;
        use std::path::Path;

        // 1. Pure JSON outcome builders: `--dry-run` NEVER emits `ok: true`, `"completed"`,
        //    or `"ready_for_promotion"` alongside `report_path: null`.
        let empty_outcome = crate::evolution::replay::ReplayValidationOutcome {
            summaries: vec![],
            discovery_stability: None,
            validation_stability: None,
            beta: 0.2,
        };
        let (rep_dry_json, rep_dry_err) = build_evolve_replay_cli_outcome(
            true,
            "ready_for_promotion",
            4,
            12,
            None,
            &empty_outcome,
        );
        assert_eq!(rep_dry_json["ok"], serde_json::json!(false));
        assert_eq!(rep_dry_json["status"], "dry_run");
        assert_eq!(rep_dry_json["dry_run"], true);
        assert_eq!(rep_dry_json["evaluated_status"], "ready_for_promotion");
        assert!(rep_dry_json["report_path"].is_null());
        assert_eq!(rep_dry_json["active_policy_written"], false);
        assert!(rep_dry_err
            .as_deref()
            .is_some_and(|e| e.contains("dry-run: replay validation report")));

        let (rep_live_json, rep_live_err) = build_evolve_replay_cli_outcome(
            false,
            "ready_for_promotion",
            4,
            12,
            Some(Path::new("/tmp/.selfware/replay_validation_latest.json")),
            &empty_outcome,
        );
        assert_eq!(rep_live_json["ok"], serde_json::json!(true));
        assert_eq!(rep_live_json["status"], "ready_for_promotion");
        assert_eq!(rep_live_json["dry_run"], false);
        assert!(!rep_live_json["report_path"].is_null());
        assert!(rep_live_err.is_none());

        let (inv_dry_json, inv_dry_err) = build_evolve_investigate_cli_outcome(true, 3, None);
        assert_eq!(inv_dry_json["ok"], serde_json::json!(false));
        assert_eq!(inv_dry_json["status"], "dry_run");
        assert_eq!(inv_dry_json["dry_run"], true);
        assert!(inv_dry_json["report_path"].is_null());
        assert!(inv_dry_err
            .as_deref()
            .is_some_and(|e| e.contains("dry-run: investigative report")));

        let (inv_live_json, inv_live_err) = build_evolve_investigate_cli_outcome(
            false,
            3,
            Some(Path::new("/tmp/.selfware/investigation_report_latest.md")),
        );
        assert_eq!(inv_live_json["ok"], serde_json::json!(true));
        assert_eq!(inv_live_json["status"], "completed");
        assert_eq!(inv_live_json["dry_run"], false);
        assert!(!inv_live_json["report_path"].is_null());
        assert!(inv_live_err.is_none());

        // 2. End-to-end `handle_evolve_command(..., dry_run: true)` for `replay` and `investigate`:
        //    must return `Err` (non-zero exit), mark failure reported in JSON mode, and write no files.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let _cwd = crate::test_support::CwdGuard::enter(root);
        let _out = crate::test_support::OutputStateGuard::hold();
        crate::output::set_json_mode(true);

        let attempts_dir = root.join(".selfware/attempts");
        std::fs::create_dir_all(&attempts_dir).unwrap();
        for (idx, fname) in [(1usize, "01_run.jsonl"), (2usize, "02_run.jsonl")] {
            let mut tree = AttemptTree::new();
            tree.add_node(AttemptNode {
                id: format!("att-{idx}"),
                parent_id: None,
                generation: 1,
                branch_id: format!("b{idx}"),
                hypothesis_id: format!("h{idx}"),
                description: "valid attempt".into(),
                diff_sha256: "abc".into(),
                patch: None,
                sab_report_path: None,
                metrics: None,
                composite_score: Some(0.80),
                tokens_used: Some(100),
                wall_time_ms: 50,
                status: AttemptStatus::Evaluated,
                failure_class: None,
                failure_reason: None,
                output_tail: None,
                binary_sha256: None,
                base_commit: None,
                committed_commit: None,
                action_type: None,
                git_tree_id: None,
                created_at: "2026-10-20T00:00:00Z".into(),
            })
            .unwrap();
            tree.save_to_jsonl(&attempts_dir.join(fname)).unwrap();
        }

        let cfg = Config::default();
        let ctx = WorkshopContext::from_config(&cfg.endpoint, &cfg.model);

        for wf in ["replay", "investigate"] {
            crate::reset_failure_reported_for_test();
            let err = handle_evolve_command(
                &cfg,
                &ctx,
                true,
                EvolveCommandArgs {
                    generations: 1,
                    population: 2,
                    parallel: 1,
                    dry_run: true,
                    workflow: wf.to_string(),
                    arms_file: None,
                    consensus: 2,
                    replicates: 1,
                    bench_cmd: None,
                    arm_sandbox: true,
                    keep_arms: false,
                },
            )
            .await
            .expect_err(&format!(
                "`evolve --workflow {wf} --dry-run` must exit non-zero when report is not written"
            ));
            assert!(
                err.to_string().contains("dry-run:"),
                "expected dry-run non-zero error for {wf}, got: {err:#}"
            );
            assert!(
                crate::failure_reported(),
                "`evolve --workflow {wf} --dry-run` in JSON mode must mark failure reported"
            );
        }
        assert!(!root
            .join(".selfware/replay_validation_latest.json")
            .exists());
        assert!(!root.join(".selfware/active_policy.json").exists());
        assert!(!root
            .join(".selfware/investigation_report_latest.md")
            .exists());

        // 3. `evolve --workflow arms --dry-run` also rejects an empty `arms.json` fail-closed.
        let empty_arms = root.join("empty_arms.json");
        std::fs::write(&empty_arms, "[]\n").unwrap();
        crate::reset_failure_reported_for_test();
        let empty_arms_err = run_evolve_arms(EvolveArmsArgs {
            repo_root: root.to_path_buf(),
            arms_file: Some(empty_arms),
            consensus: 2,
            replicates: 1,
            parallel: 1,
            bench_cmd: None,
            arm_sandbox: false,
            keep_arms: false,
            dry_run: true,
        })
        .await
        .expect_err("`evolve --workflow arms --dry-run` must reject 0-arm file");
        assert!(empty_arms_err.to_string().contains("0 candidate arms"));
        assert!(crate::failure_reported());
    }

    #[tokio::test]
    async fn snapshot_and_rollback_reject_assume_unchanged_and_skip_worktree_tracked_files() {
        use super::{
            current_head_sha, parse_hidden_index_flags_nul_list, rollback_improve_tree,
            snapshot_improve_tree,
        };
        use std::path::PathBuf;

        // 1. Pure parser unit checks (including fail-closed on malformed records).
        assert!(
            parse_hidden_index_flags_nul_list(b"H src/lib.rs\0C src/main.rs\0")
                .unwrap()
                .is_empty()
        );
        let parsed = parse_hidden_index_flags_nul_list(
            b"H clean.rs\0h assume.rs\0S skip.rs\0s both_flags.rs\0",
        )
        .unwrap();
        assert_eq!(
            parsed,
            vec![
                ('h', PathBuf::from("assume.rs")),
                ('s', PathBuf::from("both_flags.rs")),
                ('S', PathBuf::from("skip.rs")),
            ]
        );
        assert!(parse_hidden_index_flags_nul_list(b"malformed_without_tag\0").is_err());

        // 2. End-to-end git repository with `--assume-unchanged` and `--skip-worktree`.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join("assume.rs"), "pub fn assume() -> u32 { 0 }\n").unwrap();
        std::fs::write(root.join("skip.rs"), "pub fn skip() -> u32 { 0 }\n").unwrap();
        std::fs::write(root.join("normal.rs"), "pub fn normal() -> u32 { 0 }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "assume.rs", "skip.rs", "normal.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        let head = current_head_sha(root).await;

        // 2a. `--assume-unchanged` with local edit (plus a normal dirty file so `tracked_stash` is Some).
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--assume-unchanged", "assume.rs"])
            .output()
            .unwrap();
        std::fs::write(
            root.join("assume.rs"),
            "pub fn assume() -> u32 { 999 /* operator hidden edit */ }\n",
        )
        .unwrap();
        std::fs::write(root.join("normal.rs"), "pub fn normal() -> u32 { 1 }\n").unwrap();

        let assume_snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(!assume_snap.is_rollback_safe());
        assert!(!assume_snap.tracked_snapshot_valid);
        assert_eq!(
            assume_snap.hidden_index_flag_paths,
            vec![PathBuf::from("assume.rs")]
        );
        let assume_reason = assume_snap.snapshot_failure_reason().unwrap();
        assert!(
            assume_reason.contains("assume.rs") && assume_reason.contains("assume-unchanged"),
            "expected diagnostic naming assume-unchanged path, got: {assume_reason}"
        );

        // Calling `rollback_improve_tree` directly must refuse `git restore` and preserve `assume.rs`.
        let assume_rb = rollback_improve_tree(root, &assume_snap).await;
        assert!(!assume_rb.restored_tracked);
        assert!(!assume_rb.is_complete());
        assert!(assume_rb
            .unverified_components
            .contains(&"hidden_index_flags".to_string()));
        assert_eq!(
            std::fs::read_to_string(root.join("assume.rs")).unwrap(),
            "pub fn assume() -> u32 { 999 /* operator hidden edit */ }\n"
        );

        // Reset `assume.rs` and test `--skip-worktree`.
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--no-assume-unchanged", "assume.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("assume.rs"), "pub fn assume() -> u32 { 0 }\n").unwrap();
        std::fs::write(root.join("normal.rs"), "pub fn normal() -> u32 { 0 }\n").unwrap();

        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--skip-worktree", "skip.rs"])
            .output()
            .unwrap();
        std::fs::write(
            root.join("skip.rs"),
            "pub fn skip() -> u32 { 777 /* operator skip-worktree edit */ }\n",
        )
        .unwrap();

        let skip_snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(!skip_snap.is_rollback_safe());
        assert!(!skip_snap.tracked_snapshot_valid);
        assert_eq!(
            skip_snap.hidden_index_flag_paths,
            vec![PathBuf::from("skip.rs")]
        );
        let skip_reason = skip_snap.snapshot_failure_reason().unwrap();
        assert!(
            skip_reason.contains("skip.rs") && skip_reason.contains("skip-worktree"),
            "expected diagnostic naming skip-worktree path, got: {skip_reason}"
        );

        let skip_rb = rollback_improve_tree(root, &skip_snap).await;
        assert!(!skip_rb.restored_tracked);
        assert!(!skip_rb.is_complete());
        assert!(skip_rb
            .unverified_components
            .contains(&"hidden_index_flags".to_string()));
        assert_eq!(
            std::fs::read_to_string(root.join("skip.rs")).unwrap(),
            "pub fn skip() -> u32 { 777 /* operator skip-worktree edit */ }\n"
        );

        // 2c. Clean pre-run snapshot: if the AGENT sets `--skip-worktree` during a failed run,
        //     rollback clears the agent's index flag and restores the clean pre-run file.
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--no-skip-worktree", "skip.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("skip.rs"), "pub fn skip() -> u32 { 0 }\n").unwrap();

        let clean_snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(clean_snap.is_rollback_safe());

        std::fs::write(root.join("skip.rs"), "AGENT_HIDDEN_MUTATION\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--skip-worktree", "skip.rs"])
            .output()
            .unwrap();

        let clean_rb = rollback_improve_tree(root, &clean_snap).await;
        assert!(clean_rb.is_complete(), "got: {}", clean_rb.render());
        assert_eq!(
            std::fs::read_to_string(root.join("skip.rs")).unwrap(),
            "pub fn skip() -> u32 { 0 }\n"
        );
    }

    #[tokio::test]
    async fn rollback_improve_tree_preserves_partially_staged_hunks_and_staged_new_files() {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join("partial.rs"), "v0\n").unwrap();
        std::fs::write(root.join("untouched.rs"), "u0\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "partial.rs", "untouched.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        // Pre-run state:
        // 1) `partial.rs`: HEAD = "v0\n", staged index = "v1\n", worktree = "v2\n"
        std::fs::write(root.join("partial.rs"), "v1\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "partial.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("partial.rs"), "v2\n").unwrap();

        // 2) `staged_new.rs`: absent in HEAD, staged index = "n1\n", worktree = "n2\n"
        std::fs::write(root.join("staged_new.rs"), "n1\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "staged_new.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("staged_new.rs"), "n2\n").unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());
        assert!(snap.pre_run_index_tree.is_some());
        assert!(snap.tracked_stash.is_some());

        // Agent mutates both staged index and worktree, deletes `untouched.rs`,
        // and `git add`s a brand-new file `agent_added.rs` during a failed run.
        std::fs::write(root.join("partial.rs"), "v3_agent\n").unwrap();
        std::fs::write(root.join("staged_new.rs"), "n3_agent\n").unwrap();
        std::fs::write(root.join("agent_added.rs"), "agent_new\n").unwrap();
        std::fs::remove_file(root.join("untouched.rs")).unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "partial.rs", "staged_new.rs", "agent_added.rs"])
            .output()
            .unwrap();

        let rb = rollback_improve_tree(root, &snap).await;
        assert!(rb.is_complete(), "rollback must complete: {}", rb.render());
        assert!(rb.restored_tracked);

        // Worktree contents match pre-run worktree ("v2\n", "n2\n", "u0\n"), and `agent_added.rs` is gone.
        assert_eq!(
            std::fs::read_to_string(root.join("partial.rs")).unwrap(),
            "v2\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("staged_new.rs")).unwrap(),
            "n2\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("untouched.rs")).unwrap(),
            "u0\n"
        );
        assert!(!root.join("agent_added.rs").exists());

        // Staged index contents match pre-run staged index ("v1\n", "n1\n"), NOT flattened to "v2\n"/"n2\n"!
        let staged_partial =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["show", ":partial.rs"])
                .output()
                .unwrap();
        assert!(staged_partial.status.success());
        assert_eq!(String::from_utf8_lossy(&staged_partial.stdout), "v1\n");

        let staged_new =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["show", ":staged_new.rs"])
                .output()
                .unwrap();
        assert!(staged_new.status.success());
        assert_eq!(String::from_utf8_lossy(&staged_new.stdout), "n1\n");

        let porcelain_out =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["status", "--porcelain"])
                .output()
                .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&porcelain_out.stdout),
            "MM partial.rs\nAM staged_new.rs\n"
        );
    }

    #[tokio::test]
    async fn snapshot_and_rollback_restore_selfware_bytes_and_flag_deleted_or_mutated_target_incomplete(
    ) {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), ".selfware/\ntarget/\n").unwrap();
        std::fs::write(root.join("lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        std::fs::create_dir_all(root.join(".selfware")).unwrap();
        let note_bytes = b"{\"operator_note\":\"preserve-me\"}\n";
        std::fs::write(root.join(".selfware/config_note.json"), note_bytes).unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        let keep_bin_bytes = b"\x00\x01TARGET_KEEP_BIN\xfe\xff";
        std::fs::write(root.join("target/keep.bin"), keep_bin_bytes).unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(
            snap.is_rollback_safe(),
            "repo with .selfware/ and target/ must remain rollback-safe: {:?}",
            snap.snapshot_failure_reason()
        );

        // 1. Deleting `.selfware/config_note.json` (and planting a new `.selfware/agent_tmp.json`)
        //    while leaving `target/keep.bin` intact restores `.selfware/config_note.json` byte-for-byte
        //    and removes `.selfware/agent_tmp.json` with `rollback.is_complete() == true`.
        std::fs::remove_file(root.join(".selfware/config_note.json")).unwrap();
        std::fs::write(root.join(".selfware/agent_tmp.json"), b"{\"junk\":1}").unwrap();

        let rb1 = rollback_improve_tree(root, &snap).await;
        assert!(
            rb1.is_complete(),
            "expected complete rollback: {}",
            rb1.render()
        );
        assert_eq!(
            std::fs::read(root.join(".selfware/config_note.json")).unwrap(),
            note_bytes
        );
        assert!(!root.join(".selfware/agent_tmp.json").exists());
        assert!(rb1
            .restored_operator_files
            .contains(&PathBuf::from(".selfware/config_note.json")));

        // 2. Deleting BOTH `.selfware/config_note.json` AND un-snapshotted `target/keep.bin`:
        //    `.selfware/config_note.json` still comes back byte-for-byte, AND `rollback.is_complete()`
        //    is FALSE because `target/keep.bin` was deleted and could not be byte-restored.
        std::fs::remove_file(root.join(".selfware/config_note.json")).unwrap();
        std::fs::remove_file(root.join("target/keep.bin")).unwrap();

        let rb2 = rollback_improve_tree(root, &snap).await;
        assert_eq!(
            std::fs::read(root.join(".selfware/config_note.json")).unwrap(),
            note_bytes
        );
        assert!(
            !rb2.is_complete(),
            "deleting un-snapshotted target/keep.bin must mark rollback incomplete"
        );
        assert!(rb2
            .deleted_pre_existing_untracked
            .contains(&PathBuf::from("target/keep.bin")));
        assert!(rb2
            .unverified_components
            .contains(&"unrestored_excluded_dir".to_string()));

        // 3. Mutating un-snapshotted `target/keep.bin` in place also marks `rollback.is_complete() == false`.
        std::fs::write(root.join("target/keep.bin"), b"MUTATED_TARGET_BYTES").unwrap();
        let rb3 = rollback_improve_tree(root, &snap).await;
        assert!(!rb3.is_complete());
        assert!(rb3
            .unverified_components
            .contains(&"unrestored_excluded_dir".to_string()));
    }

    #[tokio::test]
    async fn evolve_investigate_exports_all_attempt_dossiers_matching_attempts_analyzed() {
        use super::{export_all_dossiers_markdown, handle_evolve_command, EvolveCommandArgs};
        use crate::config::Config;
        use crate::evolution::investigate::{export_markdown, investigate_attempts_file};
        use crate::evolution::tree_log::{compute_sha256, AttemptNode, AttemptStatus, AttemptTree};
        use crate::ui::components::WorkshopContext;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let _cwd = crate::test_support::CwdGuard::enter(root);
        let _out = crate::test_support::OutputStateGuard::hold();
        crate::output::set_json_mode(false);

        let attempts_dir = root.join(".selfware/attempts");
        std::fs::create_dir_all(&attempts_dir).unwrap();
        let log_path = attempts_dir.join("01_multi_attempts.jsonl");

        let mut tree = AttemptTree::new();
        let specs = [
            ("att-alpha-01", None, "first root hypothesis alpha", 0.71),
            (
                "att-beta-02",
                Some("att-alpha-01"),
                "second child hypothesis beta",
                0.83,
            ),
            (
                "att-gamma-03",
                Some("att-beta-02"),
                "third grandchild hypothesis gamma",
                0.91,
            ),
        ];
        for (idx, (id, parent, desc, score)) in specs.iter().enumerate() {
            let patch = format!(
                "--- a/src/m{idx}.rs\n+++ b/src/m{idx}.rs\n@@ -1 +1 @@\n-pub fn f{idx}() -> usize {{ 0 }}\n+pub fn f{idx}() -> usize {{ 1 }}\n"
            );
            tree.add_node(AttemptNode {
                id: (*id).to_string(),
                parent_id: parent.map(str::to_string),
                generation: idx + 1,
                branch_id: "branch-main".into(),
                hypothesis_id: format!("hyp-{}", idx + 1),
                description: (*desc).to_string(),
                diff_sha256: compute_sha256(patch.as_bytes()),
                patch: Some(patch),
                sab_report_path: None,
                metrics: None,
                composite_score: Some(*score),
                tokens_used: Some(250),
                wall_time_ms: 120,
                status: AttemptStatus::Evaluated,
                failure_class: None,
                failure_reason: None,
                output_tail: None,
                binary_sha256: None,
                base_commit: None,
                committed_commit: None,
                action_type: None,
                git_tree_id: None,
                created_at: format!("2026-10-20T00:0{idx}:00Z"),
            })
            .unwrap();
        }
        tree.save_to_jsonl(&log_path).unwrap();

        let dossiers = investigate_attempts_file(&log_path, root).unwrap();
        assert_eq!(dossiers.len(), 3);
        // Single-dossier export remains identical to `export_markdown(&dossiers[0])`.
        assert_eq!(
            export_all_dossiers_markdown(&dossiers[..1]),
            export_markdown(&dossiers[0])
        );

        let cfg = Config::default();
        let ctx = WorkshopContext::from_config(&cfg.endpoint, &cfg.model);
        handle_evolve_command(
            &cfg,
            &ctx,
            true,
            EvolveCommandArgs {
                generations: 1,
                population: 2,
                parallel: 1,
                dry_run: false,
                workflow: "investigate".to_string(),
                arms_file: None,
                consensus: 2,
                replicates: 1,
                bench_cmd: None,
                arm_sandbox: true,
                keep_arms: false,
            },
        )
        .await
        .expect("multi-attempt investigate must succeed and export all dossiers");

        let report_md =
            std::fs::read_to_string(root.join(".selfware/investigation_report_latest.md")).unwrap();
        assert!(
            report_md.contains("# RSI Investigative Review Report (3 Attempts Analyzed)"),
            "report header must reflect all 3 analyzed attempts:\n{report_md}"
        );
        for (id, _, desc, _) in &specs {
            let heading = format!("# RSI Investigative Review Dossier: `{id}`");
            assert!(
                report_md.contains(&heading),
                "missing dossier heading `{heading}` in exported report"
            );
            assert!(
                report_md.contains(desc),
                "missing hypothesis description `{desc}` for `{id}` in exported report"
            );
        }
    }

    #[tokio::test]
    async fn overcap_selfware_files_fail_is_rollback_safe_and_mark_direct_rollback_incomplete() {
        use super::{
            current_head_sha, rollback_improve_tree, snapshot_improve_tree,
            MAX_SINGLE_SNAPSHOT_FILE_BYTES,
        };
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), ".selfware/\ntarget/\n").unwrap();
        std::fs::write(root.join("lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        std::fs::create_dir_all(root.join(".selfware")).unwrap();
        let small_bytes = b"{\"small\":\"preserve-me\"}\n";
        std::fs::write(root.join(".selfware/small.json"), small_bytes).unwrap();

        let overcap_len = (MAX_SINGLE_SNAPSHOT_FILE_BYTES as usize) + 1;
        let overcap_path = root.join(".selfware/overcap.bin");
        std::fs::write(&overcap_path, vec![b'A'; overcap_len]).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&overcap_path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let orig_meta = std::fs::symlink_metadata(&overcap_path).unwrap();
        let orig_mtime = orig_meta.modified().unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(!snap.selfware_bytes_complete);
        assert!(
            !snap.is_rollback_safe(),
            "over-cap .selfware/ file must NEVER count as a rollback-safe snapshot"
        );
        let reason = snap
            .snapshot_failure_reason()
            .expect("over-cap .selfware/ snapshot must surface failure reason");
        assert!(
            reason.contains(".selfware/overcap.bin")
                && reason.contains("single-file snapshot limit"),
            "expected over-cap .selfware/ diagnostic, got: {reason}"
        );

        // 1. Even before any mutation, a direct `rollback_improve_tree` call MUST report
        //    `!rb.is_complete()` because `.selfware/` exceeded byte-snapshot caps.
        let rb_untouched = rollback_improve_tree(root, &snap).await;
        assert!(
            !rb_untouched.is_complete(),
            "rollback with over-cap .selfware/ snapshot must never claim is_complete(): {}",
            rb_untouched.render()
        );
        assert!(rb_untouched
            .unverified_components
            .contains(&"selfware_bytes_incomplete".to_string()));

        // 2. Same-length rewrite of `.selfware/overcap.bin` preserving exact mtime and mode
        //    is ALSO caught by SHA-256 excluded digest verification while small `.selfware/`
        //    files that fit in cap are still restored byte-for-byte.
        std::fs::write(root.join(".selfware/small.json"), b"CORRUPTED").unwrap();
        std::fs::write(&overcap_path, vec![b'B'; overcap_len]).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&overcap_path, std::fs::Permissions::from_mode(0o640)).unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&overcap_path)
                .unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        let post_meta = std::fs::symlink_metadata(&overcap_path).unwrap();
        assert_eq!(post_meta.len(), orig_meta.len());
        assert_eq!(post_meta.modified().unwrap(), orig_mtime);

        let rb_rewritten = rollback_improve_tree(root, &snap).await;
        assert_eq!(
            std::fs::read(root.join(".selfware/small.json")).unwrap(),
            small_bytes
        );
        assert!(!rb_rewritten.is_complete());
        assert!(rb_rewritten
            .unverified_components
            .contains(&"selfware_bytes_incomplete".to_string()));
        assert!(rb_rewritten
            .unverified_components
            .contains(&"unrestored_excluded_dir".to_string()));
        assert!(rb_rewritten.render().contains(".selfware/overcap.bin"));

        // 3. Non-gitignored `.selfware/overcap.bin` (appearing in `untracked_before`) also
        //    fails `is_rollback_safe()` and marks direct rollback incomplete.
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "unignore selfware"])
            .output()
            .unwrap();
        let head2 = current_head_sha(root).await;
        let snap2 = snapshot_improve_tree(root, head2.as_deref()).await;
        assert!(!snap2.selfware_bytes_complete);
        assert!(!snap2.is_rollback_safe());
        let rb2 = rollback_improve_tree(root, &snap2).await;
        assert!(!rb2.is_complete());
        assert!(rb2
            .unverified_components
            .contains(&"selfware_bytes_incomplete".to_string()));
    }

    #[tokio::test]
    async fn same_length_mtime_and_mode_preserving_rewrite_in_target_is_caught_by_sha256_digest() {
        use super::{current_head_sha, rollback_improve_tree, snapshot_improve_tree};
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(root.join("lib.rs"), "pub fn ok() -> u32 { 1 }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        std::fs::create_dir_all(root.join("target")).unwrap();
        let artifact = root.join("target/artifact.bin");
        let orig_bytes = b"ORIGINAL_TARGET_ARTIFACT_PAYLOAD";
        let rewritten_bytes = b"TAMPERED_TARGET_ARTIFACT_PAYLOAD";
        assert_eq!(orig_bytes.len(), rewritten_bytes.len());
        std::fs::write(&artifact, orig_bytes).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&artifact, std::fs::Permissions::from_mode(0o640)).unwrap();

        let orig_meta = std::fs::symlink_metadata(&artifact).unwrap();
        let orig_mtime = orig_meta.modified().unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());
        assert!(snap.excluded_inventory_complete);

        // Rewrite `target/artifact.bin` with the EXACT same byte length, mode, and mtime.
        std::fs::write(&artifact, rewritten_bytes).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&artifact, std::fs::Permissions::from_mode(0o640)).unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&artifact)
                .unwrap();
            f.set_modified(orig_mtime).unwrap();
        }

        let spoofed_meta = std::fs::symlink_metadata(&artifact).unwrap();
        assert_eq!(spoofed_meta.len(), orig_meta.len());
        assert_eq!(spoofed_meta.modified().unwrap(), orig_mtime);
        #[cfg(unix)]
        assert_eq!(
            spoofed_meta.permissions().mode() & 0o7777,
            orig_meta.permissions().mode() & 0o7777
        );

        let rb = rollback_improve_tree(root, &snap).await;
        assert!(
            !rb.is_complete(),
            "same-length rewrite keeping exact mtime and mode MUST be caught by SHA-256 digest: {}",
            rb.render()
        );
        assert!(rb
            .unverified_components
            .contains(&"unrestored_excluded_dir".to_string()));
        assert!(
            rb.render().contains("target/artifact.bin"),
            "rollback diagnostic must name mutated excluded path: {}",
            rb.render()
        );

        // Restoring the exact original bytes, mode, and mtime returns to `is_complete() == true`,
        // while changing non-exec permission bits (`0o640` -> `0o666`) with identical bytes & mtime
        // is ALSO caught by the mode+content SHA-256 digest.
        std::fs::write(&artifact, orig_bytes).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&artifact, std::fs::Permissions::from_mode(0o640)).unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&artifact)
                .unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        let rb_restored = rollback_improve_tree(root, &snap).await;
        assert!(rb_restored.is_complete(), "{}", rb_restored.render());

        #[cfg(unix)]
        {
            std::fs::set_permissions(&artifact, std::fs::Permissions::from_mode(0o666)).unwrap();
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&artifact)
                .unwrap();
            f.set_modified(orig_mtime).unwrap();
            let rb_mode = rollback_improve_tree(root, &snap).await;
            assert!(
                !rb_mode.is_complete(),
                "non-exec permission mode change on excluded artifact must be caught: {}",
                rb_mode.render()
            );
        }
    }

    #[tokio::test]
    async fn no_changes_cycle_rolls_back_clobbered_selfware_and_gitignored_secrets_and_reports_honestly(
    ) {
        use super::{
            classify_improve_cycle_changes, current_head_sha, detect_improve_workspace_changes,
            finalize_improve_cycle_after_gates, format_improve_no_changes_with_rollback,
            snapshot_improve_tree, ImproveCycleVerdict, ImprovePostGateOutcome,
        };
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "*.secret\n.selfware/\ntarget/\n").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 42 }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "src/lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        std::fs::create_dir_all(root.join(".selfware")).unwrap();
        let state_bytes = b"{\"iteration\":7,\"status\":\"healthy\"}\n";
        std::fs::write(root.join(".selfware/state.json"), state_bytes).unwrap();
        let secret_bytes = b"API_KEY=operator-live-secret-token\n";
        std::fs::write(root.join("api.secret"), secret_bytes).unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        let cache_path = root.join("target/cache.bin");
        std::fs::write(&cache_path, b"CACHE_V1").unwrap();
        let orig_cache_mtime = std::fs::symlink_metadata(&cache_path)
            .unwrap()
            .modified()
            .unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        // 1. Clean untouched `NoChanges` run reports `"working tree is unchanged relative to baseline"`.
        match finalize_improve_cycle_after_gates(root, &snap)
            .await
            .unwrap()
        {
            ImprovePostGateOutcome::NoChanges { rollback } => {
                let (status, error_msg, human_line) =
                    format_improve_no_changes_with_rollback(&rollback);
                assert_eq!(status, "no_changes");
                assert!(rollback.is_complete());
                assert!(!rollback.repaired_side_effects());
                assert_eq!(
                    error_msg,
                    "no_changes: improvement agent finished without modifying any workspace files"
                );
                assert!(human_line.contains("working tree is unchanged relative to baseline"));
            }
            other => panic!("expected NoChanges, got {other:?}"),
        }

        // 2. Agent clobbers `.selfware/state.json` AND gitignored `api.secret`, and plants
        //    `.selfware/noise.tmp` + `leaked.secret`, without modifying tracked workspace files:
        //    still classifies as `NoChanges`, runs `rollback_improve_tree`, restores BOTH files
        //    byte-for-byte, deletes planted noise, and reports rolled-back side effects honestly.
        let state_mtime = std::fs::symlink_metadata(root.join(".selfware/state.json"))
            .unwrap()
            .modified()
            .unwrap();
        let same_len_corrupt_state = b"{\"iteration\":0,\"status\":\"CORRUPT\"}\n";
        assert_eq!(same_len_corrupt_state.len(), state_bytes.len());
        std::fs::write(root.join(".selfware/state.json"), same_len_corrupt_state).unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(root.join(".selfware/state.json"))
                .unwrap();
            f.set_modified(state_mtime).unwrap();
        }
        std::fs::write(root.join("api.secret"), b"CLOBBERED_SECRET\n").unwrap();
        std::fs::write(root.join(".selfware/noise.tmp"), b"noise").unwrap();
        std::fs::write(root.join("leaked.secret"), b"leaked").unwrap();

        let detected = detect_improve_workspace_changes(root, &snap).await.unwrap();
        assert!(detected.is_empty());
        assert_eq!(
            classify_improve_cycle_changes(detected),
            ImproveCycleVerdict::NoChanges
        );

        match finalize_improve_cycle_after_gates(root, &snap)
            .await
            .unwrap()
        {
            ImprovePostGateOutcome::NoChanges { rollback } => {
                let (status, error_msg, human_line) =
                    format_improve_no_changes_with_rollback(&rollback);
                assert_eq!(status, "no_changes");
                assert!(rollback.is_complete(), "{}", rollback.render());
                assert!(rollback.repaired_side_effects());
                assert!(rollback
                    .restored_operator_files
                    .contains(&PathBuf::from(".selfware/state.json")));
                assert!(rollback
                    .restored_operator_files
                    .contains(&PathBuf::from("api.secret")));
                assert_eq!(
                    std::fs::read(root.join(".selfware/state.json")).unwrap(),
                    state_bytes
                );
                assert_eq!(
                    std::fs::read(root.join("api.secret")).unwrap(),
                    secret_bytes
                );
                assert!(!root.join(".selfware/noise.tmp").exists());
                assert!(!root.join("leaked.secret").exists());
                assert!(
                    error_msg.contains("non-workspace side effects were rolled back to baseline"),
                    "{error_msg}"
                );
                assert!(!error_msg.contains("without modifying any"));
                assert!(
                    !human_line.contains("working tree is unchanged relative to baseline"),
                    "{human_line}"
                );
            }
            other => panic!("expected NoChanges, got {other:?}"),
        }

        // 3. If a `NoChanges` run also mutates an un-restorable excluded file (`target/cache.bin`,
        //    even preserving exact length and mtime), rollback restores `api.secret` and `.selfware/`
        //    AND reports `"no_changes_rollback_incomplete"`, NEVER claiming the tree matches baseline.
        std::fs::write(root.join("api.secret"), b"DAMAGED_AGAIN\n").unwrap();
        std::fs::write(&cache_path, b"CACHE_V2").unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&cache_path)
                .unwrap();
            f.set_modified(orig_cache_mtime).unwrap();
        }

        match finalize_improve_cycle_after_gates(root, &snap)
            .await
            .unwrap()
        {
            ImprovePostGateOutcome::NoChanges { rollback } => {
                let (status, error_msg, human_line) =
                    format_improve_no_changes_with_rollback(&rollback);
                assert_eq!(
                    std::fs::read(root.join("api.secret")).unwrap(),
                    secret_bytes
                );
                assert!(!rollback.is_complete());
                assert_eq!(status, "no_changes_rollback_incomplete");
                assert!(
                    error_msg.contains("INCOMPLETE") && error_msg.contains("target/cache.bin"),
                    "{error_msg}"
                );
                assert!(!error_msg.contains("working tree is unchanged"));
                assert!(!human_line.contains("working tree is unchanged"));
            }
            other => panic!("expected NoChanges, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn failed_index_read_tree_preserves_partially_staged_live_index_and_valid_restore_swaps_atomically(
    ) {
        use super::{current_head_sha, restore_tracked_index_and_worktree, snapshot_improve_tree};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "line1\nline2\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "src/lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        // Stage hunk 1 in `.git/index`, then write unstaged hunk 2 in worktree (partially staged file).
        std::fs::write(root.join("src/lib.rs"), "line1_staged\nline2\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", "src/lib.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("src/lib.rs"), "line1_staged\nline2_unstaged\n").unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        let pre_index_bytes = std::fs::read(root.join(".git/index")).unwrap();
        let pre_cached_diff =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["diff", "--cached"])
                .output()
                .unwrap()
                .stdout;
        assert!(
            String::from_utf8_lossy(&pre_cached_diff).contains("+line1_staged"),
            "expected partially staged hunk in index"
        );

        // G1a: A failing `read-tree --reset` must NEVER run `read-tree --empty` on `.git/index`
        // or lose the partially staged blob.
        let worktree_source = snap
            .tracked_stash
            .as_deref()
            .or(snap.pre_run_head.as_deref())
            .unwrap();
        let restored = restore_tracked_index_and_worktree(
            root,
            "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            worktree_source,
        )
        .await;
        assert!(!restored, "invalid index tree must return false");
        assert_eq!(
            std::fs::read(root.join(".git/index")).unwrap(),
            pre_index_bytes,
            "live .git/index bytes must remain completely untouched when read-tree fails"
        );
        let after_fail_cached_diff =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["diff", "--cached"])
                .output()
                .unwrap()
                .stdout;
        assert_eq!(after_fail_cached_diff, pre_cached_diff);
        let leftover_temp_indices: Vec<_> = std::fs::read_dir(root.join(".git"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("index.selfware_restore.")
            })
            .collect();
        assert!(
            leftover_temp_indices.is_empty(),
            "temporary staged index files must be cleaned up on failure: {leftover_temp_indices:?}"
        );

        // G1b: Even if the agent sets `--assume-unchanged` and clobbers worktree/index during the run,
        // a valid `restore_tracked_index_and_worktree` atomically swaps a fresh `GIT_INDEX_FILE`
        // restoring both the partially staged index hunk and unstaged worktree hunk while clearing
        // `--assume-unchanged`.
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["update-index", "--assume-unchanged", "src/lib.rs"])
            .output()
            .unwrap();
        std::fs::write(root.join("src/lib.rs"), "CLOBBERED\n").unwrap();

        let restored_ok = restore_tracked_index_and_worktree(
            root,
            snap.pre_run_index_tree.as_deref().unwrap(),
            worktree_source,
        )
        .await;
        assert!(restored_ok);
        assert_eq!(
            std::fs::read_to_string(root.join("src/lib.rs")).unwrap(),
            "line1_staged\nline2_unstaged\n"
        );
        let restored_cached_diff =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["diff", "--cached"])
                .output()
                .unwrap()
                .stdout;
        assert_eq!(restored_cached_diff, pre_cached_diff);
        let ls_v =
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(["ls-files", "-v", "src/lib.rs"])
                .output()
                .unwrap()
                .stdout;
        assert!(
            String::from_utf8_lossy(&ls_v).starts_with("H "),
            "fresh GIT_INDEX_FILE swap must clear --assume-unchanged bit: {}",
            String::from_utf8_lossy(&ls_v)
        );
    }

    #[tokio::test]
    async fn post_gate_git_diff_error_rolls_back_snapshotted_selfware_and_gitignored_files() {
        use super::{
            current_head_sha, finalize_improve_cycle_after_gates, snapshot_improve_tree,
            ImprovePostGateDiffError,
        };

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "*.secret\n.selfware/\n").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "src/lib.rs"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        std::fs::create_dir_all(root.join(".selfware")).unwrap();
        let state_bytes = b"{\"cycle\":3,\"ok\":true}\n";
        std::fs::write(root.join(".selfware/state.json"), state_bytes).unwrap();
        let secret_bytes = b"API_SECRET=operator-live-token\n";
        std::fs::write(root.join("api.secret"), secret_bytes).unwrap();

        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        // 1. Corrupt `.git/index` so `detect_improve_workspace_changes` (`git diff`) fails after gates,
        //    while clobbering `.selfware/state.json`, `api.secret`, and `src/lib.rs`, plus planting `leaked.secret`.
        std::fs::write(root.join(".selfware/state.json"), b"{\"corrupt\":true}\n").unwrap();
        std::fs::write(root.join("api.secret"), b"CLOBBERED\n").unwrap();
        std::fs::write(root.join("leaked.secret"), b"LEAKED\n").unwrap();
        std::fs::write(root.join("src/lib.rs"), "BROKEN\n").unwrap();
        std::fs::write(root.join(".git/index"), b"CORRUPT_INDEX").unwrap();

        let err = finalize_improve_cycle_after_gates(root, &snap)
            .await
            .expect_err("corrupt .git/index must fail post-gate diff check");
        let typed = err
            .downcast_ref::<ImprovePostGateDiffError>()
            .expect("must return typed ImprovePostGateDiffError after executing rollback");
        assert_eq!(typed.status, "gate_failed", "{}", typed.message);
        assert!(
            typed
                .message
                .contains("post-gate workspace diff check failed"),
            "{}",
            typed.message
        );
        assert_eq!(
            std::fs::read(root.join(".selfware/state.json")).unwrap(),
            state_bytes
        );
        assert_eq!(
            std::fs::read(root.join("api.secret")).unwrap(),
            secret_bytes
        );
        assert_eq!(
            std::fs::read_to_string(root.join("src/lib.rs")).unwrap(),
            "pub fn ok() -> bool { true }\n"
        );
        assert!(!root.join("leaked.secret").exists());

        // 2. Even if `git diff` fails against an unresolvable baseline ref (so git tracked restore is
        //    incomplete), snapshotted `.selfware/state.json` and `api.secret` are STILL rolled back on disk.
        std::fs::write(root.join(".selfware/state.json"), b"{\"corrupt\":2}\n").unwrap();
        std::fs::write(root.join("api.secret"), b"CLOBBERED_2\n").unwrap();
        let mut bad_ref_snap = snap.clone();
        bad_ref_snap.tracked_stash = Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string());
        bad_ref_snap.pre_run_index_tree =
            Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string());
        let err2 = finalize_improve_cycle_after_gates(root, &bad_ref_snap)
            .await
            .expect_err("bad baseline ref must fail post-gate diff check");
        let typed2 = err2
            .downcast_ref::<ImprovePostGateDiffError>()
            .expect("must return typed ImprovePostGateDiffError");
        assert_eq!(
            typed2.status, "gate_failed_rollback_incomplete",
            "{}",
            typed2.message
        );
        assert_eq!(
            std::fs::read(root.join(".selfware/state.json")).unwrap(),
            state_bytes
        );
        assert_eq!(
            std::fs::read(root.join("api.secret")).unwrap(),
            secret_bytes
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn special_mode_bit_only_change_on_snapshotted_operator_file_is_detected_and_restored() {
        use super::{
            compute_workspace_entry_digest, current_head_sha, finalize_improve_cycle_after_gates,
            format_improve_no_changes_with_rollback, snapshot_improve_tree, ImprovePostGateOutcome,
        };
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@selfware.local"][..],
            &["config", "user.name", "Test"][..],
        ] {
            crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::write(root.join(".gitignore"), "*.secret\n").unwrap();
        std::fs::write(root.join("README.md"), "# demo\n").unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["add", ".gitignore", "README.md"])
            .output()
            .unwrap();
        crate::safety::git_exec::git_command(root, crate::safety::git_exec::GitScope::Internal)
            .args(["commit", "-m", "baseline"])
            .output()
            .unwrap();

        let secret_path = root.join("operator_tool.secret");
        std::fs::write(&secret_path, b"#!/bin/sh\necho ok\n").unwrap();
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            std::fs::symlink_metadata(&secret_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o0755
        );

        let orig_digest = compute_workspace_entry_digest(&secret_path);
        let head = current_head_sha(root).await;
        let snap = snapshot_improve_tree(root, head.as_deref()).await;
        assert!(snap.is_rollback_safe());

        // Flip setuid (0o4000) or sticky (0o1000) ONLY — preserving file bytes, length, and `& 0o777 == 0o755`.
        let mutated_mode = [0o4755u32, 0o1755u32, 0o2755u32]
            .into_iter()
            .find(|&candidate| {
                std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(candidate))
                    .is_ok()
                    && (std::fs::symlink_metadata(&secret_path)
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o7777)
                        == candidate
            })
            .expect("at least one of setuid/sticky/setgid must be settable on owner temp file");
        assert_eq!(mutated_mode & 0o777, 0o755);
        assert_ne!(
            compute_workspace_entry_digest(&secret_path),
            orig_digest,
            "workspace entry digest must distinguish 0o7000 special mode bits"
        );

        match finalize_improve_cycle_after_gates(root, &snap)
            .await
            .unwrap()
        {
            ImprovePostGateOutcome::NoChanges { rollback } => {
                let (status, error_msg, human_line) =
                    format_improve_no_changes_with_rollback(&rollback);
                assert_eq!(status, "no_changes");
                assert!(rollback.is_complete(), "{}", rollback.render());
                assert!(
                    rollback.repaired_side_effects(),
                    "0o7000 mode mutation must be detected and repaired, never reported unchanged"
                );
                assert!(rollback
                    .restored_operator_files
                    .contains(&PathBuf::from("operator_tool.secret")));
                assert_eq!(
                    std::fs::symlink_metadata(&secret_path)
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o7777,
                    0o0755
                );
                assert!(
                    !human_line.contains("working tree is unchanged relative to baseline"),
                    "{human_line}"
                );
                assert!(
                    error_msg.contains("non-workspace side effects were rolled back to baseline"),
                    "{error_msg}"
                );
            }
            other => panic!("expected NoChanges, got {other:?}"),
        }
    }

    #[test]
    fn improve_gate_guard_finalizer_kills_and_fails_on_lingering_descendants_or_unknown_accounting()
    {
        let mut clean = crate::tools::process_guard::ProcessGroupGuard::new(None);
        crate::cli::improve_cmd::finalize_improve_gate_guard(
            &mut clean,
            "cargo",
            &["test", "--lib"],
        )
        .expect("clean gate guard must disarm");
        assert!(clean.was_disarmed_cleanly_for_test());
        assert!(!clean.was_killed_for_test());

        let mut active = crate::tools::process_guard::ProcessGroupGuard::new(None);
        active.set_simulated_active_job_processes_for_test(true);
        let err = crate::cli::improve_cmd::finalize_improve_gate_guard(
            &mut active,
            "cargo",
            &["test", "--lib"],
        )
        .expect_err("active descendants must fail improve gate");
        assert!(err
            .to_string()
            .contains("lingering descendant processes or unverified job accounting"));
        assert!(active.was_killed_for_test());
        assert!(!active.was_disarmed_cleanly_for_test());

        let mut unknown = crate::tools::process_guard::ProcessGroupGuard::new(None);
        unknown.set_simulated_job_accounting_unknown_for_test(true);
        let err = crate::cli::improve_cmd::finalize_improve_gate_guard(
            &mut unknown,
            "cargo",
            &["clippy"],
        )
        .expect_err("unknown job accounting must fail improve gate");
        assert!(err
            .to_string()
            .contains("lingering descendant processes or unverified job accounting"));
        assert!(unknown.was_killed_for_test());
        assert!(!unknown.was_disarmed_cleanly_for_test());
    }
}
