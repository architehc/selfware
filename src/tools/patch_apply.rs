use super::workspace_root::CommandRootExt;
use super::Tool;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;

/// True when the diff creates, converts, or retargets a symbolic link (git
/// file mode 120000).
///
/// Unified diffs encode symlinks as file entries with mode `120000`; without
/// this check `git apply` happily materialises an in-repo symlink whose
/// target can be any host path (`link:/etc/shadow`). Path validation of the
/// leaf filename never sees the target, so the entry itself must be refused.
///
/// The default is to deny symlink-touching diffs ENTIRELY (fail-closed): a
/// newly created symlink and a retargeted existing symlink are equally able
/// to point at sensitive host files, and every later tool that reads through
/// the project root would then follow it. There is deliberately no opt-out —
/// if a legitimate symlink workflow ever appears, an explicit allowlist for
/// *known* in-repo targets should be designed, not added as a blanket flag.
fn diff_touches_symlink_mode(diff: &str) -> bool {
    let is_disallowed_mode = |raw: &str| -> bool {
        let Some(tok) = raw.split_whitespace().next() else {
            return true;
        };
        let tok = tok.strip_prefix('+').unwrap_or(tok);
        if tok.is_empty() || !tok.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            return true;
        }
        let Ok(mode) = u64::from_str_radix(tok, 8) else {
            return true;
        };
        let file_type = mode & 0o170000;
        if file_type == 0o120000 || file_type == 0o160000 {
            return true;
        }
        !matches!(mode, 0o100644 | 0o100755)
    };
    fn strip_mode_prefix(trimmed: &str) -> Option<&str> {
        for prefix in ["new file mode", "deleted file mode", "old mode", "new mode"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    return Some(rest);
                }
            }
        }
        None
    }
    diff.lines().any(|line| {
        let trimmed = line.trim();
        if let Some(rest) = strip_mode_prefix(trimmed) {
            return is_disallowed_mode(rest);
        }
        if trimmed.starts_with("index ") {
            let mut parts = trimmed.split_whitespace();
            let _kw = parts.next();
            let rev_range = parts.next();
            let mode_tok = parts.next();
            if rev_range.is_some_and(|r| r.contains("..")) {
                return mode_tok.is_some_and(is_disallowed_mode);
            }
        }
        false
    })
}

/// Parse a unified diff and return approximate stats and target paths.
///
/// File deletions (`+++ /dev/null`) target the OLD file path (`--- a/<path>`):
/// that is the path the operation actually affects, so it is what must be
/// validated and checkpointed — never `/dev/null`.
fn push_unique_target(targets: &mut Vec<String>, path: &str) {
    let p = path.trim();
    if !p.is_empty() && p != "/dev/null" && !targets.iter().any(|t| t == p) {
        targets.push(p.to_string());
    }
}

/// Strip a single `-p1` path component (matching `git apply` default `-p1`)
/// when `p` does not start with `prefix`, returning both the primary cleaned
/// path and any `-p1`-stripped alias so non-`a/`/`b/` prefixes like `x/foo`
/// cannot bypass `validate_tool_path`.
fn push_diff_header_targets(targets: &mut Vec<String>, raw: &str, prefix: &str) {
    let p = raw.split('\t').next().unwrap_or("").trim();
    if p.is_empty() || p == "/dev/null" {
        return;
    }
    if p.starts_with('"') {
        push_unique_target(targets, p);
        return;
    }
    if let Some(stripped) = p.strip_prefix(prefix) {
        let cleaned = stripped.trim().trim_start_matches('/');
        push_unique_target(targets, cleaned);
        return;
    }
    push_unique_target(targets, p);
    if !prefix.is_empty() {
        if let Some((_, rest)) = p.split_once('/') {
            let stripped = rest.trim().trim_start_matches('/');
            push_unique_target(targets, stripped);
        }
    }
}

/// Strip an optional git `a/` or `b/` diff prefix and trailing timestamp field.
fn clean_diff_header_path<'a>(raw: &'a str, prefix: &str) -> &'a str {
    let p = raw.split('\t').next().unwrap_or("").trim();
    p.strip_prefix(prefix).unwrap_or(p).trim()
}

/// Extract `(a_path, b_path)` from a `diff --git a/<old> b/<new>` header line.
///
/// Handles the standard `a/… b/…` form (splitting on the last `" b/"` occurrence)
/// and `--no-prefix` headers whose two paths contain no spaces.
fn parse_diff_git_header_paths(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim();
    if let Some(a_rest) = rest.strip_prefix("a/") {
        let (a_path, b_path) = a_rest.rsplit_once(" b/")?;
        return Some((a_path.trim(), b_path.trim()));
    }
    let (a_path, b_path) = rest.split_once(' ')?;
    let b_path = b_path.trim();
    if b_path.contains(' ') {
        return None;
    }
    Some((
        a_path.strip_prefix("a/").unwrap_or(a_path),
        b_path.strip_prefix("b/").unwrap_or(b_path),
    ))
}

fn decode_git_c_escapes_preview(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if (b'0'..=b'7').contains(&bytes[i + 1]) {
                let mut val = 0u32;
                let mut count = 0usize;
                while i + 1 + count < bytes.len()
                    && count < 3
                    && (b'0'..=b'7').contains(&bytes[i + 1 + count])
                {
                    val = (val << 3) | u32::from(bytes[i + 1 + count] - b'0');
                    count += 1;
                }
                if val <= u8::MAX as u32 {
                    out.push(val as u8);
                }
                i += 1 + count;
                continue;
            }
            let esc = match bytes[i + 1] {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'\\' => b'\\',
                b'"' => b'"',
                other => other,
            };
            out.push(esc);
            i += 2;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out)
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// Reject diff header paths that use Git C-quoted syntax (e.g. `"b/\056git/config"`)
/// or contain control characters.
pub(crate) fn check_diff_header_safety(diff: &str) -> std::result::Result<(), String> {
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let trimmed = rest.trim();
            if trimmed.contains('"') || rest.chars().any(|c| c.is_control()) {
                let preview = decode_git_c_escapes_preview(trimmed);
                return Err(format!(
                    "patch_apply rejects quoted or control-character diff header: {} (decoded: {})",
                    line, preview
                ));
            }
        } else if let Some(rest) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("rename to "))
            .or_else(|| line.strip_prefix("copy from "))
            .or_else(|| line.strip_prefix("copy to "))
        {
            let p = rest.split('\t').next().unwrap_or("").trim();
            if p.contains('"')
                || rest.chars().any(|c| c.is_control() && c != '\t')
                || p.chars().any(|c| c.is_control())
            {
                let preview = decode_git_c_escapes_preview(p);
                return Err(format!(
                    "patch_apply rejects quoted or control-character rename/copy header: {} (decoded: {})",
                    line, preview
                ));
            }
        } else if let Some(rest) = line
            .strip_prefix("--- ")
            .or_else(|| line.strip_prefix("+++ "))
        {
            let p = rest.split('\t').next().unwrap_or("").trim();
            if p.contains('"')
                || rest.chars().any(|c| c.is_control() && c != '\t')
                || p.chars().any(|c| c.is_control())
            {
                let preview = decode_git_c_escapes_preview(p);
                return Err(format!(
                    "patch_apply rejects quoted or control-character file header: {} (decoded: {})",
                    line, preview
                ));
            }
        }
    }
    Ok(())
}

/// Unsupported path-rebasing or path-override fields explicitly rejected by `patch_apply` (`P0 #5b`).
const FORBIDDEN_PATCH_APPLY_PATH_FIELDS: &[&str] = &[
    "workdir",
    "working_dir",
    "working_directory",
    "cwd",
    "dir",
    "directory",
    "root",
    "workspace_root",
    "repo_root",
    "base_dir",
    "path",
    "file_path",
    "file",
    "filepath",
];

/// Validate `patch_apply` JSON arguments, rejecting `workdir` / `cwd` / `directory` / `root`
/// and any other unsupported argument field so staging, TOCTOU revalidation, and execution
/// never disagree on how diff paths resolve (`P0 #5b`).
pub(crate) fn validate_patch_apply_args(args: &Value) -> Result<(&str, bool)> {
    let obj = args
        .as_object()
        .ok_or_else(|| anyhow!("patch_apply arguments must be a JSON object"))?;

    for &forbidden in FORBIDDEN_PATCH_APPLY_PATH_FIELDS {
        if obj.contains_key(forbidden) {
            anyhow::bail!(
                "patch_apply rejects unsupported path-rebasing argument '{}'; diff targets always resolve relative to workspace_root",
                forbidden
            );
        }
    }
    for key in obj.keys() {
        if !matches!(key.as_str(), "diff" | "allow_3way") {
            anyhow::bail!(
                "patch_apply rejects unsupported argument '{}'; only 'diff' and 'allow_3way' are accepted",
                key
            );
        }
    }

    let diff = obj
        .get("diff")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing diff"))?;
    if diff.trim().is_empty() {
        return Err(anyhow!("diff is empty"));
    }

    let allow_3way = match obj.get("allow_3way") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => anyhow::bail!("patch_apply argument 'allow_3way' must be a boolean"),
    };

    Ok((diff, allow_3way))
}

fn validate_and_strip_authoritative_rel_path(
    raw: &str,
    strip_prefix_opt: Option<&str>,
) -> Result<Option<String>> {
    let token = raw.split('\t').next().unwrap_or("").trim();
    if token.is_empty() || token == "/dev/null" {
        return Ok(None);
    }
    if token.contains('"') || token.contains('\0') || token.chars().any(char::is_control) {
        anyhow::bail!(
            "patch_apply rejects quoted or control-character path '{}'",
            token
        );
    }
    if token.starts_with('/') {
        anyhow::bail!("patch_apply rejects absolute paths: {}", token);
    }
    let cleaned = match strip_prefix_opt {
        Some(pfx) => token.strip_prefix(pfx).unwrap_or(token).trim(),
        None => token,
    };
    if cleaned.is_empty() || cleaned == "/dev/null" {
        return Ok(None);
    }
    if cleaned.starts_with('/') {
        anyhow::bail!("patch_apply rejects absolute paths: {}", token);
    }
    if cleaned.contains("..")
        || Path::new(cleaned)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        anyhow::bail!(
            "patch_apply rejects paths with parent-directory escapes: {}",
            cleaned
        );
    }
    if crate::safety::source_context::path_contains_private_discovery_state(Path::new(cleaned)) {
        anyhow::bail!(
            "patch_apply rejects private discovery directory path: {}",
            cleaned
        );
    }
    Ok(Some(cleaned.to_string()))
}

/// Extract validated, deduplicated workspace-relative target paths from `patch_apply` `args` (`P0 #5b`).
pub(crate) fn extract_authoritative_patch_rel_targets(args: &Value) -> Result<Vec<String>> {
    let (diff, _allow_3way) = validate_patch_apply_args(args)?;

    if diff_touches_symlink_mode(diff) {
        anyhow::bail!(
            "patch_apply refuses diffs that create or retarget symlinks (mode 120000): \
             an in-repo symlink can point at sensitive host files"
        );
    }
    if let Err(msg) = check_diff_header_safety(diff) {
        anyhow::bail!("{msg}");
    }

    let mut rel_targets = BTreeSet::new();
    let mut old_rem = 0usize;
    let mut new_rem = 0usize;
    let mut saw_git_binary_without_targets = false;
    let mut cur_section_has_path = false;

    for line in diff.lines() {
        if old_rem > 0 || new_rem > 0 {
            if line.starts_with('\\') {
                continue;
            }
            if line.starts_with('+') {
                new_rem = new_rem.saturating_sub(1);
                continue;
            }
            if line.starts_with('-') {
                old_rem = old_rem.saturating_sub(1);
                continue;
            }
            if line.starts_with(' ') || line.is_empty() {
                old_rem = old_rem.saturating_sub(1);
                new_rem = new_rem.saturating_sub(1);
                continue;
            }
            old_rem = 0;
            new_rem = 0;
        }

        if let Some(rest) = line.strip_prefix("diff --git ") {
            cur_section_has_path = false;
            let trimmed = rest.trim();
            let (a_raw, b_raw) = if let Some(a_rest) = trimmed.strip_prefix("a/") {
                a_rest.rsplit_once(" b/").ok_or_else(|| {
                    anyhow!(
                        "git could not parse malformed 'diff --git' header in patch_apply: {line}"
                    )
                })?
            } else {
                let (lhs, rhs) = trimmed.split_once(' ').ok_or_else(|| {
                    anyhow!(
                        "git could not parse malformed 'diff --git' header in patch_apply: {line}"
                    )
                })?;
                if rhs.trim().contains(' ') {
                    anyhow::bail!(
                        "git could not parse ambiguous unprefixed 'diff --git' header in patch_apply: {line}"
                    );
                }
                (lhs.trim(), rhs.trim())
            };
            if let Some(p) = validate_and_strip_authoritative_rel_path(a_raw, Some("a/"))? {
                rel_targets.insert(p);
                cur_section_has_path = true;
            }
            if let Some(p) = validate_and_strip_authoritative_rel_path(b_raw, Some("b/"))? {
                rel_targets.insert(p);
                cur_section_has_path = true;
            }
        } else if let Some(rest) = line.strip_prefix("--- ") {
            if let Some(p) = validate_and_strip_authoritative_rel_path(rest, Some("a/"))? {
                let raw_tok = rest.split('\t').next().unwrap_or("").trim();
                if !raw_tok.starts_with("a/") {
                    if let Some((_, p1_stripped)) = p.split_once('/') {
                        if let Some(p1) =
                            validate_and_strip_authoritative_rel_path(p1_stripped, None)?
                        {
                            rel_targets.insert(p1);
                        }
                    }
                }
                rel_targets.insert(p);
                cur_section_has_path = true;
            }
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            if let Some(p) = validate_and_strip_authoritative_rel_path(rest, Some("b/"))? {
                let raw_tok = rest.split('\t').next().unwrap_or("").trim();
                if !raw_tok.starts_with("b/") {
                    if let Some((_, p1_stripped)) = p.split_once('/') {
                        if let Some(p1) =
                            validate_and_strip_authoritative_rel_path(p1_stripped, None)?
                        {
                            rel_targets.insert(p1);
                        }
                    }
                }
                rel_targets.insert(p);
                cur_section_has_path = true;
            }
        } else if let Some(rest) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("rename to "))
            .or_else(|| line.strip_prefix("copy from "))
            .or_else(|| line.strip_prefix("copy to "))
        {
            if let Some(p) = validate_and_strip_authoritative_rel_path(rest, None)? {
                rel_targets.insert(p);
                cur_section_has_path = true;
            }
        } else if line.starts_with("Binary files ") && line.ends_with(" differ") {
            if !cur_section_has_path {
                anyhow::bail!(
                    "patch_apply rejects binary diff summary without explicit header targets: {line}"
                );
            }
        } else if line.trim() == "GIT binary patch" {
            if !cur_section_has_path {
                saw_git_binary_without_targets = true;
            }
        } else if line.starts_with("@@ ") {
            if let Some((o, n)) = hunk_counts(line) {
                old_rem = o;
                new_rem = n;
            } else {
                anyhow::bail!(
                    "git could not parse malformed unified hunk header in patch_apply: {line}"
                );
            }
        }
    }

    if saw_git_binary_without_targets {
        anyhow::bail!("patch_apply rejects GIT binary patch section without parsed target paths");
    }
    if rel_targets.is_empty() {
        anyhow::bail!("git could not parse any target files from patch_apply diff");
    }
    Ok(rel_targets.into_iter().collect())
}

fn is_allowed_system_root_firmlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn resolve_patch_workspace_root_nofollow(workspace_root: &Path) -> Result<PathBuf> {
    if workspace_root.as_os_str().is_empty() {
        anyhow::bail!("patch_apply workspace_root must not be empty");
    }
    if workspace_root
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        anyhow::bail!(
            "patch_apply refuses parent-directory traversal in workspace_root '{}'",
            workspace_root.display()
        );
    }
    let abs = if workspace_root.is_absolute() {
        workspace_root.to_path_buf()
    } else {
        std::env::current_dir()?.join(workspace_root)
    };
    let comps: Vec<_> = abs
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let mut cur = PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        cur.push(comp.as_os_str());
        if cur.as_os_str().is_empty() || matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        let is_leaf = idx + 1 == comps.len();
        let meta = std::fs::symlink_metadata(&cur).map_err(|e| {
            anyhow!(
                "patch_apply failed inspecting workspace_root ancestor '{}': {}",
                cur.display(),
                e
            )
        })?;
        if meta.file_type().is_symlink() {
            if !is_leaf && is_allowed_system_root_firmlink(&cur) {
                continue;
            }
            anyhow::bail!(
                "patch_apply refuses symlinked workspace_root or ancestor '{}'",
                cur.display()
            );
        }
        if !meta.file_type().is_dir() {
            anyhow::bail!(
                "patch_apply refuses non-directory workspace_root or ancestor '{}'",
                cur.display()
            );
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _dir_fd = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(workspace_root)
            .map_err(|e| {
                anyhow!(
                    "patch_apply failed opening workspace_root '{}' with O_NOFOLLOW: {}",
                    workspace_root.display(),
                    e
                )
            })?;
    }
    std::fs::canonicalize(workspace_root).map_err(|e| {
        anyhow!(
            "patch_apply failed canonicalizing workspace_root '{}': {}",
            workspace_root.display(),
            e
        )
    })
}

/// Single authoritative `patch_apply` target extractor shared across `PatchApply::execute`,
/// `DeviceMeshHub` approval staging / TOCTOU revalidation, and `tool_dispatch` (`P0 #5b`).
///
/// Rejects `workdir` (and any sibling path-rebasing field such as `cwd`, `directory`, `root`,
/// `working_dir`, or `path`), validates diff modes and headers fail-closed, and resolves every
/// affected target path strictly under `workspace_root` with `O_NOFOLLOW` / no-symlink-ancestor checks.
pub(crate) fn extract_authoritative_patch_targets(
    args: &Value,
    workspace_root: &Path,
) -> Result<Vec<PathBuf>> {
    let rel_targets = extract_authoritative_patch_rel_targets(args)?;
    let canon_root = resolve_patch_workspace_root_nofollow(workspace_root)?;

    let mut resolved_set = BTreeSet::new();
    for rel in rel_targets {
        let rel_path = Path::new(&rel);
        let mut normal_parts = Vec::new();
        for comp in rel_path.components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(seg) if !seg.is_empty() => normal_parts.push(seg.to_os_string()),
                _ => anyhow::bail!("patch_apply rejects disallowed path component in '{}'", rel),
            }
        }
        if normal_parts.is_empty() {
            anyhow::bail!(
                "patch_apply target '{}' resolves to workspace root directory, not a file",
                rel
            );
        }

        let mut cur = canon_root.clone();
        let mut deepest_existing_dir = canon_root.clone();
        let mut missing_ancestor = false;
        for seg in &normal_parts[..normal_parts.len() - 1] {
            cur.push(seg);
            if !missing_ancestor {
                match std::fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            anyhow::bail!(
                                "patch_apply refuses symlink ancestor '{}' inside workspace_root",
                                cur.display()
                            );
                        }
                        if !meta.file_type().is_dir() {
                            anyhow::bail!(
                                "patch_apply refuses non-directory ancestor '{}' for '{}'",
                                cur.display(),
                                rel
                            );
                        }
                        deepest_existing_dir = cur.clone();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        missing_ancestor = true;
                    }
                    Err(e) => {
                        anyhow::bail!(
                            "patch_apply failed inspecting ancestor '{}' for '{}': {}",
                            cur.display(),
                            rel,
                            e
                        );
                    }
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let _dir_fd = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&deepest_existing_dir)
                .map_err(|e| {
                    anyhow!(
                        "patch_apply failed opening ancestor '{}' with O_NOFOLLOW: {}",
                        deepest_existing_dir.display(),
                        e
                    )
                })?;
        }

        cur.push(normal_parts.last().expect("non-empty normal_parts"));
        if !cur.starts_with(&canon_root) || cur == canon_root {
            anyhow::bail!(
                "patch_apply target '{}' escapes workspace_root '{}'",
                rel,
                canon_root.display()
            );
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    anyhow::bail!("patch_apply refuses non-regular target '{}'", rel);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 {
                        anyhow::bail!(
                            "patch_apply refuses regular file with multiple hard links (nlink={}): '{}'",
                            meta.nlink(),
                            rel
                        );
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => anyhow::bail!("patch_apply could not inspect '{}': {}", rel, e),
        }
        resolved_set.insert(cur);
    }

    if resolved_set.is_empty() {
        anyhow::bail!("git could not parse any target files from patch_apply diff");
    }
    Ok(resolved_set.into_iter().collect())
}

/// Parse a unified diff and return approximate stats and every path the patch
/// reads from or writes to.
///
/// Header lines carry paths in four places, and `git apply` acts on all of them:
/// - `--- a/<old>` / `+++ b/<new>` (hunk headers; deletions have `+++ /dev/null`)
/// - `rename from <old>` / `rename to <new>` (pure renames have no `---`/`+++`)
/// - `copy from <src>` / `copy to <dst>` (copies read `<src>` and write `<dst>`
///   with no `---`/`+++`)
/// - `diff --git a/<old> b/<new>` (mode-only or empty-file patches have no
///   other path header at all)
///
/// Every one of those paths — source and destination alike — must pass
/// `validate_tool_path`, or a `copy from .env` / `rename from .env` patch can
/// move a `denied_paths` secret into an allowed filename for `file_read`.
pub(crate) fn parse_diff_stats(diff: &str) -> (usize, usize, usize, Vec<String>) {
    let mut git_files = 0;
    let mut plus_files = 0;
    let mut insertions = 0;
    let mut deletions = 0;
    let mut targets = Vec::new();
    let mut in_hunk = false;

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            in_hunk = false;
            git_files += 1;
            if let Some((a_path, b_path)) = parse_diff_git_header_paths(rest) {
                push_unique_target(&mut targets, a_path);
                push_unique_target(&mut targets, b_path);
            }
        } else if let Some(rest) = line.strip_prefix("--- ") {
            in_hunk = false;
            push_diff_header_targets(&mut targets, rest, "a/");
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            in_hunk = false;
            plus_files += 1;
            push_diff_header_targets(&mut targets, rest, "b/");
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if !in_hunk {
            if let Some(rest) = line
                .strip_prefix("rename from ")
                .or_else(|| line.strip_prefix("rename to "))
                .or_else(|| line.strip_prefix("copy from "))
                .or_else(|| line.strip_prefix("copy to "))
            {
                push_unique_target(&mut targets, clean_diff_header_path(rest, ""));
            }
        } else if line.starts_with('+') && !line.starts_with("+++") {
            insertions += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            deletions += 1;
        }
    }

    let mut files = git_files.max(plus_files);
    if files == 0 && !targets.is_empty() {
        files = 1;
    }

    (files, insertions, deletions, targets)
}

/// Parse the old/new line counts of a hunk header `@@ -a[,b] +c[,d] @@`.
/// Per target file (the `+++ b/<path>` header): the removed/context text
/// and the added text of its hunks.
pub(crate) fn diff_sides_by_target(diff: &str) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for line in diff.lines() {
        if let Some(target) = line.strip_prefix("+++ ") {
            let target = target.split('\t').next().unwrap_or("").trim();
            let target = target.strip_prefix("b/").unwrap_or(target).trim();
            if !target.is_empty() && target != "/dev/null" {
                out.push((target.to_string(), String::new(), String::new()));
            }
            continue;
        }
        if line.starts_with("--- ") || line.starts_with("@@") {
            continue;
        }
        let Some((_, removed, added)) = out.last_mut() else {
            continue;
        };
        if let Some(text) = line.strip_prefix('+') {
            added.push_str(text);
            added.push('\n');
        } else if let Some(text) = line.strip_prefix('-').or_else(|| line.strip_prefix(' ')) {
            removed.push_str(text);
            removed.push('\n');
        }
    }
    out
}

fn hunk_counts(header: &str) -> Option<(usize, usize)> {
    let rest = header.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let new = rest.split_once(" @@")?.0;
    let count = |range: &str| -> Option<usize> {
        match range.split_once(',') {
            Some((_, n)) => n.parse().ok(),
            None => Some(1),
        }
    };
    Some((count(old)?, count(new)?))
}

/// A diff whose hunk lines carry file_read's line-number prefixes
/// (` <pad>42<TAB>code`, `-<pad>42<TAB>code`), with those prefixes removed.
///
/// Returns `None` unless EVERY context and removed line of every hunk has
/// the prefix (a genuine diff of numbered-looking content is left alone);
/// added lines lose a prefix only where they carry one, since lines the
/// model wrote fresh usually have none. Hunk bodies are delimited by the
/// header's line counts, so header-like content lines (`--- x`) inside a
/// hunk are handled as content.
fn strip_numbered_diff(diff: &str) -> Option<String> {
    use super::line_numbers::numbered_prefix_len;
    let mut out = String::with_capacity(diff.len());
    let mut old_left = 0usize;
    let mut new_left = 0usize;
    let mut changed = false;
    for segment in diff.split_inclusive('\n') {
        if old_left == 0 && new_left == 0 {
            if segment.starts_with("@@ ") {
                let (o, n) = hunk_counts(segment.trim_end())?;
                old_left = o;
                new_left = n;
            }
            out.push_str(segment);
            continue;
        }
        let marker = segment.chars().next()?;
        let body = &segment[marker.len_utf8()..];
        match marker {
            ' ' | '-' => {
                let n = numbered_prefix_len(body)?;
                if marker == ' ' {
                    old_left = old_left.checked_sub(1)?;
                    new_left = new_left.checked_sub(1)?;
                } else {
                    old_left = old_left.checked_sub(1)?;
                }
                out.push(marker);
                out.push_str(&body[n..]);
                changed = true;
            }
            '+' => {
                new_left = new_left.checked_sub(1)?;
                out.push('+');
                match numbered_prefix_len(body) {
                    Some(n) => out.push_str(&body[n..]),
                    None => out.push_str(body),
                }
            }
            '\\' => out.push_str(segment),
            _ => return None,
        }
    }
    changed.then_some(out)
}

/// Cap on captured `git apply` output (256 KiB).
const MAX_PATCH_APPLY_OUTPUT_BYTES: usize = 256 * 1024;
/// Upper bound on each `git apply` invocation (60s).
const PATCH_APPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn run_git_apply_bounded(
    args: &[&str],
) -> std::result::Result<
    crate::tools::process_guard::BoundedCommandOutput,
    crate::tools::process_guard::CommandRunError,
> {
    crate::tools::process_guard::run_command_bounded(
        git_apply_command(args),
        PATCH_APPLY_TIMEOUT,
        MAX_PATCH_APPLY_OUTPUT_BYTES,
    )
    .await
}

/// Every path `git apply` would read or write for the diff in `patch_file`,
/// taken from git's own parser rather than from a second scan of the text.
async fn git_patch_paths(patch_file: &str) -> Result<Vec<String>> {
    let mut paths: Vec<String> = Vec::new();
    for reverse in [false, true] {
        let mut args = vec!["apply", "--numstat", "-z"];
        if reverse {
            args.push("-R");
        }
        args.push(patch_file);
        let out = run_git_apply_bounded(&args)
            .await
            .map_err(|e| anyhow!("failed to run git apply --numstat: {}", e))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!(
                "git could not parse the diff: {}",
                crate::safety::redact::redact_secrets(stderr.trim())
            );
        }
        if out.stdout_truncated {
            anyhow::bail!(
                "git apply --numstat output exceeded {} bytes ({} total bytes); split the patch into smaller diffs so every target path can be safety-validated",
                MAX_PATCH_APPLY_OUTPUT_BYTES,
                out.stdout_total_bytes
            );
        }
        let stdout = std::str::from_utf8(&out.stdout)
            .map_err(|_| anyhow!("git apply --numstat reported a non-UTF-8 path"))?;
        for record in stdout.split('\0').filter(|r| !r.is_empty()) {
            let path = record
                .splitn(3, '\t')
                .nth(2)
                .ok_or_else(|| anyhow!("unexpected git apply --numstat record: {:?}", record))?;
            if !paths.iter().any(|p| p == path) {
                paths.push(path.to_string());
            }
        }
    }
    if paths.is_empty() {
        anyhow::bail!("git apply --numstat named no files for the diff");
    }
    Ok(paths)
}

/// Reject absolute paths, parent-directory escapes, private discovery trees,
/// non-regular files, and multiply-linked files (`nlink != 1`), then run the
/// mutation safety validator on a path the diff touches.
fn validate_patch_path(path: &str, safety: &crate::config::SafetyConfig) -> Result<()> {
    if path.starts_with('/') {
        anyhow::bail!("patch_apply rejects absolute paths: {}", path);
    }
    if path.contains("..") {
        anyhow::bail!(
            "patch_apply rejects paths with parent-directory escapes: {}",
            path
        );
    }
    if crate::safety::source_context::path_contains_private_discovery_state(std::path::Path::new(
        path,
    )) {
        anyhow::bail!(
            "patch_apply rejects private discovery directory path: {}",
            path
        );
    }
    let resolved = crate::tools::workspace_root::anchor(path);
    match std::fs::symlink_metadata(&resolved) {
        Ok(meta) => {
            if !meta.is_file() {
                anyhow::bail!("patch_apply refuses non-regular target '{}'", path);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
                if meta.nlink() != 1 {
                    anyhow::bail!(
                        "patch_apply refuses regular file with multiple hard links (nlink={}): '{}'",
                        meta.nlink(),
                        path
                    );
                }
                match std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
                    .open(&resolved)
                {
                    Ok(file) => {
                        let fmeta = file.metadata().map_err(|e| {
                            anyhow!("patch_apply could not inspect opened '{}': {}", path, e)
                        })?;
                        if !fmeta.is_file() {
                            anyhow::bail!("patch_apply refuses non-regular target '{}'", path);
                        }
                        if fmeta.nlink() != 1 {
                            anyhow::bail!(
                                "patch_apply refuses regular file with multiple hard links (nlink={}): '{}'",
                                fmeta.nlink(),
                                path
                            );
                        }
                    }
                    Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                        anyhow::bail!("patch_apply refuses non-regular target '{}'", path);
                    }
                    Err(_) => {}
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            anyhow::bail!("patch_apply could not inspect '{}': {}", path, e);
        }
    }

    crate::tools::file::validate_tool_path_for_write(path, safety)
        .map_err(|e| anyhow!("patch_apply path validation failed for '{}': {}", path, e))?;
    Ok(())
}

/// Build a sanitized, hardened `git apply` invocation: the tool applies
/// project-controlled diffs, so the child must not inherit host credentials
/// (see `safety::process_env`), and the repository's own config cannot run
/// a smudge filter or merge driver unless the repository is trusted
/// (`safety::git_exec`). Callers run it with `run_git_apply_bounded` (own
/// process group + kill-on-drop + timeout + output cap), so a dropped future
/// (or early return) kills its whole process group and cannot leave a child
/// holding repo locks.
fn git_apply_command(args: &[&str]) -> tokio::process::Command {
    let mut cmd = crate::safety::git_exec::git_command_async(
        crate::tools::workspace_root::current().path(),
        crate::safety::git_exec::GitScope::UserOperation,
    );
    cmd.in_workspace_root();
    cmd.args(args);
    cmd
}

/// Apply a unified diff using `git apply` with validation and optional 3-way fallback.
#[derive(Default)]
pub struct PatchApply {
    /// Per-instance safety config for path-policy enforcement.
    pub safety_config: Option<crate::config::SafetyConfig>,
}

impl PatchApply {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(cfg: crate::config::SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for PatchApply {
    fn name(&self) -> &str {
        "patch_apply"
    }

    fn description(&self) -> &str {
        "Apply a unified diff patch to the working directory. Validates with git apply --check first, then tries 3-way merge on failure."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "diff": {
                    "type": "string",
                    "description": "Unified diff text to apply"
                },
                "allow_3way": {
                    "type": "boolean",
                    "default": true,
                    "description": "Try 3-way merge if direct apply fails"
                }
            },
            "required": ["diff"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let (diff, allow_3way) = validate_patch_apply_args(&args)?;

        // Fail-closed symlink guard: refuse ANY hunk that creates, converts,
        // or retargets a symlink (mode 120000) before `git apply` can
        // materialise it — an in-repo symlink can point at /etc/shadow or any
        // other host file, and leaf-filename validation cannot see the target.
        if diff_touches_symlink_mode(diff) {
            anyhow::bail!(
                "patch_apply refuses diffs that create or retarget symlinks (mode 120000): \
                 an in-repo symlink can point at sensitive host files"
            );
        }

        // Validate all syntactic diff targets through the safety validator first
        // (`extract_authoritative_patch_rel_targets` and `parse_diff_stats`) so
        // denied-path or parent-escape diffs fail immediately with their policy
        // error before inspecting `workspace_root` on disk, then run full
        // `O_NOFOLLOW` `workspace_root` + ancestor + `nlink == 1` resolution
        // (`extract_authoritative_patch_targets`) and `git_patch_paths`.
        let rel_targets = extract_authoritative_patch_rel_targets(&args)?;
        let (files, insertions, deletions, targets) = parse_diff_stats(diff);
        let safety = crate::tools::file::resolve_safety_config(self.safety_config.as_ref());
        for rel in &rel_targets {
            validate_patch_path(rel, &safety)?;
        }
        for path in &targets {
            validate_patch_path(path, &safety)?;
        }

        let ws_root = crate::tools::workspace_root::current().path();
        let canon_ws_root = resolve_patch_workspace_root_nofollow(&ws_root)?;
        let authoritative_targets = extract_authoritative_patch_targets(&args, &ws_root)?;
        for resolved in &authoritative_targets {
            if let Ok(rel) = resolved.strip_prefix(&canon_ws_root) {
                validate_patch_path(&rel.to_string_lossy(), &safety)?;
            }
        }

        // Write diff to a temporary file
        let mut temp = NamedTempFile::new()?;
        temp.write_all(diff.as_bytes())?;
        let temp_path = temp.path().to_path_buf();
        let temp_path_str = temp_path.to_string_lossy().to_string();

        let git_paths = git_patch_paths(&temp_path_str).await?;
        for path in &git_paths {
            validate_patch_path(path, &safety)?;
        }

        if let Err(msg) = check_diff_header_safety(diff) {
            anyhow::bail!("{msg}");
        }

        // Added lines copied from a DISPLAY of the file (a `[REDACTED:…]`
        // secret marker, an entity-escaped character) would corrupt it.
        // Fail closed if an existing target cannot be read (e.g. `nlink != 1`,
        // oversized, or non-regular) so `original: None` is only used when the
        // target file genuinely does not exist yet.
        for (path, removed, added) in diff_sides_by_target(diff) {
            let resolved = crate::tools::workspace_root::anchor(&path);
            let original = match crate::tools::file::read_to_string_capped(
                std::path::Path::new(&resolved),
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            ) {
                Ok(text) => Some(text),
                Err(err)
                    if err
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io_err| io_err.kind() == std::io::ErrorKind::NotFound) =>
                {
                    None
                }
                Err(err) => {
                    anyhow::bail!("patch_apply refused pre-image read for '{}': {}", path, err);
                }
            };
            crate::tools::file::refuse_display_artifacts(
                "patch_apply",
                &path,
                original.as_deref(),
                &removed,
                &added,
            )?;
        }

        // Try git apply --check first
        let check_output = run_git_apply_bounded(&["apply", "--check", &temp_path_str]).await;

        // A diff built from file_read output may carry its line-number
        // prefixes. Only when the diff does not apply as written, and every
        // context/removed line is prefixed, is the de-numbered diff tried.
        let check_passed = matches!(check_output, Ok(ref out) if out.status.success());
        let mut numbered_temp: Option<NamedTempFile> = None;
        if !check_passed {
            if let Some(stripped) = strip_numbered_diff(diff) {
                let mut t = NamedTempFile::new()?;
                t.write_all(stripped.as_bytes())?;
                let t_path = t.path().to_string_lossy().to_string();
                let stripped_check = run_git_apply_bounded(&["apply", "--check", &t_path]).await;
                if matches!(stripped_check, Ok(ref out) if out.status.success()) {
                    for path in git_patch_paths(&t_path).await? {
                        validate_patch_path(&path, &safety)?;
                    }
                    numbered_temp = Some(t);
                }
            }
        }
        let prefixes_stripped = numbered_temp.is_some();

        let mut apply_err_detail: Option<String> = None;
        let applied = match check_output {
            Ok(ref out) if out.status.success() => {
                // Check passed — apply for real
                match run_git_apply_bounded(&["apply", &temp_path_str]).await {
                    Ok(o) if o.status.success() => true,
                    Ok(o) => {
                        let raw = String::from_utf8_lossy(&o.stderr);
                        apply_err_detail =
                            Some(crate::safety::redact::redact_secrets(&raw).into_owned());
                        false
                    }
                    Err(e) => {
                        apply_err_detail = Some(format!("failed to run git apply: {e}"));
                        false
                    }
                }
            }
            _ if prefixes_stripped => {
                let t_path = numbered_temp
                    .as_ref()
                    .map(|t| t.path().to_string_lossy().to_string())
                    .unwrap_or_default();
                match run_git_apply_bounded(&["apply", &t_path]).await {
                    Ok(o) if o.status.success() => true,
                    Ok(o) => {
                        let raw = String::from_utf8_lossy(&o.stderr);
                        apply_err_detail =
                            Some(crate::safety::redact::redact_secrets(&raw).into_owned());
                        false
                    }
                    Err(e) => {
                        apply_err_detail = Some(format!("failed to run git apply: {e}"));
                        false
                    }
                }
            }
            _ if allow_3way => {
                // Try 3-way merge fallback
                match run_git_apply_bounded(&["apply", "-3", &temp_path_str]).await {
                    Ok(o) if o.status.success() => true,
                    Ok(o) => {
                        let raw = String::from_utf8_lossy(&o.stderr);
                        apply_err_detail =
                            Some(crate::safety::redact::redact_secrets(&raw).into_owned());
                        false
                    }
                    Err(e) => {
                        apply_err_detail = Some(format!("failed to run git apply -3: {e}"));
                        false
                    }
                }
            }
            _ => false,
        };

        if !applied {
            let stderr = match apply_err_detail {
                Some(detail) if !detail.trim().is_empty() => detail,
                _ => match check_output {
                    Ok(out) => {
                        let raw = String::from_utf8_lossy(&out.stderr);
                        crate::safety::redact::redact_secrets(&raw).into_owned()
                    }
                    Err(e) => format!("failed to run git apply --check: {}", e),
                },
            };
            anyhow::bail!("git apply failed: {}", stderr);
        }

        for path in &targets {
            crate::tools::file::clear_file_snapshot(path);
        }
        for path in &git_paths {
            crate::tools::file::clear_file_snapshot(path);
        }

        let mut result = serde_json::json!({
            "success": true,
            "files_changed": files,
            "insertions": insertions,
            "deletions": deletions
        });
        if prefixes_stripped {
            result["line_number_prefixes_stripped"] = Value::Bool(true);
            result["note"] = Value::String(
                "line-number prefixes stripped: the diff's context/removed lines carried \
                 file_read's `N<TAB>` line-number metadata; it was applied without it"
                    .to_string(),
            );
        }
        Ok(result)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::file_write()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/patch_apply/patch_apply_test.rs"]
mod tests;

#[cfg(test)]
mod p0_5b_authoritative_targets_tests {
    use super::*;

    #[tokio::test]
    async fn patch_apply_rejects_workdir_and_rebasing_fields_identically_in_extractor_and_execute()
    {
        let dir = tempfile::tempdir().unwrap();
        let repo = std::fs::canonicalize(dir.path()).unwrap();
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::write(repo.join("target.txt"), "old\n").unwrap();
        std::fs::write(repo.join("sub/target.txt"), "old\n").unwrap();

        let valid_diff = "--- a/target.txt\n+++ b/target.txt\n@@ -1 +1 @@\n-old\n+new\n";
        for bad_key in [
            "workdir",
            "working_dir",
            "working_directory",
            "cwd",
            "dir",
            "directory",
            "root",
            "workspace_root",
            "path",
            "file_path",
        ] {
            let mut obj = serde_json::Map::new();
            obj.insert("diff".to_string(), Value::String(valid_diff.to_string()));
            obj.insert(bad_key.to_string(), Value::String("sub".to_string()));
            let bad_args = Value::Object(obj);

            let ext_err = extract_authoritative_patch_targets(&bad_args, &repo)
                .expect_err("extractor must reject unsupported path-rebasing field");
            assert!(
                ext_err.to_string().contains(bad_key),
                "extractor error must name `{bad_key}`: {ext_err}"
            );

            let exec_err = crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(repo.clone()),
                PatchApply::new().execute(bad_args),
            )
            .await
            .expect_err("PatchApply::execute must reject unsupported path-rebasing field");
            assert!(
                exec_err.to_string().contains(bad_key),
                "execute error must name `{bad_key}`: {exec_err}"
            );
        }

        // Verify neither `target.txt` nor `sub/target.txt` was modified when `workdir` was supplied.
        assert_eq!(
            std::fs::read_to_string(repo.join("target.txt")).unwrap(),
            "old\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("sub/target.txt")).unwrap(),
            "old\n"
        );

        // Multi-file unified diff (edit + create + rename) resolves identical deterministic targets.
        std::fs::write(repo.join("src_old.rs"), "pub fn x() {}\n").unwrap();
        let multi_diff = concat!(
            "--- a/target.txt\n",
            "+++ b/target.txt\n",
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
            "diff --git a/created.txt b/created.txt\n",
            "new file mode 100644\n",
            "--- /dev/null\n",
            "+++ b/created.txt\n",
            "@@ -0,0 +1 @@\n",
            "+fresh\n",
            "diff --git a/src_old.rs b/sub/src_new.rs\n",
            "similarity index 100%\n",
            "rename from src_old.rs\n",
            "rename to sub/src_new.rs\n",
        );
        let multi_args = serde_json::json!({ "diff": multi_diff });
        let extracted = extract_authoritative_patch_targets(&multi_args, &repo)
            .expect("multi-file authoritative targets");
        let mesh_extracted = crate::evolve::server::device_mesh::extract_workspace_write_targets(
            "patch_apply",
            &multi_args,
            &repo,
        )
        .expect("mesh targets must match");
        let expected = vec![
            repo.join("created.txt"),
            repo.join("src_old.rs"),
            repo.join("sub/src_new.rs"),
            repo.join("target.txt"),
        ];
        assert_eq!(extracted, expected);
        assert_eq!(mesh_extracted, expected);
    }
}
