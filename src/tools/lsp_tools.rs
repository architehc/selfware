//! LSP tool wrappers for the agent's tool registry.
//!
//! Provides `LspGotoDefinitionTool`, `LspFindReferencesTool`,
//! `LspDocumentSymbolsTool`, and `LspHoverTool`, each backed by a shared
//! [`LspClient`] that lazily starts language servers.

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::OnceCell;

use super::Tool;
use crate::config::SafetyConfig;
use crate::lsp::client::LspQueryOutcome;
use crate::lsp::LspClient;
use crate::tools::file::{resolve_safety_config, validate_tool_path};

/// Shared input schema for the LSP tools that take `file`, `line`, `column`.
fn position_schema() -> Value {
    json!({
        "type": "object",
        "required": ["file", "line", "column"],
        "properties": {
            "file": {
                "type": "string",
                "description": "Path to the source file"
            },
            "line": {
                "type": "integer",
                "description": "Zero-based line number"
            },
            "column": {
                "type": "integer",
                "description": "Zero-based column number (character offset)"
            }
        }
    })
}

/// Shared input schema for the LSP tools that take only `file`.
fn file_schema() -> Value {
    json!({
        "type": "object",
        "required": ["file"],
        "properties": {
            "file": {
                "type": "string",
                "description": "Path to the source file"
            }
        }
    })
}

/// Shared, lazily-initialized LSP client.
///
/// All four LSP tools hold an `Arc` to the same `LspClientHandle`, which
/// ensures only one set of language servers is started per session.
pub struct LspClientHandle {
    client: OnceCell<LspClient>,
    project_root: PathBuf,
    safety_config: Option<SafetyConfig>,
}

impl LspClientHandle {
    /// Create a new handle. The actual `LspClient` is created on first use.
    pub fn new(project_root: PathBuf, safety_config: Option<SafetyConfig>) -> Self {
        Self {
            client: OnceCell::new(),
            project_root,
            safety_config,
        }
    }

    #[cfg(all(test, unix))]
    fn from_client(
        project_root: PathBuf,
        safety_config: Option<SafetyConfig>,
        client: LspClient,
    ) -> Self {
        let cell = OnceCell::new();
        let _ = cell.set(client);
        Self {
            client: cell,
            project_root,
            safety_config,
        }
    }

    /// Get or initialize the LSP client.
    async fn get(&self) -> Result<&LspClient> {
        self.client
            .get_or_try_init(|| async {
                let safety = resolve_safety_config(self.safety_config.as_ref());
                let client = LspClient::new(&self.project_root).with_safety_config(safety);
                client.initialize(&self.project_root).await?;
                Ok(client)
            })
            .await
    }

    /// Explicitly shut down all language servers managed by this handle.
    ///
    /// After this call, the handle should not be used again (create a new
    /// one if needed).
    pub async fn shutdown(&self) -> Result<()> {
        if let Some(client) = self.client.get() {
            client.shutdown().await?;
        }
        Ok(())
    }
}

/// Ensure language-server subprocesses are cleaned up when the handle is
/// dropped, so they don't leak for the agent's entire lifetime.
impl Drop for LspClientHandle {
    fn drop(&mut self) {
        if let Some(client) = self.client.get() {
            // Never call `tokio::task::block_in_place` in Drop, as it panics on
            // `current_thread` Tokio runtimes (including `#[tokio::test]`).
            // `shutdown_nonblocking` synchronously aborts reader tasks and kills
            // language-server subprocesses/process groups without blocking.
            client.shutdown_nonblocking();
        }
    }
}

/// Create all four LSP tools sharing a single client handle.
///
/// Call this from `ToolRegistry::new()` to register the tools.
pub fn create_lsp_tools(
    project_root: PathBuf,
    safety_config: Option<SafetyConfig>,
) -> (
    LspGotoDefinitionTool,
    LspFindReferencesTool,
    LspDocumentSymbolsTool,
    LspHoverTool,
) {
    let handle = Arc::new(LspClientHandle::new(project_root, safety_config));
    (
        LspGotoDefinitionTool {
            handle: Arc::clone(&handle),
        },
        LspFindReferencesTool {
            handle: Arc::clone(&handle),
        },
        LspDocumentSymbolsTool {
            handle: Arc::clone(&handle),
        },
        LspHoverTool { handle },
    )
}

/// Message for an EMPTY result produced while the server was still indexing.
const INDEXING_INCOMPLETE_MESSAGE: &str =
    "incomplete: the language server is still indexing the workspace, so this empty result \
     is NOT a confirmed absence (the index may not cover it yet). Retry after indexing \
     finishes, or fall back to text search.";

/// Message for an EMPTY result returned right after `didOpen` before the server
/// acknowledged document analysis or completed indexing.
const UNVERIFIED_OPEN_MESSAGE: &str =
    "incomplete: the language server returned an empty result immediately after opening the \
     document without acknowledging document analysis or completed indexing, so 0 items is \
     NOT a confirmed absence.";

/// Note attached to a NON-empty result produced while the server was indexing.
const INDEXING_PARTIAL_NOTE: &str =
    "the language server was still indexing; results may be partial";

/// Note attached when a server-side result cap or incomplete index prevented a complete answer.
const TRUNCATED_RESULTS_NOTE: &str =
    "results were truncated at the server symbol limit or produced from an incomplete symbol index; absence is not confirmed";

/// Build the response for a list-valued LSP query (Rule 3: never a plain
/// `ok`/`not_found` for an empty result the server could not vouch for, and
/// never a plain `ok` when a server cap dropped matches).
///
/// - empty while indexing -> `status: "incomplete"` (`server_indexing: true`)
/// - empty before open/index acknowledgment -> `status: "incomplete"` (`unverified_open: true`)
/// - truncated -> `status: "partial"` (`truncated: true`, plus `total_matches` when known)
/// - empty, indexing done & settled -> `not_found` when `not_found_message` is given,
///   otherwise `ok` with count 0 (a confirmed zero)
/// - non-empty -> `ok` with count; flagged `server_indexing` + note when the
///   server was still indexing.
fn list_response<T: serde::Serialize>(
    key: &str,
    outcome: &LspQueryOutcome<Vec<T>>,
    not_found_message: Option<&str>,
) -> Value {
    let items = &outcome.value;
    if items.is_empty() {
        if outcome.truncated {
            let mut partial = json!({
                "status": "partial",
                "truncated": true,
                "count": 0,
                key: items,
                "note": TRUNCATED_RESULTS_NOTE,
            });
            if let Some(total) = outcome.total_matches {
                partial["total_matches"] = json!(total);
            }
            if outcome.still_indexing {
                partial["server_indexing"] = json!(true);
            }
            if outcome.unverified_open {
                partial["unverified_open"] = json!(true);
            }
            return partial;
        }
        if outcome.still_indexing {
            return json!({
                "status": "incomplete",
                "server_indexing": true,
                "count": 0,
                key: items,
                "message": INDEXING_INCOMPLETE_MESSAGE,
            });
        }
        if outcome.unverified_open {
            return json!({
                "status": "incomplete",
                "unverified_open": true,
                "count": 0,
                key: items,
                "message": UNVERIFIED_OPEN_MESSAGE,
            });
        }
        if let Some(message) = not_found_message {
            return json!({ "status": "not_found", "message": message });
        }
    }
    let status = if outcome.truncated { "partial" } else { "ok" };
    let mut response = json!({
        "status": status,
        "count": items.len(),
        key: items,
    });
    if outcome.truncated {
        response["truncated"] = json!(true);
        if let Some(total) = outcome.total_matches {
            response["total_matches"] = json!(total);
        }
        response["note"] = json!(TRUNCATED_RESULTS_NOTE);
    }
    if outcome.still_indexing {
        response["server_indexing"] = json!(true);
        response["note"] = json!(INDEXING_PARTIAL_NOTE);
    }
    response
}

/// Build the `lsp_hover` response (same indexing, open-verification, and truncation honesty as [`list_response`]).
fn hover_response(outcome: &LspQueryOutcome<Option<String>>) -> Value {
    match &outcome.value {
        Some(text) => {
            let status = if outcome.truncated { "partial" } else { "ok" };
            let mut response = json!({ "status": status, "hover": text });
            if outcome.truncated {
                response["truncated"] = json!(true);
                response["note"] = json!(TRUNCATED_RESULTS_NOTE);
            }
            if outcome.still_indexing {
                response["server_indexing"] = json!(true);
                response["note"] = json!(INDEXING_PARTIAL_NOTE);
            }
            response
        }
        None if outcome.truncated => {
            let mut partial = json!({
                "status": "partial",
                "truncated": true,
                "note": TRUNCATED_RESULTS_NOTE,
                "message": TRUNCATED_RESULTS_NOTE,
            });
            if outcome.still_indexing {
                partial["server_indexing"] = json!(true);
            }
            if outcome.unverified_open {
                partial["unverified_open"] = json!(true);
            }
            partial
        }
        None if outcome.still_indexing => json!({
            "status": "incomplete",
            "server_indexing": true,
            "message": INDEXING_INCOMPLETE_MESSAGE,
        }),
        None if outcome.unverified_open => json!({
            "status": "incomplete",
            "unverified_open": true,
            "message": UNVERIFIED_OPEN_MESSAGE,
        }),
        None => json!({
            "status": "not_found",
            "message": "No hover information available at the given position"
        }),
    }
}

/// Resolve an LSP tool's `file` argument against the active workspace and
/// validate the exact path every subsequent filesystem/LSP operation uses.
fn validate_lsp_file(path: &str, safety_config: Option<&SafetyConfig>) -> Result<String> {
    let path = crate::tools::workspace_root::anchor(path);
    let safety = resolve_safety_config(safety_config);
    validate_tool_path(&path, &safety)?;
    Ok(path)
}

async fn mark_truncated_if_workspace_walk_incomplete<T>(
    project_root: &std::path::Path,
    outcome: &mut LspQueryOutcome<T>,
) {
    if !outcome.truncated
        && crate::lsp::client::discover_workspace_languages(project_root)
            .await
            .walk_incomplete
    {
        outcome.truncated = true;
    }
}

// ---------------------------------------------------------------------------
// LspGotoDefinitionTool
// ---------------------------------------------------------------------------

/// Navigate to the definition of a symbol at a given file/line/column.
pub struct LspGotoDefinitionTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspGotoDefinitionTool {
    fn name(&self) -> &str {
        "lsp_goto_definition"
    }

    fn description(&self) -> &str {
        "Go to the definition of a symbol. Provide the file path and cursor position (line, column). \
         Returns the file path and location where the symbol is defined. Requires a language server \
         (rust-analyzer, pyright, typescript-language-server, gopls) to be installed."
    }

    fn schema(&self) -> Value {
        position_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
            line: u32,
            column: u32,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let _ = crate::tools::file::read_to_string_capped_async(
            std::path::Path::new(&file),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read source file '{file}' for LSP analysis"))?;
        let client = self.handle.get().await?;

        // `client.goto_definition` opens, verifies, queries, and closes `file` once.
        let mut outcome = client
            .goto_definition(&file, args.line, args.column)
            .await?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(list_response(
            "definitions",
            &outcome,
            Some("No definition found at the given position"),
        ))
    }
}

// ---------------------------------------------------------------------------
// LspFindReferencesTool
// ---------------------------------------------------------------------------

/// Find all references to a symbol at a given file/line/column.
pub struct LspFindReferencesTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspFindReferencesTool {
    fn name(&self) -> &str {
        "lsp_find_references"
    }

    fn description(&self) -> &str {
        "Find all references to a symbol. Provide the file path and cursor position (line, column). \
         Returns all locations where the symbol is used. Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        position_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
            line: u32,
            column: u32,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let content = crate::tools::file::read_to_string_capped_async(
            std::path::Path::new(&file),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read source file '{file}' for LSP analysis"))?;
        let client = self.handle.get().await?;

        client.did_open(&file, &content).await?;

        let outcome = client.find_references(&file, args.line, args.column).await;
        let _ = client.did_close(&file).await;
        let mut outcome = outcome?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(list_response("references", &outcome, None))
    }
}

// ---------------------------------------------------------------------------
// LspDocumentSymbolsTool
// ---------------------------------------------------------------------------

/// List all symbols (functions, structs, methods, etc.) in a document.
pub struct LspDocumentSymbolsTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspDocumentSymbolsTool {
    fn name(&self) -> &str {
        "lsp_document_symbols"
    }

    fn description(&self) -> &str {
        "List all symbols in a source file — functions, structs, classes, methods, constants, etc. \
         Returns name, kind, and position for each symbol. Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        file_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let content = crate::tools::file::read_to_string_capped_async(
            std::path::Path::new(&file),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read source file '{file}' for LSP analysis"))?;
        let client = self.handle.get().await?;

        client.did_open(&file, &content).await?;

        let outcome = client.document_symbols(&file).await;
        let _ = client.did_close(&file).await;
        let mut outcome = outcome?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(list_response("symbols", &outcome, None))
    }
}

// ---------------------------------------------------------------------------
// LspHoverTool
// ---------------------------------------------------------------------------

/// Get hover information (type signature, documentation) for a symbol.
pub struct LspHoverTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspHoverTool {
    fn name(&self) -> &str {
        "lsp_hover"
    }

    fn description(&self) -> &str {
        "Get hover information for a symbol — type signatures, documentation, and other details. \
         Provide the file path and cursor position. Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        position_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
            line: u32,
            column: u32,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let content = crate::tools::file::read_to_string_capped_async(
            std::path::Path::new(&file),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read source file '{file}' for LSP analysis"))?;
        let client = self.handle.get().await?;

        client.did_open(&file, &content).await?;

        let outcome = client.hover(&file, args.line, args.column).await;
        let _ = client.did_close(&file).await;
        let mut outcome = outcome?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(hover_response(&outcome))
    }
}

/// Create extra LSP tools (diagnostics, workspace symbols, goto implementation)
/// sharing a single client handle.
pub fn create_extra_lsp_tools(
    project_root: PathBuf,
    safety_config: Option<SafetyConfig>,
) -> (
    LspDiagnosticsTool,
    LspWorkspaceSymbolsTool,
    LspGotoImplementationTool,
) {
    let handle = Arc::new(LspClientHandle::new(project_root, safety_config));
    (
        LspDiagnosticsTool {
            handle: Arc::clone(&handle),
        },
        LspWorkspaceSymbolsTool {
            handle: Arc::clone(&handle),
        },
        LspGotoImplementationTool { handle },
    )
}

// ---------------------------------------------------------------------------
// LspDiagnosticsTool
// ---------------------------------------------------------------------------

/// Get diagnostics (errors, warnings) for a file from the language server.
pub struct LspDiagnosticsTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspDiagnosticsTool {
    fn name(&self) -> &str {
        "lsp_diagnostics"
    }

    fn description(&self) -> &str {
        "Get diagnostics (errors, warnings, infos, hints) for a source file. \
         Opens the file in the language server and waits briefly for it to publish diagnostics, \
         then returns them with severity and line numbers. When the server publishes nothing \
         within the wait window, reports 'unavailable' (no server data) instead of confirming \
         the file is clean. Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        file_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let content = crate::tools::file::read_to_string_capped_async(
            std::path::Path::new(&file),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read source file '{file}' for LSP analysis"))?;
        let client = self.handle.get().await?;

        // Diagnostics are push-based: the server only sends them as
        // `textDocument/publishDiagnostics` notifications AFTER a `didOpen`.
        // Previously this read the (usually empty) passive store without
        // opening the file, so it reported `status: ok, 0 errors` for files
        // the server had never analyzed — a false "clean" signal.
        client.did_open(&file, &content).await?;

        // Wait for the server to publish, polling the store. A background
        // reader task dispatches notifications, so no request needs to be in
        // flight for the store to fill.
        const DIAG_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
        const DIAG_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
        let deadline = std::time::Instant::now() + DIAG_WAIT_TIMEOUT;
        let diags = loop {
            let diags = client.diagnostics(&file).await?;
            if !diags.is_empty() || std::time::Instant::now() >= deadline {
                break diags;
            }
            tokio::time::sleep(DIAG_POLL_INTERVAL).await;
        };
        let _ = client.did_close(&file).await;

        Ok(diagnostics_response(&file, &diags, DIAG_WAIT_TIMEOUT))
    }
}

/// Build the `lsp_diagnostics` response from the diagnostics collected after
/// the didOpen wait window. An empty store after the window means "no server
/// data" — NOT "file is clean": through the client API an empty publish is
/// indistinguishable from no publish at all, so report `unavailable`
/// honestly instead of a false `ok`.
fn diagnostics_response(
    file: &str,
    diags: &[crate::lsp::client::Diagnostic],
    wait_timeout: std::time::Duration,
) -> Value {
    if diags.is_empty() {
        return json!({
            "status": "unavailable",
            "message": format!(
                "diagnostics unavailable: the language server published no diagnostics for '{}' within {}s of opening it. \
                 The file may be clean, or the server may still be initializing or may not support diagnostics for it — \
                 do NOT treat this as confirmation that the file is error-free.",
                file,
                wait_timeout.as_secs()
            )
        });
    }

    let errors = diags.iter().filter(|d| d.severity == "error").count();
    let warnings = diags.iter().filter(|d| d.severity == "warning").count();

    json!({
        "status": "ok",
        "count": diags.len(),
        "errors": errors,
        "warnings": warnings,
        "diagnostics": diags
    })
}

// ---------------------------------------------------------------------------
// LspWorkspaceSymbolsTool
// ---------------------------------------------------------------------------

/// Search for symbols across the entire workspace.
pub struct LspWorkspaceSymbolsTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspWorkspaceSymbolsTool {
    fn name(&self) -> &str {
        "lsp_workspace_symbols"
    }

    fn description(&self) -> &str {
        "Search for symbols (functions, structs, classes, etc.) across the entire workspace. \
         Provide a query string to filter results. Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["query"],
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Symbol name or partial name to search for"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            query: String,
        }
        let args: Args = serde_json::from_value(args)?;
        let client = self.handle.get().await?;

        let mut outcome = client.workspace_symbol(&args.query).await?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(list_response(
            "symbols",
            &outcome,
            Some("No workspace symbols matched the query"),
        ))
    }
}

// ---------------------------------------------------------------------------
// LspGotoImplementationTool
// ---------------------------------------------------------------------------

/// Navigate to the implementation of a symbol.
pub struct LspGotoImplementationTool {
    handle: Arc<LspClientHandle>,
}

#[async_trait]
impl Tool for LspGotoImplementationTool {
    fn name(&self) -> &str {
        "lsp_goto_implementation"
    }

    fn description(&self) -> &str {
        "Go to the implementation of a symbol. Provide the file path and cursor position \
         (line, column). Returns the file path and location where the symbol is implemented. \
         Requires a language server to be installed."
    }

    fn schema(&self) -> Value {
        position_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        struct Args {
            file: String,
            line: u32,
            column: u32,
        }
        let args: Args = serde_json::from_value(args)?;
        let file = validate_lsp_file(&args.file, self.handle.safety_config.as_ref())?;
        let client = self.handle.get().await?;

        let mut outcome = client
            .goto_implementation(&file, args.line, args.column)
            .await?;
        mark_truncated_if_workspace_walk_incomplete(&self.handle.project_root, &mut outcome).await;

        Ok(list_response(
            "implementations",
            &outcome,
            Some("No implementation found at the given position"),
        ))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "../../tests/unit/tools/lsp_tools/lsp_tools_test.rs"]
mod tests;

#[cfg(test)]
mod dot_dir_lsp_tool_tests {
    use super::*;

    #[tokio::test]
    async fn workspace_symbols_tool_reports_partial_truncated_never_not_found_when_code_lives_under_dot_dirs(
    ) {
        for dot_rel in [".venv", ".worktrees", "src/.hidden"] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join(dot_rel)).unwrap();
            if dot_rel == ".venv" {
                std::fs::write(dir.path().join(".venv/pyvenv.cfg"), "home = /usr\n").unwrap();
            }
            std::fs::write(
                dir.path().join(dot_rel).join("only.rs"),
                "pub fn dot_only_symbol() {}\n",
            )
            .unwrap();

            let safety = SafetyConfig {
                allowed_paths: vec![format!("{}/**", dir.path().display())],
                ..SafetyConfig::default()
            };
            let (_diag, ws_tool, _impl_tool) =
                create_extra_lsp_tools(dir.path().to_path_buf(), Some(safety));

            let resp = ws_tool
                .execute(json!({"query": "dot_only_symbol"}))
                .await
                .unwrap();
            assert_ne!(
                resp["status"], "not_found",
                "{dot_rel} must not report confirmed not_found: {resp}"
            );
            assert_eq!(resp["status"], "partial", "{dot_rel}: {resp}");
            assert_eq!(resp["truncated"], true, "{dot_rel}: {resp}");
            assert_eq!(resp["count"], 0, "{dot_rel}: {resp}");
        }
    }

    #[tokio::test]
    async fn location_hover_and_document_symbols_responses_report_partial_on_hits_and_misses_when_walk_incomplete(
    ) {
        let clean_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(clean_dir.path().join("src")).unwrap();
        std::fs::write(clean_dir.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();

        let mut clean_loc_hit = LspQueryOutcome::new(
            vec![crate::lsp::client::Location {
                file: clean_dir
                    .path()
                    .join("src/lib.rs")
                    .to_string_lossy()
                    .into_owned(),
                line: 0,
                column: 0,
            }],
            false,
        );
        mark_truncated_if_workspace_walk_incomplete(clean_dir.path(), &mut clean_loc_hit).await;
        let clean_def_resp = list_response("definitions", &clean_loc_hit, Some("No definition"));
        assert_eq!(clean_def_resp["status"], "ok", "{clean_def_resp}");
        assert!(
            clean_def_resp.get("truncated").is_none(),
            "{clean_def_resp}"
        );

        let mut clean_hover_hit = LspQueryOutcome::new(Some("pub fn ok()".to_string()), false);
        mark_truncated_if_workspace_walk_incomplete(clean_dir.path(), &mut clean_hover_hit).await;
        let clean_hov_resp = hover_response(&clean_hover_hit);
        assert_eq!(clean_hov_resp["status"], "ok", "{clean_hov_resp}");
        assert!(
            clean_hov_resp.get("truncated").is_none(),
            "{clean_hov_resp}"
        );

        // Add pruned `.claude` directory so workspace walk is incomplete:
        // non-empty definition/references/implementation/document_symbols/hover AND empty
        // document_symbols MUST emit `status: "partial", truncated: true` (never `status: "ok"`).
        let inc_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(inc_dir.path().join("src")).unwrap();
        std::fs::write(inc_dir.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::create_dir_all(inc_dir.path().join(".claude")).unwrap();
        std::fs::write(inc_dir.path().join(".claude/secret.rs"), "pub fn s() {}\n").unwrap();

        let mut loc_hit = LspQueryOutcome::new(
            vec![crate::lsp::client::Location {
                file: inc_dir
                    .path()
                    .join("src/lib.rs")
                    .to_string_lossy()
                    .into_owned(),
                line: 0,
                column: 0,
            }],
            false,
        );
        mark_truncated_if_workspace_walk_incomplete(inc_dir.path(), &mut loc_hit).await;
        let def_resp = list_response("definitions", &loc_hit, Some("No definition"));
        assert_eq!(def_resp["status"], "partial", "{def_resp}");
        assert_eq!(def_resp["truncated"], true, "{def_resp}");
        assert_eq!(def_resp["count"], 1, "{def_resp}");

        let mut sym_hit = LspQueryOutcome::new(
            vec![crate::lsp::client::SymbolInfo {
                name: "ok".to_string(),
                kind: "function".to_string(),
                line: 0,
                column: 0,
            }],
            false,
        );
        mark_truncated_if_workspace_walk_incomplete(inc_dir.path(), &mut sym_hit).await;
        let sym_hit_resp = list_response("symbols", &sym_hit, None);
        assert_eq!(sym_hit_resp["status"], "partial", "{sym_hit_resp}");
        assert_eq!(sym_hit_resp["truncated"], true, "{sym_hit_resp}");
        assert_eq!(sym_hit_resp["count"], 1, "{sym_hit_resp}");

        let mut sym_empty =
            LspQueryOutcome::<Vec<crate::lsp::client::SymbolInfo>>::new(vec![], false);
        mark_truncated_if_workspace_walk_incomplete(inc_dir.path(), &mut sym_empty).await;
        let sym_empty_resp = list_response("symbols", &sym_empty, None);
        assert_eq!(sym_empty_resp["status"], "partial", "{sym_empty_resp}");
        assert_eq!(sym_empty_resp["truncated"], true, "{sym_empty_resp}");
        assert_eq!(sym_empty_resp["count"], 0, "{sym_empty_resp}");

        let mut hov_hit = LspQueryOutcome::new(Some("pub fn ok()".to_string()), false);
        mark_truncated_if_workspace_walk_incomplete(inc_dir.path(), &mut hov_hit).await;
        let hov_resp = hover_response(&hov_hit);
        assert_eq!(hov_resp["status"], "partial", "{hov_resp}");
        assert_eq!(hov_resp["truncated"], true, "{hov_resp}");
    }

    #[tokio::test]
    async fn depth_one_gitfile_and_git_symlink_set_partial_status_on_non_empty_list_and_hover_responses(
    ) {
        // 1. Depth-1 `.git` regular file (gitfile) marks non-empty list & hover responses `"partial"`.
        let gf_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(gf_dir.path().join("src")).unwrap();
        std::fs::write(gf_dir.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(gf_dir.path().join(".git"), "gitdir: /tmp/external_wt\n").unwrap();

        let mut gf_loc_hit = LspQueryOutcome::new(
            vec![crate::lsp::client::Location {
                file: gf_dir
                    .path()
                    .join("src/lib.rs")
                    .to_string_lossy()
                    .into_owned(),
                line: 0,
                column: 0,
            }],
            false,
        );
        mark_truncated_if_workspace_walk_incomplete(gf_dir.path(), &mut gf_loc_hit).await;
        assert!(gf_loc_hit.truncated);
        let gf_def_resp = list_response("definitions", &gf_loc_hit, Some("No definition"));
        assert_eq!(gf_def_resp["status"], "partial", "{gf_def_resp}");
        assert_eq!(gf_def_resp["truncated"], true, "{gf_def_resp}");

        let mut gf_hov_hit = LspQueryOutcome::new(Some("pub fn ok()".to_string()), false);
        mark_truncated_if_workspace_walk_incomplete(gf_dir.path(), &mut gf_hov_hit).await;
        assert!(gf_hov_hit.truncated);
        let gf_hov_resp = hover_response(&gf_hov_hit);
        assert_eq!(gf_hov_resp["status"], "partial", "{gf_hov_resp}");
        assert_eq!(gf_hov_resp["truncated"], true, "{gf_hov_resp}");

        // Also verify empty truncated outcomes with `unverified_open` still emit `"status": "partial"`.
        let mut gf_empty_unverified =
            LspQueryOutcome::<Vec<crate::lsp::client::Location>>::new(vec![], false);
        gf_empty_unverified.unverified_open = true;
        gf_empty_unverified.truncated = true;
        let gf_empty_resp =
            list_response("definitions", &gf_empty_unverified, Some("No definition"));
        assert_eq!(gf_empty_resp["status"], "partial", "{gf_empty_resp}");
        assert_eq!(gf_empty_resp["truncated"], true, "{gf_empty_resp}");

        // 2. Depth-1 `.git` symlink marks non-empty list & hover responses `"partial"`.
        #[cfg(unix)]
        {
            let gs_dir = tempfile::tempdir().unwrap();
            let ext_git = tempfile::tempdir().unwrap();
            std::fs::write(ext_git.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
            std::fs::create_dir_all(gs_dir.path().join("src")).unwrap();
            std::fs::write(gs_dir.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
            std::os::unix::fs::symlink(ext_git.path(), gs_dir.path().join(".git")).unwrap();

            let mut gs_loc_hit = LspQueryOutcome::new(
                vec![crate::lsp::client::Location {
                    file: gs_dir
                        .path()
                        .join("src/lib.rs")
                        .to_string_lossy()
                        .into_owned(),
                    line: 0,
                    column: 0,
                }],
                false,
            );
            mark_truncated_if_workspace_walk_incomplete(gs_dir.path(), &mut gs_loc_hit).await;
            assert!(gs_loc_hit.truncated);
            let gs_refs_resp = list_response("references", &gs_loc_hit, None);
            assert_eq!(gs_refs_resp["status"], "partial", "{gs_refs_resp}");
            assert_eq!(gs_refs_resp["truncated"], true, "{gs_refs_resp}");

            let mut gs_hov_hit = LspQueryOutcome::new(Some("pub fn ok()".to_string()), false);
            mark_truncated_if_workspace_walk_incomplete(gs_dir.path(), &mut gs_hov_hit).await;
            let gs_hov_resp = hover_response(&gs_hov_hit);
            assert_eq!(gs_hov_resp["status"], "partial", "{gs_hov_resp}");
            assert_eq!(gs_hov_resp["truncated"], true, "{gs_hov_resp}");
        }
    }

    #[cfg(unix)]
    fn mock_parse_drop_server_candidates(
        file_uri: &str,
        definition_line0: &str,
        definition_line1: &str,
        references_line0: &str,
        hover_line0: &str,
        hover_line1: &str,
    ) -> Vec<(String, Vec<String>)> {
        let script = format!(
            r#"send_msg() {{
  printf 'Content-Length: %d\r\n\r\n%s' "${{#1}}" "$1"
}}
reply() {{
  send_msg "$(printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}' "$1" "$2")"
}}
cr=$(printf '\r')
len=0
while IFS= read -r line; do
  line=${{line%"$cr"}}
  case "$line" in
    Content-Length:*) len=${{line#Content-Length: }} ;;
    "")
      body=$(dd bs=1 count="$len" 2>/dev/null)
      req_id=$(printf '%s' "$body" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      case "$body" in
        *'"method":"initialize"'*)
          reply "$req_id" '{{"capabilities":{{}}}}'
          ;;
        *'"method":"textDocument/didOpen"'*)
          send_msg '{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{file_uri}","diagnostics":[]}}}}'
          ;;
        *'"method":"textDocument/definition"'*)
          case "$body" in
            *'"line":0'*) reply "$req_id" '{definition_line0}' ;;
            *) reply "$req_id" '{definition_line1}' ;;
          esac
          ;;
        *'"method":"textDocument/references"'*)
          reply "$req_id" '{references_line0}'
          ;;
        *'"method":"textDocument/hover"'*)
          case "$body" in
            *'"line":0'*) reply "$req_id" '{hover_line0}' ;;
            *) reply "$req_id" '{hover_line1}' ;;
          esac
          ;;
        *'"method":"shutdown"'*)
          reply "$req_id" 'null'
          exit 0
          ;;
      esac
      ;;
  esac
done"#
        );
        vec![("sh".to_string(), vec!["-c".to_string(), script])]
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lsp_tools_report_partial_status_when_location_or_hover_entries_are_dropped_at_parse_time(
    ) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let rs_file = dir.path().join("src/lib.rs");
        std::fs::write(&rs_file, "pub fn first() {}\npub fn second() {}\n").unwrap();

        let safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", dir.path().display())],
            ..SafetyConfig::default()
        };
        let canonical_rs = std::fs::canonicalize(&rs_file).unwrap();
        let valid_uri = LspClient::file_uri(canonical_rs.to_str().unwrap());
        let raw_uri = LspClient::file_uri(rs_file.to_str().unwrap());

        // Line 0: all location entries / hover parts dropped at parse time -> must be "partial", never "not_found".
        // Line 1: mixed valid + parse-dropped entries -> must be "partial" with truncated=true, never clean "ok".
        let def_all_dropped = r#"[{"uri":"file://evil.host/src/lib.rs","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":5}}},{"uri":"https://example.com/a.rs","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}}}]"#;
        let def_mixed = format!(
            r#"[{{"uri":"{valid_uri}","range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":5}}}}}},{{"uri":"file://evil.host/src/lib.rs","range":{{"start":{{"line":1,"character":0}},"end":{{"line":1,"character":6}}}}}}]"#
        );
        let refs_all_dropped = r#"[{"uri":"file:///missing_range.rs"}]"#;
        let hover_all_dropped = r#"{"contents":[123,{"kind":"markdown"}]}"#;
        let hover_mixed = r#"{"contents":["pub fn second()",42]}"#;

        let client = LspClient::new(dir.path())
            .with_safety_config(safety.clone())
            .with_indexing_wait(std::time::Duration::from_millis(40))
            .with_server_candidates(
                crate::lsp::Language::Rust,
                mock_parse_drop_server_candidates(
                    &raw_uri,
                    def_all_dropped,
                    &def_mixed,
                    refs_all_dropped,
                    hover_all_dropped,
                    hover_mixed,
                ),
            );

        let handle = Arc::new(LspClientHandle::from_client(
            dir.path().to_path_buf(),
            Some(safety),
            client,
        ));
        let def_tool = LspGotoDefinitionTool {
            handle: Arc::clone(&handle),
        };
        let refs_tool = LspFindReferencesTool {
            handle: Arc::clone(&handle),
        };
        let hover_tool = LspHoverTool {
            handle: Arc::clone(&handle),
        };

        let file_str = rs_file.to_str().unwrap();

        let def_empty_resp = def_tool
            .execute(json!({"file": file_str, "line": 0, "column": 7}))
            .await
            .unwrap();
        assert_eq!(def_empty_resp["status"], "partial", "{def_empty_resp}");
        assert_eq!(def_empty_resp["truncated"], true, "{def_empty_resp}");
        assert_eq!(def_empty_resp["count"], 0, "{def_empty_resp}");

        let def_mixed_resp = def_tool
            .execute(json!({"file": file_str, "line": 1, "column": 7}))
            .await
            .unwrap();
        assert_eq!(def_mixed_resp["status"], "partial", "{def_mixed_resp}");
        assert_eq!(def_mixed_resp["truncated"], true, "{def_mixed_resp}");
        assert_eq!(def_mixed_resp["count"], 1, "{def_mixed_resp}");

        let refs_empty_resp = refs_tool
            .execute(json!({"file": file_str, "line": 0, "column": 7}))
            .await
            .unwrap();
        assert_eq!(refs_empty_resp["status"], "partial", "{refs_empty_resp}");
        assert_eq!(refs_empty_resp["truncated"], true, "{refs_empty_resp}");
        assert_eq!(refs_empty_resp["count"], 0, "{refs_empty_resp}");

        let hover_empty_resp = hover_tool
            .execute(json!({"file": file_str, "line": 0, "column": 7}))
            .await
            .unwrap();
        assert_eq!(hover_empty_resp["status"], "partial", "{hover_empty_resp}");
        assert_eq!(hover_empty_resp["truncated"], true, "{hover_empty_resp}");

        let hover_mixed_resp = hover_tool
            .execute(json!({"file": file_str, "line": 1, "column": 7}))
            .await
            .unwrap();
        assert_eq!(hover_mixed_resp["status"], "partial", "{hover_mixed_resp}");
        assert_eq!(hover_mixed_resp["truncated"], true, "{hover_mixed_resp}");
        assert_eq!(
            hover_mixed_resp["hover"], "pub fn second()",
            "{hover_mixed_resp}"
        );

        let _ = handle.shutdown().await;
    }
}
