//! Project Intelligence Layer
//!
//! Background indexer providing code intelligence:
//! - File watching for real-time updates
//! - Symbol index for functions, structs, enums
//! - Dependency graph from Cargo.toml
//! - Git state monitoring
//! - Pattern detection for code structure

use crate::analysis::bm25::BM25Index;
use anyhow::Result;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};

// Pre-compiled regexes for Rust symbol indexing (compiled once, reused across calls)
static FN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"^\s*(pub(\s*\([^)]*\))?\s+)?((?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*)fn\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)"##,
    )
    .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static STRUCT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?struct\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static ENUM_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?enum\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static TRAIT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(pub(\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*trait\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static IMPL_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:default|unsafe)\s+)*impl(?:\b|<)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static CONST_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?(?:default\s+)?const\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static STATIC_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(pub(\s*\([^)]*\))?\s+)?((?:(?:default|unsafe|safe)\s+)*)static(?:\s+mut\b)?\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static TYPE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?(?:default\s+)?type\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static MACRO_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?macro_rules!\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});
static MOD_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(pub(\s*\([^)]*\))?\s+)?(?:unsafe\s+)?mod\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap_or_else(|e| panic!("Invalid regex pattern: {e}"))
});

/// Completeness accounting for `ProjectIntelligence::index_files`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCompleteness {
    /// Directory/entry walk errors encountered while traversing the workspace.
    pub walk_errors: usize,
    /// Regular files skipped because broad-discovery open or metadata failed.
    pub skipped_files: usize,
    /// Rust files present in `FileIndex` whose source could not be read for symbols.
    pub unindexed_rust_files: usize,
    /// Rust files where one or more item declarations failed symbol extraction.
    pub partial_symbol_files: usize,
    /// Recognized non-Rust code files present in `FileIndex` whose symbols are
    /// not extracted by the in-tree Rust analyzer.
    #[serde(default)]
    pub unsupported_symbol_files: usize,
}

impl IndexCompleteness {
    /// Whether any file or symbol failed full indexing.
    pub fn is_incomplete(&self) -> bool {
        self.walk_errors > 0
            || self.skipped_files > 0
            || self.unindexed_rust_files > 0
            || self.partial_symbol_files > 0
            || self.unsupported_symbol_files > 0
    }

    /// Total count of walk/file/symbol-parse omissions.
    pub fn omitted_count(&self) -> usize {
        self.walk_errors
            .saturating_add(self.skipped_files)
            .saturating_add(self.unindexed_rust_files)
            .saturating_add(self.partial_symbol_files)
            .saturating_add(self.unsupported_symbol_files)
    }
}

// std::sync::RwLock is intentional here. All ProjectIntelligence methods are synchronous,
// so std::sync::RwLock avoids requiring .await at every lock acquisition. Migrating to
// tokio::sync::RwLock would require making refresh(), search(), index_files(), and all
// accessor call-sites async (~50+ changes) with no functional benefit.

/// Main intelligence hub coordinating all analysis
#[derive(Debug)]
pub struct ProjectIntelligence {
    /// Root directory being indexed
    root: PathBuf,
    /// Symbol index
    symbols: Arc<RwLock<SymbolIndex>>,
    /// Dependency graph
    dependencies: Arc<RwLock<DependencyGraph>>,
    /// Git state
    git_state: Arc<RwLock<GitState>>,
    /// File index
    files: Arc<RwLock<FileIndex>>,
    /// Pattern detector
    patterns: Arc<RwLock<PatternDetector>>,
    /// Completeness counters from the most recent `index_files` pass
    completeness: Arc<RwLock<IndexCompleteness>>,
    /// Last update time
    last_update: DateTime<Utc>,
}

/// Symbol types that can be indexed
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Const,
    Static,
    Type,
    Macro,
    Module,
}

impl SymbolKind {
    /// Icon for display
    pub fn icon(&self) -> &'static str {
        match self {
            SymbolKind::Function => "ƒ",
            SymbolKind::Struct => "◇",
            SymbolKind::Enum => "◆",
            SymbolKind::Trait => "▸",
            SymbolKind::Impl => "▹",
            SymbolKind::Const => "C",
            SymbolKind::Static => "S",
            SymbolKind::Type => "T",
            SymbolKind::Macro => "M",
            SymbolKind::Module => "◫",
        }
    }

    /// Color for display (ANSI code)
    pub fn color(&self) -> &'static str {
        match self {
            SymbolKind::Function => "\x1b[33m",                   // Yellow
            SymbolKind::Struct => "\x1b[36m",                     // Cyan
            SymbolKind::Enum => "\x1b[35m",                       // Magenta
            SymbolKind::Trait => "\x1b[34m",                      // Blue
            SymbolKind::Impl => "\x1b[32m",                       // Green
            SymbolKind::Const | SymbolKind::Static => "\x1b[31m", // Red
            SymbolKind::Type => "\x1b[94m",                       // Light blue
            SymbolKind::Macro => "\x1b[95m",                      // Light magenta
            SymbolKind::Module => "\x1b[37m",                     // White
        }
    }
}

/// A symbol found in the codebase
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Symbol {
    /// Symbol name
    pub name: String,
    /// Symbol kind
    pub kind: SymbolKind,
    /// File containing this symbol
    pub file: PathBuf,
    /// Line number (1-indexed)
    pub line: usize,
    /// Column (1-indexed)
    pub column: usize,
    /// Full signature/declaration
    pub signature: String,
    /// Documentation comment if any
    pub doc: Option<String>,
    /// Visibility (pub, pub(crate), etc.)
    pub visibility: Visibility,
    /// Parent symbol (for nested items)
    pub parent: Option<String>,
}

impl Symbol {
    /// Create a new symbol
    pub fn new(name: String, kind: SymbolKind, file: PathBuf, line: usize) -> Self {
        Self {
            name,
            kind,
            file,
            line,
            column: 1,
            signature: String::new(),
            doc: None,
            visibility: Visibility::Private,
            parent: None,
        }
    }

    /// Set signature
    pub fn with_signature(mut self, signature: String) -> Self {
        self.signature = signature;
        self
    }

    /// Set documentation
    pub fn with_doc(mut self, doc: String) -> Self {
        self.doc = Some(doc);
        self
    }

    /// Set visibility
    pub fn with_visibility(mut self, visibility: Visibility) -> Self {
        self.visibility = visibility;
        self
    }

    /// Set parent
    pub fn with_parent(mut self, parent: String) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Set column
    pub fn with_column(mut self, column: usize) -> Self {
        self.column = column;
        self
    }

    /// Format for display
    pub fn display(&self) -> String {
        format!(
            "{} {} {}:{}",
            self.kind.icon(),
            self.name,
            self.file.display(),
            self.line
        )
    }
}

/// Visibility of a symbol
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Visibility {
    #[default]
    Private,
    Pub,
    PubCrate,
    PubSuper,
    PubIn(String),
}

impl Visibility {
    /// Parse visibility from source
    pub fn parse(s: &str) -> Self {
        if s.starts_with("pub(crate)") {
            Visibility::PubCrate
        } else if s.starts_with("pub(super)") {
            Visibility::PubSuper
        } else if s.starts_with("pub(in") {
            // Extract path
            if let Some(start) = s.find("pub(in ") {
                if let Some(end) = s[start..].find(')') {
                    let path = s[start + 7..start + end].to_string();
                    return Visibility::PubIn(path);
                }
            }
            Visibility::Pub
        } else if s.starts_with("pub") {
            Visibility::Pub
        } else {
            Visibility::Private
        }
    }

    /// Is this public?
    pub fn is_public(&self) -> bool {
        matches!(self, Visibility::Pub)
    }
}

/// Symbol index for the project
#[derive(Debug, Default)]
pub struct SymbolIndex {
    /// All symbols by name
    by_name: HashMap<String, Vec<Symbol>>,
    /// Symbols by file
    by_file: HashMap<PathBuf, Vec<Symbol>>,
    /// Files that were successfully scanned for symbols (including 0-symbol files)
    indexed_files: HashSet<PathBuf>,
    /// Files where one or more item declarations failed symbol extraction
    partial_files: HashSet<PathBuf>,
    /// Symbols by kind
    by_kind: HashMap<SymbolKind, Vec<Symbol>>,
    /// Total count
    count: usize,
    /// BM25 index for ranked search
    bm25: BM25Index,
}

impl SymbolIndex {
    /// Create new empty index
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that `file` was scanned by the symbol indexer, even if it yielded 0 symbols.
    pub fn mark_file_indexed(&mut self, file: PathBuf) {
        self.indexed_files.insert(file);
    }

    /// Check whether `file` was scanned by the symbol indexer.
    pub fn is_file_indexed(&self, file: &Path) -> bool {
        self.indexed_files.contains(file) || self.by_file.contains_key(file)
    }

    /// Record that `file` had one or more item lines that failed symbol extraction.
    pub fn mark_file_partial(&mut self, file: PathBuf) {
        self.partial_files.insert(file);
    }

    /// Check whether `file` had any unparsed item lines during symbol extraction.
    pub fn is_file_partial(&self, file: &Path) -> bool {
        self.partial_files.contains(file)
    }

    /// Add a symbol to the index
    pub fn add(&mut self, symbol: Symbol) {
        // Build searchable text for BM25: name + signature + doc
        let searchable = format!(
            "{} {} {}",
            symbol.name,
            symbol.signature,
            symbol.doc.as_deref().unwrap_or("")
        );
        let doc_id = Self::make_doc_id(&symbol.file, symbol.line, &symbol.name);
        self.bm25.add(&doc_id, searchable);

        self.indexed_files.insert(symbol.file.clone());
        self.by_name
            .entry(symbol.name.clone())
            .or_default()
            .push(symbol.clone());
        self.by_file
            .entry(symbol.file.clone())
            .or_default()
            .push(symbol.clone());
        self.by_kind
            .entry(symbol.kind.clone())
            .or_default()
            .push(symbol);
        self.count += 1;
    }

    /// Search symbols using BM25 ranking (capped at 100 for legacy callers).
    pub fn search(&mut self, query: &str) -> Vec<&Symbol> {
        self.search_with_limit(query, 100).0
    }

    /// Search symbols using BM25 ranking with an explicit `limit`, returning
    /// `(kept_symbols, total_matches, truncated)`.
    pub fn search_with_limit(&mut self, query: &str, limit: usize) -> (Vec<&Symbol>, usize, bool) {
        let bm25_results = self.bm25.search(query, usize::MAX);

        let mut results = Vec::new();
        for result in bm25_results {
            // Parse doc_id using null-byte separator (handles paths with colons)
            if let Some((file_str, line, name)) = Self::parse_doc_id(&result.id) {
                if let Some(symbols) = self.by_name.get(name) {
                    for symbol in symbols {
                        if symbol.file.to_string_lossy() == file_str && symbol.line == line {
                            results.push(symbol);
                            break;
                        }
                    }
                }
            }
        }
        let total_matches = results.len();
        let truncated = total_matches > limit;
        results.truncate(limit);
        (results, total_matches, truncated)
    }

    /// Get symbols by exact name
    pub fn get(&self, name: &str) -> Option<&Vec<Symbol>> {
        self.by_name.get(name)
    }

    /// Get symbols in a file
    pub fn in_file(&self, file: &Path) -> Option<&Vec<Symbol>> {
        self.by_file.get(file)
    }

    /// Get symbols of a specific kind
    pub fn of_kind(&self, kind: &SymbolKind) -> Option<&Vec<Symbol>> {
        self.by_kind.get(kind)
    }

    /// Get all functions
    pub fn functions(&self) -> Vec<&Symbol> {
        self.by_kind
            .get(&SymbolKind::Function)
            .map(|v| v.iter().collect())
            .unwrap_or_default()
    }

    /// Get all structs
    pub fn structs(&self) -> Vec<&Symbol> {
        self.by_kind
            .get(&SymbolKind::Struct)
            .map(|v| v.iter().collect())
            .unwrap_or_default()
    }

    /// Total symbol count
    pub fn len(&self) -> usize {
        self.count
    }

    /// Is empty
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Clear the index
    pub fn clear(&mut self) {
        self.by_name.clear();
        self.by_file.clear();
        self.indexed_files.clear();
        self.partial_files.clear();
        self.by_kind.clear();
        self.bm25.clear();
        self.count = 0;
    }

    /// Remove symbols from a file
    pub fn remove_file(&mut self, file: &Path) {
        self.indexed_files.remove(file);
        self.partial_files.remove(file);
        if let Some(symbols) = self.by_file.remove(file) {
            let removed_count = symbols.len();
            for symbol in &symbols {
                // Remove from BM25 index
                let doc_id = Self::make_doc_id(&symbol.file, symbol.line, &symbol.name);
                self.bm25.remove_all(&doc_id);

                if let Some(by_name) = self.by_name.get_mut(&symbol.name) {
                    by_name.retain(|s| s.file != file);
                }
                if let Some(by_kind) = self.by_kind.get_mut(&symbol.kind) {
                    by_kind.retain(|s| s.file != file);
                }
            }
            self.count = self.count.saturating_sub(removed_count);
        }
    }

    /// Create a stable document ID for BM25 (uses \x00 as separator to avoid path issues)
    fn make_doc_id(file: &Path, line: usize, name: &str) -> String {
        format!("{}\x00{}\x00{}", file.display(), line, name)
    }

    /// Parse a document ID back into components
    fn parse_doc_id(doc_id: &str) -> Option<(&str, usize, &str)> {
        let parts: Vec<&str> = doc_id.splitn(3, '\x00').collect();
        if parts.len() == 3 {
            let line = parts[1].parse().ok()?;
            Some((parts[0], line, parts[2]))
        } else {
            None
        }
    }
}

/// Dependency information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    /// Crate name
    pub name: String,
    /// Version requirement
    pub version: String,
    /// Features enabled
    pub features: Vec<String>,
    /// Is optional
    pub optional: bool,
    /// Is dev dependency
    pub dev: bool,
    /// Is build dependency
    pub build: bool,
}

impl Dependency {
    /// Create a new dependency
    pub fn new(name: String, version: String) -> Self {
        Self {
            name,
            version,
            features: Vec::new(),
            optional: false,
            dev: false,
            build: false,
        }
    }

    /// Add features
    pub fn with_features(mut self, features: Vec<String>) -> Self {
        self.features = features;
        self
    }

    /// Mark as optional
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// Mark as dev dependency
    pub fn dev(mut self) -> Self {
        self.dev = true;
        self
    }

    /// Mark as build dependency
    pub fn build(mut self) -> Self {
        self.build = true;
        self
    }
}

/// Dependency graph from Cargo.toml
#[derive(Debug, Default)]
pub struct DependencyGraph {
    /// Direct dependencies
    pub dependencies: Vec<Dependency>,
    /// Dev dependencies
    pub dev_dependencies: Vec<Dependency>,
    /// Build dependencies
    pub build_dependencies: Vec<Dependency>,
    /// Package name
    pub package_name: Option<String>,
    /// Package version
    pub package_version: Option<String>,
    /// Features defined
    pub features: HashMap<String, Vec<String>>,
}

impl DependencyGraph {
    /// Create new empty graph
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse from Cargo.toml content
    pub fn parse(content: &str) -> Result<Self> {
        let value: toml::Value = toml::from_str(content)?;
        let mut graph = Self::new();

        // Parse package info
        if let Some(package) = value.get("package") {
            if let Some(name) = package.get("name").and_then(|v| v.as_str()) {
                graph.package_name = Some(name.to_string());
            }
            if let Some(version) = package.get("version").and_then(|v| v.as_str()) {
                graph.package_version = Some(version.to_string());
            }
        }

        // Parse dependencies
        if let Some(deps) = value.get("dependencies") {
            graph.dependencies = Self::parse_deps(deps)?;
        }

        // Parse dev-dependencies
        if let Some(deps) = value.get("dev-dependencies") {
            graph.dev_dependencies = Self::parse_deps(deps)?;
            for dep in &mut graph.dev_dependencies {
                dep.dev = true;
            }
        }

        // Parse build-dependencies
        if let Some(deps) = value.get("build-dependencies") {
            graph.build_dependencies = Self::parse_deps(deps)?;
            for dep in &mut graph.build_dependencies {
                dep.build = true;
            }
        }

        // Parse features
        if let Some(features) = value.get("features").and_then(|v| v.as_table()) {
            for (name, value) in features {
                if let Some(arr) = value.as_array() {
                    let deps: Vec<String> = arr
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect();
                    graph.features.insert(name.clone(), deps);
                }
            }
        }

        Ok(graph)
    }

    /// Parse dependencies section
    fn parse_deps(deps: &toml::Value) -> Result<Vec<Dependency>> {
        let mut result = Vec::new();

        if let Some(table) = deps.as_table() {
            for (name, value) in table {
                let dep = match value {
                    toml::Value::String(version) => Dependency::new(name.clone(), version.clone()),
                    toml::Value::Table(t) => {
                        let version = t
                            .get("version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("*")
                            .to_string();
                        let mut dep = Dependency::new(name.clone(), version);

                        if let Some(features) = t.get("features").and_then(|v| v.as_array()) {
                            dep.features = features
                                .iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect();
                        }

                        if let Some(optional) = t.get("optional").and_then(|v| v.as_bool()) {
                            dep.optional = optional;
                        }

                        dep
                    }
                    _ => continue,
                };
                result.push(dep);
            }
        }

        Ok(result)
    }

    /// Get all dependencies (direct + dev + build)
    pub fn all(&self) -> Vec<&Dependency> {
        self.dependencies
            .iter()
            .chain(self.dev_dependencies.iter())
            .chain(self.build_dependencies.iter())
            .collect()
    }

    /// Find dependency by name
    pub fn find(&self, name: &str) -> Option<&Dependency> {
        self.all().into_iter().find(|d| d.name == name)
    }

    /// Count all dependencies
    pub fn count(&self) -> usize {
        self.dependencies.len() + self.dev_dependencies.len() + self.build_dependencies.len()
    }
}

/// Git state for the project
#[derive(Debug, Default)]
pub struct GitState {
    /// Current branch
    pub branch: Option<String>,
    /// Current commit hash
    pub commit: Option<String>,
    /// Is the repo dirty (uncommitted changes)
    pub dirty: bool,
    /// Untracked files
    pub untracked: Vec<PathBuf>,
    /// Modified files
    pub modified: Vec<PathBuf>,
    /// Staged files
    pub staged: Vec<PathBuf>,
    /// Remote tracking branch
    pub remote: Option<String>,
    /// Commits ahead of remote
    pub ahead: usize,
    /// Commits behind remote
    pub behind: usize,
}

impl GitState {
    /// Create new state
    pub fn new() -> Self {
        Self::default()
    }

    /// Update from git repository
    pub fn update(&mut self, repo_path: &Path) -> Result<()> {
        let repo = git2::Repository::open(repo_path)?;
        // A repository whose config relocates its work tree (`core.worktree`)
        // would list files outside the workspace.
        crate::safety::git_exec::ensure_work_tree_is_checkout(
            &repo,
            repo_path,
            crate::safety::git_exec::GitScope::Internal,
        )?;

        // Get current branch
        if let Ok(head) = repo.head() {
            if head.is_branch() {
                self.branch = head.shorthand().ok().map(String::from);
            }
            if let Some(oid) = head.target() {
                self.commit = Some(oid.to_string());
            }
        }

        // Get status
        let statuses = repo.statuses(None)?;
        self.untracked.clear();
        self.modified.clear();
        self.staged.clear();

        for entry in statuses.iter() {
            if let Ok(path) = entry.path() {
                let path = PathBuf::from(path);
                let status = entry.status();

                if status.is_wt_new() {
                    self.untracked.push(path.clone());
                }
                if status.is_wt_modified() || status.is_wt_deleted() {
                    self.modified.push(path.clone());
                }
                if status.is_index_new() || status.is_index_modified() || status.is_index_deleted()
                {
                    self.staged.push(path);
                }
            }
        }

        self.dirty =
            !self.untracked.is_empty() || !self.modified.is_empty() || !self.staged.is_empty();

        Ok(())
    }

    /// Get status summary
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();

        if let Some(ref branch) = self.branch {
            parts.push(format!("on {}", branch));
        }

        if self.dirty {
            let changes = self.modified.len() + self.staged.len();
            parts.push(format!("{} changes", changes));
        }

        if !self.untracked.is_empty() {
            parts.push(format!("{} untracked", self.untracked.len()));
        }

        if self.ahead > 0 {
            parts.push(format!("↑{}", self.ahead));
        }

        if self.behind > 0 {
            parts.push(format!("↓{}", self.behind));
        }

        parts.join(", ")
    }
}

/// File index entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    /// File path
    pub path: PathBuf,
    /// File size in bytes
    pub size: u64,
    /// Last modified time
    pub modified: DateTime<Utc>,
    /// File type/extension
    pub extension: Option<String>,
    /// Language detected
    pub language: Option<String>,
    /// Line count
    pub lines: Option<usize>,
}

impl FileEntry {
    /// Create from path
    pub fn from_path(path: PathBuf) -> Result<Self> {
        let metadata = std::fs::symlink_metadata(&path)?;
        if !metadata.is_file() {
            anyhow::bail!("Refusing non-regular file: {}", path.display());
        }
        let modified = metadata.modified()?.into();
        let extension = path.extension().map(|e| e.to_string_lossy().to_string());
        let language = extension.as_ref().and_then(|e| detect_language(e));

        Ok(Self {
            path,
            size: metadata.len(),
            modified,
            extension,
            language,
            lines: None,
        })
    }

    /// Count lines in file
    pub fn count_lines(&mut self) -> Result<usize> {
        let content = crate::tools::file::read_to_string_capped(
            &self.path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )?;
        let count = content.lines().count();
        self.lines = Some(count);
        Ok(count)
    }
}

/// Detect language from extension
pub fn detect_language(ext: &str) -> Option<String> {
    let lang = match ext.to_lowercase().as_str() {
        "rs" => "Rust",
        "py" => "Python",
        "js" => "JavaScript",
        "ts" => "TypeScript",
        "tsx" | "jsx" => "React",
        "go" => "Go",
        "java" => "Java",
        "c" | "h" => "C",
        "cpp" | "hpp" | "cc" | "cxx" => "C++",
        "rb" => "Ruby",
        "php" => "PHP",
        "swift" => "Swift",
        "kt" | "kts" => "Kotlin",
        "scala" => "Scala",
        "hs" => "Haskell",
        "ml" | "mli" => "OCaml",
        "ex" | "exs" => "Elixir",
        "erl" | "hrl" => "Erlang",
        "clj" | "cljs" => "Clojure",
        "lua" => "Lua",
        "r" => "R",
        "sql" => "SQL",
        "sh" | "bash" | "zsh" => "Shell",
        "md" | "markdown" => "Markdown",
        "json" => "JSON",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "xml" => "XML",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "scss" | "sass" => "SASS",
        "vue" => "Vue",
        "svelte" => "Svelte",
        _ => return None,
    };
    Some(lang.to_string())
}

/// True when `path` / `detected_language` denotes a source-code file in a
/// language other than Rust (excluding docs, configs, markup, and stylesheets
/// such as `Cargo.toml`, `README.md`, JSON, YAML, XML, HTML, and CSS).
fn is_non_rust_code_file(path: &Path, detected_language: Option<&str>) -> bool {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("rs"))
    {
        return false;
    }
    let detected_is_code = detected_language.is_some_and(|lang| {
        !matches!(
            lang,
            "Rust" | "Markdown" | "JSON" | "YAML" | "TOML" | "XML" | "HTML" | "CSS" | "SASS"
        )
    });
    detected_is_code || crate::tools::introspect::CodeIntrospect::is_source_file(path)
}

/// File index for the project
#[derive(Debug, Default)]
pub struct FileIndex {
    /// All files
    files: HashMap<PathBuf, FileEntry>,
    /// Files by extension
    by_extension: HashMap<String, Vec<PathBuf>>,
    /// Files by language
    by_language: HashMap<String, Vec<PathBuf>>,
}

impl FileIndex {
    /// Create new index
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a file to the index
    pub fn add(&mut self, entry: FileEntry) {
        let path = entry.path.clone();

        if let Some(ext) = &entry.extension {
            self.by_extension
                .entry(ext.clone())
                .or_default()
                .push(path.clone());
        }

        if let Some(lang) = &entry.language {
            self.by_language
                .entry(lang.clone())
                .or_default()
                .push(path.clone());
        }

        self.files.insert(path, entry);
    }

    /// Get file by path
    pub fn get(&self, path: &Path) -> Option<&FileEntry> {
        self.files.get(path)
    }

    /// Get files by extension
    pub fn by_extension(&self, ext: &str) -> Vec<&FileEntry> {
        self.by_extension
            .get(ext)
            .map(|paths| paths.iter().filter_map(|p| self.files.get(p)).collect())
            .unwrap_or_default()
    }

    /// Get files by language
    pub fn by_language(&self, lang: &str) -> Vec<&FileEntry> {
        self.by_language
            .get(lang)
            .map(|paths| paths.iter().filter_map(|p| self.files.get(p)).collect())
            .unwrap_or_default()
    }

    /// Remove file from index
    pub fn remove(&mut self, path: &Path) {
        if let Some(entry) = self.files.remove(path) {
            if let Some(ext) = &entry.extension {
                if let Some(paths) = self.by_extension.get_mut(ext) {
                    paths.retain(|p| p != path);
                }
            }
            if let Some(lang) = &entry.language {
                if let Some(paths) = self.by_language.get_mut(lang) {
                    paths.retain(|p| p != path);
                }
            }
        }
    }

    /// Total file count
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Is empty
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Clear index
    pub fn clear(&mut self) {
        self.files.clear();
        self.by_extension.clear();
        self.by_language.clear();
    }

    /// Get language statistics
    pub fn language_stats(&self) -> HashMap<String, usize> {
        self.by_language
            .iter()
            .map(|(lang, paths)| (lang.clone(), paths.len()))
            .collect()
    }
}

/// Code pattern detection
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodePattern {
    /// Pattern name
    pub name: String,
    /// Description
    pub description: String,
    /// Category
    pub category: PatternCategory,
    /// Locations where this pattern was found
    pub locations: Vec<PatternLocation>,
}

impl CodePattern {
    /// Create new pattern
    pub fn new(name: String, description: String, category: PatternCategory) -> Self {
        Self {
            name,
            description,
            category,
            locations: Vec::new(),
        }
    }

    /// Add a location
    pub fn add_location(&mut self, file: PathBuf, line: usize, snippet: String) {
        self.locations.push(PatternLocation {
            file,
            line,
            snippet,
        });
    }
}

/// Pattern category
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PatternCategory {
    Design,      // Design patterns (singleton, factory, etc.)
    AntiPattern, // Bad practices
    Convention,  // Coding conventions
    Security,    // Security-related patterns
    Performance, // Performance patterns
    Testing,     // Testing patterns
}

impl PatternCategory {
    /// Icon for category
    pub fn icon(&self) -> &'static str {
        match self {
            PatternCategory::Design => "🏗️",
            PatternCategory::AntiPattern => "⚠️",
            PatternCategory::Convention => "📏",
            PatternCategory::Security => "🔒",
            PatternCategory::Performance => "⚡",
            PatternCategory::Testing => "🧪",
        }
    }
}

/// Location of a pattern match
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternLocation {
    pub file: PathBuf,
    pub line: usize,
    pub snippet: String,
}

/// Pattern detector for code analysis
#[derive(Debug, Default)]
pub struct PatternDetector {
    /// Detected patterns
    patterns: Vec<CodePattern>,
    /// Pattern rules
    rules: Vec<PatternRule>,
}

/// Rule for detecting patterns
#[derive(Debug, Clone)]
pub struct PatternRule {
    /// Pattern name
    pub name: String,
    /// Category
    pub category: PatternCategory,
    /// Description
    pub description: String,
    /// Regex pattern
    pub regex: Regex,
}

impl PatternRule {
    /// Create a new rule
    pub fn new(
        name: &str,
        category: PatternCategory,
        description: &str,
        pattern: &str,
    ) -> Result<Self> {
        Ok(Self {
            name: name.to_string(),
            category,
            description: description.to_string(),
            regex: Regex::new(pattern)?,
        })
    }
}

impl PatternDetector {
    /// Create new detector with default rules
    pub fn new() -> Self {
        let mut detector = Self::default();
        detector.add_default_rules();
        detector
    }

    /// Add default pattern rules
    fn add_default_rules(&mut self) {
        // Unwrap usage (potential panic)
        if let Ok(rule) = PatternRule::new(
            "unwrap_usage",
            PatternCategory::AntiPattern,
            "Direct .unwrap() calls can panic",
            r"\.unwrap\(\)",
        ) {
            self.rules.push(rule);
        }

        // TODO comments
        if let Ok(rule) = PatternRule::new(
            "todo_comment",
            PatternCategory::Convention,
            "TODO comments indicate unfinished work",
            r"(?i)//\s*TODO:",
        ) {
            self.rules.push(rule);
        }

        // FIXME comments
        if let Ok(rule) = PatternRule::new(
            "fixme_comment",
            PatternCategory::Convention,
            "FIXME comments indicate bugs or issues",
            r"(?i)//\s*FIXME:",
        ) {
            self.rules.push(rule);
        }

        // Unsafe blocks
        if let Ok(rule) = PatternRule::new(
            "unsafe_block",
            PatternCategory::Security,
            "Unsafe blocks require careful review",
            r"unsafe\s*\{",
        ) {
            self.rules.push(rule);
        }

        // Clone in loop
        if let Ok(rule) = PatternRule::new(
            "clone_in_loop",
            PatternCategory::Performance,
            "Cloning in loops can be expensive",
            r"for\s+.*\{[^}]*\.clone\(\)",
        ) {
            self.rules.push(rule);
        }

        // Test function
        if let Ok(rule) = PatternRule::new(
            "test_function",
            PatternCategory::Testing,
            "Test functions",
            r"#\[test\]",
        ) {
            self.rules.push(rule);
        }
    }

    /// Analyze content for patterns
    pub fn analyze(&mut self, file: &Path, content: &str) {
        for rule in &self.rules {
            for (line_num, line) in content.lines().enumerate() {
                if rule.regex.is_match(line) {
                    // Find or create pattern
                    let pattern = self.patterns.iter_mut().find(|p| p.name == rule.name);

                    if let Some(pattern) = pattern {
                        pattern.add_location(file.to_path_buf(), line_num + 1, line.to_string());
                    } else {
                        let mut pattern = CodePattern::new(
                            rule.name.clone(),
                            rule.description.clone(),
                            rule.category.clone(),
                        );
                        pattern.add_location(file.to_path_buf(), line_num + 1, line.to_string());
                        self.patterns.push(pattern);
                    }
                }
            }
        }
    }

    /// Get all detected patterns
    pub fn patterns(&self) -> &[CodePattern] {
        &self.patterns
    }

    /// Get patterns by category
    pub fn by_category(&self, category: &PatternCategory) -> Vec<&CodePattern> {
        self.patterns
            .iter()
            .filter(|p| &p.category == category)
            .collect()
    }

    /// Get anti-patterns (issues to fix)
    pub fn anti_patterns(&self) -> Vec<&CodePattern> {
        self.by_category(&PatternCategory::AntiPattern)
    }

    /// Clear detected patterns
    pub fn clear(&mut self) {
        self.patterns.clear();
    }

    /// Add custom rule
    pub fn add_rule(&mut self, rule: PatternRule) {
        self.rules.push(rule);
    }

    /// Summary of findings
    pub fn summary(&self) -> HashMap<PatternCategory, usize> {
        let mut result = HashMap::new();
        for pattern in &self.patterns {
            *result.entry(pattern.category.clone()).or_insert(0) += pattern.locations.len();
        }
        result
    }
}

impl ProjectIntelligence {
    /// Create new intelligence for a project root
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            symbols: Arc::new(RwLock::new(SymbolIndex::new())),
            dependencies: Arc::new(RwLock::new(DependencyGraph::new())),
            git_state: Arc::new(RwLock::new(GitState::new())),
            files: Arc::new(RwLock::new(FileIndex::new())),
            patterns: Arc::new(RwLock::new(PatternDetector::new())),
            completeness: Arc::new(RwLock::new(IndexCompleteness::default())),
            last_update: Utc::now(),
        }
    }

    /// Completeness counters recorded during the latest `index_files` pass.
    pub fn completeness(&self) -> IndexCompleteness {
        self.completeness.read().map(|c| *c).unwrap_or_default()
    }

    /// Get project root
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Get symbol index
    pub fn symbols(&self) -> &Arc<RwLock<SymbolIndex>> {
        &self.symbols
    }

    /// Get dependency graph
    pub fn dependencies(&self) -> &Arc<RwLock<DependencyGraph>> {
        &self.dependencies
    }

    /// Get git state
    pub fn git_state(&self) -> &Arc<RwLock<GitState>> {
        &self.git_state
    }

    /// Get file index
    pub fn files(&self) -> &Arc<RwLock<FileIndex>> {
        &self.files
    }

    /// Get pattern detector
    pub fn patterns(&self) -> &Arc<RwLock<PatternDetector>> {
        &self.patterns
    }

    /// Refresh all indexes
    pub fn refresh(&mut self) -> Result<()> {
        // Update git state
        if let Ok(mut git) = self.git_state.write() {
            let _ = git.update(&self.root);
        }

        // Parse Cargo.toml
        let cargo_path = self.root.join("Cargo.toml");
        if let Ok(file) = crate::safety::source_context::open_broad_discovery_regular(&cargo_path) {
            if let Ok(content) = crate::tools::file::read_handle_to_string_capped(
                file,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            ) {
                if let Ok(deps) = DependencyGraph::parse(&content) {
                    if let Ok(mut graph) = self.dependencies.write() {
                        *graph = deps;
                    }
                }
            }
        }

        // Index files
        self.index_files()?;

        self.last_update = Utc::now();
        Ok(())
    }

    /// Index all files in the project
    fn index_files(&mut self) -> Result<()> {
        use walkdir::WalkDir;

        let mut file_index = self
            .files
            .write()
            .map_err(|_| anyhow::anyhow!("Lock error"))?;
        let mut symbol_index = self
            .symbols
            .write()
            .map_err(|_| anyhow::anyhow!("Lock error"))?;
        let mut pattern_detector = self
            .patterns
            .write()
            .map_err(|_| anyhow::anyhow!("Lock error"))?;

        let mut completeness_guard = self
            .completeness
            .write()
            .map_err(|_| anyhow::anyhow!("Lock error"))?;

        file_index.clear();
        symbol_index.clear();
        pattern_detector.clear();
        let mut completeness = IndexCompleteness::default();

        if crate::safety::source_context::discovery_root_is_private(&self.root) {
            completeness.walk_errors = completeness.walk_errors.saturating_add(1);
        }

        let pruned_skipped = std::cell::Cell::new(0usize);
        for entry in WalkDir::new(&self.root).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return !crate::safety::source_context::discovery_root_is_private(e.path());
            }
            if e.path_is_symlink() || e.file_type().is_symlink() {
                return true;
            }
            if e.file_type().is_dir()
                && crate::safety::source_context::is_private_discovery_dir_name(e.file_name())
            {
                let is_active_worktree_git =
                    e.depth() == 1 && e.file_type().is_dir() && e.file_name() == ".git";
                if !is_active_worktree_git {
                    pruned_skipped.set(pruned_skipped.get().saturating_add(1));
                }
                return false;
            }
            if e.file_type().is_dir()
                && (e.file_name() == "target" || e.file_name() == "node_modules")
            {
                return false;
            }
            if crate::evolve::graph::is_dot_directory_name(e.file_name()) {
                let is_silent_regular_dot_file = e.file_type().is_file()
                    && e.file_name().to_str().is_some()
                    && !crate::safety::source_context::is_private_discovery_dir_name(e.file_name())
                    && !crate::tools::introspect::CodeIntrospect::is_source_file(e.path())
                    && crate::safety::source_context::broad_discovery_file_is_safe(e.path());
                if !is_silent_regular_dot_file {
                    pruned_skipped.set(pruned_skipped.get().saturating_add(1));
                }
                return false;
            }
            if e.file_type().is_dir() && std::fs::symlink_metadata(e.path().join(".git")).is_ok() {
                pruned_skipped.set(pruned_skipped.get().saturating_add(1));
                return false;
            }
            true
        }) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    completeness.walk_errors = completeness.walk_errors.saturating_add(1);
                    continue;
                }
            };
            if entry.depth() == 0 {
                if entry.path_is_symlink()
                    || entry.file_type().is_symlink()
                    || !entry.file_type().is_dir()
                {
                    completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                }
                continue;
            }
            if entry.path_is_symlink() || entry.file_type().is_symlink() {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            }
            if entry.file_type().is_dir() {
                continue;
            }
            if !entry.file_type().is_file() {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            }
            let path = entry.path().to_path_buf();
            if path.to_str().is_none() {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            }
            let Ok(file) = crate::safety::source_context::open_broad_discovery_regular(&path)
            else {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            };
            let Ok(metadata) = file.metadata() else {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            };
            let Ok(modified) = metadata.modified() else {
                completeness.skipped_files = completeness.skipped_files.saturating_add(1);
                continue;
            };
            let extension = path.extension().and_then(|e| e.to_str()).map(String::from);
            let language = extension.as_ref().and_then(|e| detect_language(e));
            let is_rust_file = extension
                .as_deref()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"));
            let is_unsupported_code_file =
                !is_rust_file && is_non_rust_code_file(&path, language.as_deref());
            file_index.add(FileEntry {
                path: path.clone(),
                size: metadata.len(),
                modified: modified.into(),
                extension,
                language,
                lines: None,
            });

            // Index Rust files for symbols and patterns from the same
            // descriptor whose link count was checked above.
            if is_rust_file {
                if let Ok(content) = crate::tools::file::read_handle_to_string_capped(
                    file,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                ) {
                    symbol_index.mark_file_indexed(path.clone());
                    let canon_opt = path.canonicalize().ok();
                    if let Some(canon) = &canon_opt {
                        symbol_index.mark_file_indexed(canon.clone());
                    }
                    if self.index_rust_symbols_checked(&mut symbol_index, &path, &content) {
                        completeness.partial_symbol_files =
                            completeness.partial_symbol_files.saturating_add(1);
                        symbol_index.mark_file_partial(path.clone());
                        if let Some(canon) = canon_opt {
                            symbol_index.mark_file_partial(canon);
                        }
                    }
                    pattern_detector.analyze(&path, &content);
                } else {
                    completeness.unindexed_rust_files =
                        completeness.unindexed_rust_files.saturating_add(1);
                }
            } else if is_unsupported_code_file {
                completeness.unsupported_symbol_files =
                    completeness.unsupported_symbol_files.saturating_add(1);
            }
        }

        completeness.skipped_files = completeness
            .skipped_files
            .saturating_add(pruned_skipped.get());
        *completeness_guard = completeness;
        Ok(())
    }

    /// Extract Rust symbols from in-memory source text alongside a `partial`
    /// flag that is `true` when any item declaration failed extraction.
    pub fn extract_rust_symbols_checked(file: &Path, content: &str) -> (Vec<Symbol>, bool) {
        let mut extracted = Vec::new();
        let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
            content,
            crate::tools::introspect::parser::Language::Rust,
        );
        let (attr_masked, has_unclosed_attr) =
            crate::tools::introspect::parser::mask_rust_attributes_preserving_layout(&masked);
        let (attr_masked, has_unbalanced_macro) =
            crate::tools::introspect::parser::mask_rust_macro_bodies_preserving_layout(
                &attr_masked,
            );
        let (clauses, has_unbalanced_group) =
            crate::tools::introspect::parser::split_rust_masked_clauses(&attr_masked);
        let mut partial = has_unclosed_attr || has_unbalanced_macro || has_unbalanced_group;
        let raw_lines: Vec<&str> = content.lines().collect();

        for clause_entry in clauses {
            let line_idx = clause_entry.line_idx;
            let line_num = line_idx + 1;
            let clause_abs_offset = clause_entry.abs_offset;
            let clause = clause_entry.text;
            let leading_ws = clause.len() - clause.trim_start().len();
            let raw_line = raw_lines.get(line_idx).copied().unwrap_or("");
            let is_existential_impl =
                crate::tools::introspect::parser::is_existential_impl_position(
                    &attr_masked[..clause_abs_offset],
                );
            let mut trailing_scan_offset: Option<usize> = None;

            // Functions
            if let Some(caps) = FN_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(4).is_some();
                let name = caps.get(5).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && advance_past_optional_generics(&attr_masked, end_idx)
                        .is_some_and(|cur| attr_masked.as_bytes().get(cur) == Some(&b'('))
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Function,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Structs
            else if let Some(caps) = STRUCT_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && advance_past_optional_generics(&attr_masked, end_idx).is_some_and(|cur| {
                        matches!(attr_masked.as_bytes().get(cur), Some(b'{' | b'(' | b';'))
                            || starts_with_keyword_at(&attr_masked, cur, "where")
                    })
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Struct,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Enums
            else if let Some(caps) = ENUM_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && advance_past_optional_generics(&attr_masked, end_idx).is_some_and(|cur| {
                        attr_masked.as_bytes().get(cur) == Some(&b'{')
                            || starts_with_keyword_at(&attr_masked, cur, "where")
                    })
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Enum,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Traits (`trait`, `unsafe trait`, `auto trait`)
            else if let Some(caps) = TRAIT_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && advance_past_optional_generics(&attr_masked, end_idx).is_some_and(|cur| {
                        matches!(attr_masked.as_bytes().get(cur), Some(b'{' | b':' | b'='))
                            || starts_with_keyword_at(&attr_masked, cur, "where")
                    })
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Trait,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Impls (`impl<...>`, `unsafe impl<...>`, `default impl<...>` with balanced `<>`)
            else if let Some(m) = (!is_existential_impl)
                .then(|| IMPL_HEADER_REGEX.find(clause))
                .flatten()
            {
                trailing_scan_offset = Some(
                    m.end()
                        .saturating_sub(usize::from(m.as_str().ends_with('<'))),
                );
                let target = if impl_header_has_open_brace(&attr_masked, clause_abs_offset) {
                    crate::tools::introspect::parser::parse_rust_impl_targets(
                        &attr_masked,
                        clause_abs_offset,
                    )
                } else {
                    None
                };
                if let Some((_, target_name)) = target {
                    extracted.push(
                        Symbol::new(target_name, SymbolKind::Impl, file.to_path_buf(), line_num)
                            .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Constants (`const`, `default const`, including `const _: ...`)
            else if let Some(caps) = CONST_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, true)
                    && advance_past_optional_generics(&attr_masked, end_idx).is_some_and(|cur| {
                        attr_masked.as_bytes().get(cur) == Some(&b':')
                            && has_balanced_semicolon_end(&attr_masked, cur + 1)
                    })
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Const,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Statics (`static`, `default static`, `unsafe static`, `safe static`, `static mut`)
            else if let Some(caps) = STATIC_REGEX.captures(clause) {
                let vis_raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let quals_raw = caps.get(3).map(|m| m.as_str()).unwrap_or("");
                let is_raw = caps.get(4).is_some();
                let name = caps.get(5).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                let end_idx = clause_abs_offset + local_end;
                let cur = skip_ascii_ws(&attr_masked, end_idx);
                let is_static_move_closure = vis_raw.trim().is_empty()
                    && quals_raw.trim().is_empty()
                    && !is_raw
                    && name == "move"
                    && attr_masked.as_bytes().get(cur) == Some(&b'|');
                if !is_static_move_closure {
                    trailing_scan_offset = Some(local_end);
                    if is_valid_rust_symbol_name(is_raw, name, false)
                        && attr_masked.as_bytes().get(cur) == Some(&b':')
                        && has_balanced_semicolon_end(&attr_masked, cur + 1)
                    {
                        let vis = Visibility::parse(vis_raw);
                        extracted.push(
                            Symbol::new(
                                name.to_string(),
                                SymbolKind::Static,
                                file.to_path_buf(),
                                line_num,
                            )
                            .with_visibility(vis)
                            .with_signature(raw_line.trim().to_string()),
                        );
                    } else {
                        partial = true;
                    }
                }
            }
            // Type aliases and associated types (`type`, `default type`)
            else if let Some(caps) = TYPE_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && advance_past_optional_generics(&attr_masked, end_idx).is_some_and(|cur| {
                        (matches!(attr_masked.as_bytes().get(cur), Some(b'=' | b':' | b';'))
                            || starts_with_keyword_at(&attr_masked, cur, "where"))
                            && has_balanced_semicolon_end(&attr_masked, cur)
                    })
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Type,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Macros
            else if let Some(caps) = MACRO_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                let cur = skip_ascii_ws(&attr_masked, end_idx);
                if is_valid_rust_symbol_name(is_raw, name, false)
                    && matches!(attr_masked.as_bytes().get(cur), Some(b'{' | b'(' | b'['))
                {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Macro,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            }
            // Modules (`mod name;` and `mod name { ... }`)
            else if let Some(caps) = MOD_REGEX.captures(clause) {
                let vis = Visibility::parse(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let is_raw = caps.get(3).is_some();
                let name = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let local_end = caps.get(0).map(|m| m.end()).unwrap_or(0);
                trailing_scan_offset = Some(local_end);
                let end_idx = clause_abs_offset + local_end;
                let cur = skip_ascii_ws(&attr_masked, end_idx);
                let valid_mod_body = match attr_masked.as_bytes().get(cur).copied() {
                    Some(b';') => true,
                    Some(b'{') => has_balanced_brace_block_end(&attr_masked, cur),
                    _ => false,
                };
                if is_valid_rust_symbol_name(is_raw, name, false) && valid_mod_body {
                    extracted.push(
                        Symbol::new(
                            name.to_string(),
                            SymbolKind::Module,
                            file.to_path_buf(),
                            line_num,
                        )
                        .with_visibility(vis)
                        .with_signature(raw_line.trim().to_string()),
                    );
                } else {
                    partial = true;
                }
            } else {
                let fallback_scan =
                    if is_existential_impl && clause.trim_start().starts_with("impl") {
                        leading_ws + 4
                    } else {
                        0
                    };
                if crate::tools::introspect::parser::line_has_unparsed_rust_fn(clause)
                    || (!is_existential_impl && line_has_unparsed_non_fn_item(clause))
                    || crate::tools::introspect::parser::clause_has_trailing_unparsed_rust_decl(
                        clause,
                        fallback_scan,
                    )
                {
                    partial = true;
                }
            }

            if let Some(scan_after) = trailing_scan_offset {
                if crate::tools::introspect::parser::clause_has_trailing_unparsed_rust_decl(
                    clause, scan_after,
                ) {
                    partial = true;
                }
            }
        }
        (extracted, partial)
    }

    /// Extract Rust symbols from in-memory source text (used by both disk
    /// indexing and `textDocument/didOpen` buffers in `SelfwareLspServer`).
    pub fn extract_rust_symbols(file: &Path, content: &str) -> Vec<Symbol> {
        Self::extract_rust_symbols_checked(file, content).0
    }

    /// Index symbols from Rust source, returning `true` if any item line failed extraction.
    fn index_rust_symbols_checked(
        &self,
        index: &mut SymbolIndex,
        file: &Path,
        content: &str,
    ) -> bool {
        let (symbols, partial) = Self::extract_rust_symbols_checked(file, content);
        for symbol in symbols {
            index.add(symbol);
        }
        partial
    }

    /// Index symbols from Rust source
    #[cfg_attr(not(test), allow(dead_code))]
    fn index_rust_symbols(&self, index: &mut SymbolIndex, file: &Path, content: &str) {
        let _ = self.index_rust_symbols_checked(index, file, content);
    }

    /// Get last update time
    pub fn last_update(&self) -> DateTime<Utc> {
        self.last_update
    }

    /// Search workspace symbols with an explicit post-filter limit, returning
    /// `(kept_symbols, total_matches, raw_matches, filtered_out, truncated)` so
    /// callers never mistake a 100-item BM25 slice, trust-filtered drops, or an
    /// incomplete workspace index for the complete match set.
    pub fn search_symbols_with_limit(
        &self,
        query: &str,
        limit: usize,
        mut accept: impl FnMut(&Symbol) -> bool,
    ) -> (Vec<Symbol>, usize, usize, usize, bool) {
        let Ok(mut symbols) = self.symbols.write() else {
            return (Vec::new(), 0, 0, 0, true);
        };
        let (all_hits, _, _) = symbols.search_with_limit(query, usize::MAX);
        let raw_matches = all_hits.len();
        let mut accepted: Vec<Symbol> = all_hits
            .into_iter()
            .filter(|sym| accept(sym))
            .cloned()
            .collect();
        let filtered_out = raw_matches.saturating_sub(accepted.len());
        let total_matches = accepted.len();
        let truncated =
            total_matches > limit || filtered_out > 0 || self.completeness().is_incomplete();
        accepted.truncate(limit);
        (
            accepted,
            total_matches,
            raw_matches,
            filtered_out,
            truncated,
        )
    }

    /// Quick search across all indexes using BM25 ranking
    pub fn search(&self, query: &str) -> Vec<SearchResult> {
        let mut results = Vec::new();

        // Search symbols (needs write lock for BM25 lazy rebuild)
        if let Ok(mut symbols) = self.symbols.write() {
            for symbol in symbols.search(query) {
                results.push(SearchResult::Symbol(symbol.clone()));
            }
        }

        // Search files
        if let Ok(files) = self.files.read() {
            let query_lower = query.to_lowercase();
            for (path, entry) in &files.files {
                if path.to_string_lossy().to_lowercase().contains(&query_lower) {
                    results.push(SearchResult::File(entry.clone()));
                }
            }
        }

        results
    }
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
    )
}

fn is_valid_rust_symbol_name(is_raw: bool, name: &str, allow_underscore: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    if name == "_" {
        return allow_underscore && !is_raw;
    }
    is_raw || !is_rust_strict_keyword(name)
}

fn starts_with_keyword_at(s: &str, idx: usize, kw: &str) -> bool {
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

fn skip_ascii_ws(s: &str, mut idx: usize) -> usize {
    let bytes = s.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn advance_past_optional_generics(masked: &str, idx: usize) -> Option<usize> {
    let mut cur = skip_ascii_ws(masked, idx);
    if masked.as_bytes().get(cur) == Some(&b'<') {
        cur = crate::tools::introspect::parser::scan_balanced_angle(masked, cur)?;
        cur = skip_ascii_ws(masked, cur);
    }
    Some(cur)
}

fn impl_header_has_open_brace(masked: &str, start_offset: usize) -> bool {
    let bytes = masked.as_bytes();
    let mut i = start_offset.min(bytes.len());
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 && (b == b'{' || b == b';') {
            return b == b'{';
        }
        if (b == b'-' || b == b'=') && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'<' if paren_depth == 0 && bracket_depth == 0 => angle_depth += 1,
            b'>' if paren_depth == 0 && bracket_depth == 0 && angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn has_balanced_semicolon_end(masked: &str, start_idx: usize) -> bool {
    crate::tools::introspect::parser::find_balanced_rust_semicolon_end(masked, start_idx).is_some()
}

fn has_balanced_brace_block_end(masked: &str, open_brace_idx: usize) -> bool {
    let bytes = masked.as_bytes();
    if bytes.get(open_brace_idx) != Some(&b'{') {
        return false;
    }
    let mut depth = 1usize;
    let mut i = open_brace_idx + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn line_has_any_rust_item_keyword(s: &str) -> bool {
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
    ] {
        for (idx, _) in s.match_indices(kw) {
            if starts_with_keyword_at(s, idx, kw) {
                return true;
            }
        }
    }
    false
}

fn line_has_unparsed_non_fn_item(masked_line: &str) -> bool {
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
        return line_has_any_rust_item_keyword(trimmed);
    }
    let Some((vis_str, mut rest)) =
        crate::tools::introspect::parser::strip_rust_visibility(trimmed)
    else {
        return line_has_any_rust_item_keyword(trimmed);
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
    for kw in ["trait", "struct", "enum", "type", "mod"] {
        if starts_with_keyword_at(rest, 0, kw) {
            return true;
        }
    }
    if starts_with_keyword_at(rest, 0, "union") {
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
    if starts_with_keyword_at(rest, 0, "macro_rules")
        && rest["macro_rules".len()..].trim_start().starts_with('!')
    {
        return true;
    }
    if starts_with_keyword_at(rest, 0, "impl") || rest.starts_with("impl<") {
        return true;
    }
    if starts_with_keyword_at(rest, 0, "static") {
        let after = rest["static".len()..].trim_start();
        if !after.starts_with('|') && !starts_with_keyword_at(after, 0, "move") {
            return true;
        }
    }
    if starts_with_keyword_at(rest, 0, "const") {
        let after = rest["const".len()..].trim_start();
        // Bare `const { ... }` inside a function body is an inline const block expression.
        if !(vis_str.is_empty() && !saw_qual && after.starts_with('{')) {
            return true;
        }
    }
    false
}

/// Search result types
#[derive(Debug, Clone)]
pub enum SearchResult {
    Symbol(Symbol),
    File(FileEntry),
    Pattern(CodePattern),
}

impl SearchResult {
    /// Display the result
    pub fn display(&self) -> String {
        match self {
            SearchResult::Symbol(s) => s.display(),
            SearchResult::File(f) => format!("📄 {}", f.path.display()),
            SearchResult::Pattern(p) => format!(
                "{} {} ({} matches)",
                p.category.icon(),
                p.name,
                p.locations.len()
            ),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/intelligence/intelligence_test.rs"]
mod tests;

#[cfg(test)]
mod multi_symbol_line_tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn extract_rust_symbols_checked_handles_multiple_declarations_per_line() {
        let content = concat!(
            "impl Foo { fn bar(&self) {} }\n",
            "impl MyTrait for TargetType { pub fn trait_method(&self) {} }\n",
            "pub fn alpha_fn() {} pub fn beta_fn() {}\n",
            "mod inline_mod { pub struct InnerStruct; }\n",
            "struct UnitA; pub const LIMIT_X: i32 = 1;\n",
            "pub fn make_iter(buf: &[u8; 4]) -> impl Iterator<Item = u8> { let _ = (buf, const { 1 + 1 }); std::iter::empty() }\n",
        );

        let (symbols, partial) =
            ProjectIntelligence::extract_rust_symbols_checked(Path::new("same_line.rs"), content);
        assert!(
            !partial,
            "complete same-line multi-item source must keep partial=false; got symbols={symbols:?}"
        );

        let found: Vec<(&str, SymbolKind, usize, Visibility)> = symbols
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.kind.clone(),
                    s.line,
                    s.visibility.clone(),
                )
            })
            .collect();

        for expected in [
            ("Foo", SymbolKind::Impl, 1usize, Visibility::Private),
            ("bar", SymbolKind::Function, 1usize, Visibility::Private),
            ("TargetType", SymbolKind::Impl, 2usize, Visibility::Private),
            (
                "trait_method",
                SymbolKind::Function,
                2usize,
                Visibility::Pub,
            ),
            ("alpha_fn", SymbolKind::Function, 3usize, Visibility::Pub),
            ("beta_fn", SymbolKind::Function, 3usize, Visibility::Pub),
            (
                "inline_mod",
                SymbolKind::Module,
                4usize,
                Visibility::Private,
            ),
            ("InnerStruct", SymbolKind::Struct, 4usize, Visibility::Pub),
            ("UnitA", SymbolKind::Struct, 5usize, Visibility::Private),
            ("LIMIT_X", SymbolKind::Const, 5usize, Visibility::Pub),
            ("make_iter", SymbolKind::Function, 6usize, Visibility::Pub),
        ] {
            assert!(
                found.contains(&expected),
                "missing {expected:?} in extracted symbols: {found:?}"
            );
        }

        // End-to-end workspace refresh finds second-on-line symbols with truncated=false.
        let ws = TempDir::new().unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(ws.path().join("src/lib.rs"), content).unwrap();
        let mut intel = ProjectIntelligence::new(ws.path().to_path_buf());
        intel.refresh().unwrap();
        assert!(!intel.completeness().is_incomplete());
        for query in ["bar", "beta_fn", "InnerStruct", "LIMIT_X"] {
            let (hits, total, _, _, truncated) =
                intel.search_symbols_with_limit(query, 10, |_| true);
            assert!(
                total >= 1 && hits.iter().any(|h| h.name == query),
                "expected exact symbol hit for {query}: {hits:?}"
            );
            assert_eq!(hits[0].name, query);
            assert!(!truncated, "expected truncated=false for {query}");
        }
    }

    #[test]
    fn extract_rust_symbols_checked_flags_trailing_incomplete_decl_after_open_brace() {
        let src = "impl Foo { pub struct\nTrailingSplitStruct;\n}\n";
        let (symbols, partial) =
            ProjectIntelligence::extract_rust_symbols_checked(Path::new("trailing.rs"), src);
        assert!(
            partial,
            "trailing incomplete declaration after `{{` must set partial=true; got symbols={symbols:?}"
        );
        assert!(symbols
            .iter()
            .any(|s| s.name == "Foo" && s.kind == SymbolKind::Impl));

        let ws = TempDir::new().unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(ws.path().join("src/lib.rs"), src).unwrap();
        let mut intel = ProjectIntelligence::new(ws.path().to_path_buf());
        intel.refresh().unwrap();
        assert_eq!(intel.completeness().partial_symbol_files, 1);
        assert!(intel.completeness().is_incomplete());
        let (hits, _, _, _, truncated) =
            intel.search_symbols_with_limit("MissingAfterIncomplete", 10, |_| true);
        assert!(hits.is_empty());
        assert!(
            truncated,
            "zero-hit symbol search over a file with a trailing incomplete declaration must set truncated=true"
        );
    }

    #[test]
    fn extract_rust_symbols_checked_suppresses_macro_token_trees_and_flags_unclosed_macros() {
        let content = r#"
pub struct RealHost;
macro_rules! make_fake {
    ($id:ident) => {
        pub struct FakeStructInMacroRules;
        pub fn $id() {}
        impl FakeImplMr {}
    };
}
impl RealHost {
    pub fn zeroed() -> Self {
        quote! { pub struct FakeInQuote; pub fn fake_fn_in_quote() {} };
        foo!(pub const FAKE_PAREN_CONST: usize = 1;);
        bar![pub enum FakeBracketEnum { X }];
        Self
    }
}
"#;
        let (syms, partial) =
            ProjectIntelligence::extract_rust_symbols_checked(Path::new("macros.rs"), content);
        assert!(!partial, "{syms:?}");
        for expected in ["RealHost", "make_fake", "zeroed"] {
            assert!(
                syms.iter().any(|s| s.name == expected),
                "missing {expected}"
            );
        }
        for forbidden in [
            "FakeStructInMacroRules",
            "FakeImplMr",
            "FakeInQuote",
            "fake_fn_in_quote",
            "FAKE_PAREN_CONST",
            "FakeBracketEnum",
        ] {
            assert!(
                syms.iter().all(|s| s.name != forbidden),
                "leaked {forbidden}"
            );
        }

        let (unclosed_syms, unclosed_partial) = ProjectIntelligence::extract_rust_symbols_checked(
            Path::new("unclosed.rs"),
            "pub fn real_fn() {}\npath::quote! {\n    pub struct FakeUnclosed;\n",
        );
        assert!(unclosed_partial);
        assert!(unclosed_syms.iter().all(|s| s.name != "FakeUnclosed"));
    }

    #[test]
    fn index_files_counts_pruned_private_dirs_and_dot_source_files_while_git_and_gitignore_stay_clean(
    ) {
        // 1. Clean repo with `.git/`, `.gitignore`, `target/`, `node_modules/`, and `src/lib.rs` stays complete.
        let clean = TempDir::new().unwrap();
        std::fs::create_dir_all(clean.path().join(".git")).unwrap();
        std::fs::write(clean.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(clean.path().join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir_all(clean.path().join("target")).unwrap();
        std::fs::write(clean.path().join("target/gen.rs"), "pub fn gen_sym() {}\n").unwrap();
        std::fs::create_dir_all(clean.path().join("node_modules/pkg")).unwrap();
        std::fs::write(
            clean.path().join("node_modules/pkg/index.js"),
            "export const x = 1;\n",
        )
        .unwrap();
        std::fs::create_dir_all(clean.path().join("src")).unwrap();
        std::fs::write(
            clean.path().join("src/lib.rs"),
            "pub fn visible_entry() {}\n",
        )
        .unwrap();

        let mut clean_intel = ProjectIntelligence::new(clean.path().to_path_buf());
        clean_intel.refresh().unwrap();
        assert!(
            !clean_intel.completeness().is_incomplete(),
            "{:?}",
            clean_intel.completeness()
        );
        assert_eq!(clean_intel.completeness().skipped_files, 0);

        // 2. Child private discovery directory (`.claude/secret.rs`) is pruned and marks incomplete.
        let with_private = TempDir::new().unwrap();
        std::fs::create_dir_all(with_private.path().join("src")).unwrap();
        std::fs::write(
            with_private.path().join("src/lib.rs"),
            "pub fn visible_entry() {}\n",
        )
        .unwrap();
        std::fs::create_dir_all(with_private.path().join(".claude")).unwrap();
        std::fs::write(
            with_private.path().join(".claude/secret.rs"),
            "pub fn secret_entry() {}\n",
        )
        .unwrap();

        let mut priv_intel = ProjectIntelligence::new(with_private.path().to_path_buf());
        priv_intel.refresh().unwrap();
        assert!(
            priv_intel.completeness().is_incomplete(),
            "{:?}",
            priv_intel.completeness()
        );
        assert_eq!(priv_intel.completeness().skipped_files, 1);
        assert!(priv_intel
            .symbols()
            .read()
            .unwrap()
            .get("secret_entry")
            .is_none());

        // 3. Dot-prefixed regular source file (`.hidden.rs`) is skipped and marks incomplete.
        let with_dot_src = TempDir::new().unwrap();
        std::fs::create_dir_all(with_dot_src.path().join("src")).unwrap();
        std::fs::write(
            with_dot_src.path().join("src/lib.rs"),
            "pub fn visible_entry() {}\n",
        )
        .unwrap();
        std::fs::write(
            with_dot_src.path().join(".hidden.rs"),
            "pub fn dot_hidden_entry() {}\n",
        )
        .unwrap();

        let mut dot_intel = ProjectIntelligence::new(with_dot_src.path().to_path_buf());
        dot_intel.refresh().unwrap();
        assert!(
            dot_intel.completeness().is_incomplete(),
            "{:?}",
            dot_intel.completeness()
        );
        assert_eq!(dot_intel.completeness().skipped_files, 1);
        assert!(dot_intel
            .symbols()
            .read()
            .unwrap()
            .get("dot_hidden_entry")
            .is_none());
    }

    #[test]
    fn index_files_counts_pruned_non_private_dot_directories_while_clean_git_and_gitignore_stay_complete(
    ) {
        let clean = TempDir::new().unwrap();
        std::fs::create_dir_all(clean.path().join(".git")).unwrap();
        std::fs::write(clean.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(clean.path().join(".gitignore"), "/target\n").unwrap();
        std::fs::create_dir_all(clean.path().join("src")).unwrap();
        std::fs::write(
            clean.path().join("src/lib.rs"),
            "pub fn clean_symbol() {}\n",
        )
        .unwrap();

        let mut clean_intel = ProjectIntelligence::new(clean.path().to_path_buf());
        clean_intel.refresh().unwrap();
        assert!(
            !clean_intel.completeness().is_incomplete(),
            "{:?}",
            clean_intel.completeness()
        );
        assert_eq!(clean_intel.completeness().skipped_files, 0);
        let clean_graph = crate::analysis::workspace_graph::build_workspace_graph(
            &crate::analysis::workspace_graph::WorkspaceGraphOptions::new(clean.path()),
        )
        .unwrap();
        assert!(!clean_graph.truncated);

        let with_dot_dir = TempDir::new().unwrap();
        std::fs::create_dir_all(with_dot_dir.path().join(".git")).unwrap();
        std::fs::write(
            with_dot_dir.path().join(".git/HEAD"),
            "ref: refs/heads/main\n",
        )
        .unwrap();
        std::fs::write(with_dot_dir.path().join(".gitignore"), "/target\n").unwrap();
        std::fs::create_dir_all(with_dot_dir.path().join("src/.hidden")).unwrap();
        std::fs::write(
            with_dot_dir.path().join("src/lib.rs"),
            "pub fn visible_symbol() {}\n",
        )
        .unwrap();
        std::fs::write(
            with_dot_dir.path().join("src/.hidden/lib.rs"),
            "pub fn qqqqxxxx() {}\n",
        )
        .unwrap();

        let mut dot_dir_intel = ProjectIntelligence::new(with_dot_dir.path().to_path_buf());
        dot_dir_intel.refresh().unwrap();
        assert!(
            dot_dir_intel.completeness().is_incomplete(),
            "{:?}",
            dot_dir_intel.completeness()
        );
        assert_eq!(dot_dir_intel.completeness().skipped_files, 1);
        assert!(dot_dir_intel
            .symbols()
            .read()
            .unwrap()
            .get("qqqqxxxx")
            .is_none());
        let (hits, _, _, _, truncated) =
            dot_dir_intel.search_symbols_with_limit("qqqqxxxx", 10, |_| true);
        assert!(hits.is_empty());
        assert!(truncated);

        let dot_dir_graph = crate::analysis::workspace_graph::build_workspace_graph(
            &crate::analysis::workspace_graph::WorkspaceGraphOptions::new(with_dot_dir.path()),
        )
        .unwrap();
        assert!(dot_dir_graph.truncated);
    }

    #[test]
    fn index_files_counts_nested_gitfiles_git_files_and_hardlinked_dot_files_while_clean_git_dir_stays_complete(
    ) {
        // 1. Clean repo with depth-1 `.git/` directory, single-link `.gitignore`, and single-link `.env` stays complete.
        let clean = TempDir::new().unwrap();
        std::fs::create_dir_all(clean.path().join(".git")).unwrap();
        std::fs::write(clean.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(clean.path().join(".gitignore"), "/target\n").unwrap();
        std::fs::write(clean.path().join(".env"), "KEY=plain\n").unwrap();
        std::fs::create_dir_all(clean.path().join("src")).unwrap();
        std::fs::write(
            clean.path().join("src/lib.rs"),
            "pub fn clean_root_sym() {}\n",
        )
        .unwrap();

        let mut clean_intel = ProjectIntelligence::new(clean.path().to_path_buf());
        clean_intel.refresh().unwrap();
        assert!(
            !clean_intel.completeness().is_incomplete(),
            "{:?}",
            clean_intel.completeness()
        );
        assert_eq!(clean_intel.completeness().skipped_files, 0);

        // 2. Unlisted nested `.git` gitfile (`gitfile_sub/.git`) prunes `gitfile_sub` without
        // indexing its sources and marks `completeness.is_incomplete() == true`.
        let nested_gitfile = TempDir::new().unwrap();
        std::fs::create_dir_all(nested_gitfile.path().join("src")).unwrap();
        std::fs::write(
            nested_gitfile.path().join("src/lib.rs"),
            "pub fn main_sym() {}\n",
        )
        .unwrap();
        std::fs::create_dir_all(nested_gitfile.path().join("gitfile_sub")).unwrap();
        std::fs::write(
            nested_gitfile.path().join("gitfile_sub/.git"),
            "gitdir: ../.git/modules/gitfile_sub\n",
        )
        .unwrap();
        std::fs::write(
            nested_gitfile.path().join("gitfile_sub/sub.rs"),
            "pub fn nested_gitfile_sym() {}\n",
        )
        .unwrap();

        let mut nested_intel = ProjectIntelligence::new(nested_gitfile.path().to_path_buf());
        nested_intel.refresh().unwrap();
        assert!(
            nested_intel.completeness().is_incomplete(),
            "{:?}",
            nested_intel.completeness()
        );
        assert_eq!(nested_intel.completeness().skipped_files, 1);
        assert!(
            nested_intel
                .symbols()
                .read()
                .unwrap()
                .get("nested_gitfile_sym")
                .is_none(),
            "nested gitfile worktree sources must not be indexed"
        );

        // 3. Depth-1 `.git` or `.GIT` regular file is counted as skipped/incomplete.
        for git_file_name in [".git", ".GIT"] {
            let with_git_file = TempDir::new().unwrap();
            std::fs::create_dir_all(with_git_file.path().join("src")).unwrap();
            std::fs::write(
                with_git_file.path().join("src/lib.rs"),
                "pub fn root_sym() {}\n",
            )
            .unwrap();
            std::fs::write(
                with_git_file.path().join(git_file_name),
                "gitdir: /tmp/external_worktree\n",
            )
            .unwrap();

            let mut git_file_intel = ProjectIntelligence::new(with_git_file.path().to_path_buf());
            git_file_intel.refresh().unwrap();
            assert!(
                git_file_intel.completeness().is_incomplete(),
                "{git_file_name}: {:?}",
                git_file_intel.completeness()
            );
            assert_eq!(
                git_file_intel.completeness().skipped_files,
                1,
                "{git_file_name}"
            );
        }

        // 4. Hard-linked dot-file (`.env` with `nlink > 1`) marks `completeness.is_incomplete() == true`.
        #[cfg(unix)]
        {
            let with_hard_dot = TempDir::new().unwrap();
            std::fs::create_dir_all(with_hard_dot.path().join("src")).unwrap();
            std::fs::write(
                with_hard_dot.path().join("src/lib.rs"),
                "pub fn visible_sym() {}\n",
            )
            .unwrap();
            let outside = TempDir::new().unwrap();
            let ext_env = outside.path().join("ext.env");
            std::fs::write(&ext_env, "SECRET=1\n").unwrap();
            std::fs::hard_link(&ext_env, with_hard_dot.path().join(".env")).unwrap();

            let mut hard_dot_intel = ProjectIntelligence::new(with_hard_dot.path().to_path_buf());
            hard_dot_intel.refresh().unwrap();
            assert!(
                hard_dot_intel.completeness().is_incomplete(),
                "{:?}",
                hard_dot_intel.completeness()
            );
            assert_eq!(hard_dot_intel.completeness().skipped_files, 1);

            // 5. Depth-1 `.git` symlink is counted as skipped/incomplete.
            let with_git_symlink = TempDir::new().unwrap();
            let ext_git = TempDir::new().unwrap();
            std::fs::write(ext_git.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
            std::fs::create_dir_all(with_git_symlink.path().join("src")).unwrap();
            std::fs::write(
                with_git_symlink.path().join("src/lib.rs"),
                "pub fn git_symlink_root_sym() {}\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(ext_git.path(), with_git_symlink.path().join(".git"))
                .unwrap();

            let mut git_sym_intel = ProjectIntelligence::new(with_git_symlink.path().to_path_buf());
            git_sym_intel.refresh().unwrap();
            assert!(
                git_sym_intel.completeness().is_incomplete(),
                "{:?}",
                git_sym_intel.completeness()
            );
            assert_eq!(git_sym_intel.completeness().skipped_files, 1);
        }
    }
}
