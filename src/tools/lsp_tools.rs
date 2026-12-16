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
            return partial;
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
        None if outcome.truncated => json!({
            "status": "partial",
            "truncated": true,
            "note": TRUNCATED_RESULTS_NOTE,
            "message": TRUNCATED_RESULTS_NOTE,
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
        let outcome = client
            .goto_definition(&file, args.line, args.column)
            .await?;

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
        let outcome = outcome?;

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
        let outcome = outcome?;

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
        let outcome = outcome?;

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

        let outcome = client.workspace_symbol(&args.query).await?;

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

        let outcome = client
            .goto_implementation(&file, args.line, args.column)
            .await?;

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
