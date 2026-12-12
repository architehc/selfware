use super::*;
use tempfile::tempdir;

#[tokio::test]
async fn session_logger_writes_and_reads_recent_events() {
    let dir = tempdir().unwrap();
    let logger = SessionLogger::new_in("session-test", dir.path().to_path_buf())
        .await
        .unwrap();
    let path = logger.path().to_path_buf();

    logger.log(SessionLogEvent {
        timestamp: Utc::now(),
        session_id: String::new(),
        event_type: SessionEventType::SessionStart,
        task_id: None,
        tool_name: None,
        input: None,
        arguments: None,
        result: None,
        success: Some(true),
        duration_ms: None,
        details: Some(json!({"model": "test-model"})),
    });
    logger.log(SessionLogEvent {
        timestamp: Utc::now(),
        session_id: String::new(),
        event_type: SessionEventType::ToolCall,
        task_id: Some("task-1".to_string()),
        tool_name: Some("shell_exec".to_string()),
        input: None,
        arguments: Some("{\"command\":\"echo hi\"}".to_string()),
        result: Some("{\"exit_code\":0}".to_string()),
        success: Some(true),
        duration_ms: Some(12),
        details: None,
    });

    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    let events = SessionLogger::read_recent(&path, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_type, SessionEventType::SessionStart);
    assert_eq!(events[1].event_type, SessionEventType::ToolCall);
    assert_eq!(events[1].tool_name.as_deref(), Some("shell_exec"));
    assert_eq!(events[1].session_id, "session-test");
}

#[tokio::test]
async fn session_logger_redacts_secrets_in_tool_call_fields() {
    let dir = tempdir().unwrap();
    let logger = SessionLogger::new_in("session-redact-test", dir.path().to_path_buf())
        .await
        .unwrap();
    let path = logger.path().to_path_buf();

    logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ToolCall,
            task_id: Some("task-1".to_string()),
            tool_name: Some("shell_exec".to_string()),
            input: Some("Authorization: Bearer sk-live-abcdefghijklmnop".to_string()),
            arguments: Some(
                r#"{"command":"curl -H 'Authorization: Bearer sk-live-abcdefghijklmnop' https://api.example.com"}"#
                    .to_string(),
            ),
            result: Some(r#"{"error":"password=hunter2 invalid"}"#.to_string()),
            success: Some(false),
            duration_ms: Some(12),
            details: Some(json!({"raw_response": "token-abcdefghijklmnop leaked here"})),
        });

    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    // Check both the in-memory ring buffer (recent_events) and what
    // actually landed on disk -- both flow through the same `log()`.
    for events in [
        logger.recent_events(10),
        SessionLogger::read_recent(&path, 10).await.unwrap(),
    ] {
        assert_eq!(events.len(), 1);
        let event = &events[0];
        let input = event.input.as_deref().unwrap();
        let arguments = event.arguments.as_deref().unwrap();
        let result = event.result.as_deref().unwrap();
        let details = event.details.as_ref().unwrap().to_string();

        assert!(!input.contains("sk-live-abcdefghijklmnop"), "{input}");
        assert!(
            !arguments.contains("sk-live-abcdefghijklmnop"),
            "{arguments}"
        );
        assert!(!result.contains("hunter2"), "{result}");
        assert!(!details.contains("token-abcdefghijklmnop"), "{details}");

        assert!(input.contains("[REDACTED]"));
        assert!(arguments.contains("[REDACTED]"));
        assert!(result.contains("[REDACTED]"));
        assert!(details.contains("[REDACTED]"));
    }
}

#[test]
fn session_event_serializes_as_jsonl() {
    let event = SessionLogEvent {
        timestamp: Utc::now(),
        session_id: "session-1".to_string(),
        event_type: SessionEventType::ToolValidationFailed,
        task_id: Some("task-1".to_string()),
        tool_name: Some("shell_exec".to_string()),
        input: None,
        arguments: Some("{broken".to_string()),
        result: Some("Invalid JSON".to_string()),
        success: Some(false),
        duration_ms: None,
        details: Some(json!({"call_id": "call-1"})),
    };

    let encoded = serde_json::to_string(&event).unwrap();
    assert!(encoded.contains("\"tool_validation_failed\""));
    assert!(encoded.contains("\"shell_exec\""));
    assert!(encoded.contains("\"call-1\""));
}

#[test]
fn prune_session_logs_dir_caps_count_and_bytes_and_protects_active_session() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 1..=4 {
        let p = tmp.path().join(format!("sess-0{i}.jsonl"));
        std::fs::write(&p, vec![b'x'; 2048]).unwrap();
    }
    let (removed, reclaimed) = prune_session_logs_dir(tmp.path(), 2, 4096, Some("sess-01.jsonl"));
    assert_eq!(removed, 2);
    assert_eq!(reclaimed, 4096);
    assert!(tmp.path().join("sess-01.jsonl").exists());
    assert!(tmp.path().join("sess-04.jsonl").exists());
}

#[tokio::test]
async fn session_logger_session_end_reports_failure_when_events_dropped_or_unwritable() {
    let dir = tempdir().unwrap();

    // Case 1: target JSONL path is occupied by a directory so writer_loop open fails.
    std::fs::create_dir(dir.path().join("blocked-open.jsonl")).unwrap();
    let broken_logger = SessionLogger::new_in("blocked-open", dir.path().to_path_buf())
        .await
        .unwrap();
    tokio::time::sleep(tokio::time::Duration::from_millis(40)).await;

    broken_logger.log(SessionLogEvent {
        timestamp: Utc::now(),
        session_id: String::new(),
        event_type: SessionEventType::SessionStart,
        task_id: None,
        tool_name: None,
        input: None,
        arguments: None,
        result: None,
        success: Some(true),
        duration_ms: None,
        details: None,
    });
    broken_logger.log(SessionLogEvent {
        timestamp: Utc::now(),
        session_id: String::new(),
        event_type: SessionEventType::SessionEnd,
        task_id: None,
        tool_name: None,
        input: None,
        arguments: None,
        result: None,
        success: Some(true),
        duration_ms: None,
        details: Some(json!({"message_count": 1})),
    });
    tokio::time::sleep(tokio::time::Duration::from_millis(40)).await;

    assert!(broken_logger.write_failures() >= 1);
    let recent = broken_logger.recent_events(10);
    let end_recent = recent
        .iter()
        .find(|e| e.event_type == SessionEventType::SessionEnd)
        .expect("SessionEnd in recent buffer");
    assert_eq!(
        end_recent.success,
        Some(false),
        "SessionEnd must not report success=true when log writes failed"
    );
    assert!(
        end_recent
            .details
            .as_ref()
            .and_then(|d| d.get("dropped_log_events"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            >= 1,
        "SessionEnd details must record dropped_log_events: {:?}",
        end_recent.details
    );

    // Case 2: earlier write/serialize drop on an active logger marks on-disk SessionEnd failed too.
    let partially_dropped = SessionLogger::new_in("partial-drop", dir.path().to_path_buf())
        .await
        .unwrap();
    partially_dropped
        .dropped_events
        .fetch_add(2, std::sync::atomic::Ordering::SeqCst);
    partially_dropped.log(SessionLogEvent {
        timestamp: Utc::now(),
        session_id: String::new(),
        event_type: SessionEventType::SessionEnd,
        task_id: None,
        tool_name: None,
        input: None,
        arguments: None,
        result: None,
        success: Some(true),
        duration_ms: None,
        details: Some(json!({"message_count": 3})),
    });
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    let on_disk = SessionLogger::read_recent(partially_dropped.path(), 10)
        .await
        .unwrap();
    assert_eq!(on_disk.len(), 1);
    assert_eq!(on_disk[0].event_type, SessionEventType::SessionEnd);
    assert_eq!(on_disk[0].success, Some(false));
    assert_eq!(
        on_disk[0]
            .details
            .as_ref()
            .and_then(|d| d.get("dropped_log_events"))
            .and_then(|v| v.as_u64()),
        Some(2)
    );
}

#[test]
fn should_sweep_test_temp_dir_protects_live_pids_and_recent_dirs() {
    let my_pid = std::process::id();
    assert!(!should_sweep_test_temp_dir(
        &format!("selfware-test-{my_pid}-session-logs"),
        my_pid,
        true
    ));
    assert!(!should_sweep_test_temp_dir(
        &format!("selfware-test-session-logs-{my_pid}"),
        my_pid,
        true
    ));
    assert!(!should_sweep_test_temp_dir(
        "selfware-test-isolated-home",
        my_pid,
        true
    ));

    #[cfg(unix)]
    {
        // PID 1 (init / launchd) is alive and not `my_pid`: must never be swept even >1h old.
        assert!(!should_sweep_test_temp_dir(
            "selfware-test-1-session-logs",
            my_pid,
            true
        ));
        assert!(!should_sweep_test_temp_dir(
            "selfware-test-audit-1",
            my_pid,
            true
        ));

        // Spawn and reap a short-lived child so we have a genuinely dead PID.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead_pid = child.id();
        let _ = child.wait();
        if !pid_is_alive(dead_pid) {
            assert!(
                !should_sweep_test_temp_dir(
                    &format!("selfware-test-{dead_pid}-session-logs"),
                    my_pid,
                    false
                ),
                "dead PID under 1-hour floor must still be kept"
            );
            assert!(
                should_sweep_test_temp_dir(
                    &format!("selfware-test-{dead_pid}-session-logs"),
                    my_pid,
                    true
                ),
                "dead PID older than 1 hour should be sweepable"
            );
            assert!(should_sweep_test_temp_dir(
                &format!("selfware-test-learning-{dead_pid}"),
                my_pid,
                true
            ));
        }
    }
}
