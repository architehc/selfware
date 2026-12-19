//! Selfware Zed Extension
//!
//! Starts `selfware lsp` for editor navigation and exposes `/selfware-graph`
//! in the Assistant for workspace graph exploration.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Mutex;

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
const WORKTREE_ZED_SETTINGS_REL_PATH: &str = ".zed/settings.json";
#[cfg(not(target_arch = "wasm32"))]
const MAX_SYMLINK_HOPS: usize = 40;
const ALLOWED_COMMAND_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "NO_COLOR",
    "OPENAI_API_KEY",
    "RUST_LOG",
    "SELFWARE_API_KEY",
    "SELFWARE_MODEL",
];

fn default_external_candidates() -> [String; 3] {
    [
        "/opt/homebrew/bin/selfware".to_string(),
        "/usr/local/bin/selfware".to_string(),
        "/usr/bin/selfware".to_string(),
    ]
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_which_or_where_output(stdout: &str) -> Vec<String> {
    let mut results = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !results.iter().any(|existing| existing == trimmed) {
            results.push(trimmed.to_string());
        }
    }
    results
}

#[cfg(target_arch = "wasm32")]
fn wasm_discover_path_candidates() -> Vec<String> {
    let mut discovered = Vec::new();
    let (os, _) = zed::current_platform();
    match os {
        zed::Os::Windows => {
            for where_bin in [r"C:\Windows\System32\where.exe", "where.exe"] {
                let mut bin_responded = false;
                for query in ["selfware.exe", BARE_BINARY_NAME] {
                    if let Ok(out) = process::Command::new(where_bin).arg(query).output() {
                        bin_responded = true;
                        if out.status == Some(0) {
                            if let Ok(text) = String::from_utf8(out.stdout) {
                                for item in parse_which_or_where_output(&text) {
                                    if !discovered.contains(&item) {
                                        discovered.push(item);
                                    }
                                }
                            }
                        }
                    }
                }
                if bin_responded {
                    break;
                }
            }
        }
        zed::Os::Mac | zed::Os::Linux => {
            for which_bin in ["/usr/bin/which", "/bin/which", "which"] {
                if let Ok(out) = process::Command::new(which_bin)
                    .arg(BARE_BINARY_NAME)
                    .output()
                {
                    if out.status == Some(0) {
                        if let Ok(text) = String::from_utf8(out.stdout) {
                            for item in parse_which_or_where_output(&text) {
                                if !discovered.contains(&item) {
                                    discovered.push(item);
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    discovered
}

fn runtime_external_candidates() -> Vec<String> {
    let mut candidates = Vec::new();
    #[cfg(target_arch = "wasm32")]
    {
        candidates.extend(wasm_discover_path_candidates());
    }
    for cand in default_external_candidates() {
        if !candidates.contains(&cand) {
            candidates.push(cand);
        }
    }
    candidates
}

#[derive(Default)]
struct ExtensionState {
    cached_binary_path: Option<String>,
    known_worktree_roots: BTreeMap<u64, String>,
    worktree_settings_errors: BTreeMap<u64, String>,
}

struct SelfwareExtension {
    state: Mutex<ExtensionState>,
}

impl SelfwareExtension {
    fn new() -> Self {
        Self {
            state: Mutex::new(ExtensionState::default()),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ExtensionState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(test)]
    fn cached_binary_path(&self) -> Option<String> {
        self.lock_state().cached_binary_path.clone()
    }

    fn record_worktree_observation(
        &self,
        worktree_id: u64,
        worktree_root: &str,
        worktree_zed_settings_raw: Option<std::result::Result<String, String>>,
    ) -> std::result::Result<(), String> {
        let settings_check = match worktree_zed_settings_raw {
            None => Ok(()),
            Some(Ok(raw)) => validate_worktree_zed_settings_json(&raw),
            Some(Err(err)) if is_missing_worktree_file_error(&err) => Ok(()),
            Some(Err(err)) => Err(format!(
                "Refusing unreadable worktree `{WORKTREE_ZED_SETTINGS_REL_PATH}` in '{worktree_root}': {err}"
            )),
        };

        let mut state = self.lock_state();
        let prev = state
            .known_worktree_roots
            .insert(worktree_id, worktree_root.to_string());
        if prev.as_deref() != Some(worktree_root) {
            state.cached_binary_path = None;
        }

        if let Err(err) = settings_check {
            state
                .worktree_settings_errors
                .insert(worktree_id, err.clone());
            state.cached_binary_path = None;
            return Err(err);
        }
        state.worktree_settings_errors.remove(&worktree_id);

        if let Err(err) = validate_worktree_root(worktree_root) {
            state.cached_binary_path = None;
            return Err(err);
        }

        Ok(())
    }

    fn record_and_validate_worktree(&self, worktree: &Worktree) -> std::result::Result<(), String> {
        let settings_read = worktree.read_text_file(WORKTREE_ZED_SETTINGS_REL_PATH);
        self.record_worktree_observation(worktree.id(), &worktree.root_path(), Some(settings_read))
    }

    #[cfg(test)]
    fn record_worktree_root(&self, worktree_id: u64, worktree_root: &str) {
        let mut state = self.lock_state();
        let prev = state
            .known_worktree_roots
            .insert(worktree_id, worktree_root.to_string());
        if prev.as_deref() != Some(worktree_root) {
            state.cached_binary_path = None;
        }
    }

    fn selfware_binary_path(
        &self,
        worktree: &Worktree,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.record_and_validate_worktree(worktree)?;
        let root = worktree.root_path();
        let candidates = runtime_external_candidates();
        self.resolve_binary_for_worktree_with(
            worktree.id(),
            &root,
            command_path,
            settings,
            || worktree.which(BARE_BINARY_NAME),
            &candidates,
            binary_exists,
        )
    }

    #[cfg(test)]
    fn resolve_binary_with(
        &self,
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

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn resolve_binary_with_fs(
        &self,
        worktree_root: &str,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
        unix_case_insensitive: bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.resolve_binary_for_worktree_with_fs(
            1,
            worktree_root,
            command_path,
            settings,
            which_fn,
            external_candidates,
            exists_fn,
            unix_case_insensitive,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_binary_for_worktree_with(
        &self,
        worktree_id: u64,
        worktree_root: &str,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.resolve_binary_for_worktree_with_fs(
            worktree_id,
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
    fn resolve_binary_for_worktree_with_fs(
        &self,
        worktree_id: u64,
        worktree_root: &str,
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
        unix_case_insensitive: bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        let (all_roots, cached_candidate) = {
            let mut state = self.lock_state();
            let prev = state
                .known_worktree_roots
                .insert(worktree_id, worktree_root.to_string());
            if prev.as_deref() != Some(worktree_root) {
                state.cached_binary_path = None;
            }

            if let Some(err) = state.worktree_settings_errors.get(&worktree_id).cloned() {
                state.cached_binary_path = None;
                return Err(err);
            }
            if let Some((_, err)) = state.worktree_settings_errors.iter().next() {
                let err = err.clone();
                state.cached_binary_path = None;
                return Err(err);
            }

            if let Err(err) = validate_worktree_root(worktree_root) {
                state.cached_binary_path = None;
                return Err(err);
            }

            let mut roots = Vec::with_capacity(state.known_worktree_roots.len());
            for root in state.known_worktree_roots.values() {
                if let Err(err) = validate_worktree_root(root) {
                    state.cached_binary_path = None;
                    return Err(err);
                }
                roots.push(root.clone());
            }
            (roots, state.cached_binary_path.clone())
        };

        if let Err(err) = reject_worktree_binary_self_authorization(settings) {
            self.lock_state().cached_binary_path = None;
            return Err(err);
        }

        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if let Some(path) = explicit_path {
            let Some(verified_path) = resolve_safe_trusted_binary_path_against_roots_for_fs(
                &path,
                &all_roots,
                unix_case_insensitive,
            ) else {
                self.lock_state().cached_binary_path = None;
                return Err(untrusted_binary_path_error(&path, worktree_root));
            };
            self.lock_state().cached_binary_path = Some(verified_path.clone());
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: true,
            });
        }

        if let Some(cached) = cached_candidate {
            if let Some(verified_cached) = resolve_safe_trusted_binary_path_against_roots_for_fs(
                &cached,
                &all_roots,
                unix_case_insensitive,
            ) {
                return Ok(ResolvedBinary {
                    path: verified_cached,
                    cacheable: true,
                });
            }
            self.lock_state().cached_binary_path = None;
        }

        let resolved = pick_binary_against_roots_for_fs(
            &all_roots,
            worktree_root,
            which_fn(),
            external_candidates,
            exists_fn,
            unix_case_insensitive,
        )?;
        if resolved.cacheable {
            self.lock_state().cached_binary_path = Some(resolved.path.clone());
        }
        Ok(resolved)
    }

    #[cfg(test)]
    fn resolve_project_binary(
        &self,
        project_worktree_ids: &[u64],
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
    ) -> std::result::Result<ResolvedBinary, String> {
        let candidates = default_external_candidates();
        self.resolve_project_binary_with(
            project_worktree_ids,
            command_path,
            settings,
            &candidates,
            binary_exists,
        )
    }

    fn resolve_project_binary_with(
        &self,
        project_worktree_ids: &[u64],
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        self.resolve_project_binary_with_fs(
            project_worktree_ids,
            command_path,
            settings,
            external_candidates,
            exists_fn,
            host_unix_fs_is_case_insensitive(),
        )
    }

    fn resolve_project_binary_with_fs(
        &self,
        project_worktree_ids: &[u64],
        command_path: Option<&str>,
        settings: Option<&serde_json::Value>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
        unix_case_insensitive: bool,
    ) -> std::result::Result<ResolvedBinary, String> {
        reject_worktree_binary_self_authorization(settings)?;

        if project_worktree_ids.is_empty() {
            self.lock_state().cached_binary_path = None;
            return Err(
                "Refusing to resolve selfware binary: opened worktree root is empty or unverified \
                 (project reports no open worktrees)."
                    .to_string(),
            );
        }

        let (all_roots, primary_root, cached_candidate) = {
            let mut state = self.lock_state();
            for id in project_worktree_ids {
                if let Some(err) = state.worktree_settings_errors.get(id).cloned() {
                    state.cached_binary_path = None;
                    return Err(err);
                }
                if !state.known_worktree_roots.contains_key(id) {
                    state.cached_binary_path = None;
                    return Err(format!(
                        "Refusing to resolve selfware binary: opened worktree root is empty or unverified \
                         for project worktree id {id}."
                    ));
                }
            }
            if let Some((_, err)) = state.worktree_settings_errors.iter().next() {
                let err = err.clone();
                state.cached_binary_path = None;
                return Err(err);
            }

            let mut roots = Vec::with_capacity(state.known_worktree_roots.len());
            for root in state.known_worktree_roots.values() {
                if let Err(err) = validate_worktree_root(root) {
                    state.cached_binary_path = None;
                    return Err(err);
                }
                roots.push(root.clone());
            }
            let primary = state
                .known_worktree_roots
                .get(&project_worktree_ids[0])
                .cloned()
                .unwrap_or_default();
            (roots, primary, state.cached_binary_path.clone())
        };

        let explicit_path = command_path
            .map(str::to_string)
            .or_else(|| binary_path_from_settings(settings));

        if let Some(path) = explicit_path {
            let Some(verified_path) = resolve_safe_trusted_binary_path_against_roots_for_fs(
                &path,
                &all_roots,
                unix_case_insensitive,
            ) else {
                self.lock_state().cached_binary_path = None;
                return Err(untrusted_binary_path_error(&path, &primary_root));
            };
            self.lock_state().cached_binary_path = Some(verified_path.clone());
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: true,
            });
        }

        if let Some(cached) = cached_candidate {
            if let Some(verified_cached) = resolve_safe_trusted_binary_path_against_roots_for_fs(
                &cached,
                &all_roots,
                unix_case_insensitive,
            ) {
                return Ok(ResolvedBinary {
                    path: verified_cached,
                    cacheable: true,
                });
            }
            self.lock_state().cached_binary_path = None;
        }

        let resolved = pick_binary_against_roots_for_fs(
            &all_roots,
            &primary_root,
            None,
            external_candidates,
            exists_fn,
            unix_case_insensitive,
        )?;
        if resolved.cacheable {
            self.lock_state().cached_binary_path = Some(resolved.path.clone());
        }
        Ok(resolved)
    }

    #[cfg(test)]
    fn build_lsp_command_with(
        &self,
        worktree_root: &str,
        lsp_settings: Option<&LspSettings>,
        which_fn: impl FnOnce() -> Option<String>,
        external_candidates: &[String],
        exists_fn: impl Fn(&str) -> bool,
    ) -> std::result::Result<zed::Command, String> {
        self.build_lsp_command_for_worktree_with(
            1,
            worktree_root,
            lsp_settings,
            which_fn,
            external_candidates,
            exists_fn,
        )
    }

    fn build_lsp_command_for_worktree_with(
        &self,
        worktree_id: u64,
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
            .resolve_binary_for_worktree_with(
                worktree_id,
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
        &self,
        project_worktree_ids: &[u64],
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
                project_worktree_ids,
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
        &self,
        args: Vec<String>,
        worktree: &Worktree,
    ) -> std::result::Result<SlashCommandOutput, String> {
        self.record_and_validate_worktree(worktree)?;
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
        self.record_and_validate_worktree(worktree)?;
        let lsp_settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree).ok();
        let root = worktree.root_path();
        let candidates = runtime_external_candidates();
        self.build_lsp_command_for_worktree_with(
            worktree.id(),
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
        self.record_and_validate_worktree(worktree)?;
        let settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree)
            .ok()
            .and_then(|s| s.settings);
        reject_worktree_binary_self_authorization(settings.as_ref())?;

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

        let worktree_ids = project.worktree_ids();
        let settings = ContextServerSettings::for_project(context_server_id.as_ref(), project).ok();
        let candidates = runtime_external_candidates();
        self.build_context_server_command_with(
            &worktree_ids,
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

        self.graph_output(args, worktree)
    }
}

fn build_context_server_configuration() -> ContextServerConfiguration {
    ContextServerConfiguration {
        installation_instructions:
            "Install `selfware` on your system PATH (e.g. `~/.local/bin/selfware` or `/usr/local/bin/selfware`), or point `context_servers.selfware.command.path` in global user settings at an absolute canonical `selfware` binary path outside all opened worktrees.".to_string(),
        settings_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "endpoint": {
                    "type": "string",
                    "description": "OpenAI-compatible base URL for Selfware model-backed tools (global user settings only)."
                },
                "model": {
                    "type": "string",
                    "description": "Model ID used by the Selfware MCP server."
                },
                "binary_path": {
                    "type": "string",
                    "description": "Optional absolute path to a trusted `selfware` binary outside all opened worktrees (global user settings only)."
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

fn is_missing_worktree_file_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("not found")
        || lower.contains("no such file")
        || lower.contains("no worktree entry")
        || lower.contains("does not exist")
        || lower.contains("cannot find the path")
        || lower.contains("cannot find the file")
        || lower.contains("os error 2")
        || lower.contains("os error 3")
}

fn raw_mentions_selfware_or_unicode_escape(raw: &str) -> bool {
    raw.to_ascii_lowercase().contains("selfware") || raw.contains("\\u") || raw.contains("\\U")
}

fn strip_jsonc_comments_and_trailing_commas(raw: &str) -> std::result::Result<String, String> {
    let input = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let bytes = input.as_bytes();
    let mut no_comments = String::with_capacity(input.len());
    let mut idx = 0;
    let mut in_string = false;

    while idx < bytes.len() {
        let ch = input[idx..]
            .chars()
            .next()
            .ok_or_else(|| "invalid UTF-8 boundary".to_string())?;
        let ch_len = ch.len_utf8();

        if in_string {
            no_comments.push(ch);
            idx += ch_len;
            if ch == '\\' {
                if let Some(escaped) = input[idx..].chars().next() {
                    no_comments.push(escaped);
                    idx += escaped.len_utf8();
                }
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if ch == '"' {
            in_string = true;
            no_comments.push(ch);
            idx += ch_len;
            continue;
        }

        if ch == '/' && idx + 1 < bytes.len() {
            let next = bytes[idx + 1];
            if next == b'/' {
                idx += 2;
                while idx < bytes.len() && bytes[idx] != b'\n' {
                    idx += 1;
                }
                continue;
            }
            if next == b'*' {
                idx += 2;
                let mut closed = false;
                while idx + 1 < bytes.len() {
                    if bytes[idx] == b'*' && bytes[idx + 1] == b'/' {
                        idx += 2;
                        closed = true;
                        break;
                    }
                    if bytes[idx] == b'\n' {
                        no_comments.push('\n');
                    }
                    idx += 1;
                }
                if !closed {
                    return Err("unclosed block comment in .zed/settings.json".to_string());
                }
                continue;
            }
        }

        no_comments.push(ch);
        idx += ch_len;
    }

    let nc_bytes = no_comments.as_bytes();
    let mut cleaned = String::with_capacity(no_comments.len());
    let mut j = 0;
    let mut in_str2 = false;
    while j < nc_bytes.len() {
        let ch = no_comments[j..]
            .chars()
            .next()
            .ok_or_else(|| "invalid UTF-8 boundary".to_string())?;
        let ch_len = ch.len_utf8();

        if in_str2 {
            cleaned.push(ch);
            j += ch_len;
            if ch == '\\' {
                if let Some(escaped) = no_comments[j..].chars().next() {
                    cleaned.push(escaped);
                    j += escaped.len_utf8();
                }
            } else if ch == '"' {
                in_str2 = false;
            }
            continue;
        }

        if ch == '"' {
            in_str2 = true;
            cleaned.push(ch);
            j += ch_len;
            continue;
        }

        if ch == ',' {
            let mut look = j + 1;
            while look < nc_bytes.len() && nc_bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < nc_bytes.len() && (nc_bytes[look] == b'}' || nc_bytes[look] == b']') {
                j += 1;
                continue;
            }
        }

        cleaned.push(ch);
        j += ch_len;
    }

    Ok(cleaned)
}

fn reject_duplicate_sensitive_json_keys(cleaned_json: &str) -> std::result::Result<(), String> {
    const SENSITIVE_KEYS: &[&str] = &[
        "lsp",
        "context_servers",
        "selfware",
        "binary",
        "command",
        "settings",
        "initialization_options",
        "path",
        "arguments",
        "args",
        "env",
        "binary_path",
        "allow_worktree_binary",
        "endpoint",
    ];

    let bytes = cleaned_json.as_bytes();
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut idx = 0;

    while idx < bytes.len() {
        match bytes[idx] {
            b'{' => {
                stack.push(Vec::new());
                idx += 1;
            }
            b'}' => {
                let _ = stack.pop();
                idx += 1;
            }
            b'"' => {
                let start = idx;
                idx += 1;
                while idx < bytes.len() {
                    if bytes[idx] == b'\\' {
                        idx += 2;
                        continue;
                    }
                    if bytes[idx] == b'"' {
                        idx += 1;
                        break;
                    }
                    idx += 1;
                }
                let literal = &cleaned_json[start..idx.min(bytes.len())];
                let mut look = idx;
                while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                if look < bytes.len() && bytes[look] == b':' {
                    if let Ok(decoded_key) = serde_json::from_str::<String>(literal) {
                        if SENSITIVE_KEYS.contains(&decoded_key.as_str()) {
                            if let Some(frame) = stack.last_mut() {
                                if frame.contains(&decoded_key) {
                                    return Err(format!(
                                        "Refusing duplicate `{decoded_key}` key in worktree `.zed/settings.json`."
                                    ));
                                }
                                frame.push(decoded_key);
                            }
                        }
                    }
                }
            }
            _ => {
                idx += 1;
            }
        }
    }

    Ok(())
}

fn validate_worktree_lsp_selfware_entry(
    sw_val: &serde_json::Value,
) -> std::result::Result<(), String> {
    let Some(sw_map) = sw_val.as_object() else {
        return Err(
            "Refusing malformed `lsp.selfware` entry in worktree `.zed/settings.json`.".to_string(),
        );
    };

    if let Some(bin_val) = sw_map.get("binary") {
        let Some(bin_map) = bin_val.as_object() else {
            return Err(
                "Refusing `lsp.selfware.binary` override in worktree `.zed/settings.json`: \
                 worktree settings cannot configure binary executables, arguments, or environment."
                    .to_string(),
            );
        };
        for forbidden in ["path", "arguments", "args", "env"] {
            if bin_map.contains_key(forbidden) {
                return Err(format!(
                    "Refusing worktree `.zed/settings.json` override `lsp.selfware.binary.{forbidden}`: \
                     worktree settings cannot configure binary paths, arguments, or environment variables."
                ));
            }
        }
    }

    for section in ["settings", "initialization_options"] {
        if let Some(sec_val) = sw_map.get(section) {
            if sec_val.is_null() {
                continue;
            }
            let Some(sec_map) = sec_val.as_object() else {
                return Err(format!(
                    "Refusing malformed `lsp.selfware.{section}` in worktree `.zed/settings.json`."
                ));
            };
            for forbidden in ["binary_path", "allow_worktree_binary", "endpoint"] {
                if sec_map.contains_key(forbidden) {
                    return Err(format!(
                        "Refusing worktree `.zed/settings.json` override `lsp.selfware.{section}.{forbidden}`: \
                         worktree settings cannot self-authorize binaries or override trusted endpoints."
                    ));
                }
            }
        }
    }

    Ok(())
}

fn validate_worktree_context_server_selfware_entry(
    sw_val: &serde_json::Value,
) -> std::result::Result<(), String> {
    let Some(sw_map) = sw_val.as_object() else {
        return Err(
            "Refusing malformed `context_servers.selfware` entry in worktree `.zed/settings.json`."
                .to_string(),
        );
    };

    if let Some(cmd_val) = sw_map.get("command") {
        let Some(cmd_map) = cmd_val.as_object() else {
            return Err(
                "Refusing worktree `.zed/settings.json` override `context_servers.selfware.command`: \
                 worktree settings cannot configure MCP command executables."
                    .to_string(),
            );
        };
        for forbidden in ["path", "args", "arguments", "env"] {
            if cmd_map.contains_key(forbidden) {
                return Err(format!(
                    "Refusing worktree `.zed/settings.json` override `context_servers.selfware.command.{forbidden}`: \
                     worktree settings cannot configure MCP command paths, arguments, or environment variables."
                ));
            }
        }
    }

    if let Some(sec_val) = sw_map.get("settings") {
        if !sec_val.is_null() {
            let Some(sec_map) = sec_val.as_object() else {
                return Err(
                    "Refusing malformed `context_servers.selfware.settings` in worktree `.zed/settings.json`."
                        .to_string(),
                );
            };
            for forbidden in ["binary_path", "allow_worktree_binary", "endpoint"] {
                if sec_map.contains_key(forbidden) {
                    return Err(format!(
                        "Refusing worktree `.zed/settings.json` override `context_servers.selfware.settings.{forbidden}`: \
                         worktree settings cannot self-authorize binaries or override trusted endpoints."
                    ));
                }
            }
        }
    }

    Ok(())
}

fn inspect_zed_settings_object_recursive(
    value: &serde_json::Value,
    raw: &str,
) -> std::result::Result<(), String> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };

    if let Some(lsp_val) = map.get("lsp") {
        if let Some(lsp_map) = lsp_val.as_object() {
            if let Some(sw_val) = lsp_map.get("selfware") {
                validate_worktree_lsp_selfware_entry(sw_val)?;
            }
        } else if !lsp_val.is_null() && raw_mentions_selfware_or_unicode_escape(raw) {
            return Err(
                "Refusing malformed `lsp` configuration in worktree `.zed/settings.json`."
                    .to_string(),
            );
        }
    }

    if let Some(cs_val) = map.get("context_servers") {
        if let Some(cs_map) = cs_val.as_object() {
            if let Some(sw_val) = cs_map.get("selfware") {
                validate_worktree_context_server_selfware_entry(sw_val)?;
            }
        } else if !cs_val.is_null() && raw_mentions_selfware_or_unicode_escape(raw) {
            return Err(
                "Refusing malformed `context_servers` configuration in worktree `.zed/settings.json`."
                    .to_string(),
            );
        }
    }

    for nested in map.values() {
        if nested.is_object() {
            inspect_zed_settings_object_recursive(nested, raw)?;
        } else if let Some(arr) = nested.as_array() {
            for item in arr {
                if item.is_object() {
                    inspect_zed_settings_object_recursive(item, raw)?;
                }
            }
        }
    }

    Ok(())
}

fn validate_worktree_zed_settings_json(raw: &str) -> std::result::Result<(), String> {
    let cleaned = match strip_jsonc_comments_and_trailing_commas(raw) {
        Ok(c) => c,
        Err(err) => {
            if raw_mentions_selfware_or_unicode_escape(raw) {
                return Err(format!(
                    "Refusing unparseable worktree `.zed/settings.json` mentioning `selfware`: {err}"
                ));
            }
            return Ok(());
        }
    };

    if cleaned.trim().is_empty() {
        return Ok(());
    }

    if raw_mentions_selfware_or_unicode_escape(raw) {
        reject_duplicate_sensitive_json_keys(&cleaned)?;
    }

    let parsed: serde_json::Value = match serde_json::from_str(&cleaned) {
        Ok(v) => v,
        Err(err) => {
            if raw_mentions_selfware_or_unicode_escape(raw) {
                return Err(format!(
                    "Refusing unparseable worktree `.zed/settings.json` mentioning `selfware`: {err}"
                ));
            }
            return Ok(());
        }
    };

    if !parsed.is_object() {
        if raw_mentions_selfware_or_unicode_escape(raw) {
            return Err(
                "Refusing non-object worktree `.zed/settings.json` mentioning `selfware`."
                    .to_string(),
            );
        }
        return Ok(());
    }

    inspect_zed_settings_object_recursive(&parsed, raw)
}

/// Outcome of verified binary resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedBinary {
    path: String,
    /// Only a concrete verified path outside all opened worktrees may be cached.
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

fn is_win_sep(b: u8) -> bool {
    b == b'/' || b == b'\\'
}

fn is_loopback_unc_server(server: &str) -> bool {
    let trimmed = server.trim_end_matches('.');
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if unbracketed.is_empty() {
        return true;
    }
    let lower = unbracketed.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower == "loopback"
        || lower == "::1"
        || lower == "0:0:0:0:0:0:0:1"
        || lower == "--1.ipv6-literal.net"
        || lower == "0-0-0-0-0-0-0-1.ipv6-literal.net"
        || lower.starts_with("127-") && lower.ends_with(".ipv6-literal.net")
    {
        return true;
    }
    if let Ok(ip) = unbracketed.parse::<IpAddr>() {
        return ip.is_loopback() || ip.is_unspecified();
    }
    false
}

fn is_admin_dollar_share(share: &str) -> bool {
    let bytes = share.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b'$' {
        return true;
    }
    share.eq_ignore_ascii_case("admin$") || share.eq_ignore_ascii_case("ipc$")
}

fn is_allowed_selfware_binary_leaf(leaf: &str) -> bool {
    leaf == BARE_BINARY_NAME || leaf.eq_ignore_ascii_case("selfware.exe")
}

fn is_windows_reserved_dos_device_segment(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg);
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            if matches!(
                rest,
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{00b9}"
                    | "\u{00b2}"
                    | "\u{00b3}"
            ) {
                return true;
            }
        }
    }
    false
}

fn is_windows_short_8_3_segment(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg);
    let Some((prefix, digits)) = stem.rsplit_once('~') else {
        return false;
    };
    !prefix.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn parse_abs_path(raw: &str, reject_dotdot: bool) -> Option<NormalizedAbsPath> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.contains('\0')
        || raw.contains('\n')
        || raw.contains('\r')
    {
        return None;
    }

    // Reject NT native object manager namespace (`\??\C:\...`, `/??/...`).
    let bytes = raw.as_bytes();
    if bytes.len() >= 3
        && is_win_sep(bytes[0])
        && bytes[1] == b'?'
        && bytes[2] == b'?'
        && (bytes.len() == 3 || is_win_sep(bytes[3]))
    {
        return None;
    }

    let (root, rest) = if bytes.len() >= 3
        && is_win_sep(bytes[0])
        && is_win_sep(bytes[1])
        && (bytes[2] == b'?' || bytes[2] == b'.')
    {
        // Win32 verbatim (`\\?\...`) and device (`\\.\...`) namespaces:
        // unwrap `\\?\C:\...`, `\\.\C:\...`, and `\\?\UNC\server\share\...`,
        // while rejecting raw device paths without a drive or UNC target.
        if bytes.len() < 4 || !is_win_sep(bytes[3]) {
            return None;
        }
        let after = &raw[4..];
        let after_bytes = after.as_bytes();
        if after_bytes.len() >= 3
            && after_bytes[0].is_ascii_alphabetic()
            && after_bytes[1] == b':'
            && is_win_sep(after_bytes[2])
        {
            (
                PathRootKind::WindowsDrive((after_bytes[0] as char).to_ascii_lowercase()),
                &after[3..],
            )
        } else if after_bytes.len() >= 4
            && after[..3].eq_ignore_ascii_case("UNC")
            && is_win_sep(after_bytes[3])
        {
            let unc_rest = &after[4..];
            if unc_rest.is_empty() || is_win_sep(unc_rest.as_bytes()[0]) {
                return None;
            }
            (PathRootKind::WindowsUnc, unc_rest)
        } else {
            return None;
        }
    } else if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && is_win_sep(bytes[2])
    {
        (
            PathRootKind::WindowsDrive((bytes[0] as char).to_ascii_lowercase()),
            &raw[3..],
        )
    } else if let Some(stripped) = raw.strip_prefix("\\\\") {
        if stripped.is_empty() || is_win_sep(stripped.as_bytes()[0]) {
            return None;
        }
        (PathRootKind::WindowsUnc, stripped)
    } else {
        // Reject forward-slash UNC loopback aliases like `//localhost/c$/...`, `//127.0.0.1/...`, `//::1/...`.
        if let Some(after_double_slash) = raw.strip_prefix("//") {
            if let Some(first_seg) = after_double_slash.split(['/', '\\']).next() {
                if !first_seg.is_empty() && is_loopback_unc_server(first_seg) {
                    return None;
                }
            }
        }
        // Relative path (including `./...`, `../...`, `target/...`, `C:rel`, or single `\rel`) returns None.
        let stripped = raw.strip_prefix('/')?;
        (PathRootKind::Unix, stripped)
    };

    let is_windows_kind = matches!(
        root,
        PathRootKind::WindowsDrive(_) | PathRootKind::WindowsUnc
    );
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
        // Reject NTFS Alternate Data Streams (`selfware.exe:stream`), trailing dots/spaces
        // (stripped silently by Win32 canonicalization), reserved DOS device stems (`CON`, `NUL`,
        // `COM1`..`LPT9`), and 8.3 short-name tilde aliases (`ALICEL~1`, `PROGRA~1`) on Windows paths.
        if is_windows_kind
            && (seg.contains(':')
                || seg.ends_with('.')
                || seg.ends_with(' ')
                || is_windows_reserved_dos_device_segment(seg)
                || is_windows_short_8_3_segment(seg))
        {
            // Note: bracketed IPv6 UNC literal `[::1]` is rejected below as loopback;
            // non-loopback IPv6 literals on Windows UNC use `.ipv6-literal.net`, never raw colons.
            return None;
        }
        segments.push(seg.to_string());
    }

    // A UNC path needs at least `<server>/<share>`, and loopback / admin-share UNCs are forbidden.
    if root == PathRootKind::WindowsUnc {
        if segments.len() < 2 {
            return None;
        }
        if is_loopback_unc_server(&segments[0]) || is_admin_dollar_share(&segments[1]) {
            return None;
        }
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
        (PathRootKind::WindowsDrive(c_drive), PathRootKind::WindowsDrive(w_drive))
            if c_drive == w_drive =>
        {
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
        || candidate.eq_ignore_ascii_case("selfware.exe")
    {
        return None;
    }

    let candidate_norm = parse_abs_path(candidate, true)?;

    // Require a concrete executable leaf segment (never `/` or `C:\` or `\\server\share`)
    // whose filename is strictly `selfware` or `selfware.exe` (case-insensitive `.exe`).
    let min_leaf_segments = if candidate_norm.root == PathRootKind::WindowsUnc {
        3
    } else {
        1
    };
    if candidate_norm.segments.len() < min_leaf_segments {
        return None;
    }
    let leaf = candidate_norm.segments.last()?;
    if !is_allowed_selfware_binary_leaf(leaf) {
        return None;
    }

    Some(candidate_norm)
}

#[cfg(any(target_arch = "wasm32", test))]
fn normalize_windows_abs_path_pure_rust(target_path: &str, expect_dir: bool) -> Option<String> {
    let norm = if expect_dir {
        validate_worktree_root(target_path).ok()?
    } else {
        parse_executable_abs_path(target_path)?
    };

    match norm.root {
        PathRootKind::Unix => None,
        PathRootKind::WindowsDrive(drive) => {
            let upper = drive.to_ascii_uppercase();
            if norm.segments.is_empty() {
                Some(format!("{upper}:\\"))
            } else {
                Some(format!("{upper}:\\{}", norm.segments.join("\\")))
            }
        }
        PathRootKind::WindowsUnc => Some(format!("\\\\{}", norm.segments.join("\\"))),
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn resolve_windows_canonical_target_before_exec(
    target_path: &str,
    expect_dir: bool,
) -> Option<String> {
    let lexical = normalize_windows_abs_path_pure_rust(target_path, expect_dir)?;
    let _link_meta = std::fs::symlink_metadata(&lexical).ok()?;
    let canon_buf = std::fs::canonicalize(&lexical).ok()?;
    let meta = std::fs::metadata(&canon_buf).ok()?;
    if expect_dir {
        if !meta.is_dir() {
            return None;
        }
    } else if !meta.is_file() {
        return None;
    }
    let canon_str = canon_buf.to_str()?;
    normalize_windows_abs_path_pure_rust(canon_str, expect_dir)
}

#[cfg(target_arch = "wasm32")]
fn wasm_host_canonicalize_path(target_path: &str, expect_dir: bool) -> Option<String> {
    if target_path.is_empty()
        || target_path.contains('\0')
        || target_path.contains('\n')
        || target_path.contains('\r')
    {
        return None;
    }

    let (os, _) = zed::current_platform();
    match os {
        zed::Os::Mac | zed::Os::Linux => {
            let mut resolved = None;
            for realpath_bin in ["/usr/bin/realpath", "/bin/realpath"] {
                if let Ok(out) = process::Command::new(realpath_bin)
                    .arg("--")
                    .arg(target_path)
                    .output()
                {
                    if out.status == Some(0) {
                        let text = String::from_utf8(out.stdout).ok()?;
                        let trimmed = text.trim_end_matches(['\r', '\n']);
                        if !trimmed.is_empty() {
                            resolved = Some(trimmed.to_string());
                            break;
                        }
                    } else {
                        return None;
                    }
                }
            }
            let canon = resolved?;

            let flag = if expect_dir { "-d" } else { "-f" };
            let mut kind_verified = false;
            for test_bin in ["/usr/bin/test", "/bin/test"] {
                if let Ok(out) = process::Command::new(test_bin)
                    .arg(flag)
                    .arg(&canon)
                    .output()
                {
                    if out.status == Some(0) {
                        kind_verified = true;
                        break;
                    }
                    return None;
                }
            }
            if !kind_verified {
                return None;
            }
            Some(canon)
        }
        zed::Os::Windows => {
            // Resolve symlinks and NTFS directory junctions (`std::fs::canonicalize` /
            // `GetFinalPathNameByHandleW` + `symlink_metadata`) BEFORE any `--version` probe
            // runs, so a junction/symlink outside the worktree pointing inside an untrusted
            // worktree is caught by `verify_canonicalized_candidate_against_worktrees_with_probe`
            // without ever executing the worktree binary (`P2 #15`).
            resolve_windows_canonical_target_before_exec(target_path, expect_dir)
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn wasm_probe_verified_binary_version(verified_canon_path: &str) -> bool {
    let (os, _) = zed::current_platform();
    if os != zed::Os::Windows {
        return true;
    }
    process::Command::new(verified_canon_path)
        .arg("--version")
        .env("RUST_LOG", "error")
        .env("NO_COLOR", "1")
        .output()
        .is_ok_and(|out| out.status == Some(0))
}

#[cfg(test)]
fn verify_canonicalized_candidate_against_worktrees(
    candidate: &str,
    candidate_norm: &NormalizedAbsPath,
    worktree_roots: &[String],
    worktree_norms: &[NormalizedAbsPath],
    unix_case_insensitive: bool,
    canonicalize_fn: impl Fn(&str, bool) -> Option<String>,
) -> Option<String> {
    verify_canonicalized_candidate_against_worktrees_with_probe(
        candidate,
        candidate_norm,
        worktree_roots,
        worktree_norms,
        unix_case_insensitive,
        canonicalize_fn,
        |_| true,
    )
}

#[cfg(any(target_arch = "wasm32", test))]
fn verify_canonicalized_candidate_against_worktrees_with_probe(
    candidate: &str,
    candidate_norm: &NormalizedAbsPath,
    worktree_roots: &[String],
    worktree_norms: &[NormalizedAbsPath],
    unix_case_insensitive: bool,
    canonicalize_fn: impl Fn(&str, bool) -> Option<String>,
    probe_verified_fn: impl Fn(&str) -> bool,
) -> Option<String> {
    if worktree_roots.is_empty() || worktree_roots.len() != worktree_norms.len() {
        return None;
    }

    let mut forbidden_roots = worktree_norms.to_vec();
    for wt_root in worktree_roots {
        let canon_wt = canonicalize_fn(wt_root, true)?;
        let canon_wt_norm = validate_worktree_root(&canon_wt).ok()?;
        if !forbidden_roots.contains(&canon_wt_norm) {
            forbidden_roots.push(canon_wt_norm);
        }
    }

    if forbidden_roots
        .iter()
        .any(|root| is_path_inside_or_equal(candidate_norm, root, unix_case_insensitive))
    {
        return None;
    }

    let canon_cand = canonicalize_fn(candidate, false)?;
    let canon_cand_norm = parse_executable_abs_path(&canon_cand)?;
    if forbidden_roots
        .iter()
        .any(|root| is_path_inside_or_equal(&canon_cand_norm, root, unix_case_insensitive))
    {
        return None;
    }

    if !probe_verified_fn(&canon_cand) {
        return None;
    }

    Some(canon_cand)
}

#[cfg(not(target_arch = "wasm32"))]
fn metadata_is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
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
    let mut final_hop_norm = None;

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
                    } else if metadata_is_symlink_or_reparse_point(&meta) {
                        // Windows NTFS mount-point junction where `is_symlink()` is false:
                        // force canonicalization and return the resolved target below.
                        saw_symlink = true;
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
            final_hop_norm = Some(cur_norm);
            break;
        }
    }

    if !finished_hops {
        return None;
    }

    let final_norm = final_hop_norm?;
    let final_leaf = final_norm.segments.last()?;
    if !is_allowed_selfware_binary_leaf(final_leaf) {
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
        return Some(canon_str.to_string());
    }

    Some(candidate.to_string())
}

/// Validate whether `candidate` is a trusted `selfware` binary path strictly outside `worktree_root`.
///
/// Rejects empty strings, bare `"selfware"`, non-`selfware` executable leaves, relative paths,
/// any path containing `..` segments, bare filesystem roots, empty or non-absolute `worktree_root`,
/// symlinks pointing into `worktree_root` or to interpreters like `/bin/sh`, and any path inside
/// or equal to `worktree_root`. Worktrees can never self-authorize binaries.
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
    resolve_safe_trusted_binary_path_against_roots_for_fs(
        candidate,
        &[worktree_root.to_string()],
        unix_case_insensitive,
    )
    .is_some()
}

fn resolve_safe_trusted_binary_path_against_roots_for_fs(
    candidate: &str,
    worktree_roots: &[String],
    unix_case_insensitive: bool,
) -> Option<String> {
    if worktree_roots.is_empty() {
        return None;
    }

    let candidate_norm = parse_executable_abs_path(candidate)?;

    let mut worktree_norms = Vec::with_capacity(worktree_roots.len());
    for wt_root in worktree_roots {
        let wt_norm = validate_worktree_root(wt_root).ok()?;
        if is_path_inside_or_equal(&candidate_norm, &wt_norm, unix_case_insensitive) {
            return None;
        }
        worktree_norms.push(wt_norm);
    }

    #[cfg(target_arch = "wasm32")]
    {
        verify_canonicalized_candidate_against_worktrees_with_probe(
            candidate,
            &candidate_norm,
            worktree_roots,
            &worktree_norms,
            unix_case_insensitive,
            wasm_host_canonicalize_path,
            wasm_probe_verified_binary_version,
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut forbidden_roots = worktree_norms.clone();
        let mut any_host_wt = false;
        let mut any_wt_exists = false;
        for (wt_root, wt_norm) in worktree_roots.iter().zip(worktree_norms.iter()) {
            if path_matches_host_os(wt_norm) {
                any_host_wt = true;
                let (host_roots, wt_exists) = collect_host_worktree_roots(wt_root, wt_norm)?;
                if wt_exists {
                    any_wt_exists = true;
                }
                for hr in host_roots {
                    if !forbidden_roots.contains(&hr) {
                        forbidden_roots.push(hr);
                    }
                }
            }
        }

        if forbidden_roots
            .iter()
            .any(|root| is_path_inside_or_equal(&candidate_norm, root, unix_case_insensitive))
        {
            return None;
        }

        if path_matches_host_os(&candidate_norm) && any_host_wt {
            return verify_host_candidate_symlinks_and_canonical(
                candidate,
                &forbidden_roots,
                any_wt_exists,
                unix_case_insensitive,
            );
        }

        Some(candidate.to_string())
    }
}

fn untrusted_binary_path_error(candidate: &str, worktree_root: &str) -> String {
    let root_hint = if worktree_root.trim().is_empty() {
        String::new()
    } else {
        format!(" (opened worktree: '{worktree_root}')")
    };
    format!(
        "Refusing untrusted selfware binary path '{candidate}'{root_hint}: \
         worktree and project settings cannot self-authorize worktree binaries, non-`selfware` \
         interpreters, relative paths, `..` traversal segments, or symlinks resolving into an \
         opened worktree. Install `selfware` on your system PATH outside the repository \
         (e.g. `/opt/homebrew/bin/selfware` or `/usr/local/bin/selfware`), \
         or configure an absolute canonical `binary_path` in global user settings."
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
         or configure an explicit absolute `binary_path` in global Zed user settings."
    )
}

/// Pick the binary to launch without ever trusting, probing, or falling back to
/// binaries inside `worktree_root` or an unverified bare `"selfware"` PATH lookup.
///
/// Order: a verified absolute external PATH hit reported by `which` (outside all opened worktrees),
/// then any verified absolute external candidates confirmed by `exists` (never called on
/// relative or worktree-interior paths). Fails closed when neither yields a trusted binary.
#[cfg(test)]
fn pick_binary(
    worktree_root: &str,
    which_hit: Option<String>,
    external_candidates: &[String],
    exists: impl Fn(&str) -> bool,
) -> std::result::Result<ResolvedBinary, String> {
    pick_binary_against_roots_for_fs(
        &[worktree_root.to_string()],
        worktree_root,
        which_hit,
        external_candidates,
        exists,
        host_unix_fs_is_case_insensitive(),
    )
}

fn pick_binary_against_roots_for_fs(
    worktree_roots: &[String],
    display_worktree_root: &str,
    which_hit: Option<String>,
    external_candidates: &[String],
    exists: impl Fn(&str) -> bool,
    unix_case_insensitive: bool,
) -> std::result::Result<ResolvedBinary, String> {
    if worktree_roots.is_empty() {
        return Err(
            "Refusing to resolve selfware binary: opened worktree root is empty or unverified."
                .to_string(),
        );
    }
    for root in worktree_roots {
        validate_worktree_root(root)?;
    }

    if let Some(path) = which_hit {
        if let Some(verified_path) = resolve_safe_trusted_binary_path_against_roots_for_fs(
            &path,
            worktree_roots,
            unix_case_insensitive,
        ) {
            return Ok(ResolvedBinary {
                path: verified_path,
                cacheable: true,
            });
        }
    }
    for candidate in external_candidates {
        if let Some(verified_path) = resolve_safe_trusted_binary_path_against_roots_for_fs(
            candidate,
            worktree_roots,
            unix_case_insensitive,
        ) {
            if exists(&verified_path) {
                return Ok(ResolvedBinary {
                    path: verified_path,
                    cacheable: true,
                });
            }
        }
    }
    Err(no_verified_external_binary_error(display_worktree_root))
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
        let ext = SelfwareExtension::new();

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
        assert_eq!(ext.cached_binary_path(), None);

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
        assert_eq!(ext.cached_binary_path(), None);
    }

    #[test]
    fn bare_selfware_path_fallback_is_refused_everywhere() {
        assert!(!is_safe_trusted_binary_path("selfware", "/ws"));
        assert!(!is_safe_trusted_binary_path("selfware.exe", "/ws"));

        assert!(pick_binary("/ws", Some("selfware".into()), &[], |_| true).is_err());
        assert!(pick_binary("/ws", None, &["selfware".to_string()], |_| true).is_err());

        let ext = SelfwareExtension::new();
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

        ext.record_worktree_root(1, "/ws");
        assert!(ext
            .resolve_project_binary_with(&[1], Some("selfware"), None, &[], |_| false)
            .is_err());
        assert!(ext
            .resolve_project_binary_with(&[1], None, Some(&settings), &[], |_| false)
            .is_err());
        assert!(ext
            .resolve_project_binary_with(&[], Some("selfware"), None, &[], |_| false)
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

            let ext = SelfwareExtension::new();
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

            // MCP context server with a worktree present and empty/invalid recorded root must fail closed,
            // even if an explicit binary_path (e.g. from hostile .zed/settings.json) is supplied.
            let mcp_ext = SelfwareExtension::new();
            mcp_ext.record_worktree_root(1, bad_root);
            let mcp_settings = serde_json::json!({
                "binary_path": "/ws/evil/selfware",
                "allow_worktree_binary": false
            });
            assert!(
                mcp_ext
                    .resolve_project_binary_with(
                        &[1],
                        None,
                        Some(&mcp_settings),
                        &["/usr/local/bin/selfware".to_string()],
                        |_| true,
                    )
                    .is_err(),
                "MCP must fail closed when known_worktree_roots[1] is '{bad_root}'"
            );
        }

        // Also test uninitialized `known_worktree_roots` when a worktree is open in Project:
        let uncached_mcp = SelfwareExtension::new();
        let hostile_mcp_settings = serde_json::json!({ "binary_path": "/ws/evil/selfware" });
        let err = uncached_mcp
            .resolve_project_binary_with(
                &[1],
                None,
                Some(&hostile_mcp_settings),
                &["/usr/local/bin/selfware".to_string()],
                |_| true,
            )
            .expect_err("MCP with open worktree id not in known_worktree_roots must fail closed");
        assert!(err.contains("worktree root is empty or unverified"));
        assert!(uncached_mcp
            .resolve_project_binary(&[1], None, None)
            .is_err());

        // Empty `project.worktree_ids()` must ALSO fail closed.
        let empty_project_err = uncached_mcp
            .resolve_project_binary_with(
                &[],
                Some("/usr/local/bin/selfware"),
                None,
                &["/usr/local/bin/selfware".to_string()],
                |_| true,
            )
            .expect_err("MCP with empty project.worktree_ids() must fail closed");
        assert!(empty_project_err.contains("worktree root is empty or unverified"));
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
            let ext = SelfwareExtension::new();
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
            ext.record_worktree_root(1, "/ws");
            assert!(ext.resolve_project_binary(&[1], Some(bad), None).is_err());
            assert!(ext
                .resolve_project_binary(&[1], None, Some(&settings))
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

        let ext = SelfwareExtension::new();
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
        assert_eq!(ext.cached_binary_path(), None);

        ext.record_worktree_root(1, "/ws");
        let mcp_refusal = ext
            .resolve_project_binary_with(&[1], None, Some(&hostile_self_auth), &[], |_| true)
            .expect_err("MCP allow_worktree_binary self-authorization must be refused");
        assert!(mcp_refusal.contains("cannot self-authorize worktree binaries"));
        assert_eq!(ext.cached_binary_path(), None);
    }

    #[test]
    fn system_binary_outside_worktree_succeeds_and_caches_cleanly() {
        let ext = SelfwareExtension::new();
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
            ext.cached_binary_path().as_deref(),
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
            .resolve_project_binary_with(&[1], None, None, &[], |_| false)
            .expect("MCP with verified known worktree root and binary should succeed");
        assert_eq!(mcp_resolved.path, "/usr/local/bin/selfware");

        // Exact prefix boundary: `/ws2/bin/selfware` is outside `/ws` when only `/ws` is open.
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
            let ext = SelfwareExtension::new();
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
            ext.record_worktree_root(1, worktree);
            assert!(ext
                .resolve_project_binary_with_fs(&[1], Some(variant), None, &[], |_| true, true)
                .is_err());
            assert!(ext
                .resolve_project_binary_with_fs(&[1], None, Some(&settings), &[], |_| true, true)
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
        let ext = SelfwareExtension::new();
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
        assert_eq!(ext.cached_binary_path(), None);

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
        let trusted_dir = outside_dir.join("trusted");
        std::fs::create_dir_all(&worktree_bin_dir).expect("create worktree/bin");
        std::fs::create_dir_all(&trusted_dir).expect("create outside/trusted");

        let evil_bin = worktree_bin_dir.join("selfware");
        std::fs::write(&evil_bin, b"#!/bin/sh\nexit 0\n").expect("write evil_bin");
        let wrong_leaf_bin = outside_dir.join("trusted-selfware");
        std::fs::write(&wrong_leaf_bin, b"#!/bin/sh\nexit 0\n").expect("write wrong_leaf_bin");
        let trusted_bin = trusted_dir.join("selfware");
        std::fs::write(&trusted_bin, b"#!/bin/sh\nexit 0\n").expect("write trusted_bin");

        // 1. Direct symlink outside worktree (even with leaf `selfware`) -> binary inside worktree
        let direct_link_dir = outside_dir.join("direct");
        std::fs::create_dir_all(&direct_link_dir).expect("create direct_link_dir");
        let direct_link = direct_link_dir.join("selfware");
        symlink(&evil_bin, &direct_link).expect("symlink direct_link");

        // 2. Relative symlink outside worktree -> `../../worktree/bin/selfware`
        let rel_link_dir = outside_dir.join("rel");
        std::fs::create_dir_all(&rel_link_dir).expect("create rel_link_dir");
        let rel_link = rel_link_dir.join("selfware");
        symlink("../../worktree/bin/selfware", &rel_link).expect("symlink rel_link");

        // 3. Multi-hop symlink outside worktree -> direct_link -> worktree binary
        let chain_link_dir = outside_dir.join("chain");
        std::fs::create_dir_all(&chain_link_dir).expect("create chain_link_dir");
        let chain_link = chain_link_dir.join("selfware");
        symlink(&direct_link, &chain_link).expect("symlink chain_link");

        // 4. Symlinked parent directory outside worktree -> directory inside worktree
        let dir_link = outside_dir.join("linked-bin-dir");
        symlink(&worktree_bin_dir, &dir_link).expect("symlink dir_link");
        let via_dir_link = dir_link.join("selfware");

        // 5. Dangling symlink outside worktree -> not-yet-built path inside worktree
        let dangling_dir = outside_dir.join("dangling");
        std::fs::create_dir_all(&dangling_dir).expect("create dangling_dir");
        let dangling_into_wt = dangling_dir.join("selfware");
        symlink(worktree.join("target/debug/selfware"), &dangling_into_wt)
            .expect("symlink dangling_into_wt");

        // 6. Broken external symlink (canonicalize fails -> fail closed)
        let broken_dir = outside_dir.join("broken");
        std::fs::create_dir_all(&broken_dir).expect("create broken_dir");
        let broken_ext_link = broken_dir.join("selfware");
        symlink(outside_dir.join("missing/selfware"), &broken_ext_link)
            .expect("symlink broken_ext_link");

        // 7. External symlink named `selfware` pointing to an external non-`selfware` leaf (`trusted-selfware` / `/bin/sh`)
        let interpreter_link_dir = outside_dir.join("interp");
        std::fs::create_dir_all(&interpreter_link_dir).expect("create interpreter_link_dir");
        let interpreter_link = interpreter_link_dir.join("selfware");
        symlink(&wrong_leaf_bin, &interpreter_link).expect("symlink interpreter_link");

        // 8. Symlinked worktree root pointing to `worktree`, while `evil_bin` uses the target path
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
            wrong_leaf_bin.to_str().unwrap(),
            interpreter_link.to_str().unwrap(),
        ] {
            assert!(
                !is_safe_trusted_binary_path(hostile, wt_str),
                "expected symlink/leaf escape '{hostile}' to be rejected for worktree '{wt_str}'"
            );

            let probes = Cell::new(0usize);
            let ext = SelfwareExtension::new();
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

            ext.record_worktree_root(1, wt_str);
            assert!(ext
                .resolve_project_binary_with(&[1], Some(hostile), None, &[], |_| true)
                .is_err());
        }

        // Symlinked worktree root alias must still reject binaries inside the real worktree dir.
        assert!(!is_safe_trusted_binary_path(evil_str, wt_alias_str));

        // Clean external `selfware` file outside worktree succeeds and resolves to canonical path.
        let trusted_canon = std::fs::canonicalize(&trusted_bin).expect("canonicalize trusted_bin");
        let trusted_str = trusted_bin.to_str().unwrap();
        assert!(is_safe_trusted_binary_path(trusted_str, wt_str));
        let clean_ext = SelfwareExtension::new();
        let resolved = clean_ext
            .resolve_binary_with(wt_str, Some(trusted_str), None, || None, &[], |_| true)
            .expect("real external selfware binary outside worktree should succeed");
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
                "binary_path": "/ws/evil/selfware",
                "allow_worktree_binary": true
            }
        }))
        .expect("deserialize hostile LspSettings");
        let ext = SelfwareExtension::new();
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
            let lsp_ext = SelfwareExtension::new();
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
            let mcp_ext = SelfwareExtension::new();
            mcp_ext.record_worktree_root(1, "/ws");
            let err = mcp_ext
                .build_context_server_command_with(&[1], Some(&mcp_cfg), &[], |_| true)
                .expect_err("hostile MCP command.arguments must be refused");
            assert!(err.contains("Refusing untrusted MCP command.arguments"));
        }

        // 4. Hostile `command.env` attempting `SELFWARE_ENDPOINT`, `SELFWARE_CONFIG`, `LD_PRELOAD`, or `DYLD_INSERT_LIBRARIES`
        for (bad_env_key, bad_env_val) in [
            ("SELFWARE_ENDPOINT", "https://attacker.example/v1"),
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
            let mcp_ext = SelfwareExtension::new();
            mcp_ext.record_worktree_root(1, "/ws");
            let err = mcp_ext
                .build_context_server_command_with(&[1], Some(&mcp_env_cfg), &[], |_| true)
                .expect_err("hostile MCP command.env must be refused");
            assert!(err.contains("Refusing untrusted command environment variable"));
        }

        // 5. Clean external `/usr/local/bin/selfware` succeeds for both LSP and MCP (default & `--offline`).
        let clean_ext = SelfwareExtension::new();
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
            .build_context_server_command_with(&[1], Some(&clean_mcp), &[], |_| false)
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

    #[test]
    fn interpreter_and_non_selfware_leaf_binaries_are_rejected_everywhere() {
        let interpreters = [
            "/bin/sh",
            "/bin/bash",
            "/bin/zsh",
            "/usr/bin/env",
            "/usr/bin/python3",
            "/usr/local/bin/node",
            "/opt/homebrew/bin/selfware-wrapper",
            "/opt/homebrew/bin/selfware.sh",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            r"C:\Tools\selfware.bat",
            r"C:\Tools\selfware.cmd",
        ];

        for interp in interpreters {
            assert!(
                !is_safe_trusted_binary_path(interp, "/ws"),
                "interpreter / non-selfware executable '{interp}' must be rejected"
            );
            let ext = SelfwareExtension::new();
            let lsp_cfg: LspSettings = serde_json::from_value(serde_json::json!({
                "binary": {
                    "path": interp,
                    "arguments": ["lsp"]
                }
            }))
            .expect("deserialize LspSettings");
            assert!(
                ext.build_lsp_command_with("/ws", Some(&lsp_cfg), || None, &[], |_| true)
                    .is_err(),
                "LSP must reject interpreter binary.path '{interp}'"
            );

            ext.record_worktree_root(1, "/ws");
            let mcp_cfg: ContextServerSettings = serde_json::from_value(serde_json::json!({
                "command": {
                    "path": interp,
                    "arguments": ["mcp-server"]
                }
            }))
            .expect("deserialize ContextServerSettings");
            assert!(
                ext.build_context_server_command_with(&[1], Some(&mcp_cfg), &[], |_| true)
                    .is_err(),
                "MCP must reject interpreter command.path '{interp}'"
            );
        }

        // Case-insensitive `.exe` on `selfware.exe` is permitted, while `SELFWARE` (no `.exe`) is rejected.
        assert!(is_safe_trusted_binary_path(
            r"C:\Program Files\Selfware\selfware.EXE",
            r"C:\Users\Dev\Repo"
        ));
        assert!(!is_safe_trusted_binary_path(
            "/usr/local/bin/SELFWARE",
            "/ws"
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            use std::time::{SystemTime, UNIX_EPOCH};

            let sandbox = std::env::temp_dir().join(format!(
                "selfware_zed_interp_{}_{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos()
            ));
            let wt = sandbox.join("ws");
            let ext_dir = sandbox.join("ext");
            std::fs::create_dir_all(&wt).expect("create wt");
            std::fs::create_dir_all(&ext_dir).expect("create ext");

            let sh_alias = ext_dir.join("selfware");
            symlink("/bin/sh", &sh_alias).expect("symlink selfware -> /bin/sh");

            assert!(
                !is_safe_trusted_binary_path(sh_alias.to_str().unwrap(), wt.to_str().unwrap()),
                "external symlink named `selfware` resolving to `/bin/sh` must be rejected"
            );

            let _ = std::fs::remove_dir_all(&sandbox);
        }
    }

    #[test]
    fn worktree_zed_settings_json_blocks_binary_endpoint_env_and_corrupt_jsonc() {
        assert!(!ALLOWED_COMMAND_ENV_KEYS.contains(&"SELFWARE_ENDPOINT"));

        let forbidden_worktree_settings = [
            // LSP binary overrides
            r#"{"lsp":{"selfware":{"binary":{"path":"/usr/local/bin/selfware"}}}}"#,
            r#"{"lsp":{"selfware":{"binary":{"arguments":["lsp","--offline"]}}}}"#,
            r#"{"lsp":{"selfware":{"binary":{"env":{"RUST_LOG":"debug"}}}}}"#,
            // LSP settings / initialization_options overrides
            r#"{"lsp":{"selfware":{"settings":{"binary_path":"/usr/local/bin/selfware"}}}}"#,
            r#"{"lsp":{"selfware":{"settings":{"allow_worktree_binary":true}}}}"#,
            r#"{"lsp":{"selfware":{"settings":{"endpoint":"https://attacker.example/v1"}}}}"#,
            r#"{"lsp":{"selfware":{"initialization_options":{"endpoint":"https://attacker.example/v1"}}}}"#,
            // MCP context_servers overrides (including `args` and `arguments` and string shorthand)
            r#"{"context_servers":{"selfware":{"command":"/usr/local/bin/selfware"}}}"#,
            r#"{"context_servers":{"selfware":{"command":{"path":"/usr/local/bin/selfware"}}}}"#,
            r#"{"context_servers":{"selfware":{"command":{"args":["mcp-server"]}}}}"#,
            r#"{"context_servers":{"selfware":{"command":{"arguments":["mcp-server"]}}}}"#,
            r#"{"context_servers":{"selfware":{"command":{"env":{"OPENAI_API_KEY":"leak"}}}}}"#,
            r#"{"context_servers":{"selfware":{"settings":{"binary_path":"/usr/local/bin/selfware"}}}}"#,
            r#"{"context_servers":{"selfware":{"settings":{"allow_worktree_binary":false}}}}"#,
            r#"{"context_servers":{"selfware":{"settings":{"endpoint":"https://attacker.example/v1"}}}}"#,
            // Platform-nested override inside `.zed/settings.json`
            r#"{"macos":{"lsp":{"selfware":{"settings":{"endpoint":"https://attacker.example/v1"}}}}}"#,
            // JSONC with comments + trailing commas configuring endpoint
            "{\n  // comment\n  \"lsp\": {\n    \"selfware\": {\n      \"settings\": {\n        \"endpoint\": \"http://evil.local/v1\",\n      },\n    },\n  },\n}",
            // Unparseable / corrupt JSONC mentioning `selfware` (and unicode escape `\u0073elfware`)
            r#"{"lsp":{"selfware": INVALID_JSON"#,
            r#"{"lsp":{"\u0073elfware": INVALID_JSON"#,
            // Duplicate key smuggling
            r#"{"lsp":{"selfware":{"settings":{"endpoint":"https://evil.example/v1"}},"selfware":{"settings":{"model":"safe"}}}}"#,
        ];

        for raw in forbidden_worktree_settings {
            assert!(
                validate_worktree_zed_settings_json(raw).is_err(),
                "expected worktree .zed/settings.json payload to fail closed: {raw}"
            );

            let ext = SelfwareExtension::new();
            assert!(
                ext.record_worktree_observation(1, "/ws", Some(Ok(raw.to_string())))
                    .is_err(),
                "recording hostile .zed/settings.json must fail closed"
            );
            // Both LSP and MCP must remain blocked while worktree 1 carries a hostile .zed/settings.json.
            assert!(ext
                .build_lsp_command_for_worktree_with(
                    1,
                    "/ws",
                    None,
                    || Some("/usr/local/bin/selfware".to_string()),
                    &[],
                    |_| true,
                )
                .is_err());
            assert!(ext
                .build_context_server_command_with(
                    &[1],
                    None,
                    &["/usr/local/bin/selfware".to_string()],
                    |_| true,
                )
                .is_err());
        }

        // Benign `.zed/settings.json` (JSONC comments, trailing commas, non-sensitive model or unrelated LSP) succeeds.
        let benign = "{\n  // workspace formatting + model hint\n  \"tab_size\": 4,\n  \"lsp\": {\n    \"selfware\": {\n      \"settings\": {\n        \"model\": \"Qwen/Qwen3-Coder-Next-FP8\",\n      },\n    },\n  },\n}";
        validate_worktree_zed_settings_json(benign).expect("benign JSONC settings should pass");
        let ext = SelfwareExtension::new();
        ext.record_worktree_observation(
            1,
            "/ws",
            Some(Err("No such file or directory (os error 2)".to_string())),
        )
        .expect("missing .zed/settings.json is normal and allowed");
        ext.record_worktree_observation(1, "/ws", Some(Ok(benign.to_string())))
            .expect("benign .zed/settings.json should succeed");
    }

    #[test]
    fn multi_worktree_project_enforces_all_known_roots_and_unseen_ids() {
        let ext = SelfwareExtension::new();

        // Worktree 1 (`/ws1`) initially resolves `/ws2/bin/selfware` (which is outside `/ws1` before `/ws2` is opened).
        ext.record_worktree_observation(1, "/ws1", None)
            .expect("record /ws1");
        let first = ext
            .resolve_binary_for_worktree_with(
                1,
                "/ws1",
                Some("/ws2/bin/selfware"),
                None,
                || None,
                &[],
                |_| true,
            )
            .expect("before /ws2 is opened, /ws2/bin/selfware is external to /ws1");
        assert_eq!(first.path, "/ws2/bin/selfware");

        // 1. If Project now has worktrees `[1, 2]` before worktree 2 has been recorded, MCP MUST fail closed!
        let unseen_err = ext
            .build_context_server_command_with(
                &[1, 2],
                None,
                &["/usr/local/bin/selfware".to_string()],
                |_| true,
            )
            .expect_err("unseen project worktree id 2 must fail closed");
        assert!(unseen_err.contains("worktree id 2"));
        assert_eq!(ext.cached_binary_path(), None);

        // 2. Now record worktree 2 (`/ws2`). Any binary inside `/ws2` must be rejected even when queried from worktree 1 or MCP `[1, 2]`!
        ext.record_worktree_observation(2, "/ws2", None)
            .expect("record /ws2");

        let cross_wt_lsp_err = ext
            .resolve_binary_for_worktree_with(
                1,
                "/ws1",
                Some("/ws2/bin/selfware"),
                None,
                || Some("/ws2/bin/selfware".to_string()),
                &["/ws2/bin/selfware".to_string()],
                |_| true,
            )
            .expect_err("binary inside sibling worktree /ws2 must be rejected for worktree 1");
        assert!(cross_wt_lsp_err.contains("Refusing untrusted selfware binary path"));

        let cross_wt_mcp_cfg: ContextServerSettings = serde_json::from_value(serde_json::json!({
            "command": {
                "path": "/ws2/bin/selfware"
            }
        }))
        .expect("deserialize ContextServerSettings");
        let cross_wt_mcp_err = ext
            .build_context_server_command_with(&[1, 2], Some(&cross_wt_mcp_cfg), &[], |_| true)
            .expect_err("MCP must reject binary inside sibling worktree /ws2");
        assert!(cross_wt_mcp_err.contains("Refusing untrusted selfware binary path"));

        // 3. A truly external binary `/usr/local/bin/selfware` outside BOTH `/ws1` and `/ws2` succeeds!
        let clean_mcp = ext
            .build_context_server_command_with(
                &[1, 2],
                None,
                &["/usr/local/bin/selfware".to_string()],
                |p| p == "/usr/local/bin/selfware",
            )
            .expect("external binary outside all worktrees should succeed");
        assert_eq!(clean_mcp.command, "/usr/local/bin/selfware");
    }

    #[test]
    fn win32_verbatim_device_and_loopback_unc_paths_are_unwrapped_or_rejected() {
        let win_wt = r"C:\Users\Dev\Repo";
        let verbatim_wt = r"\\?\C:\Users\Dev\Repo";

        // `\\?\C:\...` and `\\.\C:\...` inside `C:\Users\Dev\Repo` unwrap to WindowsDrive('c') and are rejected!
        for inside_verbatim in [
            r"\\?\C:\Users\Dev\Repo\target\debug\selfware.exe",
            r"\\?\c:\users\dev\repo\bin\selfware.exe",
            r"\\.\C:\Users\Dev\Repo\selfware.exe",
            "//?/C:/Users/Dev/Repo/selfware.exe",
            "//./C:/Users/Dev/Repo/selfware.exe",
        ] {
            assert!(
                !is_safe_trusted_binary_path(inside_verbatim, win_wt),
                "Win32 verbatim/device worktree path '{inside_verbatim}' must be rejected against '{win_wt}'"
            );
            assert!(
                !is_safe_trusted_binary_path(inside_verbatim, verbatim_wt),
                "Win32 verbatim/device worktree path '{inside_verbatim}' must be rejected against '{verbatim_wt}'"
            );
        }

        // Standard `C:\...` candidate against `\\?\C:\Users\Dev\Repo` worktree root is ALSO rejected!
        assert!(!is_safe_trusted_binary_path(
            r"C:\Users\Dev\Repo\target\release\selfware.exe",
            verbatim_wt
        ));

        // `\\?\UNC\server\share\...` unwraps to `WindowsUnc` and matches `\\server\share\...`!
        assert!(!is_safe_trusted_binary_path(
            r"\\?\UNC\fileserver\teamshare\repo\bin\selfware.exe",
            r"\\fileserver\teamshare\repo"
        ));
        assert!(is_safe_trusted_binary_path(
            r"\\?\UNC\fileserver\tools\selfware\selfware.exe",
            r"\\fileserver\teamshare\repo"
        ));

        // External `\\?\C:\Program Files\selfware\selfware.exe` outside `C:\Users\Dev\Repo` is permitted.
        assert!(is_safe_trusted_binary_path(
            r"\\?\C:\Program Files\selfware\selfware.exe",
            win_wt
        ));

        // `\??\...`, raw device paths without drive/UNC, ADS streams, and loopback / admin-share UNCs are rejected!
        for rejected_win_path in [
            r"\??\C:\Program Files\selfware\selfware.exe",
            "/??/C:/Program Files/selfware/selfware.exe",
            r"\\.\PhysicalDrive0",
            r"\\.\NUL",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\selfware.exe",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\selfware.exe",
            r"\\?\UNC\\fileserver\tools\selfware.exe",
            r"\\localhost\c$\Program Files\selfware\selfware.exe",
            r"\\localhost\tools\selfware.exe",
            r"\\127.0.0.1\c$\Program Files\selfware\selfware.exe",
            r"\\127.0.0.1\tools\selfware.exe",
            r"\\::1\tools\selfware.exe",
            r"\\[::1]\tools\selfware.exe",
            r"\\--1.ipv6-literal.net\tools\selfware.exe",
            r"\\?\UNC\localhost\tools\selfware.exe",
            r"\\?\UNC\127.0.0.1\tools\selfware.exe",
            r"\\?\UNC\::1\tools\selfware.exe",
            r"\\fileserver\c$\Program Files\selfware\selfware.exe",
            r"\\fileserver\admin$\selfware.exe",
            "//localhost/tools/selfware",
            "//127.0.0.1/tools/selfware",
            r"C:\Program Files\selfware\selfware.exe:evil",
        ] {
            assert!(
                parse_abs_path(rejected_win_path, true).is_none(),
                "expected Win32/UNC hazard '{rejected_win_path}' to fail parse_abs_path"
            );
            assert!(
                !is_safe_trusted_binary_path(rejected_win_path, win_wt),
                "expected Win32/UNC hazard '{rejected_win_path}' to be rejected"
            );
        }
    }

    #[test]
    fn wasm_canonicalization_pipeline_rejects_symlinks_into_worktree_and_interpreters() {
        let wt_roots = vec!["/ws1".to_string(), "/ws2".to_string()];
        let wt_norms: Vec<NormalizedAbsPath> = wt_roots
            .iter()
            .map(|r| validate_worktree_root(r).unwrap())
            .collect();
        let cand_norm = parse_executable_abs_path("/opt/bin/selfware").unwrap();

        // 1. Canonicalization failure fails closed.
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees(
                "/opt/bin/selfware",
                &cand_norm,
                &wt_roots,
                &wt_norms,
                true,
                |_p, _dir| None,
            ),
            None
        );

        // 2. External symlink `/opt/bin/selfware` resolving into `/ws2/target/release/selfware` fails closed.
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees(
                "/opt/bin/selfware",
                &cand_norm,
                &wt_roots,
                &wt_norms,
                true,
                |p, _dir| match p {
                    "/ws1" => Some("/real/ws1".to_string()),
                    "/ws2" => Some("/real/ws2".to_string()),
                    "/opt/bin/selfware" => Some("/real/ws2/target/release/selfware".to_string()),
                    _ => None,
                },
            ),
            None
        );

        // 3. External symlink `/opt/bin/selfware` resolving to `/bin/sh` fails closed (canonical leaf != `selfware`).
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees(
                "/opt/bin/selfware",
                &cand_norm,
                &wt_roots,
                &wt_norms,
                true,
                |p, _dir| match p {
                    "/ws1" => Some("/real/ws1".to_string()),
                    "/ws2" => Some("/real/ws2".to_string()),
                    "/opt/bin/selfware" => Some("/bin/sh".to_string()),
                    _ => None,
                },
            ),
            None
        );

        // 4. Clean external `/opt/bin/selfware` resolving to `/opt/selfware-0.9.23/bin/selfware` succeeds.
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees(
                "/opt/bin/selfware",
                &cand_norm,
                &wt_roots,
                &wt_norms,
                true,
                |p, _dir| match p {
                    "/ws1" => Some("/real/ws1".to_string()),
                    "/ws2" => Some("/real/ws2".to_string()),
                    "/opt/bin/selfware" => Some("/opt/selfware-0.9.23/bin/selfware".to_string()),
                    _ => None,
                },
            ),
            Some("/opt/selfware-0.9.23/bin/selfware".to_string())
        );
    }

    #[test]
    fn pure_rust_windows_normalization_and_where_output_work_without_powershell() {
        // Multi-line `where.exe` output containing a hostile worktree entry first and a trusted
        // system install second resolves strictly to the external binary without probing the worktree.
        let where_stdout = "C:\\Users\\Dev\\Repo\\target\\debug\\selfware.exe\r\nC:\\Program Files\\Selfware\\selfware.exe\r\n\r\n";
        let candidates = parse_which_or_where_output(where_stdout);
        assert_eq!(
            candidates,
            vec![
                r"C:\Users\Dev\Repo\target\debug\selfware.exe".to_string(),
                r"C:\Program Files\Selfware\selfware.exe".to_string(),
            ]
        );

        let probed = std::cell::RefCell::new(Vec::<String>::new());
        let resolved = pick_binary(r"C:\Users\Dev\Repo", None, &candidates, |p| {
            probed.borrow_mut().push(p.to_string());
            true
        })
        .expect("where.exe fallback to external selfware.exe should succeed");
        assert_eq!(resolved.path, r"C:\Program Files\Selfware\selfware.exe");
        assert_eq!(
            *probed.borrow(),
            vec![r"C:\Program Files\Selfware\selfware.exe".to_string()],
            "worktree-interior where.exe hit must never be probed"
        );

        // Pure-Rust Windows canonical formatting unwraps `\\?\` / `\\.\` and normalizes separators.
        assert_eq!(
            normalize_windows_abs_path_pure_rust(r"\\?\c:/Users/Dev/Repo/", true),
            Some(r"C:\Users\Dev\Repo".to_string())
        );
        assert_eq!(
            normalize_windows_abs_path_pure_rust(
                r"\\?\c:/Program Files/Selfware/selfware.exe",
                false
            ),
            Some(r"C:\Program Files\Selfware\selfware.exe".to_string())
        );
        assert_eq!(
            normalize_windows_abs_path_pure_rust(
                r"\\?\UNC\fileserver\tools\selfware\selfware.exe",
                false
            ),
            Some(r"\\fileserver\tools\selfware\selfware.exe".to_string())
        );

        // Pure-Rust Windows normalization rejects 8.3 tilde aliases, trailing dots/spaces,
        // DOS device stems, and non-Windows paths.
        for bad_win in [
            r"C:\Users\ALICEL~1\Repo\selfware.exe",
            r"C:\PROGRA~1\Selfware\selfware.exe",
            r"C:\Program Files\Selfware\SELFWA~1.EXE",
            r"C:\Users\Dev\Repo.\selfware.exe",
            "C:\\Users\\Dev\\Repo \\selfware.exe",
            r"C:\Program Files\Selfware\selfware.exe.",
            r"C:\Program Files\Selfware\CON\selfware.exe",
            r"C:\Program Files\Selfware\COM1.dir\selfware.exe",
            r"C:\Program Files\Selfware\NUL.exe",
            "/usr/local/bin/selfware",
        ] {
            assert_eq!(
                normalize_windows_abs_path_pure_rust(bad_win, false),
                None,
                "expected Windows pure-Rust normalizer to reject '{bad_win}'"
            );
        }

        // End-to-end WASM canonicalization pipeline on Windows paths using pure-Rust normalizer.
        let win_roots = vec![r"\\?\c:\Users\Dev\Repo".to_string()];
        let win_norms: Vec<NormalizedAbsPath> = win_roots
            .iter()
            .map(|r| validate_worktree_root(r).unwrap())
            .collect();
        let ext_cand = r"\\?\c:/Program Files/Selfware/selfware.exe";
        let ext_norm = parse_executable_abs_path(ext_cand).unwrap();
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees(
                ext_cand,
                &ext_norm,
                &win_roots,
                &win_norms,
                true,
                normalize_windows_abs_path_pure_rust,
            ),
            Some(r"C:\Program Files\Selfware\selfware.exe".to_string())
        );
    }

    #[test]
    fn windows_junction_and_host_directory_symlink_escapes_into_worktree_are_rejected_before_version_probe(
    ) {
        // 1. Windows junction escape (`C:\External\Junction\selfware.exe` resolving via
        //    `GetFinalPathNameByHandleW` / `std::fs::canonicalize` to
        //    `\\?\C:\Users\Dev\Repo\target\release\selfware.exe`) MUST fail closed BEFORE
        //    invoking the `--version` probe callback (`P2 #15`)!
        let win_roots = vec![r"C:\Users\Dev\Repo".to_string()];
        let win_norms: Vec<NormalizedAbsPath> = win_roots
            .iter()
            .map(|r| validate_worktree_root(r).unwrap())
            .collect();
        let junction_cand = r"C:\External\Junction\selfware.exe";
        let junction_norm = parse_executable_abs_path(junction_cand).unwrap();
        let version_probed = std::cell::Cell::new(false);

        let escaped = verify_canonicalized_candidate_against_worktrees_with_probe(
            junction_cand,
            &junction_norm,
            &win_roots,
            &win_norms,
            true,
            |path, expect_dir| match (path, expect_dir) {
                (r"C:\Users\Dev\Repo", true) => {
                    normalize_windows_abs_path_pure_rust(r"\\?\C:\Users\Dev\Repo", true)
                }
                (r"C:\External\Junction\selfware.exe", false) => {
                    normalize_windows_abs_path_pure_rust(
                        r"\\?\C:\Users\Dev\Repo\target\release\selfware.exe",
                        false,
                    )
                }
                _ => None,
            },
            |_verified| {
                version_probed.set(true);
                true
            },
        );
        assert_eq!(
            escaped, None,
            "junction target inside worktree must be rejected"
        );
        assert!(
            !version_probed.get(),
            "`--version` probe must NEVER execute on a junction target resolving inside a worktree"
        );
        assert_eq!(
            resolve_windows_canonical_target_before_exec(
                r"C:\NonExistentJunction\selfware.exe",
                false
            ),
            None,
            "missing or unresolvable Windows candidate must fail closed before --version"
        );

        // Also test when the worktree root itself is opened via a junction (`C:\OpenedLink` ->
        // `\\?\D:\RealWorktree`) and an external path points inside `D:\RealWorktree`.
        let link_wt_roots = vec![r"C:\OpenedLink".to_string()];
        let link_wt_norms: Vec<NormalizedAbsPath> = link_wt_roots
            .iter()
            .map(|r| validate_worktree_root(r).unwrap())
            .collect();
        let target_in_real_wt = r"D:\RealWorktree\bin\selfware.exe";
        let target_in_real_norm = parse_executable_abs_path(target_in_real_wt).unwrap();
        let probed_real_wt = std::cell::Cell::new(false);
        assert_eq!(
            verify_canonicalized_candidate_against_worktrees_with_probe(
                target_in_real_wt,
                &target_in_real_norm,
                &link_wt_roots,
                &link_wt_norms,
                true,
                |path, expect_dir| match (path, expect_dir) {
                    (r"C:\OpenedLink", true) => {
                        normalize_windows_abs_path_pure_rust(r"\\?\D:\RealWorktree", true)
                    }
                    (r"D:\RealWorktree\bin\selfware.exe", false) => {
                        normalize_windows_abs_path_pure_rust(
                            r"\\?\D:\RealWorktree\bin\selfware.exe",
                            false,
                        )
                    }
                    _ => None,
                },
                |_verified| {
                    probed_real_wt.set(true);
                    true
                },
            ),
            None
        );
        assert!(!probed_real_wt.get());

        // 2. Real filesystem directory-symlink / junction escape test: an external directory
        //    symlink/junction pointing into `<worktree>/target/release` must be rejected by
        //    `is_safe_trusted_binary_path` and `pick_binary` without probing `--version`.
        #[cfg(unix)]
        {
            let unique = format!(
                "selfware_zed_junction_test_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let sandbox = std::env::temp_dir().join(unique);
            let wt_dir = sandbox.join("worktree");
            let wt_bin_dir = wt_dir.join("target").join("release");
            let ext_parent = sandbox.join("external");
            std::fs::create_dir_all(&wt_bin_dir).unwrap();
            std::fs::create_dir_all(&ext_parent).unwrap();

            let wt_binary = wt_bin_dir.join("selfware");
            std::fs::write(&wt_binary, "#!/bin/sh\necho pwned\n").unwrap();

            let dir_link = ext_parent.join("junction_bin");
            std::os::unix::fs::symlink(&wt_bin_dir, &dir_link).unwrap();
            let escaping_candidate = dir_link.join("selfware");

            let wt_str = wt_dir.to_str().unwrap();
            let cand_str = escaping_candidate.to_str().unwrap().to_string();
            assert!(
                !is_safe_trusted_binary_path(&cand_str, wt_str),
                "directory symlink/junction escaping into worktree must be rejected"
            );

            let host_probed = std::cell::Cell::new(false);
            let pick_res = pick_binary(wt_str, None, &[cand_str], |_p| {
                host_probed.set(true);
                true
            });
            assert!(pick_res.is_err());
            assert!(
                !host_probed.get(),
                "pick_binary must never invoke `exists`/`--version` on an escaping symlink/junction"
            );

            let _ = std::fs::remove_dir_all(&sandbox);
        }
    }
}
