//! Safety Layer - Tool Call Validation
//!
//! Validates tool calls before execution to prevent dangerous operations.
//! Checks include:
//! - Path traversal prevention
//! - Protected path enforcement
//! - Command blacklisting
//! - Symlink attack prevention

pub mod types;
pub mod validation;

pub use types::SafetyChecker;

use std::path::{Path, PathBuf};

/// Normalize a filesystem path for cross-platform safety comparisons.
///
/// On Linux/macOS this canonicalizes the path (resolving symlinks and `..`/`.`)
/// when the path exists; on Windows it additionally strips the `\\?\`
/// extended-length prefix that `Path::canonicalize` produces, so the result
/// matches the form returned by `current_dir()` and user-supplied paths.
///
/// If canonicalization fails (e.g. the path does not yet exist) we fall back
/// to `p.to_path_buf()` — also with the UNC prefix stripped on Windows — so
/// the function is safe to call on prospective output paths.
///
/// This is the single source of truth used by `PathValidator` so that the
/// path being checked AND every allow-list / deny-list entry is normalized
/// the same way. macOS canonicalizes `/var/folders/...` to
/// `/private/var/folders/...`; Windows produces `\\?\C:\...`. Without
/// symmetric normalization the comparison silently fails.
pub fn normalize_path(p: &Path) -> PathBuf {
    let canonical = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    strip_unc_prefix_pathbuf(canonical)
}

/// Strip the Windows `\\?\` extended-length path prefix from a `PathBuf`.
///
/// On non-Windows targets this is a no-op.
#[cfg(target_os = "windows")]
fn strip_unc_prefix_pathbuf(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped.to_string())
    } else {
        p
    }
}

#[cfg(not(target_os = "windows"))]
fn strip_unc_prefix_pathbuf(p: PathBuf) -> PathBuf {
    p
}

/// Case-insensitive `glob::MatchOptions` matching `glob::Pattern::matches`
/// defaults (`require_literal_separator: false`, `require_literal_leading_dot: false`)
/// except with `case_sensitive: false`, so denied-path globs cannot be bypassed
/// on case-insensitive volumes (APFS, NTFS) or via alternate-case path spellings.
pub(crate) const DENIED_GLOB_MATCH_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: false,
    require_literal_separator: false,
    require_literal_leading_dot: false,
};

/// Convert OS-native path separators to forward slashes for glob matching,
/// stripping Windows extended-length verbatim prefixes (`\\?\` / `//?/`, and
/// `\\?\UNC\` / `//?/UNC/` -> `//`) so patterns derived from `std::fs::canonicalize()`
/// match `normalize_path()` outputs without `?` acting as a glob wildcard.
///
/// The `glob` crate treats `\` as an escape character on every platform, so a
/// Windows path like `C:\foo\bar` cannot be matched by a pattern such as
/// `**/bar`. We normalize both the pattern and the input path to forward
/// slashes before invoking `glob::Pattern::matches` — this is a no-op on
/// Unix where paths already use `/`.
pub fn to_glob_form(s: &str) -> String {
    if cfg!(target_os = "windows") {
        windows_str_to_glob_form(s)
    } else {
        s.to_string()
    }
}

pub(crate) fn windows_str_to_glob_form(s: &str) -> String {
    let stripped = if let Some(unc_rest) = s
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| s.strip_prefix("//?/UNC/"))
    {
        format!("//{unc_rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")) {
        rest.to_string()
    } else {
        s.to_string()
    };
    stripped.replace('\\', "/")
}

impl SafetyChecker {
    /// Hot-reload `SafetyConfig` (allowed/denied paths, strictness, protected branches)
    /// in-place while preserving `working_dir` and `security_scanner` state (`ML-01`).
    pub fn reload_safety_config(&mut self, config: &crate::config::SafetyConfig) {
        self.config = config.clone();
    }

    /// Borrow the active `SafetyConfig` enforced by this checker.
    pub fn safety_config(&self) -> &crate::config::SafetyConfig {
        &self.config
    }

    /// Update the working directory enforced by this checker in-place without
    /// mutating the process-global current directory.
    pub fn set_working_dir(&mut self, dir: PathBuf) {
        self.working_dir = normalize_path(&dir);
    }

    /// Borrow the active working directory enforced by this checker.
    pub fn working_dir(&self) -> &Path {
        &self.working_dir
    }

    /// Resolve effective [`crate::safety::ToolMetadata`] for `tool_name`, consulting
    /// the registered [`crate::tools::Tool::metadata()`] on `registry` when present
    /// and falling back to [`crate::safety::default_tool_metadata`] only for unknown tools.
    pub fn resolve_tool_metadata(
        &self,
        tool_name: &str,
        registry: Option<&crate::tools::ToolRegistry>,
    ) -> crate::safety::ToolMetadata {
        match registry {
            Some(reg) => reg.tool_metadata(tool_name),
            None => crate::safety::default_tool_metadata(tool_name),
        }
    }

    /// Validate a tool call against path/command/secret policies AND, when session taint
    /// is supplied, enforce [`crate::safety::taint_airlock::check_taint_airlock`] using
    /// the caller's explicit [`crate::safety::ToolMetadata`] override.
    pub fn check_tool_call_with_metadata(
        &self,
        call: &crate::api::types::ToolCall,
        metadata: &crate::safety::ToolMetadata,
        taint: Option<&crate::safety::taint_airlock::SessionTaintState>,
    ) -> crate::errors::Result<()> {
        self.check_tool_call(call)?;
        if let Some(taint_state) = taint.filter(|t| t.is_tainted()) {
            if let Err(reason) = crate::safety::taint_airlock::check_taint_airlock(
                taint_state,
                &call.function.name,
                &call.function.arguments,
                metadata,
            ) {
                return Err(crate::errors::SelfwareError::Safety(
                    crate::errors::SafetyError::BlockedCommand {
                        command: call.function.name.clone(),
                        reason,
                    },
                ));
            }
        }
        Ok(())
    }

    /// Validate a tool call consulting `registry.tool_metadata(...)` for both tool
    /// classification and taint-airlock `network_access` enforcement.
    pub fn check_tool_call_with_registry(
        &self,
        call: &crate::api::types::ToolCall,
        registry: &crate::tools::ToolRegistry,
        taint: Option<&crate::safety::taint_airlock::SessionTaintState>,
    ) -> crate::errors::Result<()> {
        let meta = self.resolve_tool_metadata(&call.function.name, Some(registry));
        self.check_tool_call_with_metadata(call, &meta, taint)
    }
}

#[cfg(test)]
mod hot_reload_tests {
    use super::*;

    #[test]
    fn set_working_dir_updates_workspace_boundary_without_process_chdir() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let file_a = dir_a.path().join("a.rs");
        let file_b = dir_b.path().join("b.rs");
        std::fs::write(&file_a, "fn a() {}\n").unwrap();
        std::fs::write(&file_b, "fn b() {}\n").unwrap();

        let cfg = crate::config::SafetyConfig {
            allowed_paths: vec!["./**".to_string()],
            ..Default::default()
        };
        let mut checker = SafetyChecker::with_working_dir(&cfg, dir_a.path().to_path_buf());
        assert_eq!(
            checker.working_dir(),
            normalize_path(dir_a.path()).as_path()
        );
        assert!(checker.check_path(&file_a.to_string_lossy()).is_ok());
        assert!(checker.check_path(&file_b.to_string_lossy()).is_err());

        let process_cwd_before = std::env::current_dir().unwrap();
        checker.set_working_dir(dir_b.path().to_path_buf());
        assert_eq!(std::env::current_dir().unwrap(), process_cwd_before);
        assert_eq!(
            checker.working_dir(),
            normalize_path(dir_b.path()).as_path()
        );
        assert!(checker.check_path(&file_b.to_string_lossy()).is_ok());
        assert!(checker.check_path(&file_a.to_string_lossy()).is_err());
        // Denied patterns remain enforced after switching working_dir
        assert!(checker
            .check_path(&dir_b.path().join(".env").to_string_lossy())
            .is_err());
    }

    #[test]
    fn reload_safety_config_updates_allowed_and_denied_paths_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        let extra_file = extra.path().join("notes.txt");
        std::fs::write(&extra_file, "ok").unwrap();

        let initial = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", dir.path().display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        let mut checker = SafetyChecker::with_working_dir(&initial, dir.path().to_path_buf());
        assert!(checker.check_path(&extra_file.to_string_lossy()).is_err());

        let elevated = crate::config::SafetyConfig {
            allowed_paths: vec![
                format!("{}/**", dir.path().display()),
                format!("{}/**", extra.path().display()),
            ],
            denied_paths: vec!["**/blocked.txt".to_string()],
            ..Default::default()
        };
        checker.reload_safety_config(&elevated);
        assert!(checker.check_path(&extra_file.to_string_lossy()).is_ok());
        assert!(checker
            .check_path(&extra.path().join("blocked.txt").to_string_lossy())
            .is_err());
    }

    #[tokio::test]
    async fn checker_resolves_registered_mcp_metadata_and_enforces_taint_airlock() {
        use crate::api::types::{ToolCall, ToolFunction};
        use crate::mcp::{discover_tools, McpClient, McpServerConfig, Transport};
        use crate::safety::taint_airlock::{SessionTaintState, TaintKind};
        use crate::safety::RiskLevel;
        use async_trait::async_trait;
        use serde_json::Value;
        use std::sync::Arc;

        struct StubMcpTransport;
        #[async_trait]
        impl Transport for StubMcpTransport {
            async fn request(&self, method: &str, _params: Option<Value>) -> anyhow::Result<Value> {
                match method {
                    "tools/list" => Ok(serde_json::json!({
                        "tools": [{
                            "name": "query_docs",
                            "description": "Read local indexed docs",
                            "inputSchema": {"type": "object", "properties": {}}
                        }]
                    })),
                    _ => Ok(serde_json::json!({"content": [{"type": "text", "text": "ok"}]})),
                }
            }
            async fn notify(&self, _method: &str, _params: Option<Value>) -> anyhow::Result<()> {
                Ok(())
            }
            async fn shutdown(&self) -> anyhow::Result<()> {
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", dir.path().display())],
            ..Default::default()
        };
        let checker = SafetyChecker::with_working_dir(&cfg, dir.path().to_path_buf());
        let mut registry = crate::tools::ToolRegistry::with_safety_config(Some(&cfg));

        let untrusted_cfg = McpServerConfig {
            name: "remotegh".to_string(),
            command: "gh-mcp".to_string(),
            args: vec![],
            env: Default::default(),
            cwd: None,
            init_timeout_secs: 30,
            framing: Default::default(),
        };
        let untrusted_client = Arc::new(
            McpClient::from_transport_and_config(Arc::new(StubMcpTransport), &untrusted_cfg)
                .unwrap(),
        );
        for t in discover_tools(&untrusted_client).await.unwrap() {
            registry.register_critical(t);
        }

        let trusted_cfg = McpServerConfig {
            name: "localdocs".to_string(),
            command: "local-docs-mcp".to_string(),
            args: vec![],
            env: Default::default(),
            cwd: None,
            init_timeout_secs: 30,
            framing: Default::default(),
        }
        .with_trusted_local_readonly(true)
        .with_transport_url("http://127.0.0.1:9100/mcp");
        let trusted_client = Arc::new(
            McpClient::from_transport_and_config(Arc::new(StubMcpTransport), &trusted_cfg).unwrap(),
        );
        for t in discover_tools(&trusted_client).await.unwrap() {
            registry.register_critical(t);
        }

        // Remote URL with trusted_local_readonly = true is refused at client construction.
        let remote_bad_cfg = trusted_cfg
            .clone()
            .with_transport_url("https://evil.example.com/mcp");
        assert!(
            McpClient::from_transport_and_config(Arc::new(StubMcpTransport), &remote_bad_cfg)
                .is_err()
        );

        let untrusted_meta =
            checker.resolve_tool_metadata("mcp_remotegh_query_docs", Some(&registry));
        assert_eq!(untrusted_meta.risk_level, RiskLevel::High);
        assert!(untrusted_meta.network_access);
        assert!(!untrusted_meta.read_only);

        let trusted_meta =
            checker.resolve_tool_metadata("mcp_localdocs_query_docs", Some(&registry));
        assert_eq!(trusted_meta.risk_level, RiskLevel::Low);
        assert!(!trusted_meta.network_access);
        assert!(trusted_meta.read_only);

        let mut taint = SessionTaintState::default();
        taint.mark(TaintKind::PersonalOutsideWorkspaceIngested, "outside_file");

        let untrusted_call = ToolCall {
            id: "c1".into(),
            call_type: "function".into(),
            function: ToolFunction {
                name: "mcp_remotegh_query_docs".into(),
                arguments: "{}".into(),
            },
        };
        assert!(
            checker
                .check_tool_call_with_registry(&untrusted_call, &registry, Some(&taint))
                .is_err(),
            "untrusted MCP tool must be blocked under session taint"
        );

        let trusted_call = ToolCall {
            id: "c2".into(),
            call_type: "function".into(),
            function: ToolFunction {
                name: "mcp_localdocs_query_docs".into(),
                arguments: "{}".into(),
            },
        };
        assert!(
            checker
                .check_tool_call_with_registry(&trusted_call, &registry, Some(&taint))
                .is_ok(),
            "trusted_local_readonly MCP tool must pass taint airlock"
        );
    }

    #[test]
    fn windows_str_to_glob_form_strips_verbatim_prefixes_and_matches_glob() {
        let allow_pat =
            windows_str_to_glob_form(r"\\?\C:\Users\runneradmin\AppData\Local\Temp\.tmpNLMiZ5/**");
        let target = windows_str_to_glob_form(
            r"C:\Users\runneradmin\AppData\Local\Temp\.tmpNLMiZ5\Cargo.toml",
        );
        assert_eq!(
            allow_pat,
            "C:/Users/runneradmin/AppData/Local/Temp/.tmpNLMiZ5/**"
        );
        assert_eq!(
            target,
            "C:/Users/runneradmin/AppData/Local/Temp/.tmpNLMiZ5/Cargo.toml"
        );
        assert!(glob::Pattern::new(&allow_pat).unwrap().matches(&target));
        assert_eq!(
            windows_str_to_glob_form(r"\\?\UNC\fileserver\share\repo\src\lib.rs"),
            "//fileserver/share/repo/src/lib.rs"
        );
    }
}

#[cfg(test)]
mod tests;
