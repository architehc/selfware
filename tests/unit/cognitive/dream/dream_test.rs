use super::*;
use tempfile::tempdir;

#[test]
fn test_dream_trigger_default() {
    let trigger = DreamTrigger::default();
    assert_eq!(trigger.min_hours_since_last, 24);
    assert_eq!(trigger.min_sessions_since_last, 5);
}

#[test]
fn test_dream_trigger_builder() {
    let trigger = DreamTrigger::new().with_min_hours(48).with_min_sessions(10);
    assert_eq!(trigger.min_hours_since_last, 48);
    assert_eq!(trigger.min_sessions_since_last, 10);
}

#[test]
fn test_dream_state_gate_checks() {
    let trigger = DreamTrigger::default();

    // New state should not pass gates (0 hours, 0 sessions)
    let state = DreamState::new();
    assert!(!state.should_run_dream_check_gates(&trigger));

    // State with enough hours but not enough sessions
    let mut state = DreamState::new();
    state.last_dream_timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - (25 * 3600); // 25 hours ago
    assert!(!state.should_run_dream_check_gates(&trigger));

    // State with enough sessions but not enough hours
    let mut state = DreamState::new();
    state.sessions_since_last_dream = 10;
    assert!(!state.should_run_dream_check_gates(&trigger));

    // State with both requirements met
    let mut state = DreamState::new();
    state.last_dream_timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - (25 * 3600);
    state.sessions_since_last_dream = 5;
    assert!(state.should_run_dream_check_gates(&trigger));
}

#[test]
fn test_should_run_dream_with_lock() {
    let trigger = DreamTrigger::default();
    let mut state = DreamState::new();

    // Set up state to pass gates 1 and 2
    state.last_dream_timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - (25 * 3600);
    state.sessions_since_last_dream = 5;

    // Should acquire lock and return true
    assert!(should_run_dream(&mut state, &trigger));
    assert!(state.consolidation_lock);

    // Should fail now because lock is held
    assert!(!should_run_dream(&mut state, &trigger));

    // Release lock
    state.release_consolidation_lock();
    assert!(!state.consolidation_lock);

    // Should succeed again
    assert!(should_run_dream(&mut state, &trigger));
}

#[test]
fn test_dream_state_persistence() {
    let dir = tempdir().unwrap();
    let mut state = DreamState::new();
    state.last_dream_timestamp = 12345;
    state.sessions_since_last_dream = 3;
    state.dream_count = 5;

    // Save state
    state.save(dir.path()).unwrap();

    // Load state
    let loaded = DreamState::load(dir.path()).unwrap();
    assert_eq!(loaded.last_dream_timestamp, 12345);
    assert_eq!(loaded.sessions_since_last_dream, 3);
    assert_eq!(loaded.dream_count, 5);
    assert!(!loaded.consolidation_lock);
}

#[test]
fn test_memory_entry_parse() {
    let entry =
        MemoryEntry::parse("- [2026-03-31] Project uses tokio", &MemorySection::Facts).unwrap();
    assert_eq!(entry.date, Some("2026-03-31".to_string()));
    assert_eq!(entry.content, "Project uses tokio");

    let entry = MemoryEntry::parse(
        "- Always use 4-space indentation",
        &MemorySection::Preferences,
    )
    .unwrap();
    assert_eq!(entry.date, None);
    assert_eq!(entry.content, "Always use 4-space indentation");

    assert!(MemoryEntry::parse("", &MemorySection::Facts).is_none());
    assert!(MemoryEntry::parse("## Header", &MemorySection::Facts).is_none());
    assert!(
        MemoryEntry::parse(
            "I cannot consolidate these memories without additional context.",
            &MemorySection::Facts
        )
        .is_none(),
        "non-bullet LLM prose must never be coerced into a Facts entry"
    );
    assert!(MemoryEntry::parse("-   ", &MemorySection::Facts).is_none());
}

#[test]
fn test_memory_store_parse_and_format() {
    let content = r#"# Project Memory

## Facts (consolidated)
- [2026-03-31] Project uses tokio for async runtime
- [2026-03-30] Prefer anyhow::Result over custom errors

## Preferences (user-defined)
- Always use 4-space indentation
- Never commit without tests

## Architecture Decisions
- Chose HNSW over flat vector search for performance
"#;

    let store = MemoryStore::parse(content);
    assert_eq!(store.entries.len(), 5); // 2 facts + 2 preferences + 1 architecture
    assert_eq!(
        store.sections.get(&MemorySection::Facts).map(|v| v.len()),
        Some(2)
    );
    assert_eq!(
        store
            .sections
            .get(&MemorySection::Preferences)
            .map(|v| v.len()),
        Some(2)
    );
    assert_eq!(
        store
            .sections
            .get(&MemorySection::ArchitectureDecisions)
            .map(|v| v.len()),
        Some(1)
    );

    // Format and re-parse should give same structure
    let reformatted = store.format();
    let reparsed = MemoryStore::parse(&reformatted);
    assert_eq!(reparsed.entries.len(), store.entries.len());
}

#[test]
fn test_memory_entry_is_stale() {
    // Old entry (100 days ago)
    let old_date = (chrono::Local::now() - chrono::Duration::days(100))
        .format("%Y-%m-%d")
        .to_string();
    let old_entry = MemoryEntry {
        date: Some(old_date.clone()),
        content: "Old fact".to_string(),
        section: MemorySection::Facts,
        raw_line: format!("- [{}] Old fact", old_date),
    };
    assert!(old_entry.is_stale(90));

    // Recent entry (10 days ago)
    let recent_date = (chrono::Local::now() - chrono::Duration::days(10))
        .format("%Y-%m-%d")
        .to_string();
    let recent_entry = MemoryEntry {
        date: Some(recent_date.clone()),
        content: "Recent fact".to_string(),
        section: MemorySection::Facts,
        raw_line: format!("- [{}] Recent fact", recent_date),
    };
    assert!(!recent_entry.is_stale(90));

    // Undated entry is never stale
    let undated_entry = MemoryEntry {
        date: None,
        content: "Preference".to_string(),
        section: MemorySection::Preferences,
        raw_line: "- Preference".to_string(),
    };
    assert!(!undated_entry.is_stale(90));
}

#[test]
fn test_memory_store_prune_stale() {
    // Dates are computed relative to today so the test is not a time-bomb:
    // a hardcoded "recent" date eventually ages past the 90-day threshold and
    // the test starts failing on wall-clock alone (observed 2026-07: a
    // 2026-03-31 fixture became 96 days old and was pruned unexpectedly).
    let old_date = (chrono::Local::now() - chrono::Duration::days(200))
        .format("%Y-%m-%d")
        .to_string();
    let recent_date = (chrono::Local::now() - chrono::Duration::days(10))
        .format("%Y-%m-%d")
        .to_string();
    let content = format!(
            "# Project Memory\n\n## Facts (consolidated)\n- [{}] Very old fact\n- [{}] Recent fact\n\n## Preferences (user-defined)\n- Always use spaces\n",
            old_date, recent_date
        );

    let mut store = MemoryStore::parse(&content);
    let removed = store.prune_stale(90);
    assert_eq!(removed, 1);
    assert_eq!(store.entries.len(), 2);
}

#[test]
fn test_generate_consolidation_prompt() {
    let memories = vec![
        MemoryEntry {
            date: Some("2026-03-31".to_string()),
            content: "Project uses tokio".to_string(),
            section: MemorySection::Facts,
            raw_line: "- [2026-03-31] Project uses tokio".to_string(),
        },
        MemoryEntry {
            date: None,
            content: "Use 4-space indent".to_string(),
            section: MemorySection::Preferences,
            raw_line: "- Use 4-space indent".to_string(),
        },
    ];

    let prompt = generate_consolidation_prompt(&memories);
    assert!(prompt.contains("Project uses tokio"));
    assert!(prompt.contains("memory consolidation"));
    assert!(prompt.contains("Facts (consolidated)"));
}

#[test]
fn test_dream_config_default() {
    let config = DreamConfig::default();
    assert_eq!(config.max_memory_lines, 200);
    assert_eq!(config.max_memory_size, 25 * 1024);
    assert_eq!(config.stale_memory_days, 90);
}

#[test]
fn test_dream_phase_display() {
    assert_eq!(DreamPhase::Orient.to_string(), "Orient");
    assert_eq!(DreamPhase::Consolidate.to_string(), "Consolidate");
}

#[cfg(unix)]
#[test]
fn test_dream_lock_reclaims_dead_pid_and_orphaned_own_pid_while_protecting_live_lock() {
    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("dream.lock");

    // 1. Dead PID in dream.lock: load reports unlocked and acquire reclaims atomically.
    std::fs::write(&lock_path, "99999999\n1000\n").unwrap();
    let mut state = DreamState::load(dir.path()).unwrap();
    assert!(
        !state.consolidation_lock,
        "dead PID dream.lock must not report active consolidation"
    );
    assert!(
        state.acquire_consolidation_lock(),
        "stale dead-PID dream.lock must be reclaimed"
    );

    // 2. While held in-process, a second state in the same process is blocked.
    let mut concurrent = DreamState::load(dir.path()).unwrap();
    assert!(
        concurrent.consolidation_lock,
        "live in-process lock must be observed as active"
    );
    assert!(
        !concurrent.acquire_consolidation_lock(),
        "concurrent in-process acquire must be refused"
    );

    // Release active lock cleanly.
    state.release_consolidation_lock();
    assert!(!lock_path.exists());

    // 3. Orphaned own-PID lock file (e.g. left behind after an aborted detached task):
    std::fs::write(&lock_path, format!("{}\n1000\n", std::process::id())).unwrap();
    let mut after_abort = DreamState::load(dir.path()).unwrap();
    assert!(!after_abort.consolidation_lock);
    assert!(
        after_abort.acquire_consolidation_lock(),
        "orphaned own-PID dream.lock must be reclaimed when no in-process consolidation is active"
    );
    after_abort.release_consolidation_lock();
}

#[test]
fn test_dream_lock_generation_checked_release_does_not_delete_newer_lock() {
    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("dream.lock");

    // Acquire generation 1 via a guard.
    let guard1 = acquire_dream_lock_guard(&lock_path).expect("first acquire must succeed");
    let gen1 = guard1.generation().to_string();

    // Simulate generation 1 being superseded by a newer dream (e.g. reclaimed after expiry):
    // manually drop its registry entry and overwrite dream.lock via a fresh acquire.
    {
        let mut active = active_dream_locks().lock().unwrap();
        active.retain(|_, g| g != &gen1);
    }
    std::fs::remove_file(&lock_path).unwrap();

    let guard2 = acquire_dream_lock_guard(&lock_path).expect("second acquire must succeed");
    let gen2 = guard2.generation().to_string();
    assert_ne!(
        gen1, gen2,
        "each lock acquisition must stamp a unique generation"
    );

    // Dropping the stale guard1 must NOT remove guard2's file or registry entry.
    drop(guard1);
    assert!(
        lock_path.exists(),
        "stale guard drop must not unlink a newer dream's lock file"
    );
    assert!(
        is_dream_lock_active(&lock_path),
        "stale guard drop must not clear a newer dream's active lock registration"
    );

    // Explicitly attempting to release with gen1 must also return false and keep gen2 intact.
    assert!(!release_dream_lock_with_generation(&lock_path, &gen1));
    assert!(lock_path.exists());
    assert!(is_dream_lock_active(&lock_path));

    // Dropping guard2 (matching generation) cleanly removes the lock.
    drop(guard2);
    assert!(!lock_path.exists());
    assert!(!is_dream_lock_active(&lock_path));
}

#[cfg(unix)]
#[test]
fn test_dream_lock_reclaims_stale_timestamp_even_when_pid_is_live_reused() {
    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("dream.lock");

    struct KillReapGuard(Option<std::process::Child>);
    impl Drop for KillReapGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    // Spawn a real live child process so we have a guaranteed live non-self PID.
    let child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep child for live-PID test");
    let live_other_pid = child.id();
    let _child_guard = KillReapGuard(Some(child));

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    // 1. Fresh timestamp + live other PID -> MUST stay active and block acquisition.
    std::fs::write(
        &lock_path,
        format!("{live_other_pid}\n{now}\nexternal-fresh-gen\n"),
    )
    .unwrap();
    assert!(
        is_dream_lock_active(&lock_path),
        "fresh lock held by a live other PID must remain active"
    );
    let mut blocked = DreamState::load(dir.path()).unwrap();
    assert!(blocked.consolidation_lock);
    assert!(!blocked.acquire_consolidation_lock());

    // 2. Stale timestamp (> MAX_DREAM_LOCK_AGE_SECS) + SAME live other PID (PID reuse)
    //    -> MUST be treated as stale and reclaimed!
    let stale_ts = now.saturating_sub(MAX_DREAM_LOCK_AGE_SECS + 60);
    std::fs::write(
        &lock_path,
        format!("{live_other_pid}\n{stale_ts}\nexternal-stale-gen\n"),
    )
    .unwrap();
    assert!(
        !is_dream_lock_active(&lock_path),
        "expired timestamp lock must be reclaimable even when its PID is alive (PID reuse)"
    );
    let mut reclaimed = DreamState::load(dir.path()).unwrap();
    assert!(!reclaimed.consolidation_lock);
    assert!(
        reclaimed.acquire_consolidation_lock(),
        "stale-timestamp live-PID lock must be reclaimed"
    );
    reclaimed.release_consolidation_lock();
}

#[test]
fn test_dream_lock_concurrent_in_process_acquires_grant_exclusively_one() {
    use std::sync::{Arc, Barrier};

    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("dream.lock");

    // Repeat rounds across empty, dead-PID stale, and orphaned own-PID stale states
    // to exercise concurrent acquire_consolidation_lock / stale-reclaim races.
    for round in 0..9 {
        match round % 3 {
            0 => {
                let _ = std::fs::remove_file(&lock_path);
            }
            1 => {
                std::fs::write(&lock_path, "99999999\n1000\nstale-dead-pid-gen\n").unwrap();
            }
            _ => {
                std::fs::write(
                    &lock_path,
                    format!("{}\n1000\norphaned-own-pid-gen\n", std::process::id()),
                )
                .unwrap();
            }
        }

        let threads = 12usize;
        let barrier = Arc::new(Barrier::new(threads));
        let mut handles = Vec::with_capacity(threads);

        for idx in 0..threads {
            let barrier = Arc::clone(&barrier);
            let base = dir.path().to_path_buf();
            let path = lock_path.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                if idx % 2 == 0 {
                    acquire_dream_lock_guard(&path)
                } else {
                    let mut st = DreamState::load(&base).unwrap();
                    if st.acquire_consolidation_lock() {
                        st.take_consolidation_lock_guard()
                    } else {
                        None
                    }
                }
            }));
        }

        let guards: Vec<_> = handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .collect();
        assert_eq!(
            guards.len(),
            1,
            "round {round}: exactly one concurrent acquirer/reclaimer must win dream.lock"
        );
        assert!(is_dream_lock_active(&lock_path));
        drop(guards);
        assert!(!lock_path.exists());
    }
}

#[test]
fn test_memory_store_cap_size_evicts_oldest_non_facts_when_preferences_exceed_caps() {
    let mut raw = String::from("# Project Memory\n\n## Facts (consolidated)\n- [2026-07-01] Fact 1\n\n## Preferences (user-defined)\n");
    for i in 1..=20 {
        raw.push_str(&format!(
            "- Preference rule number {i} with detailed guidance\n"
        ));
    }
    raw.push_str("\n## Architecture Decisions\n");
    for i in 1..=10 {
        raw.push_str(&format!(
            "- Architecture decision {i} keeping module boundaries strict\n"
        ));
    }

    let mut store = MemoryStore::parse(&raw);
    assert_eq!(store.entries.len(), 31);

    let removed = store.cap_size(14, 420);
    assert!(removed > 0);
    let formatted = store.format();
    assert!(
        formatted.lines().count() <= 14,
        "formatted lines ({}) must be <= max_lines (14):\n{formatted}",
        formatted.lines().count()
    );
    assert!(
        formatted.len() <= 420,
        "formatted bytes ({}) must be <= max_bytes (420):\n{formatted}",
        formatted.len()
    );
    // Oldest preferences were dropped before newer architecture decisions.
    assert!(!formatted.contains("Preference rule number 1 "));
    assert!(formatted.contains("Architecture decision 10"));
}
