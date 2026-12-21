//! Vector Memory System
//!
//! Semantic vector storage for code search and memory.
//! Local-first design - no external server required.
//!
//! Uses exact cosine similarity search over L2-normalized embeddings
//! with soft-delete tombstones and automatic compaction.
//!
//! Features:
//! - Code chunking strategies (functions, structs, modules)
//! - Embedding generation interface (pluggable backends)
//! - Similarity search with filters
//! - Collection management (project, session, global)
//! - Persistence to disk

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::warn;

// ---------------------------------------------------------------------------
// Serde helpers for Arc<Path> and Arc<str>
// ---------------------------------------------------------------------------

mod arc_path_serde {
    use super::*;

    pub fn serialize<S: Serializer>(path: &Arc<Path>, serializer: S) -> Result<S::Ok, S::Error> {
        path.as_ref().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<Path>, D::Error> {
        let pb = PathBuf::deserialize(deserializer)?;
        Ok(Arc::from(pb.as_path()))
    }
}

mod arc_str_serde {
    use super::*;

    pub fn serialize<S: Serializer>(s: &Arc<str>, serializer: S) -> Result<S::Ok, S::Error> {
        s.as_ref().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<str>, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Arc::from(s.as_str()))
    }
}

/// Embedding dimension (common for small models)
pub const EMBEDDING_DIM: usize = 384;

/// Maximum chunks per collection
pub const MAX_CHUNKS: usize = 100_000;

/// Maximum vocabulary size for TF-IDF provider before eviction occurs
pub const MAX_VOCABULARY_SIZE: usize = 50_000;

/// Chunk types for code organization
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ChunkType {
    /// Function or method definition
    Function,
    /// Struct or class definition
    Struct,
    /// Enum definition
    Enum,
    /// Trait or interface definition
    Trait,
    /// Implementation block
    Impl,
    /// Module or namespace
    Module,
    /// Import statements
    Import,
    /// Comment or documentation
    Comment,
    /// Test function
    Test,
    /// Constant or static
    Constant,
    /// Generic code block
    #[default]
    CodeBlock,
    /// Plain text (non-code)
    Text,
}

impl ChunkType {
    /// Get weight for relevance scoring
    pub fn weight(&self) -> f32 {
        match self {
            Self::Function => 1.0,
            Self::Struct => 1.0,
            Self::Enum => 0.9,
            Self::Trait => 1.0,
            Self::Impl => 0.8,
            Self::Module => 0.7,
            Self::Import => 0.3,
            Self::Comment => 0.5,
            Self::Test => 0.8,
            Self::Constant => 0.6,
            Self::CodeBlock => 0.7,
            Self::Text => 0.5,
        }
    }
}

/// Metadata for a code chunk
///
/// `file_path` and `language` use `Arc` to avoid duplicating the same
/// strings across many chunks originating from the same source file.
/// Cloning an `Arc` is a cheap pointer copy instead of a heap allocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkMetadata {
    /// Source file path (shared across chunks from the same file)
    #[serde(with = "arc_path_serde")]
    pub file_path: Arc<Path>,
    /// Start line (1-indexed)
    pub start_line: usize,
    /// End line (1-indexed)
    pub end_line: usize,
    /// Byte offset within `start_line` for pieces split from one oversized
    /// line. Older persisted chunks predate this field and start at offset 0.
    #[serde(default)]
    pub byte_offset: usize,
    /// Chunk type
    pub chunk_type: ChunkType,
    /// Symbol name if applicable (function name, struct name, etc.)
    pub symbol_name: Option<String>,
    /// Language identifier (shared across chunks from the same file)
    #[serde(with = "arc_str_serde")]
    pub language: Arc<str>,
    /// Hash of content for deduplication
    pub content_hash: String,
    /// Timestamp when indexed
    pub indexed_at: u64,
    /// Custom tags
    pub tags: Vec<String>,
}

impl ChunkMetadata {
    /// Create new metadata.
    ///
    /// Accepts `Into<Arc<Path>>` and `Into<Arc<str>>` so callers can pass
    /// a `PathBuf`, `&Path`, or a pre-existing `Arc<Path>` (cheap clone for
    /// batches of chunks from the same file). Same for language strings.
    pub fn new(
        file_path: impl Into<Arc<Path>>,
        start_line: usize,
        end_line: usize,
        chunk_type: ChunkType,
        language: impl Into<Arc<str>>,
        content: &str,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        let content_hash = hex::encode(hasher.finalize());

        let indexed_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Self {
            file_path: file_path.into(),
            start_line,
            end_line,
            byte_offset: 0,
            chunk_type,
            symbol_name: None,
            language: language.into(),
            content_hash,
            indexed_at,
            tags: Vec::new(),
        }
    }

    /// Set symbol name
    pub fn with_symbol(mut self, name: impl Into<String>) -> Self {
        self.symbol_name = Some(name.into());
        self
    }

    /// Add tag
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }
}

/// A chunk of code with its embedding
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeChunk {
    /// Unique identifier
    pub id: String,
    /// The actual content
    pub content: String,
    /// Metadata about the chunk
    pub metadata: ChunkMetadata,
    /// Embedding vector (if computed)
    #[serde(skip)]
    pub embedding: Option<Vec<f32>>,
}

impl CodeChunk {
    fn stable_id(metadata: &ChunkMetadata) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            metadata.file_path.display(),
            metadata.start_line,
            metadata.end_line,
            metadata.byte_offset,
            metadata.content_hash
        )
    }

    fn refresh_id(&mut self) {
        self.id = Self::stable_id(&self.metadata);
    }

    /// Create a new code chunk
    pub fn new(content: String, metadata: ChunkMetadata) -> Self {
        let id = Self::stable_id(&metadata);

        Self {
            id,
            content,
            metadata,
            embedding: None,
        }
    }

    /// Set embedding
    pub fn with_embedding(mut self, embedding: Vec<f32>) -> Self {
        self.embedding = Some(embedding);
        self
    }

    /// Get content length
    pub fn len(&self) -> usize {
        self.content.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }
}

/// Search result with similarity score
#[derive(Debug, Clone)]
pub struct SearchResult {
    /// The matching chunk
    pub chunk: CodeChunk,
    /// Similarity score (0.0 - 1.0)
    pub score: f32,
    /// Distance from query
    pub distance: f32,
}

/// Filter for search queries
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    /// Filter by file paths (glob patterns)
    pub file_patterns: Vec<String>,
    /// Filter by chunk types
    pub chunk_types: Vec<ChunkType>,
    /// Filter by language
    pub languages: Vec<String>,
    /// Filter by tags
    pub tags: Vec<String>,
    /// Minimum score threshold
    pub min_score: Option<f32>,
}

impl SearchFilter {
    /// Create new filter
    pub fn new() -> Self {
        Self::default()
    }

    /// Filter by file pattern
    pub fn with_file_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.file_patterns.push(pattern.into());
        self
    }

    /// Filter by chunk type
    pub fn with_chunk_type(mut self, chunk_type: ChunkType) -> Self {
        self.chunk_types.push(chunk_type);
        self
    }

    /// Filter by language
    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.languages.push(language.into());
        self
    }

    /// Filter by tag
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Set minimum score
    pub fn with_min_score(mut self, score: f32) -> Self {
        self.min_score = Some(score);
        self
    }

    /// Check if a chunk matches the filter
    pub fn matches(&self, chunk: &CodeChunk) -> bool {
        // Check file patterns
        if !self.file_patterns.is_empty() {
            let path_str = chunk.metadata.file_path.to_string_lossy();
            let matches = self.file_patterns.iter().any(|pattern| {
                pattern == path_str.as_ref()
                    || glob::Pattern::new(pattern)
                        .map(|p| p.matches(&path_str))
                        .unwrap_or(false)
            });
            if !matches {
                return false;
            }
        }

        // Check chunk types
        if !self.chunk_types.is_empty() && !self.chunk_types.contains(&chunk.metadata.chunk_type) {
            return false;
        }

        // Check languages
        if !self.languages.is_empty()
            && !self
                .languages
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&chunk.metadata.language))
        {
            return false;
        }

        // Check tags
        self.tags.is_empty() || self.tags.iter().any(|t| chunk.metadata.tags.contains(t))
    }
}

/// Collection scope for organizing chunks
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CollectionScope {
    /// Project-specific (tied to a git repo or directory)
    #[default]
    Project,
    /// Session-specific (temporary, cleared on restart)
    Session,
    /// Global (shared across all projects)
    Global,
}

/// Health status of a vector index
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexHealth {
    /// Index is consistent: no NaN/Inf, no duplicates, dimensions match
    Healthy,
    /// Index has minor issues (e.g., duplicate IDs) but is still usable
    Degraded,
    /// Index is corrupt (e.g., NaN/Inf values, dimension mismatches) and must be rebuilt
    Corrupt,
}

/// Vector collection
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorCollection {
    /// Collection name
    pub name: String,
    /// Collection scope
    pub scope: CollectionScope,
    /// Chunks in this collection (persisted so RAG survives restarts)
    chunks: Vec<CodeChunk>,
    /// Index of chunk IDs to positions — rebuilt after deserialization
    #[serde(skip)]
    id_index: HashMap<String, usize>,
    /// File path to chunk IDs index
    file_index: HashMap<PathBuf, Vec<String>>,
    /// Created timestamp
    pub created_at: u64,
    /// Last updated timestamp
    pub updated_at: u64,
}

impl VectorCollection {
    /// Create new collection
    pub fn new(name: impl Into<String>, scope: CollectionScope) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Self {
            name: name.into(),
            scope,
            chunks: Vec::new(),
            id_index: HashMap::new(),
            file_index: HashMap::new(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Add a chunk to the collection
    pub fn add_chunk(&mut self, chunk: CodeChunk) -> Result<()> {
        if let Some(&existing_idx) = self.id_index.get(&chunk.id) {
            let old_file_path = self.chunks[existing_idx].metadata.file_path.to_path_buf();
            let remove_old_file = if let Some(file_chunks) = self.file_index.get_mut(&old_file_path)
            {
                file_chunks.retain(|cid| cid != &chunk.id);
                file_chunks.is_empty()
            } else {
                false
            };
            if remove_old_file {
                self.file_index.remove(&old_file_path);
            }

            let file_chunks = self
                .file_index
                .entry(chunk.metadata.file_path.to_path_buf())
                .or_default();
            if !file_chunks.contains(&chunk.id) {
                file_chunks.push(chunk.id.clone());
            }
            self.chunks[existing_idx] = chunk;
        } else {
            if self.chunks.len() >= MAX_CHUNKS {
                return Err(anyhow!(
                    "Collection {} is full (max {} chunks)",
                    self.name,
                    MAX_CHUNKS
                ));
            }

            // Update file index (convert Arc<Path> to PathBuf for the index key)
            self.file_index
                .entry(chunk.metadata.file_path.to_path_buf())
                .or_default()
                .push(chunk.id.clone());

            // Add to chunks
            let idx = self.chunks.len();
            self.id_index.insert(chunk.id.clone(), idx);
            self.chunks.push(chunk);
        }

        self.updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Ok(())
    }

    /// Get chunk by ID
    pub fn get_chunk(&self, id: &str) -> Option<&CodeChunk> {
        self.id_index.get(id).map(|&idx| &self.chunks[idx])
    }

    /// Remove chunk by ID
    pub fn remove_chunk(&mut self, id: &str) -> Option<CodeChunk> {
        if let Some(&idx) = self.id_index.get(id) {
            // Use swap_remove for O(1) removal instead of O(N) shift
            let chunk = self.chunks.swap_remove(idx);
            self.id_index.remove(id);

            // If the removed element wasn't the last one, update the index
            // for the element that was swapped into position `idx`
            if idx < self.chunks.len() {
                self.id_index.insert(self.chunks[idx].id.clone(), idx);
            }

            // Update file index and remove empty file entries
            let file_path = chunk.metadata.file_path.as_ref();
            let remove_file_entry = if let Some(file_chunks) = self.file_index.get_mut(file_path) {
                file_chunks.retain(|cid| cid != id);
                file_chunks.is_empty()
            } else {
                false
            };
            if remove_file_entry {
                self.file_index.remove(file_path);
            }

            self.updated_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();

            Some(chunk)
        } else {
            None
        }
    }

    /// Remove all chunks for a file
    pub fn remove_file(&mut self, path: &Path) {
        if let Some(chunk_ids) = self.file_index.remove(path) {
            let ids_to_remove: HashSet<&String> = chunk_ids.iter().collect();

            // Retain only chunks not in the removal set -- O(N) single pass
            self.chunks.retain(|c| !ids_to_remove.contains(&c.id));

            // Rebuild id_index after bulk removal
            self.id_index.clear();
            for (i, c) in self.chunks.iter().enumerate() {
                self.id_index.insert(c.id.clone(), i);
            }

            self.updated_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
        }
    }

    fn chunk_ids_for_file(&self, path: &Path) -> Vec<String> {
        self.file_index.get(path).cloned().unwrap_or_default()
    }

    /// Rebuild the derived ID and file indexes from the `chunks` vector.
    ///
    /// Must be called after deserialization because `id_index` is
    /// `#[serde(skip)]` — it is derivable from `chunks` but not persisted.
    pub fn rebuild_id_index(&mut self) {
        self.id_index.clear();
        self.file_index.clear();
        for (i, chunk) in self.chunks.iter().enumerate() {
            self.id_index.insert(chunk.id.clone(), i);
            self.file_index
                .entry(chunk.metadata.file_path.to_path_buf())
                .or_default()
                .push(chunk.id.clone());
        }
    }

    /// Get all chunks
    pub fn chunks(&self) -> &[CodeChunk] {
        &self.chunks
    }

    /// Get chunk count
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Get files in collection
    pub fn files(&self) -> Vec<&PathBuf> {
        self.file_index.keys().collect()
    }
}

/// Trait for embedding generation.
///
/// NOTE: Prefer using `EmbeddingBackend` enum dispatch instead of
/// `Arc<dyn EmbeddingProvider>` for new code. The trait is retained
/// as documentation of the interface contract.
#[async_trait::async_trait]
pub trait EmbeddingProvider: Send + Sync {
    /// Generate embedding for text
    async fn embed(&self, text: &str) -> Result<Vec<f32>>;

    /// Generate embeddings for multiple texts
    ///
    /// Default implementation embeds one text at a time; providers with a
    /// native batch endpoint (e.g. `HttpEmbeddingProvider`) override this.
    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let mut results = Vec::with_capacity(texts.len());
        for text in texts {
            results.push(self.embed(text).await?);
        }
        Ok(results)
    }

    /// Get embedding dimension
    fn dimension(&self) -> usize;
}

/// Mock embedding provider for testing
pub struct MockEmbeddingProvider {
    dimension: usize,
    #[cfg(test)]
    fail_on_substring: Option<String>,
}

impl MockEmbeddingProvider {
    /// Create new mock provider
    pub fn new(dimension: usize) -> Self {
        Self {
            dimension,
            #[cfg(test)]
            fail_on_substring: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn failing_on(dimension: usize, marker: impl Into<String>) -> Self {
        Self {
            dimension,
            fail_on_substring: Some(marker.into()),
        }
    }
}

impl Default for MockEmbeddingProvider {
    fn default() -> Self {
        Self::new(EMBEDDING_DIM)
    }
}

#[async_trait::async_trait]
impl EmbeddingProvider for MockEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        #[cfg(test)]
        if self
            .fail_on_substring
            .as_deref()
            .is_some_and(|marker| text.contains(marker))
        {
            anyhow::bail!("mock embedding failure for configured marker");
        }

        // Generate deterministic embedding based on text hash
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        let hash = hasher.finalize();

        let mut embedding = vec![0.0f32; self.dimension];
        for (i, byte) in hash.iter().cycle().take(self.dimension).enumerate() {
            embedding[i] = (*byte as f32 - 128.0) / 128.0;
        }

        // Normalize
        let norm: f32 = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut embedding {
                *x /= norm;
            }
        }

        Ok(embedding)
    }

    fn dimension(&self) -> usize {
        self.dimension
    }
}

/// Simple TF-IDF based embedding provider (no external dependencies)
pub struct TfIdfEmbeddingProvider {
    dimension: usize,
    /// Maps token -> dimension index
    vocabulary: Arc<RwLock<HashMap<String, usize>>>,
    /// Tracks usage count per token for eviction decisions
    usage_counts: Arc<RwLock<HashMap<String, u64>>>,
}

impl TfIdfEmbeddingProvider {
    /// Create new TF-IDF provider
    pub fn new(dimension: usize) -> Self {
        Self {
            dimension,
            vocabulary: Arc::new(RwLock::new(HashMap::new())),
            usage_counts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn tokenize(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|s| s.len() > 1)
            .map(String::from)
            .collect()
    }

    fn get_or_create_index(&self, token: &str) -> usize {
        // Fast path: token already in vocabulary
        {
            let read = self.vocabulary.read().unwrap_or_else(|e| e.into_inner());
            if let Some(&idx) = read.get(token) {
                drop(read);
                // Increment usage count
                let mut counts = self.usage_counts.write().unwrap_or_else(|e| e.into_inner());
                *counts.entry(token.to_string()).or_default() += 1;
                return idx;
            }
        }

        // Slow path: insert new token
        let mut write = self.vocabulary.write().unwrap_or_else(|e| e.into_inner());
        // Double-check after acquiring write lock
        if let Some(&idx) = write.get(token) {
            drop(write);
            let mut counts = self.usage_counts.write().unwrap_or_else(|e| e.into_inner());
            *counts.entry(token.to_string()).or_default() += 1;
            return idx;
        }

        let idx = write.len() % self.dimension;
        write.insert(token.to_string(), idx);

        // Evict least-used terms if vocabulary exceeds the cap
        if write.len() > MAX_VOCABULARY_SIZE {
            let mut counts = self.usage_counts.write().unwrap_or_else(|e| e.into_inner());
            let evict_count = (write.len() - MAX_VOCABULARY_SIZE).max(MAX_VOCABULARY_SIZE / 10);

            warn!(
                "TF-IDF vocabulary exceeded cap of {}; evicting {} least-used terms",
                MAX_VOCABULARY_SIZE, evict_count
            );

            // Find the least-used terms to evict
            let mut terms_by_usage: Vec<(String, u64)> = write
                .keys()
                .map(|k| {
                    let count = counts.get(k).copied().unwrap_or(0);
                    (k.clone(), count)
                })
                .collect();
            terms_by_usage.sort_by_key(|(_, count)| *count);

            for (term, _) in terms_by_usage.into_iter().take(evict_count) {
                // Don't evict the token we just inserted
                if term != token {
                    write.remove(&term);
                    counts.remove(&term);
                }
            }
        }

        // Track usage for the newly inserted token
        drop(write);
        let mut counts = self.usage_counts.write().unwrap_or_else(|e| e.into_inner());
        *counts.entry(token.to_string()).or_default() += 1;

        idx
    }
}

impl Default for TfIdfEmbeddingProvider {
    fn default() -> Self {
        Self::new(EMBEDDING_DIM)
    }
}

#[async_trait::async_trait]
impl EmbeddingProvider for TfIdfEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let tokens = Self::tokenize(text);
        let mut embedding = vec![0.0f32; self.dimension];

        // Count term frequencies
        let mut tf: HashMap<String, f32> = HashMap::new();
        for token in &tokens {
            *tf.entry(token.clone()).or_default() += 1.0;
        }

        // Build embedding
        for (token, count) in tf {
            let idx = self.get_or_create_index(&token);
            embedding[idx] += count / tokens.len() as f32;
        }

        // Normalize
        let norm: f32 = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut embedding {
                *x /= norm;
            }
        }

        Ok(embedding)
    }

    fn dimension(&self) -> usize {
        self.dimension
    }
}

/// In-memory vector index backed by exact cosine similarity over L2-normalized embeddings.
///
/// Deletions are handled via a soft-delete set that filters results;
/// the index is compacted when the deletion ratio exceeds 30%.
pub struct VectorIndex {
    /// Embeddings (row-major, L2-normalized at insert time).
    /// Kept for search, serialization, and integrity checks.
    embeddings: Vec<Vec<f32>>,
    /// Chunk IDs corresponding to each embedding slot.
    chunk_ids: Vec<String>,
    /// Expected embedding dimension.
    dimension: usize,
    /// Indices that have been logically deleted. Filtered out at query time
    /// and compacted periodically.
    deleted: HashSet<usize>,
}

impl VectorIndex {
    /// Create a new, empty index for vectors of the given `dimension`.
    pub fn new(dimension: usize) -> Self {
        Self {
            embeddings: Vec::new(),
            chunk_ids: Vec::new(),
            dimension,
            deleted: HashSet::new(),
        }
    }

    /// Number of live (non-deleted) entries.
    pub fn len(&self) -> usize {
        self.embeddings.len().saturating_sub(self.deleted.len())
    }

    /// Whether the index contains zero live entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Embedding width accepted by this index.
    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// Total allocated slots (including soft-deleted entries prior to compaction).
    pub fn total_slots(&self) -> usize {
        self.embeddings.len()
    }

    /// Update the expected embedding dimension (used by integrity checks and tests).
    pub fn set_dimension(&mut self, dimension: usize) {
        self.dimension = dimension;
    }

    /// Add an embedding to the index.
    ///
    /// The embedding is L2-normalized at insert time so that dot-product
    /// similarity equals cosine similarity.
    pub fn add(&mut self, chunk_id: String, mut embedding: Vec<f32>) -> Result<()> {
        if embedding.len() != self.dimension {
            return Err(anyhow!(
                "Embedding dimension mismatch: expected {}, got {}",
                self.dimension,
                embedding.len()
            ));
        }

        Self::l2_normalize(&mut embedding);

        self.embeddings.push(embedding);
        self.chunk_ids.push(chunk_id);
        Ok(())
    }

    /// Remove all live embeddings matching `chunk_id`.
    ///
    /// Matching live entries are soft-deleted (filtered from search results).
    /// When the fraction of deleted entries exceeds 30%, the index is compacted
    /// automatically. Returns the exact count of live rows newly soft-deleted.
    pub fn remove(&mut self, chunk_id: &str) -> usize {
        let mut removed = 0usize;
        for (i, id) in self.chunk_ids.iter().enumerate() {
            if id == chunk_id && self.deleted.insert(i) {
                removed += 1;
            }
        }
        if removed > 0 && self.deleted.len() * 10 > self.embeddings.len() * 3 {
            self.compact();
        }
        removed
    }

    /// Whether at least one live (non-deleted) row in this index matches `chunk_id`.
    pub fn contains_live_id(&self, chunk_id: &str) -> bool {
        self.chunk_ids
            .iter()
            .enumerate()
            .any(|(i, id)| !self.deleted.contains(&i) && id == chunk_id)
    }

    /// Exact count of live (non-deleted) rows in this index matching `chunk_id`.
    pub fn live_count_for_id(&self, chunk_id: &str) -> usize {
        self.chunk_ids
            .iter()
            .enumerate()
            .filter(|(i, id)| !self.deleted.contains(i) && id.as_str() == chunk_id)
            .count()
    }

    /// Search for the `k` most similar embeddings to `query`.
    ///
    /// Returns `(chunk_id, cosine_similarity)` pairs sorted by
    /// descending similarity.
    pub fn search(&self, query: &[f32], k: usize) -> Vec<(String, f32)> {
        if query.len() != self.dimension
            || k == 0
            || self.is_empty()
            || !query.iter().all(|v| v.is_finite())
        {
            return Vec::new();
        }

        // Normalize the query so dot-product == cosine similarity.
        let mut normed = query.to_vec();
        Self::l2_normalize(&mut normed);
        if !normed.iter().all(|v| v.is_finite()) {
            return Vec::new();
        }

        let mut scored: Vec<(usize, f32)> = self
            .embeddings
            .iter()
            .enumerate()
            .filter(|(idx, emb)| {
                !self.deleted.contains(idx)
                    && emb.len() == self.dimension
                    && emb.iter().all(|v| v.is_finite())
            })
            .map(|(idx, emb)| {
                let distance = (1.0 - Self::dot_product(&normed, emb)).clamp(0.0, 2.0);
                let similarity = 1.0 - distance;
                (idx, similarity)
            })
            .collect();

        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        scored.truncate(k);

        scored
            .into_iter()
            .filter_map(|(idx, similarity)| {
                self.chunk_ids
                    .get(idx)
                    .map(|chunk_id| (chunk_id.clone(), similarity))
            })
            .collect()
    }

    /// Clear the entire index.
    pub fn clear(&mut self) {
        self.embeddings.clear();
        self.chunk_ids.clear();
        self.deleted.clear();
    }

    /// Compact the index, dropping soft-deleted entries.
    ///
    /// Called automatically when the deletion ratio exceeds the threshold,
    /// but can also be invoked manually.
    pub fn compact(&mut self) {
        if self.deleted.is_empty() {
            return;
        }
        let mut new_embeddings = Vec::with_capacity(self.len());
        let mut new_chunk_ids = Vec::with_capacity(self.len());

        for (i, (emb, cid)) in self
            .embeddings
            .iter()
            .zip(self.chunk_ids.iter())
            .enumerate()
        {
            if !self.deleted.contains(&i) {
                new_embeddings.push(emb.clone());
                new_chunk_ids.push(cid.clone());
            }
        }

        self.embeddings = new_embeddings;
        self.chunk_ids = new_chunk_ids;
        self.deleted.clear();
    }

    // ------------------------------------------------------------------
    // Serialization helpers
    // ------------------------------------------------------------------

    /// Return the live (non-deleted) embeddings and chunk IDs for
    /// serialization.  Filters out soft-deleted entries.
    pub(crate) fn live_data_owned(&self) -> (Vec<Vec<f32>>, Vec<String>) {
        if self.deleted.is_empty() {
            return (self.embeddings.clone(), self.chunk_ids.clone());
        }
        let mut embs = Vec::with_capacity(self.len());
        let mut ids = Vec::with_capacity(self.len());
        for (i, (e, c)) in self
            .embeddings
            .iter()
            .zip(self.chunk_ids.iter())
            .enumerate()
        {
            if !self.deleted.contains(&i) {
                embs.push(e.clone());
                ids.push(c.clone());
            }
        }
        (embs, ids)
    }

    // ------------------------------------------------------------------
    // Static helpers
    // ------------------------------------------------------------------

    /// Dot product between two vectors.
    #[inline]
    fn dot_product(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
    }

    /// L2-normalize a vector in place.  Zero vectors are left unchanged.
    fn l2_normalize(v: &mut [f32]) {
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in v.iter_mut() {
                *x /= norm;
            }
        }
    }

    /// Cosine similarity between two arbitrary vectors.
    ///
    /// Normalizes both inputs before computing the dot product.
    pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
        let mut na = a.to_vec();
        let mut nb = b.to_vec();
        Self::l2_normalize(&mut na);
        Self::l2_normalize(&mut nb);
        Self::dot_product(&na, &nb)
    }

    // ------------------------------------------------------------------
    // Integrity / health
    // ------------------------------------------------------------------

    /// Verify index integrity, returning a list of issues found.
    ///
    /// Checks for:
    /// - Mismatched embedding dimensions
    /// - NaN or Inf values in vectors
    /// - Duplicate chunk IDs
    /// - Empty embedding vectors
    pub fn verify_index_integrity(&self) -> Vec<String> {
        let mut issues = Vec::new();

        // Check for duplicate IDs (among live entries only)
        let mut seen_ids = HashSet::new();
        for (i, id) in self.chunk_ids.iter().enumerate() {
            if self.deleted.contains(&i) {
                continue;
            }
            if !seen_ids.insert(id.as_str()) {
                issues.push(format!("Duplicate chunk ID: {}", id));
            }
        }

        // Check each live embedding
        for (i, embedding) in self.embeddings.iter().enumerate() {
            if self.deleted.contains(&i) {
                continue;
            }
            let id = self
                .chunk_ids
                .get(i)
                .map(|s| s.as_str())
                .unwrap_or("<missing>");

            // Dimension mismatch
            if embedding.len() != self.dimension {
                issues.push(format!(
                    "Dimension mismatch for '{}': expected {}, got {}",
                    id,
                    self.dimension,
                    embedding.len()
                ));
            }

            // Empty vector
            if embedding.is_empty() {
                issues.push(format!("Empty embedding vector for '{}'", id));
                continue;
            }

            // NaN / Inf values
            let has_nan = embedding.iter().any(|v| v.is_nan());
            let has_inf = embedding.iter().any(|v| v.is_infinite());
            if has_nan {
                issues.push(format!("NaN values in embedding for '{}'", id));
            }
            if has_inf {
                issues.push(format!("Inf values in embedding for '{}'", id));
            }
        }

        // Parallel array length mismatch (raw arrays, ignoring deletions)
        if self.embeddings.len() != self.chunk_ids.len() {
            issues.push(format!(
                "Array length mismatch: {} embeddings vs {} chunk_ids",
                self.embeddings.len(),
                self.chunk_ids.len()
            ));
        }

        issues
    }

    /// Check overall health of the index.
    pub fn check_health(&self) -> IndexHealth {
        let issues = self.verify_index_integrity();
        if issues.is_empty() {
            return IndexHealth::Healthy;
        }

        // NaN, Inf, dimension mismatch, or array length mismatch => Corrupt
        let has_corrupt = issues.iter().any(|issue| {
            issue.contains("NaN")
                || issue.contains("Inf")
                || issue.contains("Dimension mismatch")
                || issue.contains("Array length mismatch")
                || issue.contains("Empty embedding")
        });

        if has_corrupt {
            IndexHealth::Corrupt
        } else {
            // Only duplicates or other minor issues
            IndexHealth::Degraded
        }
    }
}

/// Code chunker for splitting code into meaningful pieces
#[derive(Clone)]
pub struct CodeChunker {
    /// Maximum chunk size in measured tokens.
    pub max_chunk_size: usize,
    /// Minimum chunk size in characters (a filtering threshold, not a
    /// context-size projection).
    pub min_chunk_size: usize,
    /// Maximum measured-token overlap between adjacent fallback chunks.
    pub overlap: usize,
}

impl Default for CodeChunker {
    fn default() -> Self {
        Self {
            max_chunk_size: 500,
            min_chunk_size: 100,
            overlap: 50,
        }
    }
}

impl CodeChunker {
    /// Create new chunker
    pub fn new(max_chunk_tokens: usize) -> Self {
        Self {
            max_chunk_size: max_chunk_tokens,
            ..Default::default()
        }
    }

    /// Split one line that is itself larger than the measured token budget.
    /// Line-based chunking alone cannot bound minified/generated sources, and
    /// recursively feeding the same line back into `chunk_fixed_size` would
    /// never make it smaller.
    fn split_oversized_line(&self, line: &str) -> Vec<(usize, String)> {
        let max_tokens = self.max_chunk_size.max(1);
        let mut boundaries: Vec<usize> = line.char_indices().map(|(index, _)| index).collect();
        boundaries.push(line.len());

        let mut pieces = Vec::new();
        let mut start = 0usize;
        while start + 1 < boundaries.len() {
            let start_byte = boundaries[start];
            let mut low = start + 1;
            let mut high = boundaries.len() - 1;
            let mut best = start + 1;

            // Token counts are effectively monotonic for prefixes. Search for
            // the largest measured prefix that fits, then verify the result
            // below so a tokenizer edge case can never emit an oversized
            // piece when a smaller character boundary is available.
            while low <= high {
                let mid = low + (high - low) / 2;
                let candidate = &line[start_byte..boundaries[mid]];
                if crate::token_count::estimate_content_tokens(candidate) <= max_tokens {
                    best = mid;
                    low = mid + 1;
                } else {
                    high = mid.saturating_sub(1);
                }
            }
            while best > start + 1
                && crate::token_count::estimate_content_tokens(&line[start_byte..boundaries[best]])
                    > max_tokens
            {
                best -= 1;
            }

            pieces.push((start_byte, line[start_byte..boundaries[best]].to_string()));
            start = best;
        }
        pieces
    }

    /// Chunk Rust code by functions, structs, etc.
    pub fn chunk_rust(&self, content: &str, file_path: &Path) -> Vec<CodeChunk> {
        static PATTERNS: LazyLock<Vec<(regex::Regex, ChunkType)>> = LazyLock::new(|| {
            [
                (
                    r##"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+"##,
                    ChunkType::Function,
                ),
                (r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+", ChunkType::Struct),
                (r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?enum\s+", ChunkType::Enum),
                (
                    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:(?:unsafe|auto)\s+)*trait\s+",
                    ChunkType::Trait,
                ),
                (
                    r"^\s*(?:(?:default|unsafe)\s+)*impl(?:\s+|<)",
                    ChunkType::Impl,
                ),
                (r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+", ChunkType::Module),
                (r"^\s*#\[(?:tokio::)?test", ChunkType::Test),
                (
                    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?const\s+(?:r#)?\w+\s*:",
                    ChunkType::Constant,
                ),
                (r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?use\s+", ChunkType::Import),
            ]
            .into_iter()
            .filter_map(|(pat, ct)| regex::Regex::new(pat).ok().map(|re| (re, ct)))
            .collect()
        });

        let mut chunks = Vec::new();
        let lines: Vec<&str> = content.lines().collect();
        let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
            content,
            crate::tools::introspect::parser::Language::Rust,
        );
        let masked_lines: Vec<&str> = masked.lines().collect();

        // Pre-allocate shared Arc for the file path and language so all
        // chunks from this file share the same allocation (cheap clone).
        let shared_path: Arc<Path> = Arc::from(file_path);
        let shared_lang: Arc<str> = Arc::from("rust");

        let mut current_start = 0;
        let mut current_type = ChunkType::CodeBlock;
        let mut brace_depth: i32 = 0;
        let mut paren_depth: i32 = 0;
        let mut in_block = false;
        let mut seen_open_brace = false;

        for (line_num, _line) in lines.iter().enumerate() {
            let masked_line = masked_lines.get(line_num).copied().unwrap_or("");

            // Check for pattern starts on the comment/string-masked line
            for (pattern, chunk_type) in PATTERNS.iter() {
                if pattern.is_match(masked_line) && !in_block {
                    // Save previous chunk if exists
                    if line_num > current_start {
                        let chunk_content: String = lines[current_start..line_num].join("\n");
                        if chunk_content.len() >= self.min_chunk_size {
                            let metadata = ChunkMetadata::new(
                                shared_path.clone(),
                                current_start + 1,
                                line_num,
                                current_type,
                                shared_lang.clone(),
                                &chunk_content,
                            );
                            chunks.push(CodeChunk::new(chunk_content, metadata));
                        }
                    }
                    current_start = line_num;
                    current_type = *chunk_type;
                    in_block = true;
                    seen_open_brace = false;
                    brace_depth = 0;
                    paren_depth = 0;
                    break;
                }
            }

            // Track syntactic brace and paren/bracket depth on the masked line
            let opens = masked_line.bytes().filter(|&b| b == b'{').count() as i32;
            let closes = masked_line.bytes().filter(|&b| b == b'}').count() as i32;
            let paren_opens = masked_line
                .bytes()
                .filter(|&b| b == b'(' || b == b'[')
                .count() as i32;
            let paren_closes = masked_line
                .bytes()
                .filter(|&b| b == b')' || b == b']')
                .count() as i32;
            if in_block && opens > 0 {
                seen_open_brace = true;
            }
            brace_depth = (brace_depth + opens - closes).max(0);
            paren_depth = (paren_depth + paren_opens - paren_closes).max(0);

            let requires_brace = matches!(
                current_type,
                ChunkType::Function
                    | ChunkType::Struct
                    | ChunkType::Enum
                    | ChunkType::Trait
                    | ChunkType::Impl
                    | ChunkType::Module
                    | ChunkType::Test
            );
            let ends_with_semicolon = masked_line.trim_end().ends_with(';');
            let block_complete = if requires_brace {
                brace_depth == 0
                    && (seen_open_brace
                        || (paren_depth == 0
                            && !matches!(current_type, ChunkType::Test)
                            && ends_with_semicolon))
            } else {
                brace_depth == 0 && paren_depth == 0 && ends_with_semicolon
            };

            if in_block && brace_depth == 0 && block_complete {
                // End of block
                let chunk_content: String = lines[current_start..=line_num].join("\n");

                // Extract symbol name
                let symbol_name = self.extract_rust_symbol(&chunk_content, current_type);

                let mut metadata = ChunkMetadata::new(
                    shared_path.clone(),
                    current_start + 1,
                    line_num + 1,
                    current_type,
                    shared_lang.clone(),
                    &chunk_content,
                );

                if let Some(name) = symbol_name {
                    metadata = metadata.with_symbol(name);
                }

                chunks.push(CodeChunk::new(chunk_content, metadata));
                current_start = line_num + 1;
                current_type = ChunkType::CodeBlock;
                in_block = false;
                seen_open_brace = false;
                brace_depth = 0;
                paren_depth = 0;
            }
        }

        // Handle remaining content
        if current_start < lines.len() {
            let chunk_content: String = lines[current_start..].join("\n");
            if chunk_content.len() >= self.min_chunk_size {
                let metadata = ChunkMetadata::new(
                    shared_path.clone(),
                    current_start + 1,
                    lines.len(),
                    current_type,
                    shared_lang.clone(),
                    &chunk_content,
                );
                chunks.push(CodeChunk::new(chunk_content, metadata));
            }
        }

        chunks
    }

    /// Extract symbol name from Rust code
    fn extract_rust_symbol(&self, content: &str, chunk_type: ChunkType) -> Option<String> {
        static SYM_FN_RE: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"\bfn\s+(?:r#)?(\w+)").expect("invalid fn regex"));
        static SYM_STRUCT_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\bstruct\s+(?:r#)?(\w+)").expect("invalid struct regex")
        });
        static SYM_ENUM_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\benum\s+(?:r#)?(\w+)").expect("invalid enum regex")
        });
        static SYM_TRAIT_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\btrait\s+(?:r#)?(\w+)").expect("invalid trait regex")
        });
        static SYM_MOD_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\bmod\s+(?:r#)?(\w+)").expect("invalid mod regex")
        });

        let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
            content,
            crate::tools::introspect::parser::Language::Rust,
        );
        let first_line = masked.lines().next()?;

        match chunk_type {
            ChunkType::Function => crate::tools::introspect::parser::extract_rust_fn_decl_name(
                first_line,
            )
            .or_else(|| {
                SYM_FN_RE
                    .captures(first_line)
                    .and_then(|c| c.get(1))
                    .map(|m| m.as_str().to_string())
            }),
            ChunkType::Struct => SYM_STRUCT_RE
                .captures(first_line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string()),
            ChunkType::Enum => SYM_ENUM_RE
                .captures(first_line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string()),
            ChunkType::Trait => SYM_TRAIT_RE
                .captures(first_line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string()),
            ChunkType::Impl => {
                crate::tools::introspect::parser::parse_rust_impl_targets(&masked, 0)
                    .map(|(_, target)| target)
            }
            ChunkType::Module => SYM_MOD_RE
                .captures(first_line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string()),
            _ => None,
        }
    }

    /// Chunk by fixed size with overlap (fallback for unknown languages)
    pub fn chunk_fixed_size(
        &self,
        content: &str,
        file_path: &Path,
        language: &str,
    ) -> Vec<CodeChunk> {
        let mut chunks = Vec::new();
        let lines: Vec<&str> = content.lines().collect();

        // Pre-allocate shared Arc for the file path and language so all
        // chunks from this file share the same allocation (cheap clone).
        let shared_path: Arc<Path> = Arc::from(file_path);
        let shared_lang: Arc<str> = Arc::from(language);

        let max_tokens = self.max_chunk_size.max(1);
        let mut start = 0;
        while start < lines.len() {
            let mut end = start;

            // Accumulate lines using the shared tokenizer. A single line may
            // exceed the budget, but must still make forward progress.
            while end < lines.len() {
                let candidate = lines[start..=end].join("\n");
                let tokens = crate::token_count::estimate_content_tokens(&candidate);
                if end > start && tokens > max_tokens {
                    break;
                }
                end += 1;
                if tokens >= max_tokens {
                    break;
                }
            }

            // Ensure minimum size
            if end == start {
                end = start + 1;
            }

            let chunk_content: String = lines[start..end].join("\n");
            if end == start + 1
                && crate::token_count::estimate_content_tokens(&chunk_content) > max_tokens
            {
                for (byte_offset, piece) in self.split_oversized_line(&chunk_content) {
                    let mut metadata = ChunkMetadata::new(
                        shared_path.clone(),
                        start + 1,
                        end,
                        ChunkType::CodeBlock,
                        shared_lang.clone(),
                        &piece,
                    );
                    metadata.byte_offset = byte_offset;
                    chunks.push(CodeChunk::new(piece, metadata));
                }
                start = end;
                continue;
            }
            let metadata = ChunkMetadata::new(
                shared_path.clone(),
                start + 1,
                end,
                ChunkType::CodeBlock,
                shared_lang.clone(),
                &chunk_content,
            );
            chunks.push(CodeChunk::new(chunk_content, metadata));

            // Move start with a measured overlap, always advancing at least
            // one line so a large overlap cannot loop forever.
            if end >= lines.len() {
                break;
            }
            let mut overlap_start = end;
            while overlap_start > start + 1 {
                let candidate = lines[overlap_start - 1..end].join("\n");
                if crate::token_count::estimate_content_tokens(&candidate) > self.overlap {
                    break;
                }
                overlap_start -= 1;
            }
            start = overlap_start.max(start + 1);
        }

        chunks
    }

    /// Auto-detect language and chunk appropriately
    pub fn chunk(&self, content: &str, file_path: &Path) -> Vec<CodeChunk> {
        let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");

        let chunks = match ext {
            "rs" => self.chunk_rust(content, file_path),
            _ => self.chunk_fixed_size(content, file_path, ext),
        };

        let mut bounded = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            if crate::token_count::estimate_content_tokens(&chunk.content)
                <= self.max_chunk_size.max(1)
            {
                bounded.push(chunk);
                continue;
            }

            let base_line = chunk.metadata.start_line.saturating_sub(1);
            let chunk_type = chunk.metadata.chunk_type;
            let symbol_name = chunk.metadata.symbol_name.clone();
            let mut pieces = self.chunk_fixed_size(
                &chunk.content,
                chunk.metadata.file_path.as_ref(),
                chunk.metadata.language.as_ref(),
            );
            for (piece_index, piece) in pieces.iter_mut().enumerate() {
                piece.metadata.start_line += base_line;
                piece.metadata.end_line += base_line;
                piece.metadata.chunk_type = chunk_type;
                if piece_index == 0 {
                    piece.metadata.symbol_name.clone_from(&symbol_name);
                }
                piece.refresh_id();
            }
            bounded.extend(pieces);
        }
        bounded
    }
}

/// HTTP embedding provider that calls an OpenAI-compatible `/v1/embeddings` endpoint.
pub struct HttpEmbeddingProvider {
    endpoint: String,
    model: String,
    /// Zero means the endpoint's first successful response will establish the
    /// dimension.  Keeping this atomic makes concurrent first requests agree
    /// on one observed value instead of racing different index shapes.
    dimension: AtomicUsize,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl HttpEmbeddingProvider {
    /// Create a new HTTP embedding provider.
    ///
    /// `endpoint` should be the base URL (e.g. `http://192.168.137.1:1234/v1`).
    /// `model` is the embedding model name (e.g. `text-embedding-nomic-embed-text-v1.5`).
    /// `dimension` is the expected embedding vector size (e.g. 768 for nomic-embed).
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>, dimension: usize) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("static embedding HTTP client configuration must be valid");
        Self {
            endpoint: endpoint.into(),
            model: model.into(),
            dimension: AtomicUsize::new(dimension),
            api_key: None,
            client,
        }
    }

    /// Attach a bearer token for endpoints that require auth (e.g. OpenRouter).
    pub fn with_api_key(mut self, api_key: Option<String>) -> Self {
        self.api_key = api_key;
        self
    }

    fn request(&self, body: &serde_json::Value) -> Result<reqwest::RequestBuilder> {
        let url = format!("{}/embeddings", self.endpoint.trim_end_matches('/'));
        let req = self.client.post(&url).json(body);
        // Route through the shared authenticated-request choke point: it
        // refuses to send the key over plaintext HTTP to a remote host (or
        // via a userinfo URL) before attaching the bearer token.
        crate::config::api_key::authorize_request(req, &self.endpoint, self.api_key.as_deref())
    }

    fn accept_dimension(&self, observed: usize) -> Result<()> {
        if observed == 0 {
            anyhow::bail!("Embedding endpoint returned an empty vector");
        }
        match self
            .dimension
            .compare_exchange(0, observed, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Ok(()),
            Err(expected) if expected == observed => Ok(()),
            Err(expected) => anyhow::bail!(
                "Embedding dimension mismatch: expected {}, got {}",
                expected,
                observed
            ),
        }
    }

    async fn bounded_body(
        mut response: reqwest::Response,
    ) -> Result<(reqwest::StatusCode, String)> {
        const MAX_EMBEDDING_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
        if response
            .content_length()
            .is_some_and(|length| length > MAX_EMBEDDING_RESPONSE_BYTES as u64)
        {
            anyhow::bail!(
                "Embedding response exceeds {} byte limit",
                MAX_EMBEDDING_RESPONSE_BYTES
            );
        }

        let status = response.status();
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .context("Failed to read embedding response")?
        {
            if body.len().saturating_add(chunk.len()) > MAX_EMBEDDING_RESPONSE_BYTES {
                anyhow::bail!(
                    "Embedding response exceeds {} byte limit",
                    MAX_EMBEDDING_RESPONSE_BYTES
                );
            }
            body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(body).context("Embedding response was not valid UTF-8")?;
        Ok((status, text))
    }

    fn parse_embeddings(
        json: &serde_json::Value,
        expected_count: usize,
        expected_dimension: usize,
    ) -> Result<Vec<Vec<f32>>> {
        let data = json["data"]
            .as_array()
            .context("Missing data array in embedding response")?;
        if data.len() != expected_count {
            anyhow::bail!(
                "Embedding response count mismatch: expected {}, got {}",
                expected_count,
                data.len()
            );
        }

        let indexed = data.iter().any(|item| item.get("index").is_some());
        let mut ordered: Vec<Option<Vec<f32>>> = vec![None; expected_count];
        let mut observed_dimension = None;
        for (position, item) in data.iter().enumerate() {
            let response_index = if indexed {
                item.get("index")
                    .and_then(serde_json::Value::as_u64)
                    .context("Every batch embedding item must have an integer index")?
                    as usize
            } else {
                position
            };
            if response_index >= expected_count {
                anyhow::bail!(
                    "Embedding response index {} is out of range for {} inputs",
                    response_index,
                    expected_count
                );
            }
            if ordered[response_index].is_some() {
                anyhow::bail!("Duplicate embedding response index {}", response_index);
            }

            let values = item["embedding"]
                .as_array()
                .context("Missing embedding in response item")?;
            let embedding = values
                .iter()
                .enumerate()
                .map(|(component, value)| {
                    let value = value.as_f64().with_context(|| {
                        format!("Embedding component {} is not numeric", component)
                    })? as f32;
                    if !value.is_finite() {
                        anyhow::bail!("Embedding component {} is not finite", component);
                    }
                    Ok(value)
                })
                .collect::<Result<Vec<_>>>()?;
            if expected_dimension > 0 && embedding.len() != expected_dimension {
                anyhow::bail!(
                    "Embedding dimension mismatch: expected {}, got {}",
                    expected_dimension,
                    embedding.len()
                );
            }
            if let Some(observed) = observed_dimension {
                if embedding.len() != observed {
                    anyhow::bail!(
                        "Embedding batch contains mixed dimensions: {} and {}",
                        observed,
                        embedding.len()
                    );
                }
            } else {
                observed_dimension = Some(embedding.len());
            }
            ordered[response_index] = Some(embedding);
        }

        ordered
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                value.ok_or_else(|| anyhow!("Missing embedding response index {}", index))
            })
            .collect()
    }
}

#[async_trait::async_trait]
impl EmbeddingProvider for HttpEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let body = serde_json::json!({
            "model": self.model,
            "input": text,
        });
        let resp = self
            .request(&body)?
            .send()
            .await
            .context("HTTP embedding request failed")?;
        let (status, body_text) = Self::bounded_body(resp).await?;
        if !status.is_success() {
            anyhow::bail!("Embedding endpoint returned {}: {}", status, body_text);
        }
        let json: serde_json::Value =
            serde_json::from_str(&body_text).context("Failed to parse embedding response")?;
        let mut embeddings =
            Self::parse_embeddings(&json, 1, self.dimension.load(Ordering::Acquire))?;
        let embedding = embeddings
            .pop()
            .ok_or_else(|| anyhow!("Embedding response did not contain a vector"))?;
        self.accept_dimension(embedding.len())?;
        Ok(embedding)
    }

    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let body = serde_json::json!({
            "model": self.model,
            "input": texts,
        });
        let resp = self
            .request(&body)?
            .send()
            .await
            .context("HTTP batch embedding request failed")?;
        let (status, body_text) = Self::bounded_body(resp).await?;
        if !status.is_success() {
            anyhow::bail!("Embedding endpoint returned {}: {}", status, body_text);
        }
        let json: serde_json::Value =
            serde_json::from_str(&body_text).context("Failed to parse batch embedding response")?;
        let results =
            Self::parse_embeddings(&json, texts.len(), self.dimension.load(Ordering::Acquire))?;
        let observed = results
            .first()
            .map(Vec::len)
            .ok_or_else(|| anyhow!("Embedding response did not contain vectors"))?;
        self.accept_dimension(observed)?;
        Ok(results)
    }

    fn dimension(&self) -> usize {
        self.dimension.load(Ordering::Acquire)
    }
}

/// Enum dispatch for embedding providers.
///
/// Prefer using this enum over `Arc<dyn EmbeddingProvider>` trait objects.
/// It avoids dynamic dispatch overhead and is easier to reason about.
pub enum EmbeddingBackend {
    /// Mock provider for testing (deterministic hash-based embeddings)
    Mock(MockEmbeddingProvider),
    /// TF-IDF based embedding provider (no external dependencies)
    TfIdf(TfIdfEmbeddingProvider),
    /// HTTP provider calling an OpenAI-compatible `/v1/embeddings` endpoint
    Http(HttpEmbeddingProvider),
}

impl EmbeddingBackend {
    /// Generate embedding for text
    pub async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        match self {
            Self::Mock(p) => p.embed(text).await,
            Self::TfIdf(p) => p.embed(text).await,
            Self::Http(p) => p.embed(text).await,
        }
    }

    /// Generate embeddings for multiple texts
    pub async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        match self {
            Self::Mock(p) => p.embed_batch(texts).await,
            Self::TfIdf(p) => p.embed_batch(texts).await,
            Self::Http(p) => p.embed_batch(texts).await,
        }
    }

    /// Get embedding dimension
    pub fn dimension(&self) -> usize {
        match self {
            Self::Mock(p) => p.dimension(),
            Self::TfIdf(p) => p.dimension(),
            Self::Http(p) => p.dimension(),
        }
    }

    fn accept_dimension(&self, observed: usize) -> Result<()> {
        match self {
            Self::Http(provider) => provider.accept_dimension(observed),
            _ if self.dimension() == observed => Ok(()),
            _ => anyhow::bail!(
                "Embedding dimension mismatch: expected {}, got {}",
                self.dimension(),
                observed
            ),
        }
    }
}

const VECTOR_STORE_FORMAT_VERSION: u32 = 1;
const VECTOR_STORE_MANIFEST_FILE: &str = ".vector-store-manifest.json";
const VECTOR_STORE_COLLECTIONS_FILE: &str = "collections.json";
const VECTOR_STORE_INDICES_FILE: &str = "indices.bin";
const VECTOR_STORE_GENERATION_PREFIX: &str = ".vector-store-generation-";
const PERSISTED_INDICES_MAGIC: &[u8; 4] = b"SWVI";
const LEGACY_INDEX_MAGIC: &[u8; 4] = b"SWVL";

#[derive(Debug, Serialize, Deserialize)]
struct VectorStoreManifest {
    version: u32,
    generation: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedCollections {
    version: u32,
    collections: HashMap<String, VectorCollection>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PersistedVectorIndex {
    pub(crate) dimension: usize,
    pub(crate) embeddings: Vec<Vec<f32>>,
    pub(crate) chunk_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PersistedIndices {
    pub(crate) version: u32,
    pub(crate) indices: HashMap<String, PersistedVectorIndex>,
}

struct BinaryWriter {
    buf: Vec<u8>,
}

impl BinaryWriter {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn write_u32(&mut self, val: u32) {
        self.buf.extend_from_slice(&val.to_le_bytes());
    }

    fn write_u64(&mut self, val: u64) {
        self.buf.extend_from_slice(&val.to_le_bytes());
    }

    fn write_usize(&mut self, val: usize) -> Result<()> {
        let raw = u64::try_from(val).context("usize exceeds u64 capacity")?;
        self.write_u64(raw);
        Ok(())
    }

    fn write_str(&mut self, s: &str) -> Result<()> {
        self.write_usize(s.len())?;
        self.write_bytes(s.as_bytes());
        Ok(())
    }

    fn write_f32_slice(&mut self, slice: &[f32]) -> Result<()> {
        self.write_usize(slice.len())?;
        self.buf
            .reserve(slice.len().saturating_mul(std::mem::size_of::<f32>()));
        for &v in slice {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }
        Ok(())
    }

    fn write_embeddings(&mut self, embeddings: &[Vec<f32>]) -> Result<()> {
        self.write_usize(embeddings.len())?;
        for emb in embeddings {
            self.write_f32_slice(emb)?;
        }
        Ok(())
    }

    fn write_strings(&mut self, strings: &[String]) -> Result<()> {
        self.write_usize(strings.len())?;
        for s in strings {
            self.write_str(s)?;
        }
        Ok(())
    }

    fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

struct BinaryReader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> BinaryReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.cursor)
    }

    fn position(&self) -> usize {
        self.cursor
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or_else(|| anyhow!("Binary index cursor overflow"))?;
        if end > self.bytes.len() {
            anyhow::bail!(
                "Unexpected EOF in binary index at offset {} (needed {} bytes, have {})",
                self.cursor,
                len,
                self.remaining()
            );
        }
        let slice = &self.bytes[self.cursor..end];
        self.cursor = end;
        Ok(slice)
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let slice = self.read_exact(N)?;
        let mut arr = [0u8; N];
        arr.copy_from_slice(slice);
        Ok(arr)
    }

    fn expect_magic(&mut self, expected: &[u8; 4]) -> Result<()> {
        let actual = self.read_array::<4>()?;
        if actual != *expected {
            anyhow::bail!("Invalid binary index magic header");
        }
        Ok(())
    }

    fn read_u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.read_array::<4>()?))
    }

    fn read_u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.read_array::<8>()?))
    }

    fn read_usize(&mut self) -> Result<usize> {
        let raw = self.read_u64()?;
        usize::try_from(raw).context("Binary index length exceeds platform usize")
    }

    fn read_string(&mut self) -> Result<String> {
        let len = self.read_usize()?;
        let bytes = self.read_exact(len)?;
        let s = std::str::from_utf8(bytes).context("Invalid UTF-8 string in binary index")?;
        Ok(s.to_owned())
    }

    fn read_f32_vec(&mut self) -> Result<Vec<f32>> {
        let count = self.read_usize()?;
        let byte_len = count
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow!("Float vector byte length overflow in binary index"))?;
        let raw = self.read_exact(byte_len)?;
        let mut out = Vec::with_capacity(count);
        for chunk in raw.as_chunks::<4>().0 {
            out.push(f32::from_le_bytes(*chunk));
        }
        Ok(out)
    }

    fn read_embeddings(&mut self) -> Result<Vec<Vec<f32>>> {
        let count = self.read_usize()?;
        let min_bytes = count
            .checked_mul(std::mem::size_of::<u64>())
            .ok_or_else(|| anyhow!("Embedding vector count overflow in binary index"))?;
        if min_bytes > self.remaining() {
            anyhow::bail!(
                "Truncated embedding table in binary index (count {} exceeds remaining {} bytes)",
                count,
                self.remaining()
            );
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_f32_vec()?);
        }
        Ok(out)
    }

    fn read_strings(&mut self) -> Result<Vec<String>> {
        let count = self.read_usize()?;
        let min_bytes = count
            .checked_mul(std::mem::size_of::<u64>())
            .ok_or_else(|| anyhow!("String table count overflow in binary index"))?;
        if min_bytes > self.remaining() {
            anyhow::bail!(
                "Truncated string table in binary index (count {} exceeds remaining {} bytes)",
                count,
                self.remaining()
            );
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_string()?);
        }
        Ok(out)
    }
}

pub(crate) fn encode_persisted_indices_bytes(persisted: &PersistedIndices) -> Result<Vec<u8>> {
    let mut writer = BinaryWriter::with_capacity(64);
    writer.write_bytes(PERSISTED_INDICES_MAGIC);
    writer.write_u32(persisted.version);
    writer.write_usize(persisted.indices.len())?;

    let mut entries: Vec<(&str, &PersistedVectorIndex)> = persisted
        .indices
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    entries.sort_unstable_by_key(|(name, _)| *name);
    for (name, index) in entries {
        writer.write_str(name)?;
        writer.write_usize(index.dimension)?;
        writer.write_embeddings(&index.embeddings)?;
        writer.write_strings(&index.chunk_ids)?;
    }
    Ok(writer.into_inner())
}

fn read_persisted_indices_body(reader: &mut BinaryReader<'_>) -> Result<PersistedIndices> {
    reader.expect_magic(PERSISTED_INDICES_MAGIC)?;
    let version = reader.read_u32()?;
    let map_count = reader.read_usize()?;
    let min_entry_bytes = std::mem::size_of::<u64>() * 4;
    let min_bytes = map_count
        .checked_mul(min_entry_bytes)
        .ok_or_else(|| anyhow!("Index map count overflow in binary index"))?;
    if min_bytes > reader.remaining() {
        anyhow::bail!(
            "Truncated index map in binary index (count {} exceeds remaining {} bytes)",
            map_count,
            reader.remaining()
        );
    }

    let mut indices = HashMap::with_capacity(map_count);
    for _ in 0..map_count {
        let name = reader.read_string()?;
        let dimension = reader.read_usize()?;
        let embeddings = reader.read_embeddings()?;
        let chunk_ids = reader.read_strings()?;
        if indices
            .insert(
                name.clone(),
                PersistedVectorIndex {
                    dimension,
                    embeddings,
                    chunk_ids,
                },
            )
            .is_some()
        {
            anyhow::bail!("Duplicate collection '{}' in binary index", name);
        }
    }

    Ok(PersistedIndices { version, indices })
}

pub(crate) fn decode_persisted_indices_bytes(bytes: &[u8]) -> Result<PersistedIndices> {
    let mut reader = BinaryReader::new(bytes);
    let persisted = read_persisted_indices_body(&mut reader)
        .context("Failed to parse vector-store index generation")?;
    if reader.position() != bytes.len() {
        anyhow::bail!("Vector-store index generation contains trailing data");
    }
    Ok(persisted)
}

#[cfg(test)]
pub(crate) fn encode_legacy_index_bytes(
    embeddings: &[Vec<f32>],
    chunk_ids: &[String],
) -> Result<Vec<u8>> {
    let mut writer = BinaryWriter::with_capacity(64);
    writer.write_bytes(LEGACY_INDEX_MAGIC);
    writer.write_embeddings(embeddings)?;
    writer.write_strings(chunk_ids)?;
    Ok(writer.into_inner())
}

fn read_legacy_index_body(reader: &mut BinaryReader<'_>) -> Result<(Vec<Vec<f32>>, Vec<String>)> {
    reader.expect_magic(LEGACY_INDEX_MAGIC)?;
    let embeddings = reader.read_embeddings()?;
    let chunk_ids = reader.read_strings()?;
    Ok((embeddings, chunk_ids))
}

fn decode_legacy_index_named(
    bytes: &[u8],
    context_label: &str,
    trailing_msg: &str,
) -> Result<(Vec<Vec<f32>>, Vec<String>)> {
    let mut reader = BinaryReader::new(bytes);
    let payload = read_legacy_index_body(&mut reader).with_context(|| context_label.to_owned())?;
    if reader.position() != bytes.len() {
        anyhow::bail!("{trailing_msg}");
    }
    Ok(payload)
}

#[cfg(test)]
pub(crate) fn decode_legacy_index_bytes(bytes: &[u8]) -> Result<(Vec<Vec<f32>>, Vec<String>)> {
    decode_legacy_index_named(
        bytes,
        "Failed to parse legacy vector index",
        "Legacy vector index contains trailing data",
    )
}

/// Main vector store
pub struct VectorStore {
    /// Collections by name
    collections: HashMap<String, VectorCollection>,
    /// Vector indices by collection name
    indices: HashMap<String, VectorIndex>,
    /// Embedding provider
    provider: Arc<EmbeddingBackend>,
    /// Storage path for persistence
    storage_path: Option<PathBuf>,
    /// Code chunker
    chunker: CodeChunker,
}

impl VectorStore {
    /// Create new vector store
    pub fn new(provider: Arc<EmbeddingBackend>) -> Self {
        Self {
            collections: HashMap::new(),
            indices: HashMap::new(),
            provider,
            storage_path: None,
            chunker: CodeChunker::default(),
        }
    }

    /// Set storage path for persistence
    pub fn with_storage(mut self, path: impl Into<PathBuf>) -> Self {
        self.storage_path = Some(path.into());
        self
    }

    /// Configure the chunker used for subsequent file indexing.
    pub fn with_chunker(mut self, chunker: CodeChunker) -> Self {
        self.chunker = chunker;
        self
    }

    /// Create or get collection
    pub fn collection(&mut self, name: &str, scope: CollectionScope) -> &mut VectorCollection {
        if !self.collections.contains_key(name) {
            let collection = VectorCollection::new(name, scope);
            let index = VectorIndex::new(self.provider.dimension());
            self.collections.insert(name.to_string(), collection);
            self.indices.insert(name.to_string(), index);
        }
        self.collections
            .get_mut(name)
            .unwrap_or_else(|| unreachable!("collection was just inserted"))
    }

    /// Get collection by name
    pub fn get_collection(&self, name: &str) -> Option<&VectorCollection> {
        self.collections.get(name)
    }

    /// List all collections
    pub fn list_collections(&self) -> Vec<&str> {
        self.collections.keys().map(|s| s.as_str()).collect()
    }

    /// Delete a collection from the live store.
    ///
    /// Persistence is snapshot-based: callers that configured storage must
    /// call [`Self::save`] to durably publish the deletion. Keeping deletion
    /// and persistence explicit also lets a full-index rebuild replace the
    /// in-memory collection without briefly publishing an empty snapshot.
    pub fn delete_collection(&mut self, name: &str) -> Option<VectorCollection> {
        self.indices.remove(name);
        self.collections.remove(name)
    }

    /// Create an empty, non-persistent store with the same embedding provider
    /// and chunking policy for staging a rebuild.
    ///
    /// Keeping staging outside the live maps means cancellation simply drops
    /// the partial store; it cannot leak a temporary collection into a later
    /// persistence snapshot.
    pub(crate) fn staging_store(&self) -> Self {
        Self {
            collections: HashMap::new(),
            indices: HashMap::new(),
            provider: Arc::clone(&self.provider),
            storage_path: None,
            chunker: self.chunker.clone(),
        }
    }

    /// Atomically publish a fully built collection from a staging store.
    ///
    /// Both halves of the staged collection are checked before either live map
    /// is changed. Callers can therefore keep the last-good live collection
    /// searchable until every file and embedding has succeeded.
    pub(crate) fn publish_staged_collection(
        &mut self,
        mut staged: Self,
        collection_name: &str,
    ) -> Result<()> {
        if !staged.collections.contains_key(collection_name) {
            anyhow::bail!("Staging collection not found: {collection_name}");
        }
        if !staged.indices.contains_key(collection_name) {
            anyhow::bail!("Index for staging collection not found: {collection_name}");
        }

        // No fallible work remains after these removals. The caller holds
        // `&mut self`, so no observer can see the two map insertions separately.
        let collection = staged
            .collections
            .remove(collection_name)
            .expect("staging collection existence checked above");
        let index = staged
            .indices
            .remove(collection_name)
            .expect("staging index existence checked above");
        self.collections
            .insert(collection_name.to_string(), collection);
        self.indices.insert(collection_name.to_string(), index);
        Ok(())
    }

    fn validate_embedding_values(
        embeddings: &[Vec<f32>],
        expected_count: usize,
    ) -> Result<Option<usize>> {
        if embeddings.len() != expected_count {
            anyhow::bail!(
                "Embedding response count mismatch: expected {}, got {}",
                expected_count,
                embeddings.len()
            );
        }
        let Some(first) = embeddings.first() else {
            return Ok(None);
        };
        let dimension = first.len();
        if dimension == 0 {
            anyhow::bail!("Embedding batch contains an empty vector");
        }
        for (index, embedding) in embeddings.iter().enumerate() {
            if embedding.len() != dimension {
                anyhow::bail!(
                    "Embedding batch item {} has dimension {}, expected {}",
                    index,
                    embedding.len(),
                    dimension
                );
            }
            if embedding.iter().any(|value| !value.is_finite()) {
                anyhow::bail!("Embedding batch item {} contains a non-finite value", index);
            }
        }
        Ok(Some(dimension))
    }

    fn validate_embedding_batch(
        &self,
        embeddings: &[Vec<f32>],
        expected_count: usize,
    ) -> Result<usize> {
        let observed = Self::validate_embedding_values(embeddings, expected_count)?;
        if let Some(dimension) = observed {
            // Dynamic providers learn their width only after every vector in
            // the response has passed cardinality, shape, and finite-value
            // validation. A malformed response must not pin future requests.
            self.provider.accept_dimension(dimension)?;
            Ok(dimension)
        } else {
            Ok(self.provider.dimension())
        }
    }

    /// Remove a file from both the persisted collection and its vector index,
    /// returning the exact count of live vector-index rows newly soft-deleted.
    pub fn remove_file(&mut self, collection_name: &str, file_path: &Path) -> Result<usize> {
        let unique_ids: Vec<String> = {
            let collection = self
                .collections
                .get(collection_name)
                .with_context(|| format!("collection '{}' not found", collection_name))?;
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for id in collection.chunk_ids_for_file(file_path) {
                if seen.insert(id.clone()) {
                    ids.push(id);
                }
            }
            for chunk in collection.chunks() {
                if chunk.metadata.file_path.as_ref() == file_path && seen.insert(chunk.id.clone()) {
                    ids.push(chunk.id.clone());
                }
            }
            ids
        };

        let (actual_live_rows_deleted, missing_live_ids, remaining_live_in_index) = {
            let index = self
                .indices
                .get_mut(collection_name)
                .with_context(|| format!("index for collection '{}' not found", collection_name))?;
            let mut deleted_total = 0usize;
            let mut missing = 0usize;
            for chunk_id in &unique_ids {
                let deleted = index.remove(chunk_id);
                if deleted == 0 {
                    missing = missing.saturating_add(1);
                }
                deleted_total = deleted_total.saturating_add(deleted);
            }
            let remaining = unique_ids
                .iter()
                .any(|chunk_id| index.contains_live_id(chunk_id));
            (deleted_total, missing, remaining)
        };

        let remaining_in_collection = {
            let collection = self
                .collections
                .get_mut(collection_name)
                .expect("collection existence checked above");
            collection.remove_file(file_path);
            if collection
                .chunks()
                .iter()
                .any(|c| c.metadata.file_path.as_ref() == file_path)
            {
                collection
                    .chunks
                    .retain(|c| c.metadata.file_path.as_ref() != file_path);
                collection.rebuild_id_index();
            }
            !collection.chunk_ids_for_file(file_path).is_empty()
                || unique_ids
                    .iter()
                    .any(|chunk_id| collection.get_chunk(chunk_id).is_some())
        };

        if remaining_live_in_index || remaining_in_collection {
            anyhow::bail!(
                "Vector store removal for '{}' in '{}' left live index or collection entries behind",
                file_path.display(),
                collection_name
            );
        }
        if missing_live_ids > 0 {
            anyhow::bail!(
                "Collection '{}' and vector index disagreed while removing '{}': {} chunk ID(s) had no live vector row",
                collection_name,
                file_path.display(),
                missing_live_ids
            );
        }
        Ok(actual_live_rows_deleted)
    }

    /// Index a file into a collection
    pub async fn index_file(&mut self, collection_name: &str, file_path: &Path) -> Result<usize> {
        let content = String::from_utf8(Self::read_discovered_source_file(
            file_path,
            "indexed source file",
        )?)
        .with_context(|| format!("Indexed source file is not UTF-8: {}", file_path.display()))?;
        self.index_loaded_content(collection_name, file_path, &content)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn index_raw_content_for_test(
        &mut self,
        collection_name: &str,
        file_path: &Path,
        content: &str,
    ) -> Result<usize> {
        self.index_loaded_content(collection_name, file_path, content)
            .await
    }

    async fn index_loaded_content(
        &mut self,
        collection_name: &str,
        file_path: &Path,
        content: &str,
    ) -> Result<usize> {
        let chunks = self.chunker.chunk(content, file_path);
        let chunk_count = chunks.len();

        // Generate embeddings
        let texts: Vec<String> = chunks.iter().map(|c| c.content.clone()).collect();
        let embeddings = self.provider.embed_batch(&texts).await?;
        let embedding_dimension = self.validate_embedding_batch(&embeddings, chunk_count)?;

        // Get or create collection
        if !self.collections.contains_key(collection_name) {
            self.collection(collection_name, CollectionScope::Project);
        }

        let old_ids: Vec<String> = {
            let collection = self.collections.get(collection_name).with_context(|| {
                format!("collection '{}' not found after creation", collection_name)
            })?;
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for id in collection.chunk_ids_for_file(file_path) {
                if seen.insert(id.clone()) {
                    ids.push(id);
                }
            }
            for chunk in collection.chunks() {
                if chunk.metadata.file_path.as_ref() == file_path && seen.insert(chunk.id.clone()) {
                    ids.push(chunk.id.clone());
                }
            }
            ids
        };
        let collection_len = self
            .collections
            .get(collection_name)
            .map(VectorCollection::len)
            .unwrap_or_default();
        let projected_len = collection_len
            .saturating_sub(old_ids.len())
            .saturating_add(chunk_count);
        if projected_len > MAX_CHUNKS {
            anyhow::bail!(
                "Collection {} would exceed its {} chunk limit",
                collection_name,
                MAX_CHUNKS
            );
        }

        let index = self
            .indices
            .get_mut(collection_name)
            .with_context(|| format!("index for collection '{}' not found", collection_name))?;
        if index.is_empty() && index.dimension == 0 && embedding_dimension > 0 {
            *index = VectorIndex::new(embedding_dimension);
        }
        if embedding_dimension > 0 && index.dimension != embedding_dimension {
            anyhow::bail!(
                "Index dimension mismatch: expected {}, got {}",
                index.dimension,
                embedding_dimension
            );
        }

        // Verify collection/index agreement on prior chunk IDs before mutating.
        for chunk_id in &old_ids {
            if !index.contains_live_id(chunk_id) {
                anyhow::bail!(
                    "Collection '{}' and vector index disagreed before reindexing '{}': chunk '{}' had no live vector row",
                    collection_name,
                    file_path.display(),
                    chunk_id
                );
            }
        }

        // All fallible generation and validation is complete. Replace the old
        // file in both stores only now, preserving the last good version if an
        // embedding request failed or returned a malformed batch.
        for chunk_id in &old_ids {
            let deleted = index.remove(chunk_id);
            if deleted == 0 || index.contains_live_id(chunk_id) {
                anyhow::bail!(
                    "Failed to purge live vector-index entries for chunk '{}' in '{}'",
                    chunk_id,
                    collection_name
                );
            }
        }
        let collection = self.collections.get_mut(collection_name).with_context(|| {
            format!("collection '{}' not found after creation", collection_name)
        })?;
        collection.remove_file(file_path);
        if collection
            .chunks()
            .iter()
            .any(|c| c.metadata.file_path.as_ref() == file_path)
        {
            collection
                .chunks
                .retain(|c| c.metadata.file_path.as_ref() != file_path);
            collection.rebuild_id_index();
        }

        // Add chunks with embeddings, purging any pre-existing duplicate live
        // index rows for incoming IDs so collection and live index stay 1:1.
        let mut inserted_ids = Vec::with_capacity(chunk_count);
        for (chunk, embedding) in chunks.into_iter().zip(embeddings) {
            let chunk_id = chunk.id.clone();
            let chunk = chunk.with_embedding(embedding.clone());
            index.remove(&chunk_id);
            collection.add_chunk(chunk)?;
            index.add(chunk_id.clone(), embedding)?;
            if !inserted_ids.contains(&chunk_id) {
                inserted_ids.push(chunk_id);
            }
        }

        for chunk_id in &inserted_ids {
            if collection.get_chunk(chunk_id).is_none() || index.live_count_for_id(chunk_id) != 1 {
                anyhow::bail!(
                    "Collection '{}' and vector index disagreed after indexing '{}': chunk '{}'",
                    collection_name,
                    file_path.display(),
                    chunk_id
                );
            }
        }
        for old_id in &old_ids {
            if !inserted_ids.contains(old_id)
                && (collection.get_chunk(old_id).is_some() || index.contains_live_id(old_id))
            {
                anyhow::bail!(
                    "Stale chunk '{}' survived reindexing '{}' in '{}'",
                    old_id,
                    file_path.display(),
                    collection_name
                );
            }
        }

        Ok(inserted_ids.len())
    }

    /// Rebuild the index for a collection from its stored chunks.
    ///
    /// This discards the current index and reconstructs it by re-embedding
    /// every chunk in the collection. Useful when `check_health()` reports
    /// `IndexHealth::Corrupt`.
    pub async fn rebuild_index(&mut self, collection_name: &str) -> Result<()> {
        let collection = self
            .collections
            .get(collection_name)
            .ok_or_else(|| anyhow!("Collection not found: {}", collection_name))?;

        let texts: Vec<String> = collection
            .chunks()
            .iter()
            .map(|c| c.content.clone())
            .collect();
        let ids: Vec<String> = collection.chunks().iter().map(|c| c.id.clone()).collect();

        let embeddings = self.provider.embed_batch(&texts).await?;
        let dimension = self.validate_embedding_batch(&embeddings, ids.len())?;

        let mut new_index = VectorIndex::new(dimension);
        for (id, embedding) in ids.into_iter().zip(embeddings) {
            new_index.add(id, embedding)?;
        }

        self.indices.insert(collection_name.to_string(), new_index);
        warn!(
            "Rebuilt vector index for collection '{}' ({} vectors)",
            collection_name,
            texts.len()
        );
        Ok(())
    }

    /// Build `SearchResult` entries from raw `(chunk_id, score)` pairs.
    fn build_search_results(
        collection: &VectorCollection,
        raw_results: Vec<(String, f32)>,
        k: usize,
        filter: Option<&SearchFilter>,
    ) -> Vec<SearchResult> {
        let mut search_results = Vec::new();
        for (chunk_id, score) in raw_results {
            if let Some(chunk) = collection.get_chunk(&chunk_id) {
                if let Some(filter) = filter {
                    if !filter.matches(chunk) {
                        continue;
                    }
                    if let Some(min_score) = filter.min_score {
                        if score < min_score {
                            continue;
                        }
                    }
                }

                let weighted_score = score * chunk.metadata.chunk_type.weight();
                search_results.push(SearchResult {
                    chunk: chunk.clone(),
                    score: weighted_score,
                    distance: 1.0 - score,
                });
            }
        }

        search_results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        search_results.truncate(k);
        search_results
    }

    /// Filter-aware search with progressive candidate expansion.
    ///
    /// When a [`SearchFilter`] rejects most of the top candidates, a fixed
    /// `k*2` pool can starve the result set.  This helper starts with a
    /// pool of `k*2` candidates and doubles it until either enough results
    /// pass the filter **or** the entire index has been examined.
    ///
    /// Returns `(results, all_nan)` where `all_nan` is `true` when every
    /// raw similarity score from the initial search was `NaN` (a corruption
    /// indicator that callers can use to trigger an index rebuild).
    fn search_filtered(
        index: &VectorIndex,
        query_embedding: &[f32],
        k: usize,
        filter: Option<&SearchFilter>,
        collection: &VectorCollection,
    ) -> (Vec<SearchResult>, bool) {
        let total = index.len();
        if total == 0 || k == 0 {
            return (Vec::new(), false);
        }

        let mut pool = (k * 2).max(k);

        loop {
            let raw = index.search(query_embedding, pool.min(total));

            // Detect corruption on the initial (smallest) search: if every
            // score is NaN the index is corrupt and expansion won't help.
            let all_nan = !raw.is_empty() && raw.iter().all(|(_, score)| score.is_nan());
            if all_nan {
                return (Vec::new(), true);
            }

            let results = Self::build_search_results(collection, raw, k, filter);

            // Enough results, or we've already searched the entire index.
            if results.len() >= k || pool >= total {
                return (results, false);
            }

            // Expand the candidate pool and retry.
            pool = pool.saturating_mul(2);
        }
    }

    /// Search across collection.
    ///
    /// If all raw similarity scores are NaN a warning is logged. Callers
    /// that hold a mutable reference can use [`Self::search_or_rebuild`] instead
    /// to automatically rebuild the index and retry.
    pub async fn search(
        &self,
        collection_name: &str,
        query: &str,
        k: usize,
        filter: Option<&SearchFilter>,
    ) -> Result<Vec<SearchResult>> {
        let collection = self
            .collections
            .get(collection_name)
            .ok_or_else(|| anyhow!("Collection not found: {}", collection_name))?;

        let index = self
            .indices
            .get(collection_name)
            .ok_or_else(|| anyhow!("Index not found: {}", collection_name))?;

        let query_embedding = self.provider.embed(query).await?;

        let (results, all_nan) =
            Self::search_filtered(index, &query_embedding, k, filter, collection);

        // Detect corruption: all raw similarity scores are NaN
        if all_nan {
            warn!(
                "All search scores are NaN for collection '{}' — index may be corrupt; \
                 consider calling search_or_rebuild()",
                collection_name
            );
        }

        Ok(results)
    }

    /// Search with automatic index rebuild on corruption.
    ///
    /// If the initial search produces only NaN scores the index is rebuilt
    /// from the source chunks and the search is retried once.
    pub async fn search_or_rebuild(
        &mut self,
        collection_name: &str,
        query: &str,
        k: usize,
        filter: Option<&SearchFilter>,
    ) -> Result<Vec<SearchResult>> {
        let query_embedding = self.provider.embed(query).await?;

        let (results, all_nan) = {
            let index = self
                .indices
                .get(collection_name)
                .ok_or_else(|| anyhow!("Index not found: {}", collection_name))?;
            let collection = self
                .collections
                .get(collection_name)
                .ok_or_else(|| anyhow!("Collection not found: {}", collection_name))?;
            Self::search_filtered(index, &query_embedding, k, filter, collection)
        };

        let results = if all_nan {
            warn!(
                "All search scores are NaN for collection '{}' — rebuilding index",
                collection_name
            );
            self.rebuild_index(collection_name).await?;
            let index = self
                .indices
                .get(collection_name)
                .ok_or_else(|| anyhow!("Index not found after rebuild: {}", collection_name))?;
            let collection = self
                .collections
                .get(collection_name)
                .ok_or_else(|| anyhow!("Collection not found: {}", collection_name))?;
            let (results, _) =
                Self::search_filtered(index, &query_embedding, k, filter, collection);
            results
        } else {
            results
        };

        Ok(results)
    }

    fn validate_generation_id(generation: &str) -> Result<()> {
        if generation.len() != 32 || !generation.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            anyhow::bail!("Invalid vector-store generation identifier");
        }
        Ok(())
    }

    fn generation_path(storage_path: &Path, generation: &str) -> Result<PathBuf> {
        Self::validate_generation_id(generation)?;
        Ok(storage_path.join(format!("{}{}", VECTOR_STORE_GENERATION_PREFIX, generation)))
    }

    fn ensure_safe_storage_dir(storage_path: &Path, create: bool) -> Result<bool> {
        if storage_path.as_os_str().is_empty() {
            anyhow::bail!("Vector-store storage path must not be empty");
        }
        if storage_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            anyhow::bail!(
                "Refusing vector-store storage path with parent-directory traversal: {:?}",
                storage_path
            );
        }
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(storage_path)
            .with_context(|| {
                format!(
                    "Refusing vector-store storage path traversing symlink or non-directory: {:?}",
                    storage_path
                )
            })?;

        match std::fs::symlink_metadata(storage_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    anyhow::bail!(
                        "Refusing vector-store storage path that is a symlink or non-directory: {:?}",
                        storage_path
                    );
                }
                Ok(true)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                let full_storage = if storage_path.is_absolute() {
                    storage_path.to_path_buf()
                } else {
                    std::env::current_dir()?.join(storage_path)
                };
                let mut anchor = full_storage.as_path();
                while std::fs::symlink_metadata(anchor).is_err() {
                    anchor = anchor.parent().ok_or_else(|| {
                        anyhow!(
                            "Vector-store storage path has no existing ancestor: {:?}",
                            storage_path
                        )
                    })?;
                }
                let anchor_meta = std::fs::symlink_metadata(anchor)?;
                if anchor_meta.file_type().is_symlink() || !anchor_meta.is_dir() {
                    anyhow::bail!(
                        "Vector-store ancestor is a symlink or non-directory: {:?}",
                        anchor
                    );
                }
                let canon_anchor = std::fs::canonicalize(anchor)?;
                let rel_tail = full_storage.strip_prefix(anchor)?;
                let mut cur = anchor.to_path_buf();
                for comp in rel_tail.components() {
                    let std::path::Component::Normal(seg) = comp else {
                        anyhow::bail!("Invalid component in vector-store storage path");
                    };
                    cur.push(seg);
                    match std::fs::symlink_metadata(&cur) {
                        Ok(m) => {
                            if m.file_type().is_symlink() || !m.is_dir() {
                                anyhow::bail!(
                                    "Refusing symlink or non-directory component in vector-store path: {:?}",
                                    cur
                                );
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            match std::fs::create_dir(&cur) {
                                Ok(()) => {}
                                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                                Err(err) => {
                                    return Err(err).with_context(|| {
                                        format!("Failed to create vector-store directory {:?}", cur)
                                    });
                                }
                            }
                        }
                        Err(e) => return Err(e.into()),
                    }
                    let created_meta = std::fs::symlink_metadata(&cur)?;
                    if created_meta.file_type().is_symlink() || !created_meta.is_dir() {
                        anyhow::bail!(
                            "Vector-store directory component became a symlink or non-directory: {:?}",
                            cur
                        );
                    }
                    let canon_cur = std::fs::canonicalize(&cur)?;
                    if !canon_cur.starts_with(&canon_anchor) {
                        anyhow::bail!(
                            "Vector-store directory {:?} escaped canonical ancestor {:?}",
                            canon_cur,
                            canon_anchor
                        );
                    }
                }
                crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(storage_path)?;
                Ok(true)
            }
            Err(err) => Err(err).with_context(|| {
                format!(
                    "Failed to inspect vector-store storage path {:?}",
                    storage_path
                )
            }),
        }
    }

    fn write_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)
                    .with_context(|| {
                        format!(
                            "Refusing vector-store write inside symlinked parent {:?}",
                            parent
                        )
                    })?;
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let mut file = options
            .open(path)
            .with_context(|| format!("Failed to create vector-store file {:?}", path))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }

    fn sync_directory(path: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            std::fs::File::open(path)?.sync_all()?;
        }
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    }

    fn validate_collection_index(
        name: &str,
        collection: &VectorCollection,
        index: &PersistedVectorIndex,
    ) -> Result<()> {
        if collection.name != name {
            anyhow::bail!(
                "Collection key '{}' does not match persisted name '{}'",
                name,
                collection.name
            );
        }

        let collection_ids: HashSet<&str> = collection
            .chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect();
        if collection_ids.len() != collection.chunks.len() {
            anyhow::bail!("Collection '{}' contains duplicate chunk IDs", name);
        }
        for chunk in &collection.chunks {
            let mut hasher = Sha256::new();
            hasher.update(chunk.content.as_bytes());
            let observed_hash = hex::encode(hasher.finalize());
            if chunk.metadata.content_hash != observed_hash {
                anyhow::bail!(
                    "Collection '{}' contains a chunk whose content hash does not match its content",
                    name
                );
            }
            if chunk.id != CodeChunk::stable_id(&chunk.metadata) {
                anyhow::bail!(
                    "Collection '{}' contains a chunk whose ID does not match its metadata",
                    name
                );
            }
            if chunk.metadata.start_line == 0 || chunk.metadata.end_line < chunk.metadata.start_line
            {
                anyhow::bail!("Collection '{}' contains an invalid chunk line range", name);
            }
        }
        let index_ids: HashSet<&str> = index.chunk_ids.iter().map(String::as_str).collect();
        if index_ids.len() != index.chunk_ids.len() {
            anyhow::bail!("Vector index '{}' contains duplicate chunk IDs", name);
        }
        if collection_ids != index_ids {
            anyhow::bail!(
                "Collection '{}' chunk IDs do not exactly match its vector index",
                name
            );
        }

        let observed = Self::validate_embedding_values(&index.embeddings, index.chunk_ids.len())?;
        match observed {
            Some(observed) if index.dimension != observed => anyhow::bail!(
                "Vector index '{}' declares dimension {}, but contains dimension {}",
                name,
                index.dimension,
                observed
            ),
            _ => {}
        }
        Ok(())
    }

    fn stage_snapshot(
        &self,
        mut collections: HashMap<String, VectorCollection>,
        persisted_indices: HashMap<String, PersistedVectorIndex>,
    ) -> Result<(
        HashMap<String, VectorCollection>,
        HashMap<String, VectorIndex>,
    )> {
        let collection_names: HashSet<&str> = collections.keys().map(String::as_str).collect();
        let index_names: HashSet<&str> = persisted_indices.keys().map(String::as_str).collect();
        if collection_names != index_names {
            anyhow::bail!("Persisted collection and vector-index name sets do not match");
        }

        let mut learned_dimension = None;
        for (name, collection) in &collections {
            let persisted_index = persisted_indices
                .get(name)
                .ok_or_else(|| anyhow!("Missing vector index for collection '{}'", name))?;
            Self::validate_collection_index(name, collection, persisted_index)?;
            if persisted_index.dimension > 0 {
                if let Some(previous) = learned_dimension {
                    if previous != persisted_index.dimension {
                        anyhow::bail!(
                            "Persisted vector indexes use mixed dimensions: {} and {}",
                            previous,
                            persisted_index.dimension
                        );
                    }
                } else {
                    learned_dimension = Some(persisted_index.dimension);
                }
            }
        }

        if let Some(dimension) = learned_dimension {
            let configured = self.provider.dimension();
            if configured != 0 && configured != dimension {
                anyhow::bail!(
                    "Embedding dimension mismatch: expected {}, got {}",
                    configured,
                    dimension
                );
            }
        }

        // Build every vector index before changing either the provider or the
        // live maps. A corrupt later collection therefore cannot leave a
        // partially loaded store.
        let mut indices = HashMap::with_capacity(persisted_indices.len());
        for (name, persisted) in persisted_indices {
            let mut index = VectorIndex::new(persisted.dimension);
            for (chunk_id, embedding) in persisted.chunk_ids.into_iter().zip(persisted.embeddings) {
                index.add(chunk_id, embedding)?;
            }
            indices.insert(name, index);
        }
        for collection in collections.values_mut() {
            collection.rebuild_id_index();
        }

        // This is the only fallible state mutation, and it happens after the
        // full snapshot has parsed, validated, and built successfully.
        if let Some(dimension) = learned_dimension {
            self.provider.accept_dimension(dimension)?;
        }
        Ok((collections, indices))
    }

    fn load_generation(
        &self,
        storage_path: &Path,
        manifest: VectorStoreManifest,
    ) -> Result<(
        HashMap<String, VectorCollection>,
        HashMap<String, VectorIndex>,
    )> {
        if manifest.version != VECTOR_STORE_FORMAT_VERSION {
            anyhow::bail!(
                "Unsupported vector-store manifest version {}",
                manifest.version
            );
        }
        let generation_path = Self::generation_path(storage_path, &manifest.generation)?;
        let generation_metadata = std::fs::symlink_metadata(&generation_path)
            .context("Failed to inspect vector-store generation")?;
        if !generation_metadata.file_type().is_dir() {
            anyhow::bail!("Vector-store generation is not a real directory");
        }
        let collection_bytes = Self::read_regular_file(
            &generation_path.join(VECTOR_STORE_COLLECTIONS_FILE),
            "vector-store collection generation",
        )?;
        let persisted_collections: PersistedCollections = serde_json::from_slice(&collection_bytes)
            .context("Failed to parse vector-store collection generation")?;
        if persisted_collections.version != VECTOR_STORE_FORMAT_VERSION {
            anyhow::bail!(
                "Unsupported vector-store collection version {}",
                persisted_collections.version
            );
        }

        let index_bytes = Self::read_regular_file(
            &generation_path.join(VECTOR_STORE_INDICES_FILE),
            "vector-store index generation",
        )?;
        let persisted_indices = decode_persisted_indices_bytes(&index_bytes)?;
        if persisted_indices.version != VECTOR_STORE_FORMAT_VERSION {
            anyhow::bail!(
                "Unsupported vector-store index version {}",
                persisted_indices.version
            );
        }
        self.stage_snapshot(persisted_collections.collections, persisted_indices.indices)
    }

    fn read_regular_file(path: &Path, label: &str) -> Result<Vec<u8>> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        #[cfg(not(any(unix, windows)))]
        {
            let metadata = std::fs::symlink_metadata(path)
                .with_context(|| format!("Failed to inspect {label}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                anyhow::bail!("Refusing {label} that is a symlink or non-regular file");
            }
        }

        // Validate the opened handle rather than checking the path and then
        // opening it. On Unix O_NOFOLLOW also closes the final-component swap
        // window in which a repository file could become an external symlink
        // between enumeration and ingestion.
        let file = options
            .open(path)
            .with_context(|| format!("Failed to open {label}"))?;
        if !file
            .metadata()
            .with_context(|| format!("Failed to inspect opened {label}"))?
            .is_file()
        {
            anyhow::bail!("Refusing {label} that is a symlink or non-regular file");
        }
        const MAX_PERSISTENCE_READ_BYTES: u64 = 64 * 1024 * 1024;
        let mut bytes = Vec::new();
        file.take(MAX_PERSISTENCE_READ_BYTES + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Failed to read {label}"))?;
        if bytes.len() as u64 > MAX_PERSISTENCE_READ_BYTES {
            anyhow::bail!(
                "Refusing {label} larger than {} bytes",
                MAX_PERSISTENCE_READ_BYTES
            );
        }
        Ok(bytes)
    }

    /// Read model-visible source through the shared broad-discovery gate.
    ///
    /// Persistence files use `read_regular_file`; repository source has the
    /// additional single-link requirement that prevents a public-looking
    /// hard link from importing private or out-of-root bytes. The descriptor
    /// returned by the gate is the descriptor read here, so a pathname swap
    /// cannot race the link-count decision.
    fn read_discovered_source_file(path: &Path, label: &str) -> Result<Vec<u8>> {
        let file = crate::safety::source_context::open_broad_discovery_regular(path)
            .with_context(|| format!("Failed to open {label}"))?;
        const MAX_SOURCE_READ_BYTES: u64 = 16 * 1024 * 1024;
        let mut bytes = Vec::new();
        file.take(MAX_SOURCE_READ_BYTES + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Failed to read {label}"))?;
        if bytes.len() as u64 > MAX_SOURCE_READ_BYTES {
            anyhow::bail!(
                "Refusing {label} larger than {} bytes",
                MAX_SOURCE_READ_BYTES
            );
        }
        Ok(bytes)
    }

    /// Return whether the persisted chunks for `file_path` are exactly the
    /// chunks produced from the file's current bytes and the current chunker.
    /// Persisted RAG content is model-visible, so path eligibility alone is
    /// insufficient: a stale cache must not replay text that has since been
    /// removed from an otherwise allowed source file.
    pub(crate) fn file_chunks_match_current(
        &self,
        collection_name: &str,
        file_path: &Path,
    ) -> Result<bool> {
        let collection = self
            .collections
            .get(collection_name)
            .with_context(|| format!("Collection not found: {collection_name}"))?;
        let persisted_ids = collection.chunk_ids_for_file(file_path);
        let content = String::from_utf8(Self::read_discovered_source_file(
            file_path,
            "current indexed source file",
        )?)
        .with_context(|| format!("Indexed source file is not UTF-8: {}", file_path.display()))?;
        let current_chunks = self.chunker.chunk(&content, file_path);
        if persisted_ids.len() != current_chunks.len() {
            return Ok(false);
        }
        let current_ids: HashSet<&str> = current_chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect();
        Ok(persisted_ids
            .iter()
            .all(|chunk_id| current_ids.contains(chunk_id.as_str())))
    }

    fn load_legacy(
        &self,
        storage_path: &Path,
    ) -> Result<
        Option<(
            HashMap<String, VectorCollection>,
            HashMap<String, VectorIndex>,
        )>,
    > {
        let mut collections = HashMap::new();
        let mut indices = HashMap::new();
        for entry in std::fs::read_dir(storage_path)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json")
                || path.file_name().and_then(|name| name.to_str())
                    == Some(VECTOR_STORE_MANIFEST_FILE)
            {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| anyhow!("Invalid legacy collection file name"))?
                .to_string();
            let json =
                String::from_utf8(Self::read_regular_file(&path, "legacy vector collection")?)
                    .context("Legacy vector collection is not valid UTF-8")?;
            let collection: VectorCollection = serde_json::from_str(&json)
                .with_context(|| format!("Failed to parse legacy collection '{}'", name))?;

            let index_path = storage_path.join(format!("{}.idx", name));
            let data = Self::read_regular_file(&index_path, "legacy vector index")
                .with_context(|| format!("Missing legacy vector index for '{}'", name))?;
            let (embeddings, chunk_ids) = decode_legacy_index_named(
                &data,
                &format!("Failed to parse legacy vector index '{}'", name),
                &format!("Legacy vector index '{}' contains trailing data", name),
            )?;
            let dimension = Self::validate_embedding_values(&embeddings, chunk_ids.len())?
                .unwrap_or(self.provider.dimension());
            collections.insert(name.clone(), collection);
            indices.insert(
                name,
                PersistedVectorIndex {
                    dimension,
                    embeddings,
                    chunk_ids,
                },
            );
        }

        if collections.is_empty() {
            return Ok(None);
        }
        self.stage_snapshot(collections, indices).map(Some)
    }

    fn write_generation(
        &self,
        temporary_generation: &Path,
        final_generation: &Path,
        persisted_indices: HashMap<String, PersistedVectorIndex>,
    ) -> Result<()> {
        let collections = PersistedCollections {
            version: VECTOR_STORE_FORMAT_VERSION,
            collections: self.collections.clone(),
        };
        let collection_bytes = serde_json::to_vec_pretty(&collections)?;
        Self::write_new_file(
            &temporary_generation.join(VECTOR_STORE_COLLECTIONS_FILE),
            &collection_bytes,
        )?;

        let indices = PersistedIndices {
            version: VECTOR_STORE_FORMAT_VERSION,
            indices: persisted_indices,
        };
        let index_bytes = encode_persisted_indices_bytes(&indices)?;
        Self::write_new_file(
            &temporary_generation.join(VECTOR_STORE_INDICES_FILE),
            &index_bytes,
        )?;
        Self::sync_directory(temporary_generation)?;
        let tmp_meta = std::fs::symlink_metadata(temporary_generation)
            .context("Failed to inspect temporary vector-store generation")?;
        if tmp_meta.file_type().is_symlink() || !tmp_meta.is_dir() {
            anyhow::bail!("Temporary vector-store generation is a symlink or non-directory");
        }
        if let Ok(dst_meta) = std::fs::symlink_metadata(final_generation) {
            if dst_meta.file_type().is_symlink() {
                anyhow::bail!("Refusing to publish vector-store generation over symlink");
            }
        }
        std::fs::rename(temporary_generation, final_generation)
            .context("Failed to publish vector-store generation")?;
        let storage_path = final_generation
            .parent()
            .ok_or_else(|| anyhow!("Vector-store generation has no parent directory"))?;
        Self::sync_directory(storage_path)?;
        Ok(())
    }

    /// Remove only the generation that was authoritative before the current
    /// save. Sweeping every unreferenced directory could delete a concurrent
    /// writer's fully written generation before it publishes its manifest.
    fn prune_previous_generation(storage_path: &Path, previous: &str, current: &str) {
        if previous == current {
            return;
        }
        let previous_path = match Self::generation_path(storage_path, previous) {
            Ok(path) => path,
            Err(error) => {
                warn!("Skipping invalid previous vector-store generation: {error}");
                return;
            }
        };
        let metadata = match std::fs::symlink_metadata(&previous_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                warn!(
                    "Failed to inspect previous vector-store generation {:?}: {}",
                    previous_path, error
                );
                return;
            }
        };

        // Never follow or unlink a symlink (or any unexpected non-directory)
        // merely because its name resembles one of our generations.
        if !metadata.file_type().is_dir() {
            warn!(
                "Skipping non-directory previous vector-store generation {:?}",
                previous_path
            );
            return;
        }
        if let Err(error) = std::fs::remove_dir_all(&previous_path) {
            warn!(
                "Failed to prune previous vector-store generation {:?}: {}",
                previous_path, error
            );
            return;
        }
        if let Err(error) = Self::sync_directory(storage_path) {
            warn!(
                "Failed to sync vector-store directory after pruning {:?}: {}",
                previous_path, error
            );
        }
    }

    /// Save the complete store as one immutable generation.
    ///
    /// The generation's JSON and index files are fully written and synced
    /// before one small manifest is atomically replaced. A crash can leave an
    /// unreferenced generation, but it cannot publish only one half of the
    /// collection/index pair.
    pub fn save(&self) -> Result<()> {
        let storage_path = self
            .storage_path
            .as_ref()
            .ok_or_else(|| anyhow!("Storage path not set"))?;
        Self::ensure_safe_storage_dir(storage_path, true)?;

        let manifest_path = storage_path.join(VECTOR_STORE_MANIFEST_FILE);
        let _lock = crate::session::checkpoint::FileLock::acquire(&manifest_path)?;
        let previous_generation = match std::fs::symlink_metadata(&manifest_path) {
            Ok(metadata) if metadata.file_type().is_file() => {
                let bytes = Self::read_regular_file(&manifest_path, "vector-store manifest")?;
                let manifest: VectorStoreManifest = serde_json::from_slice(&bytes)
                    .context("Failed to parse existing vector-store manifest")?;
                (manifest.version == VECTOR_STORE_FORMAT_VERSION).then_some(manifest.generation)
            }
            Ok(_) => anyhow::bail!("Vector-store manifest is not a regular file"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Failed to inspect vector-store manifest"),
        };

        let mut persisted_indices = HashMap::with_capacity(self.indices.len());
        for (name, index) in &self.indices {
            let (embeddings, chunk_ids) = index.live_data_owned();
            persisted_indices.insert(
                name.clone(),
                PersistedVectorIndex {
                    dimension: index.dimension,
                    embeddings,
                    chunk_ids,
                },
            );
        }
        for (name, collection) in &self.collections {
            let index = persisted_indices
                .get(name)
                .ok_or_else(|| anyhow!("Missing vector index for collection '{}'", name))?;
            Self::validate_collection_index(name, collection, index)?;
        }
        let collection_names: HashSet<&str> = self.collections.keys().map(String::as_str).collect();
        let index_names: HashSet<&str> = persisted_indices.keys().map(String::as_str).collect();
        if collection_names != index_names {
            anyhow::bail!("Live collection and vector-index name sets do not match");
        }

        let generation = uuid::Uuid::new_v4().simple().to_string();
        let final_generation = Self::generation_path(storage_path, &generation)?;
        let temporary_generation = storage_path.join(format!(
            ".vector-store-generation-{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir(&temporary_generation)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &temporary_generation,
                std::fs::Permissions::from_mode(0o700),
            )?;
        }

        let write_generation =
            self.write_generation(&temporary_generation, &final_generation, persisted_indices);
        if let Err(error) = write_generation {
            let _ = std::fs::remove_dir_all(&temporary_generation);
            return Err(error);
        }

        let manifest = VectorStoreManifest {
            version: VECTOR_STORE_FORMAT_VERSION,
            generation,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        let temporary_manifest = storage_path.join(format!(
            ".vector-store-manifest-{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        Self::write_new_file(&temporary_manifest, &manifest_bytes)?;
        crate::session::checkpoint::replace_atomically(&temporary_manifest, &manifest_path)
            .context("Failed to publish vector-store manifest")?;
        Self::sync_directory(storage_path)?;
        if let Some(previous) = previous_generation {
            Self::prune_previous_generation(storage_path, &previous, &manifest.generation);
        }
        Ok(())
    }

    /// Load a fully validated store snapshot from disk.
    pub fn load(&mut self) -> Result<()> {
        let storage_path = self
            .storage_path
            .as_ref()
            .ok_or_else(|| anyhow!("Storage path not set"))?
            .clone();
        if !Self::ensure_safe_storage_dir(&storage_path, false)? {
            return Ok(());
        }

        let manifest_path = storage_path.join(VECTOR_STORE_MANIFEST_FILE);
        let _lock = crate::session::checkpoint::FileLock::acquire(&manifest_path)?;
        let staged = if manifest_path.exists() {
            let manifest_bytes = Self::read_regular_file(&manifest_path, "vector-store manifest")?;
            let manifest: VectorStoreManifest = serde_json::from_slice(&manifest_bytes)
                .context("Failed to parse vector-store manifest")?;
            Some(self.load_generation(&storage_path, manifest)?)
        } else {
            self.load_legacy(&storage_path)?
        };

        if let Some((collections, indices)) = staged {
            self.collections = collections;
            self.indices = indices;
        }
        Ok(())
    }

    /// Get store statistics
    pub fn stats(&self) -> VectorStoreStats {
        let mut total_chunks = 0;
        let mut total_files = 0;
        let mut collections = Vec::new();

        for (name, collection) in &self.collections {
            total_chunks += collection.len();
            total_files += collection.files().len();
            collections.push(CollectionStats {
                name: name.clone(),
                chunk_count: collection.len(),
                file_count: collection.files().len(),
                scope: collection.scope,
            });
        }

        VectorStoreStats {
            total_chunks,
            total_files,
            collection_count: self.collections.len(),
            collections,
            embedding_dimension: self.provider.dimension(),
        }
    }
}

/// Statistics for vector store
#[derive(Debug, Clone)]
pub struct VectorStoreStats {
    pub total_chunks: usize,
    pub total_files: usize,
    pub collection_count: usize,
    pub collections: Vec<CollectionStats>,
    pub embedding_dimension: usize,
}

/// Statistics for a collection
#[derive(Debug, Clone)]
pub struct CollectionStats {
    pub name: String,
    pub chunk_count: usize,
    pub file_count: usize,
    pub scope: CollectionScope,
}

// ---------------------------------------------------------------------------
// BoundedVectorStore — capacity-limited wrapper with FIFO eviction
// ---------------------------------------------------------------------------

/// Default maximum number of items across all collections in a bounded store.
pub const DEFAULT_MAX_ITEMS: usize = 10_000;

/// A capacity-limited wrapper around [`VectorStore`] that evicts the oldest
/// items (FIFO order) when the total number of chunks exceeds `max_items`.
///
/// This prevents unbounded memory growth in long-running processes that
/// continuously index new files without explicitly pruning old data.
pub struct BoundedVectorStore {
    /// The underlying store that does the real work.
    inner: VectorStore,
    /// Maximum total chunks allowed across all collections.
    max_items: usize,
    /// Tracks insertion order for FIFO eviction.
    /// Each entry is `(collection_name, chunk_id)`.
    insertion_order: std::sync::Mutex<std::collections::VecDeque<(String, String)>>,
}

impl BoundedVectorStore {
    /// Create a new bounded store wrapping the given `VectorStore`.
    pub fn new(inner: VectorStore, max_items: usize) -> Self {
        Self {
            inner,
            max_items,
            insertion_order: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }

    /// Create with the default capacity ([`DEFAULT_MAX_ITEMS`]).
    pub fn with_default_capacity(inner: VectorStore) -> Self {
        Self::new(inner, DEFAULT_MAX_ITEMS)
    }

    /// Current total chunk count across all collections.
    pub fn len(&self) -> usize {
        self.inner.stats().total_chunks
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Maximum capacity.
    pub fn max_items(&self) -> usize {
        self.max_items
    }

    /// Clear all collections and the insertion-order tracker.
    pub fn clear(&mut self) {
        let names: Vec<String> = self
            .inner
            .list_collections()
            .iter()
            .map(|s| s.to_string())
            .collect();
        for name in names {
            self.inner.delete_collection(&name);
        }
        if let Ok(mut order) = self.insertion_order.lock() {
            order.clear();
        }
    }

    /// Evict the oldest items until total count is below `max_items`.
    fn evict_if_needed(&mut self) {
        let mut current = self.len();
        if current <= self.max_items {
            return;
        }

        let mut order = self
            .insertion_order
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while current > self.max_items {
            if let Some((collection_name, chunk_id)) = order.pop_front() {
                // Remove from the collection
                if let Some(collection) = self.inner.collections.get_mut(&collection_name) {
                    if collection.remove_chunk(&chunk_id).is_some() {
                        // Also remove from the vector index
                        if let Some(index) = self.inner.indices.get_mut(&collection_name) {
                            index.remove(&chunk_id);
                        }
                        current -= 1;
                    }
                }
            } else {
                // No more tracked items; nothing to evict
                break;
            }
        }
    }

    /// Index a file, evicting oldest items if the store exceeds capacity.
    pub async fn index_file(&mut self, collection_name: &str, file_path: &Path) -> Result<usize> {
        let prior_ids: HashSet<String> = self
            .inner
            .get_collection(collection_name)
            .map(|c| c.chunk_ids_for_file(file_path).into_iter().collect())
            .unwrap_or_default();
        let count = self.inner.index_file(collection_name, file_path).await?;

        let mut new_ids_ordered: Vec<String> = Vec::with_capacity(count);
        if let Some(collection) = self.inner.get_collection(collection_name) {
            let chunks = collection.chunks();
            let start = chunks.len().saturating_sub(count);
            for chunk in &chunks[start..] {
                new_ids_ordered.push(chunk.id.clone());
            }
        }
        let new_id_set: HashSet<&str> = new_ids_ordered.iter().map(String::as_str).collect();
        {
            let mut order = self
                .insertion_order
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            order.retain(|(c, id)| {
                !(c == collection_name
                    && (prior_ids.contains(id.as_str()) || new_id_set.contains(id.as_str())))
            });
            for id in &new_ids_ordered {
                order.push_back((collection_name.to_string(), id.clone()));
            }
        }

        self.evict_if_needed();
        let surviving = self
            .inner
            .get_collection(collection_name)
            .map(|collection| {
                let live_ids: HashSet<&str> =
                    collection.chunks().iter().map(|c| c.id.as_str()).collect();
                new_ids_ordered
                    .iter()
                    .filter(|id| live_ids.contains(id.as_str()))
                    .count()
            })
            .unwrap_or(0);
        Ok(surviving)
    }

    /// Get a reference to the inner `VectorStore`.
    pub fn inner(&self) -> &VectorStore {
        &self.inner
    }

    /// Delegate: create or get a collection.
    pub fn collection(&mut self, name: &str, scope: CollectionScope) -> &mut VectorCollection {
        self.inner.collection(name, scope)
    }

    /// Delegate: search across a collection.
    pub async fn search(
        &self,
        collection_name: &str,
        query: &str,
        k: usize,
        filter: Option<&SearchFilter>,
    ) -> Result<Vec<SearchResult>> {
        self.inner.search(collection_name, query, k, filter).await
    }

    /// Delegate: get store statistics.
    pub fn stats(&self) -> VectorStoreStats {
        self.inner.stats()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/analysis/vector_store/vector_store_test.rs"]
mod tests;

#[cfg(test)]
mod bounded_reindex_tests {
    use super::*;

    #[tokio::test]
    async fn bounded_index_file_deduplicates_reindexed_order_and_returns_post_eviction_count() {
        let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
        let mut bounded = BoundedVectorStore::new(VectorStore::new(provider), 2);
        bounded.collection("proj", CollectionScope::Project);

        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("f1.rs");
        let f2 = dir.path().join("f2.rs");
        let f3 = dir.path().join("f3.rs");
        std::fs::write(&f1, "pub fn one() { let a = 1; }\n").unwrap();
        std::fs::write(&f2, "pub fn two() { let b = 2; }\n").unwrap();
        std::fs::write(&f3, "pub fn three() { let c = 3; }\n").unwrap();

        assert_eq!(bounded.index_file("proj", &f1).await.unwrap(), 1);
        assert_eq!(bounded.index_file("proj", &f2).await.unwrap(), 1);
        // Reindex f1 so f1 moves to the back of `insertion_order` without leaving a stale front entry.
        assert_eq!(bounded.index_file("proj", &f1).await.unwrap(), 1);
        assert_eq!(bounded.insertion_order.lock().unwrap().len(), 2);

        // Indexing f3 at capacity=2 must evict f2 (oldest) and keep f1 + f3!
        assert_eq!(bounded.index_file("proj", &f3).await.unwrap(), 1);
        assert_eq!(bounded.len(), 2);
        let coll = bounded.inner().get_collection("proj").unwrap();
        assert_eq!(coll.chunk_ids_for_file(&f1).len(), 1);
        assert_eq!(coll.chunk_ids_for_file(&f2).len(), 0);
        assert_eq!(coll.chunk_ids_for_file(&f3).len(), 1);

        // Zero-capacity bounded store returns 0 surviving chunks post-eviction, not pre-eviction count.
        let provider0 = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
        let mut zero_cap = BoundedVectorStore::new(VectorStore::new(provider0), 0);
        assert_eq!(zero_cap.index_file("proj", &f1).await.unwrap(), 0);
        assert_eq!(zero_cap.len(), 0);
    }

    #[tokio::test]
    async fn remove_file_and_reindex_purge_all_duplicate_live_index_rows_and_verify_agreement() {
        // 1. `VectorIndex::remove` deletes ALL duplicate live rows and returns exact deleted count.
        let mut idx = VectorIndex::new(2);
        idx.add("dup".to_string(), vec![1.0, 0.0]).unwrap();
        idx.add("keep".to_string(), vec![0.0, 1.0]).unwrap();
        idx.add("dup".to_string(), vec![0.6, 0.8]).unwrap();
        idx.add("dup".to_string(), vec![0.8, 0.6]).unwrap();
        assert_eq!(idx.live_count_for_id("dup"), 3);
        assert_eq!(idx.remove("dup"), 3);
        assert!(!idx.contains_live_id("dup"));
        assert_eq!(idx.remove("dup"), 0);
        assert_eq!(idx.len(), 1);

        // 2. `VectorStore::remove_file` removes all duplicate live rows and returns exact count.
        let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
        let mut store = VectorStore::new(provider.clone());
        store.collection("proj", CollectionScope::Project);

        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("dup_target.rs");
        std::fs::write(&f1, "pub fn dup_target() { let x = 1; }\n").unwrap();

        assert_eq!(store.index_file("proj", &f1).await.unwrap(), 1);
        let cid = store
            .get_collection("proj")
            .unwrap()
            .chunk_ids_for_file(&f1)[0]
            .clone();
        let dim = store.indices.get("proj").unwrap().dimension();
        store
            .indices
            .get_mut("proj")
            .unwrap()
            .add(cid.clone(), vec![0.5; dim])
            .unwrap();
        store
            .indices
            .get_mut("proj")
            .unwrap()
            .add(cid.clone(), vec![0.25; dim])
            .unwrap();
        assert_eq!(store.indices.get("proj").unwrap().len(), 3);

        let removed_live = store.remove_file("proj", &f1).unwrap();
        assert_eq!(removed_live, 3);
        assert_eq!(store.indices.get("proj").unwrap().len(), 0);
        assert!(!store.indices.get("proj").unwrap().contains_live_id(&cid));
        assert_eq!(store.get_collection("proj").unwrap().len(), 0);

        // 3. `index_loaded_content` / `index_file` purges all duplicate live rows on reindex.
        assert_eq!(store.index_file("proj", &f1).await.unwrap(), 1);
        let old_cid = store
            .get_collection("proj")
            .unwrap()
            .chunk_ids_for_file(&f1)[0]
            .clone();
        store
            .indices
            .get_mut("proj")
            .unwrap()
            .add(old_cid.clone(), vec![0.4; dim])
            .unwrap();
        assert_eq!(store.indices.get("proj").unwrap().len(), 2);

        std::fs::write(&f1, "pub fn dup_target_v2() { let y = 2; }\n").unwrap();
        assert_eq!(store.index_file("proj", &f1).await.unwrap(), 1);
        assert_eq!(store.indices.get("proj").unwrap().len(), 1);
        assert!(!store
            .indices
            .get("proj")
            .unwrap()
            .contains_live_id(&old_cid));
        assert_eq!(store.get_collection("proj").unwrap().len(), 1);

        // 4. Collection/index disagreement (chunk present in collection, missing from live index)
        // returns `Err` in both `index_file` and `remove_file` instead of falsely returning `Ok(1)`.
        let cur_cid = store
            .get_collection("proj")
            .unwrap()
            .chunk_ids_for_file(&f1)[0]
            .clone();
        assert_eq!(store.indices.get_mut("proj").unwrap().remove(&cur_cid), 1);
        std::fs::write(&f1, "pub fn dup_target_v3() { let z = 3; }\n").unwrap();
        assert!(store.index_file("proj", &f1).await.is_err());
        assert!(store.remove_file("proj", &f1).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn vector_store_save_and_load_reject_ancestor_symlinks_without_writing_outside_target() {
        use std::os::unix::fs::symlink;

        let sandbox = tempfile::tempdir().unwrap();
        let store_root = sandbox.path().join("workspace");
        let outside = sandbox.path().join("outside");
        std::fs::create_dir_all(&store_root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let src_file = store_root.join("sample.rs");
        std::fs::write(&src_file, "pub fn vector_sample() -> usize { 7 }\n").unwrap();

        let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

        // 1. Ancestor directory symlink (`workspace/linked_cache -> outside`) with non-existent child dir
        symlink(&outside, store_root.join("linked_cache")).unwrap();
        let escaped_storage = store_root.join("linked_cache/nested/vec_store");

        let mut store = VectorStore::new(Arc::clone(&provider)).with_storage(&escaped_storage);
        store.index_file("proj", &src_file).await.unwrap();
        assert!(
            store.save().is_err(),
            "VectorStore::save must fail closed when storage_path traverses an ancestor symlink"
        );
        assert!(
            std::fs::read_dir(&outside).unwrap().next().is_none(),
            "outside target directory must remain completely untouched"
        );

        // `load()` must ALSO reject the ancestor symlink without creating a `.lock` file in `outside`.
        std::fs::create_dir_all(outside.join("existing_vec")).unwrap();
        let mut load_store = VectorStore::new(Arc::clone(&provider))
            .with_storage(store_root.join("linked_cache/existing_vec"));
        assert!(
            load_store.load().is_err(),
            "VectorStore::load must fail closed on ancestor symlink without creating lock files outside"
        );
        assert!(
            std::fs::read_dir(outside.join("existing_vec"))
                .unwrap()
                .next()
                .is_none(),
            "outside existing_vec must not receive a .lock file"
        );

        // 2. Direct leaf symlink (`workspace/direct_store_link -> outside/existing_vec`) is also rejected.
        symlink(
            outside.join("existing_vec"),
            store_root.join("direct_store_link"),
        )
        .unwrap();
        let mut direct_sym_store = VectorStore::new(Arc::clone(&provider))
            .with_storage(store_root.join("direct_store_link"));
        direct_sym_store
            .index_file("proj", &src_file)
            .await
            .unwrap();
        assert!(direct_sym_store.save().is_err());
        assert!(
            std::fs::read_dir(outside.join("existing_vec"))
                .unwrap()
                .next()
                .is_none(),
            "outside target of direct symlink must remain completely untouched"
        );

        // 3. Positive control: real storage directory inside `store_root` saves and reloads cleanly.
        let real_storage = store_root.join("real_cache/vec_store");
        let mut ok_store = VectorStore::new(Arc::clone(&provider)).with_storage(&real_storage);
        ok_store.index_file("proj", &src_file).await.unwrap();
        ok_store
            .save()
            .expect("real non-symlink storage path must save cleanly");
        let mut reloaded = VectorStore::new(provider).with_storage(&real_storage);
        reloaded
            .load()
            .expect("real non-symlink storage path must reload cleanly");
        assert_eq!(reloaded.stats().total_chunks, 1);
    }
}
