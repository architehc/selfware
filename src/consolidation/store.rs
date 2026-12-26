//! Long-term store — persists consolidated records into JSON and indexes them
//! for hybrid semantic + causal-graph retrieval.

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, info};

use super::temporal::TemporalRecord;
use crate::analysis::vector_store::{EmbeddingProvider, TfIdfEmbeddingProvider, VectorIndex};
use crate::memory::{
    normalize_agent_role, normalize_model_id, MemoryPartitionMetadata, TrustScope,
};

const STORE_MANIFEST_FILENAME: &str = ".store_manifest.v1";

/// Maximum number of consolidated records retained in [`LongTermStore`] (`SM-7`).
/// When exceeded on `store` / `append` / `compact_records`, the oldest records
/// (by `(sequence_order, created_at, id)`) are pruned atomically under the
/// exclusive directory flock and generation manifest commit.
pub const MAX_CONSOLIDATED_RECORDS: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct StoreManifest {
    schema_version: u32,
    generation: u64,
    #[serde(default)]
    incomplete: bool,
}

/// Typed error returned when an independent [`LongTermStore`] instance attempts
/// to compact against a stale generation after another instance advanced the
/// on-disk store generation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "consolidation store generation conflict in {}: expected generation {expected_generation}, found on-disk generation {on_disk_generation}",
    storage_dir.display()
)]
pub struct GenerationConflictError {
    pub storage_dir: std::path::PathBuf,
    pub expected_generation: u64,
    pub on_disk_generation: u64,
}

#[derive(Debug, Clone, Copy)]
struct CommitState {
    local_seq: u64,
    opened_disk_generation: Option<u64>,
    synced_disk_generation: Option<u64>,
}

fn read_on_disk_manifest_unlocked(storage_dir: &std::path::Path) -> Result<StoreManifest> {
    let manifest_path = storage_dir.join(STORE_MANIFEST_FILENAME);
    match std::fs::symlink_metadata(&manifest_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(StoreManifest {
            schema_version: 1,
            generation: 0,
            incomplete: false,
        }),
        Err(e) => Err(anyhow!(
            "Failed to inspect consolidation generation manifest {}: {e}",
            manifest_path.display()
        )),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(anyhow!(
                    "Refusing symlink or non-regular consolidation generation manifest {}",
                    manifest_path.display()
                ));
            }
            let raw = crate::tools::file::read_to_string_capped(&manifest_path, 64 * 1024)
                .map_err(|e| {
                    anyhow!(
                        "Failed to read consolidation generation manifest {}: {e}",
                        manifest_path.display()
                    )
                })?;
            let parsed: StoreManifest = serde_json::from_str(&raw).map_err(|e| {
                anyhow!(
                    "Corrupt consolidation generation manifest {}: {e}",
                    manifest_path.display()
                )
            })?;
            if parsed.schema_version != 1 {
                return Err(anyhow!(
                    "Unsupported consolidation generation manifest {} schema_version {}",
                    manifest_path.display(),
                    parsed.schema_version
                ));
            }
            Ok(parsed)
        }
    }
}

fn write_on_disk_manifest_unlocked(
    storage_dir: &std::path::Path,
    generation: u64,
    incomplete: bool,
) -> Result<()> {
    let manifest_path = storage_dir.join(STORE_MANIFEST_FILENAME);
    match std::fs::symlink_metadata(&manifest_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(anyhow!(
                "Failed to inspect consolidation generation manifest {}: {e}",
                manifest_path.display()
            ));
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            return Err(anyhow!(
                "Refusing to overwrite symlink or non-regular consolidation generation manifest {}",
                manifest_path.display()
            ));
        }
        Ok(_) => {}
    }
    let payload = serde_json::to_vec_pretty(&StoreManifest {
        schema_version: 1,
        generation,
        incomplete,
    })
    .map_err(|e| anyhow!("Failed to serialize consolidation generation manifest: {e}"))?;
    crate::session::checkpoint::write_bytes_atomically(&manifest_path, &payload, 0o600).map_err(
        |e| {
            anyhow!(
                "Failed to persist consolidation generation manifest {}: {e}",
                manifest_path.display()
            )
        },
    )?;
    Ok(())
}

/// Build a single text blob from a [`TemporalRecord`]'s compacted content
/// for embedding purposes.  Concatenates the summary with key facts,
/// entities, actions, outcomes, and insights so the embedding captures
/// the full semantic content of the record.
fn record_text(record: &TemporalRecord) -> String {
    let mut text = record.content.summary.clone();
    for fact in &record.content.key_facts {
        text.push(' ');
        text.push_str(fact);
    }
    for entity in &record.content.entities {
        text.push(' ');
        text.push_str(entity);
    }
    for action in &record.content.actions {
        text.push(' ');
        text.push_str(action);
    }
    for outcome in &record.content.outcomes {
        text.push(' ');
        text.push_str(outcome);
    }
    for insight in &record.content.insights {
        text.push(' ');
        text.push_str(insight);
    }
    text
}

/// Persists consolidated temporal records into long-term storage.
///
/// Records are persisted as JSON files (durable storage) and also indexed
/// in an in-memory vector index keyed by `record.id` for fast hybrid
/// retrieval combining:
///
/// 1. **Semantic vector search** — cosine similarity over embeddings of the
///    record's textual content (summary + key facts + entities + actions +
///    outcomes + insights), generated by an offline [`EmbeddingProvider`]
///    (default: [`TfIdfEmbeddingProvider`]).
/// 2. **Causal-graph traversal** — one-hop expansion via each record's
///    `causal_parents` and `causal_children` fields, so that retrieving a
///    semantically-relevant record also surfaces its immediate causal
///    context.
///
/// This is a "KG-lite" approach: the causal links already present on
/// [`TemporalRecord`] serve as the graph edges — no separate
/// `KnowledgeGraph` is needed.
pub struct LongTermStore {
    /// Collection name (kept for compatibility / metadata).
    collection_name: String,
    /// Directory for persisting records as JSON.
    storage_dir: std::path::PathBuf,
    /// Maximum number of consolidated records retained on disk and in the index (`SM-7`).
    max_records: usize,
    /// Offline embedding provider (default: TfIdf).
    embedder: Arc<dyn EmbeddingProvider>,
    /// Serializes async `store` / `append` / `compact_records` / `index_existing` / auto-reindex
    /// mutations so concurrent async operations cannot interleave stale index views with JSON writes.
    async_op_lock: AsyncMutex<()>,
    /// Process-wide path-keyed mutex serializing synchronous & multi-instance mutations on `storage_dir`.
    process_dir_lock: Arc<StdMutex<()>>,
    /// Synchronous commit mutex + local/on-disk generation tracking (never held across `.await`).
    /// Always acquired BEFORE `embeddings` and `records` when publishing or snapshotting index state.
    commit_lock: StdMutex<CommitState>,
    /// In-memory index: record_id -> embedding vector.
    embeddings: RwLock<HashMap<String, Vec<f32>>>,
    /// In-memory cache: record_id -> TemporalRecord.
    records: RwLock<HashMap<String, TemporalRecord>>,
    /// True only when the in-memory `embeddings` and `records` maps cover
    /// every persisted record in `storage_dir` without partial/failed embeds
    /// or uncommitted/broken manifest state.
    index_complete: AtomicBool,
    /// Optional `(workspace_digest, role, model_id, trust_scope)` partition (`P1.5`).
    partition: Option<MemoryPartitionMetadata>,
    /// Explicit cross-model memory sharing opt-in (`false` by default, `P1.5`).
    explicit_cross_model_share: bool,
    #[cfg(test)]
    after_pre_mutation_hook: StdMutex<Option<Box<dyn Fn() + Send>>>,
}

fn process_consolidation_dir_lock(storage_dir: &std::path::Path) -> Arc<StdMutex<()>> {
    static DIR_LOCKS: std::sync::OnceLock<
        StdMutex<HashMap<std::path::PathBuf, Arc<StdMutex<()>>>>,
    > = std::sync::OnceLock::new();
    let registry = DIR_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let key = std::fs::canonicalize(storage_dir).unwrap_or_else(|_| storage_dir.to_path_buf());
    let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key)
            .or_insert_with(|| Arc::new(StdMutex::new(()))),
    )
}

#[cfg(unix)]
struct DirFlockGuard {
    file: std::fs::File,
}

#[cfg(unix)]
impl Drop for DirFlockGuard {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_storage_dir_flock(
    storage_dir: &std::path::Path,
    exclusive: bool,
) -> Result<Option<DirFlockGuard>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let mut opts = std::fs::OpenOptions::new();
    opts.read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let file = match opts.open(storage_dir) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(anyhow!(
                "Failed to open consolidation storage directory {} for advisory lock: {e}",
                storage_dir.display()
            ));
        }
    };
    let op = if exclusive {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    let rc = unsafe { libc::flock(file.as_raw_fd(), op) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(anyhow!(
            "Failed to acquire advisory flock on consolidation storage directory {}: {err}",
            storage_dir.display()
        ));
    }
    Ok(Some(DirFlockGuard { file }))
}

impl LongTermStore {
    /// Create a new long-term store with the default offline TfIdf embedder.
    pub fn new(storage_dir: std::path::PathBuf) -> Self {
        Self::with_embedder(storage_dir, Arc::new(TfIdfEmbeddingProvider::default()))
    }

    /// Create a new long-term store with a custom embedding provider.
    ///
    /// Use this in tests with `MockEmbeddingProvider` or in production
    /// with `HttpEmbeddingProvider` for higher-quality embeddings.
    pub fn with_embedder(
        storage_dir: std::path::PathBuf,
        embedder: Arc<dyn EmbeddingProvider>,
    ) -> Self {
        let process_dir_lock = process_consolidation_dir_lock(&storage_dir);
        let opened_disk_generation = Self::peek_initial_generation(&storage_dir, &process_dir_lock);
        Self {
            collection_name: "consolidated".into(),
            storage_dir,
            max_records: MAX_CONSOLIDATED_RECORDS,
            embedder,
            async_op_lock: AsyncMutex::new(()),
            process_dir_lock,
            commit_lock: StdMutex::new(CommitState {
                local_seq: 0,
                opened_disk_generation,
                synced_disk_generation: None,
            }),
            embeddings: RwLock::new(HashMap::new()),
            records: RwLock::new(HashMap::new()),
            index_complete: AtomicBool::new(false),
            partition: None,
            explicit_cross_model_share: false,
            #[cfg(test)]
            after_pre_mutation_hook: StdMutex::new(None),
        }
    }

    /// Create a partitioned long-term store under `base_dir/partitions/<ws>/<role>/<model>/<trust>`
    /// with cross-model sharing disabled by default (`P1.5`).
    pub fn for_partition(base_dir: std::path::PathBuf, partition: MemoryPartitionMetadata) -> Self {
        let dir = base_dir.join(partition.partition_rel_dir());
        Self::new(dir).with_partition(partition)
    }

    /// Bind this store instance to a [`MemoryPartitionMetadata`] (`P1.5`).
    pub fn with_partition(mut self, partition: MemoryPartitionMetadata) -> Self {
        self.explicit_cross_model_share = partition.cross_model_shared;
        self.partition = Some(partition);
        self
    }

    /// Opt in or out of cross-model consolidated memory retrieval (default `false`, `P1.5`).
    pub fn with_explicit_cross_model_share(mut self, allow: bool) -> Self {
        self.explicit_cross_model_share = allow;
        if let Some(ref mut part) = self.partition {
            part.cross_model_shared = allow;
        }
        self
    }

    /// Inspect the store's active [`MemoryPartitionMetadata`] (`P1.5`).
    pub fn partition(&self) -> Option<&MemoryPartitionMetadata> {
        self.partition.as_ref()
    }

    /// Whether cross-model memory sharing is enabled (`false` by default, `P1.5`).
    pub fn explicit_cross_model_share(&self) -> bool {
        self.explicit_cross_model_share
    }

    fn prepare_record_for_store(&self, record: &TemporalRecord) -> TemporalRecord {
        let Some(ref part) = self.partition else {
            return record.clone();
        };
        let mut stamped = record.clone();
        stamped
            .metadata
            .entry("partition_workspace_digest".to_string())
            .or_insert_with(|| part.workspace_digest.clone());
        stamped
            .metadata
            .entry("partition_role".to_string())
            .or_insert_with(|| part.role.clone());
        stamped
            .metadata
            .entry("partition_model_id".to_string())
            .or_insert_with(|| part.model_id.clone());
        stamped
            .metadata
            .entry("partition_trust_scope".to_string())
            .or_insert_with(|| part.trust_scope.as_slug().to_string());
        stamped
            .metadata
            .entry("partition_cross_model_shared".to_string())
            .or_insert_with(|| part.cross_model_shared.to_string());
        // Cross-session consolidated records carry stale file references until
        // re-verified by a fresh `file_read` in the active session (`P1.5`).
        stamped
            .metadata
            .entry("unverified_stale_memory".to_string())
            .or_insert_with(|| "true".to_string());
        stamped
    }

    fn record_visible_to_viewer(
        record: &TemporalRecord,
        viewer: &MemoryPartitionMetadata,
        explicit_cross_model_share: bool,
    ) -> bool {
        let is_negative_evidence = record
            .metadata
            .get("negative_evidence")
            .is_some_and(|v| v == "true");
        let ws = record
            .metadata
            .get("partition_workspace_digest")
            .or_else(|| record.metadata.get("workspace_root_sha256"));
        let role = record.metadata.get("partition_role");
        let model = record.metadata.get("partition_model_id");
        let trust = record
            .metadata
            .get("partition_trust_scope")
            .map(|s| TrustScope::from_slug(s))
            .unwrap_or_default();
        let shared = record
            .metadata
            .get("partition_cross_model_shared")
            .is_some_and(|v| v == "true");

        if is_negative_evidence {
            // Rejected tool attempts (`NegativeEvidence`) are NEVER shared across models.
            let Some(m) = model else {
                return false;
            };
            if normalize_model_id(m) != viewer.model_id {
                return false;
            }
        }

        match (ws, role, model) {
            (Some(w), Some(r), Some(m)) => {
                let src = MemoryPartitionMetadata {
                    workspace_digest: w.clone(),
                    role: normalize_agent_role(r),
                    model_id: normalize_model_id(m),
                    trust_scope: trust,
                    cross_model_shared: shared && !is_negative_evidence,
                };
                src.allows_access_from(viewer, explicit_cross_model_share)
            }
            _ => {
                ws.is_some_and(|w| w == &viewer.workspace_digest)
                    && !is_negative_evidence
                    && explicit_cross_model_share
            }
        }
    }

    /// Override the maximum number of retained consolidated records (clamped to `>= 1`).
    pub fn with_max_records(mut self, max_records: usize) -> Self {
        self.max_records = max_records.max(1);
        self
    }

    /// Atomically prune the oldest persisted `.json` records when `storage_dir`
    /// exceeds `self.max_records` (`MAX_CONSOLIDATED_RECORDS = 1_000`, `SM-7`).
    /// Caller MUST hold `process_dir_lock`, `commit_lock`, and exclusive `LOCK_EX`.
    fn prune_excess_records_unlocked(&self) -> Result<Vec<String>> {
        self.prune_records_to_limit_unlocked(self.max_records)
    }

    fn prune_records_to_limit_unlocked(&self, max_records: usize) -> Result<Vec<String>> {
        let mut json_paths = Vec::new();
        for entry in std::fs::read_dir(&self.storage_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                json_paths.push(path);
            }
        }
        if json_paths.len() <= max_records {
            return Ok(Vec::new());
        }

        let mut parsed_entries: Vec<(
            std::path::PathBuf,
            String,
            u64,
            chrono::DateTime<chrono::Utc>,
        )> = Vec::with_capacity(json_paths.len());
        for path in json_paths {
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(anyhow!(
                    "Refusing symlink or non-regular record file during retention pruning: {}",
                    path.display()
                ));
            }
            let raw = crate::tools::file::read_to_string_capped(
                &path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            )
            .map_err(|e| {
                anyhow!(
                    "Failed to read record {} during retention pruning: {e}",
                    path.display()
                )
            })?;
            let rec = serde_json::from_str::<TemporalRecord>(&raw).map_err(|e| {
                anyhow!(
                    "Failed to parse record {} during retention pruning: {e}",
                    path.display()
                )
            })?;
            parsed_entries.push((path, rec.id, rec.sequence_order, rec.created_at));
        }

        if parsed_entries.len() <= max_records {
            return Ok(Vec::new());
        }

        parsed_entries.sort_by(|a, b| {
            a.2.cmp(&b.2)
                .then_with(|| a.3.cmp(&b.3))
                .then_with(|| a.1.cmp(&b.1))
        });

        let excess = parsed_entries.len() - max_records;
        let mut pruned_ids = Vec::with_capacity(excess);
        for (path, id, _, _) in parsed_entries.into_iter().take(excess) {
            match crate::session::checkpoint::unlink_regular_file_nofollow(&path) {
                Ok(()) => pruned_ids.push(id),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => pruned_ids.push(id),
                Err(e) => {
                    return Err(anyhow!(
                        "Failed to prune excess consolidated record '{}' ({}): {e}",
                        id,
                        path.display()
                    ));
                }
            }
        }
        Ok(pruned_ids)
    }

    /// Enforce an explicit on-disk record retention cap (`max_records`) directly over
    /// `*.json` record files under `process_dir_lock` + `commit_lock` + `LOCK_EX`
    /// without going through [`Self::load_all`]'s 512-file (`MAX_LOADED_FILES`)
    /// truncation ceiling (`P3`). Returns the number of pruned records.
    pub fn enforce_retention_cap(&self, max_records: usize) -> Result<usize> {
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());

        let dir_exists = match self.validate_storage_dir() {
            Ok(exists) => exists,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };
        if !dir_exists {
            return Ok(0);
        }

        #[cfg(unix)]
        let _dir_flock = match acquire_storage_dir_flock(&self.storage_dir, true) {
            Ok(g) => g,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };

        let mut json_count = 0usize;
        for entry in std::fs::read_dir(&self.storage_dir)? {
            let entry = entry?;
            if entry.path().extension().and_then(|e| e.to_str()) == Some("json") {
                json_count += 1;
            }
        }
        if json_count <= max_records {
            return Ok(0);
        }

        let manifest_before = match read_on_disk_manifest_unlocked(&self.storage_dir) {
            Ok(m) => m,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };
        let disk_gen_before = manifest_before.generation;
        let was_index_complete = self.index_complete.swap(false, Ordering::AcqRel)
            && !manifest_before.incomplete
            && gen_guard.synced_disk_generation == Some(disk_gen_before);

        let working_gen = disk_gen_before.saturating_add(1);
        write_on_disk_manifest_unlocked(&self.storage_dir, working_gen, true)?;
        #[cfg(test)]
        self.fire_after_pre_mutation_hook();

        let pruned_ids = match self.prune_records_to_limit_unlocked(max_records) {
            Ok(ids) => ids,
            Err(err) => {
                gen_guard.synced_disk_generation = None;
                self.index_complete.store(false, Ordering::Release);
                return Err(err);
            }
        };

        let next_gen = working_gen.saturating_add(1);
        write_on_disk_manifest_unlocked(&self.storage_dir, next_gen, false)?;

        {
            let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
            let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
            for pid in &pruned_ids {
                emb_map.remove(pid);
                rec_map.remove(pid);
            }
            gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
            if was_index_complete {
                gen_guard.opened_disk_generation = Some(next_gen);
                gen_guard.synced_disk_generation = Some(next_gen);
                self.index_complete.store(true, Ordering::Release);
            } else {
                gen_guard.synced_disk_generation = None;
                self.index_complete.store(false, Ordering::Release);
            }
        }

        Ok(pruned_ids.len())
    }

    #[cfg(test)]
    fn fire_after_pre_mutation_hook(&self) {
        if let Some(ref hook) = *self
            .after_pre_mutation_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
        {
            hook();
        }
    }

    /// True when the in-memory index is incomplete or a mutation/manifest error latched incomplete state.
    pub fn is_incomplete(&self) -> bool {
        !self.index_complete.load(Ordering::Acquire)
    }

    /// Inspect whether the persisted `.store_manifest.v1` on disk is currently marked `incomplete = true`.
    /// Any directory, flock, read, or parse failure latches in-memory `incomplete = true` and propagates `Err`.
    pub fn on_disk_manifest_incomplete(&self) -> Result<bool> {
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _commit_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let res = (|| -> Result<bool> {
            if !self.validate_storage_dir()? {
                return Ok(false);
            }
            #[cfg(unix)]
            let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false)?;
            let manifest = read_on_disk_manifest_unlocked(&self.storage_dir)?;
            Ok(manifest.incomplete)
        })();
        match res {
            Ok(true) => {
                self.index_complete.store(false, Ordering::Release);
                Ok(true)
            }
            Ok(false) => Ok(false),
            Err(err) => {
                self.index_complete.store(false, Ordering::Release);
                Err(err)
            }
        }
    }

    fn peek_initial_generation(
        storage_dir: &std::path::Path,
        process_dir_lock: &Arc<StdMutex<()>>,
    ) -> Option<u64> {
        let _proc_guard = process_dir_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut dir_exists = false;
        for (idx, anc) in storage_dir.ancestors().enumerate() {
            if anc.as_os_str().is_empty() {
                break;
            }
            if is_macos_system_root_symlink(anc) {
                if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                    dir_exists = true;
                }
                continue;
            }
            match std::fs::symlink_metadata(anc) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return None;
                    }
                    if idx == 0 {
                        dir_exists = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            }
        }
        if !dir_exists {
            return Some(0);
        }
        #[cfg(unix)]
        let _dir_flock = acquire_storage_dir_flock(storage_dir, false).ok()?;
        let manifest = read_on_disk_manifest_unlocked(storage_dir).ok()?;
        if manifest.incomplete {
            None
        } else {
            Some(manifest.generation)
        }
    }

    /// Read the current monotonic generation persisted in the on-disk manifest
    /// (`0` when the directory or manifest has not been created yet).
    pub fn on_disk_generation(&self) -> Result<u64> {
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _commit_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let res = (|| -> Result<StoreManifest> {
            if !self.validate_storage_dir()? {
                return Ok(StoreManifest {
                    schema_version: 1,
                    generation: 0,
                    incomplete: false,
                });
            }
            #[cfg(unix)]
            let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false)?;
            read_on_disk_manifest_unlocked(&self.storage_dir)
        })();
        match res {
            Ok(manifest) => {
                if manifest.incomplete {
                    self.index_complete.store(false, Ordering::Release);
                }
                Ok(manifest.generation)
            }
            Err(err) => {
                self.index_complete.store(false, Ordering::Release);
                Err(err)
            }
        }
    }

    /// Return the on-disk generation currently synchronized with this instance's
    /// in-memory state, if any.
    pub fn synced_generation(&self) -> Option<u64> {
        self.commit_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .synced_disk_generation
    }

    fn needs_generation_refresh(&self) -> Result<bool> {
        if !self.index_complete.load(Ordering::Acquire) {
            return Ok(true);
        }
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let state = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.index_complete.load(Ordering::Acquire) {
            return Ok(true);
        }
        let res = (|| -> Result<StoreManifest> {
            let dir_exists = self.validate_storage_dir()?;
            if dir_exists {
                #[cfg(unix)]
                let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false)?;
                read_on_disk_manifest_unlocked(&self.storage_dir)
            } else {
                Ok(StoreManifest {
                    schema_version: 1,
                    generation: 0,
                    incomplete: false,
                })
            }
        })();
        let manifest = match res {
            Ok(m) => m,
            Err(err) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(err);
            }
        };
        if manifest.incomplete || state.synced_disk_generation != Some(manifest.generation) {
            self.index_complete.store(false, Ordering::Release);
            return Ok(true);
        }
        Ok(false)
    }

    /// Resolve a collision-free JSON path inside `storage_dir` for `record_id`.
    ///
    /// Uses `{sanitize_record_id(id)}.json` when unused or already owned by the
    /// same `record.id`, and falls back to `{sanitize_record_id(id)}__{sha256_16}.json`
    /// when a distinct `record.id` (e.g. `"a/b"` vs `"a_b"`) already occupies the
    /// sanitized primary filename.
    fn resolve_record_path(&self, id: &str) -> std::result::Result<std::path::PathBuf, String> {
        let safe_id = sanitize_record_id(id);
        if safe_id.is_empty() {
            return Err("Record ID cannot be empty".to_string());
        }
        let primary = self.storage_dir.join(format!("{safe_id}.json"));
        match std::fs::symlink_metadata(&primary) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(primary),
            Err(e) => {
                return Err(format!("Failed to inspect existing path for {}: {}", id, e));
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(format!(
                        "Refusing non-regular storage target for {}: {}",
                        id,
                        primary.display()
                    ));
                }
                let raw = crate::tools::file::read_to_string_capped(
                    &primary,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .map_err(|e| {
                    format!(
                        "Failed to read existing primary file for {id} ({}): {e}",
                        primary.display()
                    )
                })?;
                let existing = serde_json::from_str::<TemporalRecord>(&raw).map_err(|e| {
                    format!(
                        "Refusing to bypass or overwrite corrupt primary file for {id} ({}): {e}",
                        primary.display()
                    )
                })?;
                if existing.id == id {
                    return Ok(primary);
                }
            }
        }

        let disambig_stem = disambiguated_record_stem(id);
        let secondary = self.storage_dir.join(format!("{disambig_stem}.json"));
        match std::fs::symlink_metadata(&secondary) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(secondary),
            Err(e) => Err(format!(
                "Failed to inspect disambiguated path for {}: {}",
                id, e
            )),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(format!(
                        "Refusing non-regular disambiguated target for {}: {}",
                        id,
                        secondary.display()
                    ));
                }
                let raw = crate::tools::file::read_to_string_capped(
                    &secondary,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .map_err(|e| format!("Failed to read existing disambiguated file for {id}: {e}"))?;
                let existing = serde_json::from_str::<TemporalRecord>(&raw).map_err(|e| {
                    format!("Refusing to overwrite corrupt disambiguated file for {id}: {e}")
                })?;
                if existing.id == id {
                    Ok(secondary)
                } else {
                    Err(format!(
                        "Sanitized record-ID collision for '{}' against existing record '{}'",
                        id, existing.id
                    ))
                }
            }
        }
    }

    /// Inspect `self.storage_dir` and every ancestor without following symlinks.
    ///
    /// Returns `Ok(false)` only when `storage_dir` does not yet exist
    /// (`ErrorKind::NotFound`) and every existing ancestor is a real directory.
    /// Fails closed (`Err`) on `PermissionDenied`, symlinks (including dangling
    /// symlinks or symlinked ancestors above `.selfware`), or non-directories.
    fn validate_storage_dir(&self) -> Result<bool> {
        let mut dir_exists = false;
        for (idx, anc) in self.storage_dir.ancestors().enumerate() {
            if anc.as_os_str().is_empty() {
                break;
            }
            if is_macos_system_root_symlink(anc) {
                if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                    dir_exists = true;
                }
                continue;
            }
            match std::fs::symlink_metadata(anc) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(anyhow!(
                            "Refusing non-directory or symlink consolidation storage path: {}",
                            anc.display()
                        ));
                    }
                    if idx == 0 {
                        dir_exists = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(anyhow!(
                        "Failed to inspect consolidation storage directory {}: {e}",
                        anc.display()
                    ));
                }
            }
        }
        Ok(dir_exists)
    }

    /// Append a single consolidated record under the serialized store operation lock.
    pub async fn append(&self, record: &TemporalRecord) -> Result<StoreResult> {
        self.store(std::slice::from_ref(record)).await
    }

    /// Store consolidated records under the operation-level serialization lock.
    ///
    /// 1. Persist each record as a JSON file (disambiguating sanitized-ID collisions
    ///    so distinct IDs never overwrite one another or double-count `stored`).
    /// 2. Embed each record's textual content and publish the batch atomically to
    ///    the in-memory vector index ONLY when persistence and embedding succeed.
    pub async fn store(&self, records: &[TemporalRecord]) -> Result<StoreResult> {
        let _async_guard = self.async_op_lock.lock().await;
        let res = self.store_locked(records).await;
        if res.is_err() {
            self.index_complete.store(false, Ordering::Release);
        }
        res
    }

    async fn store_locked(&self, records: &[TemporalRecord]) -> Result<StoreResult> {
        self.validate_storage_dir()?;
        tokio::fs::create_dir_all(&self.storage_dir).await?;
        self.validate_storage_dir()?;

        // If this instance previously built a complete index and another instance
        // advanced the on-disk generation, reconcile/reload from the newer generation
        // BEFORE applying this append so in-memory caches never drop peer writes.
        if self.index_complete.load(Ordering::Acquire) && self.needs_generation_refresh()? {
            self.index_existing_locked().await?;
        }

        let mut errors = Vec::new();
        let mut persisted_by_id: HashMap<String, TemporalRecord> = HashMap::new();
        let mut persisted_order: Vec<String> = Vec::new();
        let mut pruned_ids: Vec<String> = Vec::new();

        let (
            stored,
            index_matched_disk,
            had_existing_json,
            write_seq,
            written_disk_gen,
            was_complete_before,
        ) = {
            let _proc_guard = self
                .process_dir_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.validate_storage_dir()?;
            #[cfg(unix)]
            let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, true)?;

            let manifest_before = read_on_disk_manifest_unlocked(&self.storage_dir)?;
            let disk_gen_before = manifest_before.generation;
            let was_complete =
                self.index_complete.load(Ordering::Acquire) && !manifest_before.incomplete;
            let matched_disk =
                was_complete && gen_guard.synced_disk_generation == Some(disk_gen_before);
            let had_existing = if matched_disk {
                false
            } else {
                match std::fs::read_dir(&self.storage_dir) {
                    Ok(mut entries) => entries.any(|entry| match entry {
                        Ok(e) => e.path().extension().and_then(|ext| ext.to_str()) == Some("json"),
                        Err(_) => true,
                    }),
                    Err(_) => true,
                }
            };

            // Mark in-memory AND on-disk manifest `incomplete = true` with a bumped
            // working generation BEFORE mutating any record file on disk so a partial
            // write, crash, or manifest commit error advances generation past any
            // concurrent reader's snapshot and never leaves `incomplete == false`.
            let mut working_gen = disk_gen_before;
            if !records.is_empty() {
                gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
                self.index_complete.store(false, Ordering::Release);
                working_gen = disk_gen_before.saturating_add(1);
                write_on_disk_manifest_unlocked(&self.storage_dir, working_gen, true)?;
                #[cfg(test)]
                self.fire_after_pre_mutation_hook();
            }

            for raw_record in records {
                let record_owned = self.prepare_record_for_store(raw_record);
                let record = &record_owned;
                let path = match self.resolve_record_path(&record.id) {
                    Ok(p) => p,
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };

                match serde_json::to_string_pretty(record) {
                    Ok(json) => {
                        if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
                            &path,
                            json.as_bytes(),
                            0o600,
                        ) {
                            errors.push(format!("Failed to write {}: {e}", record.id));
                        } else {
                            if !persisted_by_id.contains_key(&record.id) {
                                persisted_order.push(record.id.clone());
                            }
                            persisted_by_id.insert(record.id.clone(), record.clone());
                            debug!(
                                record_id = %record.id,
                                sources = record.source_ids.len(),
                                "Stored consolidated record"
                            );
                        }
                    }
                    Err(e) => {
                        errors.push(format!("Failed to serialize {}: {e}", record.id));
                    }
                }
            }

            let written_in_batch = persisted_by_id.len();
            if written_in_batch > 0 && errors.is_empty() {
                match self.prune_excess_records_unlocked() {
                    Ok(pruned) => {
                        for pid in &pruned {
                            persisted_by_id.remove(pid);
                        }
                        pruned_ids = pruned;
                    }
                    Err(e) => {
                        errors.push(e.to_string());
                    }
                }
            }

            let mut target_disk_gen = working_gen;
            let batch_has_errors = !errors.is_empty();
            if written_in_batch > 0 || !pruned_ids.is_empty() {
                let next_gen = working_gen.saturating_add(1);
                write_on_disk_manifest_unlocked(&self.storage_dir, next_gen, batch_has_errors)?;
                target_disk_gen = next_gen;
                if batch_has_errors {
                    gen_guard.synced_disk_generation = None;
                } else {
                    gen_guard.opened_disk_generation = Some(next_gen);
                    gen_guard.synced_disk_generation = Some(next_gen);
                }
            } else if batch_has_errors {
                gen_guard.synced_disk_generation = None;
            }
            if written_in_batch > 0 || !pruned_ids.is_empty() || batch_has_errors {
                gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
                self.index_complete.store(false, Ordering::Release);
            }
            (
                persisted_by_id.len(),
                matched_disk,
                had_existing,
                gen_guard.local_seq,
                target_disk_gen,
                was_complete,
            )
        };

        let mut embed_failed = false;
        let mut staged_embeddings: HashMap<String, Vec<f32>> =
            HashMap::with_capacity(persisted_order.len());

        // Stage embeddings before committing so a partial embed or write failure never leaves a half-updated index.
        for id in &persisted_order {
            let Some(record) = persisted_by_id.get(id) else {
                continue;
            };
            let text = record_text(record);
            match self.embedder.embed(&text).await {
                Ok(embedding) => {
                    staged_embeddings.insert(record.id.clone(), embedding);
                }
                Err(e) => {
                    embed_failed = true;
                    errors.push(format!("Failed to embed {}: {e}", record.id));
                }
            }
        }

        let mut needs_full_reconcile = false;
        {
            let _proc_guard = self
                .process_dir_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(unix)]
            let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false)?;
            let current_manifest = read_on_disk_manifest_unlocked(&self.storage_dir)?;
            let current_disk_gen = current_manifest.generation;
            if errors.is_empty()
                && !embed_failed
                && !current_manifest.incomplete
                && gen_guard.local_seq == write_seq
                && current_disk_gen == written_disk_gen
            {
                let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
                let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
                for pid in &pruned_ids {
                    emb_map.remove(pid);
                    rec_map.remove(pid);
                }
                for (id, emb) in staged_embeddings {
                    emb_map.insert(id, emb);
                }
                for (id, rec) in persisted_by_id {
                    rec_map.insert(id, rec);
                }
                gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
                gen_guard.synced_disk_generation = Some(current_disk_gen);
                gen_guard.opened_disk_generation = Some(current_disk_gen);
                if !index_matched_disk && had_existing_json {
                    self.index_complete.store(false, Ordering::Release);
                    needs_full_reconcile = was_complete_before;
                } else {
                    self.index_complete.store(true, Ordering::Release);
                }
            } else {
                self.index_complete.store(false, Ordering::Release);
                if errors.is_empty() && !embed_failed && was_complete_before {
                    needs_full_reconcile = true;
                }
            }
        }
        if needs_full_reconcile {
            self.index_existing_locked().await?;
        }

        info!(
            "Stored {stored}/{} records to {}",
            records.len(),
            self.storage_dir.display(),
        );

        if !errors.is_empty() {
            return Err(anyhow!(
                "LongTermStore::store failed in {} (stored={stored}/{}): {}",
                self.storage_dir.display(),
                records.len(),
                errors.join("; ")
            ));
        }

        Ok(StoreResult {
            stored,
            errors,
            collection: self.collection_name.clone(),
        })
    }

    /// Atomically compact `superseded_ids` into `replacement_records` under a single
    /// serialized operation lock so concurrent `index_existing`, `retrieve`, or `store`
    /// calls never observe an intermediate half-compacted view, propagating any I/O,
    /// parse, or embedding failure as `Result::Err`.
    pub async fn compact_records(
        &self,
        superseded_ids: &[String],
        replacement_records: &[TemporalRecord],
    ) -> Result<StoreResult> {
        let _async_guard = self.async_op_lock.lock().await;
        let res = self
            .compact_records_locked(superseded_ids, replacement_records)
            .await;
        if res.is_err() {
            self.index_complete.store(false, Ordering::Release);
        }
        res
    }

    async fn compact_records_locked(
        &self,
        superseded_ids: &[String],
        replacement_records: &[TemporalRecord],
    ) -> Result<StoreResult> {
        self.validate_storage_dir()?;

        // 1. Pre-compute embeddings for replacement records BEFORE touching disk so an
        //    embedder failure aborts compaction cleanly without deleting superseded files.
        let mut staged_embeddings: HashMap<String, Vec<f32>> =
            HashMap::with_capacity(replacement_records.len());
        let mut staged_records: HashMap<String, TemporalRecord> =
            HashMap::with_capacity(replacement_records.len());
        for raw_rec in replacement_records {
            let rec_owned = self.prepare_record_for_store(raw_rec);
            let rec = &rec_owned;
            if sanitize_record_id(&rec.id).is_empty() {
                return Err(anyhow!("Compaction replacement record ID cannot be empty"));
            }
            let emb = self.embedder.embed(&record_text(rec)).await.map_err(|e| {
                anyhow!(
                    "LongTermStore::compact_records failed embedding '{}': {e}",
                    rec.id
                )
            })?;
            staged_embeddings.insert(rec.id.clone(), emb);
            staged_records.insert(rec.id.clone(), rec.clone());
        }

        if !replacement_records.is_empty() {
            tokio::fs::create_dir_all(&self.storage_dir).await?;
        }

        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let dir_exists = self.validate_storage_dir()?;
        #[cfg(unix)]
        let _dir_flock = if dir_exists {
            acquire_storage_dir_flock(&self.storage_dir, true)?
        } else {
            None
        };

        // Cross-instance generation check under LOCK_EX: fail closed with a typed
        // GenerationConflictError if another instance advanced the on-disk generation
        // past the generation this instance observed/indexed, so a stale instance can
        // NEVER clobber a newer generation.
        let manifest_before = if dir_exists {
            read_on_disk_manifest_unlocked(&self.storage_dir)?
        } else {
            StoreManifest {
                schema_version: 1,
                generation: 0,
                incomplete: false,
            }
        };
        let on_disk_gen = manifest_before.generation;
        if let Some(expected_gen) = gen_guard
            .synced_disk_generation
            .or(gen_guard.opened_disk_generation)
        {
            if expected_gen != on_disk_gen {
                self.index_complete.store(false, Ordering::Release);
                return Err(anyhow::Error::new(GenerationConflictError {
                    storage_dir: self.storage_dir.clone(),
                    expected_generation: expected_gen,
                    on_disk_generation: on_disk_gen,
                }));
            }
        } else if on_disk_gen > 0 {
            self.index_complete.store(false, Ordering::Release);
            return Err(anyhow::Error::new(GenerationConflictError {
                storage_dir: self.storage_dir.clone(),
                expected_generation: 0,
                on_disk_generation: on_disk_gen,
            }));
        }

        let ids_to_unlink: Vec<String> = superseded_ids
            .iter()
            .filter(|id| !staged_records.contains_key(id.as_str()))
            .cloned()
            .collect();

        // 2. Pre-validate all superseded candidates and replacement targets BEFORE mutating disk.
        let unlink_plan = if dir_exists {
            self.plan_verified_removals(&ids_to_unlink)?
        } else {
            for id in &ids_to_unlink {
                if sanitize_record_id(id).is_empty() {
                    return Err(anyhow!("Cannot compact empty/invalid record ID '{id}'"));
                }
            }
            Vec::new()
        };

        let mut write_targets: Vec<(std::path::PathBuf, Vec<u8>, String)> =
            Vec::with_capacity(replacement_records.len());
        for raw_rec in replacement_records {
            let rec = self.prepare_record_for_store(raw_rec);
            let path = self
                .resolve_record_path(&rec.id)
                .map_err(|e| anyhow!("Compaction target validation failed: {e}"))?;
            let json = serde_json::to_vec_pretty(&rec)
                .map_err(|e| anyhow!("Failed to serialize '{}': {e}", rec.id))?;
            write_targets.push((path, json, rec.id.clone()));
        }

        let was_index_complete = self.index_complete.load(Ordering::Acquire)
            && !manifest_before.incomplete
            && gen_guard.synced_disk_generation == Some(on_disk_gen);
        let had_existing_json = if was_index_complete || !dir_exists {
            false
        } else {
            match std::fs::read_dir(&self.storage_dir) {
                Ok(mut entries) => entries.any(|entry| match entry {
                    Ok(e) => e.path().extension().and_then(|ext| ext.to_str()) == Some("json"),
                    Err(_) => true,
                }),
                Err(_) => true,
            }
        };

        // Mark in-memory AND on-disk manifest `incomplete = true` with a bumped
        // working generation BEFORE mutating replacement or superseded record files on disk.
        self.index_complete.store(false, Ordering::Release);
        let mut working_gen = on_disk_gen;
        let will_attempt_disk_io =
            dir_exists && (!write_targets.is_empty() || !unlink_plan.is_empty());
        if will_attempt_disk_io {
            working_gen = on_disk_gen.saturating_add(1);
            write_on_disk_manifest_unlocked(&self.storage_dir, working_gen, true)?;
            #[cfg(test)]
            self.fire_after_pre_mutation_hook();
        }

        // 3. Persist replacement files first so disk never has a window with neither old nor new records.
        let mut written_paths: Vec<std::path::PathBuf> = Vec::with_capacity(write_targets.len());
        for (path, bytes, id) in &write_targets {
            if let Err(err) = crate::session::checkpoint::write_bytes_atomically(path, bytes, 0o600)
            {
                gen_guard.synced_disk_generation = None;
                self.index_complete.store(false, Ordering::Release);
                return Err(anyhow!(
                    "LongTermStore::compact_records failed writing '{id}' ({}): {err}",
                    path.display()
                ));
            }
            written_paths.push(path.clone());
        }

        // 4. Unlink superseded files (excluding any path we just wrote).
        let mut unlinked_any = false;
        for (_id, paths) in &unlink_plan {
            for path in paths {
                if written_paths.iter().any(|w| w == path) {
                    continue;
                }
                match std::fs::remove_file(path) {
                    Ok(()) => unlinked_any = true,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => {
                        gen_guard.synced_disk_generation = None;
                        self.index_complete.store(false, Ordering::Release);
                        return Err(anyhow!(
                            "LongTermStore::compact_records failed unlinking superseded {}: {err}",
                            path.display()
                        ));
                    }
                }
            }
        }

        let pruned_during_compact = if dir_exists {
            match self.prune_excess_records_unlocked() {
                Ok(pruned) => pruned,
                Err(err) => {
                    gen_guard.synced_disk_generation = None;
                    self.index_complete.store(false, Ordering::Release);
                    return Err(err);
                }
            }
        } else {
            Vec::new()
        };
        for pid in &pruned_during_compact {
            staged_embeddings.remove(pid);
            staged_records.remove(pid);
        }

        // 5. Advance persisted manifest generation and clear `incomplete = false` under LOCK_EX
        //    ONLY after all replacement writes, superseded unlinks, and retention pruning succeed.
        let mut next_disk_gen = working_gen;
        if dir_exists
            && (!written_paths.is_empty() || unlinked_any || !pruned_during_compact.is_empty())
        {
            next_disk_gen = working_gen.saturating_add(1);
            write_on_disk_manifest_unlocked(&self.storage_dir, next_disk_gen, false)?;
        } else if will_attempt_disk_io {
            next_disk_gen = working_gen.saturating_add(1);
            write_on_disk_manifest_unlocked(
                &self.storage_dir,
                next_disk_gen,
                manifest_before.incomplete,
            )?;
        }

        // 6. Commit in-memory index + cache atomically (`stored` counts post-pruning survivors).
        let stored = staged_records.len();
        {
            let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
            let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
            for id in &ids_to_unlink {
                emb_map.remove(id);
                rec_map.remove(id);
            }
            for pid in &pruned_during_compact {
                emb_map.remove(pid);
                rec_map.remove(pid);
            }
            for (id, emb) in staged_embeddings {
                emb_map.insert(id, emb);
            }
            for (id, rec) in staged_records {
                rec_map.insert(id, rec);
            }
            gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
            gen_guard.opened_disk_generation = Some(next_disk_gen);
            gen_guard.synced_disk_generation = Some(next_disk_gen);
            if (manifest_before.incomplete || had_existing_json) && !was_index_complete {
                self.index_complete.store(false, Ordering::Release);
            } else {
                self.index_complete.store(true, Ordering::Release);
            }
        }

        Ok(StoreResult {
            stored,
            errors: Vec::new(),
            collection: self.collection_name.clone(),
        })
    }

    pub const MAX_LOADED_FILES: usize = 512;
    pub const MAX_CONSOLIDATED_RECORDS: usize = MAX_CONSOLIDATED_RECORDS;

    /// Number of records currently held in the in-memory vector retrieval index.
    pub fn indexed_record_count(&self) -> usize {
        self.embeddings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Load all stored records from disk (bounded to the 512 most recently modified files),
    /// returning explicit counts of skipped/corrupt entries and truncation status.
    pub fn load_all_report(&self) -> Result<LoadAllReport> {
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _commit_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = Vec::new();
        let mut skipped_errors = 0usize;
        let mut truncated = false;

        if !self.validate_storage_dir().inspect_err(|_| {
            self.index_complete.store(false, Ordering::Release);
        })? {
            return Ok(LoadAllReport {
                records,
                skipped_errors,
                truncated,
            });
        }

        #[cfg(unix)]
        let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false).inspect_err(|_| {
            self.index_complete.store(false, Ordering::Release);
        })?;
        let manifest = read_on_disk_manifest_unlocked(&self.storage_dir).inspect_err(|_| {
            self.index_complete.store(false, Ordering::Release);
        })?;
        if manifest.incomplete {
            self.index_complete.store(false, Ordering::Release);
        }

        let mut json_entries: Vec<(std::path::PathBuf, std::time::SystemTime)> = Vec::new();
        for entry_res in std::fs::read_dir(&self.storage_dir).inspect_err(|_| {
            self.index_complete.store(false, Ordering::Release);
        })? {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(e) => {
                    tracing::warn!(
                        "Failed to inspect directory entry in {}: {e}",
                        self.storage_dir.display()
                    );
                    skipped_errors += 1;
                    continue;
                }
            };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    tracing::warn!("Failed to stat {}: {e}", path.display());
                    skipped_errors += 1;
                    continue;
                }
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                tracing::warn!("Skipping non-regular consolidation file {}", path.display());
                skipped_errors += 1;
                continue;
            }
            let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            json_entries.push((path, mtime));
        }

        if json_entries.len() > Self::MAX_LOADED_FILES {
            // Keep only the `MAX_LOADED_FILES` most recently modified records in
            // memory; never delete user long-term memory files on disk during a
            // read-only `load_all()`.
            truncated = true;
            json_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
            json_entries.truncate(Self::MAX_LOADED_FILES);
        }

        for (path, _) in json_entries {
            let content = match crate::tools::file::read_to_string_capped(
                &path,
                crate::tools::file::MAX_SOURCE_READ_SIZE,
            ) {
                Ok(content) => content,
                Err(e) => {
                    tracing::warn!("Failed to read {}: {e}", path.display());
                    skipped_errors += 1;
                    continue;
                }
            };
            match serde_json::from_str::<TemporalRecord>(&content) {
                Ok(record) => records.push(record),
                Err(e) => {
                    tracing::warn!("Failed to parse {}: {e}", path.display());
                    skipped_errors += 1;
                }
            }
        }

        // Sort by sequence order, breaking ties deterministically by record ID
        records.sort_by(|a, b| {
            a.sequence_order
                .cmp(&b.sequence_order)
                .then_with(|| a.id.cmp(&b.id))
        });

        if skipped_errors > 0 {
            self.index_complete.store(false, Ordering::Release);
        }
        info!("Loaded {} consolidated records", records.len());
        Ok(LoadAllReport {
            records,
            skipped_errors,
            truncated,
        })
    }

    /// Load all stored records from disk (bounded to the 512 most recently modified files).
    ///
    /// Fails closed (`Err`) without deleting any on-disk files when any persisted
    /// record file is unreadable, non-regular, or corrupt (`skipped_errors > 0`),
    /// or when the directory exceeds `MAX_LOADED_FILES` (512, `truncated == true`).
    /// Call [`Self::load_all_report`] directly to inspect partial diagnostic reports.
    pub fn load_all(&self) -> Result<Vec<TemporalRecord>> {
        let report = self.load_all_report()?;
        if report.skipped_errors > 0 || report.truncated {
            return Err(anyhow!(
                "LongTermStore::load_all failed closed in {}: skipped_errors={}, truncated={} (loaded {} record(s))",
                self.storage_dir.display(),
                report.skipped_errors,
                report.truncated,
                report.records.len()
            ));
        }
        Ok(report.records)
    }

    /// Query records by tag across every persisted record, failing closed if any
    /// persisted record file is unreadable or corrupt.
    pub fn query_by_tag(&self, tag: &str) -> Result<Vec<TemporalRecord>> {
        let all = self.load_all_strict()?;
        Ok(all
            .into_iter()
            .filter(|r| r.tags.iter().any(|t| t == tag))
            .collect())
    }

    fn plan_verified_removals(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, Vec<std::path::PathBuf>)>> {
        let mut plan = Vec::with_capacity(ids.len());
        for id in ids {
            let safe_id = sanitize_record_id(id);
            if safe_id.is_empty() {
                return Err(anyhow!("Refusing to remove empty/invalid record ID '{id}'"));
            }
            let candidates = [
                self.storage_dir.join(format!("{safe_id}.json")),
                self.storage_dir
                    .join(format!("{}.json", disambiguated_record_stem(id))),
            ];
            let mut matching_paths = Vec::new();
            for path in &candidates {
                match std::fs::symlink_metadata(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        return Err(anyhow!(
                            "Failed to inspect candidate record {} for '{id}': {e}",
                            path.display()
                        ));
                    }
                    Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                        return Err(anyhow!(
                            "Refusing symlink or non-regular record file {} for '{id}'",
                            path.display()
                        ));
                    }
                    Ok(_) => {}
                }
                let raw = crate::tools::file::read_to_string_capped(
                    path,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .map_err(|e| {
                    anyhow!(
                        "Failed to read candidate record {} for '{id}': {e}",
                        path.display()
                    )
                })?;
                let parsed = serde_json::from_str::<TemporalRecord>(&raw).map_err(|e| {
                    anyhow!(
                        "Failed to parse candidate record {} for '{id}': {e}",
                        path.display()
                    )
                })?;
                if &parsed.id == id {
                    matching_paths.push(path.clone());
                }
            }
            plan.push((id.clone(), matching_paths));
        }
        Ok(plan)
    }

    /// Fallibly remove superseded records by ID from disk and in-memory caches under
    /// the serialized commit + advisory directory lock, propagating any validation,
    /// parse, symlink, or unlink error as `Result::Err` without leaving stale partial caches.
    pub fn try_remove_records(&self, ids: &[String]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let _proc_guard = self
            .process_dir_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());

        let dir_exists = match self.validate_storage_dir() {
            Ok(exists) => exists,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };

        if !dir_exists {
            let mut valid_ids = Vec::with_capacity(ids.len());
            for id in ids {
                if sanitize_record_id(id).is_empty() {
                    self.index_complete.store(false, Ordering::Release);
                    return Err(anyhow!("Refusing to remove empty/invalid record ID '{id}'"));
                }
                valid_ids.push(id);
            }
            self.index_complete.store(false, Ordering::Release);
            let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
            let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
            let mut removed = 0usize;
            for id in valid_ids {
                let r1 = emb_map.remove(id).is_some();
                let r2 = rec_map.remove(id).is_some();
                if r1 || r2 {
                    removed += 1;
                }
            }
            gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
            return Ok(removed);
        }

        #[cfg(unix)]
        let _dir_flock = match acquire_storage_dir_flock(&self.storage_dir, true) {
            Ok(g) => g,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };

        let manifest_before = match read_on_disk_manifest_unlocked(&self.storage_dir) {
            Ok(m) => m,
            Err(e) => {
                self.index_complete.store(false, Ordering::Release);
                return Err(e);
            }
        };
        let disk_gen_before = manifest_before.generation;
        let was_index_complete = self.index_complete.swap(false, Ordering::AcqRel)
            && !manifest_before.incomplete
            && gen_guard.synced_disk_generation == Some(disk_gen_before);

        // Persist bumped working generation with `incomplete = true` BEFORE unlinking any record file on disk.
        let working_gen = disk_gen_before.saturating_add(1);
        if let Err(e) = write_on_disk_manifest_unlocked(&self.storage_dir, working_gen, true) {
            self.index_complete.store(false, Ordering::Release);
            return Err(e);
        }
        #[cfg(test)]
        self.fire_after_pre_mutation_hook();

        let mut unlinked_ids = Vec::with_capacity(ids.len());
        let mut errors = Vec::new();
        let mut removed_count = 0usize;

        for id in ids {
            match self.plan_verified_removals(std::slice::from_ref(id)) {
                Ok(single_plan) => {
                    let mut unlink_failed = false;
                    let mut unlinked_any = false;
                    for (_planned_id, paths) in single_plan {
                        for path in paths {
                            match std::fs::remove_file(&path) {
                                Ok(()) => unlinked_any = true,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                                Err(e) => {
                                    unlink_failed = true;
                                    errors.push(format!(
                                        "Failed to remove superseded record {}: {e}",
                                        path.display()
                                    ));
                                }
                            }
                        }
                    }
                    if !unlink_failed {
                        if unlinked_any {
                            removed_count += 1;
                        }
                        unlinked_ids.push(id.clone());
                    }
                }
                Err(err) => {
                    errors.push(err.to_string());
                }
            }
        }

        let mut next_disk_gen = working_gen;
        let has_errors = !errors.is_empty();
        if removed_count > 0 {
            let g = working_gen.saturating_add(1);
            match write_on_disk_manifest_unlocked(&self.storage_dir, g, has_errors) {
                Ok(()) => {
                    next_disk_gen = g;
                    if !has_errors {
                        gen_guard.opened_disk_generation = Some(g);
                    } else {
                        gen_guard.synced_disk_generation = None;
                    }
                }
                Err(err) => {
                    gen_guard.synced_disk_generation = None;
                    errors.push(err.to_string());
                }
            }
        } else if !has_errors {
            let g = working_gen.saturating_add(1);
            match write_on_disk_manifest_unlocked(&self.storage_dir, g, manifest_before.incomplete)
            {
                Ok(()) => {
                    next_disk_gen = g;
                    if !manifest_before.incomplete {
                        gen_guard.opened_disk_generation = Some(g);
                    } else {
                        gen_guard.synced_disk_generation = None;
                    }
                }
                Err(err) => {
                    gen_guard.synced_disk_generation = None;
                    errors.push(err.to_string());
                }
            }
        } else {
            gen_guard.synced_disk_generation = None;
        }

        if !unlinked_ids.is_empty() {
            let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
            let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
            for id in &unlinked_ids {
                emb_map.remove(id);
                rec_map.remove(id);
            }
        }
        gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);

        if errors.is_empty() {
            if was_index_complete {
                gen_guard.synced_disk_generation = Some(next_disk_gen);
                self.index_complete.store(true, Ordering::Release);
            } else {
                self.index_complete.store(false, Ordering::Release);
            }
            Ok(removed_count)
        } else {
            self.index_complete.store(false, Ordering::Release);
            Err(anyhow!(
                "LongTermStore::try_remove_records failed in {}: {}",
                self.storage_dir.display(),
                errors.join("; ")
            ))
        }
    }

    /// Remove superseded records by ID from disk and in-memory caches,
    /// validating `storage_dir` and candidate paths BEFORE mutating in-memory maps
    /// and verifying stored `record.id` before unlinking so disambiguated collisions
    /// never delete a sibling record.
    ///
    /// Prefer [`Self::try_remove_records`] or [`Self::compact_records`] when callers
    /// need explicit `Result` propagation.
    pub fn remove_records(&self, ids: &[String]) {
        if let Err(err) = self.try_remove_records(ids) {
            tracing::warn!(
                "LongTermStore::remove_records encountered error in {}: {err}",
                self.storage_dir.display()
            );
        }
    }

    /// Load every persisted `TemporalRecord` from `storage_dir` without silent
    /// omission, failing closed if any `.json` file is unreadable, symlinked, or
    /// fails deserialization.
    fn load_all_strict(&self) -> Result<Vec<TemporalRecord>> {
        let (records, _, _, _) = self.load_all_strict_with_generation()?;
        Ok(records)
    }

    fn load_all_strict_with_generation(&self) -> Result<(Vec<TemporalRecord>, u64, u64, bool)> {
        let res = (|| -> Result<(Vec<TemporalRecord>, u64, u64, bool)> {
            let _proc_guard = self
                .process_dir_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            let snapshot_local_seq = gen_guard.local_seq;
            let mut records = Vec::new();
            if !self.validate_storage_dir()? {
                return Ok((records, snapshot_local_seq, 0, false));
            }

            #[cfg(unix)]
            let _dir_flock = acquire_storage_dir_flock(&self.storage_dir, false)?;
            let snapshot_manifest = read_on_disk_manifest_unlocked(&self.storage_dir)?;
            let snapshot_disk_gen = snapshot_manifest.generation;

            for entry in std::fs::read_dir(&self.storage_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let meta = std::fs::symlink_metadata(&path)?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(anyhow!(
                        "Refusing non-regular record file during index_existing: {}",
                        path.display()
                    ));
                }
                let content = crate::tools::file::read_to_string_capped(
                    &path,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .map_err(|e| anyhow!("Failed to read persisted record {}: {e}", path.display()))?;
                let record = serde_json::from_str::<TemporalRecord>(&content).map_err(|e| {
                    anyhow!("Failed to parse persisted record {}: {e}", path.display())
                })?;
                records.push(record);
            }

            records.sort_by(|a, b| {
                a.sequence_order
                    .cmp(&b.sequence_order)
                    .then_with(|| a.created_at.cmp(&b.created_at))
                    .then_with(|| a.id.cmp(&b.id))
            });
            Ok((
                records,
                snapshot_local_seq,
                snapshot_disk_gen,
                snapshot_manifest.incomplete,
            ))
        })();
        if res.is_err() {
            self.index_complete.store(false, Ordering::Release);
        }
        res
    }

    /// Index all persisted records from disk into the in-memory vector index.
    ///
    /// Serialized under `async_op_lock` and `commit_lock` so concurrent `store`,
    /// `compact_records`, `try_remove_records`, or `retrieve` calls cannot interleave
    /// stale index snapshots with on-disk JSON mutations. Strictly validates every
    /// persisted `.json` file on disk via `Self::load_all_strict` (failing closed without
    /// publishing a partial index if any file is corrupt, unreadable, or symlinked).
    pub async fn index_existing(&self) -> Result<usize> {
        let _async_guard = self.async_op_lock.lock().await;
        let res = self.index_existing_locked().await;
        if res.is_err() {
            self.index_complete.store(false, Ordering::Release);
        }
        res
    }

    async fn index_existing_locked(&self) -> Result<usize> {
        const MAX_GENERATION_RETRIES: usize = 3;
        self.index_complete.store(false, Ordering::Release);

        for attempt in 0..=MAX_GENERATION_RETRIES {
            let (records, snapshot_local_seq, snapshot_disk_gen, snapshot_manifest_incomplete) =
                self.load_all_strict_with_generation()?;
            let mut new_embeddings = HashMap::with_capacity(records.len());
            let mut new_records = HashMap::with_capacity(records.len());

            for record in &records {
                let text = record_text(record);
                let embedding = self.embedder.embed(&text).await.map_err(|e| {
                    anyhow!(
                        "Failed to embed persisted record '{}' during index_existing: {}",
                        record.id,
                        e
                    )
                })?;
                new_embeddings.insert(record.id.clone(), embedding);
                new_records.insert(record.id.clone(), record.clone());
            }

            let indexed = new_embeddings.len();
            let committed = {
                let _proc_guard = self
                    .process_dir_lock
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let mut gen_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
                let dir_exists = self.validate_storage_dir()?;
                let current_manifest = if dir_exists {
                    #[cfg(unix)]
                    let _dir_flock =
                        acquire_storage_dir_flock(&self.storage_dir, snapshot_manifest_incomplete)?;
                    let mut m = read_on_disk_manifest_unlocked(&self.storage_dir)?;
                    if snapshot_manifest_incomplete
                        && gen_guard.local_seq == snapshot_local_seq
                        && m.generation == snapshot_disk_gen
                        && m.incomplete
                    {
                        write_on_disk_manifest_unlocked(
                            &self.storage_dir,
                            snapshot_disk_gen,
                            false,
                        )?;
                        m.incomplete = false;
                    }
                    m
                } else {
                    StoreManifest {
                        schema_version: 1,
                        generation: 0,
                        incomplete: false,
                    }
                };
                if gen_guard.local_seq != snapshot_local_seq
                    || current_manifest.generation != snapshot_disk_gen
                    || current_manifest.incomplete
                {
                    false
                } else {
                    let mut emb_map = self.embeddings.write().unwrap_or_else(|e| e.into_inner());
                    let mut rec_map = self.records.write().unwrap_or_else(|e| e.into_inner());
                    *emb_map = new_embeddings;
                    *rec_map = new_records;
                    gen_guard.local_seq = gen_guard.local_seq.wrapping_add(1);
                    gen_guard.synced_disk_generation = Some(snapshot_disk_gen);
                    gen_guard.opened_disk_generation = Some(snapshot_disk_gen);
                    self.index_complete.store(true, Ordering::Release);
                    true
                }
            };

            if committed {
                info!("Indexed {} existing records for retrieval", indexed);
                return Ok(indexed);
            }
            if attempt == MAX_GENERATION_RETRIES {
                self.index_complete.store(false, Ordering::Release);
                return Err(anyhow!(
                    "LongTermStore::index_existing aborted after concurrent mutation contention in {}",
                    self.storage_dir.display()
                ));
            }
        }
        unreachable!("loop either returns or errors on MAX_GENERATION_RETRIES")
    }

    /// Hybrid retrieval: semantic vector search + causal-graph expansion.
    ///
    /// This method combines two retrieval strategies:
    ///
    /// 1. **Semantic search**: The query is embedded using the same offline
    ///    [`EmbeddingProvider`] used for indexing. Cosine similarity is
    ///    computed against all indexed record embeddings, and the top-`k`
    ///    most similar records are selected as "semantic hits".
    ///
    /// 2. **Causal-graph expansion**: For each semantic hit, its 1-hop
    ///    causal neighbors (`causal_parents` + `causal_children`) are
    ///    looked up from the in-memory record cache. Neighbors not already
    ///    among the semantic hits are appended to the result list.
    ///
    /// The final result is ordered: semantic hits first (sorted by
    /// descending similarity), then causal neighbors. The total number of
    /// results is bounded at `k * 2` to keep the response size sensible.
    ///
    /// If the in-memory index is empty (e.g. `index_existing` was not
    /// called after a restart), this method automatically loads and indexes
    /// all persisted records from disk before proceeding.
    pub async fn retrieve(&self, query: &str, k: usize) -> Result<Vec<TemporalRecord>> {
        self.retrieve_with_partition_filter(
            query,
            k,
            self.partition.as_ref(),
            self.explicit_cross_model_share,
        )
        .await
    }

    /// Partition-isolated hybrid retrieval (`P1.5`): returns only consolidated records
    /// whose `(workspace_digest, role, model_id, trust_scope)` partition is accessible
    /// to `viewer` (blocking cross-model access unless opted in, and unconditionally
    /// blocking cross-model [`crate::cognitive::self_improvement::NegativeEvidence`]), marking returned records with
    /// `unverified_stale_memory = "true"`.
    pub async fn retrieve_for_partition(
        &self,
        query: &str,
        k: usize,
        viewer: &MemoryPartitionMetadata,
        explicit_cross_model_share: bool,
    ) -> Result<Vec<TemporalRecord>> {
        self.retrieve_with_partition_filter(query, k, Some(viewer), explicit_cross_model_share)
            .await
    }

    async fn retrieve_with_partition_filter(
        &self,
        query: &str,
        k: usize,
        viewer: Option<&MemoryPartitionMetadata>,
        explicit_cross_model_share: bool,
    ) -> Result<Vec<TemporalRecord>> {
        if k == 0 {
            return Ok(Vec::new());
        }

        // Embed the query with the same offline embedder.
        let query_embedding = self.embedder.embed(query).await?;

        // Serialize against in-flight `store` / `compact_records` / `index_existing` so we never
        // observe an intermediate disk-vs-index transition, and rebuild when `!index_complete`
        // OR when another `LongTermStore` instance advanced the on-disk generation!
        let _async_guard = self.async_op_lock.lock().await;
        if self.needs_generation_refresh()? {
            self.index_existing_locked().await?;
        }

        // Hold `commit_lock`, `embeddings.read()`, and `records.read()` together in canonical order
        // so semantic hits and 1-hop causal neighbors are evaluated on a single atomic snapshot.
        let _commit_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let emb_map = self.embeddings.read().unwrap_or_else(|e| e.into_inner());
        let rec_map = self.records.read().unwrap_or_else(|e| e.into_inner());

        let is_allowed = |id: &str| -> bool {
            match (viewer, rec_map.get(id)) {
                (Some(v), Some(rec)) => {
                    Self::record_visible_to_viewer(rec, v, explicit_cross_model_share)
                }
                (Some(_), None) => false,
                (None, _) => true,
            }
        };

        let mut scored: Vec<(String, f32)> = emb_map
            .iter()
            .filter(|(id, _)| is_allowed(id))
            .map(|(id, emb)| {
                let sim = VectorIndex::cosine_similarity(&query_embedding, emb);
                (id.clone(), sim)
            })
            .collect();

        // Sort by descending similarity with deterministic ID tie-breaking.
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        // Take top-k semantic hits.
        let semantic_hits: Vec<(String, f32)> = scored.into_iter().take(k).collect();

        // Collect semantic hit IDs (ordered by similarity).
        let mut result_ids: Vec<String> = semantic_hits.iter().map(|(id, _)| id.clone()).collect();
        let mut seen: HashSet<String> = result_ids.iter().cloned().collect();

        // Graph expansion: for each semantic hit, add 1-hop causal neighbors
        // that also satisfy the partition boundary (`P1.5`).
        for (id, _) in &semantic_hits {
            if let Some(record) = rec_map.get(id) {
                for parent in &record.causal_parents {
                    if !seen.contains(parent) && rec_map.contains_key(parent) && is_allowed(parent)
                    {
                        seen.insert(parent.clone());
                        result_ids.push(parent.clone());
                    }
                }
                for child in &record.causal_children {
                    if !seen.contains(child) && rec_map.contains_key(child) && is_allowed(child) {
                        seen.insert(child.clone());
                        result_ids.push(child.clone());
                    }
                }
            }
        }

        // Cap the total at k * 2 to keep the result size sensible.
        let cap = k * 2;
        if result_ids.len() > cap {
            result_ids.truncate(cap);
        }

        let results: Vec<TemporalRecord> = result_ids
            .iter()
            .filter_map(|id| {
                let mut rec = rec_map.get(id)?.clone();
                if viewer.is_some() {
                    rec.metadata
                        .entry("unverified_stale_memory".to_string())
                        .or_insert_with(|| "true".to_string());
                }
                Some(rec)
            })
            .collect();

        Ok(results)
    }
}

/// Sanitize a record ID for safe filesystem storage so `store` and `remove_records`
/// always map to a safe filename inside `storage_dir` without path traversal.
pub(crate) fn sanitize_record_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn is_macos_system_root_symlink(path: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == std::path::Path::new("/var")
            && std::fs::read_link(path).ok().as_deref()
                == Some(std::path::Path::new("private/var")))
            || (path == std::path::Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref()
                    == Some(std::path::Path::new("private/tmp")))
            || (path == std::path::Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref()
                    == Some(std::path::Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn disambiguated_record_stem(id: &str) -> String {
    let safe = sanitize_record_id(id);
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    format!("{safe}__{}", &digest[..16])
}

/// Result of a store operation.
#[derive(Debug, Clone)]
pub struct StoreResult {
    pub stored: usize,
    pub errors: Vec<String>,
    pub collection: String,
}

/// Detailed report from [`LongTermStore::load_all_report`].
#[derive(Debug, Clone)]
pub struct LoadAllReport {
    pub records: Vec<TemporalRecord>,
    pub skipped_errors: usize,
    pub truncated: bool,
}

#[cfg(test)]
#[path = "../../tests/unit/consolidation/store/store_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod shard_b4_remove_records_tests {
    use super::*;
    use crate::consolidation::temporal::{CompactedContent, RecordImportance};

    fn sample_record(id: &str) -> TemporalRecord {
        let now = chrono::Utc::now();
        TemporalRecord {
            id: id.to_string(),
            created_at: now,
            source_timestamps: vec![now],
            sequence_order: 1,
            causal_parents: vec![],
            causal_children: vec![],
            decay_score: 1.0,
            access_count: 0,
            last_accessed: now,
            content: CompactedContent {
                summary: format!("summary for {id}"),
                key_facts: vec![format!("fact for {id}")],
                entities: vec![],
                actions: vec![],
                outcomes: vec![],
                insights: vec![],
            },
            multimodal_refs: vec![],
            source_ids: vec!["src-1".to_string()],
            tags: vec!["test".to_string()],
            importance: RecordImportance::Normal,
            session_id: None,
            metadata: HashMap::new(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remove_records_preserves_in_memory_cache_on_symlink_or_candidate_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let real_root = dir.path().join("real_root");
        let store_dir = real_root.join("consolidated");
        let store = LongTermStore::new(store_dir.clone());

        store
            .store(&[sample_record("rec-a"), sample_record("rec-b")])
            .await
            .unwrap();
        assert!(store.index_complete.load(Ordering::Acquire));

        // 1. Replace `rec-a.json` on disk with a symlink: `remove_records` must refuse
        //    BEFORE mutating `embeddings`/`records` and set `index_complete` false.
        let rec_a_path = store_dir.join("rec-a.json");
        let backup_a = dir.path().join("backup-a.json");
        std::fs::rename(&rec_a_path, &backup_a).unwrap();
        std::os::unix::fs::symlink(&backup_a, &rec_a_path).unwrap();

        store.remove_records(&["rec-a".to_string()]);
        assert!(!store.index_complete.load(Ordering::Acquire));
        assert!(store.records.read().unwrap().contains_key("rec-a"));
        assert!(store.embeddings.read().unwrap().contains_key("rec-a"));

        // Restore real `rec-a.json` and re-index.
        std::fs::remove_file(&rec_a_path).unwrap();
        std::fs::rename(&backup_a, &rec_a_path).unwrap();
        store.index_existing().await.unwrap();
        assert!(store.index_complete.load(Ordering::Acquire));

        // 2. Replace `store_dir` itself with a symlink after backup: `validate_storage_dir()`
        //    refusal must leave in-memory `rec-a` and `rec-b` untouched!
        let moved_dir = dir.path().join("moved_consolidated");
        std::fs::rename(&store_dir, &moved_dir).unwrap();
        std::os::unix::fs::symlink(&moved_dir, &store_dir).unwrap();

        store.remove_records(&["rec-a".to_string(), "rec-b".to_string()]);
        assert!(!store.index_complete.load(Ordering::Acquire));
        assert!(store.records.read().unwrap().contains_key("rec-a"));
        assert!(store.records.read().unwrap().contains_key("rec-b"));
        assert!(store.embeddings.read().unwrap().contains_key("rec-a"));
        assert!(store.embeddings.read().unwrap().contains_key("rec-b"));
        assert!(moved_dir.join("rec-a.json").exists());
        assert!(moved_dir.join("rec-b.json").exists());
    }

    #[tokio::test]
    async fn index_existing_indexes_all_300_persisted_records_without_dropping_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let writer = LongTermStore::new(dir.path().to_path_buf());
        let mut batch = Vec::with_capacity(300);
        for idx in 0..300 {
            let mut r = sample_record(&format!("rec-{idx:03}"));
            r.sequence_order = idx as u64;
            if idx == 0 {
                r.content.summary = "oldest_retained_obsidian_needle".to_string();
            } else if idx == 299 {
                r.content.summary = "newest_retained_quartz_needle".to_string();
            }
            batch.push(r);
        }
        writer.store(&batch).await.unwrap();

        let reloaded = LongTermStore::new(dir.path().to_path_buf());
        let indexed = reloaded.index_existing().await.unwrap();
        assert_eq!(indexed, 300);
        assert_eq!(reloaded.indexed_record_count(), 300);
        assert_eq!(reloaded.load_all().unwrap().len(), 300);

        let oldest_hits = reloaded
            .retrieve("oldest_retained_obsidian_needle", 1)
            .await
            .unwrap();
        assert_eq!(oldest_hits[0].id, "rec-000");

        let newest_hits = reloaded
            .retrieve("newest_retained_quartz_needle", 1)
            .await
            .unwrap();
        assert_eq!(newest_hits[0].id, "rec-299");
    }

    #[tokio::test]
    async fn concurrent_append_compaction_and_reindex_serialize_without_stale_index_or_silent_drops(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(LongTermStore::new(dir.path().to_path_buf()));

        // 1. Concurrent `append`, `compact_records`, and `index_existing` tasks must serialize
        //    cleanly so the final index and on-disk JSON set match 1:1 with zero dropped records.
        store
            .store(&[
                sample_record("base-0"),
                sample_record("base-1"),
                sample_record("base-2"),
            ])
            .await
            .unwrap();

        let mut tasks = Vec::new();
        for i in 0..12usize {
            let s = Arc::clone(&store);
            tasks.push(tokio::spawn(async move {
                let mut rec = sample_record(&format!("live-{i:02}"));
                rec.sequence_order = 10 + i as u64;
                s.append(&rec).await.map(|_| ())
            }));
            if i % 3 == 0 {
                let s_idx = Arc::clone(&store);
                tasks.push(tokio::spawn(async move {
                    s_idx.index_existing().await.map(|_| ())
                }));
            }
        }
        let s_compact = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            let mut merged = sample_record("compacted-base-0-1");
            merged.content.summary = "compacted summary replacing base-0 and base-1".to_string();
            s_compact
                .compact_records(&["base-0".to_string(), "base-1".to_string()], &[merged])
                .await
                .map(|_| ())
        }));

        for t in tasks {
            t.await.expect("join").expect("serialized store op");
        }

        assert!(store.index_complete.load(Ordering::Acquire));
        let disk_records = store.load_all().unwrap();
        // 3 base - 2 superseded + 1 compacted + 12 live = 14 records
        assert_eq!(disk_records.len(), 14);
        assert_eq!(store.indexed_record_count(), 14);
        let disk_ids: HashSet<String> = disk_records.iter().map(|r| r.id.clone()).collect();
        assert!(!disk_ids.contains("base-0"));
        assert!(!disk_ids.contains("base-1"));
        assert!(disk_ids.contains("base-2"));
        assert!(disk_ids.contains("compacted-base-0-1"));
        for i in 0..12usize {
            assert!(disk_ids.contains(&format!("live-{i:02}")));
        }

        // 2. Corrupt JSON or symlink candidate propagates `Err` from `try_remove_records`,
        //    `compact_records`, and `index_existing` without leaving a half-rebuilt index.
        let corrupt_path = dir.path().join("base-2.json");
        let saved_base2 = std::fs::read(&corrupt_path).unwrap();
        std::fs::write(&corrupt_path, b"{corrupt json").unwrap();

        assert!(
            store.try_remove_records(&["base-2".to_string()]).is_err(),
            "try_remove_records must propagate parse/corruption failure as Err"
        );
        assert!(
            store
                .compact_records(
                    &["base-2".to_string()],
                    &[sample_record("should-not-commit")]
                )
                .await
                .is_err(),
            "compact_records must propagate corrupt superseded record failure before writing replacement"
        );
        assert!(
            !dir.path().join("should-not-commit.json").exists(),
            "failed compaction precheck must not write orphan replacement file"
        );

        // Fresh store `index_existing` on corrupt directory fails closed with 0 published embeddings.
        let fresh = LongTermStore::new(dir.path().to_path_buf());
        assert!(fresh.index_existing().await.is_err());
        assert_eq!(fresh.indexed_record_count(), 0);
        assert!(!fresh.index_complete.load(Ordering::Acquire));

        // Restore valid `base-2.json` and confirm recovery.
        std::fs::write(&corrupt_path, &saved_base2).unwrap();
        assert_eq!(fresh.index_existing().await.unwrap(), 14);
    }

    #[tokio::test]
    async fn two_independent_store_instances_reconcile_appends_refresh_reads_and_reject_stale_compaction(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store_a = LongTermStore::new(dir.path().to_path_buf());
        let store_b = LongTermStore::new(dir.path().to_path_buf());

        // 1. Instance A seeds two records -> generation 2 (working_gen=1 pre-mutation, gen=2 on commit).
        let mut r1 = sample_record("alpha-1");
        r1.content.summary = "initial alpha architecture notes".to_string();
        let mut r2 = sample_record("alpha-2");
        r2.content.summary = "secondary alpha subsystem design".to_string();
        store_a.store(&[r1, r2]).await.unwrap();
        assert_eq!(store_a.on_disk_generation().unwrap(), 2);
        assert_eq!(store_a.synced_generation(), Some(2));

        // Instance B indexes generation 2 so both instances hold live in-memory indexes at gen 2.
        assert_eq!(store_b.index_existing().await.unwrap(), 2);
        assert_eq!(store_b.synced_generation(), Some(2));

        // 2. Instance A appends `alpha-3` -> advances on-disk generation to 4 while Instance B is stale at 2.
        let mut r3 = sample_record("alpha-3");
        r3.content.summary = "unique_sapphire_beacon added by instance A".to_string();
        store_a.append(&r3).await.unwrap();
        assert_eq!(store_a.on_disk_generation().unwrap(), 4);
        assert_eq!(store_b.synced_generation(), Some(2));

        // 3. Stale compaction from Instance B (still at generation 2) MUST fail closed with typed
        //    `GenerationConflictError` without clobbering `alpha-3` or deleting `alpha-1`/`alpha-2`!
        let mut stale_compacted = sample_record("stale-compacted");
        stale_compacted.content.summary = "stale compaction that must be rejected".to_string();
        let conflict_err = store_b
            .compact_records(
                &["alpha-1".to_string(), "alpha-2".to_string()],
                &[stale_compacted],
            )
            .await
            .expect_err("stale instance B compaction must fail closed on generation mismatch");
        let typed_conflict = conflict_err
            .downcast_ref::<GenerationConflictError>()
            .expect("expected typed GenerationConflictError");
        assert_eq!(typed_conflict.expected_generation, 2);
        assert_eq!(typed_conflict.on_disk_generation, 4);
        assert!(!dir.path().join("stale-compacted.json").exists());
        assert!(dir.path().join("alpha-1.json").exists());
        assert!(dir.path().join("alpha-2.json").exists());
        assert!(dir.path().join("alpha-3.json").exists());

        // 4. Read refresh on Instance B (`retrieve`) detects `on_disk_generation == 4` and reloads,
        //    returning `alpha-3` written by Instance A!
        let hits_b = store_b.retrieve("unique_sapphire_beacon", 1).await.unwrap();
        assert_eq!(hits_b[0].id, "alpha-3");
        assert_eq!(store_b.synced_generation(), Some(4));
        assert_eq!(store_b.indexed_record_count(), 3);

        // 5. Cross-instance append reconciliation: Instance A compacts `alpha-1`+`alpha-2` -> `alpha-12`
        //    (advancing to generation 6), and then Instance B (still at generation 4) appends `alpha-4`:
        //    Instance B reconciles generation 6 before appending `alpha-4`, advancing to generation 8
        //    without resurrecting `alpha-1`/`alpha-2` or dropping `alpha-12`!
        let mut merged_12 = sample_record("alpha-12");
        merged_12.content.summary = "merged_emerald_summary from instance A".to_string();
        store_a
            .compact_records(
                &["alpha-1".to_string(), "alpha-2".to_string()],
                &[merged_12],
            )
            .await
            .unwrap();
        assert_eq!(store_a.on_disk_generation().unwrap(), 6);

        let mut r4 = sample_record("alpha-4");
        r4.content.summary = "fresh_topaz_append from instance B".to_string();
        store_b.append(&r4).await.unwrap();
        assert_eq!(store_b.on_disk_generation().unwrap(), 8);
        assert_eq!(store_b.synced_generation(), Some(8));
        assert_eq!(
            store_b.indexed_record_count(),
            3,
            "instance B index must reflect reconciled [alpha-12, alpha-3, alpha-4]"
        );

        // Instance A read refresh also picks up generation 8 (`alpha-4`) automatically!
        let hits_a = store_a.retrieve("fresh_topaz_append", 1).await.unwrap();
        assert_eq!(hits_a[0].id, "alpha-4");
        assert_eq!(store_a.synced_generation(), Some(8));
    }

    #[tokio::test]
    async fn pre_mutation_marks_incomplete_before_disk_writes_and_latches_every_manifest_error_path(
    ) {
        use std::sync::atomic::AtomicUsize;

        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().to_path_buf();
        let store = Arc::new(LongTermStore::new(store_path.clone()));
        let manifest_path = store_path.join(STORE_MANIFEST_FILENAME);

        // Seed initial clean generation 1.
        store
            .store(&[sample_record("m-seed-1"), sample_record("m-seed-2")])
            .await
            .unwrap();
        assert!(!store.is_incomplete());
        assert!(!store.on_disk_manifest_incomplete().unwrap());

        // 1. Verify pre-mutation marking across `store`, `compact_records`, and `try_remove_records`:
        //    at the hook point BEFORE record `.json` files are written/unlinked, BOTH in-memory
        //    `is_incomplete()` AND persisted `.store_manifest.v1` must already be `incomplete = true`,
        //    and the target record file mutation has NOT occurred yet!
        let observed_pre_mutations = Arc::new(AtomicUsize::new(0));
        {
            let store_ref = Arc::clone(&store);
            let dir_ref = store_path.clone();
            let count_ref = Arc::clone(&observed_pre_mutations);
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                assert!(
                    store_ref.is_incomplete(),
                    "in-memory index must be marked incomplete BEFORE mutating record files"
                );
                let disk_m = read_on_disk_manifest_unlocked(&dir_ref).unwrap();
                assert!(
                    disk_m.incomplete,
                    "on-disk manifest must persist incomplete=true BEFORE mutating record files"
                );
                assert!(
                    !dir_ref.join("m-appended.json").exists(),
                    "record file must not exist yet when pre-mutation incomplete mark fires"
                );
                count_ref.fetch_add(1, Ordering::SeqCst);
            }));
        }
        store.append(&sample_record("m-appended")).await.unwrap();
        assert_eq!(observed_pre_mutations.load(Ordering::SeqCst), 1);
        assert!(
            !store.is_incomplete() && !store.on_disk_manifest_incomplete().unwrap(),
            "clean append + manifest commit must clear incomplete back to false"
        );

        // Pre-mutation check for `compact_records`: superseded `m-seed-1.json` still exists and
        // replacement `m-compacted.json` does not exist yet when `incomplete = true` is persisted.
        {
            let store_ref = Arc::clone(&store);
            let dir_ref = store_path.clone();
            let count_ref = Arc::clone(&observed_pre_mutations);
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                assert!(store_ref.is_incomplete());
                assert!(read_on_disk_manifest_unlocked(&dir_ref).unwrap().incomplete);
                assert!(dir_ref.join("m-seed-1.json").exists());
                assert!(!dir_ref.join("m-compacted.json").exists());
                count_ref.fetch_add(1, Ordering::SeqCst);
            }));
        }
        store
            .compact_records(
                &["m-seed-1".to_string(), "m-seed-2".to_string()],
                &[sample_record("m-compacted")],
            )
            .await
            .unwrap();
        assert_eq!(observed_pre_mutations.load(Ordering::SeqCst), 2);
        assert!(!store.is_incomplete() && !store.on_disk_manifest_incomplete().unwrap());

        // Pre-mutation check for `try_remove_records`: `m-appended.json` still exists when marked incomplete.
        {
            let store_ref = Arc::clone(&store);
            let dir_ref = store_path.clone();
            let count_ref = Arc::clone(&observed_pre_mutations);
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                assert!(store_ref.is_incomplete());
                assert!(read_on_disk_manifest_unlocked(&dir_ref).unwrap().incomplete);
                assert!(dir_ref.join("m-appended.json").exists());
                count_ref.fetch_add(1, Ordering::SeqCst);
            }));
        }
        assert_eq!(
            store
                .try_remove_records(&["m-appended".to_string()])
                .unwrap(),
            1
        );
        assert_eq!(observed_pre_mutations.load(Ordering::SeqCst), 3);
        assert!(!store.is_incomplete() && !store.on_disk_manifest_incomplete().unwrap());
        *store.after_pre_mutation_hook.lock().unwrap() = None;

        // 2. Post-record-write manifest commit failure: sabotage `.store_manifest.v1` with a
        //    symlink inside `after_pre_mutation_hook` so record write succeeds while final manifest
        //    commit fails — `store` MUST return `Err` and latch `is_incomplete() == true`!
        let symlink_target = dir.path().join("outside_manifest_target");
        std::fs::write(&symlink_target, b"{}").unwrap();
        let saved_manifest = std::fs::read(&manifest_path).unwrap();
        {
            let mp = manifest_path.clone();
            let st = symlink_target.clone();
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                let _ = std::fs::remove_file(&mp);
                std::os::unix::fs::symlink(&st, &mp).unwrap();
            }));
        }
        assert!(
            store
                .append(&sample_record("m-manifest-commit-fail"))
                .await
                .is_err(),
            "manifest commit failure after record write must fail store()"
        );
        assert!(
            store.is_incomplete(),
            "manifest commit failure must leave incomplete latched true"
        );
        *store.after_pre_mutation_hook.lock().unwrap() = None;

        // Restore valid manifest, reindex cleanly, and test corrupt/parse/schema/generation-mismatch
        // manifest error paths across read/retrieve/on_disk_generation/load_all/compact_records!
        std::fs::remove_file(&manifest_path).unwrap();
        std::fs::write(&manifest_path, &saved_manifest).unwrap();
        store.index_existing().await.unwrap();
        assert!(!store.is_incomplete());

        // 3a. Corrupt JSON manifest on `retrieve` (`needs_generation_refresh`) latches `is_incomplete() == true`.
        std::fs::write(&manifest_path, b"{corrupt-manifest").unwrap();
        assert!(store.retrieve("compacted", 1).await.is_err());
        assert!(
            store.is_incomplete(),
            "manifest parse error during retrieve refresh must latch incomplete = true"
        );

        // Restore, reindex, and verify `on_disk_generation` + `load_all` + `query_by_tag` also latch incomplete.
        std::fs::write(&manifest_path, &saved_manifest).unwrap();
        store.index_existing().await.unwrap();
        assert!(!store.is_incomplete());

        std::fs::write(&manifest_path, br#"{"schema_version":99,"generation":3}"#).unwrap();
        assert!(store.on_disk_generation().is_err());
        assert!(
            store.is_incomplete(),
            "unsupported manifest schema_version must latch incomplete = true"
        );

        std::fs::write(&manifest_path, &saved_manifest).unwrap();
        store.index_existing().await.unwrap();
        assert!(!store.is_incomplete());

        std::fs::write(&manifest_path, b"{truncated").unwrap();
        assert!(store.load_all().is_err());
        assert!(
            store.is_incomplete(),
            "manifest parse error during load_all must latch incomplete = true"
        );

        std::fs::write(&manifest_path, &saved_manifest).unwrap();
        store.index_existing().await.unwrap();
        assert!(!store.is_incomplete());

        // 3b. Generation mismatch on `compact_records` latches `is_incomplete() == true`.
        write_on_disk_manifest_unlocked(&store_path, 999, false).unwrap();
        let conflict = store
            .compact_records(&["m-compacted".to_string()], &[sample_record("m-stale")])
            .await
            .unwrap_err();
        assert!(conflict.downcast_ref::<GenerationConflictError>().is_some());
        assert!(
            store.is_incomplete(),
            "generation conflict on compact_records must latch incomplete = true"
        );
    }

    #[tokio::test]
    async fn audit14_pre_mutation_generation_bump_and_lock_ex_manifest_guard() {
        use std::sync::atomic::AtomicBool;

        struct MidEmbedManifestMutator {
            storage_dir: std::path::PathBuf,
            mutate_incomplete_same_gen: AtomicBool,
        }

        #[async_trait::async_trait]
        impl EmbeddingProvider for MidEmbedManifestMutator {
            async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
                if self.mutate_incomplete_same_gen.load(Ordering::Acquire) {
                    let cur = read_on_disk_manifest_unlocked(&self.storage_dir)?;
                    write_on_disk_manifest_unlocked(&self.storage_dir, cur.generation, true)?;
                }
                Ok(vec![1.0, 0.0, 0.0, 0.0])
            }

            async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
                let mut out = Vec::with_capacity(texts.len());
                for t in texts {
                    out.push(self.embed(t).await?);
                }
                Ok(out)
            }

            fn dimension(&self) -> usize {
                4
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().to_path_buf();
        let store = Arc::new(LongTermStore::new(store_path.clone()));

        // 1. Verify pre-mutation manifest write bumps generation immediately (+1 working_gen, +1 final)
        //    across `store`, `compact_records`, and `try_remove_records`.
        store
            .store(&[sample_record("g-1"), sample_record("g-2")])
            .await
            .unwrap();
        assert_eq!(store.on_disk_generation().unwrap(), 2);

        {
            let dir_ref = store_path.clone();
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                let m = read_on_disk_manifest_unlocked(&dir_ref).unwrap();
                assert_eq!(
                    m.generation, 3,
                    "store pre-mutation write must immediately bump generation 2 -> 3"
                );
                assert!(m.incomplete);
            }));
        }
        store.append(&sample_record("g-3")).await.unwrap();
        assert_eq!(store.on_disk_generation().unwrap(), 4);

        {
            let dir_ref = store_path.clone();
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                let m = read_on_disk_manifest_unlocked(&dir_ref).unwrap();
                assert_eq!(
                    m.generation, 5,
                    "compact_records pre-mutation write must immediately bump generation 4 -> 5"
                );
                assert!(m.incomplete);
            }));
        }
        store
            .compact_records(
                &["g-1".to_string(), "g-2".to_string()],
                &[sample_record("g-12")],
            )
            .await
            .unwrap();
        assert_eq!(store.on_disk_generation().unwrap(), 6);

        {
            let dir_ref = store_path.clone();
            *store.after_pre_mutation_hook.lock().unwrap() = Some(Box::new(move || {
                let m = read_on_disk_manifest_unlocked(&dir_ref).unwrap();
                assert_eq!(
                    m.generation, 7,
                    "try_remove_records pre-mutation write must immediately bump generation 6 -> 7"
                );
                assert!(m.incomplete);
            }));
        }
        assert_eq!(store.try_remove_records(&["g-3".to_string()]).unwrap(), 1);
        assert_eq!(store.on_disk_generation().unwrap(), 8);
        *store.after_pre_mutation_hook.lock().unwrap() = None;

        // 2. If `snapshot_manifest_incomplete` was `false` at snapshot start (meaning only LOCK_SH is
        //    acquired) and `m.incomplete` becomes `true` before commit, `index_existing` MUST NOT
        //    overwrite `.store_manifest.v1` and MUST NOT mark `index_complete = true`!
        let mutator = Arc::new(MidEmbedManifestMutator {
            storage_dir: store_path.clone(),
            mutate_incomplete_same_gen: AtomicBool::new(true),
        });
        let reader = LongTermStore::with_embedder(
            store_path.clone(),
            Arc::clone(&mutator) as Arc<dyn EmbeddingProvider>,
        );
        // On retry attempt 0, snapshot sees `(gen=8, incomplete=false)`, then mid-embed manifest flips
        // to `(gen=8, incomplete=true)` while keeping `mutate_incomplete_same_gen` active ONLY when
        // starting from `incomplete == false`: flip the atomic off inside the first check? Wait: if
        // `mutate_incomplete_same_gen` stays true on retry 1, retry 1 starts with `snapshot_manifest_incomplete == true`!
        // To test strictly the `snapshot_manifest_incomplete == false -> m.incomplete == true` guard across all retries,
        // have a second store reset `(gen + 1, false)` or cap via toggling:
        struct AlwaysFlipFromCleanEmbedder {
            storage_dir: std::path::PathBuf,
        }
        #[async_trait::async_trait]
        impl EmbeddingProvider for AlwaysFlipFromCleanEmbedder {
            async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
                let cur = read_on_disk_manifest_unlocked(&self.storage_dir)?;
                // Simulate a concurrent writer starting pre-mutation right after clean snapshot:
                write_on_disk_manifest_unlocked(
                    &self.storage_dir,
                    cur.generation.saturating_add(1),
                    true,
                )?;
                Ok(vec![1.0, 0.0, 0.0, 0.0])
            }
            async fn embed_batch(&self, _texts: &[String]) -> Result<Vec<Vec<f32>>> {
                Ok(vec![])
            }
            fn dimension(&self) -> usize {
                4
            }
        }

        // First test exact same-gen `false -> true` transition on a 1-shot basis:
        // On attempt 0: `snapshot_manifest_incomplete == false`; embedder flips `(8, false) -> (8, true)`
        // AND then on attempt 1 we verify `.store_manifest.v1` was NOT cleared to `false` during attempt 0's commit!
        let saw_preserved_incomplete_after_attempt0 = Arc::new(AtomicBool::new(false));
        struct ObserveAttempt0DidNotClear {
            storage_dir: std::path::PathBuf,
            calls: std::sync::atomic::AtomicUsize,
            saw_incomplete_on_retry: Arc<AtomicBool>,
        }
        #[async_trait::async_trait]
        impl EmbeddingProvider for ObserveAttempt0DidNotClear {
            async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    // Snapshot 0 started with `snapshot_manifest_incomplete == false` at gen 8.
                    write_on_disk_manifest_unlocked(&self.storage_dir, 8, true)?;
                } else if n == 1 {
                    // Attempt 1 runs ONLY if attempt 0 refused to commit AND left `incomplete == true` on disk!
                    let m = read_on_disk_manifest_unlocked(&self.storage_dir)?;
                    if m.incomplete && m.generation == 8 {
                        self.saw_incomplete_on_retry.store(true, Ordering::SeqCst);
                    }
                }
                Ok(vec![1.0, 0.0, 0.0, 0.0])
            }
            async fn embed_batch(&self, _texts: &[String]) -> Result<Vec<Vec<f32>>> {
                Ok(vec![])
            }
            fn dimension(&self) -> usize {
                4
            }
        }

        write_on_disk_manifest_unlocked(&store_path, 8, false).unwrap();
        let observer_store = LongTermStore::with_embedder(
            store_path.clone(),
            Arc::new(ObserveAttempt0DidNotClear {
                storage_dir: store_path.clone(),
                calls: std::sync::atomic::AtomicUsize::new(0),
                saw_incomplete_on_retry: Arc::clone(&saw_preserved_incomplete_after_attempt0),
            }),
        );
        // Attempt 0 sees `false -> true` under LOCK_SH, refuses to touch `.store_manifest.v1` or commit,
        // and retries as Attempt 1 with `snapshot_manifest_incomplete == true` (acquiring LOCK_EX!),
        // which observes the preserved `incomplete == true` and then cleanly recovers it under LOCK_EX.
        assert_eq!(observer_store.index_existing().await.unwrap(), 1);
        assert!(
            saw_preserved_incomplete_after_attempt0.load(Ordering::SeqCst),
            "attempt 0 under LOCK_SH (snapshot_manifest_incomplete=false) must NOT clear m.incomplete or commit"
        );
        assert!(!observer_store.is_incomplete());
        assert!(
            !read_on_disk_manifest_unlocked(&store_path)
                .unwrap()
                .incomplete
        );

        // And when contention persists across all retries, `index_existing` aborts with `is_incomplete() == true`
        // and leaves `.store_manifest.v1` marked `incomplete == true`.
        let contended_store = LongTermStore::with_embedder(
            store_path.clone(),
            Arc::new(AlwaysFlipFromCleanEmbedder {
                storage_dir: store_path.clone(),
            }),
        );
        assert!(contended_store.index_existing().await.is_err());
        assert!(contended_store.is_incomplete());
        assert!(
            read_on_disk_manifest_unlocked(&store_path)
                .unwrap()
                .incomplete
        );
        drop(reader);
    }

    #[tokio::test]
    async fn sm7_enforces_max_consolidated_records_retention_cap_atomically() {
        use crate::analysis::vector_store::MockEmbeddingProvider;

        let dir = tempfile::tempdir().unwrap();
        let store = LongTermStore::with_embedder(
            dir.path().to_path_buf(),
            Arc::new(MockEmbeddingProvider::new(16)),
        );
        assert_eq!(LongTermStore::MAX_CONSOLIDATED_RECORDS, 1_000);

        // 1. Seed 1,000 records (at exact default `MAX_CONSOLIDATED_RECORDS` cap) + append 5 more.
        let mut initial_batch = Vec::with_capacity(MAX_CONSOLIDATED_RECORDS);
        for idx in 0..MAX_CONSOLIDATED_RECORDS {
            let mut rec = sample_record(&format!("cap-{idx:04}"));
            rec.sequence_order = idx as u64;
            initial_batch.push(rec);
        }
        store.store(&initial_batch).await.unwrap();
        assert_eq!(store.indexed_record_count(), MAX_CONSOLIDATED_RECORDS);

        for extra in 0..5usize {
            let seq = MAX_CONSOLIDATED_RECORDS + extra;
            let mut rec = sample_record(&format!("cap-{seq:04}"));
            rec.sequence_order = seq as u64;
            store.append(&rec).await.unwrap();
        }

        // 2. Oldest 5 (`cap-0000`..`cap-0004`) are pruned atomically from BOTH disk and index,
        //    leaving strictly `MAX_CONSOLIDATED_RECORDS` (1,000) newest records (`cap-0005`..`cap-1004`).
        assert!(!store.is_incomplete());
        assert_eq!(store.indexed_record_count(), MAX_CONSOLIDATED_RECORDS);
        let disk_json_count = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
            .count();
        assert_eq!(disk_json_count, MAX_CONSOLIDATED_RECORDS);
        for pruned_idx in 0..5usize {
            assert!(
                !dir.path()
                    .join(format!("cap-{pruned_idx:04}.json"))
                    .exists(),
                "oldest record cap-{pruned_idx:04} must be pruned on disk"
            );
        }
        assert!(dir.path().join("cap-0005.json").exists());
        assert!(dir.path().join("cap-1004.json").exists());

        // Reloading a fresh instance indexes the exact 1,000 retained records cleanly.
        let reloaded = LongTermStore::with_embedder(
            dir.path().to_path_buf(),
            Arc::new(MockEmbeddingProvider::new(16)),
        );
        assert_eq!(
            reloaded.index_existing().await.unwrap(),
            MAX_CONSOLIDATED_RECORDS
        );
    }

    #[tokio::test]
    async fn p3_enforce_retention_cap_above_512_files_and_post_prune_stored_count() {
        use crate::analysis::vector_store::MockEmbeddingProvider;

        let dir = tempfile::tempdir().unwrap();
        let store = LongTermStore::with_embedder(
            dir.path().to_path_buf(),
            Arc::new(MockEmbeddingProvider::new(16)),
        );

        // 1. Seed 550 files (> MAX_LOADED_FILES = 512), where `load_all()` fails closed on truncation,
        //    and verify `enforce_retention_cap(200)` prunes all 350 oldest files directly!
        let mut big_batch = Vec::with_capacity(550);
        for idx in 0..550usize {
            let mut rec = sample_record(&format!("over512-{idx:04}"));
            rec.sequence_order = idx as u64;
            big_batch.push(rec);
        }
        let seed_res = store.store(&big_batch).await.unwrap();
        assert_eq!(seed_res.stored, 550);
        assert!(
            store.load_all().is_err(),
            "load_all() must fail closed above 512 files"
        );

        let pruned = store
            .enforce_retention_cap(200)
            .expect("enforce_retention_cap must work above 512 files");
        assert_eq!(pruned, 350);
        assert_eq!(store.indexed_record_count(), 200);
        let kept = store.load_all().expect("<=512 files now load cleanly");
        assert_eq!(kept.len(), 200);
        assert!(kept.iter().any(|r| r.id == "over512-0549"));
        assert!(!kept.iter().any(|r| r.id == "over512-0349"));

        // 2. When a `store()` batch exceeds `max_records`, `result.stored` reflects ONLY the
        //    records from that batch that survived retention pruning (not pre-prune writes).
        let capped_dir = tempfile::tempdir().unwrap();
        let capped_store = LongTermStore::with_embedder(
            capped_dir.path().to_path_buf(),
            Arc::new(MockEmbeddingProvider::new(16)),
        )
        .with_max_records(3);
        let mut batch_of_five = Vec::new();
        for idx in 0..5usize {
            let mut rec = sample_record(&format!("b-{idx}"));
            rec.sequence_order = idx as u64;
            batch_of_five.push(rec);
        }
        let capped_res = capped_store.store(&batch_of_five).await.unwrap();
        assert_eq!(
            capped_res.stored, 3,
            "stored count must reflect post-pruning survivors (3 of 5), got {}",
            capped_res.stored
        );
        assert_eq!(capped_store.indexed_record_count(), 3);
    }
}
