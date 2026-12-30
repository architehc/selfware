//! Minimal self-hosted LSP server for editor integrations.
//!
//! This server provides lightweight workspace navigation for Rust projects
//! using Selfware's local symbol index. It is intentionally small, but it
//! implements enough of the protocol for Zed to activate the extension and
//! offer symbol search, outline, go-to-definition, and hover.

use crate::cognitive::intelligence::{ProjectIntelligence, Symbol, SymbolKind};
use crate::mcp::transport::{read_content_length_message, write_message};
use crate::safety::SafetyChecker;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::io::BufReader;
use tracing::{debug, info};
use url::Url;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Option<Value>,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;

#[derive(Debug, Clone)]
struct OpenDocument {
    language_id: Option<String>,
    text: String,
}

pub struct SelfwareLspServer {
    initial_root: PathBuf,
    root: PathBuf,
    safety_config: crate::config::SafetyConfig,
    safety: SafetyChecker,
    open_documents: std::collections::HashMap<PathBuf, OpenDocument>,
    shutdown_requested: bool,
}

impl Default for SelfwareLspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl SelfwareLspServer {
    pub fn new() -> Self {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let safety_config = crate::config::Config::load(None)
            .map(|c| c.safety)
            .unwrap_or_default();
        Self::with_root_and_safety_config(root, safety_config)
    }

    pub fn with_root_and_safety_config(
        root: PathBuf,
        safety_config: crate::config::SafetyConfig,
    ) -> Self {
        let root = root.canonicalize().unwrap_or(root);
        let safety = SafetyChecker::with_working_dir(&safety_config, root.clone());
        Self {
            initial_root: root.clone(),
            root,
            safety_config,
            safety,
            open_documents: std::collections::HashMap::new(),
            shutdown_requested: false,
        }
    }

    fn validate_workspace_path(
        &self,
        raw_path: &Path,
    ) -> std::result::Result<PathBuf, JsonRpcError> {
        let root_canonical = self
            .root
            .canonicalize()
            .map_err(|e| internal_error(&format!("Cannot canonicalize workspace root: {}", e)))?;
        if crate::safety::source_context::path_contains_private_discovery_state(&self.root)
            || crate::safety::source_context::path_contains_private_discovery_state(&root_canonical)
        {
            return Err(invalid_params(
                "Access denied: workspace root is not permitted",
            ));
        }

        let resolved_input = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else {
            root_canonical.join(raw_path)
        };
        if crate::safety::source_context::path_contains_private_discovery_state(raw_path)
            || crate::safety::source_context::path_contains_private_discovery_state(&resolved_input)
            || self.safety.is_path_denied(raw_path)
            || self.safety.is_path_denied(&resolved_input)
        {
            return Err(invalid_params("Access denied: path is not permitted"));
        }

        let canonical = resolved_input.canonicalize().map_err(|e| {
            invalid_params(&format!(
                "Cannot resolve file path '{}': {}",
                raw_path.display(),
                e
            ))
        })?;
        if !canonical.starts_with(&root_canonical) {
            return Err(invalid_params("File URI escapes workspace root"));
        }
        if crate::safety::source_context::path_contains_private_discovery_state(&canonical)
            || self.safety.is_path_denied(&canonical)
        {
            return Err(invalid_params("Access denied: path is not permitted"));
        }

        let validator = crate::safety::path_validator::PathValidator::new(
            &self.safety_config,
            root_canonical.clone(),
        );
        if let Ok(rel) = canonical.strip_prefix(&root_canonical) {
            if crate::safety::source_context::path_contains_private_discovery_state(rel)
                || self.safety.is_path_denied(rel)
                || validator.validate(&rel.to_string_lossy()).is_err()
            {
                return Err(invalid_params("Access denied: path is not permitted"));
            }
        }
        validator
            .validate(&canonical.to_string_lossy())
            .map_err(|_| invalid_params("Access denied: path is not permitted"))?;
        Ok(canonical)
    }

    fn resolve_validated_uri(&self, uri: &str) -> std::result::Result<PathBuf, JsonRpcError> {
        let raw_path = uri_to_path(uri).ok_or_else(|| invalid_params("Invalid file URI"))?;
        let canonical = self.validate_workspace_path(&raw_path)?;
        if !crate::safety::source_context::broad_discovery_file_is_safe(&raw_path) {
            return Err(invalid_params("Access denied: path is not permitted"));
        }
        Ok(canonical)
    }

    fn read_validated_uri(
        &self,
        uri: &str,
    ) -> std::result::Result<(PathBuf, String), JsonRpcError> {
        let raw_path = uri_to_path(uri).ok_or_else(|| invalid_params("Invalid file URI"))?;
        let canonical = self.validate_workspace_path(&raw_path)?;
        let root_canonical = self
            .root
            .canonicalize()
            .map_err(|e| internal_error(&format!("Cannot canonicalize workspace root: {}", e)))?;

        // Open with O_NOFOLLOW + regular-file + nlink == 1 verification, then
        // re-validate the opened descriptor's real path before reading from it.
        let file = crate::safety::source_context::open_broad_discovery_regular(&raw_path)
            .map_err(|_| invalid_params("Access denied: path is not permitted"))?;

        #[cfg(any(unix, windows))]
        {
            let real_path = crate::safety::path_validator::fd_real_path(&file, &canonical)
                .map_err(|_| invalid_params("Access denied: path is not permitted"))?;
            if !real_path.starts_with(&root_canonical) {
                return Err(invalid_params("File URI escapes workspace root"));
            }
            let real_rel = real_path
                .strip_prefix(&root_canonical)
                .unwrap_or(&real_path);
            let validator = crate::safety::path_validator::PathValidator::new(
                &self.safety_config,
                root_canonical,
            );
            if crate::safety::source_context::path_contains_private_discovery_state(real_rel)
                || crate::safety::source_context::path_contains_private_discovery_state(&real_path)
                || self.safety.is_path_denied(real_rel)
                || self.safety.is_path_denied(&real_path)
                || validator.validate(&real_rel.to_string_lossy()).is_err()
                || validator.validate(&real_path.to_string_lossy()).is_err()
            {
                return Err(invalid_params("Access denied: path is not permitted"));
            }
        }

        let content = crate::tools::file::read_handle_to_string_capped(
            file,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .with_context(|| format!("failed to read '{}'", canonical.display()))
        .map_err(|err| internal_error(&err.to_string()))?;
        Ok((canonical, content))
    }

    fn is_trusted_symbol_file(&self, file: &Path) -> bool {
        let resolved = if file.is_absolute() {
            file.to_path_buf()
        } else {
            self.root.join(file)
        };
        if !crate::safety::source_context::broad_discovery_file_is_safe(&resolved) {
            return false;
        }
        self.validate_workspace_path(&resolved).is_ok()
    }

    async fn handle_request(&mut self, request: JsonRpcRequest) -> Option<JsonRpcResponse> {
        if request.jsonrpc != "2.0" {
            return request.id.map(|id| JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: INVALID_REQUEST,
                    message: "Unsupported jsonrpc version".to_string(),
                    data: None,
                }),
            });
        }

        let id = match request.id.clone() {
            Some(id) => id,
            None => {
                self.handle_notification(&request).await;
                return None;
            }
        };

        let response = match request.method.as_str() {
            "initialize" => self.initialize(request.params.as_ref()),
            "shutdown" => {
                self.shutdown_requested = true;
                Ok(Value::Null)
            }
            "textDocument/documentSymbol" => self.document_symbols(request.params.as_ref()),
            "workspace/symbol" => self.workspace_symbols(request.params.as_ref()),
            "textDocument/definition" => self.definition(request.params.as_ref()),
            "textDocument/hover" => self.hover(request.params.as_ref()),
            method => Err(JsonRpcError {
                code: METHOD_NOT_FOUND,
                message: format!("Method not found: {method}"),
                data: None,
            }),
        };

        match response {
            Ok(result) => Some(JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(result),
                error: None,
            }),
            Err(error) => Some(JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(error),
            }),
        }
    }

    async fn handle_notification(&mut self, request: &JsonRpcRequest) {
        match request.method.as_str() {
            "initialized" => {
                info!("LSP client initialized for {}", self.root.display());
            }
            "exit" => {
                self.shutdown_requested = true;
            }
            "textDocument/didOpen" => {
                if let Some(doc) = request.params.as_ref().and_then(|p| p.get("textDocument")) {
                    if let (Some(uri), Some(text)) = (
                        doc.get("uri").and_then(Value::as_str),
                        doc.get("text").and_then(Value::as_str),
                    ) {
                        if let Ok(path) = self.resolve_validated_uri(uri) {
                            let language_id = doc
                                .get("languageId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            self.open_documents.insert(
                                path,
                                OpenDocument {
                                    language_id,
                                    text: text.to_string(),
                                },
                            );
                        }
                    }
                }
            }
            "textDocument/didChange" => {
                if let Some(params) = request.params.as_ref() {
                    let uri = params
                        .get("textDocument")
                        .and_then(|d| d.get("uri"))
                        .and_then(Value::as_str);
                    let new_text = params
                        .get("contentChanges")
                        .and_then(Value::as_array)
                        .and_then(|changes| changes.last())
                        .and_then(|change| change.get("text"))
                        .and_then(Value::as_str);
                    if let (Some(uri), Some(text)) = (uri, new_text) {
                        if let Ok(path) = self.resolve_validated_uri(uri) {
                            let entry = self.open_documents.entry(path).or_insert(OpenDocument {
                                language_id: None,
                                text: String::new(),
                            });
                            entry.text = text.to_string();
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = request
                    .params
                    .as_ref()
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|d| d.get("uri"))
                    .and_then(Value::as_str)
                {
                    if let Some(raw_path) = uri_to_path(uri) {
                        let canonical = raw_path.canonicalize().unwrap_or(raw_path);
                        self.open_documents.remove(&canonical);
                    }
                }
            }
            "workspace/didChangeConfiguration" => {}
            method => {
                debug!("Ignoring LSP notification: {}", method);
            }
        }
    }

    fn initialize(&mut self, params: Option<&Value>) -> std::result::Result<Value, JsonRpcError> {
        if let Some(raw_uri) = extract_root_uri(params) {
            let requested_root =
                uri_to_path(raw_uri).ok_or_else(|| invalid_params("Invalid workspace root URI"))?;
            if crate::safety::source_context::discovery_root_is_private(&requested_root)
                || self.safety.is_path_denied(&requested_root)
            {
                return Err(invalid_params(
                    "Access denied: workspace root is not permitted",
                ));
            }
            let canon = requested_root.canonicalize().map_err(|e| {
                invalid_params(&format!(
                    "Cannot resolve workspace root '{}': {}",
                    raw_uri, e
                ))
            })?;
            if !canon.is_dir() {
                return Err(invalid_params("Workspace root is not a directory"));
            }
            if crate::safety::source_context::discovery_root_is_private(&canon)
                || self.safety.is_path_denied(&canon)
            {
                return Err(invalid_params(
                    "Access denied: workspace root is not permitted",
                ));
            }
            let initial_root_canon = self.initial_root.canonicalize().map_err(|e| {
                internal_error(&format!("Cannot canonicalize initial server root: {}", e))
            })?;
            if !canon.starts_with(&initial_root_canon) {
                return Err(invalid_params(
                    "Access denied: workspace root escapes server root",
                ));
            }
            let validator = crate::safety::path_validator::PathValidator::new(
                &self.safety_config,
                initial_root_canon.clone(),
            );
            let allowed = if validator.validate(&canon.to_string_lossy()).is_ok() {
                true
            } else if canon == initial_root_canon {
                // `./**` allows every entry under the initial root without matching
                // the bare root directory itself; probe a child path under it.
                validator
                    .validate(&canon.join("_").to_string_lossy())
                    .is_ok()
            } else {
                false
            };
            if !allowed {
                return Err(invalid_params(
                    "Access denied: workspace root is outside allowed paths",
                ));
            }
            if let Ok(rel) = canon.strip_prefix(&initial_root_canon) {
                if !rel.as_os_str().is_empty()
                    && (crate::safety::source_context::path_contains_private_discovery_state(rel)
                        || self.safety.is_path_denied(rel)
                        || validator.validate(&rel.to_string_lossy()).is_err())
                {
                    return Err(invalid_params(
                        "Access denied: workspace root is not permitted",
                    ));
                }
            }
            if self.root != canon {
                self.open_documents.clear();
            }
            self.safety = SafetyChecker::with_working_dir(&self.safety_config, canon.clone());
            self.root = canon;
        }

        Ok(serde_json::json!({
            "capabilities": {
                "textDocumentSync": 1,
                "documentSymbolProvider": true,
                "workspaceSymbolProvider": true,
                "definitionProvider": true,
                "hoverProvider": true
            },
            "serverInfo": {
                "name": "selfware",
                "version": env!("CARGO_PKG_VERSION")
            }
        }))
    }

    fn document_symbols(&self, params: Option<&Value>) -> std::result::Result<Value, JsonRpcError> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Err(invalid_params("Missing textDocument.uri"));
        };

        let path = self.resolve_validated_uri(uri)?;
        let is_rust_path = path.extension().and_then(|e| e.to_str()) == Some("rs");

        if let Some(open_doc) = self.open_documents.get(&path) {
            let is_rust_doc = open_doc.language_id.as_deref() == Some("rust") || is_rust_path;
            if !is_rust_doc {
                return Err(invalid_params(
                    "Document symbol indexing is only supported for Rust (.rs) files",
                ));
            }
            let completeness = self.load_intelligence()?.completeness();
            let walk_omitted = completeness.walk_errors > 0 || completeness.skipped_files > 0;
            let (parsed, partial) =
                ProjectIntelligence::extract_rust_symbols_checked(&path, &open_doc.text);
            if parsed.is_empty() && (partial || walk_omitted) {
                return Err(incomplete_symbol_index_error(
                    "Document symbol outline is incomplete due to workspace omissions or unparsed declarations",
                    completeness.is_incomplete(),
                    true,
                    partial,
                ));
            }
            let result = parsed
                .iter()
                .map(|symbol| {
                    let mut val = document_symbol_value(symbol);
                    if partial || walk_omitted {
                        val["data"] = serde_json::json!({
                            "partial": partial,
                            "truncated": true,
                            "incomplete_index": completeness.is_incomplete(),
                        });
                    }
                    val
                })
                .collect::<Vec<_>>();
            return Ok(Value::Array(result));
        }

        if !is_rust_path {
            return Err(invalid_params(
                "Document symbol indexing is only supported for Rust (.rs) files",
            ));
        }

        let intelligence = self.load_intelligence()?;
        let completeness = intelligence.completeness();
        let walk_omitted = completeness.walk_errors > 0 || completeness.skipped_files > 0;
        let symbols = intelligence
            .symbols()
            .read()
            .map_err(|_| internal_error("Failed to acquire symbol index"))?;

        if !symbols.is_file_indexed(&path) {
            return Err(incomplete_symbol_index_error(
                "Document is not covered by the workspace symbol index",
                completeness.is_incomplete(),
                false,
                false,
            ));
        }
        let partial = symbols.is_file_partial(&path);

        let result = symbols
            .in_file(&path)
            .map(|items| {
                items
                    .iter()
                    .map(|symbol| {
                        let mut val = document_symbol_value(symbol);
                        if partial || walk_omitted {
                            val["data"] = serde_json::json!({
                                "partial": partial,
                                "truncated": true,
                                "incomplete_index": completeness.is_incomplete(),
                            });
                        }
                        val
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if result.is_empty() && (partial || walk_omitted) {
            return Err(incomplete_symbol_index_error(
                "Document symbol outline is incomplete due to workspace omissions or unparsed declarations",
                completeness.is_incomplete(),
                true,
                partial,
            ));
        }

        Ok(Value::Array(result))
    }

    fn workspace_symbols(
        &self,
        params: Option<&Value>,
    ) -> std::result::Result<Value, JsonRpcError> {
        const WORKSPACE_SYMBOL_LIMIT: usize = 100;
        let query = params
            .and_then(|p| p.get("query"))
            .and_then(Value::as_str)
            .unwrap_or("");

        let intelligence = self.load_intelligence()?;
        let completeness = intelligence.completeness();
        let (matched, total_matches, raw_matches, filtered_out, search_truncated) = intelligence
            .search_symbols_with_limit(query, WORKSPACE_SYMBOL_LIMIT, |symbol| {
                self.is_trusted_symbol_file(&symbol.file)
            });
        let mut omitted_unrepresentable = 0usize;
        let mut results = Vec::with_capacity(matched.len());
        for symbol in &matched {
            if let Some(val) = workspace_symbol_value(symbol) {
                results.push(val);
            } else {
                omitted_unrepresentable = omitted_unrepresentable.saturating_add(1);
            }
        }
        let incomplete_index = completeness.is_incomplete() || omitted_unrepresentable > 0;
        let truncated = search_truncated || incomplete_index;
        let effective_total = total_matches.saturating_sub(omitted_unrepresentable);
        let effective_filtered_out = filtered_out.saturating_add(omitted_unrepresentable);
        if results.is_empty() && truncated {
            return Ok(serde_json::json!({
                "items": [],
                "symbols": [],
                "truncated": true,
                "total_matches": effective_total,
                "raw_matches": raw_matches,
                "pre_filter_matches": raw_matches,
                "filtered_out": effective_filtered_out,
                "incomplete_index": incomplete_index,
                "unsupported_symbol_files": completeness.unsupported_symbol_files,
            }));
        }
        if truncated {
            for val in &mut results {
                val["data"] = serde_json::json!({
                    "truncated": true,
                    "total_matches": effective_total,
                    "raw_matches": raw_matches,
                    "pre_filter_matches": raw_matches,
                    "filtered_out": effective_filtered_out,
                    "incomplete_index": incomplete_index,
                    "unsupported_symbol_files": completeness.unsupported_symbol_files,
                });
            }
        }

        Ok(Value::Array(results))
    }

    fn check_open_document_partial(&self, path: &Path) -> Option<bool> {
        self.open_documents.get(path).map(|open_doc| {
            let is_rust_doc = open_doc.language_id.as_deref() == Some("rust")
                || path.extension().and_then(|e| e.to_str()) == Some("rs");
            if is_rust_doc {
                ProjectIntelligence::extract_rust_symbols_checked(path, &open_doc.text).1
            } else {
                true
            }
        })
    }

    fn definition(&self, params: Option<&Value>) -> std::result::Result<Value, JsonRpcError> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Err(invalid_params("Missing textDocument.uri"));
        };

        let (path, content) = self.read_validated_uri(uri)?;
        let position = params
            .and_then(|p| p.get("position"))
            .ok_or_else(|| invalid_params("Missing position"))?;
        let line = position.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
        let character = position
            .get("character")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;

        let open_partial = self.check_open_document_partial(&path);
        let intelligence = self.load_intelligence()?;
        let completeness = intelligence.completeness();
        let symbols = intelligence
            .symbols()
            .read()
            .map_err(|_| internal_error("Failed to acquire symbol index"))?;
        let file_indexed = symbols.is_file_indexed(&path);
        let file_partial = symbols.is_file_partial(&path) || open_partial.unwrap_or(false);
        let index_incomplete = completeness.is_incomplete() || !file_indexed || file_partial;

        let Some(token) = extract_token_at(&content, line, character) else {
            if index_incomplete {
                return Err(incomplete_symbol_index_error(
                    "Definition lookup missed on an incomplete workspace or document symbol index",
                    completeness.is_incomplete(),
                    file_indexed,
                    file_partial,
                ));
            }
            return Ok(Value::Null);
        };

        let resolution = match symbols.get(&token) {
            Some(matches) => {
                resolve_symbol_for_file(matches, &path, |f| self.is_trusted_symbol_file(f))
            }
            None => SymbolResolution::NotFound,
        };
        let attach_incomplete_metadata = |loc: &mut Value| {
            if index_incomplete {
                loc["incomplete_index"] = Value::Bool(completeness.is_incomplete());
                loc["truncated"] = Value::Bool(true);
                loc["data"] = serde_json::json!({
                    "truncated": true,
                    "incomplete_index": completeness.is_incomplete(),
                    "file_indexed": file_indexed,
                    "file_partial": file_partial,
                });
            }
        };
        match resolution {
            SymbolResolution::Single(symbol) => {
                let Some(mut loc) = location_value(symbol) else {
                    return Err(incomplete_symbol_index_error(
                        "Definition target cannot be represented as a valid UTF-8 file URI",
                        true,
                        file_indexed,
                        file_partial,
                    ));
                };
                attach_incomplete_metadata(&mut loc);
                return Ok(loc);
            }
            SymbolResolution::Ambiguous(candidates) => {
                let mut locs = Vec::with_capacity(candidates.len());
                for symbol in candidates {
                    let Some(mut loc) = location_value(symbol) else {
                        return Err(incomplete_symbol_index_error(
                            "Definition target cannot be represented as a valid UTF-8 file URI",
                            true,
                            file_indexed,
                            file_partial,
                        ));
                    };
                    attach_incomplete_metadata(&mut loc);
                    locs.push(loc);
                }
                return Ok(Value::Array(locs));
            }
            SymbolResolution::TrustFiltered {
                raw_matches,
                filtered_out,
            } => {
                return Err(trust_filtered_symbol_error(
                    "Definition",
                    completeness.is_incomplete(),
                    file_indexed,
                    file_partial,
                    raw_matches,
                    filtered_out,
                ));
            }
            SymbolResolution::NotFound => {}
        }

        if index_incomplete {
            return Err(incomplete_symbol_index_error(
                "Definition lookup missed on an incomplete workspace or document symbol index",
                completeness.is_incomplete(),
                file_indexed,
                file_partial,
            ));
        }

        Ok(Value::Null)
    }

    fn hover(&self, params: Option<&Value>) -> std::result::Result<Value, JsonRpcError> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Err(invalid_params("Missing textDocument.uri"));
        };

        let (path, content) = self.read_validated_uri(uri)?;
        let position = params
            .and_then(|p| p.get("position"))
            .ok_or_else(|| invalid_params("Missing position"))?;
        let line = position.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
        let character = position
            .get("character")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;

        let open_partial = self.check_open_document_partial(&path);
        let intelligence = self.load_intelligence()?;
        let completeness = intelligence.completeness();
        let symbols = intelligence
            .symbols()
            .read()
            .map_err(|_| internal_error("Failed to acquire symbol index"))?;
        let file_indexed = symbols.is_file_indexed(&path);
        let file_partial = symbols.is_file_partial(&path) || open_partial.unwrap_or(false);
        let index_incomplete = completeness.is_incomplete() || !file_indexed || file_partial;

        let Some(token) = extract_token_at(&content, line, character) else {
            if index_incomplete {
                return Err(incomplete_symbol_index_error(
                    "Hover lookup missed on an incomplete workspace or document symbol index",
                    completeness.is_incomplete(),
                    file_indexed,
                    file_partial,
                ));
            }
            return Ok(Value::Null);
        };

        let resolution = match symbols.get(&token) {
            Some(items) => {
                resolve_symbol_for_file(items, &path, |f| self.is_trusted_symbol_file(f))
            }
            None => SymbolResolution::NotFound,
        };
        let symbol = match resolution {
            SymbolResolution::Single(symbol) => symbol,
            SymbolResolution::TrustFiltered {
                raw_matches,
                filtered_out,
            } => {
                return Err(trust_filtered_symbol_error(
                    "Hover",
                    completeness.is_incomplete(),
                    file_indexed,
                    file_partial,
                    raw_matches,
                    filtered_out,
                ));
            }
            SymbolResolution::Ambiguous(candidates) => {
                let distinct_files = candidates
                    .iter()
                    .map(|s| &s.file)
                    .collect::<std::collections::HashSet<_>>()
                    .len();
                return Err(ambiguous_hover_symbol_error(
                    completeness.is_incomplete(),
                    file_indexed,
                    file_partial,
                    candidates.len(),
                    distinct_files,
                ));
            }
            SymbolResolution::NotFound => {
                if index_incomplete {
                    return Err(incomplete_symbol_index_error(
                        "Hover lookup missed on an incomplete workspace or document symbol index",
                        completeness.is_incomplete(),
                        file_indexed,
                        file_partial,
                    ));
                }
                return Ok(Value::Null);
            }
        };

        let Some(file_str) = symbol
            .file
            .to_str()
            .filter(|_| path_to_uri(&symbol.file).is_some())
        else {
            return Err(incomplete_symbol_index_error(
                "Hover target cannot be represented as a valid UTF-8 file URI",
                true,
                file_indexed,
                file_partial,
            ));
        };

        let body = format!(
            "```rust\n{}\n```\n{}:{}",
            symbol.signature, file_str, symbol.line
        );

        let mut resp = serde_json::json!({
            "contents": {
                "kind": "markdown",
                "value": body
            },
            "range": symbol_range(symbol)
        });
        if index_incomplete {
            resp["incomplete_index"] = Value::Bool(completeness.is_incomplete());
            resp["truncated"] = Value::Bool(true);
            resp["data"] = serde_json::json!({
                "truncated": true,
                "incomplete_index": completeness.is_incomplete(),
                "file_indexed": file_indexed,
                "file_partial": file_partial,
            });
        }

        Ok(resp)
    }

    fn load_intelligence(&self) -> std::result::Result<ProjectIntelligence, JsonRpcError> {
        let mut intelligence = ProjectIntelligence::new(self.root.clone());
        intelligence
            .refresh()
            .map_err(|err| internal_error(&format!("Failed to index workspace: {}", err)))?;
        Ok(intelligence)
    }
}

pub async fn run_lsp_server() -> Result<()> {
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin);
    let mut server = SelfwareLspServer::new();

    loop {
        let Some(message) = read_content_length_message(&mut reader).await? else {
            break;
        };

        let request: JsonRpcRequest = match serde_json::from_str(&message) {
            Ok(request) => request,
            Err(error) => {
                let response = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: PARSE_ERROR,
                        message: format!("Invalid JSON: {}", error),
                        data: None,
                    }),
                };
                write_message(&mut stdout, &serde_json::to_string(&response)?).await?;
                continue;
            }
        };

        if let Some(response) = server.handle_request(request).await {
            write_message(&mut stdout, &serde_json::to_string(&response)?).await?;
        }

        if server.shutdown_requested {
            break;
        }
    }

    Ok(())
}

fn extract_root_uri(params: Option<&Value>) -> Option<&str> {
    params.and_then(|p| {
        p.get("workspaceFolders")
            .and_then(Value::as_array)
            .and_then(|folders| folders.first())
            .and_then(|folder| folder.get("uri"))
            .and_then(Value::as_str)
            .or_else(|| p.get("rootUri").and_then(Value::as_str))
    })
}

#[cfg_attr(any(not(test), target_os = "windows"), allow(dead_code))]
fn extract_root(params: Option<&Value>) -> Option<PathBuf> {
    extract_root_uri(params).and_then(uri_to_path)
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let url = Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    if let Some(host) = url.host_str() {
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
    }
    url.to_file_path().ok()
}

fn path_to_uri(path: &Path) -> Option<String> {
    path.to_str()?;
    Url::from_file_path(path).ok().map(|url| url.to_string())
}

enum SymbolResolution<'a> {
    NotFound,
    TrustFiltered {
        raw_matches: usize,
        filtered_out: usize,
    },
    Single(&'a Symbol),
    Ambiguous(Vec<&'a Symbol>),
}

fn resolve_symbol_for_file<'a>(
    matches: &'a [Symbol],
    current_file: &Path,
    is_trusted: impl Fn(&Path) -> bool,
) -> SymbolResolution<'a> {
    let raw_matches = matches.len();
    if raw_matches == 0 {
        return SymbolResolution::NotFound;
    }
    let mut trusted: Vec<&'a Symbol> = matches
        .iter()
        .filter(|symbol| is_trusted(&symbol.file))
        .collect();
    let filtered_out = raw_matches.saturating_sub(trusted.len());
    if filtered_out > 0 {
        return SymbolResolution::TrustFiltered {
            raw_matches,
            filtered_out,
        };
    }
    let same_file: Vec<&'a Symbol> = trusted
        .iter()
        .copied()
        .filter(|symbol| {
            symbol.file == current_file
                || symbol.file.canonicalize().ok().as_deref() == Some(current_file)
        })
        .collect();
    if same_file.len() == 1 {
        return SymbolResolution::Single(same_file[0]);
    }
    if trusted.len() == 1 {
        SymbolResolution::Single(trusted[0])
    } else {
        trusted.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.column.cmp(&b.column))
        });
        SymbolResolution::Ambiguous(trusted)
    }
}

fn utf16_col_to_char_index(line_chars: &[char], utf16_col: usize) -> usize {
    let mut seen_utf16 = 0usize;
    for (idx, ch) in line_chars.iter().enumerate() {
        if seen_utf16 >= utf16_col {
            return idx;
        }
        seen_utf16 += ch.len_utf16();
    }
    line_chars.len().saturating_sub(1)
}

fn extract_token_at(content: &str, line: usize, character: usize) -> Option<String> {
    let line_content = content.lines().nth(line)?;
    let line_chars = line_content.chars().collect::<Vec<_>>();

    if line_chars.is_empty() {
        return None;
    }

    let clamped = utf16_col_to_char_index(&line_chars, character);
    let mut start = clamped;
    let mut end = clamped;

    if !is_identifier_char(*line_chars.get(clamped)?) {
        if clamped > 0 && is_identifier_char(line_chars[clamped - 1]) {
            start = clamped - 1;
            end = clamped - 1;
        } else {
            return None;
        }
    }

    while start > 0 && is_identifier_char(line_chars[start - 1]) {
        start -= 1;
    }
    while end + 1 < line_chars.len() && is_identifier_char(line_chars[end + 1]) {
        end += 1;
    }

    Some(line_chars[start..=end].iter().collect())
}

fn is_identifier_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn document_symbol_value(symbol: &Symbol) -> Value {
    serde_json::json!({
        "name": symbol.name,
        "detail": symbol.signature,
        "kind": symbol_kind_number(&symbol.kind),
        "range": symbol_range(symbol),
        "selectionRange": symbol_range(symbol),
        "children": []
    })
}

fn workspace_symbol_value(symbol: &Symbol) -> Option<Value> {
    let location = location_value(symbol)?;
    Some(serde_json::json!({
        "name": symbol.name,
        "kind": symbol_kind_number(&symbol.kind),
        "location": location,
        "containerName": symbol.parent
    }))
}

fn location_value(symbol: &Symbol) -> Option<Value> {
    let uri = path_to_uri(&symbol.file)?;
    Some(serde_json::json!({
        "uri": uri,
        "range": symbol_range(symbol)
    }))
}

fn symbol_range(symbol: &Symbol) -> Value {
    let line = symbol.line.saturating_sub(1) as u64;
    // Compute the real column span from the symbol's 1-indexed column and
    // the UTF-16 code-unit length of its name (LSP Position.character uses
    // UTF-16 code units, not UTF-8 bytes).
    let start_char = symbol.column.saturating_sub(1) as u64;
    let end_char = start_char + symbol.name.encode_utf16().count() as u64;
    serde_json::json!({
        "start": { "line": line, "character": start_char },
        "end": { "line": line, "character": end_char }
    })
}

fn symbol_kind_number(kind: &SymbolKind) -> u32 {
    match kind {
        SymbolKind::Function => 12,
        SymbolKind::Struct => 23,
        SymbolKind::Enum => 10,
        SymbolKind::Trait => 11,
        SymbolKind::Impl => 2,
        SymbolKind::Const | SymbolKind::Static => 14,
        SymbolKind::Type => 26,
        SymbolKind::Macro => 25,
        SymbolKind::Module => 2,
    }
}

fn invalid_params(message: &str) -> JsonRpcError {
    JsonRpcError {
        code: -32602,
        message: message.to_string(),
        data: None,
    }
}

fn internal_error(message: &str) -> JsonRpcError {
    JsonRpcError {
        code: INTERNAL_ERROR,
        message: message.to_string(),
        data: None,
    }
}

fn incomplete_symbol_index_error(
    message: &str,
    incomplete_index: bool,
    file_indexed: bool,
    file_partial: bool,
) -> JsonRpcError {
    JsonRpcError {
        code: INTERNAL_ERROR,
        message: message.to_string(),
        data: Some(serde_json::json!({
            "truncated": true,
            "incomplete": true,
            "partial": true,
            "incomplete_index": incomplete_index,
            "file_indexed": file_indexed,
            "file_partial": file_partial,
        })),
    }
}

fn trust_filtered_symbol_error(
    operation: &str,
    incomplete_index: bool,
    file_indexed: bool,
    file_partial: bool,
    raw_matches: usize,
    filtered_out: usize,
) -> JsonRpcError {
    JsonRpcError {
        code: INTERNAL_ERROR,
        message: format!(
            "{operation} lookup omitted {filtered_out} of {raw_matches} trust-filtered candidate(s)"
        ),
        data: Some(serde_json::json!({
            "truncated": true,
            "incomplete": true,
            "partial": true,
            "incomplete_index": incomplete_index,
            "file_indexed": file_indexed,
            "file_partial": file_partial,
            "trust_filtered": true,
            "raw_matches": raw_matches,
            "filtered_out": filtered_out,
        })),
    }
}

fn ambiguous_hover_symbol_error(
    incomplete_index: bool,
    file_indexed: bool,
    file_partial: bool,
    candidate_count: usize,
    file_count: usize,
) -> JsonRpcError {
    JsonRpcError {
        code: INTERNAL_ERROR,
        message: format!(
            "Hover lookup matched {candidate_count} ambiguous definitions across {file_count} files"
        ),
        data: Some(serde_json::json!({
            "truncated": true,
            "incomplete": true,
            "partial": true,
            "incomplete_index": incomplete_index,
            "file_indexed": file_indexed,
            "file_partial": file_partial,
            "ambiguous": true,
            "candidate_count": candidate_count,
            "file_count": file_count,
        })),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/lsp/server/server_test.rs"]
mod tests;

#[cfg(test)]
mod slice5_server_tests {
    use super::*;

    #[tokio::test]
    async fn did_open_buffer_is_used_for_document_symbols_and_non_rust_errors() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        let rust_file = root.join("src/lib.rs");
        let py_file = root.join("src/script.py");
        std::fs::write(&rust_file, "// empty on disk\n").unwrap();
        std::fs::write(&py_file, "def greet():\n    pass\n").unwrap();

        let mut server = SelfwareLspServer::with_root_and_safety_config(
            root.to_path_buf(),
            crate::config::SafetyConfig::default(),
        );
        let rust_uri = Url::from_file_path(&rust_file).unwrap().to_string();
        let py_uri = Url::from_file_path(&py_file).unwrap().to_string();

        // Opened buffer has unsaved symbol `live_symbol`; server must parse it from memory.
        server
            .handle_request(JsonRpcRequest {
                jsonrpc: "2.0".into(),
                id: None,
                method: "textDocument/didOpen".into(),
                params: Some(serde_json::json!({
                    "textDocument": {
                        "uri": rust_uri,
                        "languageId": "rust",
                        "version": 1,
                        "text": "pub fn live_symbol() {}\n"
                    }
                })),
            })
            .await;

        let syms = server
            .document_symbols(Some(&serde_json::json!({
                "textDocument": { "uri": rust_uri }
            })))
            .expect("document_symbols for opened .rs");
        let arr = syms.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "live_symbol");

        // Non-Rust file must return an error rather than a false empty array.
        let err = server
            .document_symbols(Some(&serde_json::json!({
                "textDocument": { "uri": py_uri }
            })))
            .expect_err("non-Rust file must not return Ok([])");
        assert!(err.message.contains("Rust"), "unexpected error: {err:?}");
    }

    #[test]
    fn workspace_symbols_marks_truncation_past_100_matches() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        let mut src = String::new();
        for i in 0..105 {
            src.push_str(&format!("pub fn repeated_target_{i:03}() {{}}\n"));
        }
        std::fs::write(root.join("src/many.rs"), src).unwrap();

        let server = SelfwareLspServer::with_root_and_safety_config(
            root.to_path_buf(),
            crate::config::SafetyConfig::default(),
        );
        let ws = server
            .workspace_symbols(Some(&serde_json::json!({ "query": "repeated_target" })))
            .expect("workspace_symbols");
        let arr = ws.as_array().unwrap();
        assert_eq!(arr.len(), 100);
        assert_eq!(arr[0]["data"]["truncated"], true);
        assert_eq!(arr[0]["data"]["total_matches"], 105);
        assert_eq!(arr[0]["data"]["raw_matches"], 105);
        assert_eq!(arr[0]["data"]["pre_filter_matches"], 105);
        assert_eq!(arr[0]["data"]["filtered_out"], 0);
    }

    #[test]
    fn workspace_symbols_surfaces_raw_matches_and_filtered_out_counts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/public.rs"),
            "pub fn widget_public() {}\npub fn alpha_helper() {}\npub fn beta_helper() {}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/secret.rs"),
            "pub fn widget_secret_a() {}\npub fn widget_secret_b() {}\n",
        )
        .unwrap();

        let mut safety = crate::config::SafetyConfig::default();
        safety.denied_paths.push("src/secret.rs".to_string());
        let server = SelfwareLspServer::with_root_and_safety_config(root.to_path_buf(), safety);

        let ws = server
            .workspace_symbols(Some(&serde_json::json!({ "query": "widget" })))
            .expect("workspace_symbols");
        let arr = ws.as_array().expect("array with 1 kept hit");
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["data"]["truncated"], true);
        assert_eq!(arr[0]["data"]["total_matches"], 1);
        assert_eq!(arr[0]["data"]["raw_matches"], 3);
        assert_eq!(arr[0]["data"]["pre_filter_matches"], 3);
        assert_eq!(arr[0]["data"]["filtered_out"], 2);

        let all_filtered = server
            .workspace_symbols(Some(&serde_json::json!({ "query": "secret" })))
            .expect("workspace_symbols all filtered");
        assert_eq!(all_filtered["truncated"], true);
        assert_eq!(all_filtered["total_matches"], 0);
        assert_eq!(all_filtered["raw_matches"], 2);
        assert_eq!(all_filtered["pre_filter_matches"], 2);
        assert_eq!(all_filtered["filtered_out"], 2);
    }

    #[test]
    fn definition_and_hover_return_incomplete_error_on_partial_or_unindexed_miss_and_null_when_complete(
    ) {
        // 1. Complete index + indexed complete Rust file -> missing symbol returns Ok(Value::Null).
        let complete_dir = tempfile::tempdir().unwrap();
        let complete_root = complete_dir.path();
        std::fs::create_dir_all(complete_root.join("src")).unwrap();
        let clean_rs = complete_root.join("src/lib.rs");
        std::fs::write(&clean_rs, "pub fn caller() {\n    absent_fn();\n}\n").unwrap();

        let complete_server = SelfwareLspServer::with_root_and_safety_config(
            complete_root.to_path_buf(),
            crate::config::SafetyConfig::default(),
        );
        let clean_uri = Url::from_file_path(&clean_rs).unwrap().to_string();
        let miss_params = serde_json::json!({
            "textDocument": { "uri": clean_uri },
            "position": { "line": 1, "character": 6 }
        });
        assert_eq!(
            complete_server.definition(Some(&miss_params)).unwrap(),
            Value::Null
        );
        assert_eq!(
            complete_server.hover(Some(&miss_params)).unwrap(),
            Value::Null
        );

        // 2. Partial Rust file (`is_file_partial` + `completeness.is_incomplete()`) -> structured error.
        let partial_dir = tempfile::tempdir().unwrap();
        let partial_root = partial_dir.path();
        std::fs::create_dir_all(partial_root.join("src")).unwrap();
        let caller_rs = partial_root.join("src/caller.rs");
        std::fs::write(&caller_rs, "pub fn caller() {\n    missing_target();\n}\n").unwrap();
        std::fs::write(
            partial_root.join("src/partial.rs"),
            "pub fn\nmissing_target() {}\n",
        )
        .unwrap();

        let partial_server = SelfwareLspServer::with_root_and_safety_config(
            partial_root.to_path_buf(),
            crate::config::SafetyConfig::default(),
        );
        let caller_uri = Url::from_file_path(&caller_rs).unwrap().to_string();
        let partial_params = serde_json::json!({
            "textDocument": { "uri": caller_uri },
            "position": { "line": 1, "character": 6 }
        });
        let def_err = partial_server
            .definition(Some(&partial_params))
            .expect_err("definition miss on incomplete index must return structured error");
        assert_eq!(def_err.data.as_ref().unwrap()["truncated"], true);
        assert_eq!(def_err.data.as_ref().unwrap()["incomplete"], true);

        let hov_err = partial_server
            .hover(Some(&partial_params))
            .expect_err("hover miss on incomplete index must return structured error");
        assert_eq!(hov_err.data.as_ref().unwrap()["truncated"], true);
        assert_eq!(hov_err.data.as_ref().unwrap()["incomplete"], true);

        // 3. Unindexed non-Rust file (`!is_file_indexed`) -> structured incomplete error.
        let py_file = complete_root.join("src/helper.py");
        std::fs::write(&py_file, "def greet():\n    missing_py()\n").unwrap();
        let py_uri = Url::from_file_path(&py_file).unwrap().to_string();
        let py_params = serde_json::json!({
            "textDocument": { "uri": py_uri },
            "position": { "line": 1, "character": 6 }
        });
        let py_def_err = complete_server
            .definition(Some(&py_params))
            .expect_err("definition miss on unindexed file must return structured error");
        assert_eq!(py_def_err.data.as_ref().unwrap()["file_indexed"], false);
        assert_eq!(py_def_err.data.as_ref().unwrap()["truncated"], true);
    }
}
