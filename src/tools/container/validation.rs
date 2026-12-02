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

pub fn validate_volume_spec(spec: &str) -> bool {
    if spec.contains(SHELL_METACHARACTERS) {
        return false;
    }
    // Support Windows drive-letter host paths (e.g. `C:\host:/container[:ro]`).
    let bytes = spec.as_bytes();
    let has_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let (host, rest) = if has_win_drive {
        let Some(sep_offset) = spec[2..].find(':') else {
            return false;
        };
        let split_at = 2 + sep_offset;
        (&spec[..split_at], &spec[split_at + 1..])
    } else {
        let Some(sep_offset) = spec.find(':') else {
            return false;
        };
        (&spec[..sep_offset], &spec[sep_offset + 1..])
    };
    let rest_parts: Vec<&str> = rest.splitn(2, ':').collect();
    let (container, opts_valid) = match rest_parts.len() {
        1 => (rest_parts[0], true),
        2 => (
            rest_parts[0],
            matches!(
                rest_parts[1],
                "ro" | "rw" | "z" | "Z" | "ro,z" | "rw,z" | "ro,Z" | "rw,Z"
            ),
        ),
        _ => return false,
    };

    if !opts_valid || host.is_empty() || container.is_empty() || !container.starts_with('/') {
        return false;
    }

    is_safe_host_mount(host)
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
