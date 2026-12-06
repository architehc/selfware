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

pub fn is_safe_host_mount(host: &str) -> bool {
    let workspace = crate::tools::workspace_root::current_path();
    is_safe_host_mount_in_workspace(host, &workspace)
}

pub(crate) fn is_safe_host_mount_in_workspace(host: &str, workspace: &std::path::Path) -> bool {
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

    if !host_path_is_safe(clean, workspace, false) {
        return false;
    }
    // Judge the resolved destination unconditionally, even when canonicalization
    // preserves the caller's spelling on case-preserving APFS/NTFS volumes.
    // On macOS, `/tmp` canonicalizes to `/private/tmp`; allow that canonical
    // root only when the caller explicitly spelled `/tmp` (never `/private/tmp`
    // or a symlink pointing at `/private/tmp`).
    let spelled_is_tmp = is_spelled_tmp_root(clean);
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let resolved = crate::safety::checker::validation::resolve_volume_host_path(clean, &root);
    host_path_is_safe(&resolved, &root, spelled_is_tmp)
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
    let clean_path = std::path::Path::new(clean);
    let in_workspace =
        clean_path.starts_with(workspace) || clean_path.starts_with(&workspace_canon);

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

    // Disallow credential directories, private coding-agent state, selfware config, and git metadata
    for seg in &segs {
        if matches!(
            *seg,
            ".ssh"
                | ".aws"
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
        ) {
            return false;
        }
    }
    let trimmed = lower.trim_end_matches('/');
    for multi in [".config/gcloud", "library/keychains"] {
        if trimmed == multi
            || trimmed.starts_with(&format!("{multi}/"))
            || trimmed.ends_with(&format!("/{multi}"))
            || lower.contains(&format!("/{multi}/"))
        {
            return false;
        }
    }

    true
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

/// Enumerate existing private discovery entries (`.git`, `.selfware`,
/// `.claude`, `.codex`, `.agents`, `.qwen`, `.superpowers`) inside `host_dir`
/// as `(relative_forward_slash_path, is_dir)` pairs, pruning recursion at each
/// matched directory so large `.git/objects` trees are never traversed.
pub fn existing_private_discovery_subpaths(host_dir: &std::path::Path) -> Vec<(String, bool)> {
    if !host_dir.is_dir() {
        return Vec::new();
    }
    let mut found: Vec<(String, bool)> = Vec::new();
    let mut it = walkdir::WalkDir::new(host_dir)
        .follow_links(false)
        .into_iter();
    while let Some(Ok(entry)) = it.next() {
        if entry.depth() == 0 {
            continue;
        }
        if crate::safety::source_context::is_private_discovery_dir_name(entry.file_name()) {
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
                    let is_dir = entry.file_type().is_dir();
                    found.push((rel_slash, is_dir));
                }
            }
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
        }
    }
    found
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
}

#[derive(Debug, Clone)]
pub struct ValidatedComposeProject {
    pub primary_file: std::path::PathBuf,
    pub extra_files: Vec<std::path::PathBuf>,
    pub bind_mounts: Vec<ValidatedComposeBindMount>,
}

pub fn has_default_compose_file(project_dir: &std::path::Path) -> bool {
    DEFAULT_COMPOSE_FILENAMES
        .iter()
        .any(|name| project_dir.join(name).exists())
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
    if trimmed.contains("${") || trimmed.contains('\0') {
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
        canon
    } else if must_exist {
        anyhow::bail!("compose {label} '{}' does not exist", joined.display());
    } else {
        // Check nearest existing ancestor for symlink escape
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
                break;
            }
            anc = p.parent();
        }
        lexical
    };

    if check_denied_patterns {
        let safety = crate::tools::file::resolve_safety_config(None);
        let rel_str = resolved
            .strip_prefix(&ws_canon)
            .unwrap_or(&resolved)
            .to_string_lossy();
        for pat in &safety.denied_paths {
            if let Ok(glob_pat) = glob::Pattern::new(&crate::safety::checker::to_glob_form(pat)) {
                let candidate_glob = crate::safety::checker::to_glob_form(&rel_str);
                let full_glob = crate::safety::checker::to_glob_form(&resolved.to_string_lossy());
                if glob_pat.matches_with(
                    &candidate_glob,
                    crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS,
                ) || glob_pat.matches_with(
                    &full_glob,
                    crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS,
                ) {
                    anyhow::bail!(
                        "compose {label} '{}' matches denied path pattern '{pat}'",
                        resolved.display()
                    );
                }
            }
        }
    }

    Ok(resolved)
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

    let (primary_file, extra_files) = if let Some(f) = explicit_file {
        if f.trim_start().starts_with('-') {
            anyhow::bail!("compose file '{f}' must not start with '-'");
        }
        let primary =
            validate_workspace_compose_ref(f, &project_canon, &ws_canon, "file", true, true)?;
        (primary, Vec::new())
    } else {
        let Some(found_name) = DEFAULT_COMPOSE_FILENAMES
            .iter()
            .copied()
            .find(|name| project_canon.join(name).exists())
        else {
            anyhow::bail!(
                "No compose file found in {} (expected one of: {})",
                project_canon.display(),
                DEFAULT_COMPOSE_FILENAMES.join(", ")
            );
        };
        let primary = validate_workspace_compose_ref(
            found_name,
            &project_canon,
            &ws_canon,
            "file",
            true,
            true,
        )?;
        let mut extras = Vec::new();
        for over_name in DEFAULT_COMPOSE_OVERRIDES {
            if project_canon.join(over_name).exists() {
                let over_path = validate_workspace_compose_ref(
                    over_name,
                    &project_canon,
                    &ws_canon,
                    "override file",
                    true,
                    true,
                )?;
                extras.push(over_path);
            }
        }
        (primary, extras)
    };

    let mut visited = std::collections::HashSet::new();
    let mut bind_mounts = Vec::new();
    validate_compose_file_recursive(
        &primary_file,
        &project_canon,
        &ws_canon,
        0,
        &mut visited,
        &mut bind_mounts,
    )?;
    for extra in &extra_files {
        validate_compose_file_recursive(
            extra,
            &project_canon,
            &ws_canon,
            0,
            &mut visited,
            &mut bind_mounts,
        )?;
    }

    Ok(ValidatedComposeProject {
        primary_file,
        extra_files,
        bind_mounts,
    })
}

fn validate_compose_file_recursive(
    compose_file: &std::path::Path,
    project_dir: &std::path::Path,
    workspace: &std::path::Path,
    depth: usize,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    bind_mounts: &mut Vec<ValidatedComposeBindMount>,
) -> anyhow::Result<()> {
    const MAX_COMPOSE_INCLUDE_DEPTH: usize = 16;
    if depth > MAX_COMPOSE_INCLUDE_DEPTH {
        anyhow::bail!(
            "compose include/extends nesting exceeded maximum depth ({MAX_COMPOSE_INCLUDE_DEPTH})"
        );
    }

    let canon_file = compose_file.canonicalize().map_err(|e| {
        anyhow::anyhow!(
            "Failed to canonicalize compose file '{}': {e}",
            compose_file.display()
        )
    })?;
    if !visited.insert(canon_file.clone()) {
        return Ok(());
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
    let Some(root_map) = doc.as_mapping() else {
        anyhow::bail!(
            "Compose file '{}' top-level YAML value must be a mapping",
            canon_file.display()
        );
    };

    let file_dir = canon_file.parent().unwrap_or(project_dir);

    // 1. Top-level `include`
    if let Some(inc_val) = root_map.get(serde_yaml::Value::String("include".into())) {
        let Some(inc_seq) = inc_val.as_sequence() else {
            anyhow::bail!("compose `include` must be a sequence");
        };
        for item in inc_seq {
            if let Some(s) = item.as_str() {
                let inc_path =
                    validate_workspace_compose_ref(s, file_dir, workspace, "include", true, true)?;
                let inc_proj = inc_path.parent().unwrap_or(file_dir).to_path_buf();
                validate_compose_file_recursive(
                    &inc_path,
                    &inc_proj,
                    workspace,
                    depth + 1,
                    visited,
                    bind_mounts,
                )?;
            } else if let Some(map) = item.as_mapping() {
                let inc_proj_dir = if let Some(pd) =
                    map.get(serde_yaml::Value::String("project_directory".into()))
                {
                    let Some(pd_str) = pd.as_str() else {
                        anyhow::bail!("compose `include.project_directory` must be a string");
                    };
                    validate_workspace_compose_ref(
                        pd_str,
                        file_dir,
                        workspace,
                        "include.project_directory",
                        true,
                        false,
                    )?
                } else {
                    file_dir.to_path_buf()
                };

                if let Some(ef) = map.get(serde_yaml::Value::String("env_file".into())) {
                    validate_compose_env_file_value(ef, &inc_proj_dir, workspace)?;
                }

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
                for p_str in paths_to_load {
                    let inc_path = validate_workspace_compose_ref(
                        &p_str,
                        file_dir,
                        workspace,
                        "include.path",
                        true,
                        true,
                    )?;
                    validate_compose_file_recursive(
                        &inc_path,
                        &inc_proj_dir,
                        workspace,
                        depth + 1,
                        visited,
                        bind_mounts,
                    )?;
                }
            } else {
                anyhow::bail!("compose `include` entry must be a string or mapping");
            }
        }
    }

    // 2. Top-level `volumes` (check `driver_opts.device` and record declared named volumes)
    let mut declared_named_volumes = std::collections::HashSet::new();
    if let Some(vols_val) = root_map.get(serde_yaml::Value::String("volumes".into())) {
        if !vols_val.is_null() {
            let Some(vols_map) = vols_val.as_mapping() else {
                anyhow::bail!("compose top-level `volumes` must be a mapping");
            };
            for (v_key, v_def) in vols_map {
                let Some(v_name) = v_key.as_str() else {
                    anyhow::bail!("compose top-level volume key must be a string");
                };
                declared_named_volumes.insert(v_name.to_string());
                if let Some(v_map) = v_def.as_mapping() {
                    if let Some(ext) = v_map.get(serde_yaml::Value::String("external".into())) {
                        if ext == &serde_yaml::Value::Bool(true) || ext.is_mapping() {
                            anyhow::bail!(
                                "compose top-level volume '{v_name}' sets `external: true`, which is blocked"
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
                        if let Some(dev_val) = d_map.get(serde_yaml::Value::String("device".into()))
                        {
                            let Some(dev_str) = yaml_scalar_str(dev_val) else {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts.device` must be a string"
                                );
                            };
                            if dev_str.contains("${") {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts.device` may not use interpolation"
                                );
                            }
                            let host_candidate = resolve_compose_host_str(&dev_str, file_dir);
                            if !is_safe_host_mount_in_workspace(&host_candidate, workspace) {
                                anyhow::bail!(
                                    "compose volume '{v_name}' `driver_opts.device` '{}' is blocked by host mount policy",
                                    dev_str
                                );
                            }
                        }
                    }
                }
            }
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

                // Privileged check
                if let Some(priv_val) = svc.get(serde_yaml::Value::String("privileged".into())) {
                    let is_priv = match priv_val {
                        serde_yaml::Value::Bool(b) => *b,
                        serde_yaml::Value::String(s) => {
                            s.contains("${")
                                || matches!(
                                    s.trim().to_ascii_lowercase().as_str(),
                                    "true" | "yes" | "1" | "on"
                                )
                        }
                        serde_yaml::Value::Number(n) => n.as_i64() != Some(0),
                        serde_yaml::Value::Null => false,
                        _ => true,
                    };
                    if is_priv {
                        anyhow::bail!(
                            "compose service '{svc_name}' sets `privileged: true`, which is blocked"
                        );
                    }
                }

                // Host namespaces check
                for ns_key in ["network_mode", "pid", "ipc", "userns_mode", "uts", "cgroup"] {
                    if let Some(ns_val) = svc.get(serde_yaml::Value::String(ns_key.into())) {
                        let Some(ns_str) = yaml_scalar_str(ns_val) else {
                            anyhow::bail!(
                                "compose service '{svc_name}' `{ns_key}` must be a string"
                            );
                        };
                        let ns_lower = ns_str.trim().to_ascii_lowercase();
                        if ns_str.contains("${")
                            || ns_lower == "host"
                            || ns_lower.starts_with("host:")
                            || ns_lower.starts_with("container:")
                        {
                            anyhow::bail!(
                                "compose service '{svc_name}' sets `{ns_key}: {ns_str}`, which is blocked"
                            );
                        }
                    }
                }

                // `extends`
                if let Some(ext_val) = svc.get(serde_yaml::Value::String("extends".into())) {
                    if let Some(ext_map) = ext_val.as_mapping() {
                        if let Some(ext_file) =
                            ext_map.get(serde_yaml::Value::String("file".into()))
                        {
                            let Some(ext_file_str) = ext_file.as_str() else {
                                anyhow::bail!(
                                    "compose service '{svc_name}' `extends.file` must be a string"
                                );
                            };
                            let ext_path = validate_workspace_compose_ref(
                                ext_file_str,
                                file_dir,
                                workspace,
                                &format!("service '{svc_name}' extends.file"),
                                true,
                                true,
                            )?;
                            let ext_proj = ext_path.parent().unwrap_or(file_dir).to_path_buf();
                            validate_compose_file_recursive(
                                &ext_path,
                                &ext_proj,
                                workspace,
                                depth + 1,
                                visited,
                                bind_mounts,
                            )?;
                        }
                    } else if ext_val.as_str().is_none() {
                        anyhow::bail!(
                            "compose service '{svc_name}' `extends` must be a mapping or string"
                        );
                    }
                }

                // `env_file`
                if let Some(ef_val) = svc.get(serde_yaml::Value::String("env_file".into())) {
                    validate_compose_env_file_value(ef_val, file_dir, workspace)?;
                }

                // `build`
                if let Some(build_val) = svc.get(serde_yaml::Value::String("build".into())) {
                    validate_compose_build_value(build_val, svc_name, file_dir, workspace)?;
                }

                // `devices`
                if let Some(devs_val) = svc.get(serde_yaml::Value::String("devices".into())) {
                    let Some(devs_seq) = devs_val.as_sequence() else {
                        anyhow::bail!("compose service '{svc_name}' `devices` must be a sequence");
                    };
                    for dev_item in devs_seq {
                        if let Some(dev_str) = dev_item.as_str() {
                            if dev_str.contains("${") {
                                anyhow::bail!(
                                    "compose service '{svc_name}' device '{dev_str}' may not use interpolation"
                                );
                            }
                            let host_part = dev_str.split(':').next().unwrap_or(dev_str);
                            let resolved_host = resolve_compose_host_str(host_part, file_dir);
                            if !is_safe_host_mount_in_workspace(&resolved_host, workspace) {
                                anyhow::bail!(
                                    "compose service '{svc_name}' device '{dev_str}' is blocked by host mount policy"
                                );
                            }
                        } else if let Some(dev_map) = dev_item.as_mapping() {
                            let Some(src) = dev_map
                                .get(serde_yaml::Value::String("source".into()))
                                .and_then(|v| v.as_str())
                            else {
                                anyhow::bail!(
                                    "compose service '{svc_name}' device mapping requires string `source`"
                                );
                            };
                            if src.contains("${") {
                                anyhow::bail!(
                                    "compose service '{svc_name}' device source '{src}' may not use interpolation"
                                );
                            }
                            let resolved_host = resolve_compose_host_str(src, file_dir);
                            if !is_safe_host_mount_in_workspace(&resolved_host, workspace) {
                                anyhow::bail!(
                                    "compose service '{svc_name}' device '{src}' is blocked by host mount policy"
                                );
                            }
                        } else {
                            anyhow::bail!(
                                "compose service '{svc_name}' device entry must be string or mapping"
                            );
                        }
                    }
                }

                // `volumes`
                if let Some(vols_val) = svc.get(serde_yaml::Value::String("volumes".into())) {
                    let Some(vols_seq) = vols_val.as_sequence() else {
                        anyhow::bail!("compose service '{svc_name}' `volumes` must be a sequence");
                    };
                    for vol_item in vols_seq {
                        if let Some(vol_str) = vol_item.as_str() {
                            if vol_str.contains("${") || vol_str.contains(SHELL_METACHARACTERS) {
                                anyhow::bail!(
                                    "compose service '{svc_name}' volume '{vol_str}' contains blocked interpolation or metacharacters"
                                );
                            }
                            if !vol_str.contains(':') {
                                // Anonymous container volume (e.g. `/var/lib/data`)
                                if !vol_str.starts_with('/') {
                                    anyhow::bail!(
                                        "compose service '{svc_name}' volume '{vol_str}' must be an absolute container path or host:container spec"
                                    );
                                }
                                continue;
                            }
                            let Some((host_raw, target, opts)) = parse_volume_spec_parts(vol_str)
                            else {
                                anyhow::bail!(
                                    "compose service '{svc_name}' has invalid volume spec '{vol_str}'"
                                );
                            };
                            if is_plain_named_volume(host_raw)
                                && declared_named_volumes.contains(host_raw)
                            {
                                continue;
                            }
                            let resolved_host = resolve_compose_host_str(host_raw, file_dir);
                            let full_spec = match opts {
                                Some(o) => format!("{resolved_host}:{target}:{o}"),
                                None => format!("{resolved_host}:{target}"),
                            };
                            if !validate_volume_spec_in_workspace(&full_spec, workspace) {
                                anyhow::bail!(
                                    "compose service '{svc_name}' volume '{vol_str}' is blocked by host mount policy"
                                );
                            }
                            bind_mounts.push(ValidatedComposeBindMount {
                                service: svc_name.to_string(),
                                host_path: std::path::PathBuf::from(resolved_host),
                                target: target.to_string(),
                            });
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
                                    "compose service '{svc_name}' long-syntax volume requires string `target`"
                                );
                            };
                            if target.contains("${") || !target.starts_with('/') {
                                anyhow::bail!(
                                    "compose service '{svc_name}' volume target '{target}' must be a literal absolute container path"
                                );
                            }
                            match vol_type {
                                "tmpfs" => {}
                                "volume" => {
                                    if let Some(src) = vol_map
                                        .get(serde_yaml::Value::String("source".into()))
                                        .and_then(|v| v.as_str())
                                    {
                                        if src.contains("${")
                                            || !is_plain_named_volume(src)
                                            || !declared_named_volumes.contains(src)
                                        {
                                            anyhow::bail!(
                                                "compose service '{svc_name}' volume source '{src}' is not a declared top-level named volume"
                                            );
                                        }
                                    }
                                }
                                "bind" => {
                                    let Some(src) = vol_map
                                        .get(serde_yaml::Value::String("source".into()))
                                        .and_then(|v| v.as_str())
                                    else {
                                        anyhow::bail!(
                                            "compose service '{svc_name}' bind mount requires string `source`"
                                        );
                                    };
                                    if src.contains("${") {
                                        anyhow::bail!(
                                            "compose service '{svc_name}' bind source '{src}' may not use interpolation"
                                        );
                                    }
                                    let resolved_host = resolve_compose_host_str(src, file_dir);
                                    let full_spec = format!("{resolved_host}:{target}");
                                    if !validate_volume_spec_in_workspace(&full_spec, workspace) {
                                        anyhow::bail!(
                                            "compose service '{svc_name}' bind mount '{src}:{target}' is blocked by host mount policy"
                                        );
                                    }
                                    bind_mounts.push(ValidatedComposeBindMount {
                                        service: svc_name.to_string(),
                                        host_path: std::path::PathBuf::from(resolved_host),
                                        target: target.to_string(),
                                    });
                                }
                                other => {
                                    anyhow::bail!(
                                        "compose service '{svc_name}' uses unsupported volume type '{other}'"
                                    );
                                }
                            }
                        } else {
                            anyhow::bail!(
                                "compose service '{svc_name}' volume entry must be a string or mapping"
                            );
                        }
                    }
                }

                // `command` and `entrypoint` private discovery inspection
                for cmd_field in ["command", "entrypoint"] {
                    if let Some(cmd_val) = svc.get(serde_yaml::Value::String(cmd_field.into())) {
                        validate_compose_command_value(cmd_val, svc_name, cmd_field)?;
                    }
                }
            }
        }
    }

    Ok(())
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
    // Preserve `..` segments if any so `is_safe_host_mount_in_workspace` still sees and rejects them.
    if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
        return trimmed.to_string();
    }
    let rel = trimmed.strip_prefix("./").unwrap_or(trimmed);
    if rel == "." || rel.is_empty() {
        base_dir.to_string_lossy().into_owned()
    } else {
        base_dir.join(rel).to_string_lossy().into_owned()
    }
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

fn validate_compose_build_value(
    build_val: &serde_yaml::Value,
    svc_name: &str,
    base_dir: &std::path::Path,
    workspace: &std::path::Path,
) -> anyhow::Result<()> {
    if let Some(ctx_str) = build_val.as_str() {
        validate_workspace_compose_ref(
            ctx_str,
            base_dir,
            workspace,
            &format!("service '{svc_name}' build"),
            false,
            true,
        )?;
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
        } else {
            base_dir.to_path_buf()
        };
        if let Some(df_val) = map.get(serde_yaml::Value::String("dockerfile".into())) {
            let Some(df_str) = df_val.as_str() else {
                anyhow::bail!("compose service '{svc_name}' `build.dockerfile` must be a string");
            };
            validate_workspace_compose_ref(
                df_str,
                &ctx_dir,
                workspace,
                &format!("service '{svc_name}' build.dockerfile"),
                false,
                true,
            )?;
        }
        if map
            .get(serde_yaml::Value::String("dockerfile_inline".into()))
            .and_then(|v| v.as_str())
            .and_then(command_arg_references_private_discovery)
            .is_some()
        {
            anyhow::bail!(
                "compose service '{svc_name}' `build.dockerfile_inline` references a private discovery path"
            );
        }
        if let Some(add_ctx) = map.get(serde_yaml::Value::String("additional_contexts".into())) {
            if let Some(ac_map) = add_ctx.as_mapping() {
                for (_, v) in ac_map {
                    let Some(v_str) = v.as_str() else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` value must be string"
                        );
                    };
                    validate_workspace_compose_ref(
                        v_str,
                        base_dir,
                        workspace,
                        &format!("service '{svc_name}' build.additional_contexts"),
                        false,
                        true,
                    )?;
                }
            } else if let Some(ac_seq) = add_ctx.as_sequence() {
                for item in ac_seq {
                    let Some(s) = item.as_str() else {
                        anyhow::bail!(
                            "compose service '{svc_name}' `build.additional_contexts` item must be string"
                        );
                    };
                    let rhs = s.split_once('=').map(|(_, r)| r).unwrap_or(s);
                    validate_workspace_compose_ref(
                        rhs,
                        base_dir,
                        workspace,
                        &format!("service '{svc_name}' build.additional_contexts"),
                        false,
                        true,
                    )?;
                }
            } else {
                anyhow::bail!(
                    "compose service '{svc_name}' `build.additional_contexts` must be mapping or sequence"
                );
            }
        }
        if let Some(net_val) = map.get(serde_yaml::Value::String("network".into())) {
            if net_val
                .as_str()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case("host") || n.contains("${"))
            {
                anyhow::bail!("compose service '{svc_name}' `build.network: host` is blocked");
            }
        }
    } else {
        anyhow::bail!("compose service '{svc_name}' `build` must be a string or mapping");
    }
    Ok(())
}

fn validate_compose_command_value(
    cmd_val: &serde_yaml::Value,
    svc_name: &str,
    field: &str,
) -> anyhow::Result<()> {
    match cmd_val {
        serde_yaml::Value::Null => Ok(()),
        serde_yaml::Value::String(s) => {
            if let Some(priv_dir) = command_arg_references_private_discovery(s) {
                anyhow::bail!(
                    "compose service '{svc_name}' `{field}` references private discovery directory '{priv_dir}'"
                );
            }
            Ok(())
        }
        serde_yaml::Value::Sequence(seq) => {
            for item in seq {
                if let Some(s) = item.as_str() {
                    if let Some(priv_dir) = command_arg_references_private_discovery(s) {
                        anyhow::bail!(
                            "compose service '{svc_name}' `{field}` references private discovery directory '{priv_dir}'"
                        );
                    }
                }
            }
            Ok(())
        }
        _ => anyhow::bail!("compose service '{svc_name}' `{field}` must be string or sequence"),
    }
}

pub fn dockerfile_references_private_discovery(dockerfile: &std::path::Path) -> anyhow::Result<()> {
    if !dockerfile.is_file() {
        return Ok(());
    }
    let text = crate::tools::file::read_to_string_capped(dockerfile, 1024 * 1024)?;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(priv_dir) = command_arg_references_private_discovery(trimmed) {
            anyhow::bail!(
                "Dockerfile '{}' references private discovery directory '{priv_dir}'",
                dockerfile.display()
            );
        }
    }
    Ok(())
}
