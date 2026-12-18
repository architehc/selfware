use super::*;
use crate::resources::context::{self, Owner};

fn session(id: &str) -> SessionRecord {
    SessionRecord {
        id: id.into(),
        pid: 1,
        start_time: None,
        started_at: Utc::now(),
    }
}

fn port(p: u16) -> NewResource {
    NewResource::new(ResourceKind::Port, ResourceHandle::Port { port: p }, "port")
}

#[test]
fn persists_atomically_and_reloads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("resources.json");
    let reg = ResourceRegistry::at_path_as(&path, session("a"));
    let id = reg
        .register_owned(port(8080), "t1".into(), Some("agent-x".into()))
        .unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    let file: RegistryFile = serde_json::from_str(&text).unwrap();
    assert_eq!(file.version, 1);
    assert_eq!(file.sessions[0].id, "a");
    // No temp file left behind.
    let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    let reloaded = ResourceRegistry::at_path_as(&path, session("b"));
    let r = reloaded.get(&id).unwrap();
    assert_eq!(r.owner_task, "t1");
    assert_eq!(r.owner_agent.as_deref(), Some("agent-x"));
    assert_eq!(r.state, ResourceState::Live);
}

#[test]
fn windows_style_existing_destination_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("resources.json");
    let src = dir.path().join("resources.tmp");
    std::fs::write(&dst, "old").unwrap();
    std::fs::write(&src, "new").unwrap();
    let mut calls = 0;

    crate::session::checkpoint::replace_atomically_with(&src, &dst, |from, to| {
        calls += 1;
        if calls == 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Windows destination exists",
            ));
        }
        std::fs::rename(from, to)
    })
    .unwrap();

    assert_eq!(std::fs::read_to_string(&dst).unwrap(), "new");
    assert!(!src.exists());
    assert_eq!(calls, 3);
}

#[test]
fn failed_windows_style_retry_restores_previous_registry() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("resources.json");
    let src = dir.path().join("resources.tmp");
    std::fs::write(&dst, "last valid").unwrap();
    std::fs::write(&src, "replacement").unwrap();
    let mut calls = 0;

    let error = crate::session::checkpoint::replace_atomically_with(&src, &dst, |from, to| {
        calls += 1;
        if calls == 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Windows destination exists",
            ));
        }
        if calls == 3 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "transient retry failure",
            ));
        }
        std::fs::rename(from, to)
    })
    .unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&dst).unwrap(), "last valid");
    assert!(!src.exists());
    assert_eq!(calls, 4);
    let remaining: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    assert_eq!(remaining, vec![dst]);
}

#[test]
fn two_sessions_sharing_the_file_keep_each_others_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.json");
    let a = ResourceRegistry::at_path_as(&path, session("a"));
    let b = ResourceRegistry::at_path_as(&path, session("b"));
    let ia = a.register_owned(port(1), "ta".into(), None).unwrap();
    let ib = b.register_owned(port(2), "tb".into(), None).unwrap();
    // `a` writes again after `b`: must not drop `b`'s entry.
    assert!(a.release(&ia, "test: observed exit"));

    let reader = ResourceRegistry::at_path_as(&path, session("c"));
    assert!(reader.get(&ia).unwrap().state.is_released());
    assert_eq!(reader.get(&ib).unwrap().state, ResourceState::Live);
    let snapshot = reader.snapshot();
    let ids: Vec<_> = snapshot.sessions.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"a") && ids.contains(&"b"), "{ids:?}");
}

#[test]
fn old_released_entries_are_pruned() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.json");
    let reg = ResourceRegistry::at_path_as(&path, session("a"));
    let old = reg.register_owned(port(1), "t".into(), None).unwrap();
    assert!(reg.update(&old, |r| r.state = ResourceState::Released));
    {
        let mut inner = reg.lock();
        let r = inner
            .file
            .resources
            .iter_mut()
            .find(|r| r.id == old)
            .unwrap();
        r.updated_at = Utc::now() - chrono::Duration::days(RELEASED_RETENTION_DAYS + 1);
    }
    let fresh = reg.register_owned(port(2), "t".into(), None).unwrap();
    assert!(reg.get(&old).is_none());
    assert!(reg.get(&fresh).is_some());
}

#[test]
fn release_where_only_releases_matches() {
    let reg = ResourceRegistry::in_memory_as(session("a"));
    let a = reg.register_owned(port(1), "t".into(), None).unwrap();
    let b = reg.register_owned(port(2), "t".into(), None).unwrap();
    let n = reg.release_where("test: closed", |r| {
        matches!(r.handle, ResourceHandle::Port { port: 2 })
    });
    assert_eq!(n, 1);
    assert!(!reg.get(&a).unwrap().state.is_released());
    assert!(reg.get(&b).unwrap().state.is_released());
    assert_eq!(reg.owned_by("t").len(), 1);
}

#[tokio::test]
async fn register_uses_the_scoped_task_owner_else_the_session() {
    let reg = ResourceRegistry::in_memory_as(session("a"));
    let outside = reg.register(port(1)).unwrap();
    assert_eq!(
        reg.get(&outside).unwrap().owner_task,
        context::session_owner()
    );

    let owner = Owner::new().with_agent("reviewer");
    let inside = context::scope(owner.clone(), async {
        // Before the checkpoint exists: still the session.
        let early = reg.register(port(2)).unwrap();
        assert!(context::set_current_task("task-42"));
        (early, reg.register(port(3)).unwrap())
    })
    .await;
    assert_eq!(
        reg.get(&inside.0).unwrap().owner_task,
        context::session_owner()
    );
    let late = reg.get(&inside.1).unwrap();
    assert_eq!(late.owner_task, "task-42");
    assert_eq!(late.owner_agent.as_deref(), Some("reviewer"));
    assert_eq!(owner.task().as_deref(), Some("task-42"));
    assert!(!context::set_current_task("no-scope"));
}

#[tokio::test]
async fn container_labels_name_the_current_owner() {
    let labels = context::scope(Owner::for_task("t-9"), async {
        context::container_label_args()
    })
    .await;
    assert!(labels.contains(&"selfware.task=t-9".to_string()));
    assert!(labels.contains(&format!("selfware.session={}", context::session_id())));
    // Image labels use distinct keys: containers inherit image labels.
    let image = context::image_label_args();
    assert!(image.iter().all(|l| !l.starts_with("selfware.task=")));
}

#[test]
fn unreadable_file_is_ignored_not_fatal() {
    let dir = tempfile::tempdir().unwrap();

    // (a) `ErrorKind::NotFound` (`RegistryLoadState::Missing`) initializes cleanly and persists.
    let missing_path = dir.path().join("fresh").join("resources.json");
    let clean_reg = ResourceRegistry::at_path_as(&missing_path, session("fresh-a"));
    assert_eq!(clean_reg.corruption_error(), None);
    let clean_id = clean_reg
        .register_owned(port(8001), "t-fresh".into(), None)
        .expect("missing registry file must initialize and write cleanly");
    assert_eq!(clean_reg.corruption_error(), None);
    assert!(
        ResourceRegistry::at_path_as(&missing_path, session("fresh-b"))
            .get(&clean_id)
            .is_some()
    );

    // (b) Corrupt JSON (`"{ not json"`) sets `corruption_error()`, refuses destructive rewrites
    //     on `register_owned`, and preserves the original corrupt bytes untouched on disk.
    let corrupt_path = dir.path().join("resources.json");
    std::fs::write(&corrupt_path, "{ not json").unwrap();
    let reg = ResourceRegistry::at_path_as(&corrupt_path, session("a"));
    assert!(
        reg.corruption_error().is_some(),
        "corrupt registry JSON must latch corruption_error()"
    );
    assert!(reg.unreleased().is_empty());
    let err = reg
        .register_owned(port(1), "t".into(), None)
        .expect_err("register_owned must refuse overwriting a corrupt resources.json");
    assert!(
        format!("{err:#}").contains("corrupt"),
        "expected corruption refusal error, got: {err:#}"
    );
    assert!(
        reg.unreleased().is_empty(),
        "failed register_owned on corrupt file must roll back in-memory entry"
    );
    assert_eq!(
        std::fs::read_to_string(&corrupt_path).unwrap(),
        "{ not json",
        "corrupt resources.json must remain untouched on disk for operator recovery"
    );

    // (c) Mid-session corruption before read-merge-write also refuses destructive overwrite
    //     without wiping live entries or clobbering the corrupt on-disk file.
    std::fs::write(&missing_path, "{ truncated mid-session").unwrap();
    let merge_err = clean_reg
        .register_owned(port(8002), "t-fresh-2".into(), None)
        .expect_err("pre-write merge must refuse overwriting mid-session corrupt file");
    assert!(format!("{merge_err:#}").contains("corrupt"));
    assert!(clean_reg.corruption_error().is_some());
    assert_eq!(
        std::fs::read_to_string(&missing_path).unwrap(),
        "{ truncated mid-session"
    );
    assert!(
        clean_reg.get(&clean_id).is_some(),
        "previously loaded in-memory entry must not be wiped when disk turns corrupt"
    );

    #[cfg(unix)]
    {
        let target = dir.path().join("target.json");
        std::fs::write(&target, "{\"version\":1,\"sessions\":[],\"resources\":[]}").unwrap();
        let sym_path = dir.path().join("sym_resources.json");
        std::os::unix::fs::symlink(&target, &sym_path).unwrap();
        let sym_reg = ResourceRegistry::at_path_as(&sym_path, session("sym"));
        assert!(sym_reg.corruption_error().is_some());
        assert!(sym_reg.register_owned(port(9), "t".into(), None).is_err());
    }
}

/// A `resources.json` exactly as the first registry (before it shared the
/// lifecycle's state model) wrote it: `server_port` kind, every handle type,
/// orphaned / leaked / released states.
const FIRST_FORMAT_FILE: &str = r#"{
  "version": 1,
  "sessions": [
    { "id": "5f0c2a9d1b3e", "pid": 4242, "start_time": 1790000000, "started_at": "2026-09-20T10:00:00Z" }
  ],
  "resources": [
    {
      "id": "res-aaaaaaaaaaaa", "kind": "container", "owner_task": "task-1", "owner_agent": null,
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:01Z", "updated_at": "2026-09-20T10:00:01Z",
      "state": "live",
      "handle": { "type": "container", "runtime": "docker", "id": "3f2a1b9c0d11", "task_label": "task-1" },
      "keep": false, "label": "nginx:latest", "note": null
    },
    {
      "id": "res-bbbbbbbbbbbb", "kind": "server_port", "owner_task": "session:5f0c2a9d1b3e",
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:02Z", "updated_at": "2026-09-20T10:00:02Z",
      "state": "orphaned", "handle": { "type": "port", "port": 5173 }, "keep": true, "label": "evolve"
    },
    {
      "id": "res-cccccccccccc", "kind": "process", "owner_task": "task-1",
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:03Z", "updated_at": "2026-09-20T10:00:03Z",
      "state": "leaked",
      "handle": { "type": "process", "pid": 777, "pgid": 777, "start_time": 1790000003, "managed_id": "proc-1" },
      "note": "still running after 10s polite stop + force"
    },
    {
      "id": "res-dddddddddddd", "kind": "pty", "owner_task": "task-1",
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:04Z", "updated_at": "2026-09-20T10:00:04Z",
      "state": "draining",
      "handle": { "type": "pty", "session_id": "pty-1", "pid": 778, "pgid": null, "start_time": null }
    },
    {
      "id": "res-eeeeeeeeeeee", "kind": "worktree", "owner_task": "session:5f0c2a9d1b3e",
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:05Z", "updated_at": "2099-09-20T10:00:05Z",
      "state": "released", "handle": { "type": "path", "path": "/tmp/wt" }, "keep": true
    },
    {
      "id": "res-ffffffffffff", "kind": "temp_dir", "owner_task": "task-1",
      "session": "5f0c2a9d1b3e", "created_at": "2026-09-20T10:00:06Z", "updated_at": "2026-09-20T10:00:06Z",
      "state": "requested",
      "handle": { "type": "compose", "runtime": "docker", "dir": "/tmp/app", "file": null }
    }
  ]
}"#;

#[test]
fn a_registry_file_in_the_first_format_still_loads() {
    let parsed: Result<RegistryFile, _> = serde_json::from_str(FIRST_FORMAT_FILE);
    assert!(parsed.is_ok(), "{:?}", parsed.err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.json");
    std::fs::write(&path, FIRST_FORMAT_FILE).unwrap();
    let reg = ResourceRegistry::at_path_as(&path, session("now"));
    let snap = reg.snapshot();
    assert_eq!(snap.resources.len(), 6, "no entry dropped");
    assert_eq!(snap.sessions[0].id, "5f0c2a9d1b3e");
    let kinds: Vec<ResourceKind> = snap.resources.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ResourceKind::Container,
            ResourceKind::Port,
            ResourceKind::Process,
            ResourceKind::Pty,
            ResourceKind::Worktree,
            ResourceKind::TempDir,
        ]
    );
    let states: Vec<ResourceState> = snap.resources.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        vec![
            ResourceState::Live,
            ResourceState::Orphaned,
            ResourceState::Leaked,
            ResourceState::Draining,
            ResourceState::Released,
            ResourceState::Requested,
        ]
    );
    // The states the first format wrote keep their labels when written back.
    assert!(reg.release("res-cccccccccccc", "test: found gone"));
    let text = std::fs::read_to_string(&path).unwrap();
    for label in ["\"live\"", "\"orphaned\"", "\"draining\"", "\"requested\""] {
        assert!(text.contains(label), "{label} missing from {text}");
    }
}

fn logged_registry() -> (
    tempfile::TempDir,
    ResourceRegistry,
    crate::lifecycle::EventLog,
) {
    let dir = tempfile::tempdir().unwrap();
    let log = crate::lifecycle::EventLog::at(dir.path().join("events.jsonl"));
    let reg = ResourceRegistry::in_memory_as(session("a")).with_event_log(log.clone());
    (dir, reg, log)
}

#[test]
fn every_state_change_is_a_recorded_resource_transition() {
    let (_dir, reg, log) = logged_registry();
    let id = reg
        .register_owned(port(9000), "task-7".into(), None)
        .unwrap();
    reg.transition(&id, ResourceEvent::Drain, "teardown: draining", None)
        .unwrap();
    assert!(reg.release(&id, "test: confirmed gone"));

    let (records, skipped) = log.read_all();
    assert_eq!(skipped, 0);
    let steps: Vec<(Option<&str>, &str, Option<&str>, &str)> = records
        .iter()
        .map(|r| {
            (
                r.from.as_deref(),
                r.to.as_str(),
                r.event.as_deref(),
                r.cause.as_str(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        vec![
            (None, "live", None, "registered: port port 9000 (port)"),
            (
                Some("live"),
                "draining",
                Some("drain"),
                "teardown: draining"
            ),
            (
                Some("draining"),
                "released",
                Some("stopped"),
                "test: confirmed gone"
            ),
        ]
    );
    for r in &records {
        assert_eq!(r.entity, crate::lifecycle::Entity::Resource);
        assert_eq!(r.id, id);
        assert_eq!(r.owner.as_deref(), Some("task-7"));
    }
}

#[test]
fn a_refused_transition_is_a_typed_error_that_changes_nothing() {
    let (_dir, reg, log) = logged_registry();
    let id = reg.register_owned(port(9001), "t".into(), None).unwrap();
    let before = log.read_all().0.len();
    let err = reg
        .transition(&id, ResourceEvent::Ready, "bogus", Some("n".into()))
        .unwrap_err();
    assert!(matches!(
        &err,
        TransitionError::Invalid { source, .. } if source.from == "live" && source.event == "ready"
    ));
    let r = reg.get(&id).unwrap();
    assert_eq!(r.state, ResourceState::Live);
    assert_eq!(r.note, None);
    assert_eq!(log.read_all().0.len(), before, "a refusal records nothing");
    assert_eq!(
        reg.transition("res-missing", ResourceEvent::Drain, "x", None),
        Err(TransitionError::NotFound("res-missing".into()))
    );
    // Released is sticky: releasing twice is not an error for callers, and
    // nothing leaves it.
    assert!(reg.release(&id, "gone"));
    assert!(reg.release(&id, "gone again"));
    assert!(reg
        .transition(&id, ResourceEvent::Reap, "retry", None)
        .is_err());
}

#[test]
fn entering_leaked_raises_the_leak_alarm() {
    let (_dir, reg, _log) = logged_registry();
    let id = reg.register_owned(port(9002), "t".into(), None).unwrap();
    assert!(reg
        .transition(&id, ResourceEvent::Drain, "d", None)
        .unwrap()
        .is_empty());
    let effects = reg
        .transition(
            &id,
            ResourceEvent::Abandon,
            "gave up",
            Some("foreign".into()),
        )
        .unwrap();
    assert_eq!(effects, vec![crate::lifecycle::Effect::LeakAlarm]);
    assert_eq!(reg.get(&id).unwrap().note.as_deref(), Some("foreign"));
}

#[test]
fn a_restarted_managed_process_points_its_entry_at_the_new_pid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.json");
    let reg = ResourceRegistry::at_path_as(&path, session("a"));
    let managed = |pid: u32, start: u64| ResourceHandle::Process {
        pid,
        pgid: Some(pid),
        start_time: Some(start),
        managed_id: Some("web".into()),
    };
    let id = reg
        .register_owned(
            NewResource::new(ResourceKind::Process, managed(100, 1), "web: npm run dev"),
            "t".into(),
            None,
        )
        .unwrap();
    // Another session's process with the same managed id is not ours.
    let other = ResourceRegistry::at_path_as(&path, session("b"));
    let theirs = other
        .register_owned(
            NewResource::new(ResourceKind::Process, managed(300, 3), "web"),
            "u".into(),
            None,
        )
        .unwrap();

    assert!(crate::resources::refresh_managed_process(
        &reg,
        "web",
        200,
        Some(2)
    ));
    let pgid = cfg!(unix).then_some(200);
    assert_eq!(
        reg.get(&id).unwrap().handle,
        ResourceHandle::Process {
            pid: 200,
            pgid,
            start_time: Some(2),
            managed_id: Some("web".into()),
        }
    );
    // Persisted: a reaper in a later process sees the new pid.
    let after_crash = ResourceRegistry::at_path_as(&path, session("c"));
    assert!(matches!(
        after_crash.get(&id).unwrap().handle,
        ResourceHandle::Process { pid: 200, .. }
    ));
    assert!(matches!(
        after_crash.get(&theirs).unwrap().handle,
        ResourceHandle::Process { pid: 300, .. }
    ));
    assert!(!crate::resources::refresh_managed_process(
        &reg, "unknown", 5, None
    ));
}

#[test]
fn register_owned_propagates_persist_error_and_rolls_back_in_memory_entry() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not_a_directory");
    std::fs::write(&blocker, b"file-blocking-parent-dir").unwrap();
    let unwritable_path = blocker.join("resources.json");
    let log = crate::lifecycle::EventLog::at(dir.path().join("events.jsonl"));
    let reg = ResourceRegistry::at_path_as(&unwritable_path, session("s-err"))
        .with_event_log(log.clone());

    let err = reg
        .register_owned(port(9191), "task-err".into(), None)
        .expect_err("register_owned must fail when registry file cannot be persisted");
    assert!(
        !err.to_string().is_empty(),
        "expected descriptive persistence error"
    );
    assert!(
        reg.unreleased().is_empty(),
        "failed persistence must roll back the in-memory resource entry"
    );
    assert!(
        reg.snapshot().sessions.is_empty(),
        "failed persistence must roll back session_recorded state"
    );
    assert!(
        log.read_all().0.is_empty(),
        "failed persistence must not emit a bogus registered lifecycle event"
    );
}

#[test]
fn adopt_update_transition_and_release_propagate_persist_errors_and_roll_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("resources.json");
    let log = crate::lifecycle::EventLog::at(dir.path().join("events.jsonl"));
    let reg = ResourceRegistry::at_path_as(&path, session("s-ok")).with_event_log(log.clone());

    let id = reg
        .register_owned(port(9292), "task-1".into(), None)
        .unwrap();
    let baseline_events = log.read_all().0.len();
    assert_eq!(baseline_events, 1);

    // Replace the registry file with a directory so `write_bytes_atomically` fails
    // deterministically on every OS (even as root).
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    // 1. `update`, `set_handle`, and `reown` must fail and roll back in-memory state.
    assert!(
        !reg.update(&id, |r| r.label = "mutated-label".into()),
        "update must return false on persistence failure"
    );
    assert_eq!(reg.get(&id).unwrap().label, "port");

    assert!(
        !reg.set_handle(&id, ResourceHandle::Port { port: 9999 }),
        "set_handle must return false on persistence failure"
    );
    assert_eq!(
        reg.get(&id).unwrap().handle,
        ResourceHandle::Port { port: 9292 }
    );

    assert!(
        !reg.reown(&id, "task-other".into()),
        "reown must return false on persistence failure"
    );
    assert_eq!(reg.get(&id).unwrap().owner_task, "task-1");

    // 2. `transition` must return Persist, roll back state/note, and emit no lifecycle event.
    let trans_err = reg
        .transition(
            &id,
            ResourceEvent::Drain,
            "teardown: draining",
            Some("draining-note".into()),
        )
        .expect_err("transition must fail when registry persistence fails");
    assert!(
        matches!(trans_err, TransitionError::Persist { id: ref rid, .. } if rid == &id),
        "expected TransitionError::Persist, got: {trans_err:?}"
    );
    let after_trans = reg.get(&id).unwrap();
    assert_eq!(after_trans.state, ResourceState::Live);
    assert_eq!(after_trans.note, None);
    assert_eq!(
        log.read_all().0.len(),
        baseline_events,
        "failed transition must not append a lifecycle event"
    );

    // 3. `release` must report false and keep the resource unreleased when persistence fails.
    assert!(
        !reg.release(&id, "observed exit"),
        "release must return false when registry persistence fails"
    );
    assert_eq!(reg.get(&id).unwrap().state, ResourceState::Live);
    assert_eq!(log.read_all().0.len(), baseline_events);

    // 4. `adopt` must return Err, roll back the in-memory entry, and emit no lifecycle event.
    let external = Resource {
        id: "res-adopted-fail".into(),
        kind: ResourceKind::Port,
        owner_task: "task-reaper".into(),
        owner_agent: None,
        session: "s-dead".into(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
        state: ResourceState::Orphaned,
        handle: ResourceHandle::Port { port: 7777 },
        keep: false,
        label: "orphan".into(),
        note: None,
    };
    let adopt_err = reg
        .adopt(external.clone())
        .expect_err("adopt must propagate persistence failure");
    assert!(!adopt_err.to_string().is_empty());
    assert!(
        reg.get(&external.id).is_none(),
        "failed adopt must roll back the newly inserted in-memory resource"
    );
    assert_eq!(
        log.read_all().0.len(),
        baseline_events,
        "failed adopt must not emit a bogus adopted lifecycle event"
    );

    // 5. Re-adopting an existing id when persistence fails must restore the prior record.
    let mut overwrite = reg.get(&id).unwrap();
    overwrite.label = "overwritten-label".into();
    assert!(reg.adopt(overwrite).is_err());
    assert_eq!(reg.get(&id).unwrap().label, "port");
    assert_eq!(log.read_all().0.len(), baseline_events);
}

#[tokio::test]
async fn typed_corruption_on_reads_mid_session_deletion_repair_and_reaper_banners() {
    use crate::resources::fake::FakeDriver;
    use crate::resources::reaper;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.json");
    let driver = FakeDriver::new();

    // 1. Corrupt `resources.json` surfaces `RegistryCorruptionError` on every fallible read API
    //    and `RegistryHealthStatus::Corrupted`, AND `reaper::startup_report` / `render_listing`
    //    surface an explicit `WARNING:` banner instead of claiming clean/empty.
    std::fs::write(&path, "{ broken json").unwrap();
    let reg = ResourceRegistry::at_path_as(&path, session("reader"));
    assert!(matches!(
        reg.health_status(),
        RegistryHealthStatus::Corrupted(ref err)
            if err.path == path && err.reason.contains("invalid JSON")
    ));
    let list_err = reg
        .try_list()
        .expect_err("try_list must return RegistryCorruptionError");
    assert_eq!(list_err.path, path);
    assert!(list_err.reason.contains("invalid JSON"));
    assert!(reg.try_get("res-any").is_err());
    assert!(reg.try_unreleased().is_err());
    assert!(reg.try_by_task("task-1").is_err());
    assert!(reg.try_owned_by("task-1").is_err());
    assert!(reg.try_snapshot().is_err());

    let startup = reaper::startup_report(&reg, &driver)
        .expect("startup_report must warn when resources.json is corrupt");
    assert!(startup.contains("WARNING:"), "{startup}");
    assert!(startup.contains("corrupt or unreadable"), "{startup}");

    let listing = reaper::list(&reg, &driver, false, false).await;
    assert!(listing.registry_error.is_some());
    let rendered = reaper::render_listing(&listing, false);
    assert!(rendered.contains("WARNING:"), "{rendered}");
    assert!(
        !rendered.contains("No resources recorded."),
        "corrupt registry must not render as clean 'No resources recorded.': {rendered}"
    );

    // 2. Mid-session deletion (`ErrorKind::NotFound`) resets cleanly to `Missing` state!
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        reg.health_status(),
        RegistryHealthStatus::Missing { path: path.clone() }
    );
    assert_eq!(reg.corruption_error(), None);
    assert!(reg.try_list().unwrap().is_empty());
    assert!(reaper::startup_report(&reg, &driver).is_none());

    // 3. External write from another session updates mtime/inode and is observed automatically
    //    by `try_list()` / `try_get()` without calling `snapshot()`.
    let writer = ResourceRegistry::at_path_as(&path, session("writer"));
    let ext_id = writer
        .register_owned(port(7171), "task-ext".into(), None)
        .unwrap();
    assert_eq!(
        reg.health_status(),
        RegistryHealthStatus::Healthy { path: path.clone() }
    );
    assert_eq!(reg.try_list().unwrap().len(), 1);
    assert_eq!(
        reg.try_get(&ext_id).unwrap().unwrap().owner_task,
        "task-ext"
    );
    assert_eq!(reg.try_by_task("task-ext").unwrap().len(), 1);

    // 4. Mid-session corruption after loading latches `Corrupted` while refusing overwrites,
    //    and mid-session repair restores `Healthy` and allows writes again.
    std::fs::write(&path, "{ mid-session corruption").unwrap();
    assert!(reg.try_list().is_err());
    assert!(reg
        .register_owned(port(7272), "task-blocked".into(), None)
        .is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{ mid-session corruption"
    );

    // Operator repairs `resources.json` on disk:
    std::fs::write(&path, "{\"version\":1,\"sessions\":[],\"resources\":[]}").unwrap();
    assert_eq!(
        reg.health_status(),
        RegistryHealthStatus::Healthy { path: path.clone() }
    );
    assert!(reg.try_list().unwrap().is_empty());
    let recovered_id = reg
        .register_owned(port(7373), "task-recovered".into(), None)
        .expect("repaired resources.json must accept writes again");
    assert!(reg.try_get(&recovered_id).unwrap().is_some());

    // 5. Mid-session deletion while live in-memory entries are tracked preserves ALL live
    //    (`!is_released()`) entries (both touched and untouched sibling-session entries) while
    //    clearing released entries from the deleted disk file.
    let ext_live = writer
        .register_owned(port(7474), "task-ext-2".into(), None)
        .unwrap();
    let ext_released = writer
        .register_owned(port(7575), "task-ext-released".into(), None)
        .unwrap();
    assert!(writer.release(&ext_released, "completed before unlink"));
    assert!(reg.try_get(&ext_live).unwrap().is_some());
    assert!(reg
        .try_get(&ext_released)
        .unwrap()
        .unwrap()
        .state
        .is_released());
    std::fs::remove_file(&path).unwrap();
    assert!(
        reg.try_get(&recovered_id).unwrap().is_some(),
        "active unreleased entry touched by this session must survive mid-session file deletion"
    );
    assert!(
        reg.try_get(&ext_live).unwrap().is_some(),
        "untouched live entry from sibling session must survive unexpected mid-session file deletion"
    );
    assert!(
        reg.try_get(&ext_released).unwrap().is_none(),
        "released external entry from deleted file must be cleared"
    );
}

#[test]
fn untouched_live_record_survives_unexpected_mid_session_unlink_and_repersists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("resources.json");

    // Session A registers a live container/process record and a released record.
    let session_a = ResourceRegistry::at_path_as(&path, session("session-a"));
    let live_a = session_a
        .register_owned(
            NewResource::new(
                ResourceKind::Container,
                ResourceHandle::Container {
                    runtime: "docker".into(),
                    id: "ctr-live-session-a".into(),
                    task_label: "task-a".into(),
                    run_label: None,
                },
                "worker-container",
            ),
            "task-a".into(),
            Some("agent-a".into()),
        )
        .unwrap();
    let released_a = session_a
        .register_owned(port(6161), "task-a-done".into(), None)
        .unwrap();
    assert!(session_a.release(&released_a, "test: finished"));

    // Session B loads `resources.json` without touching `live_a`.
    let session_b = ResourceRegistry::at_path_as(&path, session("session-b"));
    assert_eq!(
        session_b.try_get(&live_a).unwrap().unwrap().state,
        ResourceState::Live
    );
    assert!(session_b
        .try_get(&released_a)
        .unwrap()
        .unwrap()
        .state
        .is_released());

    // `resources.json` disappears unexpectedly mid-session.
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        session_b.health_status(),
        RegistryHealthStatus::Missing { path: path.clone() }
    );

    // Session B reads (`try_list` / `try_unreleased` / `try_get`) still preserve `live_a`
    // while pruning the already-released `released_a`.
    assert_eq!(session_b.try_unreleased().unwrap().len(), 1);
    assert_eq!(session_b.try_list().unwrap().len(), 1);
    assert_eq!(
        session_b.try_get(&live_a).unwrap().unwrap().owner_task,
        "task-a"
    );
    assert!(session_b.try_get(&released_a).unwrap().is_none());

    // Session B subsequently persists its own resource: `resources.json` is recreated on disk
    // WITH Session A's untouched live record and session metadata intact!
    let live_b = session_b
        .register_owned(port(6262), "task-b".into(), None)
        .unwrap();

    let session_c = ResourceRegistry::at_path_as(&path, session("session-c"));
    let from_disk_a = session_c
        .try_get(&live_a)
        .unwrap()
        .expect("session A's untouched live record must be re-persisted by session B");
    assert_eq!(from_disk_a.state, ResourceState::Live);
    assert_eq!(from_disk_a.session, "session-a");
    assert_eq!(
        session_c.try_get(&live_b).unwrap().unwrap().state,
        ResourceState::Live
    );
    let session_ids: Vec<_> = session_c
        .snapshot()
        .sessions
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert!(
        session_ids.iter().any(|id| id == "session-a")
            && session_ids.iter().any(|id| id == "session-b"),
        "expected both session-a and session-b in re-persisted sessions: {session_ids:?}"
    );
}
