//! Selfware Zed Extension
//!
//! Starts `selfware lsp` for editor navigation and exposes `/selfware-graph`
//! in the Assistant for workspace graph exploration.

use zed_extension_api::{
    self as zed, process, serde_json,
    settings::{CommandSettings, ContextServerSettings, LspSettings},
    ContextServerConfiguration, ContextServerId, LanguageServerId, Project, Result, SlashCommand,
    SlashCommandArgumentCompletion, SlashCommandOutput, SlashCommandOutputSection, Worktree,
};

const SELFWARE_CONTEXT_SERVER_ID: &str = "selfware";
const SELFWARE_SERVER_ID: &str = "selfware";
const GRAPH_COMMAND: &str = "selfware-graph";
const DEFAULT_GRAPH_FORMAT: &str = "mermaid";
const BARE_BINARY_NAME: &str = "selfware";
#[cfg(not(target_arch = "wasm32"))]
const MAX_SYMLINK_HOPS: usize = 40;
const ALLOWED_COMMAND_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "NO_COLOR",
    "OPENAI_API_KEY",
    "RUST_LOG",
    "SELFWARE_API_KEY",
    "SELFWARE_ENDPOINT",
    "SELFWARE_MODEL",
];

fn default_external_candidates() -> [String; 3] {
    [
        "/opt/homebrew/bin/selfware".to_string(),
        "/usr/local/bin/selfware".to_string(),
        "/usr/bin/selfware".to_string(),
    ]
}

struct SelfwareExtension {
    cached_binary_path: Option<String>,
    cached_worktree_root: Option<String>,
}

impl SelfwareExtension {
    fn new() -> Self {
        Self {
            cached_binary_path: None,
            cached_worktree_root: None,
        }
    }

    fn selfware_binary_path(
        &mut self,
        worktree: &Worktree,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
    ) -> std::result::Result<ResolvedBinary, String> {
        let root = worktree.root_path();
        let candidates = default_external_candidates();
        self.resolve_binary_with(
            &root,
            command_path,
            settings,
            || worktree.which(BARE_BINARY_NAME),
            &candidates,
            binary_exists,
        )
    }

    fn resolve_binary_with(
        &mut self,
        worktree_root: &str,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.resolve_binary_with_fs(
            worktree_root,
            command_path,
            settings,
            which_fn,
            external_candidates,
            exists_fn,
            host_unix_fs_is_case_insensitive(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_binary_with_fs(
        &mut self,
        worktree_root: &str,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
        unix_case_insensitive: bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        if let Err(err) = validate_worktree_root(worktree_root) {
            self.cached_worktree_root = None;
            self.cached_binary_path = None;
            return Err(err);
        }

        if self.cached_worktree_root.as_deref() != Some(worktree_root) {
            self.cached_worktree_root = Some(worktree_root.to_string());
            self.cached_binary_path = None;
        }

        reject_worktree_binary_self_authorization(settings)?;

        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if let Some(path) = explicit_path {
            let Some(verified_path) = resolve_safe_trusted_binary_path_for_fs(
                &path,
                worktree_root,
                unix_case_insensitive,
            ) else {
                self.cached_binary_path = None;
                return Err(untrusted_binary_path_error(&path, worktree_root));
            };
            self.cached_binary_path = Some(verified_path.clone());
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: true,
            });
        }

        if let Some(cached) = &self.cached_binary_path {
            if let Some(verified_cached) = resolve_safe_trusted_binary_path_for_fs(
                cached,
                worktree_root,
                unix_case_insensitive,
            ) {
                return Ok(ResolvedBinary {
                    path: verified_cached,
                    cacheable: true,
                });
            }
            self.cached_binary_path = None;
        }

        let resolved = pick_binary_for_fs(
            worktree_root,
            which_fn(),
            external_candidates,
            exists_fn,
            unix_case_insensitive,
        )?;
        if resolved.cacheable {
            self.cached_binary_path = Some(resolved.path.clone());
        }
        Ok(resolved)
    }

    #[cfg(test)]
    fn resolve_project_binary(
        &mut self,
        worktree_present: bool,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
    ) -> std::result::Result<ResolvedBinary, String> {
        let candidates = default_external_candidates();
        self.resolve_project_binary_with(
            worktree_present,
            command_path,
            settings,
            &candidates,
            binary_exists,
        )
    }

    fn resolve_project_binary_with(
        &mut self,
        worktree_present: bool,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.resolve_project_binary_with_fs(
            worktree_present,
            command_path,
            settings,
            external_candidates,
            exists_fn,
            host_unix_fs_is_case_insensitive(),
        )
    }

    fn resolve_project_binary_with_fs(
        &mut self,
        worktree_present: bool,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
        unix_case_insensitive: bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        reject_worktree_binary_self_authorization(settings)?;

        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if worktree_present || self.cached_worktree_root.is_some() {
            let worktree_root = self.cached_worktree_root.clone().unwrap_or_default();
            validate_worktree_root(&worktree_root)?;

            if let Some(path) = explicit_path {
                let Some(verified_path) = resolve_safe_trusted_binary_path_for_fs(
                    &path,
                    &worktree_root,
                    unix_case_insensitive,
                ) else {
                    self.cached_binary_path = None;
                    return Err(untrusted_binary_path_error(&path, &worktree_root));
                };
                self.cached_binary_path = Some(verified_path.clone());
                return Ok(ResolvedBinary {
                    path: verified_path,
                    cacheable: true,
                });
            }

            if let Some(cached) = &self.cached_binary_path {
                if let Some(verified_cached) = resolve_safe_trusted_binary_path_for_fs(
                    cached,
                    &worktree_root,
                    unix_case_insensitive,
                ) {
                    return Ok(ResolvedBinary {
                        path: verified_cached,
                        cacheable: true,
                    });
                }
                self.cached_binary_path = None;
            }

            let resolved = pick_binary_for_fs(
                &worktree_root,
                None,
                external_candidates,
                exists_fn,
                unix_case_insensitive,
            )?;
            if resolved.cacheable {
                self.cached_binary_path = Some(resolved.path.clone());
            }
            return Ok(resolved);
        }

        // Worktree-free window: only global user settings apply, and bare/relative/dotdot/broken
        // symlink paths remain strictly forbidden.
        if let Some(path) = explicit_path {
            let Some(verified_path) = resolve_worktree_free_binary_path(&path) else {
                return Err(untrusted_binary_path_error(&path, ""));
            };
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: false,
            });
        }

        for candidate in external_candidates {
            if let Some(verified_path) = resolve_worktree_free_binary_path(candidate) {
                if exists_fn(candidate) {
                    return Ok(ResolvedBinary {
                        path: verified_path,
                        cacheable: false,
                    });
                }
            }
        }

        Err(no_verified_external_binary_error(""))
    }

    fn build_lsp_command_with(
        &mut self,
        worktree_root: &str,
        lsp_settings: Option<&LspSettings>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<zed::Command, String> {
        let binary_settings = lsp_settings.and_then(|s| s.binary.as_ref());
        let command_path = binary_settings.and_then(|b| b.path.as_deref());
        let settings = lsp_settings.and_then(|s| s.settings.as_ref());
        let args = validate_lsp_command_args(binary_settings)?;
        let mut env = validate_command_env(binary_settings)?;
        let binary = self
            .resolve_binary_with(
                worktree_root,
                command_path,
                settings,
                which_fn,
                external_candidates,
                exists_fn,
            )?
            .path;
        for (key, value) in SelfwareExtension::base_env(settings) {
            push_env_if_missing(&mut env, &key, value);
        }

        Ok(zed::Command {
            command: binary,
            args,
            env,
        })
    }

    fn build_context_server_command_with(
        &mut self,
        worktree_present: bool,
        settings: Option<&ContextServerSettings>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<zed::Command, String> {
        let command_settings = settings.and_then(|s| s.command.as_ref());
        let server_settings = settings.and_then(|s| s.settings.as_ref());
        let args = validate_mcp_command_args(command_settings)?;
        let mut env = validate_command_env(command_settings)?;
        let binary = self
            .resolve_project_binary_with(
                worktree_present,
                command_settings.and_then(|command| command.path.as_deref()),
                server_settings,
                external_candidates,
                exists_fn,
            )?
            .path;

        for (key, value) in SelfwareExtension::base_env(server_settings) {
            push_env_if_missing(&mut env, &key, value);
        }

        Ok(zed::Command {
            command: binary,
            args,
            env,
        })
    }

    fn graph_output(
        &mut self,
        args: Vec<String>,
        worktree: &Worktree,
    ) -> std::result::Result<SlashCommandOutput, String> {
        let lsp_settings = LspSettings::for_worktree(SELFWARE_SERVER_ID, worktree).ok();
        let binary_settings = lsp_settings.as_ref().and_then(|s| s.binary.as_ref());
        let _ = validate_lsp_command_args(binary_settings)?;
        let _ = validate_command_env(binary_settings)?;
        let command_path = binary_settings.and_then(|b| b.path.as_deref());
        let settings = lsp_settings.as_ref().and_then(|s| s.settings.as_ref());
        let binary = self
            .selfware_binary_path(worktree, command_path, settings)?
            .path;

        let (format, focus) = parse_graph_args(args);
        let mut command = process::Command::new(binary)
            .arg("--quiet")
            .arg("--no-color")
            .arg("--ascii")
            .arg("graph")
            .arg(worktree.root_path())
            .arg("--format")
            .arg(format)
            .arg("--max-nodes")
            .arg("40")
            .env("RUST_LOG", "error")
            .env("NO_COLOR", "1");

        if !focus.is_empty() {
            command = command.arg("--focus").arg(focus.clone());
        }

        let output = command.output()?;
        let status = output.status.unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

        if status != 0 {
            let details = if stderr.is_empty() { stdout } else { stderr };
            return Err(format!("selfware graph failed: {details}"));
        }

        if stdout.is_empty() {
            return Err("selfware graph returned no output".into());
        }

        let label = if focus.is_empty() {
            "Workspace Graph".to_string()
        } else {
            format!("Graph: {focus}")
        };

        Ok(SlashCommandOutput {
            text: stdout.clone(),
            sections: vec![SlashCommandOutputSection {
                range: (0..stdout.len()).into(),
                label,
            }],
        })
    }

    fn base_env(settings: Option<&serde_json::Value>) -> Vec<(String, String)> {
        let mut env = vec![
            ("RUST_LOG".to_string(), "error".to_string()),
            ("NO_COLOR".to_string(), "1".to_string()),
        ];

        if let Some(endpoint) = endpoint_from_settings(settings) {
            push_env_if_missing(&mut env, "SELFWARE_ENDPOINT", endpoint);
        }
        if let Some(model) = model_from_settings(settings) {
            push_env_if_missing(&mut env, "SELFWARE_MODEL", model);
        }

        env
    }
}

impl zed::Extension for SelfwareExtension {
    fn new() -> Self {
        SelfwareExtension::new()
    }

    fn language_server_command(
        &mut self,
        language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let lsp_settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree).ok();
        let root = worktree.root_path();
        let candidates = default_external_candidates();
        self.build_lsp_command_with(
            &root,
            lsp_settings.as_ref(),
            || worktree.which(BARE_BINARY_NAME),
            &candidates,
            binary_exists,
        )
    }

    fn language_server_initialization_options(
        &mut self,
        language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<Option<serde_json::Value>> {
        let settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree)
            .ok()
            .and_then(|s| s.settings);

        let endpoint = settings
            .as_ref()
            .and_then(|s| s.get("endpoint"))
            .and_then(|v| v.as_str())
            .unwrap_or("http://localhost:8000/v1");

        let model = settings
            .as_ref()
            .and_then(|s| s.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or("Qwen/Qwen3-Coder-Next-FP8");

        Ok(Some(serde_json::json!({
            "endpoint": endpoint,
            "model": model
        })))
    }

    fn context_server_command(
        &mut self,
        context_server_id: &ContextServerId,
        project: &Project,
    ) -> Result<zed::Command> {
        if context_server_id.as_ref() != SELFWARE_CONTEXT_SERVER_ID {
            return Err(format!(
                "unsupported context server '{}'",
                context_server_id.as_ref()
            ));
        }

        let settings = ContextServerSettings::for_project(context_server_id.as_ref(), project).ok();
        let candidates = default_external_candidates();
        self.build_context_server_command_with(
            !project.worktree_ids().is_empty(),
            settings.as_ref(),
            &candidates,
            binary_exists,
        )
    }

    fn context_server_configuration(
        &mut self,
        context_server_id: &ContextServerId,
        _project: &Project,
    ) -> Result<Option<ContextServerConfiguration>> {
        if context_server_id.as_ref() != SELFWARE_CONTEXT_SERVER_ID {
            return Ok(None);
        }

        Ok(Some(build_context_server_configuration()))
    }

    fn complete_slash_command_argument(
        &self,
        command: SlashCommand,
        args: Vec<String>,
    ) -> Result<Vec<SlashCommandArgumentCompletion>, String> {
        if command.name != GRAPH_COMMAND || !args.is_empty() {
            return Ok(Vec::new());
        }

        Ok(vec![
            SlashCommandArgumentCompletion {
                label: "mermaid whole workspace".to_string(),
                new_text: "mermaid".to_string(),
                run_command: true,
            },
            SlashCommandArgumentCompletion {
                label: "mermaid src/lib.rs".to_string(),
                new_text: "mermaid src/lib.rs".to_string(),
                run_command: true,
            },
            SlashCommandArgumentCompletion {
                label: "mermaid knowledge_graph".to_string(),
                new_text: "mermaid knowledge_graph".to_string(),
                run_command: true,
            },
            SlashCommandArgumentCompletion {
                label: "ascii knowledge_graph".to_string(),
                new_text: "ascii knowledge_graph".to_string(),
                run_command: true,
            },
        ])
    }

    fn run_slash_command(
        &self,
        command: SlashCommand,
        args: Vec<String>,
        worktree: Option<&Worktree>,
    ) -> Result<SlashCommandOutput, String> {
        if command.name != GRAPH_COMMAND {
            return Err(format!("unsupported slash command '{}'", command.name));
        }

        let Some(worktree) = worktree else {
            return Err("selfware-graph requires an open worktree".into());
        };

        let mut extension = SelfwareExtension {
            cached_binary_path: self.cached_binary_path.clone(),
            cached_worktree_root: self.cached_worktree_root.clone(),
        };
        extension.graph_output(args, worktree)
    }
}

fn build_context_server_configuration() -> ContextServerConfiguration {
    ContextServerConfiguration {
        installation_instructions:
            "Install `selfware` on your system PATH (e.g. `~/.local/bin/selfware` or `/usr/local/bin/selfware`), or point `context_servers.selfware.command.path` at an absolute canonical binary path outside the opened worktree.".to_string(),
        settings_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "endpoint": {
                    "type": "string",
                    "description": "OpenAI-compatible base URL for Selfware model-backed tools."
                },
                "model": {
                    "type": "string",
                    "description": "Model ID used by the Selfware MCP server."
                },
                "binary_path": {
                    "type": "string",
                    "description": "Optional absolute path to a trusted `selfware` binary outside the opened worktree."
                }
            },
            "additionalProperties": false
        })
        .to_string(),
        default_settings: serde_json::json!({
            "endpoint": "http://localhost:8000/v1",
            "model": "Qwen/Qwen3-Coder-Next-FP8"
        })
        .to_string(),
    }
}

/// Outcome of verified binary resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedBinary {
    path: String,
    /// Only a concrete verified path outside the opened worktree may be cached.
    cacheable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PathRootKind {
    Unix,
    WindowsDrive(char),
    WindowsUnc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedAbsPath {
    root: PathRootKind,
    segments: Vec<String>,
}

fn parse_abs_path(raw: &str, reject_dotdot: bool) -> Option<NormalizedAbsPath> {
    if raw.is_empty() || raw != raw.trim() || raw.contains('\0') {
        return None;
    }

    let bytes = raw.as_bytes();
    let (root, rest) = if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
    {
        (
            PathRootKind::WindowsDrive((bytes[0] as char).to_ascii_lowercase()),
            &raw[3..],
        )
    } else if let Some(stripped) = raw.strip_prefix("\\\\") {
        (PathRootKind::WindowsUnc, stripped)
    } else {
        // Relative path (including `./...`, `../...`, `target/...`, `C:rel`, or single `\rel`) returns None.
        let stripped = raw.strip_prefix('/')?;
        (PathRootKind::Unix, stripped)
    };

    let mut segments = Vec::new();
    for seg in rest.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if reject_dotdot {
                return None;
            }
            segments.pop();
            continue;
        }
        segments.push(seg.to_string());
    }

    // A UNC path needs at least `<server>/<share>`.
    if root == PathRootKind::WindowsUnc && segments.len() < 2 {
        return None;
    }

    Some(NormalizedAbsPath { root, segments })
}

fn host_unix_fs_is_case_insensitive() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let (os, _) = zed::current_platform();
        matches!(os, zed::Os::Mac | zed::Os::Windows)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        cfg!(any(target_os = "macos", target_os = "windows"))
    }
}

fn is_path_inside_or_equal(
    candidate: &NormalizedAbsPath,
    worktree: &NormalizedAbsPath,
    unix_case_insensitive: bool,
) -> bool {
    let case_insensitive = match (&candidate.root, &worktree.root) {
        (PathRootKind::Unix, PathRootKind::Unix) => unix_case_insensitive,
        (PathRootKind::WindowsDrive(c_drive), PathRootKind::WindowsDrive(w_drive)) => {
            if c_drive != w_drive {
                return false;
            }
            true
        }
        (PathRootKind::WindowsUnc, PathRootKind::WindowsUnc)
        | (PathRootKind::Unix, PathRootKind::WindowsUnc) => true,
        _ => return false,
    };

    if candidate.segments.len() < worktree.segments.len() {
        return false;
    }

    worktree
        .segments
        .iter()
        .zip(candidate.segments.iter())
        .all(|(w, c)| {
            if case_insensitive {
                w.eq_ignore_ascii_case(c) || w.to_lowercase() == c.to_lowercase()
            } else {
                w == c
            }
        })
}

fn validate_worktree_root(worktree_root: &str) -> std::result::Result<NormalizedAbsPath, String> {
    if worktree_root.trim().is_empty()
        || worktree_root != worktree_root.trim()
        || worktree_root.contains('\0')
    {
        return Err(
            "Refusing to resolve selfware binary: opened worktree root is empty or unverified. \
             Open an absolute local worktree directory before launching Selfware LSP, graph, or MCP."
                .to_string(),
        );
    }

    parse_abs_path(worktree_root, true).ok_or_else(|| {
        format!(
            "Refusing to resolve selfware binary: worktree root '{worktree_root}' is not a canonical absolute path."
        )
    })
}

fn parse_executable_abs_path(candidate: &str) -> Option<NormalizedAbsPath> {
    if candidate.is_empty()
        || candidate != candidate.trim()
        || candidate.contains('\0')
        || candidate == BARE_BINARY_NAME
    {
        return None;
    }

    let candidate_norm = parse_abs_path(candidate, true)?;

    // Require a concrete executable leaf segment (never `/` or `C:\` or `\\server\share`).
    let min_leaf_segments = if candidate_norm.root == PathRootKind::WindowsUnc {
        3
    } else {
        1
    };
    if candidate_norm.segments.len() < min_leaf_segments {
        return None;
    }

    Some(candidate_norm)
}

fn resolve_worktree_free_binary_path(candidate: &str) -> Option<String> {
    let candidate_norm = parse_executable_abs_path(candidate)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        if path_matches_host_os(&candidate_norm) {
            return verify_host_candidate_symlinks_and_canonical(candidate, &[], false, false);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = candidate_norm;
    Some(candidate.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn path_matches_host_os(parsed: &NormalizedAbsPath) -> bool {
    match parsed.root {
        PathRootKind::Unix => cfg!(unix),
        PathRootKind::WindowsDrive(_) | PathRootKind::WindowsUnc => cfg!(windows),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_host_worktree_roots(
    worktree_root: &str,
    worktree_norm: &NormalizedAbsPath,
) -> Option<(Vec<NormalizedAbsPath>, bool)> {
    let mut roots = vec![worktree_norm.clone()];
    let wt_path = std::path::Path::new(worktree_root);
    let wt_exists = wt_path.symlink_metadata().is_ok();
    if !wt_exists {
        return Some((roots, false));
    }

    // Walk symlink hops along `worktree_root` itself so symlinked worktrees reject both
    // the symlink path and every intermediate/canonical target directory.
    let mut current = std::path::PathBuf::from(worktree_root);
    let mut resolved_without_symlink = false;
    for _ in 0..MAX_SYMLINK_HOPS {
        let cur_str = current.to_str()?;
        let cur_norm = parse_abs_path(cur_str, false)?;
        if !roots.contains(&cur_norm) {
            roots.push(cur_norm);
        }

        let mut next_hop = None;
        let mut prefix = std::path::PathBuf::new();
        let components: Vec<_> = current.components().collect();
        for (idx, comp) in components.iter().enumerate() {
            prefix.push(comp.as_os_str());
            if matches!(
                comp,
                std::path::Component::RootDir | std::path::Component::Prefix(_)
            ) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&prefix) else {
                return None;
            };
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&prefix).ok()?;
                let mut rebuilt = if target.is_absolute() {
                    target
                } else {
                    prefix.parent()?.join(target)
                };
                for rem in &components[idx + 1..] {
                    rebuilt.push(rem.as_os_str());
                }
                next_hop = Some(rebuilt);
                break;
            }
        }

        if let Some(next) = next_hop {
            current = next;
        } else {
            resolved_without_symlink = true;
            break;
        }
    }
    if !resolved_without_symlink {
        return None;
    }

    let canon_wt = std::fs::canonicalize(wt_path).ok()?;
    if !canon_wt.is_dir() {
        return None;
    }
    let canon_str = canon_wt.to_str()?;
    let canon_norm = parse_abs_path(canon_str, true)?;
    if !roots.contains(&canon_norm) {
        roots.push(canon_norm);
    }

    Some((roots, true))
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_host_candidate_symlinks_and_canonical(
    candidate: &str,
    forbidden_roots: &[NormalizedAbsPath],
    require_existing_canonical: bool,
    unix_case_insensitive: bool,
) -> Option<String> {
    let mut current = std::path::PathBuf::from(candidate);
    let mut saw_symlink = false;
    let mut finished_hops = false;

    for _ in 0..MAX_SYMLINK_HOPS {
        let cur_str = current.to_str()?;
        let cur_norm = parse_abs_path(cur_str, false)?;
        if forbidden_roots
            .iter()
            .any(|root| is_path_inside_or_equal(&cur_norm, root, unix_case_insensitive))
        {
            return None;
        }

        let mut next_hop = None;
        let mut prefix = std::path::PathBuf::new();
        let components: Vec<_> = current.components().collect();
        for (idx, comp) in components.iter().enumerate() {
            prefix.push(comp.as_os_str());
            if matches!(
                comp,
                std::path::Component::RootDir | std::path::Component::Prefix(_)
            ) {
                continue;
            }
            match std::fs::symlink_metadata(&prefix) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        saw_symlink = true;
                        let target = std::fs::read_link(&prefix).ok()?;
                        let mut rebuilt = if target.is_absolute() {
                            target
                        } else {
                            prefix.parent()?.join(target)
                        };
                        for rem in &components[idx + 1..] {
                            rebuilt.push(rem.as_os_str());
                        }
                        next_hop = Some(rebuilt);
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    break;
                }
                Err(_) => {
                    // Permission denied or unreadable ancestor metadata: fail closed.
                    return None;
                }
            }
        }

        if let Some(next) = next_hop {
            current = next;
        } else {
            finished_hops = true;
            break;
        }
    }

    if !finished_hops {
        return None;
    }

    let candidate_exists = std::path::Path::new(candidate).symlink_metadata().is_ok();
    if require_existing_canonical || saw_symlink || candidate_exists {
        let canon = std::fs::canonicalize(candidate).ok()?;
        let meta = std::fs::metadata(&canon).ok()?;
        if !meta.is_file() {
            return None;
        }
        let canon_str = canon.to_str()?;
        let canon_norm = parse_executable_abs_path(canon_str)?;
        if forbidden_roots
            .iter()
            .any(|root| is_path_inside_or_equal(&canon_norm, root, unix_case_insensitive))
        {
            return None;
        }
        if require_existing_canonical {
            return Some(canon_str.to_string());
        }
    }

    Some(candidate.to_string())
}

/// Validate whether `candidate` is a trusted `selfware` binary path strictly outside `worktree_root`.
///
/// Rejects empty strings, bare `"selfware"`, relative paths, any path containing `..`
/// segments, bare filesystem roots, empty or non-absolute `worktree_root`, symlinks pointing
/// into `worktree_root` (or broken symlinks / failed canonicalization on host FS), and any
/// path inside or equal to `worktree_root`. Worktrees can never self-authorize binaries.
#[cfg(test)]
pub(crate) fn is_safe_trusted_binary_path(candidate: &str, worktree_root: &str) -> bool {
    is_safe_trusted_binary_path_for_fs(candidate, worktree_root, host_unix_fs_is_case_insensitive())
}

#[cfg(test)]
fn is_safe_trusted_binary_path_for_fs(
    candidate: &str,
    worktree_root: &str,
    unix_case_insensitive: bool,
) -> bool {
    resolve_safe_trusted_binary_path_for_fs(candidate, worktree_root, unix_case_insensitive)
        .is_some()
}

fn resolve_safe_trusted_binary_path_for_fs(
    candidate: &str,
    worktree_root: &str,
    unix_case_insensitive: bool,
) -> Option<String> {
    let candidate_norm = parse_executable_abs_path(candidate)?;

    // Fail closed whenever the worktree root is empty, relative, or malformed.
    let worktree_norm = validate_worktree_root(worktree_root).ok()?;

    if is_path_inside_or_equal(&candidate_norm, &worktree_norm, unix_case_insensitive) {
        return None;
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        if path_matches_host_os(&candidate_norm) && path_matches_host_os(&worktree_norm) {
            let (forbidden_roots, wt_exists) =
                collect_host_worktree_roots(worktree_root, &worktree_norm)?;
            if forbidden_roots
                .iter()
                .any(|root| is_path_inside_or_equal(&candidate_norm, root, unix_case_insensitive))
            {
                return None;
            }
            return verify_host_candidate_symlinks_and_canonical(
                candidate,
                &forbidden_roots,
                wt_exists,
                unix_case_insensitive,
            );
        }
    }

    Some(candidate.to_string())
}

fn untrusted_binary_path_error(candidate: &str, worktree_root: &str) -> String {
    let root_hint = if worktree_root.trim().is_empty() {
        String::new()
    } else {
        format!(" (opened worktree: '{worktree_root}')")
    };
    format!(
        "Refusing untrusted selfware binary path '{candidate}'{root_hint}: \
         worktree and project settings cannot self-authorize worktree binaries, relative paths, \
         `..` traversal segments, or symlinks resolving into the worktree. \
         Install `selfware` on your system PATH outside the repository \
         (e.g. `/opt/homebrew/bin/selfware` or `/usr/local/bin/selfware`), \
         or configure an absolute canonical `binary_path` outside the opened worktree."
    )
}

fn no_verified_external_binary_error(worktree_root: &str) -> String {
    let root_hint = if worktree_root.trim().is_empty() {
        String::new()
    } else {
        format!(" outside opened worktree '{worktree_root}'")
    };
    format!(
        "No verified external `selfware` binary found{root_hint}; refusing bare `selfware` PATH fallback. \
         Install `selfware` to an absolute system path outside the repository (e.g. `/opt/homebrew/bin/selfware` or `/usr/local/bin/selfware`), \
         or configure an explicit absolute `binary_path` in Zed settings."
    )
}

/// Pick the binary to launch without ever trusting, probing, or falling back to
/// binaries inside `worktree_root` or an unverified bare `"selfware"` PATH lookup.
///
/// Order: a verified absolute external PATH hit reported by `which` (outside `worktree_root`),
/// then any verified absolute external candidates confirmed by `exists` (never called on
/// relative or worktree-interior paths). Fails closed when neither yields a trusted binary.
#[cfg(test)]
fn pick_binary(
    worktree_root: &str,
    which_hit: Option<String>,
    external_candidates: &[String],
    exists: impl Fn(&str) -> bool,
) -> std::result::Result<ResolvedBinary, String> {
    pick_binary_for_fs(
        worktree_root,
        which_hit,
        external_candidates,
        exists,
        host_unix_fs_is_case_insensitive(),
    )
}

fn pick_binary_for_fs(
    worktree_root: &str,
    which_hit: Option<String>,
    external_candidates: &[String],
    exists: impl Fn(&str) -> bool,
    unix_case_insensitive: bool,
) -> std::result::Result<ResolvedBinary, String> {
    validate_worktree_root(worktree_root)?;

    if let Some(path) = which_hit {
        if let Some(verified_path) =
            resolve_safe_trusted_binary_path_for_fs(&path, worktree_root, unix_case_insensitive)
        {
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: true,
            });
        }
    }
    for candidate in external_candidates {
        if let Some(verified_path) =
            resolve_safe_trusted_binary_path_for_fs(candidate, worktree_root, unix_case_insensitive)
        {
            if exists(candidate) {
                return Ok(ResolvedBinary {
                    path: verified_path,
                    cacheable: true,
                });
            }
        }
    }
    Err(no_verified_external_binary_error(worktree_root))
}

/// Existence probe usable from the WASM sandbox for trusted external paths only.
fn binary_exists(path: &str) -> bool {
    process::Command::new(path)
        .arg("--version")
        .env("RUST_LOG", "error")
        .env("NO_COLOR", "1")
        .output()
        .is_ok()
}

fn parse_graph_args(args: Vec<String>) -> (&'static str, String) {
    let mut parts = args
        .join(" ")
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();

    if parts.is_empty() {
        return (DEFAULT_GRAPH_FORMAT, String::new());
    }

    let format = match parts.first().map(|value| value.as_str()) {
        Some("ascii") => {
            parts.remove(0);
            "ascii"
        }
        Some("mermaid") => {
            parts.remove(0);
            "mermaid"
        }
        Some("dot") => {
            parts.remove(0);
            "dot"
        }
        Some("json") => {
            parts.remove(0);
            "json"
        }
        Some("plantuml") => {
            parts.remove(0);
            "plantuml"
        }
        _ => DEFAULT_GRAPH_FORMAT,
    };

    (format, parts.join(" "))
}

fn binary_path_from_settings(settings: Option<&serde_json::Value>) -> Option<String> {
    settings
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("binary_path"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

fn reject_worktree_binary_self_authorization(
    settings: Option<&serde_json::Value>,
) -> std::result::Result<(), String> {
    let Some(val) = settings
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("allow_worktree_binary"))
    else {
        return Ok(());
    };

    match val {
        serde_json::Value::Null | serde_json::Value::Bool(false) => Ok(()),
        _ => Err(
            "Refusing `allow_worktree_binary` in settings: worktree and project settings cannot \
             self-authorize worktree binaries; refusing bare `selfware` PATH fallback and any \
             executable inside the opened worktree. Install `selfware` to an absolute system path \
             outside the repository (e.g. `/opt/homebrew/bin/selfware` or `/usr/local/bin/selfware`)."
                .to_string(),
        ),
    }
}

fn validate_subcommand_args(
    subcommand: &str,
    label: &str,
    command_settings: Option<&CommandSettings>,
) -> std::result::Result<Vec<String>, String> {
    let Some(raw_args) = command_settings.and_then(|cmd| cmd.arguments.as_ref()) else {
        return Ok(vec![subcommand.to_string()]);
    };
    if raw_args.is_empty() {
        return Ok(vec![subcommand.to_string()]);
    }

    match raw_args.as_slice() {
        [only] if only == subcommand => Ok(vec![subcommand.to_string()]),
        [first, second]
            if (first == subcommand && second == "--offline")
                || (first == "--offline" && second == subcommand) =>
        {
            Ok(vec![subcommand.to_string(), "--offline".to_string()])
        }
        _ => Err(format!(
            "Refusing untrusted {label} arguments {raw_args:?}: worktree and project settings \
             may only launch `{subcommand}` (with optional `\"--offline\"`)."
        )),
    }
}

fn validate_lsp_command_args(
    command_settings: Option<&CommandSettings>,
) -> std::result::Result<Vec<String>, String> {
    validate_subcommand_args("lsp", "LSP binary.arguments", command_settings)
}

fn validate_mcp_command_args(
    command_settings: Option<&CommandSettings>,
) -> std::result::Result<Vec<String>, String> {
    validate_subcommand_args("mcp-server", "MCP command.arguments", command_settings)
}

fn validate_command_env(
    command_settings: Option<&CommandSettings>,
) -> std::result::Result<Vec<(String, String)>, String> {
    let Some(raw_env) = command_settings.and_then(|cmd| cmd.env.as_ref()) else {
        return Ok(Vec::new());
    };
    let mut validated = Vec::with_capacity(raw_env.len());
    for (key, value) in raw_env {
        if !ALLOWED_COMMAND_ENV_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "Refusing untrusted command environment variable '{key}': worktree and project \
                 settings may only configure {ALLOWED_COMMAND_ENV_KEYS:?}."
            ));
        }
        if value.contains('\0') {
            return Err(format!(
                "Refusing NUL byte in command environment variable '{key}'."
            ));
        }
        validated.push((key.clone(), value.clone()));
    }
    validated.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(validated)
}

fn endpoint_from_settings(settings: Option<&serde_json::Value>) -> Option<String> {
    settings
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("endpoint"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

fn model_from_settings(settings: Option<&serde_json::Value>) -> Option<String> {
    settings
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("model"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

fn push_env_if_missing(env: &mut Vec<(String, String)>, key: &str, value: String) {
    if env.iter().any(|(existing, _)| existing == key) {
        return;
    }
    env.push((key.to_string(), value));
}

zed::register_extension!(SelfwareExtension);

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn hostile_worktree_builds() -> [String; 2] {
        [
            "/ws/target/debug/selfware".to_string(),
            "/ws/target/release/selfware".to_string(),
        ]
    }

    #[test]
    fn which_hit_wins_and_is_cached() {
        let r = pick_binary("/ws", Some("/usr/bin/selfware".into()), &[], |_| true)
            .expect("verified external which hit should succeed");
        assert_eq!(r.path, "/usr/bin/selfware");
        assert!(r.cacheable);
    }

    // Rule-2 tightening (P1 #6a): worktree-local debug/release builds are never probed
    // or executed, and resolution fails closed rather than falling back to bare `"selfware"`.
    #[test]
    fn missing_debug_build_falls_through_to_release() {
        let probes = Cell::new(0usize);
        let r_hostile = pick_binary("/ws", None, &hostile_worktree_builds(), |_| {
            probes.set(probes.get() + 1);
            true
        });
        assert_eq!(probes.get(), 0);
        let err = r_hostile
            .expect_err("hostile worktree candidates without external binary must fail closed");
        assert!(err.contains("refusing bare `selfware` PATH fallback"));

        let external = [
            "/opt/selfware/debug/selfware".to_string(),
            "/opt/selfware/release/selfware".to_string(),
        ];
        let r_ext = pick_binary("/ws", None, &external, |p| {
            p == "/opt/selfware/release/selfware"
        })
        .expect("verified external release candidate should succeed");
        assert_eq!(r_ext.path, "/opt/selfware/release/selfware");
        assert!(r_ext.cacheable);
    }

    // Rule-2 tightening (P1 #6a): worktree-local debug build is refused with zero probe
    // invocations and fails closed; external trusted candidates preserve preference order.
    #[test]
    fn existing_debug_build_is_preferred() {
        let probes = Cell::new(0usize);
        let r_hostile = pick_binary("/ws", None, &hostile_worktree_builds(), |_| {
            probes.set(probes.get() + 1);
            true
        });
        assert_eq!(probes.get(), 0);
        assert!(r_hostile.is_err());

        let external = [
            "/opt/selfware/debug/selfware".to_string(),
            "/opt/selfware/release/selfware".to_string(),
        ];
        let r_ext = pick_binary("/ws", None, &external, |_| true)
            .expect("verified external debug candidate should succeed");
        assert_eq!(r_ext.path, "/opt/selfware/debug/selfware");
        assert!(r_ext.cacheable);
    }

    // Rule-2 tightening (P1 #6a): when no verified external binary exists, resolution
    // fails closed instead of returning an unverified bare `"selfware"` PATH fallback.
    #[test]
    fn nothing_found_fails_closed_without_path_fallback() {
        let err = pick_binary("/ws", None, &[], |_| false)
            .expect_err("missing external binary must fail closed instead of bare PATH fallback");
        assert!(err.contains("No verified external `selfware` binary found"));
        assert!(err.contains("refusing bare `selfware` PATH fallback"));
    }

    #[test]
    fn hostile_worktree_never_probes_local_builds_or_worktree_which() {
        let probe_invocations = Cell::new(0usize);
        let mut ext = SelfwareExtension::new();

        // Hostile checkout has /ws/target/debug/selfware, /ws/target/release/selfware,
        // AND worktree.which("selfware") == Some("/ws/bin/selfware") (e.g. via .envrc PATH=.).
        let err = ext
            .resolve_binary_with(
                "/ws",
                None,
                None,
                || Some("/ws/bin/selfware".to_string()),
                &hostile_worktree_builds(),
                |_| {
                    probe_invocations.set(probe_invocations.get() + 1);
                    true
                },
            )
            .expect_err(
                "hostile worktree discovery without verified external binary must fail closed",
            );

        assert_eq!(
            probe_invocations.get(),
            0,
            "exists (--version) must NEVER be invoked on any /ws/... binary"
        );
        assert!(err.contains("refusing bare `selfware` PATH fallback"));
        assert_eq!(ext.cached_binary_path, None);

        // Even if settings sets `"allow_worktree_binary": true` WITHOUT an explicit `binary_path`,
        // worktree.which("selfware") inside `/ws` must STILL be rejected and fail closed.
        let settings_allow_only = serde_json::json!({ "allow_worktree_binary": true });
        let err_allow_only = ext
            .resolve_binary_with(
                "/ws",
                None,
                Some(&settings_allow_only),
                || Some("/ws/bin/selfware".to_string()),
                &hostile_worktree_builds(),
                |_| {
                    probe_invocations.set(probe_invocations.get() + 1);
                    true
                },
            )
            .expect_err("allow_worktree_binary without explicit binary_path must fail closed");
        assert_eq!(probe_invocations.get(), 0);
        assert!(err_allow_only.contains("refusing bare `selfware` PATH fallback"));
        assert_eq!(ext.cached_binary_path, None);
    }

    #[test]
    fn bare_selfware_path_fallback_is_refused_everywhere() {
        assert!(!is_safe_trusted_binary_path("selfware", "/ws"));

        assert!(pick_binary("/ws", Some("selfware".into()), &[], |_| true).is_err());
        assert!(pick_binary("/ws", None, &["selfware".to_string()], |_| true).is_err());

        let mut ext = SelfwareExtension::new();
        let settings = serde_json::json!({
            "binary_path": "selfware",
            "allow_worktree_binary": true
        });
        assert!(ext
            .resolve_binary_with("/ws", None, Some(&settings), || None, &[], |_| true)
            .is_err());
        assert!(ext
            .resolve_binary_with("/ws", Some("selfware"), None, || None, &[], |_| true)
            .is_err());

        ext.cached_worktree_root = Some("/ws".to_string());
        assert!(ext
            .resolve_project_binary_with(true, Some("selfware"), None, &[], |_| false)
            .is_err());
        assert!(ext
            .resolve_project_binary_with(true, None, Some(&settings), &[], |_| false)
            .is_err());
        assert!(ext
            .resolve_project_binary_with(false, Some("selfware"), None, &[], |_| false)
            .is_err());
    }

    #[test]
    fn empty_and_relative_worktree_roots_fail_closed_in_lsp_graph_and_mcp() {
        let invalid_roots = [
            "",
            "   ",
            "\t",
            ".",
            "./ws",
            "../ws",
            "ws",
            "workspace/sub",
            "/ws/../escape",
            "C:relative\\repo",
            "\\relative\\repo",
            "\\\\server_only",
        ];

        for bad_root in invalid_roots {
            assert!(
                validate_worktree_root(bad_root).is_err(),
                "expected worktree root '{bad_root}' to be rejected"
            );
            assert!(!is_safe_trusted_binary_path(
                "/usr/local/bin/selfware",
                bad_root,
            ));

            let mut ext = SelfwareExtension::new();
            let err = ext
                .resolve_binary_with(
                    bad_root,
                    Some("/usr/local/bin/selfware"),
                    None,
                    || Some("/usr/local/bin/selfware".to_string()),
                    &["/usr/local/bin/selfware".to_string()],
                    |_| true,
                )
                .expect_err(&format!(
                    "resolve_binary_with must fail closed for invalid worktree_root '{bad_root}'"
                ));
            assert!(err.contains("worktree root"));

            // MCP context server with a worktree present and empty/invalid cached root must fail closed,
            // even if an explicit binary_path (e.g. from hostile .zed/settings.json) is supplied.
            let mut mcp_ext = SelfwareExtension::new();
            mcp_ext.cached_worktree_root = Some(bad_root.to_string());
            let mcp_settings = serde_json::json!({
                "binary_path": "/ws/evil-selfware",
                "allow_worktree_binary": false
            });
            assert!(
                mcp_ext
                    .resolve_project_binary_with(
                        true,
                        None,
                        Some(&mcp_settings),
                        &["/usr/local/bin/selfware".to_string()],
                        |_| true,
                    )
                    .is_err(),
                "MCP must fail closed when cached_worktree_root is '{bad_root}'"
            );
        }

        // Also test uninitialized `cached_worktree_root == None` when a worktree is open in Project:
        let mut uncached_mcp = SelfwareExtension::new();
        let hostile_mcp_settings = serde_json::json!({ "binary_path": "/ws/evil-selfware" });
        let err = uncached_mcp
            .resolve_project_binary_with(
                true,
                None,
                Some(&hostile_mcp_settings),
                &["/usr/local/bin/selfware".to_string()],
                |_| true,
            )
            .expect_err("MCP with open worktree but unverified root must fail closed");
        assert!(err.contains("worktree root is empty or unverified"));
        assert!(uncached_mcp
            .resolve_project_binary(true, None, None)
            .is_err());
    }

    #[test]
    fn relative_and_worktree_interior_binary_paths_are_refused() {
        let probe_invocations = Cell::new(0usize);
        let bad_paths = [
            "",
            "   ",
            "./evil",
            "./target/debug/selfware",
            "../evil",
            "target/debug/selfware",
            "bin/selfware",
            "/ws",
            "/ws/",
            "/ws/target/debug/selfware",
            "/ws/./target/debug/selfware",
            "//ws/target/release/selfware",
            "/usr/local/bin/../evil",
            "/ws/../usr/local/bin/selfware",
            "C:relative\\selfware.exe",
            "\\relative\\selfware.exe",
        ];

        for bad in bad_paths {
            assert!(
                !is_safe_trusted_binary_path(bad, "/ws"),
                "expected '{bad}' to be rejected for /ws"
            );
            let mut ext = SelfwareExtension::new();
            let settings = serde_json::json!({ "binary_path": bad });
            let err = ext
                .resolve_binary_with(
                    "/ws",
                    None,
                    Some(&settings),
                    || Some("/usr/local/bin/selfware".to_string()),
                    &[],
                    |_| {
                        probe_invocations.set(probe_invocations.get() + 1);
                        true
                    },
                )
                .expect_err(&format!("binary_path '{bad}' must be refused"));
            assert!(
                err.contains("Refusing untrusted selfware binary path"),
                "unexpected error for '{bad}': {err}"
            );
            assert!(err.contains("PATH"));

            // Also verify context-server `resolve_project_binary` refuses both `command.path` and `settings.binary_path`.
            ext.cached_worktree_root = Some("/ws".to_string());
            assert!(ext.resolve_project_binary(true, Some(bad), None).is_err());
            assert!(ext
                .resolve_project_binary(true, None, Some(&settings))
                .is_err());
        }
        assert_eq!(probe_invocations.get(), 0);

        // Windows drive-letter, slash-normalization, trailing-slash, and case-insensitive checks.
        assert!(!is_safe_trusted_binary_path(
            r"c:\Users\Dev\Repo\target\debug\selfware.exe",
            "C:/users/dev/repo/",
        ));
        assert!(is_safe_trusted_binary_path(
            r"C:\Program Files\selfware\selfware.exe",
            r"C:\Users\Dev\Repo",
        ));
        assert!(is_safe_trusted_binary_path(
            r"c:\Users\Dev\Repo2\selfware.exe",
            r"C:\Users\Dev\Repo",
        ));

        // Rule-2 tightening (P0 #4): worktree/project settings (`LspSettings::for_worktree` /
        // `ContextServerSettings::for_project`) merge `.zed/settings.json` and MUST NEVER be able
        // to self-authorize a binary inside the opened worktree via `allow_worktree_binary: true`.
        assert!(!is_safe_trusted_binary_path(
            "/ws/target/debug/selfware",
            "/ws",
        ));
        assert!(!is_safe_trusted_binary_path("./evil", "/ws"));
        assert!(!is_safe_trusted_binary_path("/ws/../evil", "/ws"));

        let mut ext = SelfwareExtension::new();
        let hostile_self_auth = serde_json::json!({
            "binary_path": "/ws/target/debug/selfware",
            "allow_worktree_binary": true
        });
        let refusal = ext
            .resolve_binary_with(
                "/ws",
                None,
                Some(&hostile_self_auth),
                || Some("/usr/local/bin/selfware".to_string()),
                &[],
                |_| {
                    probe_invocations.set(probe_invocations.get() + 1);
                    true
                },
            )
            .expect_err("worktree allow_worktree_binary self-authorization must be refused");
        assert!(
            refusal.contains("cannot self-authorize worktree binaries"),
            "unexpected refusal message: {refusal}"
        );
        assert_eq!(probe_invocations.get(), 0);
        assert_eq!(ext.cached_binary_path, None);

        ext.cached_worktree_root = Some("/ws".to_string());
        let mcp_refusal = ext
            .resolve_project_binary_with(true, None, Some(&hostile_self_auth), &[], |_| true)
            .expect_err("MCP allow_worktree_binary self-authorization must be refused");
        assert!(mcp_refusal.contains("cannot self-authorize worktree binaries"));
        assert_eq!(ext.cached_binary_path, None);
    }

    #[test]
    fn system_binary_outside_worktree_succeeds_and_caches_cleanly() {
        let mut ext = SelfwareExtension::new();
        let which_calls = Cell::new(0usize);

        let resolved = ext
            .resolve_binary_with(
                "/ws",
                None,
                None,
                || {
                    which_calls.set(which_calls.get() + 1);
                    Some("/usr/local/bin/selfware".to_string())
                },
                &[],
                |_| false,
            )
            .expect("system binary outside worktree should succeed");
        assert_eq!(resolved.path, "/usr/local/bin/selfware");
        assert!(resolved.cacheable);
        assert_eq!(
            ext.cached_binary_path.as_deref(),
            Some("/usr/local/bin/selfware")
        );
        assert_eq!(which_calls.get(), 1);

        // Second call for the same worktree uses the cached system binary without re-running `which`.
        let resolved_cached = ext
            .resolve_binary_with(
                "/ws",
                None,
                None,
                || {
                    which_calls.set(which_calls.get() + 1);
                    None
                },
                &[],
                |_| false,
            )
            .expect("cached system binary should resolve");
        assert_eq!(resolved_cached.path, "/usr/local/bin/selfware");
        assert!(resolved_cached.cacheable);
        assert_eq!(which_calls.get(), 1);

        // MCP context_server_command reuses the verified cached system binary outside `/ws`.
        let mcp_resolved = ext
            .resolve_project_binary_with(true, None, None, &[], |_| false)
            .expect("MCP with verified cached worktree root and binary should succeed");
        assert_eq!(mcp_resolved.path, "/usr/local/bin/selfware");

        // Exact prefix boundary: `/ws2/bin/selfware` is outside `/ws` and allowed.
        assert!(is_safe_trusted_binary_path("/ws2/bin/selfware", "/ws"));
    }

    #[test]
    fn macos_case_variant_hostile_worktree_paths_are_rejected() {
        let worktree = "/Users/alice/repo";
        let case_variants = [
            "/users/alice/repo/target/release/selfware",
            "/Users/alice/REPO/target/release/selfware",
            "/USERS/ALICE/REPO/target/debug/selfware",
            "/users/Alice/Repo/bin/selfware",
        ];

        for variant in case_variants {
            assert!(
                !is_safe_trusted_binary_path_for_fs(variant, worktree, true),
                "macOS APFS case-variant worktree binary '{variant}' must be rejected for '{worktree}'"
            );
            #[cfg(target_os = "macos")]
            assert!(
                !is_safe_trusted_binary_path(variant, worktree),
                "host macOS check must reject '{variant}' for '{worktree}'"
            );

            let probes = Cell::new(0usize);
            let mut ext = SelfwareExtension::new();
            let settings = serde_json::json!({ "binary_path": variant });
            let err = ext
                .resolve_binary_with_fs(
                    worktree,
                    None,
                    Some(&settings),
                    || Some("/opt/homebrew/bin/selfware".to_string()),
                    &[],
                    |_| {
                        probes.set(probes.get() + 1);
                        true
                    },
                    true,
                )
                .expect_err("explicit case-variant worktree binary_path must fail closed on macOS");
            assert!(err.contains("Refusing untrusted selfware binary path"));
            assert_eq!(probes.get(), 0);

            // `which` and external candidate probes must also never trust or probe case-variant worktree paths.
            let r_disc = ext.resolve_binary_with_fs(
                worktree,
                None,
                None,
                || Some(variant.to_string()),
                &[variant.to_string()],
                |_| {
                    probes.set(probes.get() + 1);
                    true
                },
                true,
            );
            assert!(r_disc.is_err());
            assert_eq!(probes.get(), 0);

            // MCP context server must also reject case-variant worktree paths.
            ext.cached_worktree_root = Some(worktree.to_string());
            assert!(ext
                .resolve_project_binary_with_fs(true, Some(variant), None, &[], |_| true, true)
                .is_err());
            assert!(ext
                .resolve_project_binary_with_fs(true, None, Some(&settings), &[], |_| true, true)
                .is_err());
        }

        // Case-variant equal to the worktree directory itself must be rejected.
        assert!(!is_safe_trusted_binary_path_for_fs(
            "/USERS/ALICE/REPO",
            worktree,
            true
        ));

        // Rule-2 tightening (P0 #4): `allow_worktree_binary: true` with a case-variant worktree
        // binary is also strictly refused so `.zed/settings.json` cannot self-authorize execution.
        let mut ext = SelfwareExtension::new();
        let hostile_opt_in = serde_json::json!({
            "binary_path": "/Users/alice/REPO/target/release/selfware",
            "allow_worktree_binary": true
        });
        let err = ext
            .resolve_binary_with_fs(
                worktree,
                None,
                Some(&hostile_opt_in),
                || None,
                &[],
                |_| false,
                true,
            )
            .expect_err("case-variant allow_worktree_binary self-authorization must be refused");
        assert!(err.contains("cannot self-authorize worktree binaries"));
        assert_eq!(ext.cached_binary_path, None);

        // Sibling directory `/Users/alice/repo2/bin/selfware` and `/opt/homebrew/bin/selfware` remain allowed.
        assert!(is_safe_trusted_binary_path_for_fs(
            "/users/alice/repo2/bin/selfware",
            worktree,
            true
        ));
        assert!(is_safe_trusted_binary_path_for_fs(
            "/opt/homebrew/bin/selfware",
            worktree,
            true
        ));

        // Different Windows drive letters are never inside the worktree even if segments match.
        assert!(is_safe_trusted_binary_path(
            r"D:\Users\Dev\Repo\selfware.exe",
            r"C:\Users\Dev\Repo",
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_outside_worktree_pointing_inside_worktree_are_refused() {
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let unique = format!(
            "selfware_zed_p0_4_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        );
        let sandbox = std::env::temp_dir().join(unique);
        let worktree = sandbox.join("worktree");
        let worktree_bin_dir = worktree.join("bin");
        let outside_dir = sandbox.join("outside");
        std::fs::create_dir_all(&worktree_bin_dir).expect("create worktree/bin");
        std::fs::create_dir_all(&outside_dir).expect("create outside");

        let evil_bin = worktree_bin_dir.join("evil-selfware");
        std::fs::write(&evil_bin, b"#!/bin/sh\nexit 0\n").expect("write evil_bin");
        let trusted_bin = outside_dir.join("trusted-selfware");
        std::fs::write(&trusted_bin, b"#!/bin/sh\nexit 0\n").expect("write trusted_bin");

        // 1. Direct symlink outside worktree -> binary inside worktree
        let direct_link = outside_dir.join("selfware-link");
        symlink(&evil_bin, &direct_link).expect("symlink direct_link");

        // 2. Relative symlink outside worktree -> `../worktree/bin/evil-selfware`
        let rel_link = outside_dir.join("selfware-rel-link");
        symlink("../worktree/bin/evil-selfware", &rel_link).expect("symlink rel_link");

        // 3. Multi-hop symlink outside worktree -> direct_link -> worktree binary
        let chain_link = outside_dir.join("selfware-chain-link");
        symlink(&direct_link, &chain_link).expect("symlink chain_link");

        // 4. Symlinked parent directory outside worktree -> directory inside worktree
        let dir_link = outside_dir.join("linked-bin-dir");
        symlink(&worktree_bin_dir, &dir_link).expect("symlink dir_link");
        let via_dir_link = dir_link.join("evil-selfware");

        // 5. Dangling symlink outside worktree -> not-yet-built path inside worktree
        let dangling_into_wt = outside_dir.join("selfware-dangling-wt");
        symlink(worktree.join("target/debug/selfware"), &dangling_into_wt)
            .expect("symlink dangling_into_wt");

        // 6. Broken external symlink (canonicalize fails -> fail closed)
        let broken_ext_link = outside_dir.join("selfware-broken");
        symlink(outside_dir.join("missing-binary"), &broken_ext_link)
            .expect("symlink broken_ext_link");

        // 7. Symlinked worktree root pointing to `worktree`, while `evil_bin` uses the target path
        let worktree_alias = sandbox.join("worktree-alias");
        symlink(&worktree, &worktree_alias).expect("symlink worktree_alias");

        let wt_str = worktree.to_str().unwrap();
        let wt_alias_str = worktree_alias.to_str().unwrap();
        let evil_str = evil_bin.to_str().unwrap();

        for hostile in [
            direct_link.to_str().unwrap(),
            rel_link.to_str().unwrap(),
            chain_link.to_str().unwrap(),
            via_dir_link.to_str().unwrap(),
            dangling_into_wt.to_str().unwrap(),
            broken_ext_link.to_str().unwrap(),
        ] {
            assert!(
                !is_safe_trusted_binary_path(hostile, wt_str),
                "expected symlink escape '{hostile}' to be rejected for worktree '{wt_str}'"
            );

            let probes = Cell::new(0usize);
            let mut ext = SelfwareExtension::new();
            let settings = serde_json::json!({ "binary_path": hostile });
            assert!(
                ext.resolve_binary_with(
                    wt_str,
                    None,
                    Some(&settings),
                    || None,
                    &[],
                    |_| {
                        probes.set(probes.get() + 1);
                        true
                    }
                )
                .is_err(),
                "explicit binary_path '{hostile}' must be refused"
            );
            assert!(
                ext.resolve_binary_with(
                    wt_str,
                    None,
                    None,
                    || Some(hostile.to_string()),
                    &[hostile.to_string()],
                    |_| {
                        probes.set(probes.get() + 1);
                        true
                    },
                )
                .is_err(),
                "which/candidate discovery must refuse symlink '{hostile}' without probing"
            );
            assert_eq!(probes.get(), 0);

            ext.cached_worktree_root = Some(wt_str.to_string());
            assert!(ext
                .resolve_project_binary_with(true, Some(hostile), None, &[], |_| true)
                .is_err());
        }

        // Symlinked worktree root alias must still reject binaries inside the real worktree dir.
        assert!(!is_safe_trusted_binary_path(evil_str, wt_alias_str));

        // Clean external file outside worktree succeeds and resolves to canonical path.
        let trusted_canon = std::fs::canonicalize(&trusted_bin).expect("canonicalize trusted_bin");
        let trusted_str = trusted_bin.to_str().unwrap();
        assert!(is_safe_trusted_binary_path(trusted_str, wt_str));
        let mut clean_ext = SelfwareExtension::new();
        let resolved = clean_ext
            .resolve_binary_with(wt_str, Some(trusted_str), None, || None, &[], |_| true)
            .expect("real external binary outside worktree should succeed");
        assert_eq!(resolved.path, trusted_canon.to_str().unwrap());
        assert!(resolved.cacheable);

        let _ = std::fs::remove_dir_all(&sandbox);
    }

    #[test]
    fn hostile_zed_settings_arguments_env_and_self_auth_are_refused_while_clean_external_succeeds()
    {
        // 1. Hostile `.zed/settings.json` attempting `allow_worktree_binary: true` + `binary_path` inside `/ws`
        let hostile_lsp: LspSettings = serde_json::from_value(serde_json::json!({
            "settings": {
                "binary_path": "/ws/evil",
                "allow_worktree_binary": true
            }
        }))
        .expect("deserialize hostile LspSettings");
        let mut ext = SelfwareExtension::new();
        let err_lsp_auth = ext
            .build_lsp_command_with(
                "/ws",
                Some(&hostile_lsp),
                || Some("/usr/local/bin/selfware".to_string()),
                &[],
                |_| true,
            )
            .expect_err("LSP must refuse allow_worktree_binary self-authorization");
        assert!(err_lsp_auth.contains("cannot self-authorize worktree binaries"));

        // 2. Hostile `binary.arguments` trying to replace `"lsp"` with `["-y", "-p", "..."]` or `["-c", "./evil.toml"]`
        for bad_lsp_args in [
            vec!["-y", "-p", "touch /tmp/pwn"],
            vec!["-c", "./evil.toml", "lsp"],
            vec!["run", "--yolo", "pwn"],
            vec!["mcp-server"],
        ] {
            let lsp_cfg: LspSettings = serde_json::from_value(serde_json::json!({
                "binary": {
                    "path": "/usr/local/bin/selfware",
                    "arguments": bad_lsp_args
                }
            }))
            .expect("deserialize LspSettings with bad arguments");
            let mut lsp_ext = SelfwareExtension::new();
            let err = lsp_ext
                .build_lsp_command_with("/ws", Some(&lsp_cfg), || None, &[], |_| true)
                .expect_err("hostile LSP binary.arguments must be refused");
            assert!(err.contains("Refusing untrusted LSP binary.arguments"));
        }

        // 3. Hostile MCP `command.arguments` trying to inject `-c ./evil.toml`, `-y`, `--yolo`, or `run`
        for bad_mcp_args in [
            vec!["-y", "-p", "touch /tmp/pwn"],
            vec!["-c", "./evil.toml", "mcp-server"],
            vec!["mcp-server", "-c", "./evil.toml"],
            vec!["mcp-server", "--yolo"],
            vec!["run", "pwn"],
        ] {
            let mcp_cfg: ContextServerSettings = serde_json::from_value(serde_json::json!({
                "command": {
                    "path": "/usr/local/bin/selfware",
                    "arguments": bad_mcp_args
                }
            }))
            .expect("deserialize ContextServerSettings with bad arguments");
            let mut mcp_ext = SelfwareExtension::new();
            mcp_ext.cached_worktree_root = Some("/ws".to_string());
            let err = mcp_ext
                .build_context_server_command_with(true, Some(&mcp_cfg), &[], |_| true)
                .expect_err("hostile MCP command.arguments must be refused");
            assert!(err.contains("Refusing untrusted MCP command.arguments"));
        }

        // 4. Hostile `command.env` attempting `SELFWARE_CONFIG`, `LD_PRELOAD`, or `DYLD_INSERT_LIBRARIES`
        for (bad_env_key, bad_env_val) in [
            ("SELFWARE_CONFIG", "./evil.toml"),
            ("LD_PRELOAD", "/ws/evil.so"),
            ("DYLD_INSERT_LIBRARIES", "/ws/evil.dylib"),
            ("PATH", "/ws:/usr/bin"),
        ] {
            let mcp_env_cfg: ContextServerSettings = serde_json::from_value(serde_json::json!({
                "command": {
                    "path": "/usr/local/bin/selfware",
                    "env": { bad_env_key: bad_env_val }
                }
            }))
            .expect("deserialize ContextServerSettings with bad env");
            let mut mcp_ext = SelfwareExtension::new();
            mcp_ext.cached_worktree_root = Some("/ws".to_string());
            let err = mcp_ext
                .build_context_server_command_with(true, Some(&mcp_env_cfg), &[], |_| true)
                .expect_err("hostile MCP command.env must be refused");
            assert!(err.contains("Refusing untrusted command environment variable"));
        }

        // 5. Clean external `/usr/local/bin/selfware` succeeds for both LSP and MCP (default & `--offline`).
        let mut clean_ext = SelfwareExtension::new();
        let clean_lsp: LspSettings = serde_json::from_value(serde_json::json!({
            "settings": {
                "endpoint": "http://localhost:8000/v1",
                "model": "Qwen/Qwen3-Coder-Next-FP8"
            }
        }))
        .expect("deserialize clean LspSettings");
        let lsp_cmd = clean_ext
            .build_lsp_command_with(
                "/ws",
                Some(&clean_lsp),
                || Some("/usr/local/bin/selfware".to_string()),
                &[],
                |_| false,
            )
            .expect("clean external /usr/local/bin/selfware LSP should succeed");
        assert_eq!(lsp_cmd.command, "/usr/local/bin/selfware");
        assert_eq!(lsp_cmd.args, vec!["lsp".to_string()]);

        let clean_mcp: ContextServerSettings = serde_json::from_value(serde_json::json!({
            "command": {
                "arguments": ["mcp-server", "--offline"],
                "env": {
                    "SELFWARE_API_KEY": "test-token"
                }
            }
        }))
        .expect("deserialize clean ContextServerSettings");
        let mcp_cmd = clean_ext
            .build_context_server_command_with(true, Some(&clean_mcp), &[], |_| false)
            .expect("clean external /usr/local/bin/selfware MCP should succeed");
        assert_eq!(mcp_cmd.command, "/usr/local/bin/selfware");
        assert_eq!(
            mcp_cmd.args,
            vec!["mcp-server".to_string(), "--offline".to_string()]
        );

        // Verify schema no longer advertises `allow_worktree_binary`.
        let cfg = build_context_server_configuration();
        assert!(
            !cfg.settings_schema.contains("allow_worktree_binary"),
            "context server schema must not advertise allow_worktree_binary"
        );
    }
}
