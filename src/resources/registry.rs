//! The persisted resource registry.
//!
//! One JSON file (`~/.selfware/state/resources.json`, overridable with
//! `SELFWARE_RESOURCES_FILE`; `off` keeps it in memory) shared by every
//! selfware process on the machine. Writes are read-merge-write under an
//! advisory file lock and land via temp file + rename, so a crash never
//! leaves a torn file and two sessions never drop each other's entries: an
//! entry is written back from memory only if this process created or changed
//! it, otherwise the on-disk version wins.
//!
//! Every state change is a [`ResourceEvent`] checked by
//! [`ResourceMachine`] ([`ResourceRegistry::transition`]): an accepted one is
//! appended to the lifecycle event log (`entity: resource`, owner = the task,
//! with the cause), a refused one is a typed [`TransitionError`] that is
//! logged and changes nothing. Entering `leaked` raises
//! [`Effect::LeakAlarm`], surfaced here as a warning.

use super::context::{current_owner, session_id};
use super::{Resource, ResourceHandle, ResourceKind, ResourceState, TaskId};
use crate::lifecycle::{
    Effect, EventLog, InvalidTransition, Machine, ResourceEvent, ResourceMachine, Tracked,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Released entries older than this are pruned on write.
const RELEASED_RETENTION_DAYS: i64 = 7;

/// A selfware process that owned resources. Liveness is checked against the
/// OS start time so a reused pid never makes a dead session look alive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub id: String,
    pub pid: u32,
    #[serde(default)]
    pub start_time: Option<u64>,
    pub started_at: DateTime<Utc>,
}

impl SessionRecord {
    /// The record for this process.
    pub fn current() -> Self {
        let pid = std::process::id();
        Self {
            id: session_id().to_string(),
            pid,
            start_time: super::driver::process_start_time(pid),
            started_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegistryFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub sessions: Vec<SessionRecord>,
    #[serde(default)]
    pub resources: Vec<Resource>,
}

/// A registry state change that did not happen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransitionError {
    /// No resource with this id is in the registry.
    #[error("resource {0} is not in the registry")]
    NotFound(String),
    /// The resource lifecycle refuses the event in the current state.
    #[error("resource {id}: {source}")]
    Invalid {
        /// The resource.
        id: String,
        /// The refusal.
        #[source]
        source: InvalidTransition,
    },
    /// Persisting the registry file failed; in-memory state and lifecycle log
    /// were rolled back.
    #[error("resource {id}: failed to persist registry: {message}")]
    Persist {
        /// The resource.
        id: String,
        /// Underlying persistence error details.
        message: String,
    },
}

/// What a spawn site knows about the resource it just started.
#[derive(Debug, Clone)]
pub struct NewResource {
    pub kind: ResourceKind,
    pub handle: ResourceHandle,
    pub label: String,
    pub keep: bool,
    pub state: ResourceState,
}

impl NewResource {
    pub fn new(kind: ResourceKind, handle: ResourceHandle, label: impl Into<String>) -> Self {
        Self {
            kind,
            handle,
            label: label.into(),
            keep: false,
            state: ResourceState::Live,
        }
    }

    pub fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    file: RegistryFile,
    /// Resource ids this process created or changed.
    touched: HashSet<String>,
    session_recorded: bool,
}

/// The resource registry (see the module docs).
pub struct ResourceRegistry {
    path: Option<PathBuf>,
    session: SessionRecord,
    events: EventLog,
    inner: Mutex<Inner>,
}

impl ResourceRegistry {
    /// A registry that is never written to disk.
    pub fn in_memory() -> Self {
        Self::build(None, SessionRecord::current())
    }

    /// A registry persisted at `path`.
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self::build(Some(path.into()), SessionRecord::current())
    }

    /// A registry persisted at `path` acting as `session` (tests simulate
    /// several sessions sharing one file this way).
    pub fn at_path_as(path: impl Into<PathBuf>, session: SessionRecord) -> Self {
        Self::build(Some(path.into()), session)
    }

    /// In-memory registry acting as `session`.
    pub fn in_memory_as(session: SessionRecord) -> Self {
        Self::build(None, session)
    }

    fn build(path: Option<PathBuf>, session: SessionRecord) -> Self {
        Self {
            path,
            session,
            events: EventLog::disabled(),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Record every transition to `log` (the constructors above record
    /// nothing; [`ResourceRegistry::global`] uses the default event log).
    pub fn with_event_log(mut self, log: EventLog) -> Self {
        self.events = log;
        self
    }

    /// The event log transitions are recorded to.
    pub fn event_log(&self) -> &EventLog {
        &self.events
    }

    /// The process-wide registry, recording to the default lifecycle event
    /// log. Unit tests get an in-memory one so they never write under the
    /// real home directory (their event log is a per-process temp file).
    pub fn global() -> &'static ResourceRegistry {
        static GLOBAL: OnceLock<ResourceRegistry> = OnceLock::new();
        GLOBAL.get_or_init(|| {
            match default_path() {
                Some(path) if !cfg!(test) => ResourceRegistry::at_path(path),
                _ => ResourceRegistry::in_memory(),
            }
            .with_event_log(EventLog::default_location())
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn session(&self) -> &SessionRecord {
        &self.session
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !inner.loaded {
            inner.loaded = true;
            if let Some(path) = &self.path {
                inner.file = read_file(path);
            }
        }
        inner
    }

    /// Register a resource owned by the current task (see
    /// [`super::context::current_owner`]). Returns its registry id once
    /// durably persisted (or recorded in memory for [`Self::in_memory`]).
    pub fn register(&self, new: NewResource) -> Result<String> {
        let (task, agent) = current_owner();
        self.register_owned(new, task, agent)
    }

    /// Register a resource with an explicit owner, propagating any persistence
    /// failure and rolling back the in-memory entry if the registry file write
    /// fails.
    pub fn register_owned(
        &self,
        new: NewResource,
        task: TaskId,
        agent: Option<String>,
    ) -> Result<String> {
        let now = Utc::now();
        let id = format!("res-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let resource = Resource {
            id: id.clone(),
            kind: new.kind,
            owner_task: task,
            owner_agent: agent,
            session: self.session.id.clone(),
            created_at: now,
            updated_at: now,
            state: new.state,
            handle: new.handle,
            keep: new.keep,
            label: new.label,
            note: None,
        };
        let created_msg = format!("registered: {} {}", resource.kind, resource.describe());
        let owner_for_event = resource.owner_task.clone();
        let init_state = resource.state;

        {
            let mut inner = self.lock();
            let prev_session_recorded = inner.session_recorded;
            let prev_sessions = (!prev_session_recorded).then(|| inner.file.sessions.clone());
            if !inner.session_recorded {
                inner.session_recorded = true;
                let session = self.session.clone();
                inner.file.sessions.retain(|s| s.id != session.id);
                inner.file.sessions.push(session);
            }
            inner.touched.insert(id.clone());
            inner.file.resources.push(resource);
            if let Err(err) = self.persist(&mut inner) {
                inner.file.resources.retain(|r| r.id != id);
                inner.touched.remove(&id);
                if let Some(sessions) = prev_sessions {
                    inner.session_recorded = prev_session_recorded;
                    inner.file.sessions = sessions;
                }
                return Err(err);
            }
        }

        Tracked::<ResourceMachine>::new(&id, init_state, self.events.clone())
            .with_owner(&owner_for_event)
            .record_created(&created_msg);
        Ok(id)
    }

    /// Adopt an externally discovered resource (e.g. a labelled container
    /// found by the reaper) so its drain outcome is recorded.
    ///
    /// Propagates any persistence failure and rolls back the in-memory entry
    /// (without emitting a lifecycle event) if the registry file write fails.
    pub fn adopt(&self, resource: Resource) -> Result<()> {
        let id = resource.id.clone();
        let init_state = resource.state;
        let owner_for_event = resource.owner_task.clone();
        let adopted_msg = format!(
            "adopted by the reaper: {} {} found by label",
            resource.kind,
            resource.describe()
        );

        {
            let mut inner = self.lock();
            let prev_resources = inner.file.resources.clone();
            let prev_touched = inner.touched.contains(&id);
            inner.touched.insert(id.clone());
            inner.file.resources.retain(|r| r.id != id);
            inner.file.resources.push(resource);
            if let Err(err) = self.persist(&mut inner) {
                inner.file.resources = prev_resources;
                if !prev_touched {
                    inner.touched.remove(&id);
                }
                return Err(err);
            }
        }

        Tracked::<ResourceMachine>::new(&id, init_state, self.events.clone())
            .with_owner(&owner_for_event)
            .record_created(&adopted_msg);
        Ok(())
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Resource)) -> bool {
        let mut inner = self.lock();
        let Some(idx) = inner.file.resources.iter().position(|r| r.id == id) else {
            return false;
        };
        let prev_resource = inner.file.resources[idx].clone();
        let prev_touched = inner.touched.contains(id);
        f(&mut inner.file.resources[idx]);
        inner.file.resources[idx].updated_at = Utc::now();
        inner.touched.insert(id.to_string());
        if self.persist(&mut inner).is_err() {
            inner.file.resources[idx] = prev_resource;
            if !prev_touched {
                inner.touched.remove(id);
            }
            return false;
        }
        true
    }

    /// Apply `event` to resource `id` through [`ResourceMachine`]. On success
    /// the state changes, `note` replaces the resource's note, the registry is
    /// durably persisted, the transition is appended to the event log with
    /// `cause`, and the effects of entering the new state are returned (a
    /// `leaked` resource raises [`Effect::LeakAlarm`], logged here as a
    /// warning). A refused event or persistence failure is a typed error,
    /// logged, and leaves both memory and the lifecycle event log unchanged.
    pub fn transition(
        &self,
        id: &str,
        event: ResourceEvent,
        cause: &str,
        note: Option<String>,
    ) -> Result<Vec<Effect>, TransitionError> {
        let mut inner = self.lock();
        let Some(idx) = inner.file.resources.iter().position(|r| r.id == id) else {
            tracing::warn!("resource registry: {event:?} for unknown resource {id} ignored");
            return Err(TransitionError::NotFound(id.to_string()));
        };
        let prev_state = inner.file.resources[idx].state;
        let next_state = match ResourceMachine::next(&prev_state, &event) {
            Ok(next) => next,
            Err(source) => {
                let err = TransitionError::Invalid {
                    id: id.to_string(),
                    source,
                };
                tracing::warn!("resource registry: {err} ({cause})");
                return Err(err);
            }
        };

        let prev_resource = inner.file.resources[idx].clone();
        let prev_touched = inner.touched.contains(id);
        let owner_for_event = prev_resource.owner_task.clone();
        let kind_for_alarm = prev_resource.kind;
        let desc_for_alarm = prev_resource.describe();

        inner.file.resources[idx].state = next_state;
        inner.file.resources[idx].note = note.clone();
        inner.file.resources[idx].updated_at = Utc::now();
        inner.touched.insert(id.to_string());

        if let Err(err) = self.persist(&mut inner) {
            inner.file.resources[idx] = prev_resource;
            if !prev_touched {
                inner.touched.remove(id);
            }
            return Err(TransitionError::Persist {
                id: id.to_string(),
                message: format!("{err:#}"),
            });
        }

        let mut tracked = Tracked::<ResourceMachine>::new(id, prev_state, self.events.clone())
            .with_owner(&owner_for_event);
        let effects = tracked
            .apply(event, cause)
            .map_err(|source| TransitionError::Invalid {
                id: id.to_string(),
                source,
            })?;
        if effects.contains(&Effect::LeakAlarm) {
            tracing::warn!(
                "resource LEAKED: {} {} (owner {}): {} — see `selfware resources`, clean up with `selfware resources reap`",
                kind_for_alarm,
                desc_for_alarm,
                owner_for_event,
                note.as_deref().unwrap_or(cause)
            );
        }
        Ok(effects)
    }

    pub fn set_handle(&self, id: &str, handle: ResourceHandle) -> bool {
        self.update(id, |r| r.handle = handle)
    }

    /// Hand a resource to a new owner (keep → session at task end).
    pub fn reown(&self, id: &str, owner: TaskId) -> bool {
        self.update(id, |r| r.owner_task = owner)
    }

    /// Mark confirmed-gone (`stopped`; `drain` for a resource that never
    /// started), recording `cause`. Callers must only use this after they
    /// observed the resource exit (a reaped child, a successful remove).
    /// Returns whether the resource is now released.
    pub fn release(&self, id: &str, cause: &str) -> bool {
        let Some(state) = self.get(id).map(|r| r.state) else {
            return false;
        };
        let event = match state {
            ResourceState::Released => return true,
            ResourceState::Requested => ResourceEvent::Drain,
            _ => ResourceEvent::Stopped,
        };
        self.transition(id, event, cause, None).is_ok()
    }

    /// Release every unreleased resource matching `pred` (e.g. the `pty`
    /// entry for a closed session), recording `cause`. Returns how many were
    /// released.
    pub fn release_where(&self, cause: &str, pred: impl Fn(&Resource) -> bool) -> usize {
        let ids: Vec<String> = self
            .unreleased()
            .into_iter()
            .filter(|r| pred(r))
            .map(|r| r.id)
            .collect();
        ids.iter().filter(|id| self.release(id, cause)).count()
    }

    pub fn get(&self, id: &str) -> Option<Resource> {
        self.lock()
            .file
            .resources
            .iter()
            .find(|r| r.id == id)
            .cloned()
    }

    /// Every resource not yet released, in creation order.
    pub fn unreleased(&self) -> Vec<Resource> {
        self.lock()
            .file
            .resources
            .iter()
            .filter(|r| !r.state.is_released())
            .cloned()
            .collect()
    }

    /// Unreleased resources owned by `task`, in creation order.
    pub fn owned_by(&self, task: &str) -> Vec<Resource> {
        self.unreleased()
            .into_iter()
            .filter(|r| r.owner_task == task)
            .collect()
    }

    /// Re-read the file (other sessions' changes) and return a snapshot.
    pub fn snapshot(&self) -> RegistryFile {
        let mut inner = self.lock();
        if let Some(path) = &self.path {
            let disk = read_file(path);
            merge_into(&mut inner, disk);
        }
        inner.file.clone()
    }

    fn persist(&self, inner: &mut Inner) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Err(e) = self.persist_to(path, inner) {
            tracing::warn!(
                "resource registry: could not write {}: {e:#}",
                path.display()
            );
            return Err(e);
        }
        Ok(())
    }

    fn persist_to(&self, path: &Path, inner: &mut Inner) -> Result<()> {
        let dir = path.parent().context("registry path has no parent")?;
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let lock_path = path.with_extension("json.lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("open {}", lock_path.display()))?;
        lock.lock().context("lock resource registry")?;
        let disk = read_file(path);
        let mut merged = inner.file.clone();
        merge_into_file(&mut merged, &inner.touched, disk);
        prune(&mut merged, &self.session.id);
        merged.version = 1;
        let json = serde_json::to_string_pretty(&merged)?;
        crate::session::checkpoint::write_bytes_atomically(path, json.as_bytes(), 0o600)
            .with_context(|| format!("atomically write {}", path.display()))?;
        inner.file = merged;
        let _ = lock.unlock();
        Ok(())
    }
}

/// Merge the on-disk state into memory: our touched entries win, everything
/// else is taken from disk (another session may have changed or pruned it).
fn merge_into(inner: &mut Inner, disk: RegistryFile) {
    merge_into_file(&mut inner.file, &inner.touched, disk);
}

fn merge_into_file(file: &mut RegistryFile, touched: &HashSet<String>, disk: RegistryFile) {
    let mut resources: Vec<Resource> = file
        .resources
        .iter()
        .filter(|r| touched.contains(&r.id))
        .cloned()
        .collect();
    for r in disk.resources {
        if !touched.contains(&r.id) {
            resources.push(r);
        }
    }
    resources.sort_by_key(|r| r.created_at);
    file.resources = resources;

    let mut sessions = disk.sessions;
    for s in &file.sessions {
        if !sessions.iter().any(|d| d.id == s.id) {
            sessions.push(s.clone());
        }
    }
    file.sessions = sessions;
}

fn prune(file: &mut RegistryFile, current: &str) {
    let cutoff = Utc::now() - chrono::Duration::days(RELEASED_RETENTION_DAYS);
    file.resources
        .retain(|r| !(r.state.is_released() && r.updated_at < cutoff));
    let referenced: HashSet<&str> = file.resources.iter().map(|r| r.session.as_str()).collect();
    file.sessions
        .retain(|s| s.id == current || referenced.contains(s.id.as_str()));
}

fn read_file(path: &Path) -> RegistryFile {
    match crate::tools::file::read_to_string_capped(path, 16 * 1024 * 1024) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            tracing::warn!(
                "resource registry: ignoring unreadable {}: {e}",
                path.display()
            );
            RegistryFile::default()
        }),
        Err(_) => RegistryFile::default(),
    }
}

/// `SELFWARE_RESOURCES_FILE` (`off`/empty = in memory), else
/// `~/.selfware/state/resources.json`.
pub fn default_path() -> Option<PathBuf> {
    match std::env::var("SELFWARE_RESOURCES_FILE") {
        Ok(v) if v.is_empty() || v.eq_ignore_ascii_case("off") => None,
        Ok(v) => Some(PathBuf::from(v)),
        Err(_) => {
            dirs::home_dir().map(|h| h.join(".selfware").join("state").join("resources.json"))
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/resources/registry_test.rs"]
mod tests;
