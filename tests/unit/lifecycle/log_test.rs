use super::*;

fn rec(id: &str, from: Option<&str>, to: &str) -> TransitionRecord {
    TransitionRecord::now(Entity::Task, id, from, to, Some("start"), "cause")
}

#[test]
fn round_trips_records_in_append_order() {
    let dir = tempfile::tempdir().unwrap();
    let log = EventLog::at(dir.path().join("nested").join("events.jsonl"));
    log.append(&rec("a", None, "queued"), false);
    log.append(&rec("a", Some("queued"), "planning"), true);
    let (records, skipped) = log.read_all();
    assert_eq!(skipped, 0);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].to, "queued");
    assert_eq!(records[0].from, None);
    assert_eq!(records[1].from.as_deref(), Some("queued"));
    // Wire format: the required fields are always present, `from` as null.
    let text = std::fs::read_to_string(log.path().unwrap()).unwrap();
    let first: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    for key in ["ts", "entity", "id", "from", "to", "cause"] {
        assert!(first.get(key).is_some(), "missing {key}: {first}");
    }
    assert!(first["from"].is_null());
    assert_eq!(first["entity"], "task");
}

#[cfg(unix)]
#[test]
fn log_file_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let log = EventLog::at(dir.path().join("events.jsonl"));
    log.append(&rec("a", None, "queued"), false);
    let mode = std::fs::metadata(log.path().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "mode {mode:o}");
}

#[test]
fn disabled_log_records_and_reads_nothing() {
    let log = EventLog::disabled();
    log.append(&rec("a", None, "queued"), true);
    assert!(log.path().is_none());
    assert_eq!(log.read_all(), (Vec::new(), 0));
}

#[test]
fn unwritable_location_never_fails_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    // A regular file where the log's parent directory should be.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let log = EventLog::at(blocker.join("events.jsonl"));
    log.append(&rec("a", None, "queued"), true); // must not panic
    assert_eq!(log.read_all().0.len(), 0);
}

#[test]
fn malformed_lines_are_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let log = EventLog::at(&path);
    log.append(&rec("a", None, "queued"), false);
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("{not json\n\n");
    std::fs::write(&path, text).unwrap();
    log.append(&rec("a", Some("queued"), "planning"), false);
    let (records, skipped) = log.read_all();
    assert_eq!(records.len(), 2);
    assert_eq!(skipped, 1);
}

#[test]
fn rotates_once_past_the_size_cap_and_reads_both_generations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let log = EventLog::at(&path);
    log.append(&rec("old", None, "queued"), false);
    // Pad the file past the cap (the NUL padding reads back as one
    // unparseable, skipped line).
    let f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    f.set_len(MAX_LOG_BYTES + 10).unwrap();
    drop(f);
    log.append(&rec("new", None, "queued"), false);
    assert!(dir.path().join("events.jsonl.1").exists());
    assert!(std::fs::metadata(&path).unwrap().len() < 1024);
    let (records, skipped) = log.read_all();
    assert_eq!(skipped, 1);
    let ids: Vec<&str> = records.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["old", "new"], "rotated generation is read first");
}

#[test]
fn cause_is_scrubbed_single_line_and_capped() {
    let r = TransitionRecord::now(
        Entity::Task,
        "a",
        None,
        "failed",
        Some("fail"),
        "API error: key sk-abc12345defghijk rejected\nsecond line",
    );
    assert!(!r.cause.contains("sk-abc12345defghijk"), "{}", r.cause);
    assert!(!r.cause.contains("second line"));
    let long = "x".repeat(1000);
    let r = TransitionRecord::now(Entity::Task, "a", None, "failed", None, &long);
    assert_eq!(r.cause.chars().count(), MAX_CAUSE_CHARS);
    assert!(r.cause.ends_with('…'));
}

#[test]
fn test_builds_default_to_a_temp_dir_not_the_home_log() {
    if std::env::var_os(EVENT_LOG_ENV).is_some() {
        return; // an explicit override wins; nothing to check here
    }
    let log = EventLog::default_location();
    let path = log.path().expect("enabled by default");
    assert!(path.starts_with(std::env::temp_dir()), "{}", path.display());
    assert!(path.ends_with("events.jsonl"));
}

#[test]
fn read_all_detailed_distinguishes_missing_generations_from_real_read_errors() {
    let dir = tempfile::tempdir().unwrap();
    let missing = EventLog::at(dir.path().join("events.jsonl"));
    let (recs, skipped, errs) = missing.read_all_detailed();
    assert!(recs.is_empty());
    assert_eq!(skipped, 0);
    assert!(
        errs.is_empty(),
        "absent log must not report read errors: {errs:?}"
    );

    // Non-regular directory occupying `events.jsonl` is a real read error, not NotFound.
    let bad_path = dir.path().join("dir_as_log.jsonl");
    std::fs::create_dir(&bad_path).unwrap();
    let bad_log = EventLog::at(&bad_path);
    let (recs2, _, errs2) = bad_log.read_all_detailed();
    assert!(recs2.is_empty());
    assert_eq!(errs2.len(), 1, "expected 1 read error, got: {errs2:?}");
    assert!(
        bad_log.last_state(Entity::Task, "t1").is_err(),
        "unreadable current generation must fail last_state instead of returning Ok(None)"
    );

    // Partial generation (readable `.1` rotated file + unreadable current file) must ALSO fail
    // `last_state` instead of returning the stale rotated state!
    let partial_path = dir.path().join("partial.jsonl");
    let partial_rotated = dir.path().join("partial.jsonl.1");
    let partial_log = EventLog::at(&partial_path);
    partial_log.append(&rec("t1", None, "interrupted"), false);
    std::fs::rename(&partial_path, &partial_rotated).unwrap();
    std::fs::create_dir(&partial_path).unwrap();
    assert!(
        partial_log.last_state(Entity::Task, "t1").is_err(),
        "unreadable current generation with readable rotated .1 must fail last_state"
    );

    // Corrupt JSONL line must also fail `last_state` and `read_all_strict`.
    let corrupt_path = dir.path().join("corrupt.jsonl");
    std::fs::write(&corrupt_path, "{not-json}\n").unwrap();
    let corrupt_log = EventLog::at(&corrupt_path);
    assert!(corrupt_log.last_state(Entity::Task, "t1").is_err());
    assert!(corrupt_log.read_all_strict().is_err());

    // Mixed valid + corrupt lines must ALSO fail `read_all_strict`.
    let mixed_path = dir.path().join("mixed.jsonl");
    let mixed_log = EventLog::at(&mixed_path);
    mixed_log.append(&rec("t1", None, "interrupted"), false);
    let mut mixed_raw = std::fs::read_to_string(&mixed_path).unwrap();
    mixed_raw.push_str("{corrupt-later-transition\n");
    std::fs::write(&mixed_path, mixed_raw).unwrap();
    let strict_err = mixed_log.read_all_strict().unwrap_err();
    assert!(
        strict_err.contains("1 unparseable JSONL line(s)"),
        "{strict_err}"
    );
}

#[cfg(unix)]
#[test]
fn append_refuses_symlinks_on_log_rotated_sibling_and_selfware_parent() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Live symlink `events.jsonl` must not be appended through to its target.
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, "untouched\n").unwrap();
    let link_log_path = dir.path().join("linked_events.jsonl");
    std::os::unix::fs::symlink(&outside, &link_log_path).unwrap();
    let link_log = EventLog::at(&link_log_path);
    assert!(
        link_log
            .try_append(&rec("a", None, "queued"), false)
            .is_err(),
        "symlinked events.jsonl must be refused"
    );
    link_log.append(&rec("a", None, "queued"), false);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "untouched\n");

    // 2. Symlinked rotated sibling `events.jsonl.1` must be refused before any write/rotation.
    let rot_log_path = dir.path().join("rot_events.jsonl");
    let rot_sibling = dir.path().join("rot_events.jsonl.1");
    std::os::unix::fs::symlink(&outside, &rot_sibling).unwrap();
    let rot_log = EventLog::at(&rot_log_path);
    assert!(
        rot_log
            .try_append(&rec("a", None, "queued"), false)
            .is_err(),
        "symlinked rotated sibling events.jsonl.1 must be refused"
    );
    assert!(!rot_log_path.exists());
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "untouched\n");

    // 3. Symlinked `.selfware` parent directory must be refused for both writes and reads.
    let real_dir = dir.path().join("real_state");
    std::fs::create_dir_all(&real_dir).unwrap();
    let fake_selfware = dir.path().join(".selfware");
    std::os::unix::fs::symlink(&real_dir, &fake_selfware).unwrap();
    let selfware_log = EventLog::at(fake_selfware.join("state").join("events.jsonl"));
    assert!(
        selfware_log
            .try_append(&rec("a", None, "queued"), false)
            .is_err(),
        "symlinked .selfware parent must be refused on write"
    );
    assert!(
        selfware_log.read_all_strict().is_err(),
        "symlinked .selfware parent must be refused on read"
    );
}
