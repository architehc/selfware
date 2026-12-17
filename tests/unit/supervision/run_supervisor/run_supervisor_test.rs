use super::*;
use std::time::Duration;

/// Wait (with a timeout) for a run to reach the expected status.
///
/// Polls `status()` with short yields so the spawned task has a chance to
/// finish. Avoids fixed long sleeps.
async fn wait_for_status(
    sup: &RunSupervisor,
    id: &RunId,
    expected: RunStatus,
    timeout: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(s) = sup.status(id).await {
            if s == expected {
                return true;
            }
        } else {
            return false;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        // Yield to let the spawned task make progress.
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[tokio::test]
async fn spawn_ok_completes() {
    let sup = RunSupervisor::new();
    let id = sup.spawn("trivial-ok".into(), async { Ok(()) }).await;

    assert!(
        wait_for_status(&sup, &id, RunStatus::Completed, Duration::from_secs(2)).await,
        "run should reach Completed"
    );

    // list() must include it.
    let listed = sup.list().await;
    assert!(listed
        .iter()
        .any(|(rid, st)| rid == &id && *st == RunStatus::Completed));
}

#[tokio::test]
async fn spawn_err_fails() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("trivial-err".into(), async { Err(anyhow::anyhow!("boom")) })
        .await;

    assert!(
        wait_for_status(&sup, &id, RunStatus::Failed, Duration::from_secs(2)).await,
        "run should reach Failed"
    );
}

#[tokio::test]
async fn spawn_running_then_abort() {
    let sup = RunSupervisor::new();
    // A genuinely long future — we abort before it completes, so no real
    // 30s wait occurs in the test.
    let id = sup
        .spawn("long-sleep".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;

    // Immediately it should be Running.
    assert_eq!(sup.status(&id).await, Some(RunStatus::Running));

    // Abort it.
    let aborted = sup.abort(&id).await;
    assert!(aborted, "abort should return true for existing id");
    assert_eq!(sup.status(&id).await, Some(RunStatus::Aborted));
}

#[tokio::test]
async fn run_id_monotonic_unique() {
    let sup = RunSupervisor::new();
    let a = sup.spawn("a".into(), async { Ok(()) }).await;
    let b = sup.spawn("b".into(), async { Ok(()) }).await;
    let c = sup.spawn("c".into(), async { Ok(()) }).await;

    assert_ne!(a, b);
    assert_ne!(b, c);
    assert_ne!(a, c);
    // Monotonic: a < b < c.
    assert!(a < b);
    assert!(b < c);
}

#[tokio::test]
async fn abort_nonexistent_returns_false() {
    let sup = RunSupervisor::new();
    let bogus = RunId(999_999);
    assert!(!sup.abort(&bogus).await);
}

#[tokio::test]
async fn list_snapshot_reflects_state() {
    let sup = RunSupervisor::new();
    let ok = sup.spawn("ok".into(), async { Ok(()) }).await;
    let err = sup
        .spawn("err".into(), async { Err(anyhow::anyhow!("x")) })
        .await;
    let long = sup
        .spawn("long".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;

    // Wait for ok + err to settle.
    assert!(wait_for_status(&sup, &ok, RunStatus::Completed, Duration::from_secs(2)).await);
    assert!(wait_for_status(&sup, &err, RunStatus::Failed, Duration::from_secs(2)).await);

    // Abort the long one.
    assert!(sup.abort(&long).await);

    let listed = sup.list().await;
    assert_eq!(listed.len(), 3);

    let by_id: HashMap<RunId, RunStatus> = listed.into_iter().collect();
    assert_eq!(by_id[&ok], RunStatus::Completed);
    assert_eq!(by_id[&err], RunStatus::Failed);
    assert_eq!(by_id[&long], RunStatus::Aborted);
}

// ── Increment 2: broadcast event channel ───────────────────────────

#[tokio::test]
async fn attach_nonexistent_returns_none() {
    let sup = RunSupervisor::new();
    let bogus = RunId(999_999);
    assert!(sup.attach(&bogus).await.is_none());
}

#[tokio::test]
async fn attach_returns_live_subscriber() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("trivial".into(), async {
            // Keep the run alive so its terminal event (broadcast when
            // the run settles) cannot race ahead of the emitted event
            // into the subscriber's queue.
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        })
        .await;

    let sub = sup.attach(&id).await;
    assert!(
        sub.is_some(),
        "attach should return Some for an existing run"
    );

    // The subscriber should be a broadcast::Receiver.
    let mut rx = sub.unwrap();

    // Emit an event and verify we receive it.
    let event = AgentEvent::Status {
        message: "hello".into(),
    };
    assert!(sup.emit_event(&id, event.clone()).await);

    let received = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("recv should not time out")
        .expect("recv should succeed");

    assert_eq!(
        received,
        AgentEvent::Status {
            message: "hello".into()
        }
    );

    // Clean up.
    sup.abort(&id).await;
}

#[tokio::test]
async fn attach_fans_out_to_multiple_subscribers() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("fan-out-test".into(), async {
            // Keep the run alive long enough for the test to emit + recv.
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        })
        .await;

    // Two independent subscribers on the same run.
    let mut rx1 = sup.attach(&id).await.expect("attach rx1");
    let mut rx2 = sup.attach(&id).await.expect("attach rx2");

    // Emit a single event — BOTH subscribers must receive it.
    let event = AgentEvent::Started;
    assert!(sup.emit_event(&id, event.clone()).await);

    let r1 = tokio::time::timeout(Duration::from_secs(2), rx1.recv())
        .await
        .expect("rx1 should not time out")
        .expect("rx1 recv should succeed");
    let r2 = tokio::time::timeout(Duration::from_secs(2), rx2.recv())
        .await
        .expect("rx2 should not time out")
        .expect("rx2 recv should succeed");

    assert_eq!(r1, AgentEvent::Started);
    assert_eq!(r2, AgentEvent::Started);

    // Clean up.
    sup.abort(&id).await;
}

#[tokio::test]
async fn emit_event_nonexistent_returns_false() {
    let sup = RunSupervisor::new();
    let bogus = RunId(42);
    assert!(
        !sup.emit_event(&bogus, AgentEvent::Started).await,
        "emit_event on unknown run should return false"
    );
}

// ── P0-3 regression: wait_for_terminal ───────────────────────────
//
// The old CLI loop checked the status only before each blocking
// `recv().await`; the broadcast sender lives in the RunHandle and is
// never closed, so once the agent stopped emitting events the CLI hung
// in `recv()` forever, never printed the final status, and left the
// registry record at "Running". These tests pin the fixed behavior:
// the wait ALWAYS ends once the run settles, with the real terminal
// status — even when the run emitted no events at all.

#[tokio::test]
async fn wait_for_terminal_exits_when_silent_run_completes() {
    // A run that emits NO events and then completes must not leave the
    // waiter blocked in recv() forever (the exact P0-3 hang).
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("silent-ok".into(), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok(())
        })
        .await;
    let rx = sup.attach(&id).await.expect("attach");

    let final_status = tokio::time::timeout(
        Duration::from_secs(5),
        sup.wait_for_terminal(&id, rx, |_| {}),
    )
    .await
    .expect("wait_for_terminal must not hang after the run ends")
    .expect("run id must exist");

    assert_eq!(final_status, RunStatus::Completed);
}

#[tokio::test]
async fn wait_for_terminal_reports_failed_run() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("silent-err".into(), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Err(anyhow::anyhow!("boom"))
        })
        .await;
    let rx = sup.attach(&id).await.expect("attach");

    let final_status = tokio::time::timeout(
        Duration::from_secs(5),
        sup.wait_for_terminal(&id, rx, |_| {}),
    )
    .await
    .expect("wait_for_terminal must not hang after the run ends")
    .expect("run id must exist");

    assert_eq!(final_status, RunStatus::Failed);
}

#[tokio::test]
async fn wait_for_terminal_exits_on_abort() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("long".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;
    let rx = sup.attach(&id).await.expect("attach");

    assert!(sup.abort(&id).await);

    let final_status = tokio::time::timeout(
        Duration::from_secs(5),
        sup.wait_for_terminal(&id, rx, |_| {}),
    )
    .await
    .expect("wait_for_terminal must not hang after abort")
    .expect("run id must exist");

    assert_eq!(final_status, RunStatus::Aborted);
}

#[tokio::test]
async fn wait_for_terminal_drains_events_and_sees_terminal_event() {
    // The wait loop must forward run events to the callback AND observe
    // the supervisor's own terminal event before returning the final
    // status — this is what lets the CLI print the final status line.
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("chatty".into(), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(())
        })
        .await;
    let rx = sup.attach(&id).await.expect("attach");
    assert!(sup.emit_event(&id, AgentEvent::Started).await);

    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_cb = std::sync::Arc::clone(&seen);
    let final_status = tokio::time::timeout(
        Duration::from_secs(5),
        sup.wait_for_terminal(&id, rx, move |ev| seen_cb.lock().unwrap().push(ev)),
    )
    .await
    .expect("wait_for_terminal must not hang")
    .expect("run id must exist");

    assert_eq!(final_status, RunStatus::Completed);
    let seen = seen.lock().unwrap();
    assert!(
        seen.contains(&AgentEvent::Started),
        "run events must be forwarded to the callback: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|ev| matches!(ev, AgentEvent::Completed { .. })),
        "the supervisor's terminal event must reach waiters: {seen:?}"
    );
}

#[tokio::test]
async fn wait_for_terminal_unknown_run_returns_none() {
    let sup = RunSupervisor::new();
    // A live receiver from a real run, but we query a bogus id.
    let id = sup.spawn("x".into(), async { Ok(()) }).await;
    let rx = sup.attach(&id).await.expect("attach");
    let bogus = RunId(999_999);
    assert_eq!(sup.wait_for_terminal(&bogus, rx, |_| {}).await, None);
}

#[tokio::test]
async fn terminal_event_is_broadcast_after_final_status() {
    // Ordering guarantee: a subscriber that wakes on the terminal event
    // must already read the terminal status.
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("ordered".into(), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok(())
        })
        .await;
    let mut rx = sup.attach(&id).await.expect("attach");

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(AgentEvent::Completed { .. }) => break,
                Ok(_) => continue,
                Err(e) => panic!("channel error before terminal event: {e}"),
            }
        }
    })
    .await
    .expect("terminal event must be broadcast");

    assert_eq!(sup.status(&id).await, Some(RunStatus::Completed));
}

#[tokio::test]
async fn abort_broadcasts_terminal_event_exactly_once() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("abort-ev".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;
    let mut rx = sup.attach(&id).await.expect("attach");

    assert!(sup.abort(&id).await);
    // A second abort must NOT emit another terminal event.
    assert!(sup.abort(&id).await);

    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("terminal event expected")
        .expect("recv ok");
    assert!(
        matches!(ev, AgentEvent::Status { ref message } if message.contains("Aborted")),
        "abort terminal event: {ev:?}"
    );
    // No second terminal event is queued.
    assert!(
        tokio::time::timeout(Duration::from_millis(100), rx.recv())
            .await
            .is_err(),
        "abort must emit exactly one terminal event"
    );
}

#[tokio::test]
async fn abort_preserves_completed_and_failed_statuses() {
    let sup = RunSupervisor::new();
    for expected in [RunStatus::Completed, RunStatus::Failed] {
        let id = sup
            .spawn("settled".into(), async move {
                if expected == RunStatus::Failed {
                    anyhow::bail!("original failure");
                }
                Ok(())
            })
            .await;
        assert!(wait_for_status(&sup, &id, expected, Duration::from_secs(2)).await);
        let mut rx = sup.attach(&id).await.unwrap();
        assert!(sup.abort(&id).await);
        assert_eq!(sup.status(&id).await, Some(expected));
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }
}

#[tokio::test]
async fn agent_terminal_event_is_settled_once_with_original_message() {
    let sup = RunSupervisor::new();
    for failed in [false, true] {
        let emitter = Arc::new(SupervisedEmitter::new());
        let mut agent =
            crate::agent::Agent::new(crate::test_support::mock_agent_config("http://127.0.0.1:1"))
                .await
                .unwrap()
                .with_event_emitter(emitter.clone());
        let expected = if failed {
            AgentEvent::Error {
                message: "specific failure".into(),
            }
        } else {
            AgentEvent::Completed {
                message: "review findings".into(),
            }
        };
        let terminal = expected.clone();
        let (release, ready) = tokio::sync::oneshot::channel();
        let id = sup
            .spawn_with_events(
                "agent terminal".into(),
                emitter,
                Arc::new(AtomicBool::new(false)),
                None,
                async move {
                    ready.await?;
                    agent.emit_terminal_event_once(terminal);
                    if failed {
                        anyhow::bail!("generic fallback");
                    }
                    Ok(())
                },
            )
            .await;
        let mut rx = sup.attach(&id).await.unwrap();
        release.send(()).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event, expected);
        assert_eq!(
            sup.status(&id).await,
            Some(if failed {
                RunStatus::Failed
            } else {
                RunStatus::Completed
            })
        );
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }
}

#[tokio::test]
async fn wait_for_terminal_drains_events_already_queued_at_settlement() {
    let sup = RunSupervisor::new();
    let (release, ready) = tokio::sync::oneshot::channel();
    let id = sup
        .spawn("queued completion".into(), async {
            ready.await?;
            Ok(())
        })
        .await;
    let rx = sup.attach(&id).await.unwrap();
    release.send(()).unwrap();
    assert!(wait_for_status(&sup, &id, RunStatus::Completed, Duration::from_secs(2)).await);
    let mut events = Vec::new();
    assert_eq!(
        sup.wait_for_terminal(&id, rx, |event| events.push(event))
            .await,
        Some(RunStatus::Completed)
    );
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], AgentEvent::Completed { .. }));
}

#[tokio::test]
async fn start_abort_persists_checkpoint_before_terminal_event() {
    let workspace = tempfile::tempdir().unwrap();
    let _cwd = crate::test_support::CwdGuard::enter(workspace.path());
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_latency(30_000)
        .build()
        .await;
    let mut config = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    config.continuous_work.enabled = true;
    config.continuous_work.checkpoint_interval_tools = 1000;
    config.continuous_work.checkpoint_interval_secs = 3600;
    let task = format!(
        "Inspect this project without changing files. Cancellation test {}",
        uuid::Uuid::new_v4()
    );
    let sup = RunSupervisor::new();
    let id = sup.start(task.clone(), config).await;
    let mut rx = sup.attach(&id).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while server.captured_request_bodies().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("agent must reach the provider request");
    assert!(sup.abort(&id).await);
    assert_eq!(sup.status(&id).await, Some(RunStatus::Aborted));
    let manager = crate::checkpoint::CheckpointManager::default_path().unwrap();
    let saved = manager
        .list_tasks()
        .unwrap()
        .into_iter()
        .find(|checkpoint| checkpoint.task_description == task)
        .expect("abort must save this run's checkpoint");
    let checkpoint = manager.load(&saved.task_id).unwrap();
    manager.delete(&saved.task_id).unwrap();
    assert_eq!(checkpoint.task_description, task);
    assert!(
        !checkpoint.messages.is_empty(),
        "checkpoint must retain conversation state"
    );
    let mut terminal_count = 0;
    while let Ok(event) = rx.try_recv() {
        if matches!(&event, AgentEvent::Status { message } if message.contains("Aborted")) {
            terminal_count += 1;
        }
        assert!(
            !matches!(event, AgentEvent::Completed { .. }),
            "cancelled run cannot complete"
        );
    }
    assert_eq!(terminal_count, 1);
    server.stop().await;
}

#[tokio::test]
async fn forced_cancel_continuation_drains_current_task_resources() {
    use crate::resources::{NewResource, ResourceHandle, ResourceKind, ResourceState};

    let config = crate::test_support::mock_agent_config("http://127.0.0.1:1/v1");
    let mut agent = crate::agent::Agent::new(config).await.unwrap();
    let task_id = format!("forced-cancel-{}", uuid::Uuid::new_v4());
    agent.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
        task_id.clone(),
        "forced cancellation cleanup".into(),
    ));

    // Requested resources need no host driver: teardown deterministically
    // transitions them to Released. This proves the hard-cancel continuation
    // executes after the run_task future itself has been dropped.
    let mut requested = NewResource::new(
        ResourceKind::Port,
        ResourceHandle::Port { port: 65_000 },
        "pending startup",
    );
    requested.state = ResourceState::Requested;
    let registry = crate::resources::ResourceRegistry::global();
    let resource_id = registry.register_owned(requested, task_id, None).unwrap();

    let result: anyhow::Result<()> = Err(anyhow::anyhow!("forced cancellation"));
    agent.finish_forced_cancel(&result).await;

    assert_eq!(
        registry.get(&resource_id).unwrap().state,
        ResourceState::Released
    );
}

#[tokio::test]
async fn panic_in_spawn_settles_to_failed_and_notifies_waiters() {
    let sup = RunSupervisor::new();
    let id = sup
        .spawn("panic-unit".into(), async {
            panic!("unit test panic");
        })
        .await;
    let rx = sup.attach(&id).await.unwrap();
    let mut events = Vec::new();
    let status = tokio::time::timeout(
        Duration::from_millis(250),
        sup.wait_for_terminal(&id, rx, |ev| events.push(ev)),
    )
    .await
    .expect("wait_for_terminal must unblock via Notify")
    .expect("run must exist");
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Error { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn pause_resume_reap_and_max_concurrent_unit() {
    let sup = RunSupervisor::with_max_concurrent(2);
    let gate_hit = Arc::new(tokio::sync::Notify::new());
    let gate_hit_c = Arc::clone(&gate_hit);
    let proceed = Arc::new(tokio::sync::Notify::new());
    let proceed_c = Arc::clone(&proceed);

    let id = sup
        .spawn_controlled("ctrl".into(), |gate| async move {
            gate_hit_c.notify_one();
            proceed_c.notified().await;
            if gate.wait_if_paused().await {
                anyhow::bail!("cancelled");
            }
            Ok(())
        })
        .await;

    gate_hit.notified().await;
    sup.pause(&id).await.unwrap();
    assert_eq!(sup.status(&id).await, Some(RunStatus::Paused));
    proceed.notify_one();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(sup.status(&id).await, Some(RunStatus::Paused));

    let rx = sup.attach(&id).await.unwrap();
    sup.resume(&id).await.unwrap();
    assert_eq!(
        sup.wait_for_terminal(&id, rx, |_| {}).await,
        Some(RunStatus::Completed)
    );
    assert_eq!(sup.reap_terminal().await, vec![(id, RunStatus::Completed)]);
    assert!(sup.list().await.is_empty());
}

#[tokio::test]
async fn start_subagent_validates_depth_and_empty_task() {
    let sup = RunSupervisor::new();
    let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");

    let empty_err = sup
        .start_subagent(SubagentStartSpec::new("   ", cfg.clone()))
        .await
        .unwrap_err();
    assert!(
        empty_err.to_string().contains("empty"),
        "unexpected error: {empty_err}"
    );

    let depth_err = sup
        .start_subagent(SubagentStartSpec::new("work", cfg).with_depth(3, 2))
        .await
        .unwrap_err();
    assert!(
        depth_err.to_string().contains("depth"),
        "unexpected depth error: {depth_err}"
    );
}

#[tokio::test]
async fn telemetry_logs_bounded_and_list_detailed_sorted() {
    let sup = RunSupervisor::new();
    let hold = Arc::new(tokio::sync::Notify::new());
    let hold_c = Arc::clone(&hold);

    let id1 = sup
        .spawn("first".into(), async move {
            hold_c.notified().await;
            Ok(())
        })
        .await;
    let id2 = sup.spawn("second".into(), async { Ok(()) }).await;

    for i in 0..(MAX_SUBAGENT_LOGS + 40) {
        assert!(
            sup.emit_event(
                &id1,
                AgentEvent::Status {
                    message: format!("status-{i}"),
                },
            )
            .await
        );
    }
    assert!(
        sup.emit_event(
            &id1,
            AgentEvent::TokenUsageWithTotal {
                prompt_tokens: 11,
                completion_tokens: 7,
                total_tokens: 25,
            },
        )
        .await
    );
    assert!(
        sup.emit_event(
            &id1,
            AgentEvent::ToolCompleted {
                name: "file_write".to_string(),
                success: true,
                duration_ms: 4,
            },
        )
        .await
    );

    let logs = sup.logs(&id1, MAX_SUBAGENT_LOGS + 100).await.unwrap();
    assert_eq!(logs.len(), MAX_SUBAGENT_LOGS);
    assert!(logs.last().unwrap().message.contains("file_write"));

    let tail5 = sup.logs(&id1, 5).await.unwrap();
    assert_eq!(tail5.len(), 5);
    assert!(sup.logs(&id1, 0).await.unwrap().is_empty());
    assert!(sup.logs(&RunId(999_999), 10).await.is_none());

    let snap = sup.status_detailed(&id1).await.unwrap();
    assert_eq!(snap.tool_calls, 1);
    assert_eq!(snap.mutating_tool_calls, 1);
    assert_eq!(snap.prompt_tokens, 11);
    assert_eq!(snap.completion_tokens, 7);
    assert_eq!(snap.total_tokens, 25);
    assert!(snap.token_accounting_complete);
    assert_eq!(snap.estimated_or_partial_tokens, 0);

    // Component-only `AgentEvent::TokenUsage` (without provider `total_tokens`)
    // marks `token_accounting_complete = false` and stores `11 + 7 = 18` under
    // `estimated_or_partial_tokens`, never `total_tokens`.
    assert!(
        sup.emit_event(
            &id2,
            AgentEvent::TokenUsage {
                prompt_tokens: 11,
                completion_tokens: 7,
            },
        )
        .await
    );
    let snap2 = sup.status_detailed(&id2).await.unwrap();
    assert_eq!(snap2.prompt_tokens, 11);
    assert_eq!(snap2.completion_tokens, 7);
    assert_eq!(snap2.total_tokens, 0);
    assert!(!snap2.token_accounting_complete);
    assert_eq!(snap2.estimated_or_partial_tokens, 18);

    hold.notify_one();
    let outcomes = sup
        .wait_all(None, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].id, id1);
    assert_eq!(outcomes[1].id, id2);

    let detailed = sup.list_detailed().await;
    assert_eq!(detailed.len(), 2);
    assert!(detailed[0].id < detailed[1].id);
    assert_eq!(detailed[0].status, RunStatus::Completed);
}

#[tokio::test]
async fn steer_and_abort_all_behaviors() {
    let sup = RunSupervisor::new();
    let proceed = Arc::new(tokio::sync::Notify::new());
    let proceed_c = Arc::clone(&proceed);
    let captured_msg = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let captured_c = Arc::clone(&captured_msg);

    let active_id = sup
        .spawn_controlled("controlled".into(), |gate| async move {
            proceed_c.notified().await;
            *captured_c.lock().unwrap_or_else(|e| e.into_inner()) = gate.take_steering_messages();
            Ok(())
        })
        .await;

    let empty_steer = sup.steer(&active_id, "   ".into()).await.unwrap_err();
    assert!(empty_steer.to_string().contains("empty"));

    let outcome = sup
        .steer(&active_id, "focus on edge cases".into())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        SteerOutcome::Queued {
            id: active_id,
            queue_len: 1
        }
    );
    proceed.notify_one();
    let res = sup
        .wait_result(&active_id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert_eq!(res.status, RunStatus::Completed);
    assert_eq!(
        *captured_msg.lock().unwrap_or_else(|e| e.into_inner()),
        vec!["focus on edge cases".to_string()]
    );

    // Completed future-only run has no agent config, so steer fails honestly.
    let err_completed = sup
        .steer(&active_id, "more".into())
        .await
        .unwrap_err()
        .to_string();
    assert!(err_completed.contains("no agent configuration"));

    // Failed and Aborted runs reject steering.
    let failed_id = sup
        .spawn("fail".into(), async { Err(anyhow::anyhow!("boom")) })
        .await;
    let _ = sup
        .wait_result(&failed_id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert!(sup.steer(&failed_id, "retry".into()).await.is_err());

    let long_a = sup
        .spawn("long-a".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;
    let long_b = sup
        .spawn("long-b".into(), async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        })
        .await;
    let aborted = sup.abort_all().await;
    assert_eq!(aborted, vec![long_a, long_b]);
    assert_eq!(sup.status(&long_a).await, Some(RunStatus::Aborted));
    assert_eq!(sup.status(&long_b).await, Some(RunStatus::Aborted));
    assert!(sup.steer(&long_a, "nope".into()).await.is_err());
}

#[tokio::test]
async fn start_subagent_with_mock_llm_captures_output_and_follows_up() {
    let dir = tempfile::tempdir().unwrap();
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_route(
            "Also check error handling",
            vec![crate::testing::mock_api::MockResponse::Text(
                "Follow-up subagent findings.".to_string(),
            )],
            crate::testing::mock_api::MockResponse::Text(
                "Follow-up subagent findings.".to_string(),
            ),
        )
        .with_default_response(crate::testing::mock_api::MockResponse::Text(
            "Initial subagent findings.".to_string(),
        ))
        .build()
        .await;

    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.retry.max_retries = 0;

    let sup = RunSupervisor::new();
    let spec = SubagentStartSpec::new("Summarize 2 + 2 briefly.", cfg)
        .with_role("reviewer")
        .with_read_only(true)
        .with_depth(1, 2)
        .with_workspace_root(crate::tools::workspace_root::WorkspaceRoot::fixed(
            dir.path(),
        ));

    let id = sup.start_subagent(spec).await.unwrap();
    let outcome = sup
        .wait_result(&id, Some(Duration::from_secs(15)))
        .await
        .unwrap();
    assert_eq!(outcome.status, RunStatus::Completed);
    assert_eq!(outcome.role.as_deref(), Some("reviewer"));
    assert_eq!(outcome.depth, 1);
    assert_eq!(
        outcome.final_output.as_deref(),
        Some("Initial subagent findings.")
    );

    // Steering a completed agent run spawns a follow-up subagent run carrying prior output.
    let steer_res = sup
        .steer(&id, "Also check error handling".into())
        .await
        .unwrap();
    let follow_up_id = match steer_res {
        SteerOutcome::SpawnedFollowUp {
            parent_id,
            follow_up_id,
        } => {
            assert_eq!(parent_id, id);
            follow_up_id
        }
        other => panic!("expected SpawnedFollowUp, got {other:?}"),
    };
    let follow_outcome = sup
        .wait_result(&follow_up_id, Some(Duration::from_secs(15)))
        .await
        .unwrap();
    assert_eq!(follow_outcome.status, RunStatus::Completed);
    assert_eq!(
        follow_outcome.final_output.as_deref(),
        Some("Follow-up subagent findings.")
    );

    let captured = server.captured_request_bodies().await;
    assert!(captured.len() >= 2);
    assert!(captured[0].contains("code reviewer"));
    let last_body = captured.last().unwrap();
    assert!(last_body.contains("Initial subagent findings."));
    assert!(last_body.contains("Also check error handling"));
}

#[tokio::test]
async fn steer_queue_refuses_overflow_without_dropping_oldest_guidance() {
    let sup = RunSupervisor::new();
    let proceed = Arc::new(tokio::sync::Notify::new());
    let proceed_c = Arc::clone(&proceed);
    let captured = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let captured_c = Arc::clone(&captured);

    let id = sup
        .spawn_controlled("bounded-steer".into(), |gate| async move {
            proceed_c.notified().await;
            *captured_c.lock().unwrap_or_else(|e| e.into_inner()) = gate.take_steering_messages();
            Ok(())
        })
        .await;

    for idx in 0..100 {
        let out = sup.steer(&id, format!("msg-{idx}")).await.unwrap();
        assert_eq!(
            out,
            SteerOutcome::Queued {
                id,
                queue_len: idx + 1
            }
        );
    }

    let overflow_err = sup
        .steer(&id, "msg-100-overflow".into())
        .await
        .expect_err("101st queued steering message must fail rather than drop msg-0");
    assert!(
        overflow_err.to_string().contains("steering queue is full"),
        "{overflow_err}"
    );

    proceed.notify_one();
    let _ = sup
        .wait_result(&id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    let msgs = captured.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(msgs.len(), 100);
    assert_eq!(msgs.first().map(String::as_str), Some("msg-0"));
    assert_eq!(msgs.last().map(String::as_str), Some("msg-99"));
}

#[tokio::test]
async fn incomplete_token_usage_keeps_measured_total_separate_and_formats_honestly() {
    let sup = RunSupervisor::new();
    let hold = Arc::new(tokio::sync::Notify::new());
    let hold_c = Arc::clone(&hold);

    let id = sup
        .spawn("partial-token-run".into(), async move {
            hold_c.notified().await;
            Ok(())
        })
        .await;

    // 1. First emit an incomplete/fallback usage turn: total_tokens must stay 0,
    //    token_accounting_complete flips false, estimated_or_partial_tokens = 35.
    assert!(
        sup.emit_event(
            &id,
            AgentEvent::TokenUsageIncomplete {
                prompt_tokens: 20,
                completion_tokens: 15,
            },
        )
        .await
    );
    let snap_all_incomplete = sup.status_detailed(&id).await.unwrap();
    assert!(!snap_all_incomplete.token_accounting_complete);
    assert_eq!(snap_all_incomplete.total_tokens, 0);
    assert_eq!(snap_all_incomplete.estimated_or_partial_tokens, 35);

    // 2. Add a complete provider-measured turn (11 + 7 = 18): measured total_tokens
    //    records only the 18 measured tokens while estimated_or_partial_tokens stays 35.
    assert!(
        sup.emit_event(
            &id,
            AgentEvent::TokenUsageWithTotal {
                prompt_tokens: 11,
                completion_tokens: 7,
                total_tokens: 18,
            },
        )
        .await
    );
    let snap_mixed = sup.status_detailed(&id).await.unwrap();
    assert!(!snap_mixed.token_accounting_complete);
    assert_eq!(snap_mixed.total_tokens, 18);
    assert_eq!(snap_mixed.estimated_or_partial_tokens, 35);

    let status_text = crate::cli::subagent_cmd::format_subagent_status(&snap_mixed, &[]);
    assert!(
        status_text.contains("tokens: incomplete (~53 incl. estimates; 18 measured)"),
        "expected incomplete status rendering, got: {status_text}"
    );

    hold.notify_one();
    let outcome = sup
        .wait_result(&id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert!(!outcome.token_accounting_complete);
    assert_eq!(outcome.total_tokens, 18);
    assert_eq!(outcome.estimated_or_partial_tokens, 35);

    let outcome_text = crate::cli::subagent_cmd::format_subagent_outcome(&outcome);
    assert!(
        outcome_text.contains("tok=~53(incomplete)"),
        "expected incomplete outcome rendering, got: {outcome_text}"
    );
}

#[tokio::test]
async fn completed_with_caveat_settles_status_persists_caveat_and_formats_honestly() {
    let sup = RunSupervisor::new();
    let hold = Arc::new(tokio::sync::Notify::new());
    let hold_c = Arc::clone(&hold);
    let id = sup
        .spawn("caveated-run".into(), async move {
            hold_c.notified().await;
            Ok(())
        })
        .await;

    assert!(
        sup.emit_event(
            &id,
            AgentEvent::CompletedWithCaveat {
                message: "Caveated final answer".into(),
                caveat: "edits landed, but verification NOT PERFORMED".into(),
            },
        )
        .await
    );
    hold.notify_one();

    let outcome = sup
        .wait_result(&id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert_eq!(outcome.status, RunStatus::CompletedWithCaveat);
    assert_eq!(outcome.status.as_str(), "completed_with_caveat");
    assert_eq!(
        outcome.caveat.as_deref(),
        Some("edits landed, but verification NOT PERFORMED")
    );
    assert_eq!(
        outcome.final_output.as_deref(),
        Some("Caveated final answer")
    );

    let snap = sup.status_detailed(&id).await.unwrap();
    assert_eq!(snap.status, RunStatus::CompletedWithCaveat);
    assert_eq!(
        snap.caveat.as_deref(),
        Some("edits landed, but verification NOT PERFORMED")
    );

    let status_text = crate::cli::subagent_cmd::format_subagent_status(&snap, &[]);
    assert!(
        status_text.contains("CompletedWithCaveat")
            && status_text.contains("caveat: edits landed, but verification NOT PERFORMED"),
        "expected caveated status text, got: {status_text}"
    );
    let outcome_text = crate::cli::subagent_cmd::format_subagent_outcome(&outcome);
    assert!(
        outcome_text.contains("CompletedWithCaveat")
            && outcome_text.contains("caveat: edits landed, but verification NOT PERFORMED"),
        "expected caveated outcome text, got: {outcome_text}"
    );

    let logs = sup.logs(&id, 20).await.unwrap();
    assert!(
        logs.iter().any(|l| l.kind == "completed_with_caveat"
            && l.message
                .contains("edits landed, but verification NOT PERFORMED")),
        "expected completed_with_caveat log entry: {logs:?}"
    );
    assert!(
        !logs.iter().any(|l| l.kind == "completed"),
        "caveated run must never emit a clean completed log kind: {logs:?}"
    );
}

#[tokio::test]
async fn agent_run_without_clean_completed_event_settles_as_caveated_and_steers_honestly() {
    let dir = tempfile::tempdir().unwrap();
    let target_file = dir.path().join("edited.txt");
    std::fs::write(&target_file, "old line\n").unwrap();
    let server = crate::testing::mock_api::MockLlmServer::builder()
        .with_route(
            "Inspect edited.txt and report line 1",
            vec![
                crate::testing::mock_api::MockResponse::ToolCalls(vec![
                    crate::testing::mock_api::MockToolCall {
                        id: "call_verify_read".to_string(),
                        name: "file_read".to_string(),
                        arguments: serde_json::json!({
                            "path": target_file.to_string_lossy()
                        })
                        .to_string(),
                    },
                ]),
                crate::testing::mock_api::MockResponse::Text(
                    "Verified edited.txt:1 (`updated line`).".to_string(),
                ),
            ],
            crate::testing::mock_api::MockResponse::Text(
                "Verified edited.txt:1 (`updated line`).".to_string(),
            ),
        )
        .with_route(
            "Write edited.txt without verifying",
            vec![
                crate::testing::mock_api::MockResponse::ToolCalls(vec![
                    crate::testing::mock_api::MockToolCall {
                        id: "call_read".to_string(),
                        name: "file_read".to_string(),
                        arguments: serde_json::json!({
                            "path": target_file.to_string_lossy()
                        })
                        .to_string(),
                    },
                ]),
                crate::testing::mock_api::MockResponse::ToolCalls(vec![
                    crate::testing::mock_api::MockToolCall {
                        id: "call_write".to_string(),
                        name: "file_write".to_string(),
                        arguments: serde_json::json!({
                            "path": target_file.to_string_lossy(),
                            "content": "updated line\n"
                        })
                        .to_string(),
                    },
                ]),
                crate::testing::mock_api::MockResponse::Text("Wrote edited.txt.".to_string()),
            ],
            crate::testing::mock_api::MockResponse::Text("Wrote edited.txt.".to_string()),
        )
        .build()
        .await;

    let mut cfg = crate::test_support::mock_agent_config(&format!("{}/v1", server.url()));
    cfg.retry.max_retries = 0;
    cfg.agent.native_function_calling = true;

    let sup = RunSupervisor::new();
    let spec = SubagentStartSpec::new("Write edited.txt without verifying", cfg)
        .with_role("coder")
        .with_depth(1, 2)
        .with_workspace_root(crate::tools::workspace_root::WorkspaceRoot::fixed(
            dir.path(),
        ));

    let id = sup.start_subagent(spec).await.unwrap();
    let outcome = sup
        .wait_result(&id, Some(Duration::from_secs(15)))
        .await
        .unwrap();
    assert_eq!(outcome.status, RunStatus::CompletedWithCaveat);
    assert!(
        outcome
            .caveat
            .as_deref()
            .is_some_and(|c| c.contains("verification NOT PERFORMED")),
        "expected verification caveat on outcome, got: {:?}",
        outcome.caveat
    );

    let steer_res = sup
        .steer(&id, "Inspect edited.txt and report line 1".into())
        .await
        .unwrap();
    let follow_up_id = match steer_res {
        SteerOutcome::SpawnedFollowUp {
            parent_id,
            follow_up_id,
        } => {
            assert_eq!(parent_id, id);
            follow_up_id
        }
        other => panic!("expected SpawnedFollowUp for CompletedWithCaveat run, got {other:?}"),
    };
    let follow_outcome = sup
        .wait_result(&follow_up_id, Some(Duration::from_secs(15)))
        .await
        .unwrap();
    assert_eq!(follow_outcome.status, RunStatus::Completed);

    let captured = server.captured_request_bodies().await;
    let last_body = captured.last().unwrap();
    assert!(
        last_body.contains("previous task finished with caveat"),
        "expected caveated follow-up prompt wording, got: {last_body}"
    );
    assert!(
        !last_body.contains("previous completed task"),
        "caveated follow-up prompt must not claim previous completed task: {last_body}"
    );
    assert!(last_body.contains("verification NOT PERFORMED"));

    // Also verify an agent-mode `spawn_with_options(..., true, ...)` returning `Ok(())`
    // without emitting ANY terminal event settles as `CompletedWithCaveat` (never `Completed`).
    let telemetry = Arc::new(RunTelemetry::new(None, 0, None, None));
    let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(Arc::clone(
        &telemetry,
    )));
    let silent_agent_id = sup
        .spawn_with_options(
            "silent-agent-ok".into(),
            emitter,
            telemetry,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Notify::new()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Notify::new()),
            Arc::new(SyncMutex::new(None)),
            Arc::new(SyncMutex::new(VecDeque::new())),
            None,
            true,
            async { Ok(()) },
        )
        .await;
    let silent_outcome = sup
        .wait_result(&silent_agent_id, Some(Duration::from_secs(2)))
        .await
        .unwrap();
    assert_eq!(silent_outcome.status, RunStatus::CompletedWithCaveat);
    assert_eq!(
        silent_outcome.caveat.as_deref(),
        Some("outcome not verified clean")
    );

    server.stop().await;
}
