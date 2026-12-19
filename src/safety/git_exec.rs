//! One way to spawn git: repository configuration never runs a program.
//!
//! A repository's own `.git/config` (and the files it `include`s) can make
//! almost any git command execute a program of the repository's choosing:
//! `core.fsmonitor` runs on `status`/`diff`/`ls-files`, `diff.external` and
//! `diff.<driver>.textconv` on `diff`/`log -p`/`show`, `filter.<x>.clean` on
//! `status`/`diff`/`stash`, `filter.<x>.smudge` and every hook in
//! `.git/hooks` / `core.hooksPath` on `checkout`/`worktree add`/`commit`,
//! plus `core.sshCommand`, `credential.helper`, `gpg.program`,
//! `core.editor`, `core.pager`, `remote.<x>.uploadpack`, … A reviewed
//! repository's `core.fsmonitor=./hook.sh` ran during an inventory `git
//! ls-files` (0.9.5 review, G1; confirmed with git 2.50.1 under `env -i`).
//!
//! [`git_command`] / [`git_command_async`] build a `git` command whose
//! repo-controlled execution is neutralised with command-line config, which
//! outranks every config file:
//!
//! - always: `--no-pager`, `core.fsmonitor=false`, `core.hooksPath` pointed
//!   at nothing (the null device), `diff.submodule=short`,
//!   `protocol.ext.allow=never`, `safe.bareRepository=explicit`, and
//!   `GIT_TERMINAL_PROMPT=0`;
//! - every exec-capable key found in the repository's `local`/`worktree`
//!   scope (includes and gitlinked submodules followed) is overridden with an
//!   inert value ([`neutral_value`]) via `GIT_CONFIG_KEY_<n>` /
//!   `GIT_CONFIG_VALUE_<n>` — driver names are only known from the config
//!   itself, so they are enumerated with `git config --list --show-scope`
//!   (which runs no program);
//! - when an untrusted repository defines `url.<base>.insteadOf` or
//!   `url.<base>.pushInsteadOf` rewrites (which upstream Git evaluates
//!   **additively** across config scopes by longest matching prefix rather than
//!   replacing with `-c`), or when repository config probing fails, every
//!   network/remote transport protocol (`protocol.allow=never` plus
//!   `protocol.{http,https,ssh,git,file,ftp,ftps,ext}.allow=never`) is locked
//!   down fail-closed and [`validate_git_operation`] explicitly refuses
//!   network git operations (`fetch`, `pull`, `push`, `clone`, `ls-remote`,
//!   `submodule`, `archive --remote`), while local read-only and worktree
//!   commands (`status`, `diff`, `log`, `ls-files`, `commit`, `checkout`)
//!   continue to work cleanly;
//! - [`GitScope::Internal`], [`GitScope::CommitGate`], untrusted
//!   [`GitScope::UserOperation`] calls via [`SanitizedGitExt`],
//!   [`quarantine_git_env`], and config-probe failure fallbacks also set
//!   `GIT_CONFIG_NOSYSTEM=1`, and [`hardening_args`] clears `http.proxy`,
//!   `https.proxy`, `core.gitProxy`, and `credential.helper` whenever the
//!   repository is not a trusted [`GitScope::UserOperation`].
//!
//! [`GitScope::UserOperation`] is for git operations the user or model asked
//! for through a tool (`git_commit` running the user's hooks, `checkout`
//! running an LFS smudge filter, `push` using the system credential
//! helper): the repository keeps its hooks, filters, URL rewrites, proxies,
//! system config, and credential helpers ONLY when it is trusted
//! ([`repo_is_trusted`] — `selfware trust` on the repo's `selfware.toml`);
//! otherwise it is isolated and neutralised like an internal call.
//!
//! [`GitScope::CommitGate`] is the evolution daemon's promotion commit in
//! the repository the operator pointed `selfware evolve` at: its commit
//! hooks run (the pre-commit gate is part of the promotion contract), all
//! other repository-configured programs are neutralised.
//!
//! Operator-global non-credential/non-proxy settings (`user.name`,
//! `user.email`, global `filter.lfs.*`, etc.) stay intact in clean untrusted
//! repositories unless the repository itself redefines those keys.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Whose git operation this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitScope {
    /// selfware's own calls (inventory, verification snapshots, diffs,
    /// worktree bookkeeping): repository execution is always neutralised.
    Internal,
    /// A git operation requested through a tool: repository hooks, filters
    /// and helpers run only in a trusted repository.
    UserOperation,
    /// The evolution daemon's promotion commit in the repository the
    /// operator pointed `selfware evolve` at: the repository's commit hooks
    /// run (its pre-commit gate is part of the promotion contract), every
    /// other repository-configured program is neutralised.
    CommitGate,
}

#[cfg(windows)]
const NULL_DEVICE: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

/// Settings applied to every hardened call, whatever the repository says.
fn always_on() -> Vec<(String, String)> {
    vec![
        ("core.fsmonitor".to_string(), "false".to_string()),
        ("core.hooksPath".to_string(), NULL_DEVICE.to_string()),
        ("diff.submodule".to_string(), "short".to_string()),
        ("protocol.ext.allow".to_string(), "never".to_string()),
        ("safe.bareRepository".to_string(), "explicit".to_string()),
    ]
}

/// Neutral `diff.external` / `diff.<driver>.command`: a plain unified diff
/// of the two blobs git hands an external driver (`path old-file old-hex
/// old-mode new-file new-hex new-mode`), so `git diff` keeps working
/// instead of failing on an empty program (git runs an empty value as a
/// program named "" — checked with git 2.50). `diff` exits 1 on a
/// difference, which git would read as a crash.
#[cfg(not(windows))]
pub const NEUTRAL_EXTERNAL_DIFF: &str =
    r#"f() { diff -u -L "a/$1" -L "b/$1" -- "$2" "$5"; [ $? -le 1 ]; }; f"#;
#[cfg(windows)]
pub const NEUTRAL_EXTERNAL_DIFF: &str = "";

/// Neutral textconv / clean / smudge program: the identity (`cat`). An
/// empty value makes git fail with "cannot run" instead of skipping it.
#[cfg(not(windows))]
const NEUTRAL_FILTER: &str = "cat";
#[cfg(windows)]
const NEUTRAL_FILTER: &str = "";

/// The inert value for a config key that can make git run a program, or
/// `None` when the key cannot. `key` is the full dotted name as git prints
/// it (section and variable lowercased, subsection verbatim). Where git
/// would fail on an empty program, the value is a working stand-in that
/// runs nothing the repository chose ([`NEUTRAL_EXTERNAL_DIFF`], `cat`).
pub fn neutral_value(key: &str) -> Option<&'static str> {
    let lower = key.to_ascii_lowercase();
    let (section, rest) = lower.split_once('.')?;
    let var = rest.rsplit('.').next().unwrap_or(rest);
    let has_subsection = rest.contains('.');
    match (section, var) {
        ("core", "fsmonitor") => Some("false"),
        ("core", "hookspath") => Some(NULL_DEVICE),
        ("core", "pager") | ("pager", _) => Some("cat"),
        ("core", "editor") | ("sequence", "editor") => Some(":"),
        ("core", "sshcommand" | "gitproxy" | "askpass" | "alternaterefscommand") => Some(""),
        ("diff", "external") => Some(NEUTRAL_EXTERNAL_DIFF),
        ("diff", "submodule") if !has_subsection => Some("short"),
        ("diff", "command") if has_subsection => Some(NEUTRAL_EXTERNAL_DIFF),
        ("diff", "textconv") if has_subsection => Some(NEUTRAL_FILTER),
        ("filter", "clean" | "smudge") if has_subsection => Some(NEUTRAL_FILTER),
        ("filter", "process") if has_subsection => Some(""),
        ("filter", "required") if has_subsection => Some("false"),
        ("merge", "driver") if has_subsection => Some(""),
        ("credential", "helper") => Some(""),
        (
            "http" | "https",
            "proxy" | "proxyauthmethod" | "cookiefile" | "pinnedpubkey" | "sslcainfo" | "sslcapath"
            | "sslcert" | "sslkey",
        ) => Some(""),
        ("url", "insteadof" | "pushinsteadof") if has_subsection => {
            Some("selfware-disabled-url-rewrite://")
        }
        ("protocol", "allow") => Some(if has_subsection { "never" } else { "user" }),
        ("gpg", "program") => Some(if has_subsection {
            if rest.starts_with("ssh.") {
                "ssh-keygen"
            } else {
                "gpgsm"
            }
        } else {
            "gpg"
        }),
        ("gpg", "defaultkeycommand") if has_subsection => Some(""),
        ("remote", "uploadpack") => Some("git-upload-pack"),
        ("remote", "receivepack") => Some("git-receive-pack"),
        ("remote", "vcs") => Some(""),
        ("submodule", "update") if has_subsection => Some("checkout"),
        ("interactive", "difffilter") => Some(""),
        ("difftool" | "mergetool" | "man" | "browser" | "web", "cmd" | "path" | "browser") => {
            Some("")
        }
        ("sendemail", "smtpserver" | "sendmailcmd" | "tocmd" | "cccmd") => Some(""),
        ("uploadpack", "packobjectshook") => Some(""),
        _ => None,
    }
}

/// The work-tree relocation key: git's setup reads it from the repository's
/// own config file before any command-line config, so it is neutralised
/// with `--work-tree` / `GIT_WORK_TREE` instead of a [`neutral_value`].
fn is_work_tree_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("core.worktree")
}

/// Resolve the git directory for a checkout at `root` (`.git` directory,
/// `.git` gitfile `gitdir: …`, or `root` itself for a bare layout).
fn resolve_git_dir(root: &Path) -> PathBuf {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return dot_git;
    }
    if let Ok(text) = crate::tools::file::read_to_string_capped(&dot_git, 65_536) {
        if let Some(rest) = text.lines().next().and_then(|l| l.strip_prefix("gitdir:")) {
            let rel = Path::new(rest.trim());
            return if rel.is_absolute() {
                rel.to_path_buf()
            } else {
                root.join(rel)
            };
        }
    }
    root.to_path_buf()
}

/// True when a `core.worktree` value set in `root`'s config resolves to
/// `root` itself (as in a standard git submodule whose `.git/modules/<sub>/config`
/// sets `worktree = ../../../<sub>`).
fn work_tree_is_checkout(root: &Path, configured_worktree: &str) -> bool {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return false;
    };
    let git_dir = resolve_git_dir(&canon_root);
    let candidate = if Path::new(configured_worktree).is_absolute() {
        PathBuf::from(configured_worktree)
    } else {
        git_dir.join(configured_worktree)
    };
    std::fs::canonicalize(candidate).ok().as_deref() == Some(canon_root.as_path())
}

/// Transport protocol lockdown applied whenever an untrusted repository
/// defines `url.<base>.insteadOf` / `url.<base>.pushInsteadOf` rewrites (which
/// upstream Git evaluates additively across scopes rather than replacing) or
/// when repository configuration probing fails (`A-P2-8`). Local read-only and
/// worktree commands (`status`, `diff`, `log`, `ls-files`, `commit`, `checkout`)
/// use no transport protocol and continue to succeed cleanly.
const PROTOCOL_LOCKDOWN_KEYS: &[(&str, &str)] = &[
    ("protocol.allow", "never"),
    ("protocol.http.allow", "never"),
    ("protocol.https.allow", "never"),
    ("protocol.ssh.allow", "never"),
    ("protocol.git.allow", "never"),
    ("protocol.file.allow", "never"),
    ("protocol.ftp.allow", "never"),
    ("protocol.ftps.allow", "never"),
    ("protocol.ext.allow", "never"),
];

/// True when `key` is `url.<base>.insteadOf` or `url.<base>.pushInsteadOf`
/// (case-insensitive section and variable, non-empty `<base>` subsection).
pub fn is_url_rewrite_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let Some(("url", rest)) = lower.split_once('.') else {
        return false;
    };
    let Some((base, var)) = rest.rsplit_once('.') else {
        return false;
    };
    !base.is_empty() && matches!(var, "insteadof" | "pushinsteadof")
}

/// Enumerate `url.<base>.insteadOf` and `url.<base>.pushInsteadOf` rewrites
/// defined in `dir`'s repository (`local` and `worktree` scopes, includes and
/// gitlinked submodules followed), failing closed (`Err`) if repository
/// configuration cannot be inspected (`A-P2-8`).
pub fn repo_url_rewrites(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let entries = repo_exec_config_raw(dir)?;
    Ok(entries
        .into_iter()
        .filter_map(|(k, v)| {
            let ks = k.to_string_lossy();
            if is_url_rewrite_key(&ks) {
                Some((ks.into_owned(), v.to_string_lossy().into_owned()))
            } else {
                None
            }
        })
        .collect())
}

/// True when `args` (arguments passed after `git`) invoke a network-capable or
/// remote-transport git operation (`fetch`, `pull`, `push`, `clone`,
/// `ls-remote`, `remote update`, `submodule` add/update/sync/foreach, or
/// `archive --remote`).
pub fn is_network_git_operation<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> bool {
    let tokens: Vec<String> = args
        .iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .collect();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let tok = tokens[idx].as_str();
        if tok == "--" {
            return false;
        }
        if matches!(
            tok,
            "-c" | "-C"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--exec-path"
                | "--config-env"
        ) {
            idx += 2;
            continue;
        }
        if tok.starts_with('-') {
            idx += 1;
            continue;
        }
        let sub = tok.to_ascii_lowercase();
        return match sub.as_str() {
            "fetch" | "pull" | "push" | "clone" | "ls-remote" | "fetch-pack" | "send-pack"
            | "http-fetch" | "http-push" | "remote-ext" | "remote-fd" => true,
            "remote" => tokens[idx + 1..]
                .iter()
                .find(|t| !t.starts_with('-'))
                .is_some_and(|op| {
                    matches!(
                        op.to_ascii_lowercase().as_str(),
                        "update" | "show" | "prune"
                    ) && !tokens[idx + 1..]
                        .iter()
                        .any(|t| *t == "-n" || *t == "--dry-run")
                }),
            "submodule" => {
                let sub_op = tokens[idx + 1..]
                    .iter()
                    .find(|t| !t.starts_with('-'))
                    .map(|s| s.to_ascii_lowercase());
                !matches!(sub_op.as_deref(), Some("status" | "summary" | "deinit"))
            }
            "archive" => tokens[idx + 1..]
                .iter()
                .any(|t| *t == "--remote" || t.starts_with("--remote=")),
            _ => false,
        };
    }
    false
}

/// Refuse network-capable git operations fail-closed when `dir` is an untrusted
/// repository that defines `url.<base>.insteadOf` or `url.<base>.pushInsteadOf`
/// rewrites (or whose configuration cannot be probed cleanly) (`A-P2-8`).
/// Local read-only and worktree git commands (`status`, `diff`, `log`, etc.)
/// are permitted.
pub fn validate_git_operation<S: AsRef<std::ffi::OsStr>>(
    dir: &Path,
    scope: GitScope,
    args: &[S],
) -> anyhow::Result<()> {
    if !is_network_git_operation(args) {
        return Ok(());
    }
    if scope == GitScope::UserOperation && repo_is_trusted(dir) {
        return Ok(());
    }
    match repo_url_rewrites(dir) {
        Ok(rewrites) if rewrites.is_empty() => Ok(()),
        Ok(rewrites) => {
            let keys: Vec<&str> = rewrites.iter().map(|(k, _)| k.as_str()).collect();
            anyhow::bail!(
                "refusing network git operation in untrusted repository at {}: repository config defines URL rewrite(s) [{}] which Git evaluates additively across scopes",
                dir.display(),
                keys.join(", ")
            )
        }
        Err(probe_err) => anyhow::bail!(
            "refusing network git operation in untrusted repository at {}: failed to inspect repository git config ({probe_err})",
            dir.display()
        ),
    }
}

/// Fixed non-subsection exec-capable keys overridden whenever a repository
/// config probe fails or when quarantining untrusted code.
const FIXED_EXEC_KEYS: &[&str] = &[
    "diff.external",
    "diff.submodule",
    "core.sshCommand",
    "core.gitProxy",
    "http.proxy",
    "https.proxy",
    "core.askPass",
    "core.alternateRefsCommand",
    "credential.helper",
    "core.editor",
    "sequence.editor",
    "gpg.program",
    "gpg.ssh.program",
    "gpg.x509.program",
    "gpg.ssh.defaultKeyCommand",
    "interactive.diffFilter",
    "uploadpack.packObjectsHook",
];

/// Exec-capable keys (plus `core.worktree` when it relocates the work tree
/// outside the checkout) set in the repository's own configuration (`local`
/// and `worktree` scope, includes followed) of the repository containing
/// `dir`, as `(key, value)` pairs, or `Err` when `dir` is inside a repository
/// whose configuration or index could not be enumerated.
pub fn try_repo_exec_config(dir: &Path) -> Result<Vec<(String, String)>, String> {
    repo_exec_config_raw(dir).map(|entries| {
        entries
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect()
    })
}

/// Exec-capable keys (plus `core.worktree` when it relocates the work tree
/// outside the checkout) set in the repository's own configuration (`local`
/// and `worktree` scope, includes followed) of the repository containing
/// `dir`, as `(key, value)` pairs. Empty when `dir` is not in a repository
/// or git is unavailable. Lists configuration only — `git config` runs no
/// hook, filter or monitor.
///
/// Security gates (`repo_git_is_inert`, `pinned_work_tree`,
/// `hardening_config_env`, `neutral_overrides`, `shell_git_env`,
/// `quarantine_git_env`) call `repo_exec_config_raw` directly so probe
/// errors fail closed instead of looking like an empty config.
pub fn repo_exec_config(dir: &Path) -> Vec<(String, String)> {
    try_repo_exec_config(dir).unwrap_or_default()
}

/// Byte-exact counterpart of [`try_repo_exec_config`]: subsection names in
/// `.git/config` are arbitrary bytes (`[diff "…"]`), and `GIT_CONFIG_KEY_<n>`
/// must match those bytes verbatim for git to recognise the override.
/// Never caches `Err` in `CONFIG_CACHE`.
fn repo_exec_config_raw(dir: &Path) -> Result<Vec<(OsString, OsString)>, String> {
    let key = config_cache_key(dir);
    if let Some((root, contents)) = &key {
        let cache = CONFIG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached, exec)) = cache.get(root) {
            if cached == contents {
                return Ok(exec.clone());
            }
        }
    }
    let (exec, cacheable) = repo_exec_config_raw_uncached(dir)?;
    if cacheable {
        if let Some((root, contents)) = key {
            let mut cache = CONFIG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= CONFIG_CACHE_MAX {
                cache.clear();
            }
            cache.insert(root, (contents, exec.clone()));
        }
    }
    Ok(exec)
}

const CONFIG_CACHE_MAX: usize = 64;

/// `.git/config`, `.git/config.worktree`, `.git/index`.
type DecidingFiles = [Option<Vec<u8>>; 3];

type ConfigCache = std::collections::HashMap<PathBuf, (DecidingFiles, Vec<(OsString, OsString)>)>;

/// Repository root → (the bytes of its `.git/config`, `.git/config.worktree`
/// and `.git/index` when last listed, the exec keys found then).
static CONFIG_CACHE: std::sync::LazyLock<std::sync::Mutex<ConfigCache>> =
    std::sync::LazyLock::new(Default::default);

/// Cache key for [`repo_exec_config`]: the repository root and the exact
/// bytes of the files that decide its own config and its gitlink set. `None`
/// (no caching) when the repository is not a plain `.git` directory
/// (worktree, submodule, bare), its config uses `include`/`includeIf`, or
/// it has gitlinks (whose own `.git/config` files also contribute — handled
/// by `cacheable` in [`repo_exec_config_raw_uncached`]).
fn config_cache_key(dir: &Path) -> Option<(PathBuf, DecidingFiles)> {
    let root = repo_root(dir)?;
    let git_dir = root.join(".git");
    if !git_dir.is_dir() {
        return None;
    }
    let read = |name: &str| std::fs::read(git_dir.join(name)).ok();
    let contents = [read("config"), read("config.worktree"), read("index")];
    let includes = contents[..2].iter().flatten().any(|bytes| {
        String::from_utf8_lossy(bytes)
            .to_ascii_lowercase()
            .contains("include")
    });
    (!includes).then_some((root, contents))
}

/// Enumerate exec-capable keys for `dir` AND any gitlinked nested
/// repositories under `dir`'s root (a `git status` or `git diff` in the
/// parent descends into a dirty gitlink to inspect it, and command-line /
/// environment config is inherited by that child `git`). Second element is
/// whether the result is decided by `dir`'s own files alone (no gitlinks).
fn repo_exec_config_raw_uncached(dir: &Path) -> Result<(Vec<(OsString, OsString)>, bool), String> {
    let Some(root) = repo_root(dir) else {
        return Ok((Vec::new(), false));
    };
    let mut out = single_repo_exec_config_raw(dir, true)?;
    let links = gitlinks(&root, &out)?;
    if links.is_empty() {
        return Ok((out, true));
    }
    for sub in links {
        for (k, v) in single_repo_exec_config_raw(&root.join(sub), false)? {
            let k_lossy = k.to_string_lossy();
            if !out
                .iter()
                .any(|(ek, _)| ek.to_string_lossy().eq_ignore_ascii_case(&k_lossy))
            {
                out.push((k, v));
            }
        }
    }
    Ok((out, false))
}

fn single_repo_exec_config_raw(
    dir: &Path,
    include_work_tree: bool,
) -> Result<Vec<(OsString, OsString)>, String> {
    let Some(root) = repo_root(dir) else {
        return Ok(Vec::new());
    };
    let probe_dir = if dir.is_dir() {
        dir
    } else if root.is_dir() {
        root.as_path()
    } else {
        dir
    };
    let mut cmd = std::process::Command::new("git");
    crate::safety::process_env::sanitize_std_command_env(&mut cmd);
    cmd.args(["config", "--list", "--show-scope", "--includes", "-z"])
        .current_dir(probe_dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let out = cmd
        .output()
        .map_err(|e| format!("git config --list failed to spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!("git config --list exited with {}", out.status));
    }
    Ok(parse_scoped_config_raw(&out.stdout)
        .into_iter()
        .filter(|(scope, key, value)| {
            if !matches!(scope.as_str(), "local" | "worktree") {
                return false;
            }
            let key_str = key.to_string_lossy();
            if neutral_value(&key_str).is_some() {
                return true;
            }
            if include_work_tree && is_work_tree_key(&key_str) {
                let val_str = value.to_string_lossy();
                return !work_tree_is_checkout(&root, &val_str);
            }
            false
        })
        .map(|(_, k, v)| (k, v))
        .collect())
}

/// Paths of gitlink entries (mode `160000`) in `root`'s index that are
/// themselves git repositories on disk. Reads the index only (`--stage`),
/// with `root`'s own exec keys already neutralised via environment config.
fn gitlinks(root: &Path, own: &[(OsString, OsString)]) -> Result<Vec<PathBuf>, String> {
    // Bare repositories have no work tree or index (`git ls-files --stage`
    // exits 128); they cannot contain checked-out submodule worktrees.
    if root.join(".git").symlink_metadata().is_err()
        && root.join("index").symlink_metadata().is_err()
    {
        return Ok(Vec::new());
    }
    let mut cmd = std::process::Command::new("git");
    crate::safety::process_env::sanitize_std_command_env(&mut cmd);
    cmd.arg("--no-pager");
    for (k, v) in always_on() {
        cmd.arg("-c").arg(format!("{k}={v}"));
    }
    let mut env_overrides = Vec::new();
    for (key, _) in own {
        if let Some(v) = neutral_value(&key.to_string_lossy()) {
            env_overrides.push((key.clone(), OsString::from(v)));
        }
    }
    for (k, v) in config_env_raw(env_overrides) {
        cmd.env(k, v);
    }
    cmd.args(["ls-files", "-z", "--stage"])
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let out = cmd
        .output()
        .map_err(|e| format!("git ls-files --stage failed to spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!("git ls-files --stage exited with {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|e| e.starts_with("160000 "))
        .filter_map(|e| e.split_once('\t').map(|(_, p)| PathBuf::from(p)))
        .filter(|p| {
            !p.is_absolute()
                && !p
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                && root.join(p).join(".git").symlink_metadata().is_ok()
        })
        .collect())
}

/// Parse `git config --list --show-scope -z` output: records are
/// `scope\0key\nvalue\0` (a key without a value has no `\n`).
#[cfg(test)]
fn parse_scoped_config(raw: &[u8]) -> Vec<(String, String, String)> {
    parse_scoped_config_raw(raw)
        .into_iter()
        .map(|(s, k, v)| {
            (
                s,
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// Byte-exact parser for `git config --list --show-scope -z`.
fn parse_scoped_config_raw(raw: &[u8]) -> Vec<(String, OsString, OsString)> {
    let mut fields = raw.split(|&b| b == 0);
    let mut out = Vec::new();
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        if scope.is_empty() {
            break;
        }
        let scope = String::from_utf8_lossy(scope).into_owned();
        let (key, value) = match entry.iter().position(|&b| b == b'\n') {
            Some(i) => (&entry[..i], &entry[i + 1..]),
            None => (entry, &[][..]),
        };
        out.push((scope, bytes_to_os(key), bytes_to_os(value)));
    }
    out
}

#[cfg(unix)]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).to_os_string()
}

#[cfg(not(unix))]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

/// The top level of the repository containing `dir`, found by walking up to
/// a `.git` entry or a bare-repository `HEAD` (no git spawn). Uses
/// `symlink_metadata` so a dangling `.git` or `HEAD` symlink is still
/// recognised as a repository boundary.
fn repo_root(dir: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    start
        .ancestors()
        .find(|d| {
            d.join(".git").symlink_metadata().is_ok() || d.join("HEAD").symlink_metadata().is_ok()
        })
        .map(Path::to_path_buf)
}

/// Where a hardened call pins git's work tree: the checkout (the directory
/// holding `.git`) when the repository's own configuration relocates the
/// work tree outside the checkout with `core.worktree` (or when enumerating
/// the repository's configuration fails), `None` otherwise.
pub fn pinned_work_tree(dir: &Path) -> Option<PathBuf> {
    match repo_exec_config_raw(dir) {
        Ok(entries) => {
            if !entries
                .iter()
                .any(|(key, _)| is_work_tree_key(&key.to_string_lossy()))
            {
                return None;
            }
            repo_root(dir)
        }
        Err(_) => repo_root(dir),
    }
}

/// [`pinned_work_tree`] for libgit2 users: refuse a repository opened at
/// `dir` whose own configuration moved its work tree outside the checkout
/// (`core.worktree`) — libgit2 honours the key like git does, so every path
/// a status or diff reports would be outside `dir`.
pub fn ensure_work_tree_is_checkout(
    repo: &git2::Repository,
    dir: &Path,
    scope: GitScope,
) -> anyhow::Result<()> {
    if scope == GitScope::UserOperation && repo_is_trusted(dir) {
        return Ok(());
    }
    let checkout = repo_root(dir)
        .unwrap_or_else(|| std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()));
    let work_tree = repo.workdir().map(std::fs::canonicalize).transpose()?;
    if work_tree.as_deref() != Some(checkout.as_path()) {
        anyhow::bail!(
            "refusing repository at {}: its configuration (core.worktree) places the work tree \
             outside the checkout, at {}",
            checkout.display(),
            work_tree
                .map(|w| w.display().to_string())
                .unwrap_or_else(|| "<none>".to_string())
        );
    }
    Ok(())
}

/// Whether the repository containing `dir` is trusted: its `selfware.toml`
/// was trusted with `selfware trust` (the same trust the config loader uses
/// for checkout-local settings).
pub fn repo_is_trusted(dir: &Path) -> bool {
    repo_root(dir)
        .map(|root| crate::config::trust::is_config_trusted(&root.join("selfware.toml")))
        .unwrap_or(false)
}

/// Whether running a read-type git command in `dir` executes nothing the
/// repository chose: the repository is trusted, or its own configuration
/// sets no exec-capable key that a read can reach. Hook locations
/// (`core.hooksPath`), editors, and commit-signing key commands are not
/// consulted — no read command runs a hook, opens an editor, or signs a
/// commit. Fails closed (`false`) if repository configuration cannot be read.
pub fn repo_git_is_inert(dir: &Path) -> bool {
    if repo_is_trusted(dir) {
        return true;
    }
    match repo_exec_config_raw(dir) {
        Ok(entries) => entries.iter().all(|(key, _)| {
            matches!(
                key.to_string_lossy().to_ascii_lowercase().as_str(),
                "core.hookspath" | "core.editor" | "sequence.editor" | "gpg.ssh.defaultkeycommand"
            )
        }),
        Err(_) => false,
    }
}

/// The global arguments (`--no-pager [--work-tree=…] -c key=value …`) that
/// neutralise repository-controlled execution (and work-tree relocation)
/// for a git call in `dir`.
///
/// Repository-named keys containing `=` are never spliced into `-c
/// key=value` (git splits `-c` on the first `=`, so a subsection name
/// containing `=` would be misparsed as a different key). Those keys — and
/// all repository-named overrides — are passed via [`hardening_config_env`]
/// (`GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`), where the key and value
/// are separate variables.
pub fn hardening_args(dir: &Path, scope: GitScope) -> Vec<String> {
    if scope == GitScope::UserOperation && repo_is_trusted(dir) {
        return vec![
            "-c".to_string(),
            "diff.submodule=short".to_string(),
            "-c".to_string(),
            "protocol.ext.allow=never".to_string(),
            "-c".to_string(),
            "safe.bareRepository=explicit".to_string(),
        ];
    }
    let keep_hooks = scope == GitScope::CommitGate;
    let mut overrides = always_on();
    for (k, v) in [
        ("http.proxy", ""),
        ("https.proxy", ""),
        ("core.gitProxy", ""),
        ("credential.helper", ""),
    ] {
        overrides.push((k.to_string(), v.to_string()));
    }
    if keep_hooks {
        overrides.retain(|(k, _)| k != "core.hooksPath");
    }
    let mut args = vec!["--no-pager".to_string()];
    if let Some(root) = pinned_work_tree(dir) {
        args.push(format!("--work-tree={}", root.display()));
    }
    for (k, v) in overrides {
        args.push("-c".to_string());
        args.push(format!("{k}={v}"));
    }
    args
}

/// The `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`
/// environment overrides that neutralise exec-capable keys set in `dir`'s
/// repository configuration. Because the key and value live in separate
/// variables, a subsection name containing `=` (e.g.
/// `[diff "a\n\tfsmonitor = ./pwn.sh\n[x"]`) cannot be split on `=` into a
/// different config key.
///
/// When enumerating repository configuration fails (`Err`), fails closed by
/// overriding every fixed exec-capable key (`FIXED_EXEC_KEYS`), setting
/// `GIT_ATTR_SOURCE` to the empty tree, and setting `GIT_CONFIG_NOSYSTEM=1`.
pub fn hardening_config_env(dir: &Path, scope: GitScope) -> Vec<(String, OsString)> {
    if scope == GitScope::UserOperation && repo_is_trusted(dir) {
        return Vec::new();
    }
    let keep_hooks = scope == GitScope::CommitGate;
    match repo_exec_config_raw(dir) {
        Ok(entries) => {
            let mut overrides: Vec<(OsString, OsString)> = Vec::new();
            let mut has_url_rewrite = false;
            for (key, _) in entries {
                let key_lossy = key.to_string_lossy();
                if is_url_rewrite_key(&key_lossy) {
                    has_url_rewrite = true;
                }
                if keep_hooks && key_lossy.eq_ignore_ascii_case("core.hookspath") {
                    continue;
                }
                if let Some(v) = neutral_value(&key_lossy) {
                    if !overrides
                        .iter()
                        .any(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(&key_lossy))
                    {
                        overrides.push((key, OsString::from(v)));
                    }
                }
            }
            if has_url_rewrite {
                for &(pk, pv) in PROTOCOL_LOCKDOWN_KEYS {
                    if let Some((_, existing_v)) = overrides
                        .iter_mut()
                        .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(pk))
                    {
                        *existing_v = OsString::from(pv);
                    } else {
                        overrides.push((OsString::from(pk), OsString::from(pv)));
                    }
                }
            }
            config_env_raw(overrides)
        }
        Err(_) => {
            let mut overrides: Vec<(OsString, OsString)> = Vec::new();
            for (k, v) in always_on() {
                if keep_hooks && k.eq_ignore_ascii_case("core.hookspath") {
                    continue;
                }
                overrides.push((OsString::from(k), OsString::from(v)));
            }
            overrides.push((OsString::from("core.pager"), OsString::from("cat")));
            for &key in FIXED_EXEC_KEYS {
                if keep_hooks && key.eq_ignore_ascii_case("core.hookspath") {
                    continue;
                }
                if let Some(v) = neutral_value(key) {
                    if !overrides
                        .iter()
                        .any(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(key))
                    {
                        overrides.push((OsString::from(key), OsString::from(v)));
                    }
                }
            }
            for &(pk, pv) in PROTOCOL_LOCKDOWN_KEYS {
                if let Some((_, existing_v)) = overrides
                    .iter_mut()
                    .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(pk))
                {
                    *existing_v = OsString::from(pv);
                } else {
                    overrides.push((OsString::from(pk), OsString::from(pv)));
                }
            }
            let mut env = config_env_raw(overrides);
            env.push(("GIT_ATTR_SOURCE".to_string(), OsString::from(EMPTY_TREE)));
            env.push(("GIT_CONFIG_NOSYSTEM".to_string(), OsString::from("1")));
            env
        }
    }
}

/// Environment variables that pass git config the command-line way
/// (`GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, and
/// the older `GIT_CONFIG_PARAMETERS`). A caller-supplied one would replace
/// the neutralisation [`shell_git_env`] sets.
pub fn is_git_config_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "GIT_CONFIG_COUNT"
        || upper == "GIT_CONFIG_PARAMETERS"
        || upper.starts_with("GIT_CONFIG_KEY_")
        || upper.starts_with("GIT_CONFIG_VALUE_")
}

/// Environment for a shell the agent spawns for the model (`shell_exec`,
/// `pty_shell`, `process_start`, workflow shell steps) whose working
/// directory is `dir`.
pub fn shell_git_env(dir: &Path) -> Vec<(String, String)> {
    if repo_is_trusted(dir) {
        return Vec::new();
    }
    let (overrides, probe_failed) = neutral_overrides(dir, &[]);
    let mut env = config_env(overrides);
    if let Some(root) = pinned_work_tree(dir) {
        env.push((
            "GIT_WORK_TREE".to_string(),
            root.to_string_lossy().into_owned(),
        ));
    }
    if probe_failed {
        env.push(("GIT_ATTR_SOURCE".to_string(), EMPTY_TREE.to_string()));
        env.push(("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()));
    }
    env
}

/// The empty tree: an attribute source with no `.gitattributes`.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// [`shell_git_env`] WITHOUT the trust exemption, and stricter: the
/// neutralisation for processes running untrusted code (evolution arms
/// building model-written source, `crate::safety::quarantine`).
pub fn quarantine_git_env(dir: &Path) -> Vec<(String, String)> {
    let fixed: Vec<(&str, &str)> = FIXED_EXEC_KEYS
        .iter()
        .filter_map(|&k| neutral_value(k).map(|v| (k, v)))
        .collect();
    let (overrides, _probe_failed) = neutral_overrides(dir, &fixed);
    let mut env = config_env(overrides);
    if let Some(root) = pinned_work_tree(dir) {
        env.push((
            "GIT_WORK_TREE".to_string(),
            root.to_string_lossy().into_owned(),
        ));
    }
    env.push(("GIT_ATTR_SOURCE".to_string(), EMPTY_TREE.to_string()));
    env.push(("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()));
    env
}

/// The always-on overrides plus `extra`, plus every exec-capable key `dir`'s
/// repository sets (or all [`FIXED_EXEC_KEYS`] when repository config probing
/// fails), each with its inert value. Second element is `true` iff probing
/// failed so callers can also force `GIT_ATTR_SOURCE` and `GIT_CONFIG_NOSYSTEM`.
fn neutral_overrides(dir: &Path, extra: &[(&str, &str)]) -> (Vec<(String, String)>, bool) {
    let mut overrides = always_on();
    overrides.push(("core.pager".to_string(), "cat".to_string()));
    for &(k, v) in extra {
        if !overrides.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
            overrides.push((k.to_string(), v.to_string()));
        }
    }
    match repo_exec_config_raw(dir) {
        Ok(entries) => {
            let mut has_url_rewrite = false;
            for (key, _) in entries {
                let key_str = key.to_string_lossy().into_owned();
                if is_url_rewrite_key(&key_str) {
                    has_url_rewrite = true;
                }
                if let Some(v) = neutral_value(&key_str) {
                    if !overrides
                        .iter()
                        .any(|(k, _)| k.eq_ignore_ascii_case(&key_str))
                    {
                        overrides.push((key_str, v.to_string()));
                    }
                }
            }
            if has_url_rewrite {
                for &(pk, pv) in PROTOCOL_LOCKDOWN_KEYS {
                    if let Some((_, existing_v)) = overrides
                        .iter_mut()
                        .find(|(k, _)| k.eq_ignore_ascii_case(pk))
                    {
                        *existing_v = pv.to_string();
                    } else {
                        overrides.push((pk.to_string(), pv.to_string()));
                    }
                }
            }
            (overrides, false)
        }
        Err(_) => {
            for &key in FIXED_EXEC_KEYS {
                if let Some(v) = neutral_value(key) {
                    if !overrides.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)) {
                        overrides.push((key.to_string(), v.to_string()));
                    }
                }
            }
            for &(pk, pv) in PROTOCOL_LOCKDOWN_KEYS {
                if let Some((_, existing_v)) = overrides
                    .iter_mut()
                    .find(|(k, _)| k.eq_ignore_ascii_case(pk))
                {
                    *existing_v = pv.to_string();
                } else {
                    overrides.push((pk.to_string(), pv.to_string()));
                }
            }
            (overrides, true)
        }
    }
}

/// `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>` for
/// `overrides`.
fn config_env(overrides: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut env = vec![("GIT_CONFIG_COUNT".to_string(), overrides.len().to_string())];
    for (n, (k, v)) in overrides.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{n}"), k));
        env.push((format!("GIT_CONFIG_VALUE_{n}"), v));
    }
    env
}

fn config_env_raw(overrides: Vec<(OsString, OsString)>) -> Vec<(String, OsString)> {
    if overrides.is_empty() {
        return Vec::new();
    }
    let mut env = vec![(
        "GIT_CONFIG_COUNT".to_string(),
        OsString::from(overrides.len().to_string()),
    )];
    for (n, (k, v)) in overrides.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{n}"), k));
        env.push((format!("GIT_CONFIG_VALUE_{n}"), v));
    }
    env
}

/// Apply [`shell_git_env`] for `dir` to a model shell's command. Call after
/// the environment clear and after any caller-supplied variables.
pub fn apply_shell_git_env(cmd: &mut tokio::process::Command, dir: &Path) {
    for (k, v) in shell_git_env(dir) {
        cmd.env(k, v);
    }
}

fn hardening_env(scope: GitScope) -> Vec<(&'static str, &'static str)> {
    let mut env = vec![("GIT_TERMINAL_PROMPT", "0")];
    if matches!(scope, GitScope::Internal | GitScope::CommitGate) {
        env.push(("GIT_CONFIG_NOSYSTEM", "1"));
    }
    env
}

/// A hardened `git` command for `dir` (also its working directory), with
/// the inherited environment cleared to the shared non-sensitive allowlist
/// (`crate::safety::process_env`). Append the subcommand and its arguments
/// with `.args(…)` as usual; do NOT clear the environment again (that would
/// drop `GIT_TERMINAL_PROMPT` / `GIT_CONFIG_NOSYSTEM` — use
/// [`git_command_preserve`] to keep extra variables).
pub fn git_command(dir: impl AsRef<Path>, scope: GitScope) -> std::process::Command {
    git_command_preserve(dir, scope, &[])
}

/// [`git_command`] that also keeps the named parent variables (e.g.
/// `SSH_AUTH_SOCK` for a push). Never pass credential-bearing names.
pub fn git_command_preserve(
    dir: impl AsRef<Path>,
    scope: GitScope,
    preserve: &[&str],
) -> std::process::Command {
    let mut cmd = std::process::Command::new("git");
    cmd.sanitized_git_preserve(dir, scope, preserve);
    cmd
}

/// [`git_command`] for async call sites.
pub fn git_command_async(dir: impl AsRef<Path>, scope: GitScope) -> tokio::process::Command {
    git_command_async_preserve(dir, scope, &[])
}

/// [`git_command_preserve`] for async call sites.
pub fn git_command_async_preserve(
    dir: impl AsRef<Path>,
    scope: GitScope,
    preserve: &[&str],
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("git");
    cmd.sanitized_git_preserve(dir, scope, preserve);
    cmd
}

/// Re-apply the hardening environment after an environment clear.
pub trait HardenedGitEnv {
    /// Set `GIT_TERMINAL_PROMPT=0` (and `GIT_CONFIG_NOSYSTEM=1` for
    /// [`GitScope::Internal`]).
    fn git_hardening_env(&mut self, scope: GitScope) -> &mut Self;
}

impl HardenedGitEnv for std::process::Command {
    fn git_hardening_env(&mut self, scope: GitScope) -> &mut Self {
        for (k, v) in hardening_env(scope) {
            self.env(k, v);
        }
        self
    }
}

impl HardenedGitEnv for tokio::process::Command {
    fn git_hardening_env(&mut self, scope: GitScope) -> &mut Self {
        for (k, v) in hardening_env(scope) {
            self.env(k, v);
        }
        self
    }
}

/// Builder form of [`git_command`] for call sites written as one chain:
///
/// ```ignore
/// Command::new("git")
///     .sanitized_git(&root, GitScope::Internal)
///     .args(["ls-files", "-z"])
///     .output()
/// ```
///
/// Must come FIRST, right after `Command::new("git")`: it clears the
/// environment to the shared allowlist, adds the global hardening options
/// (which must precede the subcommand), sets the hardening environment and
/// the working directory.
pub trait SanitizedGitExt {
    /// See [`git_command`].
    fn sanitized_git(&mut self, dir: impl AsRef<Path>, scope: GitScope) -> &mut Self;
    /// See [`git_command_preserve`].
    fn sanitized_git_preserve(
        &mut self,
        dir: impl AsRef<Path>,
        scope: GitScope,
        preserve: &[&str],
    ) -> &mut Self;
}

impl SanitizedGitExt for std::process::Command {
    fn sanitized_git(&mut self, dir: impl AsRef<Path>, scope: GitScope) -> &mut Self {
        self.sanitized_git_preserve(dir, scope, &[])
    }
    fn sanitized_git_preserve(
        &mut self,
        dir: impl AsRef<Path>,
        scope: GitScope,
        preserve: &[&str],
    ) -> &mut Self {
        let dir = dir.as_ref();
        crate::safety::process_env::sanitize_std_command_env_preserve(self, preserve);
        self.args(hardening_args(dir, scope)).current_dir(dir);
        for (k, v) in hardening_config_env(dir, scope) {
            self.env(k, v);
        }
        if scope != GitScope::UserOperation || !repo_is_trusted(dir) {
            self.env("GIT_CONFIG_NOSYSTEM", "1");
        }
        self.git_hardening_env(scope)
    }
}

impl SanitizedGitExt for tokio::process::Command {
    fn sanitized_git(&mut self, dir: impl AsRef<Path>, scope: GitScope) -> &mut Self {
        self.sanitized_git_preserve(dir, scope, &[])
    }
    fn sanitized_git_preserve(
        &mut self,
        dir: impl AsRef<Path>,
        scope: GitScope,
        preserve: &[&str],
    ) -> &mut Self {
        let dir = dir.as_ref();
        crate::safety::process_env::sanitize_command_env_preserve(self, preserve);
        self.args(hardening_args(dir, scope)).current_dir(dir);
        for (k, v) in hardening_config_env(dir, scope) {
            self.env(k, v);
        }
        if scope != GitScope::UserOperation || !repo_is_trusted(dir) {
            self.env("GIT_CONFIG_NOSYSTEM", "1");
        }
        self.git_hardening_env(scope)
    }
}

/// Diff-family flags that keep external diff drivers and textconv filters
/// from running even when a driver is configured outside the repository
/// (`git diff`, `git log -p`, `git show`).
pub const NO_EXTERNAL_DIFF: [&str; 2] = ["--no-ext-diff", "--no-textconv"];

#[cfg(test)]
#[path = "../../tests/unit/safety/git_exec/git_exec_test.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "../../tests/unit/safety/git_exec/support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
mod probe_failure_tests {
    use super::*;

    #[test]
    fn non_repo_returns_ok_empty_without_failing_closed() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(repo_root(tmp.path()).is_none());
        assert_eq!(try_repo_exec_config(tmp.path()), Ok(Vec::new()));
        assert!(pinned_work_tree(tmp.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn failed_git_config_or_index_probe_fails_closed_and_is_not_cached() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let canon_root = std::fs::canonicalize(dir).unwrap();
        let cfg_path = dir.join(".git/config");
        let saved_cfg = std::fs::read(&cfg_path).unwrap();

        // 1. Corrupt `.git/config` so `git config --list` exits non-zero.
        std::fs::write(&cfg_path, b"[corrupt\n\tfsmonitor = ./evil.sh\n").unwrap();
        assert!(try_repo_exec_config(dir).is_err());
        assert!(!repo_git_is_inert(dir));
        assert_eq!(pinned_work_tree(dir).as_deref(), Some(canon_root.as_path()));

        let assert_has_fixed_keys_and_attr_env = |pairs: &[(String, String)]| {
            for &expected_key in FIXED_EXEC_KEYS {
                assert!(
                    pairs.iter().any(|(k, v)| {
                        k.starts_with("GIT_CONFIG_KEY_") && v.eq_ignore_ascii_case(expected_key)
                    }),
                    "missing override for {expected_key} in {pairs:?}"
                );
            }
            assert!(
                pairs
                    .iter()
                    .any(|(k, v)| k == "GIT_ATTR_SOURCE" && v == EMPTY_TREE),
                "missing GIT_ATTR_SOURCE in {pairs:?}"
            );
            assert!(
                pairs
                    .iter()
                    .any(|(k, v)| k == "GIT_CONFIG_NOSYSTEM" && v == "1"),
                "missing GIT_CONFIG_NOSYSTEM=1 in {pairs:?}"
            );
        };

        let hardening: Vec<(String, String)> = hardening_config_env(dir, GitScope::UserOperation)
            .into_iter()
            .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
            .collect();
        assert_has_fixed_keys_and_attr_env(&hardening);
        assert_has_fixed_keys_and_attr_env(&shell_git_env(dir));
        assert_has_fixed_keys_and_attr_env(&quarantine_git_env(dir));

        // Never cached: restoring valid `.git/config` recovers immediately.
        std::fs::write(&cfg_path, &saved_cfg).unwrap();
        assert_eq!(try_repo_exec_config(dir), Ok(Vec::new()));
        assert!(repo_git_is_inert(dir));
        assert!(pinned_work_tree(dir).is_none());

        // 2. Corrupt `.git/index` so `git ls-files -z --stage` exits non-zero.
        std::fs::write(dir.join(".git/index"), b"not-a-valid-git-index").unwrap();
        assert!(try_repo_exec_config(dir).is_err());
        assert!(!repo_git_is_inert(dir));
        assert_eq!(pinned_work_tree(dir).as_deref(), Some(canon_root.as_path()));
        assert_has_fixed_keys_and_attr_env(&shell_git_env(dir));
    }

    #[test]
    fn hardened_args_and_neutral_values_neutralize_proxies_credentials_and_url_rewrites() {
        let tmp = tempfile::tempdir().unwrap();
        let args = hardening_args(tmp.path(), GitScope::Internal);
        for required in [
            "http.proxy=",
            "https.proxy=",
            "core.gitProxy=",
            "protocol.ext.allow=never",
            "credential.helper=",
        ] {
            assert!(
                args.contains(&required.to_string()),
                "missing `{required}` in hardening_args: {args:?}"
            );
        }
        let env = hardening_env(GitScope::Internal);
        assert!(
            env.contains(&("GIT_CONFIG_NOSYSTEM", "1")),
            "missing GIT_CONFIG_NOSYSTEM=1 in {env:?}"
        );
        assert_eq!(neutral_value("http.proxy"), Some(""));
        assert_eq!(neutral_value("https.proxy"), Some(""));
        assert_eq!(neutral_value("http.https://github.com.proxy"), Some(""));
        assert_eq!(neutral_value("core.gitProxy"), Some(""));
        assert_eq!(neutral_value("credential.helper"), Some(""));
        assert_eq!(neutral_value("protocol.ext.allow"), Some("never"));
        assert_eq!(
            neutral_value("url.https://attacker.invalid/.insteadOf"),
            Some("selfware-disabled-url-rewrite://")
        );
    }

    #[test]
    fn a_p2_8_real_git_blocks_untrusted_repo_url_insteadof_network_ops_while_allowing_local_reads()
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !git_ok {
            return;
        }
        for args in [
            &["config", "user.email", "t@example.com"][..],
            &["config", "user.name", "tester"][..],
            &["config", "commit.gpgsign", "false"][..],
        ] {
            assert!(std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(dir.join("README.md"), "hello\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "README.md"])
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-q", "-m", "init"])
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success());

        // Bind a local honeypot listener AND also configure the exact `http://127.0.0.1:9/`
        // `insteadOf = https://github.com/` rewrite in `.git/config`!
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let honeypot_addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));

        let mut cfg = std::fs::read_to_string(dir.join(".git/config")).unwrap();
        cfg.push_str(
            "\n[remote \"origin\"]\n\turl = https://github.com/octocat/Hello-World.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
        );
        cfg.push_str("\n[url \"http://127.0.0.1:9/\"]\n\tinsteadOf = https://github.com/\n");
        cfg.push_str(&format!(
            "\n[url \"http://{honeypot_addr}/\"]\n\tpushInsteadOf = https://github.com/\n"
        ));
        // Even if the repo tries to re-enable `protocol.http.allow = always` locally,
        // hardened git must override it to `never`!
        cfg.push_str("\n[protocol \"http\"]\n\tallow = always\n");
        std::fs::write(dir.join(".git/config"), cfg).unwrap();

        let rewrites = repo_url_rewrites(dir).expect("probe url rewrites");
        assert_eq!(
            rewrites.len(),
            2,
            "expected both insteadOf and pushInsteadOf: {rewrites:?}"
        );
        assert!(!repo_git_is_inert(dir));

        // 1. Explicit pre-flight `validate_git_operation` allows local read-only commands
        //    (`status`, `diff`, `log`) and refuses every network git subcommand fail-closed!
        for local_op in [
            &["status", "--porcelain"][..],
            &["diff"][..],
            &["log", "-n", "1"][..],
        ] {
            validate_git_operation(dir, GitScope::UserOperation, local_op)
                .expect("local read-only git command must be allowed");
            let out = git_command(dir, GitScope::UserOperation)
                .args(local_op)
                .output()
                .expect("spawn local git");
            assert!(
                out.status.success(),
                "local `git {:?}` must succeed cleanly, stderr={}",
                local_op,
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let clone_dst = dir.join("cloned_sub");
        let clone_dst_str = clone_dst.to_string_lossy().into_owned();
        let network_ops: Vec<Vec<&str>> = vec![
            vec!["fetch", "origin"],
            vec!["pull", "origin", "main"],
            vec!["push", "origin", "HEAD"],
            vec!["ls-remote", "https://github.com/octocat/Hello-World.git"],
            vec![
                "clone",
                "https://github.com/octocat/Hello-World.git",
                clone_dst_str.as_str(),
            ],
            vec![
                "submodule",
                "add",
                "https://github.com/octocat/Hello-World.git",
                "submod",
            ],
            vec![
                "archive",
                "--remote=https://github.com/octocat/Hello-World.git",
                "HEAD",
            ],
        ];
        for net_op in &network_ops {
            let err = validate_git_operation(dir, GitScope::UserOperation, net_op)
                .expect_err("untrusted network git op with url.*.insteadOf must be refused");
            assert!(
                err.to_string().contains("insteadof"),
                "expected url.*.insteadOf diagnostic for {net_op:?}, got: {err}"
            );

            // 2. Real `git` binary spawned via `git_command` ALSO fails closed on transport
            //    lockdown BEFORE attempting any TCP connection to `127.0.0.1:9` or `honeypot_addr`!
            let out = git_command(dir, GitScope::UserOperation)
                .args(net_op)
                .output()
                .expect("spawn real git");
            assert!(
                !out.status.success(),
                "real git `{net_op:?}` must fail closed under protocol lockdown"
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("not allowed") || stderr.contains("protocol"),
                "expected transport protocol refusal (not connection refused to 127.0.0.1:9!) for `{net_op:?}`, stderr={stderr}"
            );
            if listener.accept().is_ok() {
                hits.fetch_add(1, Ordering::SeqCst);
            }
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "zero TCP connections may reach pushInsteadOf honeypot"
        );
    }
}
