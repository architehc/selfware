//! On-the-Fly Working Directory Mismatch Detector & Assist (`R4` §5.1).
//!
//! Purely local, zero-network detection of:
//! 1. **Explicit External Project Target**: user prompt or tool argument targeting
//!    an existing path outside `current_workdir` whose ancestor contains a
//!    project manifest (`.git`, `Cargo.toml`, `package.json`, `pyproject.toml`,
//!    `go.mod`).
//! 2. **Manifest-less CWD with Unique Child/Sibling Match**: `current_workdir`
//!    has no project manifest while a unique matching child or sibling directory
//!    contains all referenced relative paths.
//!
//! Enforces:
//! - Hard-deny safety pre-filter (never suggests switching into `.git`, `.ssh`,
//!   `.env`, `.selfware`, `~/.claude`, `/etc`, `$HOME`, `/`, symlinks, etc.).
//! - Fail-closed predicate for headless / `--unattended` / `--daemon` /
//!   `supervised_background` / `subagent_depth > 0` / non-interactive runs.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::config::SafetyConfig;
use crate::safety::checker::normalize_path;
use crate::safety::jit_access::{
    classify_remediable_block, validate_allowed_dir_candidate, JitBlockErrorKind,
    PendingApprovalKind, PendingApprovalRequest,
};
use crate::safety::path_validator::open_nofollow_and_resolve;

/// Project manifest markers inspected when locating project roots.
pub const PROJECT_MANIFEST_MARKERS: &[&str] = &[
    ".git",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "go.mod",
];

/// Tools whose target paths are inspected for working-directory mismatch (`R4` §5.1).
pub const WORKDIR_INSPECTED_TOOLS: &[&str] = &[
    "file_read",
    "file_edit",
    "file_write",
    "file_fim_edit",
    "file_multi_edit",
    "patch_apply",
    "cargo_check",
    "cargo_test",
    "directory_tree",
];

const MAX_DIR_SCAN_ENTRIES: usize = 128;

/// Returns `true` when `tool_name` participates in R4 working-directory mismatch detection.
pub fn is_workdir_inspected_tool(tool_name: &str) -> bool {
    WORKDIR_INSPECTED_TOOLS.contains(&tool_name.trim())
}

/// Cause of a detected working-directory mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkdirMismatchReason {
    /// Prompt or tool call explicitly targeted a path inside an external project root.
    ExplicitExternalProjectTarget,
    /// Current working directory has no manifest and a unique child/sibling directory
    /// contains the referenced relative files.
    UniqueChildOrSiblingMatch,
}

/// Interactive remediation choices for a detected working-directory mismatch (`R4` §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkdirAssistChoice {
    /// `[1]` Switch session CWD to `<target_dir>` & allow `<target_dir>/**` for this session.
    SwitchCwdAndAllowSession,
    /// `[2]` Switch session CWD to `<target_dir>` & persist `<target_dir>/**` into config.
    SwitchCwdAndPersistConfig,
    /// `[3]` Keep current CWD, add `<target_dir>/**` as extra allowed scope (triggers taint warning).
    KeepCwdAddAllowedScope,
    /// `[4]` Stay in current CWD with existing permissions.
    KeepExistingScope,
}

/// Detected working-directory mismatch recommendation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkdirMismatch {
    pub current_workdir: PathBuf,
    pub suggested_workdir: PathBuf,
    pub reason: WorkdirMismatchReason,
    pub trigger_paths: Vec<PathBuf>,
    pub taint_warning: String,
}

impl WorkdirMismatch {
    /// Human-readable interactive options (`[1]..[4]`) matching SPEC §5.1.
    pub fn remediation_options(&self) -> Vec<(WorkdirAssistChoice, String)> {
        let target = self.suggested_workdir.display();
        vec![
            (
                WorkdirAssistChoice::SwitchCwdAndAllowSession,
                format!("Switch CWD to {target} & allow {target}/** for this session"),
            ),
            (
                WorkdirAssistChoice::SwitchCwdAndPersistConfig,
                format!("Switch CWD to {target} & persist {target}/** into config (safety.allowed_paths)"),
            ),
            (
                WorkdirAssistChoice::KeepCwdAddAllowedScope,
                format!(
                    "Keep current CWD, add {target}/** as extra allowed scope ({})",
                    self.taint_warning
                ),
            ),
            (
                WorkdirAssistChoice::KeepExistingScope,
                "No, stay in current CWD with existing permissions".to_string(),
            ),
        ]
    }

    /// Non-blocking diagnostic hint emitted when prompting is disallowed (headless/background/subagent).
    pub fn headless_diagnostic(&self) -> String {
        format!(
            "WorkdirMismatch ({:?}): current workdir `{}` does not match target `{}` (triggered by {:?}); keeping existing scope in non-interactive mode.",
            self.reason,
            self.current_workdir.display(),
            self.suggested_workdir.display(),
            self.trigger_paths
        )
    }

    /// Convert this mismatch into a [`PendingApprovalRequest`] for the shared
    /// [`crate::safety::jit_access::PendingApprovalBroker`].
    pub fn to_pending_approval_request(&self, tool_name: &str) -> PendingApprovalRequest {
        let target_path = self
            .trigger_paths
            .first()
            .cloned()
            .unwrap_or_else(|| self.suggested_workdir.clone());
        PendingApprovalRequest {
            id: uuid::Uuid::new_v4().to_string(),
            kind: PendingApprovalKind::WorkdirMismatch,
            tool_name: tool_name.to_string(),
            target_path,
            current_workdir: self.current_workdir.clone(),
            suggested_workdir: Some(self.suggested_workdir.clone()),
            suggested_allowed_dir: Some(self.suggested_workdir.clone()),
            reason: format!(
                "Working directory mismatch ({:?}): target belongs to `{}` instead of `{}`.",
                self.reason,
                self.suggested_workdir.display(),
                self.current_workdir.display()
            ),
            options: vec![
                "switch_cwd_session".to_string(),
                "switch_cwd_and_persist".to_string(),
                "allow_extra_scope_session".to_string(),
                "deny".to_string(),
            ],
            created_at: Utc::now(),
            canonical_args_sha256: None,
            workspace_state_sha256: None,
            target_snapshots: Vec::new(),
        }
    }
}

/// Fail-closed operator availability context for R4 prompts (`R4` §5.1 / §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractiveAssistContext {
    pub is_interactive_tty: bool,
    pub has_tui_renderer: bool,
    pub has_web_approval_bridge: bool,
    pub unattended: bool,
    pub headless: bool,
    pub supervised_background: bool,
    pub subagent_depth: usize,
    pub is_daemon: bool,
}

impl InteractiveAssistContext {
    /// Returns `true` ONLY when an interactive operator can answer (CLI TTY,
    /// TUI modal, or connected Web Panel approval bridge) and the agent is NOT
    /// headless, `--unattended`, `--daemon`, `supervised_background`, or a nested
    /// subagent (`subagent_depth > 0`).
    pub fn can_prompt_operator(&self) -> bool {
        if self.unattended
            || self.headless
            || self.supervised_background
            || self.subagent_depth > 0
            || self.is_daemon
        {
            return false;
        }
        self.is_interactive_tty || self.has_tui_renderer || self.has_web_approval_bridge
    }
}

/// Fail-closed helper predicate checking whether R4 interactive prompts may run.
pub fn can_prompt_workdir_or_jit(ctx: &InteractiveAssistContext) -> bool {
    ctx.can_prompt_operator()
}

/// Returns `true` if `dir` directly contains any non-symlink project manifest marker.
pub fn dir_has_project_manifest(dir: &Path) -> bool {
    PROJECT_MANIFEST_MARKERS.iter().any(|marker| {
        std::fs::symlink_metadata(dir.join(marker)).is_ok_and(|meta| !meta.file_type().is_symlink())
    })
}

/// Safety pre-filter ensuring `dir` is an existing, non-symlink directory that
/// is never a hard-deny, credential, private-discovery, system, or root/home path.
pub fn is_safe_workdir_candidate(dir: &Path, safety_config: &SafetyConfig) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return false;
    }
    if validate_allowed_dir_candidate(dir, safety_config).is_err() {
        return false;
    }
    classify_remediable_block(
        dir,
        JitBlockErrorKind::PathOutsideWorkspace,
        safety_config,
        false,
    )
    .is_remediable()
}

/// Walk upward from `target` to locate the deepest safe directory containing a
/// project manifest (`.git`, `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`).
pub fn find_enclosing_project_root(target: &Path, safety_config: &SafetyConfig) -> Option<PathBuf> {
    let start_dir = if target.is_dir() {
        target.to_path_buf()
    } else {
        target.parent()?.to_path_buf()
    };

    for anc in start_dir.ancestors() {
        if anc.as_os_str().is_empty() || anc == Path::new("/") {
            break;
        }
        if !is_safe_workdir_candidate(anc, safety_config) {
            continue;
        }
        if dir_has_project_manifest(anc) {
            return Some(normalize_path(anc));
        }
    }
    None
}

/// Extract target filesystem paths from tool arguments for [`WORKDIR_INSPECTED_TOOLS`].
pub fn extract_tool_target_paths(tool_name: &str, args: &serde_json::Value) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let trimmed_tool = tool_name.trim();
    if !is_workdir_inspected_tool(trimmed_tool) {
        return out;
    }

    let push_str = |vec: &mut Vec<PathBuf>, raw: &str| {
        let s = raw.trim();
        if !s.is_empty() && !s.contains('\0') {
            vec.push(PathBuf::from(s));
        }
    };

    match trimmed_tool {
        "file_multi_edit" => {
            for key in ["path", "file_path"] {
                if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                    push_str(&mut out, s);
                }
            }
            if let Some(edits) = args.get("edits").and_then(|v| v.as_array()) {
                for item in edits {
                    for key in ["path", "file_path"] {
                        if let Some(s) = item.get(key).and_then(|v| v.as_str()) {
                            push_str(&mut out, s);
                        }
                    }
                }
            }
        }
        "patch_apply" => {
            for key in ["path", "working_dir"] {
                if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                    push_str(&mut out, s);
                }
            }
            for key in ["patch", "diff"] {
                if let Some(diff_text) = args.get(key).and_then(|v| v.as_str()) {
                    for line in diff_text.lines() {
                        let candidate = line
                            .strip_prefix("+++ b/")
                            .or_else(|| line.strip_prefix("--- a/"))
                            .or_else(|| line.strip_prefix("+++ "))
                            .or_else(|| line.strip_prefix("--- "));
                        if let Some(raw) = candidate {
                            let clean = raw.split('\t').next().unwrap_or(raw).trim();
                            if !clean.is_empty() && clean != "/dev/null" {
                                push_str(&mut out, clean);
                            }
                        }
                    }
                }
            }
        }
        "cargo_check" | "cargo_test" => {
            for key in ["manifest_path", "working_dir", "cwd", "path"] {
                if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                    push_str(&mut out, s);
                }
            }
        }
        _ => {
            for key in ["path", "file_path", "file", "dir"] {
                if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                    push_str(&mut out, s);
                }
            }
        }
    }

    out
}

/// Extract candidate file/directory paths mentioned in a user prompt.
pub fn extract_prompt_candidate_paths(prompt: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw_tok in prompt.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | ',' | ';' | ':' | '(' | ')' | '[' | ']' | '<' | '>'
            )
        });
        if tok.is_empty()
            || tok.starts_with('-')
            || tok.contains("://")
            || tok.contains('\0')
            || tok == "."
            || tok == "/"
        {
            continue;
        }
        let looks_like_path = tok.starts_with('/')
            || tok.starts_with("~/")
            || tok.contains('/')
            || tok.contains('\\')
            || matches!(
                tok,
                "Cargo.toml" | "package.json" | "pyproject.toml" | "go.mod" | "README.md"
            )
            || tok.ends_with(".rs")
            || tok.ends_with(".py")
            || tok.ends_with(".ts")
            || tok.ends_with(".js")
            || tok.ends_with(".go")
            || tok.ends_with(".toml");
        if looks_like_path && seen.insert(tok.to_string()) {
            out.push(PathBuf::from(tok));
        }
    }
    out
}

fn expand_tilde_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
        {
            return home.join(rest);
        }
    }
    p.to_path_buf()
}

fn resolve_existing_or_parent_nofollow(path: &Path, allow_missing_leaf: bool) -> Option<PathBuf> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return None;
        }
        return open_nofollow_and_resolve(path).ok();
    }
    if allow_missing_leaf {
        let parent = path.parent()?;
        let name = path.file_name()?;
        let p_meta = std::fs::symlink_metadata(parent).ok()?;
        if p_meta.file_type().is_symlink() || !p_meta.file_type().is_dir() {
            return None;
        }
        let real_parent = open_nofollow_and_resolve(parent).ok()?;
        return Some(real_parent.join(name));
    }
    None
}

fn is_write_tool(tool_name: Option<&str>) -> bool {
    matches!(
        tool_name.map(str::trim),
        Some("file_write" | "file_edit" | "file_fim_edit" | "file_multi_edit" | "patch_apply")
    )
}

fn collect_safe_child_and_sibling_dirs(
    canon_cwd: &Path,
    safety_config: &SafetyConfig,
) -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    let mut scan_dir = |parent: &Path, skip_dir: Option<&Path>| {
        let Ok(rd) = std::fs::read_dir(parent) else {
            return;
        };
        for entry in rd.take(MAX_DIR_SCAN_ENTRIES).flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s.starts_with('.') || matches!(name_s.as_ref(), "target" | "node_modules") {
                continue;
            }
            let cand = normalize_path(&entry.path());
            if skip_dir.is_some_and(|skip| cand == skip) {
                continue;
            }
            if is_safe_workdir_candidate(&cand, safety_config) {
                dirs_out.push(cand);
            }
        }
    };

    scan_dir(canon_cwd, None);
    if let Some(parent) = canon_cwd.parent() {
        if parent != Path::new("/") && !parent.as_os_str().is_empty() {
            scan_dir(parent, Some(canon_cwd));
        }
    }
    dirs_out
}

fn relative_path_exists_regular_or_dir(base: &Path, rel: &Path) -> bool {
    if rel.is_absolute() || rel.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let joined = base.join(rel);
    let Ok(meta) = std::fs::symlink_metadata(&joined) else {
        return false;
    };
    !meta.file_type().is_symlink() && (meta.file_type().is_file() || meta.file_type().is_dir())
}

/// Detect whether the session appears to be operating in the wrong working directory.
///
/// Checks:
/// 1. Explicit external project target outside `current_workdir` whose ancestor
///    has a project manifest (`.git`, `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`).
/// 2. Manifest-less `current_workdir` where a unique child or sibling directory
///    contains all referenced relative files.
///
/// Always applies the safety pre-filter so hard-deny paths are never suggested.
pub fn detect_workdir_mismatch(
    current_workdir: &Path,
    tool_name: Option<&str>,
    tool_args: Option<&serde_json::Value>,
    user_prompt: Option<&str>,
    safety_config: &SafetyConfig,
) -> Option<WorkdirMismatch> {
    let canon_cwd = normalize_path(current_workdir);
    let mut candidates = Vec::new();
    if let (Some(name), Some(args)) = (tool_name, tool_args) {
        if !is_workdir_inspected_tool(name) {
            return None;
        }
        candidates.extend(extract_tool_target_paths(name, args));
    }
    if let Some(prompt) = user_prompt {
        candidates.extend(extract_prompt_candidate_paths(prompt));
    }
    if candidates.is_empty() {
        return None;
    }

    let allow_missing_leaf = is_write_tool(tool_name);
    let taint_warning = "Note: reading files outside workspace taints the session with SessionTaintState::PersonalOutsideWorkspaceIngested".to_string();

    // Trigger 1: Explicit external project target outside `current_workdir`.
    for raw_p in &candidates {
        let expanded = expand_tilde_path(raw_p);
        if !expanded.is_absolute() {
            continue;
        }
        let Some(resolved) = resolve_existing_or_parent_nofollow(&expanded, allow_missing_leaf)
        else {
            continue;
        };
        if resolved.starts_with(&canon_cwd) {
            continue;
        }
        let target_is_dir =
            std::fs::symlink_metadata(&resolved).is_ok_and(|m| m.file_type().is_dir());
        if target_is_dir {
            if !is_safe_workdir_candidate(&resolved, safety_config) {
                continue;
            }
        } else if matches!(
            crate::safety::jit_access::classify_remediable_block_with_context(
                raw_p,
                Some(canon_cwd.as_path()),
                crate::safety::jit_access::JitBlockErrorKind::PathNotAllowed,
                safety_config,
                &[],
                false,
            ),
            crate::safety::jit_access::JitBlockClassification::NonRemediableHardDeny { .. }
        ) {
            continue;
        }
        if let Some(project_root) = find_enclosing_project_root(&resolved, safety_config) {
            if project_root != canon_cwd && is_safe_workdir_candidate(&project_root, safety_config)
            {
                return Some(WorkdirMismatch {
                    current_workdir: canon_cwd,
                    suggested_workdir: project_root,
                    reason: WorkdirMismatchReason::ExplicitExternalProjectTarget,
                    trigger_paths: vec![raw_p.clone()],
                    taint_warning,
                });
            }
        }
    }

    // Trigger 2: Manifest-less CWD with a unique matching child or sibling directory.
    if dir_has_project_manifest(&canon_cwd) {
        return None;
    }

    let missing_rel_candidates: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|p| {
            !p.is_absolute()
                && !p.to_string_lossy().starts_with("~/")
                && p.as_os_str() != "."
                && !p.as_os_str().is_empty()
                && !p.components().any(|c| matches!(c, Component::ParentDir))
                && !relative_path_exists_regular_or_dir(&canon_cwd, p)
        })
        .collect();
    if missing_rel_candidates.is_empty() {
        return None;
    }

    let candidate_dirs = collect_safe_child_and_sibling_dirs(&canon_cwd, safety_config);
    let mut matches: Vec<PathBuf> = candidate_dirs
        .into_iter()
        .filter(|dir| {
            missing_rel_candidates
                .iter()
                .all(|rel| relative_path_exists_regular_or_dir(dir, rel))
        })
        .collect();

    if matches.len() == 1 {
        let suggested = matches.remove(0);
        return Some(WorkdirMismatch {
            current_workdir: canon_cwd,
            suggested_workdir: suggested,
            reason: WorkdirMismatchReason::UniqueChildOrSiblingMatch,
            trigger_paths: missing_rel_candidates,
            taint_warning,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_explicit_external_project_target_across_inspected_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("current_ws");
        let ext_repo = tmp.path().join("external_rust_repo");
        std::fs::create_dir_all(cwd.join("src")).unwrap();
        std::fs::create_dir_all(ext_repo.join("src")).unwrap();
        std::fs::write(cwd.join("Cargo.toml"), "[package]\nname = \"cur\"\n").unwrap();
        std::fs::write(ext_repo.join("Cargo.toml"), "[package]\nname = \"ext\"\n").unwrap();
        let ext_file = ext_repo.join("src/lib.rs");
        std::fs::write(&ext_file, "pub fn ext() {}\n").unwrap();

        let safety = SafetyConfig::default();
        let args = serde_json::json!({ "path": ext_file.to_string_lossy() });
        let mismatch = detect_workdir_mismatch(&cwd, Some("file_edit"), Some(&args), None, &safety)
            .expect("should detect external Cargo.toml project");

        assert_eq!(
            mismatch.reason,
            WorkdirMismatchReason::ExplicitExternalProjectTarget
        );
        assert_eq!(mismatch.suggested_workdir, normalize_path(&ext_repo));
        assert_eq!(mismatch.remediation_options().len(), 4);

        // Non-inspected tool (e.g., shell_exec) does not trigger tool mismatch
        assert!(
            detect_workdir_mismatch(&cwd, Some("shell_exec"), Some(&args), None, &safety).is_none()
        );
    }

    #[test]
    fn detects_unique_child_or_sibling_for_manifestless_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("projects");
        let cwd = parent.join("scratch_empty");
        let sibling_a = parent.join("repo_alpha");
        let sibling_b = parent.join("repo_beta");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(sibling_a.join("src")).unwrap();
        std::fs::create_dir_all(sibling_b.join("src")).unwrap();
        std::fs::write(
            sibling_a.join("Cargo.toml"),
            "[package]\nname = \"alpha\"\n",
        )
        .unwrap();
        std::fs::write(sibling_a.join("src/alpha_only.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(sibling_b.join("src/shared.rs"), "pub fn b() {}\n").unwrap();
        std::fs::write(sibling_a.join("src/shared.rs"), "pub fn a() {}\n").unwrap();

        let safety = SafetyConfig::default();
        // Unique sibling match
        let args_unique = serde_json::json!({ "path": "src/alpha_only.rs" });
        let mismatch =
            detect_workdir_mismatch(&cwd, Some("file_read"), Some(&args_unique), None, &safety)
                .expect("should match unique sibling repo_alpha");
        assert_eq!(
            mismatch.reason,
            WorkdirMismatchReason::UniqueChildOrSiblingMatch
        );
        assert_eq!(mismatch.suggested_workdir, normalize_path(&sibling_a));

        // Ambiguous match across two siblings -> None
        let args_ambiguous = serde_json::json!({ "path": "src/shared.rs" });
        assert!(detect_workdir_mismatch(
            &cwd,
            Some("file_read"),
            Some(&args_ambiguous),
            None,
            &safety
        )
        .is_none());
    }

    #[test]
    fn safety_prefilter_never_suggests_hard_deny_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("ws");
        let ssh_dir = tmp.path().join(".ssh");
        let selfware_dir = tmp.path().join(".selfware");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::create_dir_all(&selfware_dir).unwrap();
        std::fs::write(ssh_dir.join("Cargo.toml"), "[package]\n").unwrap();
        std::fs::write(ssh_dir.join("id_rsa"), "PRIVATE").unwrap();
        std::fs::write(selfware_dir.join("Cargo.toml"), "[package]\n").unwrap();
        std::fs::write(selfware_dir.join("state.json"), "{}").unwrap();

        let safety = SafetyConfig::default();
        assert!(!is_safe_workdir_candidate(&ssh_dir, &safety));
        assert!(!is_safe_workdir_candidate(&selfware_dir, &safety));

        let args = serde_json::json!({ "path": ssh_dir.join("id_rsa").to_string_lossy() });
        assert!(
            detect_workdir_mismatch(&cwd, Some("file_read"), Some(&args), None, &safety).is_none()
        );
    }

    #[test]
    fn fail_closed_predicate_blocks_headless_background_and_subagents() {
        let interactive_tty = InteractiveAssistContext {
            is_interactive_tty: true,
            has_tui_renderer: false,
            has_web_approval_bridge: false,
            unattended: false,
            headless: false,
            supervised_background: false,
            subagent_depth: 0,
            is_daemon: false,
        };
        assert!(can_prompt_workdir_or_jit(&interactive_tty));

        let web_only = InteractiveAssistContext {
            is_interactive_tty: false,
            has_web_approval_bridge: true,
            ..interactive_tty
        };
        assert!(can_prompt_workdir_or_jit(&web_only));

        for blocked in [
            InteractiveAssistContext {
                unattended: true,
                ..interactive_tty
            },
            InteractiveAssistContext {
                headless: true,
                ..interactive_tty
            },
            InteractiveAssistContext {
                supervised_background: true,
                ..interactive_tty
            },
            InteractiveAssistContext {
                subagent_depth: 1,
                ..interactive_tty
            },
            InteractiveAssistContext {
                is_daemon: true,
                ..interactive_tty
            },
            InteractiveAssistContext {
                is_interactive_tty: false,
                has_tui_renderer: false,
                has_web_approval_bridge: false,
                ..interactive_tty
            },
        ] {
            assert!(!can_prompt_workdir_or_jit(&blocked));
        }
    }
}
