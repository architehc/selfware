//! Container Input Validation
//!
//! Validation functions for container tool inputs.

pub const SHELL_METACHARACTERS: &[char] = &[
    '`', '$', '(', ')', '|', ';', '&', '!', '<', '>', '\n', '\r', '\0',
];

pub fn validate_port_mapping(mapping: &str) -> bool {
    let (port_part, proto) = if let Some(idx) = mapping.rfind('/') {
        let (p, pr) = mapping.split_at(idx);
        // pr starts with '/'; trailing '/' with no protocol is invalid
        if pr.len() <= 1 {
            return false;
        }
        (p, Some(&pr[1..]))
    } else {
        (mapping, None)
    };
    if let Some(proto) = proto {
        if proto != "tcp" && proto != "udp" {
            return false;
        }
    }
    if mapping.contains(SHELL_METACHARACTERS) {
        return false;
    }
    let parts: Vec<&str> = port_part.split(':').collect();
    match parts.len() {
        2 => is_valid_port(parts[0]) && is_valid_port(parts[1]),
        3 => {
            let ip = parts[0];
            !ip.is_empty()
                && ip.chars().all(|c| {
                    c.is_ascii_alphanumeric() || c == '.' || c == ':' || c == '[' || c == ']'
                })
                && is_valid_port(parts[1])
                && is_valid_port(parts[2])
        }
        _ => false,
    }
}

pub fn is_valid_port(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    matches!(s.parse::<u16>(), Ok(p) if p >= 1)
}

pub fn parse_volume_spec_parts(spec: &str) -> Option<(&str, &str, Option<&str>)> {
    if spec.contains(SHELL_METACHARACTERS) {
        return None;
    }
    // Support Windows drive-letter host paths (e.g. `C:\host:/container[:ro]`).
    let bytes = spec.as_bytes();
    let has_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let (host, rest) = if has_win_drive {
        let sep_offset = spec[2..].find(':')?;
        let split_at = 2 + sep_offset;
        (&spec[..split_at], &spec[split_at + 1..])
    } else {
        let sep_offset = spec.find(':')?;
        (&spec[..sep_offset], &spec[sep_offset + 1..])
    };
    let rest_parts: Vec<&str> = rest.splitn(2, ':').collect();
    let (container, opts) = match rest_parts.len() {
        1 => (rest_parts[0], None),
        2 => {
            if !matches!(
                rest_parts[1],
                "ro" | "rw" | "z" | "Z" | "ro,z" | "rw,z" | "ro,Z" | "rw,Z"
            ) {
                return None;
            }
            (rest_parts[0], Some(rest_parts[1]))
        }
        _ => return None,
    };

    if host.is_empty() || container.is_empty() || !container.starts_with('/') {
        return None;
    }

    Some((host, container, opts))
}

pub fn validate_volume_spec(spec: &str) -> bool {
    let workspace = crate::tools::workspace_root::current_path();
    validate_volume_spec_in_workspace(spec, &workspace)
}

pub(crate) fn validate_volume_spec_in_workspace(spec: &str, workspace: &std::path::Path) -> bool {
    let Some((host, _container, _opts)) = parse_volume_spec_parts(spec) else {
        return false;
    };
    is_safe_host_mount_in_workspace(host, workspace)
}

/// Check whether `host` passes the container host-directory safety blocklist
/// (system roots, daemon sockets, home/credential directories, private state).
///
/// Note: `shell_exec::validate_sandbox_mount_dir` uses this entry point for the
/// sandbox working directory (which defaults to the workspace root itself).
/// Runtime container volume/bind/device mounts (`container_run` and `compose_up`)
/// go through [`validate_volume_spec`] / `is_safe_host_mount_in_workspace`,
/// which additionally forbid mounting the workspace root itself.
pub fn is_safe_host_mount(host: &str) -> bool {
    let workspace = crate::tools::workspace_root::current_path();
    is_safe_host_mount_in_workspace_with_policy(host, &workspace, true)
}

pub(crate) fn is_safe_host_mount_in_workspace(host: &str, workspace: &std::path::Path) -> bool {
    is_safe_host_mount_in_workspace_with_policy(host, workspace, false)
}

fn is_safe_host_mount_in_workspace_with_policy(
    host: &str,
    workspace: &std::path::Path,
    allow_workspace_root: bool,
) -> bool {
    let clean = host.trim();
    if clean.is_empty() {
        return false;
    }

    // Disallow relative traversal components (both Unix `/` and Windows `\`)
    for seg in clean.split(['/', '\\']) {
        if seg == ".." {
            return false;
        }
    }

    if !host_path_is_safe(clean, workspace, false, allow_workspace_root) {
        return false;
    }
    // Judge the resolved destination unconditionally, even when canonicalization
    // preserves the caller's spelling on case-preserving APFS/NTFS volumes.
    // On macOS, `/tmp` canonicalizes to `/private/tmp`; allow that canonical
    // root only when the caller explicitly spelled `/tmp` (never `/private/tmp`
    // or a symlink pointing at `/private/tmp`).
    let spelled_is_tmp = is_spelled_tmp_root(clean);
    let root = workspace.canonicalize().unwrap_or_else(|_| {
        std::path::PathBuf::from(
            crate::safety::checker::validation::resolve_volume_host_path(".", workspace),
        )
    });
    let resolved = crate::safety::checker::validation::resolve_volume_host_path(clean, &root);
    host_path_is_safe(&resolved, &root, spelled_is_tmp, allow_workspace_root)
}

fn normalize_comparable_path_str(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    while let Some(stripped) = s.strip_suffix("/.") {
        s = stripped.to_string();
    }
    if s.len() > 1 {
        s = s.trim_end_matches('/').to_string();
    }
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        s.make_ascii_lowercase();
    }
    s
}

fn is_workspace_root_path(
    candidate: &str,
    workspace: &std::path::Path,
    workspace_canon: &std::path::Path,
) -> bool {
    let norm_cand = normalize_comparable_path_str(candidate);
    if norm_cand == "." {
        return true;
    }
    let norm_ws = normalize_comparable_path_str(&workspace.to_string_lossy());
    let norm_ws_canon = normalize_comparable_path_str(&workspace_canon.to_string_lossy());
    if (!norm_ws.is_empty() && norm_cand == norm_ws)
        || (!norm_ws_canon.is_empty() && norm_cand == norm_ws_canon)
    {
        return true;
    }
    let cand_path = std::path::Path::new(candidate);
    cand_path == workspace || cand_path == workspace_canon
}

fn is_spelled_tmp_root(path: &str) -> bool {
    let mut s = path.trim().replace('\\', "/").to_ascii_lowercase();
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s.trim_end_matches('/') == "/tmp"
}

/// The host-side blocklist on one form of a mount path (spelled or resolved).
fn host_path_is_safe(
    clean: &str,
    workspace: &std::path::Path,
    allow_canonical_private_tmp_root: bool,
    allow_workspace_root: bool,
) -> bool {
    let norm = clean.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();

    // Disallow docker/podman daemon socket mounts
    if lower.contains("docker.sock") || lower.contains("podman.sock") {
        return false;
    }

    // Disallow mounting host root `/` or tilde home paths (`~`, `~/...`, `~user`)
    if norm.starts_with('/') && norm.trim_end_matches('/').is_empty() {
        return false;
    }
    if norm.starts_with('~') {
        return false;
    }

    let mut collapsed_lower = lower.clone();
    while collapsed_lower.contains("//") {
        collapsed_lower = collapsed_lower.replace("//", "/");
    }
    let trimmed_lower = collapsed_lower.trim_end_matches('/');

    let workspace_canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let is_ws_root = is_workspace_root_path(clean, workspace, &workspace_canon);
    if !allow_workspace_root && is_ws_root {
        return false;
    }
    let clean_path = std::path::Path::new(clean);
    let in_workspace = (clean_path.starts_with(workspace)
        || clean_path.starts_with(&workspace_canon))
        && (allow_workspace_root || !is_ws_root);

    let segs: Vec<&str> = collapsed_lower
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let is_bare_user_home = norm.starts_with('/')
        && segs.len() <= 2
        && segs
            .first()
            .is_some_and(|first| matches!(*first, "home" | "users"));
    if is_bare_user_home {
        return false;
    }

    // Disallow system and user-root directories (case-insensitively).
    // Preserve the `in_workspace` carve-out only for strict subpaths under
    // `/home`, `/users`, `/var`, `/private/var`, and `/private/tmp` (never bare
    // `/private`, `/private/var`, `/private/tmp`, `/library`, `/volumes`, or `/system`).
    let is_strict_private_workspace_subpath =
        trimmed_lower.starts_with("/private/var/") || trimmed_lower.starts_with("/private/tmp/");
    for sys in [
        "/etc",
        "/private",
        "/private/etc",
        "/proc",
        "/sys",
        "/dev",
        "/boot",
        "/var",
        "/private/var",
        "/root",
        "/usr",
        "/lib",
        "/lib64",
        "/opt",
        "/run",
        "/home",
        "/users",
        "/library",
        "/library/keychains",
        "/volumes",
        "/system",
    ] {
        if trimmed_lower == sys || trimmed_lower.starts_with(&format!("{sys}/")) {
            if sys == "/private"
                && ((allow_canonical_private_tmp_root && trimmed_lower == "/private/tmp")
                    || trimmed_lower.starts_with("/private/tmp/"))
            {
                continue;
            }
            if in_workspace
                && trimmed_lower != sys
                && !is_bare_user_home
                && (matches!(sys, "/home" | "/users" | "/var" | "/private/var")
                    || (sys == "/private" && is_strict_private_workspace_subpath))
            {
                continue;
            }
            return false;
        }
    }

    // Disallow credential directories/files, `.env` variants, `secrets`, private coding-agent state,
    // selfware config, and git metadata
    for seg in &segs {
        if is_sensitive_bind_segment(seg) {
            return false;
        }
    }
    if has_multi_segment_credential_path(&segs) {
        return false;
    }

    if !is_ws_root && host_path_matches_denied_patterns(clean, workspace, &workspace_canon) {
        return false;
    }

    true
}

/// Base credential and private-state path segments refused on container volume
/// mounts across `container::validation`, `SafetyChecker`, and `YoloManager`
/// (excluding `.ssh`, which `SafetyChecker` maps to `ContainerSshMount`, and
/// `.env*` / `secrets`, which apply only to host binds rather than colon-less
/// anonymous container volumes).
pub(crate) fn is_base_volume_credential_segment(seg_lower: &str) -> bool {
    matches!(
        seg_lower,
        ".aws"
            | ".gnupg"
            | ".git"
            | ".selfware"
            | ".kube"
            | ".docker"
            | ".azure"
            | ".claude"
            | ".codex"
            | ".agents"
            | ".qwen"
            | ".superpowers"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
    )
}

pub(crate) fn is_host_bind_env_or_secrets_segment(seg_lower: &str) -> bool {
    seg_lower == ".env"
        || seg_lower == "secrets"
        || seg_lower.starts_with(".env.")
        || seg_lower.ends_with(".env")
}

pub(crate) fn has_multi_segment_credential_path(segs_lower: &[&str]) -> bool {
    let mut prev: Option<&str> = None;
    for &seg in segs_lower {
        if seg == "." || seg == "~" {
            continue;
        }
        if let Some(p) = prev {
            if (p == ".config" && seg == "gcloud") || (p == "library" && seg == "keychains") {
                return true;
            }
        }
        prev = Some(seg);
    }
    false
}

fn is_sensitive_bind_segment(seg_lower: &str) -> bool {
    seg_lower == ".ssh"
        || is_base_volume_credential_segment(seg_lower)
        || is_host_bind_env_or_secrets_segment(seg_lower)
}

pub(crate) fn path_matches_denied_patterns(
    raw_path: &str,
    workspace: &std::path::Path,
    workspace_canon: &std::path::Path,
    denied_paths: &[String],
) -> bool {
    if denied_paths.is_empty() {
        return false;
    }
    let clean_fwd = raw_path
        .trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    if clean_fwd.is_empty() || clean_fwd == "." {
        return false;
    }
    let stripped_dot = clean_fwd.trim_start_matches("./");
    let p = std::path::Path::new(raw_path.trim());
    let rel_ws = p
        .strip_prefix(workspace_canon)
        .ok()
        .or_else(|| p.strip_prefix(workspace).ok())
        .map(|r| r.to_string_lossy().into_owned());

    let mut candidates = vec![
        crate::safety::checker::to_glob_form(&clean_fwd),
        crate::safety::checker::to_glob_form(stripped_dot),
    ];
    if let Some(rel) = rel_ws {
        let rel_glob = crate::safety::checker::to_glob_form(&rel);
        if !rel_glob.is_empty() && !candidates.contains(&rel_glob) {
            candidates.push(rel_glob);
        }
    }

    for pat in denied_paths {
        let Ok(glob_pat) = glob::Pattern::new(&crate::safety::checker::to_glob_form(pat)) else {
            continue;
        };
        for cand in &candidates {
            if glob_pat.matches_with(cand, crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS) {
                return true;
            }
            if !pat.contains('/') && !pat.contains('\\') {
                let base = cand.rsplit('/').next().unwrap_or(cand.as_str());
                if !base.is_empty()
                    && glob_pat
                        .matches_with(base, crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn host_path_matches_denied_patterns(
    clean: &str,
    workspace: &std::path::Path,
    workspace_canon: &std::path::Path,
) -> bool {
    let safety = crate::tools::file::resolve_safety_config(None);
    path_matches_denied_patterns(clean, workspace, workspace_canon, &safety.denied_paths)
}

/// A docker/podman memory size: digits with an optional single-letter unit
/// (b/k/m/g). Rejecting anything else keeps the value from being mistaken for a
/// flag when passed as an argument to the runtime.
pub fn is_valid_memory(spec: &str) -> bool {
    if spec.is_empty() {
        return false;
    }
    let split = spec
        .char_indices()
        .find(|(_, c)| c.is_ascii_alphabetic())
        .map(|(i, _)| i)
        .unwrap_or(spec.len());
    let (num, unit) = spec.split_at(split);
    !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit())
        && matches!(unit, "" | "b" | "k" | "m" | "g" | "B" | "K" | "M" | "G")
}

/// A user spec for `--user`: a `uid`, `uid:gid`, or `name[:group]`. Conservative
/// charset, and never begins with '-' so it cannot be read as a flag.
pub fn is_valid_user(spec: &str) -> bool {
    !spec.is_empty()
        && !spec.starts_with('-')
        && spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-'))
}

const PRIVATE_DISCOVERY_NAMES: &[&str] = &[
    ".git",
    ".selfware",
    ".claude",
    ".codex",
    ".agents",
    ".qwen",
    ".superpowers",
];

fn normalize_escaped_dots(input: &str) -> String {
    input
        .replace("\\x2e", ".")
        .replace("\\x2E", ".")
        .replace("\\056", ".")
        .replace("\\u002e", ".")
        .replace("\\u002E", ".")
}

/// Return the matched private discovery directory name if `arg` (including
/// interpreter payloads such as `python -c "open('.claude/x')"` or shell
/// strings) references any private discovery component.
pub fn command_arg_references_private_discovery(arg: &str) -> Option<&'static str> {
    let check_one = |s: &str| -> Option<&'static str> {
        let norm = normalize_escaped_dots(s);
        for tok in norm.split([
            '/', '\\', ' ', '\t', '\n', '\r', '\'', '"', '`', '(', ')', '[', ']', '{', '}', ',',
            ';', '=', ':',
        ]) {
            if tok.is_empty() {
                continue;
            }
            for &priv_name in PRIVATE_DISCOVERY_NAMES {
                if tok.eq_ignore_ascii_case(priv_name) {
                    return Some(priv_name);
                }
            }
        }
        None
    };

    if let Some(hit) = check_one(arg) {
        return Some(hit);
    }
    if let Ok(decoded) = crate::safety::checker::validation::decode_shell_dollar_quotes(arg) {
        if let Some(hit) = check_one(&decoded) {
            return Some(hit);
        }
    }
    None
}

fn is_maskable_private_entry_name(name: &std::ffi::OsStr) -> bool {
    if crate::safety::source_context::is_private_discovery_dir_name(name) {
        return true;
    }
    let Some(s) = name.to_str() else {
        return false;
    };
    let lower = s.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".ssh"
            | ".aws"
            | ".gnupg"
            | ".kube"
            | ".docker"
            | ".azure"
            | ".env"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
            | "secrets"
    ) || lower.starts_with(".env.")
        || lower.ends_with(".env")
}

fn path_has_maskable_private_component(path: &std::path::Path) -> bool {
    path.components().any(|c| match c {
        std::path::Component::Normal(name) => is_maskable_private_entry_name(name),
        _ => false,
    })
}

/// Enumerate existing private discovery and credential entries (`.git`, `.selfware`,
/// `.claude`, `.codex`, `.agents`, `.qwen`, `.superpowers`, `.ssh`, `.aws`,
/// `.gnupg`, `.kube`, `.docker`, `.azure`, `.env*`, `*.env`, `secrets`) inside `host_dir`
/// as `(relative_forward_slash_path, is_dir)` pairs, pruning recursion at each
/// matched directory so large `.git/objects` trees are never traversed.
///
/// Fails closed (`Err`) on any filesystem or `WalkDir` traversal error, or when
/// the mount root itself is a maskable private/credential file or directory, so a
/// bind mount is never allowed with an unmasked sensitive root or incomplete masks.
pub fn existing_private_discovery_subpaths(
    host_dir: &std::path::Path,
) -> anyhow::Result<Vec<(String, bool)>> {
    if path_has_maskable_private_component(host_dir)
        || std::fs::canonicalize(host_dir)
            .ok()
            .is_some_and(|canon| path_has_maskable_private_component(&canon))
    {
        anyhow::bail!(
            "Refusing bind-mount source '{}' whose root targets a private or credential path",
            host_dir.display()
        );
    }
    let smeta = match std::fs::symlink_metadata(host_dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            anyhow::bail!(
                "Failed to inspect bind-mount source '{}' while enumerating private subpaths: {}",
                host_dir.display(),
                err
            );
        }
    };
    if smeta.file_type().is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if smeta.nlink() != 1 {
                anyhow::bail!(
                    "Refusing single-file bind-mount source '{}' with hardlink count {} (expected 1)",
                    host_dir.display(),
                    smeta.nlink()
                );
            }
        }
        return Ok(Vec::new());
    }
    if smeta.file_type().is_symlink() {
        match std::fs::metadata(host_dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) if meta.is_file() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 {
                        anyhow::bail!(
                            "Refusing single-file bind-mount source '{}' with hardlink count {} (expected 1)",
                            host_dir.display(),
                            meta.nlink()
                        );
                    }
                }
                return Ok(Vec::new());
            }
            Ok(_) => return Ok(Vec::new()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => {
                anyhow::bail!(
                    "Failed to inspect bind-mount target '{}' while enumerating private subpaths: {}",
                    host_dir.display(),
                    err
                );
            }
        }
    } else if !smeta.is_dir() {
        return Ok(Vec::new());
    }
    let mut found: Vec<(String, bool)> = Vec::new();
    let mut it = walkdir::WalkDir::new(host_dir)
        .follow_links(false)
        .into_iter();
    while let Some(res) = it.next() {
        let entry = res.map_err(|err| {
            anyhow::anyhow!(
                "Failed to enumerate bind-mount source '{}' for private subpath masking: {}",
                host_dir.display(),
                err
            )
        })?;
        if entry.depth() == 0 {
            continue;
        }
        let mask_multi = entry
            .path()
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|p| p.to_str())
            .zip(entry.file_name().to_str())
            .is_some_and(|(parent, child)| {
                (parent.eq_ignore_ascii_case(".config") && child.eq_ignore_ascii_case("gcloud"))
                    || (parent.eq_ignore_ascii_case("library")
                        && child.eq_ignore_ascii_case("keychains"))
            });
        let mask_private = is_maskable_private_entry_name(entry.file_name()) || mask_multi;
        #[cfg(unix)]
        let mut mask_hardlink = false;
        #[cfg(not(unix))]
        let mask_hardlink = false;
        if !mask_private && entry.file_type().is_file() {
            let entry_meta = std::fs::symlink_metadata(entry.path()).map_err(|err| {
                anyhow::anyhow!(
                    "Failed to inspect bind-mount entry '{}' while checking hardlinks: {}",
                    entry.path().display(),
                    err
                )
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if entry_meta.is_file() && entry_meta.nlink() != 1 {
                    mask_hardlink = true;
                }
            }
            #[cfg(not(unix))]
            let _ = entry_meta;
        }
        if mask_private || mask_hardlink {
            if let Ok(rel) = entry.path().strip_prefix(host_dir) {
                let rel_slash = rel
                    .components()
                    .filter_map(|c| match c {
                        std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                if !rel_slash.is_empty() {
                    let is_dir = !mask_hardlink
                        && (entry.file_type().is_dir()
                            || (entry.file_type().is_symlink() && entry.path().is_dir()));
                    found.push((rel_slash, is_dir));
                }
            }
            if mask_private && entry.file_type().is_dir() {
                it.skip_current_dir();
            }
        }
    }
    Ok(found)
}

pub const DEFAULT_COMPOSE_FILENAMES: &[&str] = &[
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];

const DEFAULT_COMPOSE_OVERRIDES: &[&str] = &[
    "compose.override.yaml",
    "compose.override.yml",
    "docker-compose.override.yml",
    "docker-compose.override.yaml",
];

#[derive(Debug, Clone)]
pub struct ValidatedComposeBindMount {
    pub service: String,
    pub host_path: std::path::PathBuf,
    pub target: String,
    pub is_hook_mount: bool,
}

#[derive(Debug, Clone)]
pub struct ValidatedComposeBuild {
    pub service: String,
    pub context_dir: std::path::PathBuf,
    pub dockerfile: Option<std::path::PathBuf>,
    pub has_inline_dockerfile: bool,
    pub additional_contexts: Vec<(String, std::path::PathBuf)>,
}

#[derive(Debug, Clone)]
pub struct ValidatedComposeProject {
    pub project_dir: std::path::PathBuf,
    pub primary_file: std::path::PathBuf,
    pub extra_files: Vec<std::path::PathBuf>,
    pub root_services: std::collections::BTreeSet<String>,
    pub bind_mounts: Vec<ValidatedComposeBindMount>,
    pub builds: Vec<ValidatedComposeBuild>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeFileRole {
    Root,
    Included,
    ExtendedTemplate,
}

#[derive(Debug, Clone)]
struct ComposeExtendsRef {
    source_file: std::path::PathBuf,
    target_file: Option<std::path::PathBuf>,
    target_service: String,
}

#[derive(Debug, Clone, Default)]
struct RawComposeServiceEntry {
    file_dir: std::path::PathBuf,
    extends: Option<ComposeExtendsRef>,
    raw_build: Option<serde_yaml::Value>,
    bind_mounts: Vec<ValidatedComposeBindMount>,
    named_volume_mounts: Vec<(String, String, bool)>,
}

#[derive(Debug, Clone, Default)]
struct ParsedComposeFileData {
    validated_project_dirs: std::collections::HashSet<std::path::PathBuf>,
    declared_named_volumes: std::collections::HashSet<String>,
    named_volume_devices: std::collections::HashMap<String, std::path::PathBuf>,
    services: Vec<(String, RawComposeServiceEntry)>,
}

#[derive(Debug, Clone, Default)]
struct MergedRootServiceSpec {
    defining_files: Vec<std::path::PathBuf>,
    extends: Option<ComposeExtendsRef>,
    raw_builds: Vec<(std::path::PathBuf, serde_yaml::Value)>,
    bind_mounts: Vec<ValidatedComposeBindMount>,
    named_volume_mounts: Vec<(String, String, bool)>,
}

#[derive(Debug, Clone, Default)]
struct ResolvedComposeService {
    build: Option<ValidatedComposeBuild>,
    bind_mounts: Vec<ValidatedComposeBindMount>,
    named_volume_mounts: Vec<(String, String, bool)>,
}

#[derive(Default)]
struct ComposeValidationState {
    parsed_files: std::collections::HashMap<std::path::PathBuf, ParsedComposeFileData>,
    parsing_in_progress: std::collections::HashSet<(std::path::PathBuf, std::path::PathBuf)>,
    include_stack: Vec<std::path::PathBuf>,
    project_files_order: Vec<(std::path::PathBuf, ComposeFileRole)>,
    declared_named_volumes: std::collections::HashSet<String>,
    named_volume_devices: std::collections::HashMap<String, std::path::PathBuf>,
}

pub fn has_default_compose_file(project_dir: &std::path::Path) -> bool {
    DEFAULT_COMPOSE_FILENAMES
        .iter()
        .any(|name| project_dir.join(name).exists())
}

fn workspace_rel_sensitive_segment(
    candidate: &std::path::Path,
    workspace: &std::path::Path,
    ws_canon: &std::path::Path,
) -> Option<String> {
    let rel = candidate
        .strip_prefix(ws_canon)
        .ok()
        .or_else(|| candidate.strip_prefix(workspace).ok())?;
    let mut segs_lower = Vec::new();
    for comp in rel.components() {
        if let std::path::Component::Normal(os) = comp {
            let lower = os.to_string_lossy().to_ascii_lowercase();
            if is_sensitive_bind_segment(&lower) {
                return Some(lower);
            }
            segs_lower.push(lower);
        }
    }
    if !segs_lower.is_empty() {
        let joined_lower = segs_lower.join("/");
        for multi in [".config/gcloud", "library/keychains"] {
            if joined_lower == multi
                || joined_lower.starts_with(&format!("{multi}/"))
                || joined_lower.ends_with(&format!("/{multi}"))
                || joined_lower.contains(&format!("/{multi}/"))
            {
                return Some(multi.to_string());
            }
        }
    }
    None
}

fn validate_workspace_compose_ref(
    raw_ref: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    label: &str,
    must_exist: bool,
    check_denied_patterns: bool,
) -> anyhow::Result<std::path::PathBuf> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        anyhow::bail!("compose {label} path must not be empty");
    }
    if trimmed.contains('$') || trimmed.contains('\0') {
        anyhow::bail!(
            "compose {label} '{trimmed}' uses unsupported variable interpolation or null bytes"
        );
    }
    if trimmed.contains("://") || trimmed.starts_with("git@") || trimmed.starts_with('~') {
        anyhow::bail!("compose {label} '{trimmed}' must be a local workspace path");
    }
    let joined = if std::path::Path::new(trimmed).is_absolute() {
        std::path::PathBuf::from(trimmed)
    } else {
        base_dir.join(trimmed)
    };
    if crate::safety::source_context::path_contains_private_discovery_state(&joined) {
        anyhow::bail!(
            "compose {label} '{}' targets a private discovery directory",
            joined.display()
        );
    }
    let ws_canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let lexical = crate::safety::lexical_normalize_path(&joined);
    if !lexical.starts_with(&ws_canon) && !lexical.starts_with(workspace) {
        anyhow::bail!(
            "compose {label} '{}' escapes workspace '{}'",
            joined.display(),
            ws_canon.display()
        );
    }
    if let Some(seg) = workspace_rel_sensitive_segment(&lexical, workspace, &ws_canon) {
        anyhow::bail!(
            "compose {label} '{}' targets sensitive or credential path segment '{seg}'",
            joined.display()
        );
    }

    if let Ok(smeta) = std::fs::symlink_metadata(&joined) {
        if smeta.file_type().is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if smeta.nlink() != 1 {
                    anyhow::bail!(
                        "compose {label} '{}' has hardlink count {} (expected 1)",
                        joined.display(),
                        smeta.nlink()
                    );
                }
            }
        } else if smeta.file_type().is_symlink() {
            match std::fs::metadata(&joined) {
                Ok(tmeta) => {
                    if tmeta.is_file() {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::MetadataExt;
                            if tmeta.nlink() != 1 {
                                anyhow::bail!(
                                    "compose {label} '{}' target has hardlink count {} (expected 1)",
                                    joined.display(),
                                    tmeta.nlink()
                                );
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    anyhow::bail!(
                        "compose {label} '{}' is a dangling symlink",
                        joined.display()
                    );
                }
                Err(e) => {
                    anyhow::bail!(
                        "compose {label} '{}' symlink target cannot be inspected: {e}",
                        joined.display()
                    );
                }
            }
        }
    }

    let resolved = if joined.exists() {
        let canon = joined.canonicalize().map_err(|e| {
            anyhow::anyhow!(
                "compose {label} '{}' cannot be resolved: {e}",
                joined.display()
            )
        })?;
        if !canon.starts_with(&ws_canon) {
            anyhow::bail!(
                "compose {label} '{}' resolves outside workspace '{}'",
                joined.display(),
                ws_canon.display()
            );
        }
        if crate::safety::source_context::path_contains_private_discovery_state(&canon) {
            anyhow::bail!(
                "compose {label} '{}' resolves into a private discovery directory",
                canon.display()
            );
        }
        if let Some(seg) = workspace_rel_sensitive_segment(&canon, workspace, &ws_canon) {
            anyhow::bail!(
                "compose {label} '{}' resolves into sensitive or credential path segment '{seg}'",
                canon.display()
            );
        }
        canon
    } else if must_exist {
        anyhow::bail!("compose {label} '{}' does not exist", joined.display());
    } else {
        // Check nearest existing ancestor for symlink escape or sensitive directory target
        let mut anc = joined.parent();
        while let Some(p) = anc {
            if p.exists() {
                let canon_anc = p.canonicalize().map_err(|e| {
                    anyhow::anyhow!("compose {label} '{}' parent error: {e}", joined.display())
                })?;
                if !canon_anc.starts_with(&ws_canon) {
                    anyhow::bail!(
                        "compose {label} '{}' resolves outside workspace '{}'",
                        joined.display(),
                        ws_canon.display()
                    );
                }
                if crate::safety::source_context::path_contains_private_discovery_state(&canon_anc)
                {
                    anyhow::bail!(
                        "compose {label} '{}' resolves into a private discovery directory",
                        canon_anc.display()
                    );
                }
                if let Some(seg) = workspace_rel_sensitive_segment(&canon_anc, workspace, &ws_canon)
                {
                    anyhow::bail!(
                        "compose {label} '{}' resolves into sensitive or credential path segment '{seg}'",
                        canon_anc.display()
                    );
                }
                break;
            }
            anc = p.parent();
        }
        lexical.clone()
    };

    if check_denied_patterns {
        let safety = crate::tools::file::resolve_safety_config(None);
        for candidate_path in [&lexical, &resolved] {
            if path_matches_denied_patterns(
                &candidate_path.to_string_lossy(),
                workspace,
                &ws_canon,
                &safety.denied_paths,
            ) {
                anyhow::bail!(
                    "compose {label} '{}' matches denied path pattern",
                    candidate_path.display()
                );
            }
        }
    }

    Ok(resolved)
}

/// Validate a compose YAML file reference (`-f`, default compose/override,
/// `include`, `extends.file`), refusing any symlinked compose file or
/// intermediate symlink directory inside the workspace/base directory so the
/// CLI can never resolve relative paths from a symlink's parent directory.
fn validate_workspace_compose_file_ref(
    raw_ref: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    label: &str,
) -> anyhow::Result<std::path::PathBuf> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        anyhow::bail!("compose {label} path must not be empty");
    }
    if trimmed.contains('$') || trimmed.contains('\0') {
        anyhow::bail!(
            "compose {label} '{trimmed}' uses unsupported variable interpolation or null bytes"
        );
    }
    if trimmed.contains("://") || trimmed.starts_with("git@") || trimmed.starts_with('~') {
        anyhow::bail!("compose {label} '{trimmed}' must be a local workspace path");
    }
    let joined = if std::path::Path::new(trimmed).is_absolute() {
        std::path::PathBuf::from(trimmed)
    } else {
        base_dir.join(trimmed)
    };
    if let Ok(smeta) = std::fs::symlink_metadata(&joined) {
        if smeta.file_type().is_symlink() {
            anyhow::bail!(
                "compose {label} '{}' is a symlink, which is refused",
                joined.display()
            );
        }
    }
    let ws_canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let base_canon = base_dir
        .canonicalize()
        .unwrap_or_else(|_| base_dir.to_path_buf());
    let mut cur_anc = joined.as_path();
    loop {
        if cur_anc == base_dir
            || cur_anc == base_canon
            || cur_anc == workspace
            || cur_anc == ws_canon
        {
            break;
        }
        if let Ok(ameta) = std::fs::symlink_metadata(cur_anc) {
            if ameta.file_type().is_symlink() {
                anyhow::bail!(
                    "compose {label} '{}' traverses symlink '{}', which is refused",
                    joined.display(),
                    cur_anc.display()
                );
            }
        }
        let Some(parent) = cur_anc.parent() else {
            break;
        };
        if parent == cur_anc || parent.as_os_str().is_empty() {
            break;
        }
        cur_anc = parent;
    }
    validate_workspace_compose_ref(raw_ref, base_dir, workspace, label, true, true)
}

fn reject_implicit_include_dotenv(
    inc_proj_dir: &std::path::Path,
    workspace: &std::path::Path,
) -> anyhow::Result<()> {
    let implicit_env = inc_proj_dir.join(".env");
    if std::fs::symlink_metadata(&implicit_env).is_ok() {
        validate_workspace_compose_ref(
            ".env",
            inc_proj_dir,
            workspace,
            "include implicit .env",
            false,
            true,
        )?;
        anyhow::bail!(
            "compose include `project_directory` '{}' contains an implicit `.env` file, which is blocked",
            inc_proj_dir.display()
        );
    }
    Ok(())
}

fn is_plain_named_volume(source: &str) -> bool {
    !source.is_empty()
        && !source.starts_with('.')
        && !source.starts_with('/')
        && !source.starts_with('~')
        && !source.contains('/')
        && !source.contains('\\')
        && !source.contains(':')
        && source
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn yaml_scalar_str(v: &serde_yaml::Value) -> Option<String> {
    match v {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Parse and validate a Docker/Podman Compose project (`compose_up` and raw
/// shell `docker compose up`), recursively inspecting `include` and
/// `extends.file` targets. Fails closed if the compose file is missing or
/// invalid, or if any volume, bind mount, device, `privileged`, host namespace,
/// `env_file`, `build`, `include`, or `extends` violates workspace safety.
pub fn validate_compose_project(
    project_dir: &std::path::Path,
    explicit_file: Option<&str>,
    workspace: &std::path::Path,
) -> anyhow::Result<ValidatedComposeProject> {
    match explicit_file {
        Some(f) => validate_compose_project_files(project_dir, &[f], workspace),
        None => validate_compose_project_files(project_dir, &[], workspace),
    }
}

/// Validate a Compose project across one or more explicit `-f` files (or default
/// project files when `explicit_files` is empty), resolving every relative host
/// path against `project_dir` in Compose merge order.
pub fn validate_compose_project_files(
    project_dir: &std::path::Path,
    explicit_files: &[&str],
    workspace: &std::path::Path,
) -> anyhow::Result<ValidatedComposeProject> {
    let ws_canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let project_canon = validate_workspace_compose_ref(
        &project_dir.to_string_lossy(),
        workspace,
        workspace,
        "project directory",
        true,
        false,
    )?;
    if !project_canon.is_dir() {
        anyhow::bail!(
            "compose project path '{}' is not a directory",
            project_canon.display()
        );
    }

    // Refuse symlinked (live or dangling), non-regular, or multiply-hardlinked
    // implicit `.env` at the top-level project directory so Compose cannot
    // silently follow a symlink or hardlink into sensitive host files.
    let top_dotenv = project_canon.join(".env");
    if let Ok(env_meta) = std::fs::symlink_metadata(&top_dotenv) {
        if env_meta.file_type().is_symlink() {
            anyhow::bail!(
                "compose project directory '{}' contains a symlinked `.env`, which is refused",
                project_canon.display()
            );
        }
        if !env_meta.file_type().is_file() {
            anyhow::bail!(
                "compose project directory '{}' contains a non-regular `.env`, which is refused",
                project_canon.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if env_meta.nlink() != 1 {
                anyhow::bail!(
                    "compose implicit .env '{}' has hardlink count {} (expected 1)",
                    top_dotenv.display(),
                    env_meta.nlink()
                );
            }
        }
    }

    let (primary_file, extra_files) = if let Some((first_f, rest_f)) = explicit_files.split_first()
    {
        if first_f.trim_start().starts_with('-') {
            anyhow::bail!("compose file '{first_f}' must not start with '-'");
        }
        let primary =
            validate_workspace_compose_file_ref(first_f, &project_canon, &ws_canon, "file")?;
        let mut extras = Vec::with_capacity(rest_f.len());
        for over_f in rest_f {
            if over_f.trim_start().starts_with('-') {
                anyhow::bail!("compose file '{over_f}' must not start with '-'");
            }
            let over_path = validate_workspace_compose_file_ref(
                over_f,
                &project_canon,
                &ws_canon,
                "override file",
            )?;
            extras.push(over_path);
        }
        (primary, extras)
    } else {
        let Some(found_name) = DEFAULT_COMPOSE_FILENAMES
            .iter()
            .copied()
            .find(|name| std::fs::symlink_metadata(project_canon.join(name)).is_ok())
        else {
            anyhow::bail!(
                "No compose file found in {} (expected one of: {})",
                project_canon.display(),
                DEFAULT_COMPOSE_FILENAMES.join(", ")
            );
        };
        let primary =
            validate_workspace_compose_file_ref(found_name, &project_canon, &ws_canon, "file")?;
        let mut extras = Vec::new();
        for over_name in DEFAULT_COMPOSE_OVERRIDES {
            if std::fs::symlink_metadata(project_canon.join(over_name)).is_ok() {
                let over_path = validate_workspace_compose_file_ref(
                    over_name,
                    &project_canon,
                    &ws_canon,
                    "override file",
                )?;
                extras.push(over_path);
            }
        }
        (primary, extras)
    };

    let mut state = ComposeValidationState::default();
    validate_compose_file_recursive(
        &primary_file,
        &project_canon,
        &ws_canon,
        0,
        ComposeFileRole::Root,
        &mut state,
    )?;
    for extra in &extra_files {
        validate_compose_file_recursive(
            extra,
            &project_canon,
            &ws_canon,
            0,
            ComposeFileRole::Root,
            &mut state,
        )?;
    }

    // Collect all top-level named volumes and bind-backed `driver_opts.device`
    // declarations across the root compose project (`primary_file`, `extra_files`,
    // and any `include` files).
    let mut project_file_set = std::collections::HashSet::new();
    for (proj_file, _role) in &state.project_files_order {
        project_file_set.insert(proj_file.clone());
        if let Some(file_data) = state.parsed_files.get(proj_file) {
            state
                .declared_named_volumes
                .extend(file_data.declared_named_volumes.iter().cloned());
            for (vol_name, dev_path) in &file_data.named_volume_devices {
                state
                    .named_volume_devices
                    .insert(vol_name.clone(), dev_path.clone());
            }
        }
    }

    // Validate template-only (`extends.file`) files for `extends` cycles / missing
    // targets and undeclared named volumes so malformed templates fail closed too.
    for (file_path, file_data) in &state.parsed_files {
        if project_file_set.contains(file_path) {
            continue;
        }
        for (svc_name, entry) in &file_data.services {
            for (vol_name, _, is_hook_mount) in &entry.named_volume_mounts {
                if !file_data.declared_named_volumes.contains(vol_name)
                    && !state.declared_named_volumes.contains(vol_name)
                {
                    anyhow::bail!(
                        "compose service '{svc_name}' in '{}' volume source '{vol_name}' is not a declared top-level named volume",
                        file_path.display()
                    );
                }
                if *is_hook_mount {
                    if let Some(host_path) = file_data
                        .named_volume_devices
                        .get(vol_name)
                        .or_else(|| state.named_volume_devices.get(vol_name))
                    {
                        if !existing_private_discovery_subpaths(host_path)?.is_empty() {
                            anyhow::bail!(
                                "compose service '{svc_name}' in '{}' hook volume '{vol_name}' mounts '{}' containing private discovery, credential, or multiply-hardlinked subpaths; mount on `services.{svc_name}.volumes` instead",
                                file_path.display(),
                                host_path.display()
                            );
                        }
                    }
                }
            }
            let mut visiting = std::collections::HashSet::new();
            let _ = resolve_file_compose_service(
                file_path,
                svc_name,
                &ws_canon,
                &state,
                &mut visiting,
            )?;
        }
    }

    // Merge root project services across `project_files_order` in Compose file order,
    // then resolve all `extends` chains (same-file, override-file, and `extends.file`)
    // onto the active top-level root services only.
    let mut root_specs: Vec<(String, MergedRootServiceSpec)> = Vec::new();
    for (proj_file, _role) in &state.project_files_order {
        let Some(file_data) = state.parsed_files.get(proj_file) else {
            continue;
        };
        for (svc_name, entry) in &file_data.services {
            let spec = if let Some((_, existing)) =
                root_specs.iter_mut().find(|(name, _)| name == svc_name)
            {
                existing
            } else {
                root_specs.push((svc_name.clone(), MergedRootServiceSpec::default()));
                &mut root_specs.last_mut().expect("just pushed").1
            };
            if !spec.defining_files.contains(proj_file) {
                spec.defining_files.push(proj_file.clone());
            }
            if let Some(ref ext) = entry.extends {
                spec.extends = Some(ext.clone());
            }
            if let Some(ref raw_build) = entry.raw_build {
                spec.raw_builds
                    .push((entry.file_dir.clone(), raw_build.clone()));
            }
            for bm in &entry.bind_mounts {
                push_unique_bind_mount(
                    &mut spec.bind_mounts,
                    svc_name,
                    &bm.host_path,
                    &bm.target,
                    bm.is_hook_mount,
                );
            }
            for (vol_name, target, is_hook_mount) in &entry.named_volume_mounts {
                push_unique_named_mount(
                    &mut spec.named_volume_mounts,
                    vol_name,
                    target,
                    *is_hook_mount,
                );
            }
        }
    }

    let mut root_services = std::collections::BTreeSet::new();
    let mut bind_mounts = Vec::new();
    let mut builds = Vec::new();

    for (svc_name, _) in &root_specs {
        root_services.insert(svc_name.clone());
        let mut visiting = std::collections::HashSet::new();
        let mut resolved =
            resolve_root_compose_service(svc_name, &ws_canon, &state, &root_specs, &mut visiting)?;

        for (vol_name, target, is_hook_mount) in &resolved.named_volume_mounts {
            if !state.declared_named_volumes.contains(vol_name) {
                anyhow::bail!(
                    "compose service '{svc_name}' volume source '{vol_name}' is not a declared top-level named volume"
                );
            }
            if let Some(host_path) = state.named_volume_devices.get(vol_name) {
                push_unique_bind_mount(
                    &mut resolved.bind_mounts,
                    svc_name,
                    host_path,
                    target,
                    *is_hook_mount,
                );
            }
        }

        for bm in &resolved.bind_mounts {
            if bm.is_hook_mount && !existing_private_discovery_subpaths(&bm.host_path)?.is_empty() {
                anyhow::bail!(
                    "compose service '{svc_name}' lifecycle hook volume mounts '{}' containing private discovery, credential, or multiply-hardlinked subpaths; declare the volume on `services.{svc_name}.volumes` instead so service-level mask overrides apply",
                    bm.host_path.display()
                );
            }
        }

        bind_mounts.extend(resolved.bind_mounts);
        if let Some(build) = resolved.build {
            builds.push(build);
        }
    }

    Ok(ValidatedComposeProject {
        project_dir: project_canon,
        primary_file,
        extra_files,
        root_services,
        bind_mounts,
        builds,
    })
}

fn push_unique_bind_mount(
    list: &mut Vec<ValidatedComposeBindMount>,
    service: &str,
    host_path: &std::path::Path,
    target: &str,
    is_hook_mount: bool,
) {
    if let Some(existing) = list
        .iter_mut()
        .find(|m| m.service == service && m.host_path == host_path && m.target == target)
    {
        existing.is_hook_mount |= is_hook_mount;
    } else {
        list.push(ValidatedComposeBindMount {
            service: service.to_string(),
            host_path: host_path.to_path_buf(),
            target: target.to_string(),
            is_hook_mount,
        });
    }
}

fn push_unique_named_mount(
    list: &mut Vec<(String, String, bool)>,
    vol_name: &str,
    target: &str,
    is_hook_mount: bool,
) {
    if let Some(existing) = list
        .iter_mut()
        .find(|(v, t, _)| v == vol_name && t == target)
    {
        existing.2 |= is_hook_mount;
    } else {
        list.push((vol_name.to_string(), target.to_string(), is_hook_mount));
    }
}

fn resolve_root_compose_service(
    svc_name: &str,
    workspace: &std::path::Path,
    state: &ComposeValidationState,
    root_specs: &[(String, MergedRootServiceSpec)],
    visiting: &mut std::collections::HashSet<(std::path::PathBuf, String)>,
) -> anyhow::Result<ResolvedComposeService> {
    let Some((_, spec)) = root_specs.iter().find(|(name, _)| name == svc_name) else {
        anyhow::bail!("compose `extends` target service '{svc_name}' is not defined in project");
    };
    for def_file in &spec.defining_files {
        if !visiting.insert((def_file.clone(), svc_name.to_string())) {
            anyhow::bail!("compose `extends` cycle detected involving service '{svc_name}'");
        }
    }

    let mut resolved = if let Some(ref ext) = spec.extends {
        let mut base = if let Some(ref target_file) = ext.target_file {
            resolve_file_compose_service(
                target_file,
                &ext.target_service,
                workspace,
                state,
                visiting,
            )?
        } else if root_specs
            .iter()
            .any(|(name, _)| name == &ext.target_service)
        {
            resolve_root_compose_service(
                &ext.target_service,
                workspace,
                state,
                root_specs,
                visiting,
            )?
        } else {
            resolve_file_compose_service(
                &ext.source_file,
                &ext.target_service,
                workspace,
                state,
                visiting,
            )?
        };
        if let Some(ref mut b) = base.build {
            b.service = svc_name.to_string();
        }
        for bm in &mut base.bind_mounts {
            bm.service = svc_name.to_string();
        }
        base
    } else {
        ResolvedComposeService::default()
    };

    for (file_dir, raw_build) in &spec.raw_builds {
        let merged_build = validate_compose_build_value(
            raw_build,
            svc_name,
            file_dir,
            workspace,
            resolved.build.as_ref(),
        )?;
        resolved.build = Some(merged_build);
    }
    for bm in &spec.bind_mounts {
        push_unique_bind_mount(
            &mut resolved.bind_mounts,
            svc_name,
            &bm.host_path,
            &bm.target,
            bm.is_hook_mount,
        );
    }
    for (vol_name, target, is_hook_mount) in &spec.named_volume_mounts {
        push_unique_named_mount(
            &mut resolved.named_volume_mounts,
            vol_name,
            target,
            *is_hook_mount,
        );
    }

    for def_file in &spec.defining_files {
        visiting.remove(&(def_file.clone(), svc_name.to_string()));
    }
    Ok(resolved)
}

fn resolve_file_compose_service(
    file_path: &std::path::Path,
    svc_name: &str,
    workspace: &std::path::Path,
    state: &ComposeValidationState,
    visiting: &mut std::collections::HashSet<(std::path::PathBuf, String)>,
) -> anyhow::Result<ResolvedComposeService> {
    let key = (file_path.to_path_buf(), svc_name.to_string());
    if !visiting.insert(key.clone()) {
        anyhow::bail!(
            "compose `extends` cycle detected involving service '{svc_name}' in '{}'",
            file_path.display()
        );
    }
    let Some(file_data) = state.parsed_files.get(file_path) else {
        anyhow::bail!(
            "compose `extends` target file '{}' was not loaded",
            file_path.display()
        );
    };
    let Some((_, entry)) = file_data.services.iter().find(|(name, _)| name == svc_name) else {
        anyhow::bail!(
            "compose `extends` target service '{svc_name}' not found in '{}'",
            file_path.display()
        );
    };

    let mut resolved = if let Some(ref ext) = entry.extends {
        let next_file = ext.target_file.as_deref().unwrap_or(file_path);
        let mut base = resolve_file_compose_service(
            next_file,
            &ext.target_service,
            workspace,
            state,
            visiting,
        )?;
        if let Some(ref mut b) = base.build {
            b.service = svc_name.to_string();
        }
        for bm in &mut base.bind_mounts {
            bm.service = svc_name.to_string();
        }
        base
    } else {
        ResolvedComposeService::default()
    };

    if let Some(ref raw_build) = entry.raw_build {
        let merged_build = validate_compose_build_value(
            raw_build,
            svc_name,
            &entry.file_dir,
            workspace,
            resolved.build.as_ref(),
        )?;
        resolved.build = Some(merged_build);
    }
    for bm in &entry.bind_mounts {
        push_unique_bind_mount(
            &mut resolved.bind_mounts,
            svc_name,
            &bm.host_path,
            &bm.target,
            bm.is_hook_mount,
        );
    }
    for (vol_name, target, is_hook_mount) in &entry.named_volume_mounts {
        push_unique_named_mount(
            &mut resolved.named_volume_mounts,
            vol_name,
            target,
            *is_hook_mount,
        );
    }

    visiting.remove(&key);
    Ok(resolved)
}

fn validate_compose_service_or_hook_confinement(
    map: &serde_yaml::Mapping,
    owner_label: &str,
    svc_name: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    is_hook: bool,
    svc_entry: &mut RawComposeServiceEntry,
) -> anyhow::Result<()> {
    // Privileged check
    if let Some(priv_val) = map.get(serde_yaml::Value::String("privileged".into())) {
        let is_priv = match priv_val {
            serde_yaml::Value::Bool(b) => *b,
            serde_yaml::Value::String(s) => {
                s.contains('$')
                    || !matches!(
                        s.trim().to_ascii_lowercase().as_str(),
                        "false" | "no" | "0" | "off"
                    )
            }
            serde_yaml::Value::Number(n) => n.as_i64() != Some(0),
            serde_yaml::Value::Null => false,
            _ => true,
        };
        if is_priv {
            anyhow::bail!("compose {owner_label} sets `privileged: true`, which is blocked");
        }
    }

    // Host namespaces check
    for ns_key in ["network_mode", "pid", "ipc", "userns_mode", "uts", "cgroup"] {
        if let Some(ns_val) = map.get(serde_yaml::Value::String(ns_key.into())) {
            let Some(ns_str) = yaml_scalar_str(ns_val) else {
                anyhow::bail!("compose {owner_label} `{ns_key}` must be a string");
            };
            let ns_lower = ns_str.trim().to_ascii_lowercase();
            if ns_str.contains('$')
                || ns_lower == "host"
                || ns_lower.starts_with("host:")
                || ns_lower.starts_with("container:")
            {
                anyhow::bail!("compose {owner_label} sets `{ns_key}: {ns_str}`, which is blocked");
            }
        }
    }

    // `cgroup_parent` and `device_cgroup_rules` confinement escape checks
    if let Some(cgp_val) = map.get(serde_yaml::Value::String("cgroup_parent".into())) {
        if !cgp_val.is_null() {
            let cgp_str = yaml_scalar_str(cgp_val).unwrap_or_default();
            if !cgp_str.trim().is_empty() {
                anyhow::bail!(
                    "compose {owner_label} sets `cgroup_parent: {cgp_str}`, which is blocked"
                );
            }
            if !cgp_val.is_string() {
                anyhow::bail!(
                    "compose {owner_label} sets non-empty `cgroup_parent`, which is blocked"
                );
            }
        }
    }
    if let Some(dcr_val) = map.get(serde_yaml::Value::String("device_cgroup_rules".into())) {
        if !dcr_val.is_null() {
            let is_empty_seq = dcr_val.as_sequence().is_some_and(Vec::is_empty);
            if !is_empty_seq {
                anyhow::bail!("compose {owner_label} sets `device_cgroup_rules`, which is blocked");
            }
        }
    }

    // `cap_add` check: reject non-empty capability additions
    if let Some(cap_val) = map.get(serde_yaml::Value::String("cap_add".into())) {
        if !cap_val.is_null() {
            let Some(cap_seq) = cap_val.as_sequence() else {
                anyhow::bail!("compose {owner_label} `cap_add` is blocked");
            };
            if !cap_seq.is_empty() {
                anyhow::bail!("compose {owner_label} sets `cap_add`, which is blocked");
            }
        }
    }

    // `security_opt` check: reject confinement-disabling options
    if let Some(sec_val) = map.get(serde_yaml::Value::String("security_opt".into())) {
        if !sec_val.is_null() {
            let Some(sec_seq) = sec_val.as_sequence() else {
                anyhow::bail!("compose {owner_label} `security_opt` must be a sequence");
            };
            for item in sec_seq {
                let Some(opt_str) = item.as_str() else {
                    anyhow::bail!("compose {owner_label} `security_opt` entry must be a string");
                };
                if opt_str.contains('$') {
                    anyhow::bail!(
                        "compose {owner_label} `security_opt` '{opt_str}' may not use interpolation"
                    );
                }
                let compact: String = opt_str
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .flat_map(char::to_lowercase)
                    .collect();
                let disables_confinement = compact == "unconfined"
                    || compact.contains(":unconfined")
                    || compact.contains("=unconfined")
                    || compact == "label:disable"
                    || compact == "label=disable"
                    || compact.starts_with("label:disable,")
                    || compact.starts_with("label=disable,")
                    || compact.contains("spc_t")
                    || compact.contains("unconfined_t")
                    || compact == "no-new-privileges:false"
                    || compact == "no-new-privileges=false"
                    || compact == "no-new-privileges:0"
                    || compact == "no-new-privileges=0"
                    || compact.starts_with("mask=")
                    || compact.starts_with("mask:");
                if disables_confinement {
                    anyhow::bail!(
                        "compose {owner_label} sets confinement-disabling `security_opt` '{opt_str}', which is blocked"
                    );
                }
            }
        }
    }

    // `volumes_from` check
    if let Some(vf_val) = map.get(serde_yaml::Value::String("volumes_from".into())) {
        if !vf_val.is_null() {
            let is_empty_seq = vf_val.as_sequence().is_some_and(Vec::is_empty);
            if !is_empty_seq {
                anyhow::bail!("compose {owner_label} sets `volumes_from`, which is blocked");
            }
        }
    }

    // `sysctls` check
    if let Some(sys_val) = map.get(serde_yaml::Value::String("sysctls".into())) {
        if !sys_val.is_null() {
            let is_empty = sys_val.as_sequence().is_some_and(Vec::is_empty)
                || sys_val
                    .as_mapping()
                    .is_some_and(serde_yaml::Mapping::is_empty);
            if !is_empty {
                anyhow::bail!("compose {owner_label} sets `sysctls`, which is blocked");
            }
        }
    }

    // Service/hook-level `secrets` / `configs` inline file checks
    for svc_asset_key in ["secrets", "configs"] {
        if let Some(sa_val) = map.get(serde_yaml::Value::String(svc_asset_key.into())) {
            if let Some(sa_seq) = sa_val.as_sequence() {
                for sa_item in sa_seq {
                    if let Some(sa_map) = sa_item.as_mapping() {
                        if let Some(f_val) = sa_map.get(serde_yaml::Value::String("file".into())) {
                            let Some(f_str) = f_val.as_str() else {
                                anyhow::bail!(
                                    "compose {owner_label} `{svc_asset_key}` `file` must be a string"
                                );
                            };
                            validate_workspace_compose_ref(
                                f_str,
                                base_dir,
                                workspace,
                                &format!("{owner_label} {svc_asset_key} file"),
                                false,
                                true,
                            )?;
                        }
                    }
                }
            }
        }
    }

    // `env_file`
    if let Some(ef_val) = map.get(serde_yaml::Value::String("env_file".into())) {
        validate_compose_env_file_value(ef_val, base_dir, workspace)?;
    }

    // `label_file`
    if let Some(lf_val) = map.get(serde_yaml::Value::String("label_file".into())) {
        validate_compose_label_file_value(lf_val, base_dir, workspace, owner_label)?;
    }

    // `devices`
    if let Some(devs_val) = map.get(serde_yaml::Value::String("devices".into())) {
        let Some(devs_seq) = devs_val.as_sequence() else {
            anyhow::bail!("compose {owner_label} `devices` must be a sequence");
        };
        for dev_item in devs_seq {
            if let Some(dev_str) = dev_item.as_str() {
                if dev_str.contains('$') {
                    anyhow::bail!(
                        "compose {owner_label} device '{dev_str}' may not use interpolation"
                    );
                }
                let host_part = dev_str.split(':').next().unwrap_or(dev_str);
                let resolved_host = resolve_compose_host_str(host_part, base_dir);
                if !is_safe_host_mount_in_workspace(&resolved_host, workspace) {
                    anyhow::bail!(
                        "compose {owner_label} device '{dev_str}' is blocked by host mount policy"
                    );
                }
                validate_workspace_compose_ref(
                    host_part,
                    base_dir,
                    workspace,
                    &format!("{owner_label} device"),
                    false,
                    true,
                )?;
            } else if let Some(dev_map) = dev_item.as_mapping() {
                let Some(src) = dev_map
                    .get(serde_yaml::Value::String("source".into()))
                    .and_then(|v| v.as_str())
                else {
                    anyhow::bail!("compose {owner_label} device mapping requires string `source`");
                };
                if src.contains('$') {
                    anyhow::bail!(
                        "compose {owner_label} device source '{src}' may not use interpolation"
                    );
                }
                if let Some(target_str) = dev_map
                    .get(serde_yaml::Value::String("target".into()))
                    .and_then(|v| v.as_str())
                {
                    if target_str.contains('$') {
                        anyhow::bail!(
                            "compose {owner_label} device target '{target_str}' may not use interpolation"
                        );
                    }
                }
                let resolved_host = resolve_compose_host_str(src, base_dir);
                if !is_safe_host_mount_in_workspace(&resolved_host, workspace) {
                    anyhow::bail!(
                        "compose {owner_label} device '{src}' is blocked by host mount policy"
                    );
                }
                validate_workspace_compose_ref(
                    src,
                    base_dir,
                    workspace,
                    &format!("{owner_label} device source"),
                    false,
                    true,
                )?;
            } else {
                anyhow::bail!("compose {owner_label} device entry must be string or mapping");
            }
        }
    }

    // `volumes`
    if let Some(vols_val) = map.get(serde_yaml::Value::String("volumes".into())) {
        let Some(vols_seq) = vols_val.as_sequence() else {
            anyhow::bail!("compose {owner_label} `volumes` must be a sequence");
        };
        for vol_item in vols_seq {
            if let Some(vol_str) = vol_item.as_str() {
                if vol_str.contains('$') || vol_str.contains(SHELL_METACHARACTERS) {
                    anyhow::bail!(
                        "compose {owner_label} volume '{vol_str}' contains blocked interpolation or metacharacters"
                    );
                }
                if !vol_str.contains(':') {
                    // Anonymous container volume (e.g. `/var/lib/data`)
                    if !vol_str.starts_with('/') {
                        anyhow::bail!(
                            "compose {owner_label} volume '{vol_str}' must be an absolute container path or host:container spec"
                        );
                    }
                    continue;
                }
                let Some((host_raw, target, opts)) = parse_volume_spec_parts(vol_str) else {
                    anyhow::bail!("compose {owner_label} has invalid volume spec '{vol_str}'");
                };
                if is_plain_named_volume(host_raw) {
                    push_unique_named_mount(
                        &mut svc_entry.named_volume_mounts,
                        host_raw,
                        target,
                        is_hook,
                    );
                    continue;
                }
                let resolved_host = resolve_compose_host_str(host_raw, base_dir);
                let full_spec = match opts {
                    Some(o) => format!("{resolved_host}:{target}:{o}"),
                    None => format!("{resolved_host}:{target}"),
                };
                if !validate_volume_spec_in_workspace(&full_spec, workspace) {
                    anyhow::bail!(
                        "compose {owner_label} volume '{vol_str}' is blocked by host mount policy"
                    );
                }
                let verified_host = validate_workspace_compose_ref(
                    host_raw,
                    base_dir,
                    workspace,
                    &format!("{owner_label} volume"),
                    false,
                    true,
                )?;
                if is_hook && !existing_private_discovery_subpaths(&verified_host)?.is_empty() {
                    anyhow::bail!(
                        "compose {owner_label} volume '{vol_str}' mounts '{}' containing private discovery, credential, or multiply-hardlinked subpaths; declare the volume on `services.{svc_name}.volumes` instead so service-level mask overrides apply",
                        verified_host.display()
                    );
                }
                push_unique_bind_mount(
                    &mut svc_entry.bind_mounts,
                    svc_name,
                    &verified_host,
                    target,
                    is_hook,
                );
            } else if let Some(vol_map) = vol_item.as_mapping() {
                let vol_type = vol_map
                    .get(serde_yaml::Value::String("type".into()))
                    .and_then(|v| v.as_str())
                    .unwrap_or("volume");
                let Some(target) = vol_map
                    .get(serde_yaml::Value::String("target".into()))
                    .and_then(|v| v.as_str())
                else {
                    anyhow::bail!(
                        "compose {owner_label} long-syntax volume requires string `target`"
                    );
                };
                if target.contains('$') || !target.starts_with('/') {
                    anyhow::bail!(
                        "compose {owner_label} volume target '{target}' must be a literal absolute container path"
                    );
                }
                match vol_type {
                    "tmpfs" => {}
                    "volume" => {
                        if let Some(src_val) =
                            vol_map.get(serde_yaml::Value::String("source".into()))
                        {
                            if !src_val.is_null() {
                                let Some(src) = src_val.as_str() else {
                                    anyhow::bail!(
                                        "compose {owner_label} volume `source` must be a string"
                                    );
                                };
                                if src.contains('$') || !is_plain_named_volume(src) {
                                    anyhow::bail!(
                                        "compose {owner_label} volume source '{src}' is not a valid named volume"
                                    );
                                }
                                push_unique_named_mount(
                                    &mut svc_entry.named_volume_mounts,
                                    src,
                                    target,
                                    is_hook,
                                );
                            }
                        }
                    }
                    "bind" => {
                        if let Some(bind_opts_val) =
                            vol_map.get(serde_yaml::Value::String("bind".into()))
                        {
                            if !bind_opts_val.is_null() {
                                let Some(bind_map) = bind_opts_val.as_mapping() else {
                                    anyhow::bail!(
                                        "compose {owner_label} volume `bind` options must be a mapping"
                                    );
                                };
                                if let Some(prop_val) =
                                    bind_map.get(serde_yaml::Value::String("propagation".into()))
                                {
                                    if !prop_val.is_null() {
                                        let Some(prop_str) = prop_val.as_str() else {
                                            anyhow::bail!(
                                                "compose {owner_label} volume `bind.propagation` must be a string"
                                            );
                                        };
                                        if prop_str.contains('$')
                                            || !matches!(prop_str.trim(), "rprivate" | "private")
                                        {
                                            anyhow::bail!(
                                                "compose {owner_label} bind mount uses disallowed propagation '{prop_str}' (only 'rprivate' or 'private' allowed)"
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        let Some(src) = vol_map
                            .get(serde_yaml::Value::String("source".into()))
                            .and_then(|v| v.as_str())
                        else {
                            anyhow::bail!(
                                "compose {owner_label} bind mount requires string `source`"
                            );
                        };
                        if src.contains('$') {
                            anyhow::bail!(
                                "compose {owner_label} bind source '{src}' may not use interpolation"
                            );
                        }
                        let resolved_host = resolve_compose_host_str(src, base_dir);
                        let full_spec = format!("{resolved_host}:{target}");
                        if !validate_volume_spec_in_workspace(&full_spec, workspace) {
                            anyhow::bail!(
                                "compose {owner_label} bind mount '{src}:{target}' is blocked by host mount policy"
                            );
                        }
                        let verified_host = validate_workspace_compose_ref(
                            src,
                            base_dir,
                            workspace,
                            &format!("{owner_label} bind source"),
                            false,
                            true,
                        )?;
                        if is_hook
                            && !existing_private_discovery_subpaths(&verified_host)?.is_empty()
                        {
                            anyhow::bail!(
                                "compose {owner_label} bind mount '{src}:{target}' mounts '{}' containing private discovery, credential, or multiply-hardlinked subpaths; declare the volume on `services.{svc_name}.volumes` instead so service-level mask overrides apply",
                                verified_host.display()
                            );
                        }
                        push_unique_bind_mount(
                            &mut svc_entry.bind_mounts,
                            svc_name,
                            &verified_host,
                            target,
                            is_hook,
                        );
                    }
                    other => {
                        anyhow::bail!(
                            "compose {owner_label} uses unsupported volume type '{other}'"
                        );
                    }
                }
            } else {
                anyhow::bail!("compose {owner_label} volume entry must be a string or mapping");
            }
        }
    }

    // `command` and `entrypoint` private discovery inspection
    for cmd_field in ["command", "entrypoint"] {
        if let Some(cmd_val) = map.get(serde_yaml::Value::String(cmd_field.into())) {
            validate_compose_command_value(cmd_val, owner_label, cmd_field)?;
        }
    }

    Ok(())
}

fn validate_compose_file_recursive(
    compose_file: &std::path::Path,
    project_dir: &std::path::Path,
    workspace: &std::path::Path,
    depth: usize,
    role: ComposeFileRole,
    state: &mut ComposeValidationState,
) -> anyhow::Result<()> {
    const MAX_COMPOSE_INCLUDE_DEPTH: usize = 16;
    if depth > MAX_COMPOSE_INCLUDE_DEPTH {
        anyhow::bail!(
            "compose include/extends nesting exceeded maximum depth ({MAX_COMPOSE_INCLUDE_DEPTH})"
        );
    }

    if std::fs::symlink_metadata(compose_file).is_ok_and(|m| m.file_type().is_symlink()) {
        anyhow::bail!(
            "Refusing symlinked compose file '{}'",
            compose_file.display()
        );
    }
    let canon_file = compose_file.canonicalize().map_err(|e| {
        anyhow::anyhow!(
            "Failed to canonicalize compose file '{}': {e}",
            compose_file.display()
        )
    })?;
    let canon_project_dir = project_dir
        .canonicalize()
        .unwrap_or_else(|_| project_dir.to_path_buf());
    if role == ComposeFileRole::Included && state.include_stack.contains(&canon_file) {
        anyhow::bail!(
            "compose `include` cycle detected involving '{}'",
            canon_file.display()
        );
    }
    if let Some(existing) = state.parsed_files.get(&canon_file) {
        if existing.validated_project_dirs.contains(&canon_project_dir) {
            if role == ComposeFileRole::Included {
                for (svc_name, entry) in &existing.services {
                    if entry.raw_build.is_some() {
                        anyhow::bail!(
                            "compose service '{svc_name}' in included file '{}' uses `build`, which cannot be safely staged; declare `build` on a top-level service instead",
                            canon_file.display()
                        );
                    }
                }
            }
            if matches!(role, ComposeFileRole::Root | ComposeFileRole::Included)
                && !state
                    .project_files_order
                    .iter()
                    .any(|(p, _)| p == &canon_file)
            {
                state.project_files_order.push((canon_file, role));
            }
            return Ok(());
        }
    }
    let parse_key = (canon_file.clone(), canon_project_dir.clone());
    if state.parsing_in_progress.contains(&parse_key) {
        return Ok(());
    }
    state.parsing_in_progress.insert(parse_key.clone());
    if role == ComposeFileRole::Included {
        state.include_stack.push(canon_file.clone());
    }

    let handle =
        crate::safety::source_context::open_broad_discovery_regular(&canon_file).map_err(|e| {
            anyhow::anyhow!(
                "Refusing compose file '{}' (must be regular single-link file): {e}",
                canon_file.display()
            )
        })?;
    crate::safety::source_context::validate_broad_discovery_file_handle(&handle).map_err(|e| {
        anyhow::anyhow!(
            "Refusing compose file '{}' (must be regular single-link file): {e}",
            canon_file.display()
        )
    })?;
    let raw_yaml = crate::tools::file::read_handle_to_string_capped(handle, 4 * 1024 * 1024)
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to read compose file '{}': {e}",
                canon_file.display()
            )
        })?;
    let doc: serde_yaml::Value = serde_yaml::from_str(&raw_yaml).map_err(|e| {
        anyhow::anyhow!(
            "Invalid YAML in compose file '{}': {e}",
            canon_file.display()
        )
    })?;
    if yaml_value_contains_merge_key(&doc) || {
        let mut merged_probe = doc.clone();
        merged_probe.apply_merge().is_err() || merged_probe != doc
    } {
        anyhow::bail!(
            "Compose file '{}' uses YAML merge key (`<<`), which is blocked by container confinement policy",
            canon_file.display()
        );
    }
    let Some(root_map) = doc.as_mapping() else {
        anyhow::bail!(
            "Compose file '{}' top-level YAML value must be a mapping",
            canon_file.display()
        );
    };

    // Match `compose-go` (`ApplyInclude` / `loader`): relative host paths inside a
    // compose file resolve against the active project/working directory (`canon_project_dir`),
    // NOT `canon_file.parent()` when `include.project_directory` overrides it.
    let file_dir: &std::path::Path = &canon_project_dir;
    let mut file_data = ParsedComposeFileData::default();
    let child_include_role = match role {
        ComposeFileRole::Root | ComposeFileRole::Included => ComposeFileRole::Included,
        ComposeFileRole::ExtendedTemplate => ComposeFileRole::ExtendedTemplate,
    };

    // 1. Top-level `include`
    if let Some(inc_val) = root_map.get(serde_yaml::Value::String("include".into())) {
        let Some(inc_seq) = inc_val.as_sequence() else {
            anyhow::bail!("compose `include` must be a sequence");
        };
        for item in inc_seq {
            if let Some(s) = item.as_str() {
                let inc_path =
                    validate_workspace_compose_file_ref(s, file_dir, workspace, "include")?;
                let inc_proj = inc_path.parent().unwrap_or(file_dir).to_path_buf();
                reject_implicit_include_dotenv(&inc_proj, workspace)?;
                validate_compose_file_recursive(
                    &inc_path,
                    &inc_proj,
                    workspace,
                    depth + 1,
                    child_include_role,
                    state,
                )?;
            } else if let Some(map) = item.as_mapping() {
                let Some(path_field) = map.get(serde_yaml::Value::String("path".into())) else {
                    anyhow::bail!("compose `include` mapping entry requires `path`");
                };
                let mut paths_to_load = Vec::new();
                if let Some(p_str) = path_field.as_str() {
                    paths_to_load.push(p_str.to_string());
                } else if let Some(p_seq) = path_field.as_sequence() {
                    for entry in p_seq {
                        let Some(p_str) = entry.as_str() else {
                            anyhow::bail!("compose `include.path` items must be strings");
                        };
                        paths_to_load.push(p_str.to_string());
                    }
                } else {
                    anyhow::bail!("compose `include.path` must be a string or sequence");
                }
                if paths_to_load.is_empty() {
                    anyhow::bail!("compose `include.path` must not be empty");
                }
                let mut resolved_inc_paths = Vec::with_capacity(paths_to_load.len());
                for p_str in paths_to_load {
                    let inc_path = validate_workspace_compose_file_ref(
                        &p_str,
                        file_dir,
                        workspace,
                        "include.path",
                    )?;
                    resolved_inc_paths.push(inc_path);
                }

                let inc_proj_dir = if let Some(pd) =
                    map.get(serde_yaml::Value::String("project_directory".into()))
                {
                    if pd.is_null() {
                        resolved_inc_paths[0]
                            .parent()
                            .unwrap_or(file_dir)
                            .to_path_buf()
                    } else {
                        let Some(pd_str) = pd.as_str() else {
                            anyhow::bail!("compose `include.project_directory` must be a string");
                        };
                        let pd_resolved = validate_workspace_compose_ref(
                            pd_str,
                            file_dir,
                            workspace,
                            "include.project_directory",
                            true,
                            false,
                        )?;
                        if !pd_resolved.is_dir() {
                            anyhow::bail!(
                                "compose `include.project_directory` '{}' is not a directory",
                                pd_resolved.display()
                            );
                        }
                        pd_resolved
                    }
                } else {
                    resolved_inc_paths[0]
                        .parent()
                        .unwrap_or(file_dir)
                        .to_path_buf()
                };

                // Match `compose-go` `ApplyInclude`: explicit `include.env_file` resolves
                // relative to the DECLARING compose file's working directory (`file_dir`),
                // whereas an omitted/null `include.env_file` implicitly loads
                // `<include.project_directory>/.env`.
                match map.get(serde_yaml::Value::String("env_file".into())) {
                    Some(ef) if !ef.is_null() => {
                        validate_compose_env_file_value(ef, file_dir, workspace)?;
                    }
                    None | Some(_) => {
                        reject_implicit_include_dotenv(&inc_proj_dir, workspace)?;
                    }
                }

                for inc_path in resolved_inc_paths {
                    validate_compose_file_recursive(
                        &inc_path,
                        &inc_proj_dir,
                        workspace,
                        depth + 1,
                        child_include_role,
                        state,
                    )?;
                }
            } else {
                anyhow::bail!("compose `include` entry must be a string or mapping");
            }
        }
    }

    // 2. Top-level `volumes` (check `driver_opts`, validate host bind devices,
    // and record declared named volumes + local bind device paths for masking)
    if let Some(vols_val) = root_map.get(serde_yaml::Value::String("volumes".into())) {
        if !vols_val.is_null() {
            let Some(vols_map) = vols_val.as_mapping() else {
                anyhow::bail!("compose top-level `volumes` must be a mapping");
            };
            for (v_key, v_def) in vols_map {
                let Some(v_name) = v_key.as_str() else {
                    anyhow::bail!("compose top-level volume key must be a string");
                };
                file_data.declared_named_volumes.insert(v_name.to_string());
                if let Some(v_map) = v_def.as_mapping() {
                    if let Some(ext) = v_map.get(serde_yaml::Value::String("external".into())) {
                        if ext == &serde_yaml::Value::Bool(true) || ext.is_mapping() {
                            anyhow::bail!(
                                "compose top-level volume '{v_name}' sets `external: true`, which is blocked"
                            );
                        }
                    }
                    if let Some(drv) = v_map.get(serde_yaml::Value::String("driver".into())) {
                        let Some(drv_str) = yaml_scalar_str(drv) else {
                            anyhow::bail!(
                                "compose top-level volume '{v_name}' `driver` must be a string"
                            );
                        };
                        if drv_str.contains('$') || drv_str.contains(SHELL_METACHARACTERS) {
                            anyhow::bail!(
                                "compose top-level volume '{v_name}' `driver` contains blocked interpolation or metacharacters"
                            );
                        }
                    }
                    if let Some(d_opts) = v_map.get(serde_yaml::Value::String("driver_opts".into()))
                    {
                        let Some(d_map) = d_opts.as_mapping() else {
                            anyhow::bail!(
                                "compose volume '{v_name}' `driver_opts` must be a mapping"
                            );
                        };
                        let mut has_bind_opt = false;
                        let mut device_host_path: Option<std::path::PathBuf> = None;
                        for (opt_k, opt_v) in d_map {
                            let Some(opt_name) = opt_k.as_str() else {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts` key must be a string"
                                );
                            };
                            let Some(opt_str) = yaml_scalar_str(opt_v) else {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts.{opt_name}` must be a scalar string"
                                );
                            };
                            if opt_str.contains('$') || opt_str.contains(SHELL_METACHARACTERS) {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts.{opt_name}` contains blocked interpolation or metacharacters"
                                );
                            }
                            if matches!(opt_name, "o" | "options")
                                && opt_str.split(',').any(|tok| {
                                    matches!(
                                        tok.trim().to_ascii_lowercase().as_str(),
                                        "bind" | "rbind"
                                    )
                                })
                            {
                                has_bind_opt = true;
                            }
                            let looks_like_local_path =
                                matches!(opt_name, "device" | "source" | "mountpoint" | "path")
                                    || opt_str.starts_with('/')
                                    || opt_str.starts_with('.')
                                    || opt_str.starts_with('~');
                            if looks_like_local_path {
                                let host_candidate = resolve_compose_host_str(&opt_str, file_dir);
                                let full_spec = format!("{host_candidate}:/mnt");
                                if !validate_volume_spec_in_workspace(&full_spec, workspace)
                                    || !is_safe_host_mount_in_workspace(&host_candidate, workspace)
                                {
                                    anyhow::bail!(
                                        "compose volume '{v_name}' `driver_opts.{opt_name}` '{}' is blocked by host mount policy",
                                        opt_str
                                    );
                                }
                                let verified_path = validate_workspace_compose_ref(
                                    &opt_str,
                                    file_dir,
                                    workspace,
                                    &format!("volume '{v_name}' driver_opts.{opt_name}"),
                                    false,
                                    true,
                                )?;
                                if matches!(opt_name, "device" | "source" | "mountpoint" | "path") {
                                    device_host_path = Some(verified_path);
                                }
                            }
                        }
                        if has_bind_opt && device_host_path.is_none() {
                            anyhow::bail!(
                                "compose volume '{v_name}' `driver_opts` specifies bind mount without `device`"
                            );
                        }
                        if let Some(dev_path) = device_host_path {
                            file_data
                                .named_volume_devices
                                .insert(v_name.to_string(), dev_path);
                        }
                    }
                }
            }
        }
    }

    // 2b. Top-level `secrets` and `configs` host file references
    for top_asset_key in ["secrets", "configs"] {
        if let Some(assets_val) = root_map.get(serde_yaml::Value::String(top_asset_key.into())) {
            if !assets_val.is_null() {
                let Some(assets_map) = assets_val.as_mapping() else {
                    anyhow::bail!("compose top-level `{top_asset_key}` must be a mapping");
                };
                for (a_key, a_def) in assets_map {
                    let Some(a_name) = a_key.as_str() else {
                        anyhow::bail!("compose `{top_asset_key}` key must be a string");
                    };
                    if let Some(a_map) = a_def.as_mapping() {
                        if let Some(ext) = a_map.get(serde_yaml::Value::String("external".into())) {
                            if ext == &serde_yaml::Value::Bool(true) || ext.is_mapping() {
                                anyhow::bail!(
                                    "compose `{top_asset_key}` entry '{a_name}' sets `external: true`, which is blocked"
                                );
                            }
                        }
                        if let Some(f_val) = a_map.get(serde_yaml::Value::String("file".into())) {
                            let Some(f_str) = f_val.as_str() else {
                                anyhow::bail!(
                                    "compose `{top_asset_key}` entry '{a_name}' `file` must be a string"
                                );
                            };
                            validate_workspace_compose_ref(
                                f_str,
                                file_dir,
                                workspace,
                                &format!("{top_asset_key} '{a_name}' file"),
                                false,
                                true,
                            )?;
                        }
                    }
                }
            }
        }
    }

    // 2c. Top-level `jobs` (Docker Engine jobs extension): reject fail-closed so
    // scheduled or manual jobs can never register container specs outside service
    // confinement and bind-mount masking.
    if let Some(jobs_val) = root_map.get(serde_yaml::Value::String("jobs".into())) {
        if !jobs_val.is_null() {
            anyhow::bail!(
                "compose top-level `jobs` in '{}' is blocked by container confinement policy",
                canon_file.display()
            );
        }
    }

    // 3. `services`
    if let Some(svcs_val) = root_map.get(serde_yaml::Value::String("services".into())) {
        if !svcs_val.is_null() {
            let Some(svcs_map) = svcs_val.as_mapping() else {
                anyhow::bail!("compose `services` must be a mapping");
            };
            for (s_key, s_val) in svcs_map {
                let Some(svc_name) = s_key.as_str() else {
                    anyhow::bail!("compose service name must be a string");
                };
                let Some(svc) = s_val.as_mapping() else {
                    anyhow::bail!("compose service '{svc_name}' definition must be a mapping");
                };
                let mut svc_entry = RawComposeServiceEntry {
                    file_dir: file_dir.to_path_buf(),
                    ..RawComposeServiceEntry::default()
                };

                validate_compose_service_or_hook_confinement(
                    svc,
                    &format!("service '{svc_name}'"),
                    svc_name,
                    file_dir,
                    workspace,
                    false,
                    &mut svc_entry,
                )?;

                // Service lifecycle hooks (`pre_start`, `post_start`, `pre_stop`):
                // require a sequence of mappings and apply the full confinement & mount policy.
                for hook_key in ["pre_start", "post_start", "pre_stop"] {
                    if let Some(hooks_val) = svc.get(serde_yaml::Value::String(hook_key.into())) {
                        let Some(hooks_seq) = hooks_val.as_sequence() else {
                            anyhow::bail!(
                                "compose service '{svc_name}' `{hook_key}` must be a sequence of mappings"
                            );
                        };
                        for (hook_idx, hook_item) in hooks_seq.iter().enumerate() {
                            let Some(hook_map) = hook_item.as_mapping() else {
                                anyhow::bail!(
                                    "compose service '{svc_name}' `{hook_key}[{hook_idx}]` must be a mapping"
                                );
                            };
                            let hook_label = format!("service '{svc_name}' {hook_key}[{hook_idx}]");
                            for disallowed_hook_key in ["build", "extends"] {
                                if hook_map
                                    .get(serde_yaml::Value::String(disallowed_hook_key.into()))
                                    .is_some_and(|v| !v.is_null())
                                {
                                    anyhow::bail!(
                                        "compose {hook_label} sets unsupported `{disallowed_hook_key}`, which is blocked"
                                    );
                                }
                            }
                            validate_compose_service_or_hook_confinement(
                                hook_map,
                                &hook_label,
                                svc_name,
                                file_dir,
                                workspace,
                                true,
                                &mut svc_entry,
                            )?;
                        }
                    }
                }

                // `extends`
                if let Some(ext_val) = svc.get(serde_yaml::Value::String("extends".into())) {
                    if let Some(ext_str) = ext_val.as_str() {
                        let target_svc = ext_str.trim();
                        if target_svc.is_empty() || target_svc.contains('$') {
                            anyhow::bail!(
                                "compose service '{svc_name}' has invalid `extends` target '{ext_str}'"
                            );
                        }
                        svc_entry.extends = Some(ComposeExtendsRef {
                            source_file: canon_file.clone(),
                            target_file: None,
                            target_service: target_svc.to_string(),
                        });
                    } else if let Some(ext_map) = ext_val.as_mapping() {
                        let Some(target_svc) = ext_map
                            .get(serde_yaml::Value::String("service".into()))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            anyhow::bail!(
                                "compose service '{svc_name}' `extends` mapping requires non-empty string `service`"
                            );
                        };
                        if target_svc.contains('$') {
                            anyhow::bail!(
                                "compose service '{svc_name}' `extends.service` may not use interpolation"
                            );
                        }
                        let target_file = if let Some(ext_file) =
                            ext_map.get(serde_yaml::Value::String("file".into()))
                        {
                            if ext_file.is_null() {
                                None
                            } else {
                                let Some(ext_file_str) = ext_file.as_str() else {
                                    anyhow::bail!(
                                        "compose service '{svc_name}' `extends.file` must be a string"
                                    );
                                };
                                let ext_path = validate_workspace_compose_file_ref(
                                    ext_file_str,
                                    file_dir,
                                    workspace,
                                    &format!("service '{svc_name}' extends.file"),
                                )?;
                                let ext_proj = ext_path.parent().unwrap_or(file_dir).to_path_buf();
                                validate_compose_file_recursive(
                                    &ext_path,
                                    &ext_proj,
                                    workspace,
                                    depth + 1,
                                    ComposeFileRole::ExtendedTemplate,
                                    state,
                                )?;
                                Some(ext_path)
                            }
                        } else {
                            None
                        };
                        svc_entry.extends = Some(ComposeExtendsRef {
                            source_file: canon_file.clone(),
                            target_file,
                            target_service: target_svc.to_string(),
                        });
                    } else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `extends` must be a mapping or string"
                        );
                    }
                }

                // `build`
                if let Some(build_val) = svc.get(serde_yaml::Value::String("build".into())) {
                    if role == ComposeFileRole::Included {
                        anyhow::bail!(
                            "compose service '{svc_name}' in included file '{}' uses `build`, which cannot be safely staged; declare `build` on a top-level service instead",
                            canon_file.display()
                        );
                    }
                    // Validate immediately so even unreferenced template services fail closed
                    // on unsafe build contexts, SSH forwarding, host build networks, or private Dockerfiles.
                    let _ = validate_compose_build_value(
                        build_val, svc_name, file_dir, workspace, None,
                    )?;
                    svc_entry.raw_build = Some(build_val.clone());
                }

                file_data.services.push((svc_name.to_string(), svc_entry));
            }
        }
    }

    if role == ComposeFileRole::Included {
        state.include_stack.pop();
    }
    state.parsing_in_progress.remove(&parse_key);
    file_data
        .validated_project_dirs
        .insert(canon_project_dir.clone());
    if let Some(existing) = state.parsed_files.get_mut(&canon_file) {
        existing
            .validated_project_dirs
            .extend(file_data.validated_project_dirs);
        existing
            .declared_named_volumes
            .extend(file_data.declared_named_volumes);
        existing
            .named_volume_devices
            .extend(file_data.named_volume_devices);
        for (svc_name, new_entry) in file_data.services {
            if let Some((_, cur_entry)) = existing
                .services
                .iter_mut()
                .find(|(name, _)| name == &svc_name)
            {
                for bm in new_entry.bind_mounts {
                    push_unique_bind_mount(
                        &mut cur_entry.bind_mounts,
                        &svc_name,
                        &bm.host_path,
                        &bm.target,
                        bm.is_hook_mount,
                    );
                }
                for (vn, target, is_hook_mount) in new_entry.named_volume_mounts {
                    push_unique_named_mount(
                        &mut cur_entry.named_volume_mounts,
                        &vn,
                        &target,
                        is_hook_mount,
                    );
                }
            } else {
                existing.services.push((svc_name, new_entry));
            }
        }
    } else {
        state.parsed_files.insert(canon_file.clone(), file_data);
    }
    if matches!(role, ComposeFileRole::Root | ComposeFileRole::Included)
        && !state
            .project_files_order
            .iter()
            .any(|(p, _)| p == &canon_file)
    {
        state.project_files_order.push((canon_file, role));
    }

    Ok(())
}

fn is_yaml_merge_tag(tag: &serde_yaml::value::Tag) -> bool {
    let t = tag.to_string().to_ascii_lowercase();
    t == "!merge" || t == "!!merge" || t.ends_with(":merge")
}

fn is_yaml_merge_key(key: &serde_yaml::Value) -> bool {
    match key {
        serde_yaml::Value::String(s) => s == "<<",
        serde_yaml::Value::Tagged(tagged) => {
            is_yaml_merge_tag(&tagged.tag) || is_yaml_merge_key(&tagged.value)
        }
        _ => false,
    }
}

fn yaml_value_contains_merge_key(val: &serde_yaml::Value) -> bool {
    match val {
        serde_yaml::Value::Mapping(map) => map.iter().any(|(k, v)| {
            is_yaml_merge_key(k)
                || yaml_value_contains_merge_key(k)
                || yaml_value_contains_merge_key(v)
        }),
        serde_yaml::Value::Sequence(seq) => seq.iter().any(yaml_value_contains_merge_key),
        serde_yaml::Value::Tagged(tagged) => {
            is_yaml_merge_tag(&tagged.tag) || yaml_value_contains_merge_key(&tagged.value)
        }
        _ => false,
    }
}

fn resolve_compose_host_str(raw: &str, base_dir: &std::path::Path) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('/')
        || trimmed.starts_with('~')
        || (trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':')
    {
        return trimmed.to_string();
    }
    let mut acc = base_dir.to_path_buf();
    for seg in trimmed.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                let can_pop_normal = matches!(
                    acc.components().next_back(),
                    Some(std::path::Component::Normal(_))
                );
                if can_pop_normal {
                    acc.pop();
                } else {
                    return trimmed.to_string();
                }
            }
            other => acc.push(other),
        }
    }
    acc.to_string_lossy().into_owned()
}

fn validate_compose_env_file_value(
    ef_val: &serde_yaml::Value,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
) -> anyhow::Result<()> {
    if let Some(s) = ef_val.as_str() {
        validate_workspace_compose_ref(s, base_dir, workspace, "env_file", false, true)?;
    } else if let Some(seq) = ef_val.as_sequence() {
        for item in seq {
            if let Some(s) = item.as_str() {
                validate_workspace_compose_ref(s, base_dir, workspace, "env_file", false, true)?;
            } else if let Some(map) = item.as_mapping() {
                let Some(p) = map
                    .get(serde_yaml::Value::String("path".into()))
                    .and_then(|v| v.as_str())
                else {
                    anyhow::bail!("compose `env_file` mapping item requires string `path`");
                };
                validate_workspace_compose_ref(p, base_dir, workspace, "env_file", false, true)?;
            } else {
                anyhow::bail!("compose `env_file` sequence item must be string or mapping");
            }
        }
    } else {
        anyhow::bail!("compose `env_file` must be a string or sequence");
    }
    Ok(())
}

fn reject_compose_ref_symlinks(
    raw_ref: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    label: &str,
) -> anyhow::Result<()> {
    let trimmed = raw_ref.trim();
    let joined = if std::path::Path::new(trimmed).is_absolute() {
        std::path::PathBuf::from(trimmed)
    } else {
        base_dir.join(trimmed)
    };
    let ws_canon = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let base_canon = base_dir
        .canonicalize()
        .unwrap_or_else(|_| base_dir.to_path_buf());
    let mut cur_anc = joined.as_path();
    loop {
        if cur_anc == base_dir
            || cur_anc == base_canon
            || cur_anc == workspace
            || cur_anc == ws_canon
        {
            break;
        }
        if let Ok(ameta) = std::fs::symlink_metadata(cur_anc) {
            if ameta.file_type().is_symlink() {
                anyhow::bail!(
                    "compose {label} '{}' traverses or targets symlink '{}', which is refused",
                    joined.display(),
                    cur_anc.display()
                );
            }
        }
        let Some(parent) = cur_anc.parent() else {
            break;
        };
        if parent == cur_anc || parent.as_os_str().is_empty() {
            break;
        }
        cur_anc = parent;
    }
    Ok(())
}

fn validate_compose_label_file_value(
    lf_val: &serde_yaml::Value,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    owner_label: &str,
) -> anyhow::Result<()> {
    let field_label = format!("{owner_label} label_file");
    if let Some(s) = lf_val.as_str() {
        validate_workspace_compose_ref(s, base_dir, workspace, &field_label, false, true)?;
        reject_compose_ref_symlinks(s, base_dir, workspace, &field_label)?;
    } else if let Some(seq) = lf_val.as_sequence() {
        for item in seq {
            let Some(s) = item.as_str() else {
                anyhow::bail!("compose {owner_label} `label_file` sequence items must be strings");
            };
            validate_workspace_compose_ref(s, base_dir, workspace, &field_label, false, true)?;
            reject_compose_ref_symlinks(s, base_dir, workspace, &field_label)?;
        }
    } else {
        anyhow::bail!("compose {owner_label} `label_file` must be a string or sequence of strings");
    }
    Ok(())
}

fn validate_compose_build_value(
    build_val: &serde_yaml::Value,
    svc_name: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
    prior: Option<&ValidatedComposeBuild>,
) -> anyhow::Result<ValidatedComposeBuild> {
    if let Some(ctx_str) = build_val.as_str() {
        let ctx_dir = validate_workspace_compose_ref(
            ctx_str,
            base_dir,
            workspace,
            &format!("service '{svc_name}' build"),
            false,
            true,
        )?;
        dockerfile_references_private_discovery(&ctx_dir.join("Dockerfile"))?;
        Ok(ValidatedComposeBuild {
            service: svc_name.to_string(),
            context_dir: ctx_dir,
            dockerfile: None,
            has_inline_dockerfile: false,
            additional_contexts: Vec::new(),
        })
    } else if let Some(map) = build_val.as_mapping() {
        let ctx_dir = if let Some(ctx_val) = map.get(serde_yaml::Value::String("context".into())) {
            let Some(ctx_str) = ctx_val.as_str() else {
                anyhow::bail!("compose service '{svc_name}' `build.context` must be a string");
            };
            validate_workspace_compose_ref(
                ctx_str,
                base_dir,
                workspace,
                &format!("service '{svc_name}' build.context"),
                false,
                true,
            )?
        } else if let Some(prev) = prior {
            prev.context_dir.clone()
        } else {
            base_dir.to_path_buf()
        };
        let dockerfile = if let Some(df_val) =
            map.get(serde_yaml::Value::String("dockerfile".into()))
        {
            let Some(df_str) = df_val.as_str() else {
                anyhow::bail!("compose service '{svc_name}' `build.dockerfile` must be a string");
            };
            let df_path = validate_workspace_compose_ref(
                df_str,
                &ctx_dir,
                workspace,
                &format!("service '{svc_name}' build.dockerfile"),
                false,
                true,
            )?;
            dockerfile_references_private_discovery(&df_path)?;
            Some(df_path)
        } else if let Some(prev_df) = prior.and_then(|p| p.dockerfile.clone()) {
            dockerfile_references_private_discovery(&prev_df)?;
            Some(prev_df)
        } else {
            dockerfile_references_private_discovery(&ctx_dir.join("Dockerfile"))?;
            None
        };
        let has_inline_dockerfile = if let Some(inline_val) =
            map.get(serde_yaml::Value::String("dockerfile_inline".into()))
        {
            if inline_val
                .as_str()
                .and_then(command_arg_references_private_discovery)
                .is_some()
            {
                anyhow::bail!(
                        "compose service '{svc_name}' `build.dockerfile_inline` references a private discovery path"
                    );
            }
            true
        } else {
            prior.is_some_and(|p| p.has_inline_dockerfile)
        };
        let mut additional_contexts = prior
            .map(|p| p.additional_contexts.clone())
            .unwrap_or_default();
        if let Some(add_ctx) = map.get(serde_yaml::Value::String("additional_contexts".into())) {
            if let Some(ac_map) = add_ctx.as_mapping() {
                for (k, v) in ac_map {
                    let Some(k_str) = k.as_str() else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` key must be string"
                        );
                    };
                    let Some(v_str) = v.as_str() else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` value must be string"
                        );
                    };
                    let ac_path = validate_workspace_compose_ref(
                        v_str,
                        base_dir,
                        workspace,
                        &format!("service '{svc_name}' build.additional_contexts"),
                        false,
                        true,
                    )?;
                    additional_contexts.retain(|(ek, _)| ek != k_str);
                    additional_contexts.push((k_str.to_string(), ac_path));
                }
            } else if let Some(ac_seq) = add_ctx.as_sequence() {
                for item in ac_seq {
                    let Some(s) = item.as_str() else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` item must be string"
                        );
                    };
                    let Some((lhs, rhs)) = s.split_once('=') else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` item '{s}' must be key=path"
                        );
                    };
                    let ac_path = validate_workspace_compose_ref(
                        rhs,
                        base_dir,
                        workspace,
                        &format!("service '{svc_name}' build.additional_contexts"),
                        false,
                        true,
                    )?;
                    let k_str = lhs.trim();
                    additional_contexts.retain(|(ek, _)| ek != k_str);
                    additional_contexts.push((k_str.to_string(), ac_path));
                }
            } else {
                anyhow::bail!(
                    "compose service '{svc_name}' `build.additional_contexts` must be mapping or sequence"
                );
            }
        }
        if map.get(serde_yaml::Value::String("ssh".into())).is_some() {
            anyhow::bail!(
                "compose service '{svc_name}' `build.ssh` host SSH agent forwarding is blocked"
            );
        }
        if let Some(priv_val) = map.get(serde_yaml::Value::String("privileged".into())) {
            if !matches!(
                priv_val,
                serde_yaml::Value::Null | serde_yaml::Value::Bool(false)
            ) {
                anyhow::bail!("compose service '{svc_name}' `build.privileged` is blocked");
            }
        }
        if let Some(ent_val) = map.get(serde_yaml::Value::String("entitlements".into())) {
            if !ent_val.is_null() {
                let is_empty_seq = ent_val.as_sequence().is_some_and(Vec::is_empty);
                if !is_empty_seq {
                    anyhow::bail!("compose service '{svc_name}' `build.entitlements` is blocked");
                }
            }
        }
        if let Some(net_val) = map.get(serde_yaml::Value::String("network".into())) {
            if !net_val.is_null() {
                let Some(n) = net_val.as_str() else {
                    anyhow::bail!("compose service '{svc_name}' `build.network` must be a string");
                };
                if n.trim().eq_ignore_ascii_case("host") || n.contains('$') {
                    anyhow::bail!("compose service '{svc_name}' `build.network: host` is blocked");
                }
            }
        }
        Ok(ValidatedComposeBuild {
            service: svc_name.to_string(),
            context_dir: ctx_dir,
            dockerfile,
            has_inline_dockerfile,
            additional_contexts,
        })
    } else {
        anyhow::bail!("compose service '{svc_name}' `build` must be a string or mapping");
    }
}

fn validate_compose_command_value(
    cmd_val: &serde_yaml::Value,
    owner_label: &str,
    field: &str,
) -> anyhow::Result<()> {
    match cmd_val {
        serde_yaml::Value::Null => Ok(()),
        serde_yaml::Value::String(s) => {
            if let Some(priv_dir) = command_arg_references_private_discovery(s) {
                anyhow::bail!(
                    "compose {owner_label} `{field}` references private discovery directory '{priv_dir}'"
                );
            }
            Ok(())
        }
        serde_yaml::Value::Sequence(seq) => {
            for item in seq {
                if let Some(s) = item.as_str() {
                    if let Some(priv_dir) = command_arg_references_private_discovery(s) {
                        anyhow::bail!(
                            "compose {owner_label} `{field}` references private discovery directory '{priv_dir}'"
                        );
                    }
                }
            }
            Ok(())
        }
        _ => anyhow::bail!("compose {owner_label} `{field}` must be string or sequence"),
    }
}

pub fn dockerfile_bytes_reference_private_discovery(
    bytes: &[u8],
    dockerfile_label: &std::path::Path,
) -> anyhow::Result<()> {
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(priv_dir) = command_arg_references_private_discovery(trimmed) {
            anyhow::bail!(
                "Dockerfile '{}' references private discovery directory '{priv_dir}'",
                dockerfile_label.display()
            );
        }
    }
    Ok(())
}

pub fn dockerfile_references_private_discovery(dockerfile: &std::path::Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(dockerfile) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => return Ok(()),
        Ok(_) | Err(_) => {}
    }
    let file =
        crate::safety::source_context::open_broad_discovery_regular(dockerfile).map_err(|e| {
            anyhow::anyhow!(
                "Refusing Dockerfile '{}' (must be regular single-link file): {e}",
                dockerfile.display()
            )
        })?;
    let bytes = crate::tools::file::read_handle_to_bytes_capped(file, 1024 * 1024)?;
    dockerfile_bytes_reference_private_discovery(&bytes, dockerfile)
}
