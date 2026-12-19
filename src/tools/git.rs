use super::file::{resolve_safety_config, validate_tool_path_for_write};
use super::workspace_root::CommandRootExt;
use super::Tool;
use crate::config::SafetyConfig;
use anyhow::{Context, Result};
use async_trait::async_trait;
use git2::{Repository, StatusOptions};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tracing::{info, warn};

/// Validate a git tag name to prevent shell injection.
///
/// Only allows alphanumeric characters plus `-`, `.`, `_`, and `/`.
/// Rejects spaces, shell metacharacters, control characters, and empty names.
fn validate_tag_name(name: &str) -> Result<()> {
    if name.is_empty() {
        anyhow::bail!("Tag name must not be empty");
    }
    if name.len() > 256 {
        anyhow::bail!("Tag name too long (max 256 characters)");
    }
    for c in name.chars() {
        if !(c.is_alphanumeric() || c == '-' || c == '.' || c == '_' || c == '/') {
            anyhow::bail!(
                "Invalid character '{}' in tag name '{}'. Only alphanumeric, '-', '.', '_', '/' are allowed.",
                c,
                name
            );
        }
    }
    // Reject names starting with '-' (could be interpreted as a flag)
    if name.starts_with('-') {
        anyhow::bail!("Tag name must not start with '-'");
    }
    Ok(())
}

/// Validate a git reference or commit identifier (`HEAD`, branch name, tag, or SHA)
/// against flag injection (`-`), range/reflog syntax (`..`, `@{`), and invalid
/// `git check-ref-format` characters.
pub(crate) fn validate_git_ref_name(name: &str) -> Result<()> {
    if name.is_empty() {
        anyhow::bail!("Git ref must not be empty");
    }
    if name.len() > 255 {
        anyhow::bail!("Git ref too long (max 255 characters)");
    }
    if name.starts_with('-') {
        anyhow::bail!("Git ref must not start with '-': {name:?}");
    }
    let bad_char = |c: char| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '~' | '^' | ':' | '?' | '*' | '[' | '\\' | ';' | '&' | '|' | '$' | '`' | '<' | '>'
            )
    };
    if name.chars().any(bad_char)
        || name.contains("..")
        || name.contains("@{")
        || name == "@"
        || name.contains("//")
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name
            .split('/')
            .any(|c| c.is_empty() || c.starts_with('.') || c.ends_with(".lock"))
    {
        anyhow::bail!("Invalid git ref name: {name:?}");
    }
    Ok(())
}

/// Validate and normalise a model-supplied `git_push` `branch`.
///
/// The branch reaches git after `--`, so it cannot become a flag, but git
/// still reads it as a *refspec*: `+HEAD:main` force-pushes HEAD onto `main`
/// (bypassing both the `force` block and the protected-branch compare, which
/// only saw the literal string), `feature:main` writes `main`, and `:main`
/// deletes it. A branch must therefore be a plain branch name: a leading
/// `refs/heads/` is stripped, then `+`, `:` and everything
/// `git check-ref-format --branch` rejects are refused. The caller pushes the
/// explicit refspec `refs/heads/<b>:refs/heads/<b>`, so the protected-branch
/// check sees the real destination (review, 0.9.2).
pub(crate) fn normalize_push_branch(raw: &str) -> Result<String> {
    let b = raw.strip_prefix("refs/heads/").unwrap_or(raw);
    if b.is_empty() {
        anyhow::bail!("git_push `branch` must not be empty");
    }
    if b.starts_with('-') {
        anyhow::bail!("git_push `branch` must be a name, not an option: {raw:?}");
    }
    if b.contains('+') || b.contains(':') {
        anyhow::bail!(
            "git_push `branch` must be a plain branch name, not a refspec: {raw:?} \
             ('+' forces and ':' picks the destination; use `force`, which is blocked, \
             or check out the branch you mean to push)"
        );
    }
    let bad_char =
        |c: char| c.is_control() || matches!(c, ' ' | '~' | '^' | '?' | '*' | '[' | '\\');
    if b.chars().any(bad_char)
        || b.contains("..")
        || b.contains("@{")
        || b == "@"
        || b.contains("//")
        || b.ends_with('/')
        || b.ends_with('.')
        || b.split('/')
            .any(|c| c.starts_with('.') || c.ends_with(".lock"))
        || b.starts_with("refs/")
        || b == "HEAD"
    {
        anyhow::bail!("git_push `branch` is not a valid branch name: {raw:?}");
    }
    Ok(b.to_string())
}

/// Syntactic check on a model-supplied `git_push` `remote`.
///
/// Only a *named* remote (`origin`, `upstream`) may be pushed to. Anything
/// git would treat as a location instead — a URL (`https://`, `ssh://`,
/// `git://`, `file://`), scp-style `user@host:repo`, or a local path
/// (`/tmp/x`, `./x`, `../x`, `~/x`) — ships the workspace to an arbitrary
/// destination and is refused. The tool additionally requires the name to be
/// one listed by `git remote` ([`ensure_configured_remote`]), because git
/// falls back to treating an unknown bare name as a path.
pub(crate) fn validate_push_remote_syntax(remote: &str) -> Result<()> {
    let bad = remote.is_empty()
        || remote.starts_with('-')
        || remote.starts_with('/')
        || remote.starts_with('.')
        || remote.starts_with('~')
        || remote.contains("://")
        || remote.contains(':')
        || remote.contains('@')
        || remote.contains('\\')
        || remote.chars().any(|c| c.is_control() || c.is_whitespace());
    if bad {
        anyhow::bail!(
            "git_push `remote` must be the name of a configured remote (e.g. origin), \
             not a URL, host or path: {remote:?}"
        );
    }
    Ok(())
}

/// Require `remote` to be one of the remotes `git remote` lists.
pub(crate) fn ensure_configured_remote(remote: &str, configured: &[String]) -> Result<()> {
    if configured.iter().any(|r| r == remote) {
        return Ok(());
    }
    anyhow::bail!(
        "git_push `remote` {remote:?} is not a configured remote (configured: {configured:?}); \
         add it with `git remote add` first"
    )
}

/// Counter for unique temp file names within the same process.
static COMMIT_MSG_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The directory whose git configuration governs a `git -C <repo_path>`
/// call: `repo_path` under the workspace root when it is a directory, its
/// parent directory when it names a file inside a subdirectory (which may
/// itself be a nested git repository), or the workspace root otherwise.
fn git_config_dir(repo_path: &str) -> std::path::PathBuf {
    let root = crate::tools::workspace_root::current().path();
    let joined = root.join(repo_path);
    if joined.is_dir() {
        joined
    } else {
        joined
            .parent()
            .filter(|p| p.is_dir())
            .map(std::path::Path::to_path_buf)
            .unwrap_or(root)
    }
}

/// Whether the repository's own hooks ran for a commit in `dir`: only in a
/// trusted repository (`crate::safety::git_exec`, `GitScope::UserOperation`).
fn repository_hooks_note(dir: &std::path::Path) -> &'static str {
    if crate::safety::git_exec::repo_is_trusted(dir) {
        "ran (repository trusted)"
    } else {
        "not run: repository not trusted (`selfware trust` its selfware.toml to run hooks)"
    }
}

/// Write a commit message to a temp file for use with `git commit --file`.
///
/// Returns `Some(path)` on success, or `None` if writing fails (caller should
/// fall back to `-m`).
fn write_commit_message_file(message: &str) -> Option<PathBuf> {
    use std::io::Write as _;
    let temp_dir = std::env::temp_dir();
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for _ in 0..8 {
        let seq = COMMIT_MSG_COUNTER.fetch_add(1, Ordering::Relaxed);
        let msg_file = temp_dir.join(format!("selfware_commit_msg_{pid}_{nanos}_{seq}.txt"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        match opts.open(&msg_file) {
            Ok(mut file) => match file.write_all(message.as_bytes()) {
                Ok(()) => return Some(msg_file),
                Err(e) => {
                    let _ = std::fs::remove_file(&msg_file);
                    warn!(
                        "Failed to write commit message to temp file {}: {}. Falling back to -m.",
                        msg_file.display(),
                        e
                    );
                    return None;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                warn!(
                    "Failed to create commit message temp file {}: {}. Falling back to -m.",
                    msg_file.display(),
                    e
                );
                return None;
            }
        }
    }
    warn!("Exhausted attempts creating commit message temp file. Falling back to -m.");
    None
}

/// Validate that a repo/working-directory or file path is within the allowed paths
/// and does not target private discovery directories.
fn validate_git_path(path: &str, safety_config: Option<&SafetyConfig>) -> Result<()> {
    let safety = resolve_safety_config(safety_config);
    validate_tool_path_for_write(path, &safety)
}

/// Cap on captured `git push` output.
const MAX_PUSH_OUTPUT_BYTES: usize = 256 * 1024;
/// Cap on captured local git command output (256 KiB).
const MAX_LOCAL_GIT_OUTPUT_BYTES: usize = 256 * 1024;
/// Default timeout for local git commands (commit, add, checkout, rev-parse, tag, status, remote).
const LOCAL_GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn run_local_git_bounded(
    cmd: tokio::process::Command,
    context_msg: &str,
) -> Result<crate::tools::process_guard::BoundedCommandOutput> {
    crate::tools::process_guard::run_command_bounded(
        cmd,
        LOCAL_GIT_TIMEOUT,
        MAX_LOCAL_GIT_OUTPUT_BYTES,
    )
    .await
    .map_err(|e| anyhow::anyhow!("{context_msg}: {e}"))
}

fn redacted_stderr_trimmed(raw: &[u8]) -> String {
    crate::safety::redact::redact_secrets(String::from_utf8_lossy(raw).trim()).into_owned()
}

fn path_has_private_discovery(rel: &str) -> bool {
    let p = std::path::Path::new(rel);
    crate::safety::source_context::path_contains_private_discovery_state(p)
        || crate::safety::path_validator::path_has_forbidden_private_discovery_component(
            p, false, false,
        )
}

fn vet_name_only_diff_output(
    names_out: &crate::tools::process_guard::BoundedCommandOutput,
    fail_prefix: &str,
    private_refusal_prefix: &str,
) -> Result<std::collections::HashSet<String>> {
    if !names_out.status.success() {
        anyhow::bail!(
            "{fail_prefix}: {}",
            redacted_stderr_trimmed(&names_out.stderr)
        );
    }
    if names_out.stdout_truncated {
        anyhow::bail!("Safety error: git diff changed-file list exceeded vetting cap");
    }
    let mut vetted = std::collections::HashSet::new();
    for raw_entry in names_out.stdout.split(|&b| b == 0) {
        if raw_entry.is_empty() {
            continue;
        }
        let rel = String::from_utf8_lossy(raw_entry);
        if path_has_private_discovery(rel.as_ref()) {
            anyhow::bail!("{private_refusal_prefix} '{rel}'");
        }
        vetted.insert(rel.into_owned());
    }
    Ok(vetted)
}

fn unquote_git_c_token(input: &str) -> Option<(String, &str)> {
    let bytes = input.as_bytes();
    if bytes.first().copied() != Some(b'"') {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                return Some((String::from_utf8_lossy(&out).into_owned(), &input[i + 1..]));
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    return None;
                }
                let esc = bytes[i];
                if (b'0'..=b'7').contains(&esc) {
                    let mut val: u8 = esc - b'0';
                    let mut count = 1;
                    while count < 3 && i + 1 < bytes.len() && (b'0'..=b'7').contains(&bytes[i + 1])
                    {
                        i += 1;
                        count += 1;
                        val = val.wrapping_mul(8).wrapping_add(bytes[i] - b'0');
                    }
                    out.push(val);
                } else {
                    out.push(match esc {
                        b'a' => 0x07,
                        b'b' => 0x08,
                        b'f' => 0x0c,
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'v' => 0x0b,
                        b'\\' => b'\\',
                        b'"' => b'"',
                        other => other,
                    });
                }
            }
            ch => out.push(ch),
        }
        i += 1;
    }
    None
}

fn parse_rendered_diff_git_paths(rest: &str) -> Option<(String, String)> {
    let rest = rest.trim_end_matches('\r');
    if rest.starts_with('"') {
        let (first, rem) = unquote_git_c_token(rest)?;
        let rem = rem.strip_prefix(' ')?;
        let second = if rem.starts_with('"') {
            let (sec, tail) = unquote_git_c_token(rem)?;
            if !tail.is_empty() {
                return None;
            }
            sec
        } else {
            rem.to_string()
        };
        return Some((
            first.strip_prefix("a/").unwrap_or(&first).to_string(),
            second.strip_prefix("b/").unwrap_or(&second).to_string(),
        ));
    }
    if let Some((a_part, q_part)) = rest.split_once(" \"") {
        let quoted = format!("\"{q_part}");
        let (second, tail) = unquote_git_c_token(&quoted)?;
        if !tail.is_empty() {
            return None;
        }
        return Some((
            a_part.strip_prefix("a/").unwrap_or(a_part).to_string(),
            second.strip_prefix("b/").unwrap_or(&second).to_string(),
        ));
    }
    if let Some(after_a) = rest.strip_prefix("a/") {
        if after_a.len() >= 3 && (after_a.len() - 3).is_multiple_of(2) {
            let plen = (after_a.len() - 3) / 2;
            if &after_a[plen..3 + plen] == " b/" && after_a[..plen] == after_a[3 + plen..] {
                let p = after_a[..plen].to_string();
                return Some((p.clone(), p));
            }
        }
        let (a_path, b_path) = after_a.rsplit_once(" b/")?;
        return Some((a_path.to_string(), b_path.to_string()));
    }
    let (a_path, b_path) = rest.split_once(' ')?;
    Some((
        a_path.strip_prefix("a/").unwrap_or(a_path).to_string(),
        b_path.strip_prefix("b/").unwrap_or(b_path).to_string(),
    ))
}

fn vet_rendered_diff_against_name_list(
    diff: &str,
    vetted_paths: &std::collections::HashSet<String>,
) -> Result<()> {
    for line in diff.lines() {
        let Some(rest) = line.strip_prefix("diff --git ") else {
            continue;
        };
        let Some((a_path, b_path)) = parse_rendered_diff_git_paths(rest) else {
            anyhow::bail!("Safety error: git diff emitted unparseable file header");
        };
        for candidate in [&a_path, &b_path] {
            if path_has_private_discovery(candidate) {
                anyhow::bail!(
                    "Safety error: git diff would print private discovery path '{candidate}'"
                );
            }
            if !vetted_paths.contains(candidate) {
                anyhow::bail!(
                    "Safety error: git diff printed unvetted path '{candidate}' absent from --name-only probe"
                );
            }
        }
    }
    Ok(())
}

/// Refuse any existing working-tree regular file whose link count is not 1
/// (`nlink != 1` on Unix; reparse point or `nNumberOfLinks != 1` on Windows).
/// Deleted tracked files (`ErrorKind::NotFound`) and directories/symlinks
/// (submodules with `--submodule=short`, mode `120000` git symlinks) are allowed;
/// any other stat error or special file fails closed.
fn vet_working_tree_single_link(wt_path: &std::path::Path, display_label: &str) -> Result<()> {
    let meta = match std::fs::symlink_metadata(wt_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            anyhow::bail!(
                "Safety error: cannot inspect working-tree path '{display_label}': {err}"
            );
        }
    };
    let ft = meta.file_type();
    if ft.is_dir() || ft.is_symlink() {
        return Ok(());
    }
    if !ft.is_file() {
        anyhow::bail!("Safety error: refusing non-regular working-tree file '{display_label}'");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            anyhow::bail!(
                "Safety error: refusing working-tree file '{display_label}' with multiple hard links (nlink={})",
                meta.nlink()
            );
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(wt_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                anyhow::bail!(
                    "Safety error: cannot open working-tree file '{display_label}' for link check: {err}"
                );
            }
        };
        crate::safety::source_context::validate_broad_discovery_file_handle(&file).map_err(
            |err| {
                anyhow::anyhow!("Safety error: refusing working-tree file '{display_label}': {err}")
            },
        )?;
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        anyhow::bail!(
            "Safety error: cannot verify hard-link count for '{display_label}' on this platform"
        )
    }
}

fn resolve_git_worktree_root(config_dir: &std::path::Path, label: &str) -> Result<PathBuf> {
    let repo = Repository::discover(config_dir).map_err(|e| {
        anyhow::anyhow!("Safety error: cannot open git repository for '{label}': {e}")
    })?;
    crate::safety::git_exec::ensure_work_tree_is_checkout(
        &repo,
        config_dir,
        crate::safety::git_exec::GitScope::UserOperation,
    )?;
    repo.workdir()
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| {
            anyhow::anyhow!("Safety error: bare repository has no working tree for '{label}'")
        })
}

fn vet_rendered_diff_working_tree_links(diff: &str, worktree_root: &std::path::Path) -> Result<()> {
    for line in diff.lines() {
        let Some(rest) = line.strip_prefix("diff --git ") else {
            continue;
        };
        let Some((a_path, b_path)) = parse_rendered_diff_git_paths(rest) else {
            anyhow::bail!("Safety error: git diff emitted unparseable file header");
        };
        for candidate in [&a_path, &b_path] {
            if path_has_private_discovery(candidate) {
                anyhow::bail!(
                    "Safety error: git diff would print private discovery path '{candidate}'"
                );
            }
            vet_working_tree_single_link(&worktree_root.join(candidate), candidate)?;
        }
    }
    Ok(())
}

/// Vet tracked modifications/deletions (`git add -u` candidates) and/or
/// already-staged index entries so private discovery directories (`.git`,
/// `.selfware`, `.claude`, `.codex`, `.agents`, `.qwen`, `.superpowers`)
/// and multiply-linked working-tree files (`nlink != 1`) cannot be staged or
/// committed by `git_checkpoint` or `git_commit`.
async fn vet_commit_private_discovery_paths(
    config_dir: &std::path::Path,
    repo_path: Option<&str>,
    check_unstaged_tracked: bool,
    tool_name: &str,
) -> Result<()> {
    let scopes: &[bool] = if check_unstaged_tracked {
        &[false, true]
    } else {
        &[true]
    };
    let mut worktree_root: Option<PathBuf> = None;
    for &cached in scopes {
        let mut cmd = crate::safety::git_exec::git_command_async(
            config_dir,
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root();
        if let Some(rp) = repo_path {
            cmd.arg("-C").arg(rp);
        }
        cmd.arg("-c")
            .arg("diff.relative=false")
            .arg("-c")
            .arg("diff.submodule=short")
            .arg("diff")
            .arg("-z")
            .arg("--name-only")
            .arg("--submodule=short")
            .args(crate::safety::git_exec::NO_EXTERNAL_DIFF)
            .arg("--no-renames");
        if cached {
            cmd.arg("--cached");
        }
        let out =
            run_local_git_bounded(cmd, &format!("Failed to vet {tool_name} tracked paths")).await?;
        let vetted = vet_name_only_diff_output(
            &out,
            "git add -u failed",
            &format!("Safety error: {tool_name} refuses private discovery path"),
        )?;
        if !vetted.is_empty() {
            let root = match &worktree_root {
                Some(r) => r,
                None => {
                    let r = resolve_git_worktree_root(config_dir, repo_path.unwrap_or("."))?;
                    worktree_root = Some(r);
                    worktree_root.as_ref().unwrap()
                }
            };
            for rel in &vetted {
                vet_working_tree_single_link(&root.join(rel), rel)?;
            }
        }
    }
    Ok(())
}

/// Cap on captured `git diff` output (10 MiB, matching `shell_exec`) so a
/// single commit with a huge diff cannot OOM the agent.
const MAX_DIFF_OUTPUT_BYTES: usize = 10 * 1024 * 1024;
/// Upper bound on the follow-up remote check after a push timed out (also
/// never longer than the push's own timeout).
const PUSH_REMOTE_CHECK_MAX_SECS: u64 = 15;

/// What a push that timed out left on the remote, as checked afterwards with
/// `git ls-remote` against the local branch commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PushRemoteState {
    /// The remote branch points at the local commit: the push landed.
    Pushed,
    /// The remote branch is absent or at another commit when checked.
    NotPushed,
    /// The check itself failed or timed out: nothing is known.
    Unknown,
}

/// Result of [`check_remote_after_push`].
#[derive(Debug, Clone)]
pub(crate) struct PushRemoteCheck {
    pub state: PushRemoteState,
    pub local_commit: Option<String>,
    pub remote_commit: Option<String>,
    /// Why the state is `Unknown` (empty otherwise).
    pub detail: String,
}

/// What a kill after a push timeout reached, per platform.
#[cfg(unix)]
const PUSH_KILL_SCOPE: &str = "git and its remote helpers were killed";
#[cfg(not(unix))]
const PUSH_KILL_SCOPE: &str =
    "git was killed (on this platform its remote helpers may still be running)";

/// After a timed-out push, compare `refs/heads/<branch>` on `remote`
/// (`git ls-remote`) with the local branch commit, bounded by `check_timeout`
/// per command. Both commands run in their own process group.
pub(crate) async fn check_remote_after_push(
    remote: &str,
    branch: &str,
    check_timeout: std::time::Duration,
) -> PushRemoteCheck {
    use crate::tools::process_guard::{run_command_bounded, CommandRunError};
    let refname = format!("refs/heads/{branch}");
    let unknown = |local: Option<String>, detail: String| PushRemoteCheck {
        state: PushRemoteState::Unknown,
        local_commit: local,
        remote_commit: None,
        detail,
    };
    let describe = |what: &str, e: CommandRunError| match e {
        CommandRunError::Timeout(d) => format!("{what} timed out after {}s", d.as_secs()),
        other => format!("{what} failed: {other}"),
    };

    let mut local_cmd = crate::safety::git_exec::git_command_async(
        crate::tools::workspace_root::current().path(),
        crate::safety::git_exec::GitScope::UserOperation,
    );
    local_cmd.in_workspace_root();
    local_cmd
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{refname}^{{commit}}"));
    let local = match run_command_bounded(local_cmd, check_timeout, 4096).await {
        Ok(out) if out.status.success() => {
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (!sha.is_empty()).then_some(sha)
        }
        Ok(_) => None,
        Err(e) => return unknown(None, describe("git rev-parse", e)),
    };
    let Some(local) = local else {
        return unknown(None, format!("local {refname} could not be resolved"));
    };

    let mut ls_cmd = crate::safety::git_exec::git_command_async(
        crate::tools::workspace_root::current().path(),
        crate::safety::git_exec::GitScope::UserOperation,
    );
    ls_cmd.in_workspace_root();
    if let Ok(v) = std::env::var("SSH_AUTH_SOCK") {
        ls_cmd.env("SSH_AUTH_SOCK", v);
    }
    ls_cmd.args(["ls-remote", "--"]).arg(remote).arg(&refname);
    let out = match run_command_bounded(ls_cmd, check_timeout, 64 * 1024).await {
        Ok(out) => out,
        Err(e) => return unknown(Some(local), describe("git ls-remote", e)),
    };
    if !out.status.success() {
        return unknown(
            Some(local),
            format!(
                "git ls-remote failed: {}",
                redacted_stderr_trimmed(&out.stderr)
            ),
        );
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let remote_commit = stdout.lines().find_map(|line| {
        let (sha, name) = line.split_once('\t')?;
        (name.trim() == refname).then(|| sha.trim().to_string())
    });
    let state = if remote_commit.as_deref() == Some(local.as_str()) {
        PushRemoteState::Pushed
    } else {
        PushRemoteState::NotPushed
    };
    PushRemoteCheck {
        state,
        local_commit: Some(local),
        remote_commit,
        detail: String::new(),
    }
}

/// The tool result for a push that hit its timeout. Never claims the push
/// did not happen: it reports what the remote check saw, or that nothing is
/// known.
pub(crate) fn push_timeout_result(
    remote: &str,
    branch: &str,
    timeout_secs: u64,
    check: &PushRemoteCheck,
) -> Value {
    let head = format!("git push timed out after {timeout_secs}s; {PUSH_KILL_SCOPE}.");
    let recheck = format!("git ls-remote {remote} refs/heads/{branch}");
    let local = check.local_commit.as_deref().unwrap_or("?");
    let message = match check.state {
        PushRemoteState::Pushed => format!(
            "{head} The push landed anyway: `{recheck}` shows the remote branch at {local}, \
             the local commit."
        ),
        PushRemoteState::NotPushed => format!(
            "{head} When checked, `{recheck}` showed the remote branch {} instead of the \
             local commit {local}, so the push had not landed. A server that had already \
             received the data could still apply it: re-run `{recheck}` before retrying.",
            match check.remote_commit.as_deref() {
                Some(sha) => format!("at {sha}"),
                None => "absent".to_string(),
            }
        ),
        PushRemoteState::Unknown => format!(
            "{head} The remote may already have received the push; the follow-up check \
             could not tell ({}). Check `{recheck}` before retrying.",
            check.detail
        ),
    };
    let total_bytes = message.len() as u64;
    serde_json::json!({
        "success": check.state == PushRemoteState::Pushed,
        "timed_out": true,
        "remote_state": check.state,
        "verified_by": if check.state == PushRemoteState::Unknown { Value::Null } else { Value::from("git ls-remote") },
        "local_commit": check.local_commit,
        "remote_commit": check.remote_commit,
        "remote": remote,
        "branch": branch,
        "force": false,
        "output": message,
        "truncated": false,
        "total_bytes": total_bytes,
        "omitted_bytes": 0_u64,
    })
}

#[derive(Default)]
pub struct GitStatus {
    pub safety_config: Option<SafetyConfig>,
}

#[derive(Default)]
pub struct GitDiff {
    pub safety_config: Option<SafetyConfig>,
    #[cfg(test)]
    pub(crate) git_program_override: Option<PathBuf>,
}

#[derive(Default)]
pub struct GitCommit {
    pub safety_config: Option<SafetyConfig>,
}

#[derive(Default)]
pub struct GitPush {
    pub safety_config: Option<SafetyConfig>,
}

#[derive(Default)]
pub struct GitCheckpoint {
    pub safety_config: Option<SafetyConfig>,
}

impl GitStatus {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl GitDiff {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
            #[cfg(test)]
            git_program_override: None,
        }
    }
    fn build_git_command(&self, dir: &std::path::Path) -> tokio::process::Command {
        #[cfg(test)]
        if let Some(ref prog) = self.git_program_override {
            use crate::safety::git_exec::SanitizedGitExt;
            let mut cmd = tokio::process::Command::new(prog);
            cmd.sanitized_git(dir, crate::safety::git_exec::GitScope::UserOperation);
            return cmd;
        }
        crate::safety::git_exec::git_command_async(
            dir,
            crate::safety::git_exec::GitScope::UserOperation,
        )
    }
}

impl GitCommit {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl GitPush {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

impl GitCheckpoint {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

#[async_trait]
impl Tool for GitCheckpoint {
    fn name(&self) -> &str {
        "git_checkpoint"
    }

    fn description(&self) -> &str {
        "Create a git checkpoint (commit) before dangerous operations. Returns commit hash for rollback. \
         Use this before any batch of changes that might break the build."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "Checkpoint description"},
                "tag": {"type": "string", "description": "Optional tag for easy rollback (e.g., 'before-refactor')"},
                "auto_branch": {"type": "boolean", "default": true, "description": "Create auto-incrementing agent branch if on main"}
            },
            "required": ["message"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let msg = args
            .get("message")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing required parameter: message"))?;
        let tag = args.get("tag").and_then(|v| v.as_str());
        let auto_branch = args
            .get("auto_branch")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        if let Some(tag_name) = tag {
            validate_tag_name(tag_name)?;
        }

        // Validate cwd is within allowed paths
        validate_git_path(".", self.safety_config.as_ref())?;

        // Refuse tracked/staged modifications inside private discovery directories
        // before creating an agent branch or running `git add -u`.
        let ws_root_path = crate::tools::workspace_root::current().path();
        vet_commit_private_discovery_paths(&ws_root_path, None, true, "git_checkpoint").await?;

        // Check current branch
        let mut cmd = crate::safety::git_exec::git_command_async(
            &ws_root_path,
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root()
            .args(["rev-parse", "--abbrev-ref", "HEAD"]);
        let branch_output = run_local_git_bounded(cmd, "Failed to get current branch").await?;
        let current_branch = String::from_utf8_lossy(&branch_output.stdout)
            .trim()
            .to_string();

        // Auto-create agent working branch if on main/master
        let target_branch =
            if auto_branch && (current_branch == "main" || current_branch == "master") {
                let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
                let agent_branch = format!("agent-{}", timestamp);

                let mut cmd = crate::safety::git_exec::git_command_async(
                    &ws_root_path,
                    crate::safety::git_exec::GitScope::UserOperation,
                );
                cmd.in_workspace_root()
                    .args(["checkout", "-b", &agent_branch]);
                let checkout_output =
                    run_local_git_bounded(cmd, "Failed to create agent branch").await?;
                if !checkout_output.status.success() {
                    anyhow::bail!(
                        "git checkout -b '{}' failed: {}",
                        agent_branch,
                        redacted_stderr_trimmed(&checkout_output.stderr)
                    );
                }

                info!("Created agent branch: {}", agent_branch);
                agent_branch
            } else {
                current_branch
            };

        // Stage tracked modifications/deletions only (`-u`), matching GitCommit:
        // `git add -A` would sweep in untracked `.env` files, build artifacts,
        // or spilled secrets into the checkpoint commit.
        let mut cmd = crate::safety::git_exec::git_command_async(
            &ws_root_path,
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root().args(["add", "-u"]);
        let add_output = run_local_git_bounded(cmd, "Failed to stage changes").await?;
        if !add_output.status.success() {
            anyhow::bail!(
                "git add -u failed: {}",
                redacted_stderr_trimmed(&add_output.stderr)
            );
        }

        // Commit with checkpoint marker
        let full_msg = format!("[AGENT CHECKPOINT] {}", msg);
        let msg_file = write_commit_message_file(&full_msg);
        let mut cmd = crate::safety::git_exec::git_command_async(
            crate::tools::workspace_root::current().path(),
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root();
        if let Some(ref path) = msg_file {
            cmd.arg("commit")
                .arg("--file")
                .arg(path)
                .arg("--allow-empty");
        } else {
            cmd.args(["commit", "-m", &full_msg, "--allow-empty"]);
        }
        let commit_result = run_local_git_bounded(cmd, "Failed to create checkpoint commit").await;
        if let Some(path) = msg_file {
            let _ = std::fs::remove_file(path);
        }
        let commit_output = commit_result?;

        // Get hash
        let mut cmd = crate::safety::git_exec::git_command_async(
            crate::tools::workspace_root::current().path(),
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root().args(["rev-parse", "HEAD"]);
        let hash_output = run_local_git_bounded(cmd, "Failed to read HEAD hash").await?;
        let hash = String::from_utf8_lossy(&hash_output.stdout)
            .trim()
            .to_string();

        // Create or move tag only when the checkpoint commit succeeded.
        if commit_output.status.success() {
            if let Some(tag_name) = tag {
                let mut cmd = crate::safety::git_exec::git_command_async(
                    crate::tools::workspace_root::current().path(),
                    crate::safety::git_exec::GitScope::UserOperation,
                );
                cmd.in_workspace_root().args(["tag", "-f", tag_name, &hash]);
                let tag_output =
                    run_local_git_bounded(cmd, "Failed to create checkpoint tag").await?;
                if !tag_output.status.success() {
                    anyhow::bail!(
                        "git tag '{}' failed: {}",
                        tag_name,
                        redacted_stderr_trimmed(&tag_output.stderr)
                    );
                }
            }
        }

        // Get status summary
        let mut cmd = crate::safety::git_exec::git_command_async(
            crate::tools::workspace_root::current().path(),
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root().args(["status", "--short"]);
        let status_output = run_local_git_bounded(cmd, "Failed to read git status").await?;
        let status = String::from_utf8_lossy(&status_output.stdout);

        Ok(serde_json::json!({
            "repository_hooks": repository_hooks_note(&crate::tools::workspace_root::current().path()),
            "hash": hash,
            "branch": target_branch,
            "message": full_msg,
            "success": commit_output.status.success(),
            "files_changed": !status.is_empty(),
            "tag": tag.filter(|_| commit_output.status.success())
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::git()
    }
}

#[async_trait]
impl Tool for GitStatus {
    fn name(&self) -> &str {
        "git_status"
    }

    fn description(&self) -> &str {
        "Get current git status including branch, staged/unstaged changes."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "repo_path": {"type": "string", "description": "Repository path (default: current)"}
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let args = super::workspace_root::anchor_json(args, &["repo_path"]);
        let repo_path = args
            .get("repo_path")
            .and_then(|v| v.as_str())
            .unwrap_or(".");

        validate_git_path(repo_path, self.safety_config.as_ref())?;

        let repo = Repository::open(repo_path)?;
        crate::safety::git_exec::ensure_work_tree_is_checkout(
            &repo,
            repo_path.as_ref(),
            crate::safety::git_exec::GitScope::UserOperation,
        )?;
        let head = repo.head()?;
        let branch = head.shorthand().unwrap_or("HEAD");

        let mut status_opts = StatusOptions::new();
        let statuses = repo.statuses(Some(&mut status_opts))?;

        let mut staged = vec![];
        let mut unstaged = vec![];
        let mut untracked = vec![];

        for status in statuses.iter() {
            let path = status.path().unwrap_or("??");
            let status_bits = status.status();

            if status_bits.is_index_new()
                || status_bits.is_index_modified()
                || status_bits.is_index_deleted()
            {
                staged.push(path.to_string());
            }
            if status_bits.is_wt_modified() || status_bits.is_wt_deleted() {
                unstaged.push(path.to_string());
            }
            if status_bits.is_wt_new() {
                untracked.push(path.to_string());
            }
        }

        Ok(serde_json::json!({
            "branch": branch,
            "staged": staged,
            "unstaged": unstaged,
            "untracked": untracked
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

#[async_trait]
impl Tool for GitDiff {
    fn name(&self) -> &str {
        "git_diff"
    }

    fn description(&self) -> &str {
        "Show diff of changes. Can diff working tree, staged, or between commits."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Specific file or directory"},
                "staged": {"type": "boolean", "description": "Diff staged changes", "default": false},
                "base": {"type": "string", "description": "Compare against specific commit"}
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let args = super::workspace_root::anchor_json(args, &["path"]);
        let repo_path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let staged = args
            .get("staged")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let base = args.get("base").and_then(|v| v.as_str());

        validate_git_path(repo_path, self.safety_config.as_ref())?;

        // `base` is passed as a single argv entry; reject leading dashes so it
        // can't smuggle in a flag (e.g. `--output=/path`).
        if let Some(base) = base {
            if base.starts_with('-') {
                anyhow::bail!("Invalid base for git diff: {}", base);
            }
        }

        let cfg_dir = git_config_dir(repo_path);
        let mut cmd = self.build_git_command(&cfg_dir);
        cmd.in_workspace_root();

        let mut vetted_dir_paths: Option<std::collections::HashSet<String>> = None;
        let mut vetted_worktree_root: Option<PathBuf> = None;
        let mut single_file_wt_path: Option<PathBuf> = None;
        let path_obj = std::path::Path::new(repo_path);
        if path_obj.is_dir() {
            // A directory limits nothing: git prints every tracked path it
            // selects, which `validate_git_path` never saw. Refuse a denied
            // one before it is printed, as the headless shell guard refuses
            // `git diff` (`crate::safety::recursive_read`).
            use crate::safety::recursive_read::{git_prints_denied_path_checked, GitPaths};
            let scope = match base {
                Some(base) if base != "HEAD" => GitPaths::History,
                _ => GitPaths::Index,
            };
            let safety = resolve_safety_config(self.safety_config.as_ref());
            #[cfg(test)]
            let git_prog = self.git_program_override.as_deref();
            #[cfg(not(test))]
            let git_prog: Option<&std::path::Path> = None;
            match git_prints_denied_path_checked(
                &git_config_dir(repo_path),
                repo_path,
                scope,
                &safety.denied_paths,
                git_prog,
            ) {
                Ok(Some(why)) | Err(why) => anyhow::bail!("Safety error: {why}"),
                Ok(None) => {}
            }
            // Also vet the actual changed paths this `git diff` invocation will
            // print so tracked files under private discovery directories
            // (`.claude`, `.codex`, `.agents`, `.qwen`, `.superpowers`,
            // `.selfware`, `.git`) cannot leak via directory `git_diff`,
            // without breaking clean diffs when another branch/stash in
            // `.git/refs` once tracked a private directory.
            // Run under the exact same `GitScope::UserOperation`, config dir,
            // `-C repo_path`, `-c diff.submodule=short`, `--submodule=short`,
            // `--no-ext-diff`, `--no-textconv`, `--no-renames`, `staged`, and
            // `base` as `cmd`, and fail closed on non-zero exit or truncated output.
            let mut names_cmd = self.build_git_command(&cfg_dir);
            names_cmd.in_workspace_root();
            names_cmd
                .arg("-C")
                .arg(repo_path)
                .arg("-c")
                .arg("diff.relative=false")
                .arg("-c")
                .arg("diff.submodule=short")
                .arg("diff")
                .arg("-z")
                .arg("--name-only")
                .arg("--submodule=short")
                .args(crate::safety::git_exec::NO_EXTERNAL_DIFF)
                .arg("--no-renames");
            if staged {
                names_cmd.arg("--cached");
            }
            if let Some(base) = base {
                names_cmd.arg(base);
            }
            let names_out =
                run_local_git_bounded(names_cmd, "Failed to vet git diff paths").await?;
            let vetted = vet_name_only_diff_output(
                &names_out,
                "git diff failed",
                "Safety error: git diff would print private discovery path",
            )?;
            let wt_root = resolve_git_worktree_root(&cfg_dir, repo_path)?;
            for rel in &vetted {
                vet_working_tree_single_link(&wt_root.join(rel), rel)?;
            }
            vetted_worktree_root = Some(wt_root);
            vetted_dir_paths = Some(vetted);

            cmd.arg("-C")
                .arg(repo_path)
                .arg("-c")
                .arg("diff.relative=false")
                .arg("-c")
                .arg("diff.submodule=short")
                .arg("-c")
                .arg("diff.noprefix=false")
                .arg("-c")
                .arg("diff.mnemonicPrefix=false")
                .arg("diff")
                .arg("--src-prefix=a/")
                .arg("--dst-prefix=b/")
                .arg("--submodule=short")
                .args(crate::safety::git_exec::NO_EXTERNAL_DIFF)
                .arg("--no-renames");
            if staged {
                cmd.arg("--cached");
            }
            if let Some(base) = base {
                cmd.arg(base);
            }
        } else {
            let resolved_single = crate::tools::workspace_root::current().resolve(path_obj);
            vet_working_tree_single_link(&resolved_single, repo_path)?;
            single_file_wt_path = Some(resolved_single);
            let (work_dir, file_spec) = if let Some(parent) = path_obj
                .parent()
                .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
            {
                (parent, path_obj.file_name().unwrap_or(path_obj.as_os_str()))
            } else {
                (std::path::Path::new("."), path_obj.as_os_str())
            };
            // `path` is one file, not a pattern: `sec*` would otherwise
            // select what `validate_git_path` never saw.
            cmd.arg("--literal-pathspecs")
                .arg("-C")
                .arg(work_dir)
                .arg("-c")
                .arg("diff.relative=false")
                .arg("-c")
                .arg("diff.submodule=short")
                .arg("-c")
                .arg("diff.noprefix=false")
                .arg("-c")
                .arg("diff.mnemonicPrefix=false")
                .arg("diff")
                .arg("--src-prefix=a/")
                .arg("--dst-prefix=b/")
                .arg("--submodule=short")
                .args(crate::safety::git_exec::NO_EXTERNAL_DIFF);
            if staged {
                cmd.arg("--cached");
            }
            if let Some(base) = base {
                cmd.arg(base);
            }
            cmd.arg("--").arg(file_spec);
        }

        let output = crate::tools::process_guard::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(60),
            MAX_DIFF_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| anyhow::anyhow!("Failed to execute git diff: {e}"))?;
        // A non-zero exit (bad revision, not a repo, ...) used to be reported
        // as `has_changes: false` with the error text silently dropped.
        if !output.status.success() {
            anyhow::bail!(
                "git diff failed: {}",
                redacted_stderr_trimmed(&output.stderr)
            );
        }
        let truncated = output.stdout_truncated;
        let diff = String::from_utf8_lossy(&output.stdout);
        if let Some(ref vetted) = vetted_dir_paths {
            vet_rendered_diff_against_name_list(&diff, vetted)?;
            if let Some(ref wt_root) = vetted_worktree_root {
                for rel in vetted {
                    vet_working_tree_single_link(&wt_root.join(rel), rel)?;
                }
            }
        }
        if let Some(ref single_wt) = single_file_wt_path {
            vet_working_tree_single_link(single_wt, repo_path)?;
        }
        let wt_root = match vetted_worktree_root {
            Some(r) => r,
            None => resolve_git_worktree_root(&cfg_dir, repo_path)?,
        };
        vet_rendered_diff_working_tree_links(&diff, &wt_root)?;

        Ok(serde_json::json!({
            "diff": diff.to_string(),
            "has_changes": !diff.is_empty(),
            "truncated": truncated,
            "total_bytes": output.stdout_total_bytes,
            "omitted_bytes": output.stdout_omitted_bytes()
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

#[async_trait]
impl Tool for GitCommit {
    fn name(&self) -> &str {
        "git_commit"
    }

    fn description(&self) -> &str {
        "Stage files and create a commit. Use conventional commit format."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "description": "Files to stage. Empty stages tracked modifications only (git add -u); list new/untracked files explicitly to include them."},
                "message": {"type": "string", "description": "Commit message"},
                "commit_type": {"type": "string", "enum": ["feat", "fix", "refactor", "docs", "test", "chore"]}
            },
            "required": ["message"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let repo_path = ".";
        let message = args
            .get("message")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing required parameter: message"))?;
        let files = args
            .get("files")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        validate_git_path(repo_path, self.safety_config.as_ref())?;

        // Validate individual file paths
        for file in &files {
            if let Some(f) = file.as_str() {
                validate_git_path(f, self.safety_config.as_ref())?;
            }
        }

        // Stage files
        let cfg_dir = git_config_dir(repo_path);
        if files.is_empty() {
            // Empty list stages tracked modifications/deletions only (`-u`), NOT
            // new untracked files. `git add -A` would sweep in whatever happens
            // to be untracked in the tree — a stray .env, a build artifact, a
            // spilled secret — and (with push allowed by default) publish it.
            // To commit a NEW file, pass it explicitly in `files`.
            // Vet tracked and pre-staged paths first so tracked files under
            // private discovery directories cannot be staged or committed.
            vet_commit_private_discovery_paths(&cfg_dir, Some(repo_path), true, "git_commit")
                .await?;
            let mut cmd = crate::safety::git_exec::git_command_async(
                &cfg_dir,
                crate::safety::git_exec::GitScope::UserOperation,
            );
            cmd.in_workspace_root()
                .arg("-C")
                .arg(repo_path)
                .arg("add")
                .arg("-u");
            let add_output = run_local_git_bounded(cmd, "Failed to stage changes").await?;
            // A failed add must not silently become a partial commit below.
            if !add_output.status.success() {
                anyhow::bail!(
                    "git add -u failed: {}",
                    redacted_stderr_trimmed(&add_output.stderr)
                );
            }
        } else {
            for file in files {
                if let Some(f) = file.as_str() {
                    if f.contains("..") || f.starts_with('/') {
                        anyhow::bail!("Invalid file path for git commit: {}", f);
                    }
                    let resolved_wt =
                        crate::tools::workspace_root::current().resolve(std::path::Path::new(f));
                    vet_working_tree_single_link(&resolved_wt, f)?;
                    let mut cmd = crate::safety::git_exec::git_command_async(
                        &cfg_dir,
                        crate::safety::git_exec::GitScope::UserOperation,
                    );
                    cmd.in_workspace_root()
                        .arg("-C")
                        .arg(repo_path)
                        .arg("add")
                        .arg("--")
                        .arg(f);
                    let add_output =
                        run_local_git_bounded(cmd, &format!("Failed to stage '{f}'")).await?;
                    // A typo'd/unmatched path makes `git add` exit non-zero;
                    // ignoring it would produce a partial commit reported as
                    // success. Surface the real error instead.
                    if !add_output.status.success() {
                        anyhow::bail!(
                            "git add failed for '{}': {}",
                            f,
                            redacted_stderr_trimmed(&add_output.stderr)
                        );
                    }
                }
            }
            // Also ensure no pre-staged private discovery path is swept into the commit.
            vet_commit_private_discovery_paths(&cfg_dir, Some(repo_path), false, "git_commit")
                .await?;
        }

        // Commit — write message to temp file for defense-in-depth against
        // shell metacharacters, falling back to -m if the write fails.
        let msg_file = write_commit_message_file(message);
        let mut cmd = crate::safety::git_exec::git_command_async(
            &cfg_dir,
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root();
        if let Some(ref path) = msg_file {
            cmd.arg("-C")
                .arg(repo_path)
                .arg("commit")
                .arg("--file")
                .arg(path);
        } else {
            cmd.arg("-C")
                .arg(repo_path)
                .arg("commit")
                .arg("-m")
                .arg(message);
        }
        let commit_res = run_local_git_bounded(cmd, "Failed to execute git commit").await;
        if let Some(path) = msg_file {
            let _ = std::fs::remove_file(path);
        }
        let output = commit_res?;

        let success = output.status.success();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = crate::safety::redact::redact_secrets(&raw_stderr);
        // On failure git explains itself on stderr (hooks, identity, empty
        // staging area) — surface it instead of reporting a bare failure.
        let (combined, truncated, total_bytes, omitted_bytes) = if success {
            (
                stdout.to_string(),
                output.stdout_truncated,
                output.stdout_total_bytes,
                output.stdout_omitted_bytes(),
            )
        } else {
            (
                format!("{}{}", stdout, stderr),
                output.any_stream_truncated(),
                output
                    .stdout_total_bytes
                    .saturating_add(output.stderr_total_bytes),
                output
                    .stdout_omitted_bytes()
                    .saturating_add(output.stderr_omitted_bytes()),
            )
        };

        Ok(serde_json::json!({
            "success": success,
            "output": combined,
            "truncated": truncated,
            "total_bytes": total_bytes,
            "omitted_bytes": omitted_bytes,
            "repository_hooks": repository_hooks_note(&git_config_dir(repo_path)),
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::git()
    }
}

#[async_trait]
impl Tool for GitPush {
    fn name(&self) -> &str {
        "git_push"
    }

    fn description(&self) -> &str {
        "Push commits to a remote repository. Force push is blocked by the safety checker."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "remote": {
                    "type": "string",
                    "description": "Remote name (default: origin)",
                    "default": "origin"
                },
                "branch": {
                    "type": "string",
                    "description": "Branch to push (default: current branch)"
                },
                "force": {
                    "type": "boolean",
                    "description": "Force push (blocked by safety checker)",
                    "default": false
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds for the network push (default: 120)"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let remote = args
            .get("remote")
            .and_then(|v| v.as_str())
            .unwrap_or("origin");
        let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

        if force {
            anyhow::bail!("Force push is blocked by the safety checker.");
        }

        // Refuse refspec/flag/URL-shaped operands before anything is spawned.
        validate_push_remote_syntax(remote)?;
        let explicit_branch = args
            .get("branch")
            .and_then(|v| v.as_str())
            .map(normalize_push_branch)
            .transpose()?;

        // Validate cwd is within allowed paths
        validate_git_path(".", self.safety_config.as_ref())?;

        // Determine branch
        let branch = if let Some(b) = explicit_branch {
            b
        } else {
            let mut cmd = crate::safety::git_exec::git_command_async(
                crate::tools::workspace_root::current().path(),
                crate::safety::git_exec::GitScope::UserOperation,
            );
            cmd.in_workspace_root()
                .args(["rev-parse", "--abbrev-ref", "HEAD"]);
            let output = run_local_git_bounded(cmd, "Failed to get current branch").await?;
            if !output.status.success() {
                anyhow::bail!(
                    "Failed to detect current branch: {}",
                    redacted_stderr_trimmed(&output.stderr)
                );
            }
            let current = String::from_utf8_lossy(&output.stdout).trim().to_string();
            // A detached HEAD reports "HEAD"; that is not a branch to push.
            normalize_push_branch(&current)
                .with_context(|| format!("current checkout {current:?} is not a pushable branch"))?
        };

        let safety_config = resolve_safety_config(self.safety_config.as_ref());
        if safety_config
            .protected_branches
            .iter()
            .any(|b| b == &branch)
        {
            anyhow::bail!(
                "Push to protected branch '{}' is blocked by the safety checker \
                 (protected_branches: {:?}).",
                branch,
                safety_config.protected_branches
            );
        }

        // Only push to a remote the user configured: git treats an unknown
        // bare name as a local path.
        let mut remotes_cmd = crate::safety::git_exec::git_command_async(
            crate::tools::workspace_root::current().path(),
            crate::safety::git_exec::GitScope::UserOperation,
        );
        remotes_cmd.in_workspace_root().arg("remote");
        let remotes_out = run_local_git_bounded(remotes_cmd, "Failed to list git remotes").await?;
        if !remotes_out.status.success() {
            anyhow::bail!(
                "Failed to list git remotes: {}",
                redacted_stderr_trimmed(&remotes_out.stderr)
            );
        }
        let configured: Vec<String> = String::from_utf8_lossy(&remotes_out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        ensure_configured_remote(remote, &configured)?;

        if crate::boot::offline_fallback::is_process_offline_mode() {
            let ws_path = crate::tools::workspace_root::current().path();
            let mut url_cmd = crate::safety::git_exec::git_command_async(
                &ws_path,
                crate::safety::git_exec::GitScope::UserOperation,
            );
            url_cmd
                .in_workspace_root()
                .args(["remote", "get-url", "--push", "--all", "--", remote]);
            let mut url_out =
                run_local_git_bounded(url_cmd, "Failed to inspect git remote push URL").await?;
            if !url_out.status.success() {
                let mut fallback_cmd = crate::safety::git_exec::git_command_async(
                    &ws_path,
                    crate::safety::git_exec::GitScope::UserOperation,
                );
                fallback_cmd
                    .in_workspace_root()
                    .args(["remote", "get-url", "--", remote]);
                url_out =
                    run_local_git_bounded(fallback_cmd, "Failed to inspect git remote URL").await?;
            }
            let push_urls: Vec<String> = if url_out.status.success() {
                String::from_utf8_lossy(&url_out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            } else {
                Vec::new()
            };
            if push_urls.is_empty() {
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    "git_push",
                    remote,
                    "unable to verify a local or loopback push URL for git remote while `--offline` mode is active",
                ));
            }
            for push_url in &push_urls {
                if !crate::tools::is_offline_local_or_loopback_git_remote(push_url) {
                    return Err(
                        crate::boot::offline_fallback::offline_egress_blocked_error(
                            "git_push",
                            crate::config::redact_endpoint(push_url),
                            "only local filesystem paths, `file://`, or loopback HTTP(S) git remotes are permitted in `--offline` mode",
                        ),
                    );
                }
            }
        }

        let mut cmd = crate::safety::git_exec::git_command_async(
            crate::tools::workspace_root::current().path(),
            crate::safety::git_exec::GitScope::UserOperation,
        );
        cmd.in_workspace_root();
        // Push goes over the network and may need the user's SSH agent;
        // re-add it explicitly after the env clear (except in strict `--offline` mode).
        if !crate::boot::offline_fallback::is_process_offline_mode() {
            if let Ok(v) = std::env::var("SSH_AUTH_SOCK") {
                cmd.env("SSH_AUTH_SOCK", v);
            }
        }
        // Explicit refspec: the destination is exactly the validated branch
        // the protected-branch check above compared against.
        cmd.arg("push")
            .arg("--")
            .arg(remote)
            .arg(format!("refs/heads/{branch}:refs/heads/{branch}"));
        // Own process group + guard (`run_command_bounded`): a timeout, a
        // cancel, or a dropped future kills git AND its remote helpers
        // (`git-remote-https`, `ssh`). `kill_on_drop` alone signalled only
        // `git`, and the orphaned helper kept pushing after we had reported
        // the timeout.
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(120)
            .max(1);
        let output = match crate::tools::process_guard::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(timeout_secs),
            MAX_PUSH_OUTPUT_BYTES,
        )
        .await
        {
            Ok(output) => output,
            Err(crate::tools::process_guard::CommandRunError::Timeout(_)) => {
                // The helpers are dead, but the remote may already have the
                // update: check instead of claiming it did not happen.
                let check_timeout =
                    std::time::Duration::from_secs(timeout_secs.min(PUSH_REMOTE_CHECK_MAX_SECS));
                let check = check_remote_after_push(remote, &branch, check_timeout).await;
                return Ok(push_timeout_result(remote, &branch, timeout_secs, &check));
            }
            Err(e) => anyhow::bail!("Failed to execute git push: {e}"),
        };
        // git's own exit status decides whether the push happened; a helper
        // that lingered past git's exit (and was killed) does not undo it.
        let success = output.status.success();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = crate::safety::redact::redact_secrets(&raw_stderr);

        let truncated = output.any_stream_truncated();
        let total_bytes = output
            .stdout_total_bytes
            .saturating_add(output.stderr_total_bytes);
        let omitted_bytes = output
            .stdout_omitted_bytes()
            .saturating_add(output.stderr_omitted_bytes());

        Ok(serde_json::json!({
            "success": success,
            "remote": remote,
            "branch": branch,
            "force": force,
            "lingering_helpers_killed": output.killed_descendants,
            "output": format!("{}{}", stdout, stderr),
            "truncated": truncated,
            "total_bytes": total_bytes,
            "omitted_bytes": omitted_bytes
        }))
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        // Git push is high risk due to potential for remote changes
        crate::safety::ToolMetadata::custom(
            false,
            false,
            crate::safety::RiskLevel::High,
            true,
            false,
        )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/git/git_test.rs"]
mod tests;
