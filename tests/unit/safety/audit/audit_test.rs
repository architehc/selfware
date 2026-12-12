use super::*;

#[test]
fn test_audit_event_serialization() {
    let event = AuditEvent {
        timestamp: Utc::now(),
        session_id: "test-123".to_string(),
        event_type: AuditEventType::ToolExecution,
        tool_name: Some("file_write".to_string()),
        args_hash: Some("abc123".to_string()),
        success: true,
        duration_ms: Some(42),
        user_decision: Some("auto-approved".to_string()),
        context: None,
    };

    let json = serde_json::to_string(&event).unwrap();
    assert!(json.contains("\"tool_execution\""));
    assert!(json.contains("\"file_write\""));
    assert!(!json.contains("\"context\"")); // skip_serializing_if = None
}

#[test]
fn test_audit_event_types() {
    let types = vec![
        AuditEventType::ToolExecution,
        AuditEventType::SafetyBlock,
        AuditEventType::UserSkip,
        AuditEventType::SessionStart,
        AuditEventType::SessionEnd,
    ];
    for t in types {
        let json = serde_json::to_string(&t).unwrap();
        assert!(!json.is_empty());
    }
}

#[test]
fn prune_audit_logs_dir_enforces_file_and_byte_caps_and_protects_today() {
    let tmp = tempfile::tempdir().unwrap();
    for day in 1..=5 {
        let fname = format!("2026-01-0{day}.jsonl");
        let p = tmp.path().join(&fname);
        std::fs::write(&p, vec![b'a'; 1024]).unwrap();
    }
    let keep_note = tmp.path().join("notes.txt");
    std::fs::write(&keep_note, b"do not delete").unwrap();

    // Cap at 2 files / 2048 bytes while protecting 2026-01-01.jsonl
    let (removed, reclaimed) = prune_audit_logs_dir(tmp.path(), 2, 2048, Some("2026-01-01.jsonl"));
    assert_eq!(removed, 3);
    assert_eq!(reclaimed, 3072);
    assert!(tmp.path().join("2026-01-01.jsonl").exists());
    assert!(tmp.path().join("2026-01-05.jsonl").exists());
    assert!(keep_note.exists());
}
