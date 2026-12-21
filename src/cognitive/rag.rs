//! Local RAG (Retrieval-Augmented Generation) System
//!
//! Provides context-aware code understanding by combining semantic search
//! with the MCP protocol for intelligent code assistance.
//!
//! Features:
//! - Automatic codebase indexing
//! - Semantic code search
//! - Context assembly for LLM prompts
//! - Relevance ranking and filtering
//! - Incremental updates on file changes
//! - Multi-language support

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

use crate::analysis::vector_store::{
    ChunkType, CodeChunker, CollectionScope, EmbeddingBackend, SearchFilter, SearchResult,
    VectorStore,
};
use crate::token_count::estimate_content_tokens;

#[derive(Debug, Default)]
struct IndexableFileScan {
    files: Vec<PathBuf>,
    walk_errors: Vec<String>,
    omitted_files: usize,
}

fn scan_indexable_files(watcher: &FileWatcher) -> IndexableFileScan {
    let mut scan = IndexableFileScan::default();
    if crate::safety::source_context::discovery_root_is_private(&watcher.root) {
        scan.omitted_files = 1;
        return scan;
    }

    let mut it = WalkDir::new(&watcher.root).follow_links(false).into_iter();
    while let Some(entry_res) = it.next() {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) => {
                scan.walk_errors.push(err.to_string());
                continue;
            }
        };
        if entry.path_is_symlink() || entry.file_type().is_symlink() {
            scan.omitted_files = scan.omitted_files.saturating_add(1);
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        if entry.file_type().is_dir() {
            if entry.depth() > 0
                && (crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
                    || crate::evolve::graph::is_dot_directory_name(entry.file_name()))
            {
                let is_active_worktree_git =
                    entry.depth() == 1 && entry.file_type().is_dir() && entry.file_name() == ".git";
                if !is_active_worktree_git {
                    scan.omitted_files = scan.omitted_files.saturating_add(1);
                }
                it.skip_current_dir();
                continue;
            }
            if is_excluded_path_entry(entry.path(), true, &watcher.config)
                || (entry.depth() > 0 && entry.path().join("pyvenv.cfg").is_file())
            {
                it.skip_current_dir();
                continue;
            }
            if entry.depth() > 0 && std::fs::symlink_metadata(entry.path().join(".git")).is_ok() {
                scan.omitted_files = scan.omitted_files.saturating_add(1);
                it.skip_current_dir();
            }
            continue;
        }
        if crate::safety::source_context::path_contains_private_discovery_state(entry.path()) {
            scan.omitted_files = scan.omitted_files.saturating_add(1);
            continue;
        }
        if !entry.file_type().is_file() {
            scan.omitted_files = scan.omitted_files.saturating_add(1);
            continue;
        }
        if is_excluded_path_entry(entry.path(), false, &watcher.config)
            || !watcher.is_included(entry.path())
        {
            if !crate::safety::source_context::broad_discovery_file_is_safe(entry.path()) {
                scan.omitted_files = scan.omitted_files.saturating_add(1);
            }
            continue;
        }
        match crate::safety::source_context::open_broad_discovery_regular(entry.path()) {
            Ok(_) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && e.raw_os_error().is_some_and(|code| {
                        #[cfg(unix)]
                        {
                            code != libc::ELOOP
                        }
                        #[cfg(not(unix))]
                        {
                            let _ = code;
                            true
                        }
                    }) =>
            {
                scan.walk_errors
                    .push(format!("{}: {e}", entry.path().display()));
                continue;
            }
            Err(_) => {
                scan.omitted_files = scan.omitted_files.saturating_add(1);
                continue;
            }
        }
        scan.files.push(entry.into_path());
    }
    scan
}

fn read_indexable_text(path: &Path) -> std::io::Result<String> {
    let file = crate::safety::source_context::open_broad_discovery_regular(path)?;
    crate::tools::file::read_handle_to_string_capped(file, crate::tools::file::MAX_SOURCE_READ_SIZE)
        .map_err(std::io::Error::other)
}

fn is_excluded_path_entry(path: &Path, is_dir: bool, config: &RagConfig) -> bool {
    let path_str = path.to_string_lossy();
    for pattern in &config.exclude_patterns {
        if pattern.ends_with('/') {
            // Directory pattern: match a whole directory component, not a
            // substring ("target/" must not exclude target_info.rs) and never
            // a regular file, gitfile, symlink, or hard link whose leaf name
            // happens to match the directory pattern.
            let dir = std::ffi::OsStr::new(pattern.trim_end_matches('/'));
            let dir_scope = if is_dir { Some(path) } else { path.parent() };
            if dir_scope.is_some_and(|scope| {
                scope
                    .components()
                    .any(|component| component.as_os_str() == dir)
            }) {
                return true;
            }
        } else if pattern.starts_with('*') {
            // Extension pattern
            let ext = pattern.trim_start_matches("*.");
            if path.extension().is_some_and(|candidate| candidate == ext) {
                return true;
            }
        } else if pattern.contains('/') {
            if path_str.contains(pattern) {
                return true;
            }
        } else {
            let pat_os = std::ffi::OsStr::new(pattern.as_str());
            if path
                .components()
                .any(|component| component.as_os_str() == pat_os)
            {
                return true;
            }
        }
    }
    false
}

fn is_included_path(path: &Path, config: &RagConfig) -> bool {
    path.extension().is_some_and(|extension| {
        let extension = extension.to_string_lossy();
        config
            .include_extensions
            .iter()
            .any(|included| included == extension.as_ref())
    })
}

/// RAG configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagConfig {
    /// Maximum context tokens to include
    pub max_context_tokens: usize,
    /// Number of search results to consider
    pub top_k: usize,
    /// Minimum relevance score threshold
    pub min_score: f32,
    /// File extensions to index
    pub include_extensions: Vec<String>,
    /// Patterns to exclude
    pub exclude_patterns: Vec<String>,
    /// Whether to include file metadata in context
    pub include_metadata: bool,
    /// Whether to include line numbers
    pub include_line_numbers: bool,
    /// Deduplication threshold (similarity between chunks)
    pub dedup_threshold: f32,
    /// Maximum chunk size in tokens
    pub max_chunk_tokens: usize,
}

impl Default for RagConfig {
    fn default() -> Self {
        Self {
            max_context_tokens: 8000,
            top_k: 10,
            min_score: 0.3,
            include_extensions: vec![
                "rs".into(),
                "py".into(),
                "js".into(),
                "ts".into(),
                "go".into(),
                "java".into(),
                "c".into(),
                "cpp".into(),
                "h".into(),
                "hpp".into(),
                "md".into(),
                "txt".into(),
                "toml".into(),
                "yaml".into(),
                "json".into(),
            ],
            exclude_patterns: vec![
                "target/".into(),
                "node_modules/".into(),
                ".git/".into(),
                "__pycache__/".into(),
                "*.min.js".into(),
                "*.min.css".into(),
                "vendor/".into(),
                "dist/".into(),
                "build/".into(),
            ],
            include_metadata: true,
            include_line_numbers: true,
            dedup_threshold: 0.95,
            max_chunk_tokens: 500,
        }
    }
}

impl RagConfig {
    /// Create config for Rust projects
    pub fn rust() -> Self {
        Self {
            include_extensions: vec!["rs".into(), "toml".into(), "md".into()],
            exclude_patterns: vec!["target/".into(), ".git/".into(), ".worktrees/".into()],
            ..Default::default()
        }
    }

    /// Create config for Python projects
    pub fn python() -> Self {
        Self {
            include_extensions: vec![
                "py".into(),
                "pyi".into(),
                "txt".into(),
                "md".into(),
                "toml".into(),
                "yaml".into(),
                "yml".into(),
            ],
            exclude_patterns: vec![
                "__pycache__/".into(),
                ".git/".into(),
                "venv/".into(),
                ".venv/".into(),
                "*.pyc".into(),
            ],
            ..Default::default()
        }
    }

    /// Create config for TypeScript/JavaScript
    pub fn typescript() -> Self {
        Self {
            include_extensions: vec![
                "ts".into(),
                "tsx".into(),
                "js".into(),
                "jsx".into(),
                "json".into(),
                "md".into(),
            ],
            exclude_patterns: vec![
                "node_modules/".into(),
                ".git/".into(),
                "dist/".into(),
                "build/".into(),
                "*.min.js".into(),
            ],
            ..Default::default()
        }
    }
}

/// Indexed file information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedFile {
    /// File path
    pub path: PathBuf,
    /// Last modified time
    pub modified_at: u64,
    /// Number of chunks
    pub chunk_count: usize,
    /// File size in bytes
    pub size: u64,
    /// Language/extension
    pub language: String,
}

/// RAG index statistics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RagStats {
    /// Total files indexed
    pub total_files: usize,
    /// Total chunks
    pub total_chunks: usize,
    /// Total tokens (estimated)
    pub total_tokens: usize,
    /// Last full index time
    pub last_full_index: Option<u64>,
    /// Last incremental update
    pub last_update: Option<u64>,
    /// Index build time in milliseconds
    pub build_time_ms: u64,
    /// Files by language
    pub files_by_language: HashMap<String, usize>,
    /// Whether private discovery directories, symlinks, hard links, or unsafe
    /// entries were omitted during the full index scan
    #[serde(default)]
    pub incomplete: bool,
    /// Number of files or directories omitted by discovery safety policy
    #[serde(default)]
    pub omitted_files: usize,
}

/// Retrieved context for a query
#[derive(Debug, Clone)]
pub struct RetrievedContext {
    /// Formatted context string for LLM
    pub context: String,
    /// Sources used
    pub sources: Vec<ContextSource>,
    /// Total tokens used
    pub token_count: usize,
    /// Query that was used
    pub query: String,
    /// Retrieval time in milliseconds
    pub retrieval_time_ms: u64,
    /// Number of candidate chunks omitted to fit the token budget
    pub omitted_chunks: usize,
    /// Whether the underlying RAG index omitted files or directories during discovery
    pub incomplete: bool,
    /// Number of files or directories omitted from the underlying RAG index
    pub omitted_files: usize,
}

/// A source used in context
#[derive(Debug, Clone)]
pub struct ContextSource {
    /// File path
    pub file: PathBuf,
    /// Start line
    pub start_line: usize,
    /// End line
    pub end_line: usize,
    /// Chunk type
    pub chunk_type: ChunkType,
    /// Symbol name if available
    pub symbol: Option<String>,
    /// Relevance score
    pub score: f32,
}

/// File watcher for incremental updates
pub struct FileWatcher {
    /// Files and their last known modification time
    tracked_files: HashMap<PathBuf, u128>,
    /// Root directory
    root: PathBuf,
    /// Config for filtering
    config: RagConfig,
}

impl FileWatcher {
    /// Create new file watcher
    pub fn new(root: impl Into<PathBuf>, config: RagConfig) -> Self {
        Self {
            tracked_files: HashMap::new(),
            // Preserve the caller's path spelling as the public identity of
            // discovered files. On macOS, canonicalizing `/var` to
            // `/private/var` here made full builds, watcher events, persisted
            // chunk paths, and explicit file arguments disagree about the
            // same file. The discovery trust gate separately checks both the
            // supplied and canonical root, so retaining this spelling does
            // not weaken alias-to-private-state rejection.
            root: root.into(),
            config,
        }
    }

    /// Discover changes without advancing the watcher snapshot, failing closed
    /// on directory-walk errors so an unreadable subtree is never mistaken for
    /// deleted files.
    fn pending_changes_checked(&self) -> Result<(Vec<FileChange>, HashSet<PathBuf>, usize)> {
        let scan = scan_indexable_files(self);
        if let Some(first_err) = scan.walk_errors.first() {
            anyhow::bail!(
                "RAG incremental scan failed during directory walk ({first_err}); previous index retained"
            );
        }

        let mut changes = Vec::new();
        let mut current_files: HashSet<PathBuf> = HashSet::new();

        for path in scan.files {
            current_files.insert(path.clone());

            // Get modification time
            let modified = file_modified_nanos(&path).unwrap_or(0);

            if let Some(&prev_modified) = self.tracked_files.get(&path) {
                if modified != prev_modified {
                    changes.push(FileChange::Modified(path));
                }
            } else {
                changes.push(FileChange::Added(path));
            }
        }

        // Check for deletions
        let deleted: Vec<_> = self
            .tracked_files
            .keys()
            .filter(|p| !current_files.contains(*p))
            .cloned()
            .collect();

        changes.extend(deleted.into_iter().map(FileChange::Deleted));

        Ok((changes, current_files, scan.omitted_files))
    }

    /// Discover changes without advancing the watcher snapshot, failing closed
    /// on directory-walk errors and returning omission counts honestly.
    #[cfg(test)]
    fn pending_changes(&self) -> Result<ScanChangesReport> {
        let (changes, _, omitted_files) = self.pending_changes_checked()?;
        Ok(ScanChangesReport {
            changes,
            omitted_files,
            incomplete: omitted_files > 0,
        })
    }

    fn acknowledge_observed(&mut self, change: &FileChange, modified: Option<u128>) {
        match change {
            FileChange::Added(path) | FileChange::Modified(path) => {
                if let Some(modified) = modified {
                    self.tracked_files.insert(path.clone(), modified);
                }
            }
            FileChange::Deleted(path) => {
                self.tracked_files.remove(path);
            }
        }
    }

    /// Scan for changes and advance the watcher snapshot immediately.
    /// Fails closed on directory-walk errors and reports omitted discovery entries.
    pub fn scan_changes(&mut self) -> Result<ScanChangesReport> {
        let (changes, _, omitted_files) = self.pending_changes_checked()?;
        for change in &changes {
            let observed = match change {
                FileChange::Added(path) | FileChange::Modified(path) => file_modified_nanos(path),
                FileChange::Deleted(_) => None,
            };
            self.acknowledge_observed(change, observed);
        }
        Ok(ScanChangesReport {
            changes,
            omitted_files,
            incomplete: omitted_files > 0,
        })
    }

    /// Check if path is excluded
    #[cfg(test)]
    fn is_excluded(&self, path: &Path) -> bool {
        if crate::safety::source_context::path_contains_private_discovery_state(path) {
            return true;
        }
        let is_dir = std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_dir())
            .unwrap_or_else(|_| path.as_os_str().to_string_lossy().ends_with('/'));
        is_excluded_path_entry(path, is_dir, &self.config)
    }

    /// Check if path should be included
    fn is_included(&self, path: &Path) -> bool {
        is_included_path(path, &self.config)
    }

    /// Get tracked file count
    pub fn tracked_count(&self) -> usize {
        self.tracked_files.len()
    }
}

fn file_modified_nanos(path: &Path) -> Option<u128> {
    path.metadata()
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos())
}

/// File change type
#[derive(Debug, Clone)]
pub enum FileChange {
    Added(PathBuf),
    Modified(PathBuf),
    Deleted(PathBuf),
}

/// Result of scanning tracked workspace files for incremental changes.
#[derive(Debug, Clone, Default)]
pub struct ScanChangesReport {
    /// Added, modified, and deleted indexable files since the last snapshot.
    pub changes: Vec<FileChange>,
    /// Number of files or directories omitted by discovery safety or dot-directory policy.
    pub omitted_files: usize,
    /// True when any entry was omitted during discovery (`omitted_files > 0`).
    pub incomplete: bool,
}

impl ScanChangesReport {
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, FileChange> {
        self.changes.iter()
    }

    pub fn as_slice(&self) -> &[FileChange] {
        self.changes.as_slice()
    }
}

impl std::ops::Index<usize> for ScanChangesReport {
    type Output = FileChange;

    fn index(&self, index: usize) -> &Self::Output {
        &self.changes[index]
    }
}

/// Local RAG Engine
pub struct RagEngine {
    /// Vector store for semantic search
    store: VectorStore,
    /// Configuration
    config: RagConfig,
    /// File watcher for incremental updates
    watcher: FileWatcher,
    /// Statistics
    stats: RagStats,
    /// Indexed files
    indexed_files: HashMap<PathBuf, IndexedFile>,
    /// Collection name
    collection_name: String,
    /// Optional persistence directory mirroring `store`
    storage_path: Option<PathBuf>,
}

impl RagEngine {
    /// Create new RAG engine
    pub fn new(
        root: impl Into<PathBuf>,
        provider: Arc<EmbeddingBackend>,
        config: RagConfig,
    ) -> Self {
        let root = root.into();
        let collection_name = format!(
            "rag_{}",
            root.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "default".to_string())
        );

        let watcher = FileWatcher::new(&root, config.clone());

        Self {
            store: VectorStore::new(provider)
                .with_chunker(CodeChunker::new(config.max_chunk_tokens)),
            config: config.clone(),
            watcher,
            stats: RagStats::default(),
            indexed_files: HashMap::new(),
            collection_name,
            storage_path: None,
        }
    }

    /// Set storage path for persistence
    pub fn with_storage(mut self, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        self.store = self.store.with_storage(path.clone());
        self.storage_path = Some(path);
        self
    }

    /// Build full index
    pub async fn build_index(&mut self) -> Result<RagStats> {
        let start = Instant::now();

        // Build in a separate non-persistent store. The live collection,
        // watcher snapshot, indexed-file metadata, and reported stats stay
        // untouched until every candidate has succeeded; cancellation drops
        // the partial staging store without leaving cache state behind.
        let mut staged_store = self.store.staging_store();
        staged_store.collection(&self.collection_name, CollectionScope::Project);

        // Scan and index files
        let mut files_by_lang: HashMap<String, usize> = HashMap::new();
        let mut total_chunks = 0;
        let mut total_tokens = 0;
        let mut indexed_files = HashMap::new();
        let mut tracked_files = HashMap::new();

        let scan = scan_indexable_files(&self.watcher);
        if let Some(first_err) = scan.walk_errors.first() {
            anyhow::bail!(
                "RAG full index rebuild failed during directory walk ({first_err}); previous index retained"
            );
        }

        for path in scan.files {
            // Record the version we are about to read. If the file changes
            // during embedding, acknowledging this older stamp guarantees the
            // next incremental scan retries it instead of suppressing the
            // concurrent update.
            let Some(observed_modified) = file_modified_nanos(&path) else {
                anyhow::bail!(
                    "RAG full index rebuild failed while inspecting {}; previous index retained",
                    path.display()
                );
            };
            let chunk_count = staged_store
                .index_file(&self.collection_name, &path)
                .await
                .with_context(|| format!("Failed to index {}", path.display()))
                .context("RAG full index rebuild failed; previous index retained")?;

            // Full-build statistics describe the staged index that will be
            // published. A failed read or a concurrent source change aborts
            // the build instead of returning partial success.
            let content = read_indexable_text(&path)
                .with_context(|| format!("Failed to read {} for RAG statistics", path.display()))
                .context("RAG full index rebuild failed; previous index retained")?;
            let metadata = path
                .metadata()
                .with_context(|| format!("Failed to inspect indexed file {}", path.display()))
                .context("RAG full index rebuild failed; previous index retained")?;
            let Some(indexed_modified) = file_modified_nanos(&path) else {
                anyhow::bail!(
                    "RAG full index rebuild failed while rechecking {}; previous index retained",
                    path.display()
                );
            };
            if indexed_modified != observed_modified {
                anyhow::bail!(
                    "RAG full index rebuild observed {} change while it was being indexed; previous index retained",
                    path.display()
                );
            }

            let lang = path
                .extension()
                .map(|e| e.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown".to_string());
            *files_by_lang.entry(lang.clone()).or_insert(0) += 1;
            total_chunks += chunk_count;
            total_tokens += estimate_content_tokens(&content);

            let modified = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            indexed_files.insert(
                path.clone(),
                IndexedFile {
                    path: path.clone(),
                    modified_at: modified,
                    chunk_count,
                    size: metadata.len(),
                    language: lang,
                },
            );
            tracked_files.insert(path, observed_modified);
        }

        let build_time = start.elapsed().as_millis() as u64;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let stats = RagStats {
            total_files: indexed_files.len(),
            total_chunks,
            total_tokens,
            last_full_index: Some(now),
            last_update: Some(now),
            build_time_ms: build_time,
            files_by_language: files_by_lang,
            incomplete: scan.omitted_files > 0,
            omitted_files: scan.omitted_files,
        };

        self.store
            .publish_staged_collection(staged_store, &self.collection_name)
            .context(
                "RAG full index rebuild could not publish staged index; previous index retained",
            )?;
        self.indexed_files = indexed_files;
        self.watcher.tracked_files = tracked_files;
        self.stats = stats;

        Ok(self.stats.clone())
    }

    /// Update index incrementally, returning both the applied file changes and
    /// any discovery-omission metadata (`omitted_files` / `incomplete`).
    pub async fn update_index(&mut self) -> Result<ScanChangesReport> {
        let (mut changes, current_files, omitted_files) = self.watcher.pending_changes_checked()?;
        self.store
            .collection(&self.collection_name, CollectionScope::Project);

        for change in &changes {
            let observed_modified = match change {
                FileChange::Added(path) | FileChange::Modified(path) => file_modified_nanos(path),
                FileChange::Deleted(_) => None,
            };
            match change {
                FileChange::Added(path) | FileChange::Modified(path) => {
                    // VectorStore stages and validates the complete replacement
                    // before removing the prior file, so a transient provider
                    // failure leaves the last good searchable version intact.
                    let chunk_count = self.index_file(path).await.with_context(|| {
                        format!("Failed to update RAG index for {}", path.display())
                    })?;
                    let lang = path
                        .extension()
                        .map(|e| e.to_string_lossy().to_string())
                        .unwrap_or_else(|| "unknown".to_string());

                    let modified = path
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);

                    let size = path.metadata().ok().map(|m| m.len()).unwrap_or(0);

                    self.indexed_files.insert(
                        path.clone(),
                        IndexedFile {
                            path: path.clone(),
                            modified_at: modified,
                            chunk_count,
                            size,
                            language: lang,
                        },
                    );
                }
                FileChange::Deleted(path) => {
                    self.store
                        .remove_file(&self.collection_name, path)
                        .with_context(|| {
                            format!("Failed to remove {} from RAG index", path.display())
                        })?;
                    self.indexed_files.remove(path);
                }
            }
            self.watcher.acknowledge_observed(change, observed_modified);
        }

        // Remove any cache-loaded files that vanished after `load()` (where
        // `watcher.tracked_files` was intentionally left empty).
        let stale_loaded: Vec<PathBuf> = self
            .indexed_files
            .keys()
            .filter(|path| !current_files.contains(*path))
            .cloned()
            .collect();
        for path in stale_loaded {
            self.store
                .remove_file(&self.collection_name, &path)
                .with_context(|| format!("Failed to remove {} from RAG index", path.display()))?;
            self.indexed_files.remove(&path);
            changes.push(FileChange::Deleted(path));
        }

        if !changes.is_empty() {
            self.stats.last_update = Some(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            );
            self.stats.total_files = self.indexed_files.len();
            self.stats.total_chunks = self
                .indexed_files
                .values()
                .map(|file| file.chunk_count)
                .sum();
            self.stats.total_tokens = self
                .indexed_files
                .keys()
                .filter_map(|path| read_indexable_text(path).ok())
                .map(|content| estimate_content_tokens(&content))
                .sum();
            self.stats.files_by_language.clear();
            for file in self.indexed_files.values() {
                *self
                    .stats
                    .files_by_language
                    .entry(file.language.clone())
                    .or_insert(0) += 1;
            }
        }
        self.stats.omitted_files = omitted_files;
        self.stats.incomplete = omitted_files > 0;

        Ok(ScanChangesReport {
            changes,
            omitted_files,
            incomplete: omitted_files > 0,
        })
    }

    /// Index a single file
    async fn index_file(&mut self, path: &Path) -> Result<usize> {
        self.store.index_file(&self.collection_name, path).await
    }

    /// Retrieve relevant context for a query using the engine's configured
    /// `max_context_tokens` ceiling.
    pub async fn retrieve(&self, query: &str) -> Result<RetrievedContext> {
        self.retrieve_within(query, self.config.max_context_tokens)
            .await
    }

    /// Retrieve relevant context for `query`, assembling whole chunks measured
    /// via `crate::token_count::estimate_content_tokens` up to `max_tokens` and
    /// recording how many candidate chunks were omitted for budget.
    pub async fn retrieve_within(
        &self,
        query: &str,
        max_tokens: usize,
    ) -> Result<RetrievedContext> {
        let start = Instant::now();

        // Search for relevant chunks
        let filter = SearchFilter::new().with_min_score(self.config.min_score);

        let results = self
            .store
            .search(
                &self.collection_name,
                query,
                self.config.top_k * 2,
                Some(&filter),
            )
            .await?;

        // Deduplicate similar results
        let deduped = self.deduplicate_results(&results);

        // Assemble whole chunks up to `max_tokens`
        let (context, sources, token_count, omitted_chunks) =
            self.assemble_context_within(&deduped, max_tokens);

        Ok(RetrievedContext {
            context,
            sources,
            token_count,
            query: query.to_string(),
            retrieval_time_ms: start.elapsed().as_millis() as u64,
            omitted_chunks,
            incomplete: self.stats.incomplete || self.stats.omitted_files > 0,
            omitted_files: self.stats.omitted_files,
        })
    }

    /// Deduplicate similar results
    fn deduplicate_results<'a>(&self, results: &'a [SearchResult]) -> Vec<&'a SearchResult> {
        let mut deduped: Vec<&SearchResult> = Vec::new();
        // Index: file_path -> list of (start_line, end_line) ranges already in deduped
        let mut file_ranges: HashMap<&Path, Vec<(usize, usize)>> = HashMap::new();
        // Track content hashes we've already seen for exact-duplicate fast path
        let mut seen_hashes: HashSet<&str> = HashSet::new();

        for result in results {
            // Fast path: skip exact content duplicates via content_hash
            if !result.chunk.metadata.content_hash.is_empty()
                && !seen_hashes.insert(&result.chunk.metadata.content_hash)
            {
                continue;
            }

            // Check file-path overlap using the indexed ranges (O(1) path lookup,
            // then only compare ranges within the same file)
            let mut dominated = false;
            if let Some(ranges) = file_ranges.get(&*result.chunk.metadata.file_path) {
                for &(start, end) in ranges {
                    if start <= result.chunk.metadata.end_line
                        && result.chunk.metadata.start_line <= end
                    {
                        dominated = true;
                        break;
                    }
                }
            }

            // Content similarity check (only when not already dominated)
            if !dominated && result.score > self.config.dedup_threshold {
                for existing in &deduped {
                    if existing.score <= self.config.dedup_threshold {
                        continue;
                    }
                    // Length pre-filter: Jaccard similarity between two sets A and B is at most
                    // min(|A|,|B|) / max(|A|,|B|). Skip if that upper bound is below threshold.
                    let len_a = existing.chunk.content.len();
                    let len_b = result.chunk.content.len();
                    let (min_len, max_len) = if len_a < len_b {
                        (len_a, len_b)
                    } else {
                        (len_b, len_a)
                    };
                    if max_len == 0
                        || (min_len as f32 / max_len as f32) < self.config.dedup_threshold
                    {
                        continue;
                    }
                    let similarity =
                        self.content_similarity(&existing.chunk.content, &result.chunk.content);
                    if similarity > self.config.dedup_threshold {
                        dominated = true;
                        break;
                    }
                }
            }

            if !dominated {
                // Update the file-range index
                file_ranges
                    .entry(&*result.chunk.metadata.file_path)
                    .or_default()
                    .push((
                        result.chunk.metadata.start_line,
                        result.chunk.metadata.end_line,
                    ));
                deduped.push(result);
            }

            if deduped.len() >= self.config.top_k {
                break;
            }
        }

        deduped
    }

    /// Calculate content similarity (simple Jaccard)
    fn content_similarity(&self, a: &str, b: &str) -> f32 {
        let words_a: HashSet<_> = a.split_whitespace().collect();
        let words_b: HashSet<_> = b.split_whitespace().collect();

        let intersection = words_a.intersection(&words_b).count();
        let union = words_a.union(&words_b).count();

        if union == 0 {
            0.0
        } else {
            intersection as f32 / union as f32
        }
    }

    /// Assemble whole chunks from `results` up to `max_tokens` (measured via
    /// `estimate_content_tokens`), returning `(context, sources, token_count, omitted_chunks)`.
    fn assemble_context_within(
        &self,
        results: &[&SearchResult],
        max_tokens: usize,
    ) -> (String, Vec<ContextSource>, usize, usize) {
        if max_tokens == 0 || results.is_empty() {
            return (String::new(), Vec::new(), 0, results.len());
        }

        let sep = "\n---\n\n";
        let sep_tokens = estimate_content_tokens(sep);
        let mut context_parts: Vec<String> = Vec::new();
        let mut sources: Vec<ContextSource> = Vec::new();
        let mut running_tokens = 0usize;
        let mut omitted_chunks = 0usize;

        for result in results {
            let chunk = &result.chunk;
            let meta = &chunk.metadata;

            // Format chunk
            let mut formatted = String::new();

            if self.config.include_metadata {
                formatted.push_str(&format!(
                    "// File: {} (lines {}-{})\n",
                    crate::safety::source_context::quote_untrusted_label(
                        &meta.file_path.to_string_lossy()
                    ),
                    meta.start_line,
                    meta.end_line
                ));

                if let Some(ref symbol) = meta.symbol_name {
                    formatted.push_str(&format!("// Symbol: {} ({:?})\n", symbol, meta.chunk_type));
                }
            }

            if self.config.include_line_numbers {
                for (i, line) in chunk.content.lines().enumerate() {
                    formatted.push_str(&format!("{:4} | {}\n", meta.start_line + i, line));
                }
            } else {
                formatted.push_str(&chunk.content);
                formatted.push('\n');
            }

            let chunk_tokens = estimate_content_tokens(&formatted);
            let needed = if context_parts.is_empty() {
                chunk_tokens
            } else {
                sep_tokens.saturating_add(chunk_tokens)
            };
            if running_tokens.saturating_add(needed) > max_tokens {
                omitted_chunks += 1;
                continue;
            }

            context_parts.push(formatted);
            running_tokens += needed;

            sources.push(ContextSource {
                file: meta.file_path.to_path_buf(),
                start_line: meta.start_line,
                end_line: meta.end_line,
                chunk_type: meta.chunk_type,
                symbol: meta.symbol_name.clone(),
                score: result.score,
            });
        }

        while !context_parts.is_empty() {
            let joined = context_parts.join(sep);
            let measured = estimate_content_tokens(&joined);
            if measured <= max_tokens {
                return (joined, sources, measured, omitted_chunks);
            }
            context_parts.pop();
            sources.pop();
            omitted_chunks += 1;
        }

        (String::new(), Vec::new(), 0, omitted_chunks)
    }

    /// Get statistics
    pub fn stats(&self) -> &RagStats {
        &self.stats
    }

    /// Get indexed files
    pub fn indexed_files(&self) -> Vec<&IndexedFile> {
        self.indexed_files.values().collect()
    }

    fn validate_storage_path_safety(&self, post_create: bool) -> Result<()> {
        let Some(ref storage_path) = self.storage_path else {
            return Ok(());
        };
        if storage_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            anyhow::bail!(
                "Refusing RAG storage path with parent-directory traversal: {}",
                storage_path.display()
            );
        }
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(storage_path)
            .with_context(|| {
                format!(
                    "Refusing RAG storage path traversing symlink or non-directory: {}",
                    storage_path.display()
                )
            })?;

        if let Ok(rel) = storage_path.strip_prefix(&self.watcher.root) {
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&self.watcher.root)
                .with_context(|| {
                format!(
                    "Refusing RAG workspace root traversing symlink or non-directory: {}",
                    self.watcher.root.display()
                )
            })?;
            let canon_root = std::fs::canonicalize(&self.watcher.root).with_context(|| {
                format!(
                    "Failed to canonicalize RAG workspace root {}",
                    self.watcher.root.display()
                )
            })?;
            let mut probe = self.watcher.root.clone();
            let mut deepest_existing = self.watcher.root.clone();
            for comp in rel.components() {
                let std::path::Component::Normal(seg) = comp else {
                    anyhow::bail!(
                        "Invalid component in RAG storage path {}",
                        storage_path.display()
                    );
                };
                probe.push(seg);
                match std::fs::symlink_metadata(&probe) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() || !meta.is_dir() {
                            anyhow::bail!(
                                "Refusing symlink or non-directory component in RAG storage path: {}",
                                probe.display()
                            );
                        }
                        deepest_existing = probe.clone();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e.into()),
                }
            }
            let canon_existing = std::fs::canonicalize(&deepest_existing)?;
            if !canon_existing.starts_with(&canon_root) {
                anyhow::bail!(
                    "RAG storage path {} escaped canonical workspace root {}",
                    canon_existing.display(),
                    canon_root.display()
                );
            }
            if post_create {
                let canon_storage = std::fs::canonicalize(storage_path)?;
                if !canon_storage.starts_with(&canon_root) {
                    anyhow::bail!(
                        "Persisted RAG storage path {} escaped canonical workspace root {}",
                        canon_storage.display(),
                        canon_root.display()
                    );
                }
            }
        }
        Ok(())
    }

    /// Save index to disk
    pub fn save(&self) -> Result<()> {
        self.validate_storage_path_safety(false)?;
        self.store.save()?;
        self.validate_storage_path_safety(true)
    }

    /// Load index from disk
    pub fn load(&mut self) -> Result<()> {
        self.validate_storage_path_safety(false)?;
        let Some(storage_path) = self.storage_path.clone() else {
            return self.store.load();
        };

        let scan = scan_indexable_files(&self.watcher);
        if let Some(first_err) = scan.walk_errors.first() {
            anyhow::bail!(
                "RAG cache load failed during directory walk ({first_err}); persisted index retained"
            );
        }

        let mut staged_store = self.store.staging_store().with_storage(storage_path);
        staged_store.load()?;

        // Persisted collections predate the traversal hardening above.  Do
        // not let chunks for files which the current scan would refuse reach
        // search: that includes deleted/excluded files, nested private tool
        // state, symlinks, and paths outside the explicitly selected root.
        // Comparing against the walk result also applies the current root
        // policy to legacy cache entries: explicit private discovery roots,
        // canonical aliases to them, and nested private state are all denied.
        let allowed_paths: HashSet<PathBuf> = scan.files.into_iter().collect();
        let persisted_paths: HashSet<PathBuf> = staged_store
            .get_collection(&self.collection_name)
            .into_iter()
            .flat_map(|collection| collection.chunks())
            .map(|chunk| chunk.metadata.file_path.to_path_buf())
            .collect();

        let mut disallowed_paths: HashSet<PathBuf> = HashSet::new();
        let mut stale_unindexed_files = 0usize;
        let mut allowed_persisted_count = 0usize;
        for path in persisted_paths {
            if !allowed_paths.contains(&path) {
                disallowed_paths.insert(path);
                continue;
            }
            allowed_persisted_count = allowed_persisted_count.saturating_add(1);
            let matches_current = staged_store
                .file_chunks_match_current(&self.collection_name, &path)
                .with_context(|| {
                    format!(
                        "RAG cache load failed while verifying persisted chunks against {}; persisted index retained",
                        path.display()
                    )
                })?;
            if !matches_current {
                stale_unindexed_files = stale_unindexed_files.saturating_add(1);
                disallowed_paths.insert(path);
            }
        }

        let mut removal_failed = false;
        for path in &disallowed_paths {
            if staged_store
                .remove_file(&self.collection_name, path)
                .is_err()
            {
                removal_failed = true;
                break;
            }
        }
        let still_contains_disallowed = staged_store
            .get_collection(&self.collection_name)
            .is_some_and(|collection| {
                collection.chunks().iter().any(|chunk| {
                    let path = chunk.metadata.file_path.as_ref();
                    !allowed_paths.contains(path) || disallowed_paths.contains(path)
                })
            });
        if removal_failed || still_contains_disallowed {
            // A malformed or incomplete persisted index may make selective
            // removal impossible.  In that case discard the cache rather
            // than risk serving a private chunk.
            staged_store.delete_collection(&self.collection_name);
            staged_store.collection(&self.collection_name, CollectionScope::Project);
            stale_unindexed_files = allowed_persisted_count;
        } else if !disallowed_paths.is_empty() {
            tracing::warn!(
                collection = %self.collection_name,
                removed_files = disallowed_paths.len(),
                "Removed stale or disallowed files from persisted RAG cache"
            );
        }

        let mut chunk_counts_by_file: HashMap<PathBuf, usize> = HashMap::new();
        let mut total_chunks = 0usize;
        if let Some(collection) = staged_store.get_collection(&self.collection_name) {
            total_chunks = collection.chunks().len();
            for chunk in collection.chunks() {
                *chunk_counts_by_file
                    .entry(chunk.metadata.file_path.to_path_buf())
                    .or_insert(0) += 1;
            }
        }

        let mut loaded_indexed_files: HashMap<PathBuf, IndexedFile> = HashMap::new();
        let mut files_by_language: HashMap<String, usize> = HashMap::new();
        let mut total_tokens = 0usize;
        for (path, chunk_count) in chunk_counts_by_file {
            let lang = path
                .extension()
                .map(|e| e.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown".to_string());
            *files_by_language.entry(lang.clone()).or_insert(0) += 1;
            if let Ok(content) = read_indexable_text(&path) {
                total_tokens = total_tokens.saturating_add(estimate_content_tokens(&content));
            }
            let metadata = path.metadata().ok();
            let modified_at = metadata
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let size = metadata.map(|m| m.len()).unwrap_or(0);
            loaded_indexed_files.insert(
                path.clone(),
                IndexedFile {
                    path,
                    modified_at,
                    chunk_count,
                    size,
                    language: lang,
                },
            );
        }

        // Loading cache data is not proof that every current file on disk is
        // indexed. Leave the watcher empty so the next update checks every
        // allowed file from disk and cannot mistake persisted content for a
        // current snapshot.
        let omitted_files = scan.omitted_files.saturating_add(stale_unindexed_files);
        self.store = staged_store;
        self.watcher.tracked_files.clear();
        self.stats = RagStats {
            total_files: loaded_indexed_files.len(),
            total_chunks,
            total_tokens,
            last_full_index: None,
            last_update: None,
            build_time_ms: 0,
            files_by_language,
            incomplete: omitted_files > 0,
            omitted_files,
        };
        self.indexed_files = loaded_indexed_files;
        Ok(())
    }

    /// Search with specific filters
    pub async fn search_with_filter(
        &self,
        query: &str,
        filter: SearchFilter,
    ) -> Result<Vec<SearchResult>> {
        self.store
            .search(
                &self.collection_name,
                query,
                self.config.top_k,
                Some(&filter),
            )
            .await
    }

    /// Get context for specific files
    pub async fn context_for_files(
        &self,
        paths: &[PathBuf],
        query: &str,
    ) -> Result<RetrievedContext> {
        let start = Instant::now();

        let mut all_results = Vec::new();
        for path in paths {
            let filter = SearchFilter::new()
                .with_file_pattern(path.to_string_lossy().to_string())
                .with_min_score(self.config.min_score);

            if let Ok(results) = self
                .store
                .search(
                    &self.collection_name,
                    query,
                    self.config.top_k,
                    Some(&filter),
                )
                .await
            {
                all_results.extend(results);
            }
        }

        // Sort by score
        all_results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Take top k
        all_results.truncate(self.config.top_k);

        let refs: Vec<&SearchResult> = all_results.iter().collect();
        let (context, sources, token_count, omitted_chunks) =
            self.assemble_context_within(&refs, self.config.max_context_tokens);

        Ok(RetrievedContext {
            context,
            sources,
            token_count,
            query: query.to_string(),
            retrieval_time_ms: start.elapsed().as_millis() as u64,
            omitted_chunks,
            incomplete: self.stats.incomplete || self.stats.omitted_files > 0,
            omitted_files: self.stats.omitted_files,
        })
    }
}

/// Context builder for creating LLM prompts with RAG context
pub struct ContextBuilder {
    /// Base system prompt
    system_prompt: String,
    /// Retrieved context
    context: Option<RetrievedContext>,
    /// Additional instructions
    instructions: Vec<String>,
    /// User query
    query: Option<String>,
}

impl ContextBuilder {
    /// Create new context builder
    pub fn new() -> Self {
        Self {
            system_prompt: String::new(),
            context: None,
            instructions: Vec::new(),
            query: None,
        }
    }

    /// Set system prompt
    pub fn with_system(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt = prompt.into();
        self
    }

    /// Add retrieved context
    pub fn with_context(mut self, context: RetrievedContext) -> Self {
        self.context = Some(context);
        self
    }

    /// Add instruction
    pub fn with_instruction(mut self, instruction: impl Into<String>) -> Self {
        self.instructions.push(instruction.into());
        self
    }

    /// Set user query
    pub fn with_query(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    /// Build the final prompt
    pub fn build(self) -> String {
        let mut parts = Vec::new();

        // System prompt
        if !self.system_prompt.is_empty() {
            parts.push(self.system_prompt);
        }

        // Retrieved context
        if let Some(context) = self.context {
            let mut section = format!(
                "## Relevant Code Context\n\nThe following code snippets are relevant to your query:\n\n{}",
                context.context
            );
            if context.incomplete {
                section.push_str(&format!(
                    "\n\n// [RAG index incomplete: {} file(s)/director(ies) omitted during discovery; absence is not confirmed]",
                    context.omitted_files
                ));
            }
            parts.push(section);
        }

        // Instructions
        if !self.instructions.is_empty() {
            parts.push(format!(
                "## Instructions\n\n{}",
                self.instructions.join("\n- ")
            ));
        }

        // User query
        if let Some(query) = self.query {
            parts.push(format!("## Query\n\n{}", query));
        }

        parts.join("\n\n")
    }

    /// Get estimated token count
    pub fn token_count(&self) -> usize {
        let mut count = estimate_content_tokens(&self.system_prompt);

        if let Some(ref ctx) = self.context {
            count += ctx.token_count;
        }

        for inst in &self.instructions {
            count += estimate_content_tokens(inst);
        }

        if let Some(ref q) = self.query {
            count += estimate_content_tokens(q);
        }

        count
    }
}

impl Default for ContextBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/rag/rag_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod rag_ancestor_symlink_persistence_tests {
    use super::*;
    use crate::analysis::vector_store::MockEmbeddingProvider;
    use std::os::unix::fs::symlink;

    #[tokio::test]
    async fn rag_engine_save_and_load_reject_ancestor_symlinks_without_writing_outside_target() {
        let sandbox = tempfile::tempdir().unwrap();
        let ws = sandbox.path().join("workspace");
        let outside = sandbox.path().join("outside");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(ws.join("src/lib.rs"), "pub fn rag_fn() -> usize { 1 }\n").unwrap();

        symlink(&outside, ws.join("cache_link")).unwrap();
        let escaped_storage = ws.join("cache_link/rag_index");

        let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
        let mut engine = RagEngine::new(&ws, Arc::clone(&provider), RagConfig::rust())
            .with_storage(&escaped_storage);
        engine.build_index().await.unwrap();

        assert!(
            engine.save().is_err(),
            "RagEngine::save must reject storage_path traversing an ancestor symlink"
        );
        assert!(
            std::fs::read_dir(&outside).unwrap().next().is_none(),
            "outside target must remain completely untouched after RagEngine::save refusal"
        );

        let mut reload_engine =
            RagEngine::new(&ws, provider, RagConfig::rust()).with_storage(&escaped_storage);
        assert!(
            reload_engine.load().is_err(),
            "RagEngine::load must also reject storage_path traversing an ancestor symlink"
        );
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    }
}
