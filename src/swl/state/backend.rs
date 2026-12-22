//! State Backend Implementations
//!
//! Provides multiple storage backends for workflow state:
//! - FileBackend: Persistent JSON file storage
//! - MemoryBackend: In-memory storage (non-persistent)
//! - RedisBackend: Redis-based distributed storage (requires 'redis' feature)

use crate::errors::{Result, SelfwareError};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tracing::{debug, error};

/// Backend type configuration
#[derive(Debug, Clone)]
pub enum StateBackendType {
    /// File-based storage at the specified directory
    File { base_dir: PathBuf },
    /// In-memory storage (non-persistent)
    Memory,
    /// Redis-based storage
    #[cfg(feature = "redis")]
    Redis { url: String },
}

impl Default for StateBackendType {
    fn default() -> Self {
        StateBackendType::File {
            base_dir: Self::default_state_dir(),
        }
    }
}

impl StateBackendType {
    /// Get the default state directory (.selfware/state)
    pub fn default_state_dir() -> PathBuf {
        dirs::home_dir()
            .map(|h| h.join(".selfware").join("state"))
            .unwrap_or_else(|| PathBuf::from(".selfware/state"))
    }

    /// From string identifier
    pub fn parse_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "memory" => Some(StateBackendType::Memory),
            "file" => Some(StateBackendType::File {
                base_dir: Self::default_state_dir(),
            }),
            _ if s.starts_with("redis://") => {
                #[cfg(feature = "redis")]
                {
                    Some(StateBackendType::Redis { url: s.to_string() })
                }
                #[cfg(not(feature = "redis"))]
                {
                    None
                }
            }
            _ => None,
        }
    }
}

/// Trait for state storage backends
#[async_trait]
pub trait StateBackend: Send + Sync {
    /// Load state for a workflow
    async fn load(&self, workflow_name: &str) -> Result<HashMap<String, Value>>;

    /// Save state for a workflow
    async fn save(&self, workflow_name: &str, state: &HashMap<String, Value>) -> Result<()>;

    /// Delete state for a workflow
    async fn delete(&self, workflow_name: &str) -> Result<()>;

    /// Check if state exists for a workflow
    async fn exists(&self, workflow_name: &str) -> bool;

    /// List all workflows with saved state
    async fn list(&self) -> Result<Vec<String>>;
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct StoredWorkflowState {
    #[serde(rename = "__selfware_workflow_name")]
    workflow_name: String,
    #[serde(rename = "__selfware_state")]
    state: HashMap<String, Value>,
}

/// File-based state backend
pub struct FileBackend {
    /// Base directory for state files
    base_dir: PathBuf,
}

impl FileBackend {
    /// Create a new file backend with the specified base directory
    pub fn new(base_dir: PathBuf) -> Result<Self> {
        // Ensure the directory exists and is a private non-symlink directory
        crate::session::checkpoint::ensure_private_checkpoint_dir(&base_dir).map_err(|e| {
            SelfwareError::Internal(format!(
                "Failed to create state directory '{}': {}",
                base_dir.display(),
                e
            ))
        })?;

        Ok(Self { base_dir })
    }

    fn validate_workflow_name(workflow_name: &str) -> Result<()> {
        if workflow_name.trim().is_empty() || workflow_name.contains('\0') {
            return Err(SelfwareError::Internal(
                "Workflow name cannot be empty, whitespace-only, or contain NUL bytes".to_string(),
            ));
        }
        Ok(())
    }

    fn has_hex16_suffix(s: &str) -> bool {
        if s.len() < 17 {
            return false;
        }
        let bytes = s.as_bytes();
        if bytes[bytes.len() - 17] != b'-' {
            return false;
        }
        bytes[bytes.len() - 16..]
            .iter()
            .all(|b| b.is_ascii_hexdigit())
    }

    /// True only for simple lowercase ASCII identifiers (`[a-z0-9_-]{1,64}`) that
    /// cannot collide with `{safe_prefix}-{sha256_16}` hashed filenames or
    /// case-insensitive filesystem aliases.
    fn is_canonical_unhashed_name(workflow_name: &str) -> bool {
        !workflow_name.is_empty()
            && workflow_name.len() <= 64
            && workflow_name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            && !Self::has_hex16_suffix(workflow_name)
    }

    /// Get the deterministic collision-free file path for a workflow.
    fn state_file_path(&self, workflow_name: &str) -> PathBuf {
        if Self::is_canonical_unhashed_name(workflow_name) {
            return self.base_dir.join(format!("{workflow_name}.json"));
        }

        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(workflow_name.as_bytes());
        let digest = hasher.finalize();
        let sha256_16 = format!(
            "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]
        );

        let sanitized: String = workflow_name
            .replace("..", "_")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let trimmed = sanitized.trim_matches(|c| c == '_' || c == '-');
        let safe_prefix: String = if trimmed.is_empty() {
            "workflow".to_string()
        } else {
            trimmed.chars().take(64).collect()
        };
        self.base_dir
            .join(format!("{safe_prefix}-{sha256_16}.json"))
    }

    fn checked_state_file_path(&self, workflow_name: &str) -> Result<PathBuf> {
        Self::validate_workflow_name(workflow_name)?;
        Ok(self.state_file_path(workflow_name))
    }
}

#[async_trait]
impl StateBackend for FileBackend {
    async fn load(&self, workflow_name: &str) -> Result<HashMap<String, Value>> {
        let path = self.checked_state_file_path(workflow_name)?;

        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                debug!("No existing state file for workflow: {}", workflow_name);
                return Ok(HashMap::new());
            }
            Err(e) => {
                return Err(SelfwareError::Internal(format!(
                    "Failed to inspect state file '{}': {}",
                    path.display(),
                    e
                )));
            }
            Ok(_) => {}
        }

        let content =
            crate::session::checkpoint::read_regular_checkpoint_file(&path, "workflow state file")
                .map_err(|e| {
                    SelfwareError::Internal(format!(
                        "Failed to read state file '{}': {}",
                        path.display(),
                        e
                    ))
                })?;

        let stored: StoredWorkflowState = serde_json::from_str(&content).map_err(|e| {
            SelfwareError::Internal(format!(
                "Failed to parse state file '{}': {}",
                path.display(),
                e
            ))
        })?;

        if stored.workflow_name != workflow_name {
            return Err(SelfwareError::Internal(format!(
                "State file '{}' belongs to workflow '{}', not requested workflow '{}'",
                path.display(),
                stored.workflow_name,
                workflow_name
            )));
        }

        debug!(
            "Loaded state for '{}' from {}",
            workflow_name,
            path.display()
        );
        Ok(stored.state)
    }

    async fn save(&self, workflow_name: &str, state: &HashMap<String, Value>) -> Result<()> {
        let path = self.checked_state_file_path(workflow_name)?;

        let envelope = StoredWorkflowState {
            workflow_name: workflow_name.to_string(),
            state: state.clone(),
        };
        let content = serde_json::to_string_pretty(&envelope)
            .map_err(|e| SelfwareError::Internal(format!("Failed to serialize state: {}", e)))?;

        crate::session::checkpoint::write_bytes_atomically(&path, content.as_bytes(), 0o600)
            .map_err(|e| {
                SelfwareError::Internal(format!(
                    "Failed to atomically write state file '{}': {}",
                    path.display(),
                    e
                ))
            })?;

        debug!("Saved state for '{}' to {}", workflow_name, path.display());
        Ok(())
    }

    async fn delete(&self, workflow_name: &str) -> Result<()> {
        let path = self.checked_state_file_path(workflow_name)?;

        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(SelfwareError::Internal(format!(
                    "Failed to inspect state file '{}': {}",
                    path.display(),
                    e
                )));
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
                return Err(SelfwareError::Internal(format!(
                    "Refusing to delete state file that is a symlink or non-regular file: '{}'",
                    path.display()
                )));
            }
            Ok(_) => {}
        }

        if let Ok(content) =
            crate::session::checkpoint::read_regular_checkpoint_file(&path, "workflow state file")
        {
            if let Ok(stored) = serde_json::from_str::<StoredWorkflowState>(&content) {
                if stored.workflow_name != workflow_name {
                    return Err(SelfwareError::Internal(format!(
                        "Refusing to delete state file '{}': stored workflow '{}' does not match '{}'",
                        path.display(),
                        stored.workflow_name,
                        workflow_name
                    )));
                }
            }
        }

        tokio::fs::remove_file(&path).await.map_err(|e| {
            SelfwareError::Internal(format!(
                "Failed to delete state file '{}': {}",
                path.display(),
                e
            ))
        })?;
        debug!(
            "Deleted state for '{}' from {}",
            workflow_name,
            path.display()
        );

        Ok(())
    }

    async fn exists(&self, workflow_name: &str) -> bool {
        let Ok(path) = self.checked_state_file_path(workflow_name) else {
            return false;
        };
        let is_regular = std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file() && !m.file_type().is_symlink())
            .unwrap_or(false);
        if !is_regular {
            return false;
        }
        crate::session::checkpoint::read_regular_checkpoint_file(&path, "workflow state file")
            .ok()
            .and_then(|c| serde_json::from_str::<StoredWorkflowState>(&c).ok())
            .is_some_and(|stored| stored.workflow_name == workflow_name)
    }

    async fn list(&self) -> Result<Vec<String>> {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&self.base_dir).map_err(
            |e| {
                SelfwareError::Internal(format!(
                    "Invalid state directory '{}': {}",
                    self.base_dir.display(),
                    e
                ))
            },
        )?;

        let mut entries = tokio::fs::read_dir(&self.base_dir).await.map_err(|e| {
            SelfwareError::Internal(format!(
                "Failed to read state directory '{}': {}",
                self.base_dir.display(),
                e
            ))
        })?;

        let mut workflows = Vec::new();

        while let Some(entry) = entries.next_entry().await.map_err(|e| {
            SelfwareError::Internal(format!("Failed to read directory entry: {}", e))
        })? {
            let path = entry.path();
            let ft = entry.file_type().await.map_err(|e| {
                SelfwareError::Internal(format!(
                    "Failed to inspect state directory entry '{}': {}",
                    path.display(),
                    e
                ))
            })?;
            let is_json = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
            if !is_json {
                continue;
            }
            if ft.is_symlink() || !ft.is_file() {
                return Err(SelfwareError::Internal(format!(
                    "Refusing symlink or non-regular workflow state file '{}'",
                    path.display()
                )));
            }

            let content = crate::session::checkpoint::read_regular_checkpoint_file(
                &path,
                "workflow state file",
            )
            .map_err(|e| {
                SelfwareError::Internal(format!(
                    "Failed to read workflow state file '{}': {}",
                    path.display(),
                    e
                ))
            })?;
            let stored: StoredWorkflowState = serde_json::from_str(&content).map_err(|e| {
                SelfwareError::Internal(format!(
                    "Corrupt workflow state file '{}': {}",
                    path.display(),
                    e
                ))
            })?;
            Self::validate_workflow_name(&stored.workflow_name).map_err(|_| {
                SelfwareError::Internal(format!(
                    "Corrupt workflow state file '{}': invalid empty or NUL workflow name",
                    path.display()
                ))
            })?;
            let expected_path = self.state_file_path(&stored.workflow_name);
            if expected_path != path {
                return Err(SelfwareError::Internal(format!(
                    "Corrupt workflow state file '{}': stored workflow '{}' does not match filename (expected '{}')",
                    path.display(),
                    stored.workflow_name,
                    expected_path.display()
                )));
            }
            workflows.push(stored.workflow_name);
        }

        Ok(workflows)
    }
}

/// In-memory state backend (non-persistent)
pub struct MemoryBackend {
    /// Storage for all workflow states
    storage: std::sync::Mutex<HashMap<String, HashMap<String, Value>>>,
}

impl MemoryBackend {
    /// Create a new memory backend
    pub fn new() -> Self {
        Self {
            storage: std::sync::Mutex::new(HashMap::new()),
        }
    }
}

impl Default for MemoryBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl StateBackend for MemoryBackend {
    async fn load(&self, workflow_name: &str) -> Result<HashMap<String, Value>> {
        let storage = self
            .storage
            .lock()
            .map_err(|_| SelfwareError::Internal("Memory backend lock poisoned".to_string()))?;

        Ok(storage.get(workflow_name).cloned().unwrap_or_default())
    }

    async fn save(&self, workflow_name: &str, state: &HashMap<String, Value>) -> Result<()> {
        let mut storage = self
            .storage
            .lock()
            .map_err(|_| SelfwareError::Internal("Memory backend lock poisoned".to_string()))?;

        storage.insert(workflow_name.to_string(), state.clone());
        debug!("Saved state for '{}' to memory", workflow_name);
        Ok(())
    }

    async fn delete(&self, workflow_name: &str) -> Result<()> {
        let mut storage = self
            .storage
            .lock()
            .map_err(|_| SelfwareError::Internal("Memory backend lock poisoned".to_string()))?;

        storage.remove(workflow_name);
        debug!("Deleted state for '{}' from memory", workflow_name);
        Ok(())
    }

    async fn exists(&self, workflow_name: &str) -> bool {
        let storage = match self.storage.lock() {
            Ok(s) => s,
            Err(_) => return false,
        };

        storage.contains_key(workflow_name)
    }

    async fn list(&self) -> Result<Vec<String>> {
        let storage = self
            .storage
            .lock()
            .map_err(|_| SelfwareError::Internal("Memory backend lock poisoned".to_string()))?;

        Ok(storage.keys().cloned().collect())
    }
}

/// Redis-based state backend (requires 'redis' feature)
#[cfg(feature = "redis")]
pub struct RedisBackend {
    /// Redis client
    client: redis::aio::MultiplexedConnection,
    /// Key prefix for this backend
    key_prefix: String,
}

#[cfg(feature = "redis")]
impl RedisBackend {
    /// Create a new Redis backend
    pub async fn new(url: &str, key_prefix: &str) -> Result<Self> {
        let client = redis::Client::open(url)
            .map_err(|e| SelfwareError::Internal(format!("Failed to connect to Redis: {}", e)))?;

        let conn = client
            .get_multiplexed_tokio_connection()
            .await
            .map_err(|e| {
                SelfwareError::Internal(format!("Failed to get Redis connection: {}", e))
            })?;

        Ok(Self {
            client: conn,
            key_prefix: format!("swl:state:{}", key_prefix),
        })
    }

    /// Get the full key for a workflow
    fn full_key(&self, workflow_name: &str) -> String {
        format!("{}:{}", self.key_prefix, workflow_name)
    }
}

#[cfg(feature = "redis")]
#[async_trait]
impl StateBackend for RedisBackend {
    async fn load(&self, workflow_name: &str) -> Result<HashMap<String, Value>> {
        let key = self.full_key(workflow_name);
        let mut conn = self.client.clone();

        let data: Option<String> = redis::cmd("GET")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .map_err(|e| SelfwareError::Internal(format!("Redis GET failed: {}", e)))?;

        match data {
            Some(json) => {
                let state: HashMap<String, Value> = serde_json::from_str(&json).map_err(|e| {
                    SelfwareError::Internal(format!("Failed to parse Redis state: {}", e))
                })?;
                Ok(state)
            }
            None => Ok(HashMap::new()),
        }
    }

    async fn save(&self, workflow_name: &str, state: &HashMap<String, Value>) -> Result<()> {
        let key = self.full_key(workflow_name);
        let mut conn = self.client.clone();

        let json = serde_json::to_string(state)
            .map_err(|e| SelfwareError::Internal(format!("Failed to serialize state: {}", e)))?;

        redis::cmd("SET")
            .arg(&key)
            .arg(&json)
            .query_async::<()>(&mut conn)
            .await
            .map_err(|e| SelfwareError::Internal(format!("Redis SET failed: {}", e)))?;

        debug!("Saved state for '{}' to Redis", workflow_name);
        Ok(())
    }

    async fn delete(&self, workflow_name: &str) -> Result<()> {
        let key = self.full_key(workflow_name);
        let mut conn = self.client.clone();

        redis::cmd("DEL")
            .arg(&key)
            .query_async::<()>(&mut conn)
            .await
            .map_err(|e| SelfwareError::Internal(format!("Redis DEL failed: {}", e)))?;

        debug!("Deleted state for '{}' from Redis", workflow_name);
        Ok(())
    }

    async fn exists(&self, workflow_name: &str) -> bool {
        let key = self.full_key(workflow_name);
        let mut conn = self.client.clone();

        let exists: bool = redis::cmd("EXISTS")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0)
            > 0;

        exists
    }

    async fn list(&self) -> Result<Vec<String>> {
        let pattern = format!("{}:*", self.key_prefix);
        let mut conn = self.client.clone();

        let keys: Vec<String> = redis::cmd("KEYS")
            .arg(&pattern)
            .query_async(&mut conn)
            .await
            .map_err(|e| SelfwareError::Internal(format!("Redis KEYS failed: {}", e)))?;

        let workflows: Vec<String> = keys
            .into_iter()
            .filter_map(|k| {
                k.strip_prefix(&format!("{}:", self.key_prefix))
                    .map(|s| s.to_string())
            })
            .collect();

        Ok(workflows)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/state/backend/backend_test.rs"]
mod tests;

#[cfg(test)]
mod collision_regression_tests {
    use super::*;

    #[tokio::test]
    async fn file_backend_prevents_name_collisions_rejects_blank_names_and_verifies_stored_name() {
        let temp_dir = tempfile::tempdir().unwrap();
        let backend = FileBackend::new(temp_dir.path().to_path_buf()).unwrap();

        // 1. Empty, whitespace-only, and NUL workflow names are rejected fail-closed.
        let sample = HashMap::from([("k".to_string(), serde_json::json!("v"))]);
        for bad_name in ["", "   ", "\t\n", "bad\0name"] {
            assert!(
                backend.save(bad_name, &sample).await.is_err(),
                "save must reject invalid workflow name {bad_name:?}"
            );
            assert!(
                backend.load(bad_name).await.is_err(),
                "load must reject invalid workflow name {bad_name:?}"
            );
            assert!(
                backend.delete(bad_name).await.is_err(),
                "delete must reject invalid workflow name {bad_name:?}"
            );
            assert!(!backend.exists(bad_name).await);
        }

        // 2. Formerly-colliding workflow pairs map to distinct files and preserve isolated state.
        let pairs = [
            ("foo bar", "foo_bar"),
            (".", "!!!"),
            ("a/b", "a_b"),
            ("Foo_Bar", "foo_bar"),
        ];
        for (idx, (left, right)) in pairs.iter().enumerate() {
            let left_path = backend.state_file_path(left);
            let right_path = backend.state_file_path(right);
            assert_ne!(
                left_path, right_path,
                "distinct workflow names {left:?} and {right:?} must not share a file path"
            );

            let left_state = HashMap::from([(
                "owner".to_string(),
                serde_json::json!(format!("L{idx}:{left}")),
            )]);
            let right_state = HashMap::from([(
                "owner".to_string(),
                serde_json::json!(format!("R{idx}:{right}")),
            )]);
            backend.save(left, &left_state).await.unwrap();
            backend.save(right, &right_state).await.unwrap();

            assert_eq!(backend.load(left).await.unwrap(), left_state);
            assert_eq!(backend.load(right).await.unwrap(), right_state);
        }

        // Crafted name matching `"foo bar"`'s `{safe_prefix}-{sha256_16}` stem must also get its own hashed path.
        let foo_space_stem = backend
            .state_file_path("foo bar")
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_ne!(
            backend.state_file_path(&foo_space_stem),
            backend.state_file_path("foo bar"),
            "crafted hex-suffixed workflow name must not collide with hashed path"
        );

        let listed = backend.list().await.unwrap();
        for expected in ["foo bar", "foo_bar", ".", "!!!", "a/b", "a_b", "Foo_Bar"] {
            assert!(
                listed.contains(&expected.to_string()),
                "list() must report exact raw workflow_name {expected:?}, got {listed:?}"
            );
        }

        // 3. `load` fails closed if on-disk state file carries a mismatched `workflow_name`.
        let target_path = backend.state_file_path("victim_wf");
        let forged = serde_json::json!({
            "__selfware_workflow_name": "other_wf",
            "__selfware_state": { "secret": "wrong" }
        });
        std::fs::write(&target_path, serde_json::to_string_pretty(&forged).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(
            !backend.exists("victim_wf").await,
            "exists() must return false when stored workflow_name mismatches"
        );
        let err = backend
            .load("victim_wf")
            .await
            .expect_err("load must fail closed on workflow_name mismatch");
        assert!(
            err.to_string().contains("other_wf") && err.to_string().contains("victim_wf"),
            "unexpected mismatch error: {err}"
        );
        // `list()` also fails closed on the forged state file rather than reporting `"other_wf"`.
        let list_err = backend
            .list()
            .await
            .expect_err("list() must fail closed on forged/mismatched state file");
        assert!(
            list_err.to_string().contains("victim_wf.json"),
            "unexpected list mismatch error: {list_err}"
        );
    }

    #[tokio::test]
    async fn file_backend_list_fails_closed_on_corrupt_blank_name_and_symlink_state_files() {
        let temp_dir = tempfile::tempdir().unwrap();
        let backend = FileBackend::new(temp_dir.path().to_path_buf()).unwrap();

        let valid_state = HashMap::from([("step".to_string(), serde_json::json!(1))]);
        backend.save("healthy_wf", &valid_state).await.unwrap();

        // Non-`.json` atomic scratch files (e.g. `.tmp`) are ignored by `list()`.
        let scratch_tmp = temp_dir.path().join("healthy_wf.json.tmp");
        std::fs::write(&scratch_tmp, "in-flight atomic temp").unwrap();
        assert_eq!(
            backend.list().await.unwrap(),
            vec!["healthy_wf".to_string()]
        );

        // 1. Corrupt `.json` state file in `base_dir` causes `list()` to fail closed with `Err`
        //    (never an empty `Ok(vec![])` or partial `Ok(vec!["healthy_wf"])`).
        let corrupt_path = temp_dir.path().join("corrupt_wf.json");
        std::fs::write(&corrupt_path, "{not-valid-json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&corrupt_path, std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
        let corrupt_err = backend
            .list()
            .await
            .expect_err("corrupt .json state file must fail list() closed");
        assert!(
            corrupt_err
                .to_string()
                .contains("Corrupt workflow state file")
                && corrupt_err.to_string().contains("corrupt_wf.json"),
            "unexpected corrupt list error: {corrupt_err}"
        );
        std::fs::remove_file(&corrupt_path).unwrap();

        // 2. `.json` state file with blank `__selfware_workflow_name` also fails closed.
        let blank_name_path = temp_dir.path().join("blank_wf.json");
        std::fs::write(
            &blank_name_path,
            r#"{"__selfware_workflow_name":"   ","__selfware_state":{}}"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&blank_name_path, std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
        let blank_err = backend
            .list()
            .await
            .expect_err("blank __selfware_workflow_name must fail list() closed");
        assert!(
            blank_err.to_string().contains("blank_wf.json"),
            "unexpected blank-name list error: {blank_err}"
        );
        std::fs::remove_file(&blank_name_path).unwrap();

        // 3. Symlinked `.json` state file in `base_dir` also fails closed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = temp_dir.path().join("outside_target.txt");
            std::fs::write(&outside, "{}").unwrap();
            let sym_json = temp_dir.path().join("planted_link.json");
            symlink(&outside, &sym_json).unwrap();
            let sym_err = backend
                .list()
                .await
                .expect_err("symlinked .json state file must fail list() closed");
            assert!(
                sym_err.to_string().contains("Refusing symlink")
                    && sym_err.to_string().contains("planted_link.json"),
                "unexpected symlink list error: {sym_err}"
            );
            std::fs::remove_file(&sym_json).unwrap();
        }

        // Removing corrupt/symlink entries restores clean listing.
        assert_eq!(
            backend.list().await.unwrap(),
            vec!["healthy_wf".to_string()]
        );
    }
}
