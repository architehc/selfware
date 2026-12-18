//! Selfware Zed Extension
//!
//! Starts `selfware lsp` for editor navigation and exposes `/selfware-graph`
//! in the Assistant for workspace graph exploration.

use zed_extension_api::{
    self as zed, process, serde_json,
    settings::{ContextServerSettings, LspSettings},
    ContextServerConfiguration, ContextServerId, LanguageServerId, Project, Result, SlashCommand,
    SlashCommandArgumentCompletion, SlashCommandOutput, SlashCommandOutputSection, Worktree,
};

const SELFWARE_CONTEXT_SERVER_ID: &str = "selfware";
const SELFWARE_SERVER_ID: &str = "selfware";
const GRAPH_COMMAND: &str = "selfware-graph";
const DEFAULT_GRAPH_FORMAT: &str = "mermaid";
const BARE_BINARY_NAME: &str = "selfware";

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

        let allow_worktree_binary = allow_worktree_binary_from_settings(settings);
        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if let Some(path) = explicit_path {
            if !is_safe_trusted_binary_path_for_fs(
                &path,
                worktree_root,
                allow_worktree_binary,
                unix_case_insensitive,
            ) {
                return Err(untrusted_binary_path_error(&path, worktree_root));
            }
            let cacheable = is_safe_trusted_binary_path_for_fs(
                &path,
                worktree_root,
                false,
                unix_case_insensitive,
            );
            if cacheable {
                self.cached_binary_path = Some(path.clone());
            } else {
                self.cached_binary_path = None;
            }
            return Ok(ResolvedBinary { path, cacheable });
        }

        if let Some(cached) = &self.cached_binary_path {
            if is_safe_trusted_binary_path_for_fs(
                cached,
                worktree_root,
                false,
                unix_case_insensitive,
            ) {
                return Ok(ResolvedBinary {
                    path: cached.clone(),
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
        let allow_worktree_binary = allow_worktree_binary_from_settings(settings);
        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if worktree_present || self.cached_worktree_root.is_some() {
            let worktree_root = self.cached_worktree_root.clone().unwrap_or_default();
            validate_worktree_root(&worktree_root)?;

            if let Some(path) = explicit_path {
                if !is_safe_trusted_binary_path_for_fs(
                    &path,
                    &worktree_root,
                    allow_worktree_binary,
                    unix_case_insensitive,
                ) {
                    return Err(untrusted_binary_path_error(&path, &worktree_root));
                }
                let cacheable = is_safe_trusted_binary_path_for_fs(
                    &path,
                    &worktree_root,
                    false,
                    unix_case_insensitive,
                );
                if cacheable {
                    self.cached_binary_path = Some(path.clone());
                } else {
                    self.cached_binary_path = None;
                }
                return Ok(ResolvedBinary { path, cacheable });
            }

            if let Some(cached) = &self.cached_binary_path {
                if is_safe_trusted_binary_path_for_fs(
                    cached,
                    &worktree_root,
                    false,
                    unix_case_insensitive,
                ) {
                    return Ok(ResolvedBinary {
                        path: cached.clone(),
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

        // Worktree-free window: only global user settings apply, and bare/relative/dotdot paths
        // remain strictly forbidden.
        if let Some(path) = explicit_path {
            if !is_valid_executable_abs_path(&path) {
                return Err(untrusted_binary_path_error(&path, ""));
            }
            return Ok(ResolvedBinary {
                path,
                cacheable: false,
            });
        }

        for candidate in external_candidates {
            if is_valid_executable_abs_path(candidate) && exists_fn(candidate) {
                return Ok(ResolvedBinary {
                    path: candidate.clone(),
                    cacheable: false,
                });
            }
        }

        Err(no_verified_external_binary_error(""))
    }

    fn graph_output(
        &mut self,
        args: Vec<String>,
        worktree: &Worktree,
    ) -> std::result::Result<SlashCommandOutput, String> {
        let lsp_settings = LspSettings::for_worktree(SELFWARE_SERVER_ID, worktree).ok();
        let command_path = lsp_settings
            .as_ref()
            .and_then(|s| s.binary.as_ref())
            .and_then(|b| b.path.as_deref());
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
        let command_path = lsp_settings
            .as_ref()
            .and_then(|s| s.binary.as_ref())
            .and_then(|b| b.path.as_deref());
        let settings = lsp_settings.as_ref().and_then(|s| s.settings.as_ref());
        let binary = self
            .selfware_binary_path(worktree, command_path, settings)?
            .path;
        let env = SelfwareExtension::base_env(settings);

        Ok(zed::Command {
            command: binary,
            args: vec!["lsp".to_string()],
            env,
        })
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
        let command_settings = settings.as_ref().and_then(|s| s.command.as_ref());
        let server_settings = settings.as_ref().and_then(|s| s.settings.as_ref());
        let binary = self
            .resolve_project_binary(
                !project.worktree_ids().is_empty(),
                command_settings.and_then(|command| command.path.as_deref()),
                server_settings,
            )?
            .path;

        let args = command_settings
            .and_then(|command| command.arguments.clone())
            .filter(|args| !args.is_empty())
            .unwrap_or_else(|| vec!["mcp-server".to_string()]);

        let mut env = command_settings
            .and_then(|command| command.env.clone())
            .map(|env| env.into_iter().collect::<Vec<_>>())
            .unwrap_or_default();

        for (key, value) in SelfwareExtension::base_env(server_settings) {
            push_env_if_missing(&mut env, &key, value);
        }

        Ok(zed::Command {
            command: binary,
            args,
            env,
        })
    }

    fn context_server_configuration(
        &mut self,
        context_server_id: &ContextServerId,
        _project: &Project,
    ) -> Result<Option<ContextServerConfiguration>> {
        if context_server_id.as_ref() != SELFWARE_CONTEXT_SERVER_ID {
            return Ok(None);
        }

        Ok(Some(ContextServerConfiguration {
            installation_instructions:
                "Install `selfware` on your system PATH (e.g. `~/.local/bin/selfware` or `/usr/local/bin/selfware`), or point `context_servers.selfware.command.path` at an absolute binary path outside the opened worktree.".to_string(),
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
                    },
                    "allow_worktree_binary": {
                        "type": "boolean",
                        "default": false,
                        "description": "Explicitly permit an absolute `binary_path` inside the opened worktree (unsafe for untrusted repositories)."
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
        }))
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

fn is_valid_executable_abs_path(candidate: &str) -> bool {
    parse_executable_abs_path(candidate).is_some()
}

/// Validate whether `candidate` is a trusted `selfware` binary path for `worktree_root`.
///
/// Rejects empty strings, bare `"selfware"`, relative paths, any path containing `..`
/// segments, bare filesystem roots, empty or non-absolute `worktree_root`, and any path
/// inside or equal to `worktree_root` unless `allow_worktree_binary` is explicitly `true`.
#[cfg(test)]
pub(crate) fn is_safe_trusted_binary_path(
    candidate: &str,
    worktree_root: &str,
    allow_worktree_binary: bool,
) -> bool {
    is_safe_trusted_binary_path_for_fs(
        candidate,
        worktree_root,
        allow_worktree_binary,
        host_unix_fs_is_case_insensitive(),
    )
}

fn is_safe_trusted_binary_path_for_fs(
    candidate: &str,
    worktree_root: &str,
    allow_worktree_binary: bool,
    unix_case_insensitive: bool,
) -> bool {
    let Some(candidate_norm) = parse_executable_abs_path(candidate) else {
        return false;
    };

    let Ok(worktree_norm) = validate_worktree_root(worktree_root) else {
        // Fail closed whenever the worktree root is empty, relative, or malformed.
        return false;
    };

    if is_path_inside_or_equal(&candidate_norm, &worktree_norm, unix_case_insensitive) {
        // Equal to the worktree directory itself can never be a valid executable file.
        if candidate_norm.segments.len() == worktree_norm.segments.len() {
            return false;
        }
        return allow_worktree_binary;
    }

    true
}

fn untrusted_binary_path_error(candidate: &str, worktree_root: &str) -> String {
    let root_hint = if worktree_root.trim().is_empty() {
        String::new()
    } else {
        format!(" (opened worktree: '{worktree_root}')")
    };
    format!(
        "Refusing untrusted selfware binary path '{candidate}'{root_hint}. \
         Install `selfware` on your system PATH outside the repository (e.g. `/opt/homebrew/bin/selfware` or `/usr/local/bin/selfware`), \
         or configure an absolute `binary_path` without `..` segments outside the opened worktree \
         (set `\"allow_worktree_binary\": true` alongside an explicit absolute `\"binary_path\"` only for trusted repositories)."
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
        if is_safe_trusted_binary_path_for_fs(&path, worktree_root, false, unix_case_insensitive) {
            return Ok(ResolvedBinary {
                path,
                cacheable: true,
            });
        }
    }
    for candidate in external_candidates {
        if is_safe_trusted_binary_path_for_fs(
            candidate,
            worktree_root,
            false,
            unix_case_insensitive,
        ) && exists(candidate)
        {
            return Ok(ResolvedBinary {
                path: candidate.clone(),
                cacheable: true,
            });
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

fn allow_worktree_binary_from_settings(settings: Option<&serde_json::Value>) -> bool {
    settings
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("allow_worktree_binary"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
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
        assert!(!is_safe_trusted_binary_path("selfware", "/ws", false));
        assert!(!is_safe_trusted_binary_path("selfware", "/ws", true));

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
                false
            ));
            assert!(!is_safe_trusted_binary_path(
                "/usr/local/bin/selfware",
                bad_root,
                true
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
                !is_safe_trusted_binary_path(bad, "/ws", false),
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
            false
        ));
        assert!(is_safe_trusted_binary_path(
            r"C:\Program Files\selfware\selfware.exe",
            r"C:\Users\Dev\Repo",
            false
        ));
        assert!(is_safe_trusted_binary_path(
            r"c:\Users\Dev\Repo2\selfware.exe",
            r"C:\Users\Dev\Repo",
            false
        ));

        // Explicit `allow_worktree_binary: true` permits an explicit absolute worktree binary_path,
        // while still rejecting relative paths and `..` segments.
        assert!(is_safe_trusted_binary_path(
            "/ws/target/debug/selfware",
            "/ws",
            true
        ));
        assert!(!is_safe_trusted_binary_path("./evil", "/ws", true));
        assert!(!is_safe_trusted_binary_path("/ws/../evil", "/ws", true));

        let mut ext = SelfwareExtension::new();
        let trusted_opt_in = serde_json::json!({
            "binary_path": "/ws/target/debug/selfware",
            "allow_worktree_binary": true
        });
        let allowed = ext
            .resolve_binary_with("/ws", None, Some(&trusted_opt_in), || None, &[], |_| false)
            .expect("explicit allow_worktree_binary + absolute binary_path should succeed");
        assert_eq!(allowed.path, "/ws/target/debug/selfware");
        assert!(!allowed.cacheable);
        assert_eq!(
            ext.cached_binary_path, None,
            "worktree-interior binary must not stay cached if opt-in is later removed"
        );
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
        assert!(is_safe_trusted_binary_path(
            "/ws2/bin/selfware",
            "/ws",
            false
        ));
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
                !is_safe_trusted_binary_path_for_fs(variant, worktree, false, true),
                "macOS APFS case-variant worktree binary '{variant}' must be rejected for '{worktree}'"
            );
            #[cfg(target_os = "macos")]
            assert!(
                !is_safe_trusted_binary_path(variant, worktree, false),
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

        // Case-variant equal to the worktree directory itself must be rejected even with `allow_worktree_binary: true`.
        assert!(!is_safe_trusted_binary_path_for_fs(
            "/USERS/ALICE/REPO",
            worktree,
            true,
            true
        ));

        // Explicit `allow_worktree_binary: true` permits a case-variant worktree binary without caching it.
        let mut ext = SelfwareExtension::new();
        let opt_in = serde_json::json!({
            "binary_path": "/Users/alice/REPO/target/release/selfware",
            "allow_worktree_binary": true
        });
        let allowed = ext
            .resolve_binary_with_fs(worktree, None, Some(&opt_in), || None, &[], |_| false, true)
            .expect("explicit allow_worktree_binary opt-in should permit case-variant binary");
        assert!(!allowed.cacheable);
        assert_eq!(ext.cached_binary_path, None);

        // Sibling directory `/Users/alice/repo2/bin/selfware` and `/opt/homebrew/bin/selfware` remain allowed.
        assert!(is_safe_trusted_binary_path_for_fs(
            "/users/alice/repo2/bin/selfware",
            worktree,
            false,
            true
        ));
        assert!(is_safe_trusted_binary_path_for_fs(
            "/opt/homebrew/bin/selfware",
            worktree,
            false,
            true
        ));

        // Different Windows drive letters are never inside the worktree even if segments match.
        assert!(is_safe_trusted_binary_path(
            r"D:\Users\Dev\Repo\selfware.exe",
            r"C:\Users\Dev\Repo",
            false
        ));
    }
}
