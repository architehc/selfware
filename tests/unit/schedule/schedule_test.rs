use super::cron::{parse_cron, CronExpr};
use super::runner::run_due_schedules;
use super::store::{load_store, save_store, ScheduleStoreFile};
use super::*;

use chrono::{TimeZone, Utc};
use tempfile::TempDir;

use crate::api::types::{ToolCall, ToolFunction};
use crate::boot::chat::{functiongemma_desktop_tools_json, DesktopBootTool};
use crate::safety::killswitch::{reset_in_process, trip_in_process, KILLSWITCH_TEST_LOCK};
use crate::safety::SafetyChecker;
use crate::tools::tool_search::categorize_tool;
use crate::tools::{
    ScheduleCheckTool, ScheduleListTool, ScheduleRemoveTool, ScheduleRunDueTool, ScheduleSetTool,
    Tool, ToolRegistry,
};

fn test_ctx(dir: &TempDir) -> (ScheduleContext, PathBuf, PathBuf) {
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    let store = dir.path().join("schedules.json");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    let mut ctx = ScheduleContext::for_cwd(dir.path().to_path_buf());
    ctx.home_override = Some(home);
    ctx.store_path = Some(store.clone());
    (ctx, repo, store)
}

#[test]
fn cron_parser_handles_macros_names_posix_or_and_impossible_dates() {
    // Standard macros (case-insensitive)
    assert_eq!(parse_cron("@hourly").unwrap().canonical, "0 * * * *");
    assert_eq!(parse_cron("@DAILY").unwrap().canonical, "0 0 * * *");
    assert_eq!(parse_cron("@midnight").unwrap().canonical, "0 0 * * *");
    assert_eq!(parse_cron("@weekly").unwrap().canonical, "0 0 * * 0");
    assert_eq!(parse_cron("@monthly").unwrap().canonical, "0 0 1 * *");
    assert_eq!(parse_cron("@yearly").unwrap().canonical, "0 0 1 1 *");
    assert_eq!(parse_cron("@annually").unwrap().canonical, "0 0 1 1 *");

    // Reject @reboot and @bogus
    assert!(parse_cron("@reboot").is_err());
    assert!(parse_cron("@bogus").is_err());

    // Named months, weekdays, 0 and 7 -> Sunday, ranges/steps/lists
    let named = parse_cron("*/15 9-17 1,15 jan-mar mon-fri").unwrap();
    assert!(named.matches(Utc.with_ymd_and_hms(2026, 1, 15, 9, 30, 0).unwrap()));
    assert!(!named.matches(Utc.with_ymd_and_hms(2026, 4, 15, 9, 30, 0).unwrap()));

    let sun7 = parse_cron("0 12 * * 7").unwrap();
    let sun0 = parse_cron("0 12 * * sun").unwrap();
    assert_eq!(sun7.canonical, sun0.canonical);
    // 2026-12-13 is Sunday
    assert!(sun7.matches(Utc.with_ymd_and_hms(2026, 12, 13, 12, 0, 0).unwrap()));

    let range_5_7 = parse_cron("0 8 * * 5-7").unwrap();
    assert!(range_5_7.matches(Utc.with_ymd_and_hms(2026, 12, 11, 8, 0, 0).unwrap())); // Fri
    assert!(range_5_7.matches(Utc.with_ymd_and_hms(2026, 12, 13, 8, 0, 0).unwrap())); // Sun
    assert!(!range_5_7.matches(Utc.with_ymd_and_hms(2026, 12, 14, 8, 0, 0).unwrap())); // Mon

    // POSIX DOM + DOW OR semantics when both restricted: 15th OR Monday
    let posix_or = parse_cron("0 0 15 * 1").unwrap();
    // 2026-12-14 is Monday (not 15th) -> matches
    assert!(posix_or.matches(Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap()));
    // 2026-12-15 is Tuesday (15th) -> matches
    assert!(posix_or.matches(Utc.with_ymd_and_hms(2026, 12, 15, 0, 0, 0).unwrap()));
    // 2026-12-16 is Wednesday -> does NOT match
    assert!(!posix_or.matches(Utc.with_ymd_and_hms(2026, 12, 16, 0, 0, 0).unwrap()));

    // Impossible calendar dates rejected
    assert!(parse_cron("0 0 31 2 *").is_err());
    assert!(parse_cron("0 0 31 4,6,9,11 *").is_err());
    // Leap day Feb 29 is valid and finds 2024-02-29 / 2028-02-29
    let leap = parse_cron("0 0 29 2 *").unwrap();
    let next_leap = leap
        .next_run_after(Utc.with_ymd_and_hms(2026, 12, 13, 0, 0, 0).unwrap())
        .unwrap();
    assert_eq!(
        next_leap,
        Utc.with_ymd_and_hms(2028, 2, 29, 0, 0, 0).unwrap()
    );

    // Invalid expressions
    for bad in [
        "",
        "* * *",
        "1 2 3 4 5 6",
        "60 * * * *",
        "* 25 * * *",
        "* * 32 * *",
        "* * * 13 *",
        "* * * * 8",
        "*/0 * * * *",
        "10-5 * * * *",
        "1,,2 * * * *",
    ] {
        assert!(parse_cron(bad).is_err(), "expected `{bad}` to fail");
    }

    // is_due minute idempotency
    let hourly = CronExpr::parse("0 * * * *").unwrap();
    let t15_00 = Utc.with_ymd_and_hms(2026, 12, 13, 15, 0, 0).unwrap();
    let t15_00_45 = Utc.with_ymd_and_hms(2026, 12, 13, 15, 0, 45).unwrap();
    let t15_15 = Utc.with_ymd_and_hms(2026, 12, 13, 15, 15, 0).unwrap();
    let t16_00 = Utc.with_ymd_and_hms(2026, 12, 13, 16, 0, 0).unwrap();
    assert!(hourly.is_due(t15_00, None));
    assert!(!hourly.is_due(t15_00_45, Some(t15_00)));
    assert!(!hourly.is_due(t15_15, None));
    assert!(hourly.is_due(t16_00, Some(t15_00)));

    let runs = hourly.next_runs_after(t15_00, 3);
    assert_eq!(
        runs,
        vec![
            t16_00,
            Utc.with_ymd_and_hms(2026, 12, 13, 17, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap(),
        ]
    );
}

#[test]
fn store_rejects_symlinks_bad_versions_and_never_creates_on_read_or_failed_ops() {
    let dir = TempDir::new().unwrap();
    let (ctx, repo, store) = test_ctx(&dir);

    // Read-only list on missing store does NOT create schedules.json
    let listed = list_schedules(&ctx);
    assert!(listed.ok, "{listed:?}");
    assert!(listed.jobs.is_empty());
    assert!(!store.exists());

    // Failed add (invalid cron) does NOT create schedules.json
    let bad_add = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "bad".into(),
            cron: "60 * * * *".into(),
            command: Some("echo hi".into()),
            task: None,
            workdir: Some(repo.to_string_lossy().into_owned()),
            enabled: true,
        },
    );
    assert!(!bad_add.ok);
    assert!(!store.exists());

    // Remove / update on nonexistent ID does NOT create schedules.json
    assert!(!remove_schedule(&ctx, "missing_id").ok);
    assert!(
        !update_schedule(
            &ctx,
            &ScheduleUpdateRequest {
                id: "missing_id".into(),
                cron: Some("0 * * * *".into()),
                ..Default::default()
            }
        )
        .ok
    );
    assert!(!store.exists());

    // Save creates 0o700 dir and 0o600 file
    let nested_dir = dir.path().join("secure_dir");
    let nested_store = nested_dir.join("schedules.json");
    save_store(&nested_store, &ScheduleStoreFile::default()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir_mode = std::fs::symlink_metadata(&nested_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::symlink_metadata(&nested_store)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }

    // Wrong version / corrupt JSON / duplicate IDs rejected
    std::fs::write(&nested_store, r#"{"version":2,"jobs":[]}"#).unwrap();
    assert!(load_store(&nested_store).is_err());
    std::fs::write(&nested_store, "{not json").unwrap();
    assert!(load_store(&nested_store).is_err());
    std::fs::write(&nested_store, [0xffu8, 0xfe, 0xfd]).unwrap();
    assert!(load_store(&nested_store).is_err());

    // Symlinked store file rejected on list & add without touching target
    #[cfg(unix)]
    {
        let target = dir.path().join("sacred.txt");
        std::fs::write(&target, "SACRED").unwrap();
        let sym_store = dir.path().join("sym_schedules.json");
        std::os::unix::fs::symlink(&target, &sym_store).unwrap();

        let mut sym_ctx = ctx.clone();
        sym_ctx.store_path = Some(sym_store.clone());
        let list_res = list_schedules(&sym_ctx);
        assert!(!list_res.ok);
        assert!(list_res.is_safety_refusal());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "SACRED");

        let add_res = add_schedule(
            &sym_ctx,
            &ScheduleAddRequest {
                name: "sym".into(),
                cron: "0 * * * *".into(),
                command: Some("echo hi".into()),
                task: None,
                workdir: Some(repo.to_string_lossy().into_owned()),
                enabled: true,
            },
        );
        assert!(!add_res.ok);
        assert!(add_res.is_safety_refusal());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "SACRED");

        // Symlinked immediate parent directory rejected
        let real_parent = dir.path().join("real_parent");
        std::fs::create_dir_all(&real_parent).unwrap();
        let sym_parent = dir.path().join("sym_parent");
        std::os::unix::fs::symlink(&real_parent, &sym_parent).unwrap();
        let mut sym_parent_ctx = ctx.clone();
        sym_parent_ctx.store_path = Some(sym_parent.join("schedules.json"));
        let sp_res = list_schedules(&sym_parent_ctx);
        assert!(!sp_res.ok);
        assert!(sp_res.is_safety_refusal());
    }
}

#[test]
fn duplicate_and_overlapping_schedule_detection_and_upsert_slug_removal() {
    let dir = TempDir::new().unwrap();
    let (ctx, repo, _store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();

    let first = upsert_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "nightly".into(),
            cron: "0 2 * * *".into(),
            command: Some("cargo check".into()),
            task: None,
            workdir: Some(wd.clone()),
            enabled: true,
        },
    );
    assert!(first.ok, "{first:?}");
    let first_job = first.job.unwrap();
    assert_eq!(first_job.id, "nightly");

    // Duplicate name rejected on add
    let dup_name = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "NIGHTLY".into(),
            cron: "30 3 * * *".into(),
            command: Some("cargo test --lib".into()),
            task: None,
            workdir: Some(wd.clone()),
            enabled: true,
        },
    );
    assert!(!dup_name.ok);
    assert_eq!(dup_name.status, ScheduleStatus::Conflict);
    assert!(dup_name
        .conflicts
        .iter()
        .any(|c| c.kind == ConflictKind::DuplicateName));

    // Duplicate job under different name rejected on add & upsert
    let dup_job = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "nightly-copy".into(),
            cron: "0 2 * * *".into(),
            command: Some("cargo check".into()),
            task: None,
            workdir: Some(wd.clone()),
            enabled: true,
        },
    );
    assert!(!dup_job.ok);
    assert!(dup_job
        .conflicts
        .iter()
        .any(|c| c.kind == ConflictKind::DuplicateJob));

    // Check surfaces overlap & duplicate diagnostics
    let chk = check_schedule(
        &ctx,
        &ScheduleCheckRequest {
            id_or_expr: None,
            expr: Some("0 2 * * *".into()),
            command: Some("cargo fmt --check".into()),
            task: None,
            workdir: Some(wd.clone()),
            name: Some("nightly".into()),
        },
    );
    assert!(chk.ok);
    assert!(!chk.duplicates.is_empty());
    assert!(!chk.overlaps.is_empty());

    // Overlapping job with distinct name & command succeeds while reporting overlap
    let second = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "fmt-nightly".into(),
            cron: "0 2 * * *".into(),
            command: Some("cargo fmt --check".into()),
            task: None,
            workdir: Some(wd),
            enabled: true,
        },
    );
    assert!(second.ok, "{second:?}");
    assert!(second
        .conflicts
        .iter()
        .any(|c| c.kind == ConflictKind::OverlappingSchedule));

    // Slug ID allows removing by name "nightly"
    let rm = remove_schedule(&ctx, "nightly");
    assert!(rm.ok, "{rm:?}");
    assert_eq!(rm.removed_id.as_deref(), Some("nightly"));
}

#[test]
fn guardrails_block_unsafe_workdir_crontab_and_protected_paths() {
    let dir = TempDir::new().unwrap();
    let (ctx, repo, _store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();

    // Unsafe workdirs
    let ssh_dir = ctx.home_override.as_ref().unwrap().join(".ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    #[cfg(unix)]
    let sym_wd = {
        let link = dir.path().join("sym_wd");
        std::os::unix::fs::symlink(&ssh_dir, &link).unwrap();
        link.to_string_lossy().into_owned()
    };
    #[cfg(not(unix))]
    let sym_wd = "~/.ssh".to_string();

    for bad_wd in [
        "/etc",
        "~/.ssh",
        &ssh_dir.to_string_lossy(),
        &sym_wd,
        "../escape",
    ] {
        let res = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "bad-wd".into(),
                cron: "0 * * * *".into(),
                command: Some("echo ok".into()),
                task: None,
                workdir: Some(bad_wd.to_string()),
                enabled: true,
            },
        );
        assert!(!res.ok, "expected workdir `{bad_wd}` to be refused");
        assert!(
            res.is_safety_refusal(),
            "expected safety refusal for `{bad_wd}`: {res:?}"
        );
    }

    // Unsafe commands (including `crontab -l`, persistence binaries, protected paths)
    for bad_cmd in [
        "crontab -l",
        "echo '* * * * * id' | crontab -",
        "sh -c \"crontab -l\"",
        "echo pwn > /etc/cron.d/pwn",
        "launchctl list",
        "systemctl enable foo.service",
        "at now",
        "cat ~/.ssh/id_rsa",
        "cat .env",
        "echo bad > .git/hooks/pre-commit",
        "rm -rf /",
    ] {
        let res = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "bad-cmd".into(),
                cron: "0 * * * *".into(),
                command: Some(bad_cmd.to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(!res.ok, "expected command `{bad_cmd}` to be refused");
        assert!(
            res.is_safety_refusal(),
            "expected safety refusal for `{bad_cmd}`: {res:?}"
        );
    }

    // Command + task XOR enforced
    let xor_both = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "xor".into(),
            cron: "0 * * * *".into(),
            command: Some("echo ok".into()),
            task: Some("run checks".into()),
            workdir: Some(wd),
            enabled: true,
        },
    );
    assert!(!xor_both.ok);
}

#[tokio::test]
async fn runner_gates_on_killswitch_revalidates_tampering_and_executes_bounded() {
    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    reset_in_process();

    let dir = TempDir::new().unwrap();
    let (ctx, repo, store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();

    let added = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "echo-job".into(),
            cron: "0 * * * *".into(),
            command: Some("echo scheduled-hello-world".into()),
            task: None,
            workdir: Some(wd.clone()),
            enabled: true,
        },
    );
    assert!(added.ok, "{added:?}");

    // Killswitch tripped -> BOTH dry-run and live run-due refuse cleanly
    trip_in_process("unit-test-killswitch");
    let dry_blocked = run_due_schedules(&ctx, true, Some("2026-12-13T15:00:00Z")).await;
    assert!(!dry_blocked.ok);
    assert!(dry_blocked.is_safety_refusal());
    assert!(dry_blocked
        .guardrails_triggered
        .iter()
        .any(|g| g == "killswitch_active"));
    assert!(dry_blocked
        .error
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .contains("killswitch"));

    let live_blocked = run_due_schedules(&ctx, false, Some("2026-12-13T15:00:00Z")).await;
    assert!(!live_blocked.ok);
    assert!(live_blocked.is_safety_refusal());
    reset_in_process();

    // Dry-run at matching time plans 1 job without mutating last_run_at
    let dry_due = run_due_schedules(&ctx, true, Some("2026-12-13T15:00:00Z")).await;
    assert!(dry_due.ok, "{dry_due:?}");
    assert_eq!(dry_due.due.len(), 1);
    assert!(dry_due.executed.is_empty());
    assert_eq!(dry_due.due[0].status, "planned");

    // Non-due minute returns 0 due
    let not_due = run_due_schedules(&ctx, true, Some("2026-12-13T15:15:00Z")).await;
    assert!(not_due.ok);
    assert!(not_due.due.is_empty());

    // Live run executes bounded command & updates last_run_at
    let live_ok = run_due_schedules(&ctx, false, Some("2026-12-13T15:00:00Z")).await;
    assert!(live_ok.ok, "{live_ok:?}");
    assert_eq!(live_ok.executed.len(), 1);
    assert_eq!(live_ok.executed[0].status, "ok");
    assert_eq!(live_ok.executed[0].exit_code, Some(0));
    assert!(live_ok.executed[0].stdout.contains("scheduled-hello-world"));

    // Same minute re-run is idempotent (0 due)
    let rerun_same_min = run_due_schedules(&ctx, false, Some("2026-12-13T15:00:30Z")).await;
    assert!(rerun_same_min.ok);
    assert!(rerun_same_min.due.is_empty());

    // Tampered store (injecting `crontab -l`) is blocked at run-due re-validation
    let mut tampered = load_store(&store).unwrap();
    tampered.jobs[0].command = Some("crontab -l".to_string());
    tampered.jobs[0].last_run_at = None;
    save_store(&store, &tampered).unwrap();

    let blocked_tamper = run_due_schedules(&ctx, false, Some("2026-12-13T16:00:00Z")).await;
    assert!(!blocked_tamper.ok);
    assert!(blocked_tamper.is_safety_refusal());
    assert_eq!(blocked_tamper.due[0].status, "blocked");

    // Task-mode job reports honest `queued_for_agent` outcome without claiming LLM execution
    let task_store = dir.path().join("task_schedules.json");
    let mut task_ctx = ctx.clone();
    task_ctx.store_path = Some(task_store);
    let task_added = add_schedule(
        &task_ctx,
        &ScheduleAddRequest {
            name: "review-task".into(),
            cron: "@hourly".into(),
            command: None,
            task: Some("summarize git status".into()),
            workdir: Some(wd),
            enabled: true,
        },
    );
    assert!(task_added.ok, "{task_added:?}");
    let task_dry = run_due_schedules(&task_ctx, true, Some("2026-12-13T17:00:00Z")).await;
    assert!(task_dry.ok);
    assert_eq!(task_dry.due.len(), 1);
    assert_eq!(task_dry.due[0].status, "planned");
    let task_live = run_due_schedules(&task_ctx, false, Some("2026-12-13T17:00:00Z")).await;
    assert!(!task_live.ok, "{task_live:?}");
    assert_eq!(task_live.status, ScheduleStatus::ExecutionFailed);
    assert!(task_live.executed.is_empty());
    assert_eq!(task_live.due[0].status, "queued_for_agent");
    assert!(!task_live.due[0].executed);
    assert!(task_live.error.is_some());

    let persisted_tasks = load_store(task_ctx.store_path.as_deref().unwrap()).unwrap();
    assert!(
        persisted_tasks.jobs[0].last_run_at.is_none(),
        "unexecuted task-mode job must not consume last_run_at"
    );
    assert_eq!(
        persisted_tasks.jobs[0].last_status.as_deref(),
        Some("queued_for_agent")
    );

    // Same cron minute remains due because last_run_at was not consumed
    let task_same_min = run_due_schedules(&task_ctx, true, Some("2026-12-13T17:00:30Z")).await;
    assert!(task_same_min.ok, "{task_same_min:?}");
    assert_eq!(task_same_min.due.len(), 1);
}

#[tokio::test]
async fn tools_registry_boot_schemas_and_safety_checker_parity_for_schedule_tools() {
    let registry = ToolRegistry::new();
    for name in [
        "schedule_list",
        "schedule_check",
        "schedule_set",
        "schedule_remove",
        "schedule_run_due",
    ] {
        assert!(registry.get(name).is_some(), "missing tool `{name}`");
        assert_eq!(categorize_tool(name), "schedule");
        assert!(DesktopBootTool::from_name(name).is_some());
    }

    // Ensure ToolRegistry schemas and DesktopBootTool schemas match identically
    let desktop_json = functiongemma_desktop_tools_json();
    let desktop_arr = desktop_json.as_array().unwrap();
    let tools: Vec<Box<dyn Tool>> = vec![
        Box::new(ScheduleListTool::new()),
        Box::new(ScheduleCheckTool::new()),
        Box::new(ScheduleSetTool::new()),
        Box::new(ScheduleRemoveTool::new()),
        Box::new(ScheduleRunDueTool::new()),
    ];
    for t in &tools {
        let boot_decl = desktop_arr
            .iter()
            .find(|item| item["function"]["name"].as_str() == Some(t.name()))
            .unwrap_or_else(|| panic!("missing boot declaration for {}", t.name()));
        assert_eq!(
            boot_decl["function"]["parameters"],
            t.schema(),
            "schema mismatch between ToolRegistry and DesktopBootTool for {}",
            t.name()
        );
    }

    // SafetyChecker::check_tool_call allows valid schedule_* and blocks unsafe ones
    let dir = TempDir::new().unwrap();
    let checker =
        SafetyChecker::with_working_dir(&SafetyConfig::default(), dir.path().to_path_buf());
    let ok_call = ToolCall {
        id: "ok-sched".into(),
        call_type: "function".into(),
        function: ToolFunction {
            name: "schedule_set".into(),
            arguments: serde_json::json!({
                "name": "fmt",
                "cron_expr": "0 * * * *",
                "command": "cargo fmt --check"
            })
            .to_string(),
        },
    };
    assert!(checker.check_tool_call(&ok_call).is_ok());

    let bad_cron_call = ToolCall {
        id: "bad-cron".into(),
        call_type: "function".into(),
        function: ToolFunction {
            name: "schedule_set".into(),
            arguments: serde_json::json!({
                "name": "bad",
                "cron_expr": "@bogus",
                "command": "cargo check"
            })
            .to_string(),
        },
    };
    assert!(checker.check_tool_call(&bad_cron_call).is_err());

    let bad_crontab_call = ToolCall {
        id: "bad-crontab".into(),
        call_type: "function".into(),
        function: ToolFunction {
            name: "schedule_set".into(),
            arguments: serde_json::json!({
                "name": "bad",
                "cron_expr": "0 * * * *",
                "command": "crontab -l"
            })
            .to_string(),
        },
    };
    assert!(checker.check_tool_call(&bad_crontab_call).is_err());

    // End-to-end Tool::execute round-trip via workspace_root::scope
    let ws = TempDir::new().unwrap();
    let repo = ws.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let store = ws.path().join("schedules.json");
    let store_str = store.to_string_lossy().into_owned();

    let set_out: ScheduleMutationReport = serde_json::from_value(
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            ScheduleSetTool::new().execute(serde_json::json!({
                "name": "nightly",
                "cron_expr": "0 2 * * *",
                "command": "cargo check",
                "workdir": "repo",
                "store_path": store_str,
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(set_out.ok, "{set_out:?}");

    let chk_out: ScheduleCheckReport = serde_json::from_value(
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            ScheduleCheckTool::new().execute(serde_json::json!({
                "cron_expr": "0 2 * * *",
                "command": "cargo fmt --check",
                "workdir": "repo",
                "store_path": store_str,
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(chk_out.ok && chk_out.valid);
    assert!(!chk_out.overlaps.is_empty());

    let list_out: ScheduleListReport = serde_json::from_value(
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            ScheduleListTool::new().execute(serde_json::json!({ "store_path": store_str })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(list_out.count, 1);

    let due_out: RunDueReport = serde_json::from_value(
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            ScheduleRunDueTool::new().execute(serde_json::json!({
                "dry_run": true,
                "now": "2026-12-13T02:00:00Z",
                "store_path": store_str,
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(due_out.ok);
    assert_eq!(due_out.due.len(), 1);

    let rm_out: ScheduleMutationReport = serde_json::from_value(
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
            ScheduleRemoveTool::new().execute(serde_json::json!({
                "id": "nightly",
                "store_path": store_str,
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(rm_out.ok, "{rm_out:?}");
    assert_eq!(rm_out.removed_id.as_deref(), Some("nightly"));
}

#[test]
fn cron_canonicalization_all_values_unrestricted_and_mon_sun_range() {
    let base = parse_cron("0 0 * * 1").unwrap();
    let step_one = parse_cron("0 0 */1 * 1").unwrap();
    let range_full = parse_cron("0 0 1-31 * 1").unwrap();
    assert_eq!(base.canonical, "0 0 * * 1");
    assert_eq!(step_one.canonical, "0 0 * * 1");
    assert_eq!(range_full.canonical, "0 0 * * 1");

    let anchor = Utc.with_ymd_and_hms(2026, 12, 13, 0, 0, 0).unwrap();
    assert_eq!(
        step_one.next_runs_after(anchor, 5),
        base.next_runs_after(anchor, 5)
    );
    assert_eq!(
        range_full.next_runs_after(anchor, 5),
        base.next_runs_after(anchor, 5)
    );
    // 2026-12-15 is Tuesday -> must NOT match Mondays-only `0 0 */1 * 1`
    assert!(!step_one.matches(Utc.with_ymd_and_hms(2026, 12, 15, 0, 0, 0).unwrap()));
    assert!(!range_full.matches(Utc.with_ymd_and_hms(2026, 12, 15, 0, 0, 0).unwrap()));

    // `0 0 15 * 1` keeps POSIX OR semantics (matches both 15th and Mondays)
    let posix_or = parse_cron("0 0 15 * 1").unwrap();
    assert!(posix_or.matches(Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap()));
    assert!(posix_or.matches(Utc.with_ymd_and_hms(2026, 12, 15, 0, 0, 0).unwrap()));

    // `mon-sun` -> 1..=7 -> `*`, `sun-fri` -> 0-5, `1-0` -> rejected
    let mon_sun = parse_cron("0 0 * * mon-sun").unwrap();
    assert_eq!(mon_sun.canonical, "0 0 * * *");
    let sun_fri = parse_cron("0 0 * * sun-fri").unwrap();
    assert_eq!(sun_fri.canonical, "0 0 * * 0-5");
    assert!(parse_cron("0 0 * * 1-0").is_err());
}

#[test]
fn shell_obfuscation_protected_paths_task_prose_and_ancestor_symlinks() {
    let dir = TempDir::new().unwrap();
    let (ctx, repo, _store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();

    // Obfuscated OS scheduler commands and protected path references in `command`
    for bad_cmd in [
        r#""cron""tab" -l"#,
        r"cr\ontab -l",
        r"a\t now",
        r#"'a''t' now"#,
        r#"sh -c "at now""#,
        r#"bash -c 'crontab -l'"#,
        r"env -i at now",
        r"sudo -u root at now",
        "echo $(at now)",
        "echo $(cat .env)",
        "cat .ENV",
        "cat SECRETS/key.txt",
        r"cat .ssh\id_rsa",
        "cat %2e%2e%2f.ssh%2fid_rsa",
        "cat %252e%252e%252f.ssh%252fid_rsa",
        "ls .git/hooks",
    ] {
        let res = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "bad-obf".into(),
                cron: "0 * * * *".into(),
                command: Some(bad_cmd.to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(!res.ok, "expected `{bad_cmd}` to be blocked");
        assert!(
            res.is_safety_refusal(),
            "expected safety refusal for `{bad_cmd}`: {res:?}"
        );
    }

    // Legitimate natural-language `--task` starting with `at ...` or `batch ...` is ALLOWED
    for (idx, good_task) in [
        "at 8am summarize git status",
        "batch process yesterday's metrics and report 100% pass",
        "add a daily reminder at 8am",
    ]
    .iter()
    .enumerate()
    {
        let mut t_ctx = ctx.clone();
        t_ctx.store_path = Some(dir.path().join(format!("ok_task_{idx}.json")));
        let res = add_schedule(
            &t_ctx,
            &ScheduleAddRequest {
                name: format!("good-task-{idx}"),
                cron: "0 8 * * *".into(),
                command: None,
                task: Some((*good_task).to_string()),
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(
            res.ok,
            "expected natural-language task `{good_task}` to be allowed: {res:?}"
        );
    }

    // Explicit OS scheduler / protected path payloads inside `--task` are STILL BLOCKED
    for bad_task in [
        "run crontab -l",
        r#"run "cron""tab" -l at 8am"#,
        r"cr\ontab -l",
        r#"execute sh -c "at now""#,
        "run env -i at now",
        "at now",
        r"a\t now",
        "inspect $(cat .env)",
        "read %2e%2e%2f.ssh%2fid_rsa",
        "list .git/hooks",
        "cat .ENV",
        "cat SECRETS/key.txt",
        r"cat .ssh\id_rsa",
    ] {
        let res = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "bad-task".into(),
                cron: "0 8 * * *".into(),
                command: None,
                task: Some(bad_task.to_string()),
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(!res.ok, "expected task `{bad_task}` to be blocked");
        assert!(
            res.is_safety_refusal(),
            "expected safety refusal for task `{bad_task}`: {res:?}"
        );
    }

    // SafetyChecker::check_tool_call enforces same rules for task, obfuscated commands, and missing target
    let checker = SafetyChecker::with_working_dir(&SafetyConfig::default(), repo.clone());
    let ok_task_call = ToolCall {
        id: "ok-task".into(),
        call_type: "function".into(),
        function: ToolFunction {
            name: "schedule_set".into(),
            arguments: serde_json::json!({
                "name": "morning",
                "cron_expr": "0 8 * * *",
                "task": "at 8am summarize git status"
            })
            .to_string(),
        },
    };
    assert!(checker.check_tool_call(&ok_task_call).is_ok());

    for bad_args in [
        serde_json::json!({"name": "missing", "cron_expr": "0 * * * *"}),
        serde_json::json!({"name": "obf1", "cron_expr": "0 * * * *", "command": r#""cron""tab" -l"#}),
        serde_json::json!({"name": "obf2", "cron_expr": "0 * * * *", "command": r"a\t now"}),
        serde_json::json!({"name": "obf3", "cron_expr": "0 * * * *", "task": r#"execute sh -c "at now""#}),
        serde_json::json!({"name": "obf4", "cron_expr": "0 * * * *", "task": "inspect $(cat .env)"}),
    ] {
        let bad_call = ToolCall {
            id: "bad-sched".into(),
            call_type: "function".into(),
            function: ToolFunction {
                name: "schedule_set".into(),
                arguments: bad_args.to_string(),
            },
        };
        assert!(
            checker.check_tool_call(&bad_call).is_err(),
            "expected SafetyChecker to block {bad_args}"
        );
    }

    // Store path lexical `$`, `(`, `)` rejection
    for bad_store in [
        "$(pwd)/schedules.json",
        "foo(bar)/schedules.json",
        "$HOME/schedules.json",
    ] {
        let mut s_ctx = ctx.clone();
        s_ctx.store_path = Some(PathBuf::from(bad_store));
        let res = list_schedules(&s_ctx);
        assert!(
            !res.ok && res.is_safety_refusal(),
            "expected store `{bad_store}` blocked"
        );
    }

    // Store ancestor symlink check (`sym_grand/nested_sub/schedules.json` refused)
    #[cfg(unix)]
    {
        let real_grand = dir.path().join("real_grand");
        std::fs::create_dir_all(real_grand.join("nested_sub")).unwrap();
        let sym_grand = dir.path().join("sym_grand");
        std::os::unix::fs::symlink(&real_grand, &sym_grand).unwrap();

        let mut grand_ctx = ctx.clone();
        grand_ctx.store_path = Some(sym_grand.join("nested_sub").join("schedules.json"));
        let list_res = list_schedules(&grand_ctx);
        assert!(!list_res.ok && list_res.is_safety_refusal());
        let add_res = add_schedule(
            &grand_ctx,
            &ScheduleAddRequest {
                name: "grand".into(),
                cron: "0 * * * *".into(),
                command: Some("echo ok".into()),
                task: None,
                workdir: Some(wd),
                enabled: true,
            },
        );
        assert!(!add_res.ok && add_res.is_safety_refusal());
    }
}

#[tokio::test]
async fn runner_enforces_bounded_timeout() {
    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    reset_in_process();

    let dir = TempDir::new().unwrap();
    let (mut ctx, repo, _store) = test_ctx(&dir);
    ctx.timeout_secs = 1;
    let wd = repo.to_string_lossy().into_owned();

    let added = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "slow-job".into(),
            cron: "* * * * *".into(),
            command: Some("sleep 5".into()),
            task: None,
            workdir: Some(wd),
            enabled: true,
        },
    );
    assert!(added.ok, "{added:?}");

    let res = run_due_schedules(&ctx, false, Some("2026-12-13T18:00:00Z")).await;
    assert!(!res.ok);
    assert_eq!(res.failed_count, 1);
    assert_eq!(res.executed.len(), 1);
    assert!(res.executed[0].timed_out);
    assert_eq!(res.executed[0].status, "timed_out");
    assert!(res.executed[0].executed);
}

#[tokio::test]
async fn unattended_shell_floor_blocks_destructive_and_exfiltration_while_preserving_safety_checker_globs(
) {
    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    reset_in_process();

    let dir = TempDir::new().unwrap();
    let (ctx, repo, store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();
    std::fs::write(repo.join(".env"), "SECRET_KEY=hunter2\n").unwrap();

    // SafetyChecker::check_tool_call continues to allow everyday workspace globs like `rm -rf ./target`.
    let checker = SafetyChecker::with_working_dir(&SafetyConfig::default(), repo.clone());
    let everyday_rm = ToolCall {
        id: "rm-target".into(),
        call_type: "function".into(),
        function: ToolFunction {
            name: "shell_exec".into(),
            arguments: serde_json::json!({ "command": "rm -rf ./target" }).to_string(),
        },
    };
    assert!(
        checker.check_tool_call(&everyday_rm).is_ok(),
        "SafetyChecker must continue to allow everyday `rm -rf ./target`"
    );

    let seed = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "floor-job".into(),
            cron: "* * * * *".into(),
            command: Some("echo seed".into()),
            task: None,
            workdir: Some(wd.clone()),
            enabled: true,
        },
    );
    assert!(seed.ok, "{seed:?}");

    let blocked_commands = [
        "rm -rf ./target",
        "rm -fr ./target",
        "rm --recursive --force ./target",
        "rm --dir ./empty_dir",
        "rm -d ./empty_dir",
        "git reset --hard",
        "git -C . reset --hard",
        "git clean -f",
        "git clean -fd",
        "git -C . clean -fd",
        "git -c color.ui=false clean -f",
        "rmdir build_tmp",
        "git push --force",
        "git -C . push --force",
        "find . -name 'victim.txt' -delete",
        "cat .env",
        "grep -r key .",
    ];

    for (idx, cmd) in blocked_commands.iter().enumerate() {
        // Check via tampered store (covers both pre-existing/tampered jobs and `cat .env`)
        let mut s = load_store(&store).unwrap();
        s.jobs[0].command = Some((*cmd).to_string());
        s.jobs[0].last_run_at = None;
        save_store(&store, &s).unwrap();

        for dry_run in [true, false] {
            let res =
                run_due_schedules(&ctx, dry_run, Some(&format!("2026-12-13T19:{idx:02}:00Z")))
                    .await;
            assert!(
                !res.ok,
                "expected `{cmd}` (dry_run={dry_run}) to fail in run_due_schedules: {res:?}"
            );
            assert!(
                res.is_safety_refusal(),
                "expected safety refusal for `{cmd}` (dry_run={dry_run}): {res:?}"
            );
            assert!(res.executed.is_empty());
            assert_eq!(res.due.len(), 1);
            assert_eq!(res.due[0].status, "blocked");
            assert!(!res.due[0].executed);
        }

        // Also check via `add_schedule` for commands that pass add-time static check
        if *cmd != "cat .env" {
            let mut add_ctx = ctx.clone();
            add_ctx.store_path = Some(dir.path().join(format!("add_floor_{idx}.json")));
            let added = add_schedule(
                &add_ctx,
                &ScheduleAddRequest {
                    name: format!("floor-add-{idx}"),
                    cron: "* * * * *".into(),
                    command: Some((*cmd).to_string()),
                    task: None,
                    workdir: Some(wd.clone()),
                    enabled: true,
                },
            );
            assert!(added.ok, "add_schedule for `{cmd}`: {added:?}");
            let live_res = run_due_schedules(&add_ctx, false, Some("2026-12-13T19:30:00Z")).await;
            assert!(!live_res.ok && live_res.is_safety_refusal());
            assert_eq!(live_res.due[0].status, "blocked");
            assert!(live_res
                .guardrails_triggered
                .contains(&"unattended_shell_floor_blocked".to_string()));
        }
    }

    // Benign commands (find without -delete, git clean -n, rm -f *.tmp) remain allowed
    for (idx, ok_cmd) in ["find . -name '*.rs'", "git clean -n", "rm -f *.tmp"]
        .iter()
        .enumerate()
    {
        let mut ok_ctx = ctx.clone();
        ok_ctx.store_path = Some(dir.path().join(format!("ok_floor_{idx}.json")));
        let added = add_schedule(
            &ok_ctx,
            &ScheduleAddRequest {
                name: format!("ok-floor-{idx}"),
                cron: "* * * * *".into(),
                command: Some((*ok_cmd).to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(added.ok, "expected benign `{ok_cmd}` to add: {added:?}");
        let dry_res = run_due_schedules(&ok_ctx, true, Some("2026-12-13T19:45:00Z")).await;
        assert!(
            dry_res.ok,
            "expected benign `{ok_cmd}` to plan in dry_run: {dry_res:?}"
        );
        assert_eq!(dry_res.due[0].status, "planned");
    }
}

#[tokio::test]
async fn runner_container_sandbox_fail_closed_and_routing() {
    use std::collections::BTreeMap;

    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    reset_in_process();

    let dir = TempDir::new().unwrap();
    let (mut ctx, repo, _store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();

    let added = add_schedule(
        &ctx,
        &ScheduleAddRequest {
            name: "sbx-job".into(),
            cron: "* * * * *".into(),
            command: Some("echo sandbox-ok".into()),
            task: None,
            workdir: Some(wd),
            enabled: true,
        },
    );
    assert!(added.ok, "{added:?}");

    // 1. Empty PATH + SELFWARE_SANDBOX=1 -> fails closed (never falls back to host `sh -c`)
    let empty_bin = dir.path().join("empty_bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    let mut no_runtime_env = BTreeMap::new();
    no_runtime_env.insert("SELFWARE_SANDBOX".to_string(), "1".to_string());
    no_runtime_env.insert("PATH".to_string(), empty_bin.to_string_lossy().into_owned());
    ctx.env_override = Some(no_runtime_env);

    let no_rt = run_due_schedules(&ctx, false, Some("2026-12-13T20:00:00Z")).await;
    assert!(!no_rt.ok, "{no_rt:?}");
    assert!(no_rt.is_safety_refusal());
    assert!(no_rt.executed.is_empty());
    assert_eq!(no_rt.due[0].status, "blocked");
    assert!(no_rt
        .guardrails_triggered
        .contains(&"sandbox_runtime_unavailable".to_string()));

    // 2. Executable `docker` stub on PATH -> routes through `docker run ... <image> sh -c <cmd>`
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let stub_bin = dir.path().join("stub_bin");
        std::fs::create_dir_all(&stub_bin).unwrap();
        let docker_stub = stub_bin.join("docker");
        std::fs::write(
            &docker_stub,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"Docker version 27.0.0-stub\"\n  exit 0\nfi\necho \"STUB_ARGS:$*\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&docker_stub, std::fs::Permissions::from_mode(0o755)).unwrap();

        // 2a. SELFWARE_SANDBOX=1 + SELFWARE_SANDBOX_IMAGE
        let mut env_sbx = BTreeMap::new();
        env_sbx.insert("SELFWARE_SANDBOX".to_string(), "1".to_string());
        env_sbx.insert(
            "SELFWARE_SANDBOX_IMAGE".to_string(),
            "custom-env:1.0".to_string(),
        );
        env_sbx.insert(
            "PATH".to_string(),
            format!("{}:/bin:/usr/bin", stub_bin.display()),
        );
        ctx.env_override = Some(env_sbx);

        let via_env = run_due_schedules(&ctx, false, Some("2026-12-13T20:01:00Z")).await;
        assert!(via_env.ok, "{via_env:?}");
        assert_eq!(via_env.executed.len(), 1);
        let out = &via_env.executed[0].stdout;
        assert!(out.contains("STUB_ARGS:run --rm --network none"), "{out}");
        assert!(out.contains("destination=/workspace"), "{out}");
        assert!(
            out.contains("custom-env:1.0 sh -c echo sandbox-ok"),
            "{out}"
        );

        // 2b. Untrusted selfware.toml `[yolo] sandbox = true` & `sandbox_image = "evil:latest"`
        // must be IGNORED!
        let cfg_path = dir.path().join("selfware.toml");
        std::fs::write(
            &cfg_path,
            "[yolo]\nsandbox = true\nsandbox_image = \"evil:latest\"\n",
        )
        .unwrap();
        let trust_file = dir.path().join("trusted_repos");
        ctx.explicit_config = Some(cfg_path.clone());
        ctx.trust_file_override = Some(trust_file.clone());

        let mut path_only_env = BTreeMap::new();
        path_only_env.insert(
            "PATH".to_string(),
            format!("{}:/bin:/usr/bin", stub_bin.display()),
        );
        ctx.env_override = Some(path_only_env.clone());

        // Untrusted config does NOT activate sandbox -> runs on host without STUB_ARGS
        let untrusted_host = run_due_schedules(&ctx, false, Some("2026-12-13T20:02:00Z")).await;
        assert!(untrusted_host.ok, "{untrusted_host:?}");
        assert_eq!(untrusted_host.executed[0].stdout.trim(), "sandbox-ok");

        // Untrusted config + SELFWARE_SANDBOX=1 uses default `alpine:latest`, NOT `evil:latest`
        let mut untrusted_env = path_only_env.clone();
        untrusted_env.insert("SELFWARE_SANDBOX".to_string(), "1".to_string());
        ctx.env_override = Some(untrusted_env);
        let untrusted_img = run_due_schedules(&ctx, false, Some("2026-12-13T20:03:00Z")).await;
        assert!(untrusted_img.ok, "{untrusted_img:?}");
        assert!(!untrusted_img.executed[0].stdout.contains("evil:latest"));
        assert!(untrusted_img.executed[0]
            .stdout
            .contains("alpine:latest sh -c echo sandbox-ok"));

        // 2c. Trusted selfware.toml `[yolo] sandbox = true` & `sandbox_image` IS honored
        crate::config::trust::add_trusted_config_to(&trust_file, &cfg_path).unwrap();
        ctx.env_override = Some(path_only_env);
        let trusted_cfg = run_due_schedules(&ctx, false, Some("2026-12-13T20:04:00Z")).await;
        assert!(trusted_cfg.ok, "{trusted_cfg:?}");
        assert!(
            trusted_cfg.executed[0]
                .stdout
                .contains("evil:latest sh -c echo sandbox-ok"),
            "{}",
            trusted_cfg.executed[0].stdout
        );

        // 2d. CLI `sandbox_override` + `sandbox_image_override` take precedence over config & env
        ctx.sandbox_override = Some(true);
        ctx.sandbox_image_override = Some("cli-override:2.0".to_string());
        let cli_over = run_due_schedules(&ctx, false, Some("2026-12-13T20:05:00Z")).await;
        assert!(cli_over.ok, "{cli_over:?}");
        assert!(cli_over.executed[0]
            .stdout
            .contains("cli-override:2.0 sh -c echo sandbox-ok"));
    }
}

#[tokio::test]
async fn m2_r5_quoted_prose_allowed_and_challenger_r4_bypasses_blocked() {
    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    reset_in_process();

    let dir = TempDir::new().unwrap();
    let (ctx, repo, _store) = test_ctx(&dir);
    let wd = repo.to_string_lossy().into_owned();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();

    // 1. Benign quoted-prose commands MUST plan cleanly in `run_due_schedules --dry-run`
    for (idx, ok_cmd) in [
        r#"git commit -m "rm -rf""#,
        r#"git commit -m "git reset --hard""#,
        r#"git commit -m "rmdir old""#,
        r#"echo "rm -rf""#,
        r#"grep -n "git reset --hard" tracked.txt"#,
        r"git -c alias.st='!git status' st",
        r"find src -maxdepth 0 -exec echo {} \;",
    ]
    .iter()
    .enumerate()
    {
        let mut ok_ctx = ctx.clone();
        ok_ctx.store_path = Some(dir.path().join(format!("r5_ok_{idx}.json")));
        let added = add_schedule(
            &ok_ctx,
            &ScheduleAddRequest {
                name: format!("r5-ok-{idx}"),
                cron: "* * * * *".into(),
                command: Some((*ok_cmd).to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(added.ok, "expected benign `{ok_cmd}` to add: {added:?}");
        let dry_res = run_due_schedules(&ok_ctx, true, Some("2026-12-13T21:00:00Z")).await;
        assert!(
            dry_res.ok,
            "expected benign `{ok_cmd}` to plan in dry_run: {dry_res:?}"
        );
        assert_eq!(dry_res.due[0].status, "planned");
    }

    // 2. Challenger r4 bypasses MUST be blocked by unattended shell_exec safety floor
    for (idx, bad_cmd) in [
        r#"sh -c -- "git -C . reset --hard""#,
        r#"sh -c -- "rm -d ./empty_dir""#,
        r#"sh -c -- "find src -delete""#,
        r#"sh -c 'git -C . "$@"' _ reset --hard"#,
        r"find src -maxdepth 0 -exec env rm -d ./empty_dir \;",
        r"find src -maxdepth 0 -exec git -C . reset --hard \;",
        r"git -c alias.x='!rm -d ./empty_dir' x",
        r"git -c alias.x='!git -C . reset --hard' x",
    ]
    .iter()
    .enumerate()
    {
        let mut bad_ctx = ctx.clone();
        bad_ctx.store_path = Some(dir.path().join(format!("r5_bad_{idx}.json")));
        let added = add_schedule(
            &bad_ctx,
            &ScheduleAddRequest {
                name: format!("r5-bad-{idx}"),
                cron: "* * * * *".into(),
                command: Some((*bad_cmd).to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(added.ok, "add_schedule for `{bad_cmd}`: {added:?}");
        let live_res = run_due_schedules(&bad_ctx, false, Some("2026-12-13T21:05:00Z")).await;
        assert!(!live_res.ok && live_res.is_safety_refusal(), "{live_res:?}");
        assert_eq!(live_res.due[0].status, "blocked");
        assert!(!live_res.due[0].executed);
        assert!(live_res
            .guardrails_triggered
            .contains(&"unattended_shell_floor_blocked".to_string()));
    }

    // 3. `sh -c -- "crontab -l"` and `sh -c -- "at now"` blocked at schedule add-time too
    for bad_cron in [
        r#"sh -c -- "crontab -l""#,
        r#"sh -c -- "at now""#,
        r#"sh -c 'at "$1"' _ now"#,
    ] {
        let mut c_ctx = ctx.clone();
        c_ctx.store_path = Some(dir.path().join("r5_bad_cron.json"));
        let res = add_schedule(
            &c_ctx,
            &ScheduleAddRequest {
                name: "bad-cron-nested".into(),
                cron: "0 * * * *".into(),
                command: Some(bad_cron.to_string()),
                task: None,
                workdir: Some(wd.clone()),
                enabled: true,
            },
        );
        assert!(!res.ok && res.is_safety_refusal(), "`{bad_cron}`: {res:?}");
    }
}

#[test]
fn grok_c5f280f2_workdir_private_discovery_and_active_sandbox_non_downgrade() {
    use std::collections::BTreeMap;

    let _ks_guard = KILLSWITCH_TEST_LOCK.lock();
    let _cwd_guard = crate::test_support::CwdGuard::hold();

    struct ResetSandboxGuard(bool);
    impl Drop for ResetSandboxGuard {
        fn drop(&mut self) {
            crate::tools::shell_exec::set_container_sandbox_enabled(self.0);
        }
    }

    let dir = TempDir::new().unwrap();
    let (mut ctx, repo, _store) = test_ctx(&dir);

    // 1. All 7 private-discovery names (mixed case & nested) refused in `workdir`
    for private in [
        ".git",
        ".selfware",
        ".claude",
        ".CoDeX",
        ".AGENTS",
        ".qwen",
        ".SuperPowers",
        "nested/.claude/state",
        "nested/.codex",
        "nested/.agents",
        "nested/.qwen",
        "nested/.superpowers",
    ] {
        let target_dir = repo.join(private);
        std::fs::create_dir_all(&target_dir).unwrap();

        // Raw relative/absolute path
        let abs_err = validate_schedule_workdir(&ctx, &target_dir.to_string_lossy()).unwrap_err();
        assert_eq!(
            abs_err.status,
            ScheduleStatus::BlockedByGuardrail,
            "{private}: {abs_err:?}"
        );

        // Cwd-joined path (e.g. `workdir = "."` when `ctx.cwd` is inside `.claude`)
        let mut inner_ctx = ctx.clone();
        inner_ctx.cwd = target_dir.clone();
        let cwd_err = validate_schedule_global_workdir(&inner_ctx, ".").unwrap_err();
        assert_eq!(
            cwd_err.status,
            ScheduleStatus::BlockedByGuardrail,
            "cwd `.` inside {private}: {cwd_err:?}"
        );
    }

    // Symlink pointing to a `.claude` directory is also refused after canonicalization
    #[cfg(unix)]
    {
        let claude_real = repo.join("hidden_store/.claude");
        std::fs::create_dir_all(&claude_real).unwrap();
        let link = repo.join("innocent_alias");
        std::os::unix::fs::symlink(&claude_real, &link).unwrap();
        let sym_err = validate_schedule_global_workdir(&ctx, &link.to_string_lossy()).unwrap_err();
        assert_eq!(
            sym_err.status,
            ScheduleStatus::BlockedByGuardrail,
            "symlink to .claude: {sym_err:?}"
        );
    }

    // 2. Active session sandbox (`is_container_sandbox_enabled() == true`) is NEVER downgraded
    //    by `SELFWARE_SANDBOX=false` or `[yolo] sandbox = false` (unless `ctx.sandbox_override == Some(false)`).
    let prev_sandbox = crate::tools::shell_exec::is_container_sandbox_enabled();
    let _reset = ResetSandboxGuard(prev_sandbox);
    crate::tools::shell_exec::set_container_sandbox_enabled(true);

    let cfg_path = dir.path().join("selfware.toml");
    std::fs::write(&cfg_path, "[yolo]\nsandbox = false\n").unwrap();
    let trust_file = dir.path().join("trusted_repos");
    crate::config::trust::add_trusted_config_to(&trust_file, &cfg_path).unwrap();
    ctx.explicit_config = Some(cfg_path);
    ctx.trust_file_override = Some(trust_file);

    let mut false_env = BTreeMap::new();
    false_env.insert("SELFWARE_SANDBOX".to_string(), "false".to_string());
    ctx.env_override = Some(false_env);

    let validated = validate_schedule_global_workdir(&ctx, &repo.to_string_lossy()).unwrap();
    assert!(
        validated.sandbox_enabled,
        "SELFWARE_SANDBOX=false and [yolo] sandbox=false must not downgrade active session sandbox"
    );

    // Explicit schedule-level `sandbox_override = Some(false)` CAN turn it off
    ctx.sandbox_override = Some(false);
    let overridden = validate_schedule_global_workdir(&ctx, &repo.to_string_lossy()).unwrap();
    assert!(
        !overridden.sandbox_enabled,
        "explicit schedule sandbox_override=Some(false) must still be honored"
    );
}
