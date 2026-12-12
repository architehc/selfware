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

/// Apply the shared repository discovery policy to selected roots and to
/// directories found beneath them.
fn retain_search_entry(entry: &walkdir::DirEntry) -> bool {
    crate::evolve::graph::retain_repository_entry(entry)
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
            let mut truncated = false;
            let mut walk_errors = 0usize;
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
                if !entry.file_type().is_file() || entry.path_is_symlink() {
                    continue;
                }
                let path = entry.path();
                let path_str = path.to_string_lossy();

                // Enforce the per-file path policy on every discovered entry:
                // a denied subdirectory inside an allowed root must not even
                // be enumerated (the root itself was validated up front).
                if validate_tool_path(&path_str, &safety).is_err()
                    || !crate::safety::source_context::broad_discovery_file_is_safe(path)
                {
                    continue;
                }

                // Skip common directories relative to `base_path`
                if has_relative_noise_component(
                    Path::new(base_path),
                    path,
                    &[".git", "target", "node_modules", "build", "dist"],
                ) {
                    continue;
                }

                let match_path = path_str.strip_prefix("./").unwrap_or(&path_str);

                if glob_pattern.matches_with(match_path, glob_options) {
                    if files.len() >= max_results {
                        truncated = true;
                        break;
                    }
                    let metadata = std::fs::metadata(path).ok();
                    let modified = metadata.as_ref().and_then(|m| {
                        m.modified().ok().map(|t| {
                            let datetime: chrono::DateTime<chrono::Utc> = t.into();
                            datetime.to_rfc3339()
                        })
                    });

                    files.push(FileInfo {
                        path: path_str.to_string(),
                        size: metadata.map(|m| m.len()).unwrap_or(0),
                        modified,
                    });
                }
            }

            let incomplete_corpus = walk_errors > 0;
            let truncated = truncated || incomplete_corpus;
            let mut response = serde_json::json!({
                "files": files,
                "count": files.len(),
                "truncated": truncated,
                "incomplete_corpus": incomplete_corpus,
                "walk_errors": walk_errors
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
                    "enum": ["function", "struct", "enum", "trait", "impl", "const", "type", "mod", "all"],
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
                if !entry.file_type().is_file()
                    || entry.path_is_symlink()
                    || entry.path().extension() != Some(std::ffi::OsStr::new("rs"))
                {
                    continue;
                }
                let path = entry.path();
                let path_str = path.to_string_lossy();

                // Enforce the per-file path policy before reading: symbol
                // search reads every `.rs` descendant, so a denied
                // subdirectory inside an allowed root must not be read (the
                // root itself was validated up front).
                if crate::safety::source_context::path_contains_private_discovery_state(path)
                    || validate_tool_path(&path_str, &safety).is_err()
                {
                    continue;
                }

                // Skip target/build/dist directories relative to `base_path`
                if has_relative_noise_component(
                    Path::new(base_path),
                    path,
                    &["target", "build", "dist", ".git", "node_modules"],
                ) {
                    continue;
                }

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

                // Mask comments and string/char literals while preserving
                // exact 1:1 line numbering so `// fn foo` and `"fn foo"`
                // are never reported as definitions.
                let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
                    &content,
                    crate::tools::introspect::parser::Language::Rust,
                );
                let mut line_starts = vec![0usize];
                for (idx, b) in masked.bytes().enumerate() {
                    if b == b'\n' {
                        line_starts.push(idx + 1);
                    }
                }

                for (line_num, (raw_line, masked_line)) in
                    content.lines().zip(masked.lines()).enumerate()
                {
                    if masked_line.trim().is_empty() {
                        continue;
                    }
                    let line_offset = line_starts.get(line_num).copied().unwrap_or(0);
                    for (regex, sym_type) in &patterns {
                        if let Some(caps) = regex.captures(masked_line) {
                            let extracted_impl;
                            let symbol_name = if *sym_type == "impl" {
                                extracted_impl =
                                    crate::tools::introspect::parser::parse_rust_impl_targets(
                                        &masked,
                                        line_offset,
                                    )
                                    .map(|(_, target)| target);
                                extracted_impl.as_deref().unwrap_or("")
                            } else {
                                caps.get(1)
                                    .or_else(|| caps.get(2))
                                    .map(|m| m.as_str())
                                    .unwrap_or("")
                            };

                            if symbol_name.is_empty()
                                || !symbol_name.to_lowercase().contains(&name_pattern_lower)
                            {
                                continue;
                            }

                            total_matches += 1;
                            if symbols.len() < max_results {
                                symbols.push(Symbol {
                                    name: symbol_name.to_string(),
                                    symbol_type: sym_type.to_string(),
                                    file: path_str.to_string(),
                                    line: (line_num + 1) as u32,
                                    signature: raw_line.trim().to_string(),
                                });
                            }
                            break;
                        }
                    }
                }
            }

            let incomplete_corpus =
                skipped_large_files > 0 || unreadable_files > 0 || walk_errors > 0;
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

/// Pre-compiled symbol regexes (compiled once, reused forever).
struct SymbolRegexes {
    fn_pattern: Regex,
    struct_pattern: Regex,
    enum_pattern: Regex,
    trait_pattern: Regex,
    impl_pattern: Regex,
    const_pattern: Regex,
    type_pattern: Regex,
    mod_pattern: Regex,
}

static SYMBOL_REGEXES: LazyLock<SymbolRegexes> = LazyLock::new(|| {
    SymbolRegexes {
    fn_pattern: Regex::new(
        r##"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+(?:r#)?(\w+)"##,
    )
    .unwrap(),
    struct_pattern: Regex::new(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+(?:r#)?(\w+)").unwrap(),
    enum_pattern: Regex::new(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?enum\s+(?:r#)?(\w+)").unwrap(),
    trait_pattern: Regex::new(
        r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*trait\s+(?:r#)?(\w+)",
    )
    .unwrap(),
    impl_pattern: Regex::new(
        r"^\s*(?:(?:default|unsafe)\s+)*impl(?:<[^>]*>)?(?:\s+(?:(?:r#)?\w+(?:::(?:r#)?\w+)*(?:<[^>]*>)?\s+for\s+)?(?:r#)?(\w+)|\s+|\s*<)",
    )
    .unwrap(),
    const_pattern: Regex::new(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?const\s+(?:r#)?(\w+)\s*:").unwrap(),
    type_pattern: Regex::new(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?type\s+(?:r#)?(\w+)").unwrap(),
    mod_pattern: Regex::new(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?:r#)?(\w+)").unwrap(),
}
});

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
        "trait" => patterns.push((&sr.trait_pattern, "trait")),
        "impl" => patterns.push((&sr.impl_pattern, "impl")),
        "const" => patterns.push((&sr.const_pattern, "const")),
        "type" => patterns.push((&sr.type_pattern, "type")),
        "mod" => patterns.push((&sr.mod_pattern, "mod")),
        _ => {
            patterns.push((&sr.fn_pattern, "function"));
            patterns.push((&sr.struct_pattern, "struct"));
            patterns.push((&sr.enum_pattern, "enum"));
            patterns.push((&sr.trait_pattern, "trait"));
            patterns.push((&sr.impl_pattern, "impl"));
            patterns.push((&sr.const_pattern, "const"));
            patterns.push((&sr.type_pattern, "type"));
            patterns.push((&sr.mod_pattern, "mod"));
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

        let symbols = SymbolSearch::with_safety_config(permissive_safety());
        let found = symbols
            .execute(json!({"name": "symlink_only_marker", "path": root.path()}))
            .await
            .expect("symbol search");
        assert!(found["symbols"].as_array().expect("symbols").is_empty());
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
