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
    ApplyError, Effect, EventLog, InvalidTransition, Machine, ResourceEvent, ResourceMachine,
    Tracked,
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

/// Maximum on-disk `resources.json` size accepted before treating as corrupt (16 MiB).
const MAX_REGISTRY_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Typed error surfaced on fallible [`ResourceRegistry`] read paths when the
/// backing `resources.json` file is corrupt, truncated, oversized, unreadable,
/// or a symlink/non-regular file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("corrupt or unreadable resource registry {}: {reason}", path.display())]
pub struct RegistryCorruptionError {
    /// Backing registry path that failed inspection or parsing.
    pub path: PathBuf,
    /// Human-readable corruption or I/O failure details.
    pub reason: String,
}

/// Honest health status of a [`ResourceRegistry`]'s backing store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RegistryHealthStatus {
    /// In-memory registry (`SELFWARE_RESOURCES_FILE=off`).
    InMemory,
    /// Backing `resources.json` does not exist on disk (`ErrorKind::NotFound`).
    Missing { path: PathBuf },
    /// Backing `resources.json` is readable and valid JSON.
    Healthy { path: PathBuf },
    /// Backing `resources.json` is corrupt or unsafe to read/overwrite.
    Corrupted(RegistryCorruptionError),
}

/// Result of inspecting and loading an on-disk `resources.json` registry file.
#[derive(Debug, Clone)]
pub enum RegistryLoadState {
    /// Regular, single-link, valid JSON registry file.
    Clean(RegistryFile),
    /// Registry file does not exist yet (`ErrorKind::NotFound`); safe to initialize fresh.
    Missing,
    /// Corrupt JSON, truncated/oversized file, permission error, or symlink/non-regular file.
    Corrupted(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiskStamp {
    Missing,
    Present {
        len: u64,
        modified: Option<std::time::SystemTime>,
        #[cfg(unix)]
        dev: u64,
        #[cfg(unix)]
        ino: u64,
    },
    Unreadable(String),
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    file: RegistryFile,
    /// Latched reason when the on-disk registry file is corrupt or unsafe to overwrite.
    corrupted_error: Option<String>,
    /// Resource ids this process created or changed.
    touched: HashSet<String>,
    /// Untouched live (`!is_released()`) resource ids retained in memory when
    /// `resources.json` disappeared unexpectedly mid-session, preserved across
    /// reads and re-persisted unless superseded on disk.
    retained_from_missing: HashSet<String>,
    session_recorded: bool,
    /// Last observed disk metadata stamp for `path`.
    last_disk_stamp: Option<DiskStamp>,
}

/// The resource registry (see the module docs).
pub struct ResourceRegistry {
    path: Option<PathBuf>,
    session: SessionRecord,
    events: EventLog,
    inner: Mutex<Inner>,
    #[cfg(test)]
    after_prepersist_hook: Option<fn(&Path)>,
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
            #[cfg(test)]
            after_prepersist_hook: None,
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

    /// Return the latched corruption error if the backing on-disk `resources.json`
    /// could not be safely read or parsed (e.g. invalid JSON, permission error,
    /// oversized file, or symlink/non-regular file). `None` when clean, missing
    /// (`ErrorKind::NotFound`), or in-memory.
    pub fn corruption_error(&self) -> Option<String> {
        self.lock().corrupted_error.clone()
    }

    /// Return the typed [`RegistryCorruptionError`] if the backing `resources.json`
    /// is corrupt or unsafe to read/overwrite.
    pub fn typed_corruption_error(&self) -> Option<RegistryCorruptionError> {
        let inner = self.lock();
        match (&self.path, &inner.corrupted_error) {
            (Some(path), Some(reason)) => Some(RegistryCorruptionError {
                path: path.clone(),
                reason: reason.clone(),
            }),
            _ => None,
        }
    }

    /// Re-inspect the backing `resources.json` on disk (when path-backed) and
    /// report its structured [`RegistryHealthStatus`].
    pub fn health_status(&self) -> RegistryHealthStatus {
        let mut inner = self.lock();
        let Some(path) = &self.path else {
            return RegistryHealthStatus::InMemory;
        };
        refresh_from_disk(path, &mut inner, false, &self.session.id);
        if let Some(reason) = &inner.corrupted_error {
            return RegistryHealthStatus::Corrupted(RegistryCorruptionError {
                path: path.clone(),
                reason: reason.clone(),
            });
        }
        if matches!(inner.last_disk_stamp, Some(DiskStamp::Missing)) {
            RegistryHealthStatus::Missing { path: path.clone() }
        } else {
            RegistryHealthStatus::Healthy { path: path.clone() }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(path) = &self.path else {
            inner.loaded = true;
            return inner;
        };
        let stamp = stat_disk_stamp(path);
        let first_load = !inner.loaded;
        let needs_reload = first_load
            || inner.corrupted_error.is_some()
            || inner.last_disk_stamp.as_ref() != Some(&stamp);
        if needs_reload {
            inner.loaded = true;
            refresh_from_disk(path, &mut inner, first_load, &self.session.id);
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
            if let Err(log_err) =
                Tracked::<ResourceMachine>::new(&id, init_state, self.events.clone())
                    .with_owner(&owner_for_event)
                    .try_record_created(&created_msg)
            {
                inner.file.resources.retain(|r| r.id != id);
                if let Some(sessions) = prev_sessions {
                    inner.session_recorded = prev_session_recorded;
                    inner.file.sessions = sessions;
                }
                let rb_res = self
                    .persist(&mut inner)
                    .or_else(|_| self.persist(&mut inner));
                inner.touched.remove(&id);
                return match rb_res {
                    Ok(()) => Err(anyhow::anyhow!(
                        "failed to append lifecycle event log: {log_err}"
                    )),
                    Err(rb_err) => Err(anyhow::anyhow!(
                        "failed to append lifecycle event log ({log_err}); compensating rollback \
                         persistence failed ({rb_err:#})"
                    )),
                };
            }
        }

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
            if let Err(log_err) =
                Tracked::<ResourceMachine>::new(&id, init_state, self.events.clone())
                    .with_owner(&owner_for_event)
                    .try_record_created(&adopted_msg)
            {
                inner.file.resources = prev_resources;
                let rb_res = self
                    .persist(&mut inner)
                    .or_else(|_| self.persist(&mut inner));
                if !prev_touched {
                    inner.touched.remove(&id);
                }
                return match rb_res {
                    Ok(()) => Err(anyhow::anyhow!(
                        "failed to append lifecycle event log: {log_err}"
                    )),
                    Err(rb_err) => Err(anyhow::anyhow!(
                        "failed to append lifecycle event log ({log_err}); compensating rollback \
                         persistence failed ({rb_err:#})"
                    )),
                };
            }
        }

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

        #[cfg(test)]
        if let (Some(hook), Some(path)) = (self.after_prepersist_hook, self.path.as_deref()) {
            hook(path);
        }

        let mut tracked = Tracked::<ResourceMachine>::new(id, prev_state, self.events.clone())
            .with_owner(&owner_for_event);
        let effects = match tracked.apply(event, cause) {
            Ok(effects) => effects,
            Err(ApplyError::Invalid(source)) => {
                inner.file.resources[idx] = prev_resource;
                // Keep `id` in `inner.touched` across the compensating persist so
                // `merge_into_file` writes `prev_resource` back over the uncommitted
                // on-disk `next_state`, then restore `prev_touched`.
                let rb_res = self
                    .persist(&mut inner)
                    .or_else(|_| self.persist(&mut inner));
                if !prev_touched {
                    inner.touched.remove(id);
                }
                if let Err(rb_err) = rb_res {
                    return Err(TransitionError::Persist {
                        id: id.to_string(),
                        message: format!(
                            "lifecycle transition refused ({source}); compensating rollback \
                             persistence failed ({rb_err:#}) — on-disk registry still reflects \
                             uncommitted state '{next_state}'"
                        ),
                    });
                }
                return Err(TransitionError::Invalid {
                    id: id.to_string(),
                    source,
                });
            }
            Err(ApplyError::Log(err)) => {
                inner.file.resources[idx] = prev_resource;
                let rb_res = self
                    .persist(&mut inner)
                    .or_else(|_| self.persist(&mut inner));
                if !prev_touched {
                    inner.touched.remove(id);
                }
                if let Err(rb_err) = rb_res {
                    return Err(TransitionError::Persist {
                        id: id.to_string(),
                        message: format!(
                            "failed to append lifecycle event log ({err}); compensating rollback \
                             persistence failed ({rb_err:#}) — on-disk registry still reflects \
                             uncommitted state '{next_state}'"
                        ),
                    });
                }
                return Err(TransitionError::Persist {
                    id: id.to_string(),
                    message: format!("failed to append lifecycle event log: {err}"),
                });
            }
        };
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

    /// Fallible lookup by resource id that surfaces typed [`RegistryCorruptionError`]
    /// instead of silently returning `Ok(None)` when `resources.json` is corrupt.
    pub fn try_get(
        &self,
        id: &str,
    ) -> std::result::Result<Option<Resource>, RegistryCorruptionError> {
        let inner = self.lock();
        if let (Some(path), Some(reason)) = (&self.path, &inner.corrupted_error) {
            return Err(RegistryCorruptionError {
                path: path.clone(),
                reason: reason.clone(),
            });
        }
        Ok(inner.file.resources.iter().find(|r| r.id == id).cloned())
    }

    /// Every recorded resource (including released entries), in creation order.
    pub fn list(&self) -> Vec<Resource> {
        self.lock().file.resources.clone()
    }

    /// Fallible listing of every recorded resource that surfaces typed
    /// [`RegistryCorruptionError`] when `resources.json` is corrupt.
    pub fn try_list(&self) -> std::result::Result<Vec<Resource>, RegistryCorruptionError> {
        let inner = self.lock();
        if let (Some(path), Some(reason)) = (&self.path, &inner.corrupted_error) {
            return Err(RegistryCorruptionError {
                path: path.clone(),
                reason: reason.clone(),
            });
        }
        Ok(inner.file.resources.clone())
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

    /// Fallible listing of unreleased resources that surfaces typed
    /// [`RegistryCorruptionError`] when `resources.json` is corrupt.
    pub fn try_unreleased(&self) -> std::result::Result<Vec<Resource>, RegistryCorruptionError> {
        Ok(self
            .try_list()?
            .into_iter()
            .filter(|r| !r.state.is_released())
            .collect())
    }

    /// Every resource recorded for `task` (including released entries).
    pub fn by_task(&self, task: &str) -> Vec<Resource> {
        self.list()
            .into_iter()
            .filter(|r| r.owner_task == task)
            .collect()
    }

    /// Fallible listing of resources recorded for `task`, surfacing typed
    /// [`RegistryCorruptionError`] when `resources.json` is corrupt.
    pub fn try_by_task(
        &self,
        task: &str,
    ) -> std::result::Result<Vec<Resource>, RegistryCorruptionError> {
        Ok(self
            .try_list()?
            .into_iter()
            .filter(|r| r.owner_task == task)
            .collect())
    }

    /// Unreleased resources owned by `task`, in creation order.
    pub fn owned_by(&self, task: &str) -> Vec<Resource> {
        self.unreleased()
            .into_iter()
            .filter(|r| r.owner_task == task)
            .collect()
    }

    /// Fallible listing of unreleased resources owned by `task`, surfacing typed
    /// [`RegistryCorruptionError`] when `resources.json` is corrupt.
    pub fn try_owned_by(
        &self,
        task: &str,
    ) -> std::result::Result<Vec<Resource>, RegistryCorruptionError> {
        Ok(self
            .try_unreleased()?
            .into_iter()
            .filter(|r| r.owner_task == task)
            .collect())
    }

    /// Re-read the file (other sessions' changes) and return a snapshot,
    /// failing with [`RegistryCorruptionError`] when `resources.json` is corrupt.
    pub fn try_snapshot(&self) -> std::result::Result<RegistryFile, RegistryCorruptionError> {
        let mut inner = self.lock();
        if let Some(path) = &self.path {
            refresh_from_disk(path, &mut inner, false, &self.session.id);
            if let Some(reason) = &inner.corrupted_error {
                return Err(RegistryCorruptionError {
                    path: path.clone(),
                    reason: reason.clone(),
                });
            }
        }
        Ok(inner.file.clone())
    }

    /// Re-read the file (other sessions' changes) and return a snapshot.
    /// If another process corrupted the on-disk file, latches `corrupted_error`
    /// and preserves the existing in-memory entries rather than wiping them.
    pub fn snapshot(&self) -> RegistryFile {
        let mut inner = self.lock();
        if let Some(path) = &self.path {
            refresh_from_disk(path, &mut inner, false, &self.session.id);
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
        match load_registry_file(path) {
            RegistryLoadState::Clean(_) | RegistryLoadState::Missing => {
                inner.corrupted_error = None;
            }
            RegistryLoadState::Corrupted(reason) => {
                inner.corrupted_error = Some(reason.clone());
                inner.last_disk_stamp = Some(stat_disk_stamp(path));
                anyhow::bail!(
                    "refusing to overwrite corrupt resource registry {}: {reason}",
                    path.display()
                );
            }
        }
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
        let (disk, disk_was_missing) = match load_registry_file(path) {
            RegistryLoadState::Clean(file) => (file, false),
            RegistryLoadState::Missing => (RegistryFile::default(), true),
            RegistryLoadState::Corrupted(reason) => {
                inner.corrupted_error = Some(reason.clone());
                inner.last_disk_stamp = Some(stat_disk_stamp(path));
                let _ = lock.unlock();
                anyhow::bail!(
                    "refusing to overwrite corrupt resource registry {}: {reason}",
                    path.display()
                );
            }
        };
        let mut retained = inner.retained_from_missing.clone();
        if disk_was_missing
            && matches!(
                inner.last_disk_stamp,
                Some(DiskStamp::Present { .. } | DiskStamp::Missing)
            )
        {
            for r in &inner.file.resources {
                if !inner.touched.contains(&r.id) && !r.state.is_released() {
                    retained.insert(r.id.clone());
                }
            }
        }
        let mut merged = inner.file.clone();
        merge_into_file(&mut merged, &inner.touched, &retained, disk);
        prune(&mut merged, &self.session.id);
        merged.version = 1;
        let json = serde_json::to_string_pretty(&merged)?;
        crate::session::checkpoint::write_bytes_atomically(path, json.as_bytes(), 0o600)
            .with_context(|| format!("atomically write {}", path.display()))?;
        inner.file = merged;
        inner.retained_from_missing.clear();
        inner.corrupted_error = None;
        inner.last_disk_stamp = Some(stat_disk_stamp(path));
        let _ = lock.unlock();
        Ok(())
    }
}

fn retain_live_records_on_missing(inner: &mut Inner, current_session_id: &str) {
    let active_touched: HashSet<String> = inner
        .file
        .resources
        .iter()
        .filter(|r| inner.touched.contains(&r.id) && !r.state.is_released())
        .map(|r| r.id.clone())
        .collect();
    let retained_untouched_live: HashSet<String> = inner
        .file
        .resources
        .iter()
        .filter(|r| !active_touched.contains(&r.id) && !r.state.is_released())
        .map(|r| r.id.clone())
        .collect();
    inner.touched = active_touched;
    inner.retained_from_missing = retained_untouched_live;
    inner.file.resources.retain(|r| !r.state.is_released());
    if inner.file.resources.is_empty() {
        inner.session_recorded = false;
        inner.file.sessions.clear();
    } else {
        let referenced: HashSet<String> = inner
            .file
            .resources
            .iter()
            .map(|r| r.session.clone())
            .collect();
        let keep_current = inner.session_recorded;
        inner
            .file
            .sessions
            .retain(|s| referenced.contains(&s.id) || (keep_current && s.id == current_session_id));
    }
}

fn refresh_from_disk(path: &Path, inner: &mut Inner, first_load: bool, current_session_id: &str) {
    let stamp = stat_disk_stamp(path);
    match load_registry_file(path) {
        RegistryLoadState::Clean(disk) => {
            inner.corrupted_error = None;
            if first_load {
                inner.file = disk;
                inner.retained_from_missing.clear();
            } else {
                let disk_ids: HashSet<&str> =
                    disk.resources.iter().map(|r| r.id.as_str()).collect();
                inner
                    .retained_from_missing
                    .retain(|id| !disk_ids.contains(id.as_str()));
                merge_into(inner, disk);
            }
            inner.last_disk_stamp = Some(stat_disk_stamp(path));
        }
        RegistryLoadState::Missing => {
            inner.corrupted_error = None;
            if first_load {
                inner.file = RegistryFile::default();
                inner.retained_from_missing.clear();
            } else {
                retain_live_records_on_missing(inner, current_session_id);
            }
            inner.last_disk_stamp = Some(DiskStamp::Missing);
        }
        RegistryLoadState::Corrupted(reason) => {
            if inner.corrupted_error.as_deref() != Some(reason.as_str()) {
                tracing::warn!(
                    "resource registry: corrupt or unreadable {} (writes refused to preserve file): {reason}",
                    path.display()
                );
            }
            if first_load {
                inner.file = RegistryFile::default();
            }
            inner.corrupted_error = Some(reason);
            inner.last_disk_stamp = Some(stamp);
        }
    }
}

fn stat_disk_stamp(path: &Path) -> DiskStamp {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            for anc in path.ancestors().skip(1) {
                if is_os_root_boundary(anc) {
                    if !anc.as_os_str().is_empty()
                        && std::fs::metadata(anc).is_ok_and(|m| !m.is_dir())
                    {
                        return DiskStamp::Unreadable(format!(
                            "registry parent {} is not a directory",
                            anc.display()
                        ));
                    }
                    break;
                }
                match std::fs::symlink_metadata(anc) {
                    Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(ae) => {
                        return DiskStamp::Unreadable(format!(
                            "cannot inspect registry parent {}: {ae}",
                            anc.display()
                        ));
                    }
                    Ok(ameta) if ameta.file_type().is_symlink() || !ameta.is_dir() => {
                        return DiskStamp::Unreadable(format!(
                            "registry parent {} is a symlink or non-directory",
                            anc.display()
                        ));
                    }
                    Ok(_) => {}
                }
            }
            DiskStamp::Missing
        }
        Err(err) => DiskStamp::Unreadable(err.to_string()),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return DiskStamp::Unreadable("non-regular or symlink registry path".into());
            }
            #[cfg(unix)]
            use std::os::unix::fs::MetadataExt;
            DiskStamp::Present {
                len: meta.len(),
                modified: meta.modified().ok(),
                #[cfg(unix)]
                dev: meta.dev(),
                #[cfg(unix)]
                ino: meta.ino(),
            }
        }
    }
}

/// Merge the on-disk state into memory: our touched entries win, retained
/// untouched live entries from an unexpected mid-session disappearance survive
/// unless superseded on disk, and everything else is taken from disk.
fn merge_into(inner: &mut Inner, disk: RegistryFile) {
    merge_into_file(
        &mut inner.file,
        &inner.touched,
        &inner.retained_from_missing,
        disk,
    );
}

fn merge_into_file(
    file: &mut RegistryFile,
    touched: &HashSet<String>,
    retained_from_missing: &HashSet<String>,
    disk: RegistryFile,
) {
    let disk_ids: HashSet<String> = disk.resources.iter().map(|r| r.id.clone()).collect();
    let mut resources: Vec<Resource> = file
        .resources
        .iter()
        .filter(|r| {
            touched.contains(&r.id)
                || (retained_from_missing.contains(&r.id)
                    && !r.state.is_released()
                    && !disk_ids.contains(&r.id))
        })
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

fn is_os_root_boundary(anc: &Path) -> bool {
    if anc.as_os_str().is_empty() || anc == Path::new("/") {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if (anc == Path::new("/var")
            && std::fs::read_link(anc).ok().as_deref() == Some(Path::new("private/var")))
            || (anc == Path::new("/tmp")
                && std::fs::read_link(anc).ok().as_deref() == Some(Path::new("private/tmp")))
            || (anc == Path::new("/etc")
                && std::fs::read_link(anc).ok().as_deref() == Some(Path::new("private/etc")))
        {
            return true;
        }
    }
    let os_anchors = [
        Some(std::env::temp_dir()),
        dirs::data_local_dir(),
        dirs::config_dir(),
        dirs::home_dir(),
    ];
    os_anchors.into_iter().flatten().any(|root| anc == root)
}

fn load_registry_file(path: &Path) -> RegistryLoadState {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            for anc in path.ancestors().skip(1) {
                if is_os_root_boundary(anc) {
                    if !anc.as_os_str().is_empty()
                        && std::fs::metadata(anc).is_ok_and(|m| !m.is_dir())
                    {
                        return RegistryLoadState::Corrupted(format!(
                            "registry parent {} is not a directory",
                            anc.display()
                        ));
                    }
                    break;
                }
                match std::fs::symlink_metadata(anc) {
                    Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(ae) => {
                        return RegistryLoadState::Corrupted(format!(
                            "cannot inspect registry parent {}: {ae}",
                            anc.display()
                        ));
                    }
                    Ok(ameta) => {
                        if ameta.file_type().is_symlink() || !ameta.is_dir() {
                            return RegistryLoadState::Corrupted(format!(
                                "registry parent {} is a symlink or non-directory",
                                anc.display()
                            ));
                        }
                    }
                }
            }
            RegistryLoadState::Missing
        }
        Err(err) => RegistryLoadState::Corrupted(format!("cannot stat {}: {err}", path.display())),
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return RegistryLoadState::Corrupted(format!(
                    "{} is a symlink (refusing non-regular registry file)",
                    path.display()
                ));
            }
            if !meta.file_type().is_file() {
                return RegistryLoadState::Corrupted(format!(
                    "{} is not a regular file",
                    path.display()
                ));
            }
            if meta.len() > MAX_REGISTRY_FILE_BYTES {
                return RegistryLoadState::Corrupted(format!(
                    "{} exceeds {} byte registry cap ({} bytes)",
                    path.display(),
                    MAX_REGISTRY_FILE_BYTES,
                    meta.len()
                ));
            }
            match crate::tools::file::read_to_string_capped(path, MAX_REGISTRY_FILE_BYTES) {
                Ok(text) => match serde_json::from_str::<RegistryFile>(&text) {
                    Ok(file) => RegistryLoadState::Clean(file),
                    Err(e) => RegistryLoadState::Corrupted(format!(
                        "invalid JSON in {}: {e}",
                        path.display()
                    )),
                },
                Err(e) => {
                    RegistryLoadState::Corrupted(format!("unreadable {}: {e:#}", path.display()))
                }
            }
        }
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

#[cfg(test)]
mod rollback_persist_tests {
    use super::*;

    fn sabotage_registry_path_after_prepersist(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::create_dir(path);
    }

    #[test]
    fn transition_event_log_failure_rolls_back_disk_and_discloses_rollback_persist_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let reg_path = tmp.path().join("resources.json");
        let bad_log_dir = tmp.path().join("event_log_is_dir");
        std::fs::create_dir_all(&bad_log_dir).unwrap();

        let seed = ResourceRegistry::at_path(&reg_path);
        let id = seed
            .register(NewResource::new(
                ResourceKind::Port,
                ResourceHandle::Port { port: 9191 },
                "port",
            ))
            .unwrap();

        // 1. Re-open a fresh registry (`prev_touched == false`) with a failing EventLog:
        //    compensating rollback persistence must overwrite the pre-persisted `Draining`
        //    state back to `Live` both in memory and on disk.
        let reg_ok_rb =
            ResourceRegistry::at_path(&reg_path).with_event_log(EventLog::at(&bad_log_dir));
        let err1 = reg_ok_rb
            .transition(&id, ResourceEvent::Drain, "drain", None)
            .expect_err("event log failure must fail transition");
        assert!(matches!(err1, TransitionError::Persist { .. }));
        assert_eq!(reg_ok_rb.get(&id).unwrap().state, ResourceState::Live);
        let reloaded = ResourceRegistry::at_path(&reg_path);
        assert_eq!(
            reloaded.get(&id).unwrap().state,
            ResourceState::Live,
            "compensating persist must restore on-disk state even when prev_touched was false"
        );

        // 2. When compensating rollback persistence ALSO fails after pre-persisting `Draining`,
        //    TransitionError::Persist explicitly discloses the uncommitted on-disk state.
        let mut reg_fail_rb =
            ResourceRegistry::at_path(&reg_path).with_event_log(EventLog::at(&bad_log_dir));
        reg_fail_rb.after_prepersist_hook = Some(sabotage_registry_path_after_prepersist);
        let err2 = reg_fail_rb
            .transition(&id, ResourceEvent::Drain, "drain", None)
            .expect_err("failed rollback persist must return TransitionError::Persist");
        match err2 {
            TransitionError::Persist { id: rid, message } => {
                assert_eq!(rid, id);
                assert!(
                    message.contains("compensating rollback persistence failed"),
                    "{message}"
                );
                assert!(message.contains("uncommitted state"), "{message}");
            }
            other => panic!("expected TransitionError::Persist, got {other:?}"),
        }
        assert_eq!(reg_fail_rb.get(&id).unwrap().state, ResourceState::Live);
    }
}
