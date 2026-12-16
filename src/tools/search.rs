use super::Tool;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;
use tracing::instrument;
use walkdir::WalkDir;

use crate::config::SafetyConfig;
use crate::tools::file::{resolve_safety_config, validate_tool_path, MAX_SOURCE_READ_SIZE};
#[cfg(test)]
use crate::tools::grep_search::cached_regex;
#[cfg(test)]
use crate::tools::grep_search::MAX_PATTERN_LENGTH;

/// Apply the shared repository directory-pruning policy to selected roots and
/// to directories found beneath them, while allowing non-directory candidates
/// (including symlinks and hard-linked files) to reach the walk loop so their
/// refusal is accounted for in `incomplete_corpus` / `truncated`.
fn retain_search_entry(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 {
        return !crate::safety::source_context::discovery_root_is_private(entry.path());
    }
    !entry.file_type().is_dir()
        || (!crate::evolve::graph::is_excluded_repository_directory(entry.file_name())
            && !entry.path().join("pyvenv.cfg").is_file())
}

fn has_relative_noise_component(root: &Path, candidate: &Path, dirs: &[&str]) -> bool {
    let Ok(rel) = candidate.strip_prefix(root) else {
        return false;
    };
    rel.parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|comp| {
            matches!(
                comp,
                std::path::Component::Normal(name)
                    if name.to_str().is_some_and(|s| dirs.contains(&s))
            )
        })
}

/// Re-export the canonical `grep_search` tool from `tools::grep_search` so
/// there is only one `GrepSearch` implementation in the codebase.
pub use crate::tools::grep_search::{GrepMatch, GrepSearch, GrepSearchResult};

/// Finds files by glob pattern (e.g. `**/*.rs`), returning paths with metadata.
#[derive(Default)]
pub struct GlobFind {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl GlobFind {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

/// Finds Rust symbol definitions (functions, structs, enums, traits, etc.) by name.
#[derive(Default)]
pub struct SymbolSearch {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl SymbolSearch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }
}

/// Result of a glob find operation
#[derive(Debug, Serialize, Deserialize)]
struct FileInfo {
    path: String,
    size: u64,
    modified: Option<String>,
}

/// A symbol found in code
#[derive(Debug, Serialize, Deserialize)]
struct Symbol {
    name: String,
    symbol_type: String,
    file: String,
    line: u32,
    signature: String,
}

#[async_trait]
impl Tool for GlobFind {
    fn name(&self) -> &str {
        "glob_find"
    }

    fn description(&self) -> &str {
        "Find files by glob pattern (e.g., *.rs, src/**/*.ts). Returns file paths with metadata. Use to locate files before reading or editing."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "required": ["pattern"],
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern (e.g., *.rs, src/**/*.ts, **/*_test.go)"
                },
                "path": {
                    "type": "string",
                    "default": ".",
                    "description": "Base directory to search from"
                },
                "max_results": {
                    "type": "integer",
                    "default": 100,
                    "description": "Maximum results to return"
                }
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        // Resolve the safety config before moving into the blocking task.
        let safety = resolve_safety_config(self.safety_config.as_ref());
        let result = crate::tools::workspace_root::spawn_blocking(move || -> Result<Value> {
            let pattern_str = args
                .get("pattern")
                .and_then(|v| v.as_str())
                .context("Missing required parameter: pattern")?;

            let base_path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            // Resolve against the agent's workspace root (no-op when it
            // follows the process cwd).
            let base_path_anchored = crate::tools::workspace_root::anchor(base_path);
            let base_path = base_path_anchored.as_str();

            // Enforce the workspace path policy before walking: the base
            // directory is user-controlled and the walk + metadata reads would
            // otherwise reach any filesystem location the process can see.
            validate_tool_path(base_path, &safety)?;

            let max_results = args
                .get("max_results")
                .and_then(|v| v.as_u64())
                .unwrap_or(100) as usize;

            // Combine base path with pattern. Patterns that are absolute, already
            // relative to the current directory, or recursive-from-root (`**`)
            // are used as-is.
            let full_pattern = if pattern_str.starts_with('/')
                || pattern_str.starts_with("./")
                || pattern_str.starts_with("**")
            {
                pattern_str.to_string()
            } else {
                format!("{}/{}", base_path, pattern_str)
            };

            // WalkDir may prefix paths with `./` when the base path is `.`.
            // Strip that from both the pattern and the path so matching is
            // independent of how the base path was expressed.
            let match_pattern = full_pattern.strip_prefix("./").unwrap_or(&full_pattern);

            let glob_pattern = glob::Pattern::new(match_pattern).context("Invalid glob pattern")?;

            // `*` should match within a single path component, while `**` should
            // match across directory boundaries. The default `glob::Pattern`
            // lets `*` cross `/`, so we require literal separators.
            let glob_options = glob::MatchOptions {
                case_sensitive: true,
                require_literal_separator: true,
                require_literal_leading_dot: false,
            };

            let mut files = Vec::new();
            let mut hit_max_results = false;
            let mut walk_errors = 0usize;
            let mut skipped_symlinks = 0usize;
            let mut skipped_unsafe_files = 0usize;
            let mut skipped_non_utf8 = 0usize;
            let mut first_walk_error: Option<String> = None;

            if crate::safety::source_context::discovery_root_is_private(std::path::Path::new(
                base_path,
            )) {
                walk_errors = 1;
                first_walk_error = Some(
                    "glob_find root is inside a private discovery directory and was omitted"
                        .to_string(),
                );
            }

            let base_dir = Path::new(base_path);

            // Walk directory and match against pattern
            for entry in WalkDir::new(base_path)
                .follow_links(false)
                .into_iter()
                .filter_entry(retain_search_entry)
            {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        walk_errors = walk_errors.saturating_add(1);
                        if first_walk_error.is_none() {
                            first_walk_error = Some(err.to_string());
                        }
                        continue;
                    }
                };
                let path = entry.path();
                if entry.path_is_symlink() || entry.file_type().is_symlink() {
                    skipped_symlinks = skipped_symlinks.saturating_add(1);
                    continue;
                }
                if entry.file_type().is_dir() {
                    if path.to_str().is_none() {
                        skipped_non_utf8 = skipped_non_utf8.saturating_add(1);
                    }
                    continue;
                }
                if !entry.file_type().is_file() {
                    skipped_unsafe_files = skipped_unsafe_files.saturating_add(1);
                    continue;
                }

                match evaluate_glob_file_path(base_dir, path, &glob_pattern, glob_options, &safety)
                {
                    GlobCandidateDisposition::PolicyIgnored | GlobCandidateDisposition::NoMatch => {
                        continue;
                    }
                    GlobCandidateDisposition::NonUtf8 => {
                        skipped_non_utf8 = skipped_non_utf8.saturating_add(1);
                        continue;
                    }
                    GlobCandidateDisposition::UnsafeOrUnreadable => {
                        skipped_unsafe_files = skipped_unsafe_files.saturating_add(1);
                        continue;
                    }
                    GlobCandidateDisposition::Matched(info) => {
                        if files.len() >= max_results {
                            hit_max_results = true;
                            break;
                        }
                        files.push(info);
                    }
                }
            }

            let omitted_entries = skipped_symlinks
                .saturating_add(skipped_unsafe_files)
                .saturating_add(skipped_non_utf8);
            let incomplete_corpus = walk_errors > 0 || omitted_entries > 0;
            let truncated = hit_max_results || incomplete_corpus;
            let mut response = serde_json::json!({
                "files": files,
                "count": files.len(),
                "truncated": truncated,
                "incomplete_corpus": incomplete_corpus,
                "walk_errors": walk_errors,
                "skipped_symlinks": skipped_symlinks,
                "skipped_unsafe_files": skipped_unsafe_files,
                "skipped_non_utf8": skipped_non_utf8
            });
            if let Some(error) = first_walk_error {
                response["first_walk_error"] = Value::String(error);
            }
            Ok(response)
        })
        .await??;
        Ok(result)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

#[async_trait]
impl Tool for SymbolSearch {
    fn name(&self) -> &str {
        "symbol_search"
    }

    fn description(&self) -> &str {
        "Find function, struct, enum, trait, or impl definitions in Rust code. Use to locate code symbols for navigation or understanding."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Symbol name or pattern to search for"
                },
                "path": {
                    "type": "string",
                    "default": ".",
                    "description": "Directory to search in"
                },
                "symbol_type": {
                    "type": "string",
                    "enum": ["function", "struct", "enum", "union", "trait", "impl", "const", "static", "type", "mod", "macro", "all"],
                    "default": "all",
                    "description": "Type of symbol to search for"
                },
                "max_results": {
                    "type": "integer",
                    "default": 50,
                    "description": "Maximum results to return"
                }
            }
        })
    }

    #[instrument(level = "info", skip(self, args), fields(tool_name = self.name()))]
    async fn execute(&self, args: Value) -> Result<Value> {
        // Resolve the safety config before moving into the blocking task.
        let safety = resolve_safety_config(self.safety_config.as_ref());
        let result = crate::tools::workspace_root::spawn_blocking(move || -> Result<Value> {
            let name_pattern = args
                .get("name")
                .and_then(|v| v.as_str())
                .context("Missing required parameter: name")?;

            let base_path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            // Resolve against the agent's workspace root (no-op when it
            // follows the process cwd).
            let base_path_anchored = crate::tools::workspace_root::anchor(base_path);
            let base_path = base_path_anchored.as_str();

            // Enforce the workspace path policy before walking and reading:
            // the base directory is user-controlled.
            validate_tool_path(base_path, &safety)?;

            let symbol_type = args
                .get("symbol_type")
                .and_then(|v| v.as_str())
                .unwrap_or("all");

            let max_results = args
                .get("max_results")
                .and_then(|v| v.as_u64())
                .unwrap_or(50) as usize;

            // Build patterns for different symbol types
            let patterns = build_symbol_patterns(symbol_type, name_pattern)?;
            let name_pattern_lower = name_pattern.to_lowercase();

            let mut symbols = Vec::new();
            let mut total_matches = 0usize;
            let mut skipped_large_files = 0usize;
            let mut unreadable_files = 0usize;
            let mut walk_errors = 0usize;
            let mut skipped_symlinks = 0usize;
            let mut skipped_non_utf8 = 0usize;
            let mut partial_files = 0usize;
            let mut first_walk_error: Option<String> = None;

            if crate::safety::source_context::discovery_root_is_private(std::path::Path::new(
                base_path,
            )) {
                walk_errors = 1;
                first_walk_error = Some(
                    "symbol_search root is inside a private discovery directory and was omitted"
                        .to_string(),
                );
            }

            let base_dir = Path::new(base_path);

            // Walk Rust files
            for entry in WalkDir::new(base_path)
                .follow_links(false)
                .into_iter()
                .filter_entry(retain_search_entry)
            {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        walk_errors = walk_errors.saturating_add(1);
                        if first_walk_error.is_none() {
                            first_walk_error = Some(err.to_string());
                        }
                        continue;
                    }
                };
                let path = entry.path();
                if entry.path_is_symlink() || entry.file_type().is_symlink() {
                    skipped_symlinks = skipped_symlinks.saturating_add(1);
                    continue;
                }
                if entry.file_type().is_dir() {
                    if path.to_str().is_none() {
                        skipped_non_utf8 = skipped_non_utf8.saturating_add(1);
                    }
                    continue;
                }
                if !entry.file_type().is_file() {
                    unreadable_files = unreadable_files.saturating_add(1);
                    continue;
                }

                let path_str = match classify_symbol_search_file_path(base_dir, path, &safety) {
                    SymbolPathDisposition::PolicyIgnored | SymbolPathDisposition::NonRust => {
                        continue;
                    }
                    SymbolPathDisposition::NonUtf8 => {
                        skipped_non_utf8 = skipped_non_utf8.saturating_add(1);
                        continue;
                    }
                    SymbolPathDisposition::UnsafeNonRust => {
                        unreadable_files = unreadable_files.saturating_add(1);
                        continue;
                    }
                    SymbolPathDisposition::RustCandidate(s) => s,
                };

                // Bind the broad-discovery decision to the descriptor whose
                // bytes are consumed. Re-opening the pathname after the
                // walker check would let a concurrent hard-link swap bypass
                // the repository-discovery policy.
                let file = match crate::safety::source_context::open_broad_discovery_regular(path) {
                    Ok(file) => file,
                    Err(_) => {
                        unreadable_files += 1;
                        continue;
                    }
                };
                let content = match crate::tools::file::read_handle_to_string_capped(
                    file,
                    MAX_SOURCE_READ_SIZE,
                ) {
                    Ok(content) => content,
                    Err(err) => {
                        if err
                            .downcast_ref::<crate::errors::ToolError>()
                            .is_some_and(|te| {
                                matches!(te, crate::errors::ToolError::FileTooLarge { .. })
                            })
                        {
                            skipped_large_files += 1;
                        }
                        unreadable_files += 1;
                        continue;
                    }
                };

                let max_remaining = max_results.saturating_sub(symbols.len());
                let (mut file_symbols, file_matches, file_partial) =
                    extract_rust_symbols_from_content(
                        path_str,
                        &content,
                        &patterns,
                        &name_pattern_lower,
                        max_remaining,
                    );
                total_matches = total_matches.saturating_add(file_matches);
                symbols.append(&mut file_symbols);
                if file_partial {
                    partial_files = partial_files.saturating_add(1);
                }
            }

            let omitted_entries = skipped_symlinks.saturating_add(skipped_non_utf8);
            let incomplete_corpus = skipped_large_files > 0
                || unreadable_files > 0
                || walk_errors > 0
                || omitted_entries > 0
                || partial_files > 0;
            let truncated = total_matches > symbols.len() || incomplete_corpus;

            let mut response = serde_json::json!({
                "symbols": symbols,
                "count": symbols.len(),
                "total_matches": total_matches,
                "truncated": truncated,
                "incomplete_corpus": incomplete_corpus,
                "skipped_large_files": skipped_large_files,
                "unreadable_files": unreadable_files,
                "walk_errors": walk_errors,
                "skipped_symlinks": skipped_symlinks,
                "skipped_non_utf8": skipped_non_utf8,
                "partial_files": partial_files,
            });
            if let Some(error) = first_walk_error {
                response["first_walk_error"] = Value::String(error);
            }
            Ok(response)
        })
        .await??;
        Ok(result)
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::ToolMetadata::read_only()
    }
}

#[derive(Debug)]
enum GlobCandidateDisposition {
    PolicyIgnored,
    NonUtf8,
    UnsafeOrUnreadable,
    NoMatch,
    Matched(FileInfo),
}

fn evaluate_glob_file_path(
    base_dir: &Path,
    path: &Path,
    glob_pattern: &glob::Pattern,
    glob_options: glob::MatchOptions,
    safety: &SafetyConfig,
) -> GlobCandidateDisposition {
    if has_relative_noise_component(
        base_dir,
        path,
        &[".git", "target", "node_modules", "build", "dist"],
    ) || crate::safety::source_context::path_contains_private_discovery_state(path)
    {
        return GlobCandidateDisposition::PolicyIgnored;
    }
    let Some(path_str) = path.to_str() else {
        return GlobCandidateDisposition::NonUtf8;
    };
    if validate_tool_path(path_str, safety).is_err() {
        return GlobCandidateDisposition::PolicyIgnored;
    }
    let Ok(opened) = crate::safety::source_context::open_broad_discovery_regular(path) else {
        return GlobCandidateDisposition::UnsafeOrUnreadable;
    };
    let match_path = path_str.strip_prefix("./").unwrap_or(path_str);
    if !glob_pattern.matches_with(match_path, glob_options) {
        return GlobCandidateDisposition::NoMatch;
    }
    let Ok(metadata) = opened.metadata() else {
        return GlobCandidateDisposition::UnsafeOrUnreadable;
    };
    let modified = metadata.modified().ok().map(|t| {
        let datetime: chrono::DateTime<chrono::Utc> = t.into();
        datetime.to_rfc3339()
    });
    GlobCandidateDisposition::Matched(FileInfo {
        path: path_str.to_string(),
        size: metadata.len(),
        modified,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum SymbolPathDisposition<'a> {
    PolicyIgnored,
    NonUtf8,
    UnsafeNonRust,
    NonRust,
    RustCandidate(&'a str),
}

fn classify_symbol_search_file_path<'a>(
    base_dir: &Path,
    path: &'a Path,
    safety: &SafetyConfig,
) -> SymbolPathDisposition<'a> {
    if has_relative_noise_component(
        base_dir,
        path,
        &["target", "build", "dist", ".git", "node_modules"],
    ) || crate::safety::source_context::path_contains_private_discovery_state(path)
    {
        return SymbolPathDisposition::PolicyIgnored;
    }
    let Some(path_str) = path.to_str() else {
        return SymbolPathDisposition::NonUtf8;
    };
    if validate_tool_path(path_str, safety).is_err() {
        return SymbolPathDisposition::PolicyIgnored;
    }
    if path.extension() != Some(std::ffi::OsStr::new("rs")) {
        if !crate::safety::source_context::broad_discovery_file_is_safe(path) {
            return SymbolPathDisposition::UnsafeNonRust;
        }
        return SymbolPathDisposition::NonRust;
    }
    SymbolPathDisposition::RustCandidate(path_str)
}

fn split_rust_masked_line_clauses(masked_line: &str) -> Vec<(usize, &str)> {
    crate::tools::introspect::parser::split_rust_masked_line_clauses(masked_line)
}

fn extract_rust_symbols_from_content(
    path_str: &str,
    content: &str,
    wanted_patterns: &[(&'static Regex, &'static str)],
    name_pattern_lower: &str,
    max_remaining: usize,
) -> (Vec<Symbol>, usize, bool) {
    // Mask comments, string/char literals, and balanced Rust attributes (`#[...]` / `#![...]`)
    // while preserving exact 1:1 line numbering and byte layout so `// fn foo`, `"fn foo"`,
    // and same-line attributes like `#[inline] pub fn only_decl()` are handled accurately.
    let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
        content,
        crate::tools::introspect::parser::Language::Rust,
    );
    let (attr_masked, has_unclosed_attr) =
        crate::tools::introspect::parser::mask_rust_attributes_preserving_layout(&masked);
    let mut file_partial = has_unclosed_attr;
    let mut line_starts = vec![0usize];
    for (idx, b) in attr_masked.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }

    let all_patterns = all_symbol_patterns();
    let mut symbols = Vec::new();
    let mut matches_found = 0usize;

    for (line_num, (raw_line, masked_line)) in content.lines().zip(attr_masked.lines()).enumerate()
    {
        if masked_line.trim().is_empty() {
            continue;
        }
        let line_offset = line_starts.get(line_num).copied().unwrap_or(0);

        for (clause_offset, clause) in split_rust_masked_line_clauses(masked_line) {
            let clause_abs_offset = line_offset + clause_offset;
            let mut extracted_in_clause: Option<(&'static str, String, usize)> = None;

            for (regex, sym_type) in &all_patterns {
                if let Some(caps) = regex.captures(clause) {
                    let (symbol_name, scan_after) = if *sym_type == "impl" {
                        let name = crate::tools::introspect::parser::parse_rust_impl_targets(
                            &attr_masked,
                            clause_abs_offset,
                        )
                        .map(|(_, target)| target)
                        .unwrap_or_default();
                        let after_impl = clause.find("impl").map(|idx| idx + 4).unwrap_or(0);
                        (name, after_impl)
                    } else if let Some(m) = caps.get(1).or_else(|| caps.get(2)) {
                        let is_raw = m.start() >= 2 && &clause[m.start() - 2..m.start()] == "r#";
                        let allow_underscore = *sym_type == "const";
                        let name =
                            if is_valid_rust_symbol_ident(is_raw, m.as_str(), allow_underscore) {
                                m.as_str().to_string()
                            } else {
                                String::new()
                            };
                        (name, m.end())
                    } else {
                        (String::new(), 0)
                    };

                    if !symbol_name.is_empty() {
                        extracted_in_clause = Some((*sym_type, symbol_name, scan_after));
                        break;
                    }
                }
            }

            if let Some((sym_type, symbol_name, scan_after)) = extracted_in_clause {
                if crate::tools::introspect::parser::clause_has_trailing_unparsed_rust_decl(
                    clause, scan_after,
                ) {
                    file_partial = true;
                }
                let wanted = wanted_patterns.iter().any(|(_, kind)| *kind == sym_type);
                if wanted && symbol_name.to_lowercase().contains(name_pattern_lower) {
                    matches_found = matches_found.saturating_add(1);
                    if symbols.len() < max_remaining {
                        symbols.push(Symbol {
                            name: symbol_name,
                            symbol_type: sym_type.to_string(),
                            file: path_str.to_string(),
                            line: (line_num + 1) as u32,
                            signature: raw_line.trim().to_string(),
                        });
                    }
                }
            } else if line_has_unextracted_rust_declaration(clause)
                || crate::tools::introspect::parser::clause_has_trailing_unparsed_rust_decl(
                    clause, 0,
                )
            {
                file_partial = true;
            }
        }
    }

    (symbols, matches_found, file_partial)
}

fn is_rust_strict_keyword(ident: &str) -> bool {
    matches!(
        ident,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "macro"
    )
}

fn is_valid_rust_symbol_ident(is_raw: bool, name: &str, allow_underscore: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    if name == "_" {
        return allow_underscore && !is_raw;
    }
    let Some(first) = name.chars().next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() && first != '_' {
        return false;
    }
    is_raw || !is_rust_strict_keyword(name)
}

fn starts_with_rust_keyword_at(s: &str, idx: usize, kw: &str) -> bool {
    let bytes = s.as_bytes();
    if idx + kw.len() > bytes.len() || s.get(idx..idx + kw.len()) != Some(kw) {
        return false;
    }
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let prev_is_raw_prefix =
        bytes.get(idx.wrapping_sub(1)) == Some(&b'#') && idx >= 2 && bytes[idx - 2] == b'r';
    let prev_is_lifetime = idx > 0 && bytes[idx - 1] == b'\'';
    let prev_ok = idx == 0 || !(is_ident(bytes[idx - 1]) || prev_is_raw_prefix || prev_is_lifetime);
    let next_ok = idx + kw.len() == bytes.len() || !is_ident(bytes[idx + kw.len()]);
    prev_ok && next_ok
}

fn line_has_any_rust_decl_keyword(s: &str) -> bool {
    for kw in [
        "fn",
        "trait",
        "struct",
        "enum",
        "union",
        "impl",
        "type",
        "const",
        "static",
        "mod",
        "macro_rules",
        "macro",
    ] {
        for (idx, _) in s.match_indices(kw) {
            if starts_with_rust_keyword_at(s, idx, kw) {
                return true;
            }
        }
    }
    false
}

fn line_has_unextracted_rust_declaration(masked_line: &str) -> bool {
    if crate::tools::introspect::parser::line_has_unparsed_rust_fn(masked_line) {
        return true;
    }
    let trimmed = masked_line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(trimmed) = crate::tools::introspect::parser::strip_leading_rust_attributes(trimmed)
    else {
        return true;
    };
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('#') {
        return line_has_any_rust_decl_keyword(trimmed);
    }
    let Some((vis_str, mut rest)) =
        crate::tools::introspect::parser::strip_rust_visibility(trimmed)
    else {
        return line_has_any_rust_decl_keyword(trimmed);
    };
    let mut saw_qual = false;
    loop {
        let mut stripped = false;
        for kw in ["unsafe", "auto", "default", "safe", "async"] {
            if let Some(after) = rest.strip_prefix(kw) {
                if after.is_empty() || after.starts_with(char::is_whitespace) {
                    rest = after.trim_start();
                    stripped = true;
                    saw_qual = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    for kw in ["trait", "struct", "enum", "type", "mod", "macro"] {
        if starts_with_rust_keyword_at(rest, 0, kw) {
            return true;
        }
    }
    if starts_with_rust_keyword_at(rest, 0, "union") {
        let after = &rest["union".len()..];
        let after_trimmed = after.trim_start();
        let is_field_or_expr = after_trimmed.starts_with(':')
            || after_trimmed.starts_with('(')
            || after_trimmed.starts_with('=')
            || after_trimmed.starts_with('.')
            || after_trimmed.starts_with(',')
            || after_trimmed.starts_with(';');
        if !is_field_or_expr
            && (!vis_str.is_empty()
                || saw_qual
                || (after.starts_with(char::is_whitespace)
                    && crate::tools::introspect::parser::take_rust_ident_str(after).is_some()))
        {
            return true;
        }
    }
    if starts_with_rust_keyword_at(rest, 0, "macro_rules")
        && (rest["macro_rules".len()..].trim_start().is_empty()
            || rest["macro_rules".len()..].trim_start().starts_with('!'))
    {
        return true;
    }
    if starts_with_rust_keyword_at(rest, 0, "impl") || rest.starts_with("impl<") {
        return true;
    }
    if starts_with_rust_keyword_at(rest, 0, "static") {
        let after = rest["static".len()..].trim_start();
        if !after.starts_with('|') && !starts_with_rust_keyword_at(after, 0, "move") {
            return true;
        }
    }
    if starts_with_rust_keyword_at(rest, 0, "const") {
        let after = rest["const".len()..].trim_start();
        // Bare `const { ... }` inside a function body is an inline const block expression.
        if !(vis_str.is_empty() && !saw_qual && after.starts_with('{')) {
            return true;
        }
    }
    false
}

/// Pre-compiled symbol regexes (compiled once, reused forever).
struct SymbolRegexes {
    fn_pattern: Regex,
    struct_pattern: Regex,
    enum_pattern: Regex,
    union_pattern: Regex,
    trait_pattern: Regex,
    impl_pattern: Regex,
    const_pattern: Regex,
    static_pattern: Regex,
    type_pattern: Regex,
    mod_pattern: Regex,
    macro_pattern: Regex,
}

static SYMBOL_REGEXES: LazyLock<SymbolRegexes> = LazyLock::new(|| {
    SymbolRegexes {
        fn_pattern: Regex::new(
            r##"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)"##,
        )
        .unwrap(),
        struct_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
        enum_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?enum\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
        union_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?union\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)(?:\s*[<\{]|\s+where\b|\s*$)",
        )
        .unwrap(),
        trait_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*trait\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
        impl_pattern: Regex::new(
            r"^\s*(?:(?:default|unsafe)\s+)*impl(?:<[^>]*>)?(?:\s+(?:(?:r#)?\w+(?:::(?:r#)?\w+)*(?:<[^>]*>)?\s+for\s+)?(?:r#)?(\w+)|\b|\s*<)",
        )
        .unwrap(),
        const_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:default\s+)?const\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)\s*:",
        )
        .unwrap(),
        static_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|unsafe|safe)\s+)*static(?:\s+mut\b)?\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)\s*:",
        )
        .unwrap(),
        type_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:default\s+)?type\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
        mod_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?mod\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
        macro_pattern: Regex::new(
            r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:macro_rules!\s*|macro\s+)(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
        )
        .unwrap(),
    }
});

fn all_symbol_patterns() -> [(&'static Regex, &'static str); 11] {
    let sr = &*SYMBOL_REGEXES;
    [
        (&sr.fn_pattern, "function"),
        (&sr.struct_pattern, "struct"),
        (&sr.enum_pattern, "enum"),
        (&sr.union_pattern, "union"),
        (&sr.trait_pattern, "trait"),
        (&sr.impl_pattern, "impl"),
        (&sr.const_pattern, "const"),
        (&sr.static_pattern, "static"),
        (&sr.type_pattern, "type"),
        (&sr.mod_pattern, "mod"),
        (&sr.macro_pattern, "macro"),
    ]
}

/// Build regex patterns for different Rust symbol types.
/// The underlying regexes are compiled once via `LazyLock` statics.
fn build_symbol_patterns(
    symbol_type: &str,
    _name_pattern: &str,
) -> Result<Vec<(&'static Regex, &'static str)>> {
    let sr = &*SYMBOL_REGEXES;
    let mut patterns = Vec::new();

    match symbol_type {
        "function" => patterns.push((&sr.fn_pattern, "function")),
        "struct" => patterns.push((&sr.struct_pattern, "struct")),
        "enum" => patterns.push((&sr.enum_pattern, "enum")),
        "union" => patterns.push((&sr.union_pattern, "union")),
        "trait" => patterns.push((&sr.trait_pattern, "trait")),
        "impl" => patterns.push((&sr.impl_pattern, "impl")),
        "const" => patterns.push((&sr.const_pattern, "const")),
        "static" => patterns.push((&sr.static_pattern, "static")),
        "type" => patterns.push((&sr.type_pattern, "type")),
        "mod" => patterns.push((&sr.mod_pattern, "mod")),
        "macro" | "macro_rules" | "macro_rules!" => patterns.push((&sr.macro_pattern, "macro")),
        _ => {
            patterns.extend_from_slice(&all_symbol_patterns());
        }
    }

    Ok(patterns)
}

#[cfg(test)]
mod private_state_walk_tests {
    use super::*;
    use serde_json::json;

    fn permissive_safety() -> SafetyConfig {
        SafetyConfig {
            allowed_paths: vec!["/**".to_string()],
            ..SafetyConfig::default()
        }
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        std::fs::write(path, content).expect("write fixture");
    }

    #[tokio::test]
    async fn broad_searches_and_explicit_private_roots_prune_private_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        write(
            &temp.path().join("visible.rs"),
            "pub fn shared_search_marker() {}\n",
        );
        for dir in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
            write(
                &temp.path().join(dir).join("private.rs"),
                "pub fn shared_search_marker() {}\n",
            );
        }

        let glob = GlobFind::with_safety_config(permissive_safety());
        let broad = glob
            .execute(json!({"pattern": "**/*.rs", "path": temp.path()}))
            .await
            .expect("broad glob");
        let broad_files = broad["files"].as_array().expect("files");
        assert_eq!(broad_files.len(), 1, "{broad}");
        assert!(broad_files[0]["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("visible.rs")));

        let explicit_root = temp.path().join(".claude");
        assert!(
            glob.execute(json!({"pattern": "**/*.rs", "path": explicit_root}))
                .await
                .is_err(),
            "explicit private glob root must be rejected by path policy"
        );

        let symbols = SymbolSearch::with_safety_config(permissive_safety());
        let broad = symbols
            .execute(json!({"name": "shared_search_marker", "path": temp.path()}))
            .await
            .expect("broad symbol search");
        let broad_symbols = broad["symbols"].as_array().expect("symbols");
        assert_eq!(broad_symbols.len(), 1, "{broad}");
        assert!(broad_symbols[0]["file"]
            .as_str()
            .is_some_and(|path| path.ends_with("visible.rs")));

        assert!(
            symbols
                .execute(json!({"name": "shared_search_marker", "path": explicit_root}))
                .await
                .is_err(),
            "explicit private symbol root must be rejected by path policy"
        );

        let standalone = grep_search(
            "shared_search_marker",
            temp.path().to_str().expect("utf8 root"),
            true,
            20,
            0,
        );
        assert_eq!(standalone.file_count, 1);
        assert_eq!(standalone.total_matches, 1);
        let explicit = grep_search(
            "shared_search_marker",
            explicit_root.to_str().expect("utf8 private root"),
            true,
            20,
            0,
        );
        assert_eq!(explicit.file_count, 0);
        assert_eq!(explicit.total_matches, 0);
        assert!(explicit.walk_errors >= 1);
        assert!(explicit.first_walk_error.is_some());

        let exact_private_file = explicit_root.join("private.rs");
        let exact = grep_search(
            "shared_search_marker",
            exact_private_file.to_str().expect("utf8 private file"),
            true,
            20,
            0,
        );
        assert_eq!(exact.file_count, 0);
        assert_eq!(exact.total_matches, 0);
        assert!(exact.walk_errors >= 1);
        assert!(exact.first_walk_error.is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discovered_symlink_files_and_directories_are_not_searched() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        write(
            &outside.path().join("outside.rs"),
            "pub fn symlink_only_marker() {}\n",
        );
        symlink(outside.path(), root.path().join("linked_dir")).expect("dir symlink");
        symlink(
            outside.path().join("outside.rs"),
            root.path().join("linked_file.rs"),
        )
        .expect("file symlink");

        let glob = GlobFind::with_safety_config(permissive_safety());
        let found = glob
            .execute(json!({"pattern": "**/*.rs", "path": root.path()}))
            .await
            .expect("glob");
        assert!(found["files"].as_array().expect("files").is_empty());
        assert_eq!(found["truncated"], true, "{found}");
        assert_eq!(found["incomplete_corpus"], true, "{found}");

        let symbols = SymbolSearch::with_safety_config(permissive_safety());
        let found = symbols
            .execute(json!({"name": "symlink_only_marker", "path": root.path()}))
            .await
            .expect("symbol search");
        assert!(found["symbols"].as_array().expect("symbols").is_empty());
        assert_eq!(found["truncated"], true, "{found}");
        assert_eq!(found["incomplete_corpus"], true, "{found}");
    }

    #[tokio::test]
    async fn ancestor_target_dir_and_nested_rust_items_are_searched_correctly() {
        let outer = tempfile::tempdir().expect("outer");
        let repo = outer.path().join("target").join("build").join("project");
        write(
            &repo.join("src/lib.rs"),
            "pub unsafe trait NestedTrait {}\npub(crate) unsafe extern \"C\" fn qualified_fn() {}\nimpl<T: AsRef<str>> NestedTrait for Widget<T> {}\n",
        );
        write(
            &repo.join("target/generated.rs"),
            "pub fn qualified_fn() {}\n",
        );

        let glob = GlobFind::with_safety_config(permissive_safety());
        let glob_out = glob
            .execute(json!({"pattern": "**/*.rs", "path": repo}))
            .await
            .expect("glob");
        assert_eq!(glob_out["count"], 1, "{glob_out}");

        let symbols = SymbolSearch::with_safety_config(permissive_safety());
        for (query_name, sym_type) in [
            ("NestedTrait", "trait"),
            ("qualified_fn", "function"),
            ("Widget", "impl"),
        ] {
            let out = symbols
                .execute(json!({"name": query_name, "symbol_type": sym_type, "path": repo}))
                .await
                .expect("symbol search");
            assert_eq!(out["count"], 1, "missing {query_name} ({sym_type}): {out}");
        }

        let grep_out = grep_search("qualified_fn", repo.to_str().unwrap(), true, 20, 0);
        assert_eq!(grep_out.file_count, 1);
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
#[path = "../../tests/unit/tools/search/search_test.rs"]
mod tests;

/// Standalone function for grep search (for use in tests and other modules)
///
/// # Arguments
/// * `pattern` - Regex pattern to search for
/// * `path` - File or directory to search in
/// * `recursive` - Whether to search recursively
/// * `max_matches` - Maximum number of matches to return
/// * `offset` - Number of matches to skip
///
/// # Returns
/// A GrepSearchResult containing matches and metadata
pub fn grep_search(
    pattern: &str,
    path: &str,
    recursive: bool,
    max_matches: usize,
    offset: usize,
) -> GrepSearchResult {
    crate::tools::grep_search::grep_search(pattern, path, recursive, max_matches, offset)
}
