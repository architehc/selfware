use super::*;
use crate::tools::Tool;

// =========================================================================
// parse_build_output tests
// =========================================================================

#[test]
fn test_parse_build_output_successfully_built() {
    let stdout = "Step 3/3: COPY . /app\nSuccessfully built abc123def456";
    assert_eq!(
        parse_build_output(stdout, ""),
        Some("abc123def456".to_string())
    );
}

#[test]
fn test_parse_build_output_sha256() {
    let stderr = "writing image sha256:deadbeef01234567890";
    assert_eq!(
        parse_build_output("", stderr),
        Some("deadbeef01234567890".to_string())
    );
}

#[test]
fn test_parse_build_output_sha256_with_trailing_text() {
    let stderr = "writing image sha256:abc123 done";
    assert_eq!(parse_build_output("", stderr), Some("abc123".to_string()));
}

#[test]
fn test_parse_build_output_no_match() {
    assert_eq!(
        parse_build_output("just some log output", "another line"),
        None
    );
}

#[test]
fn test_parse_build_output_empty() {
    assert_eq!(parse_build_output("", ""), None);
}

#[test]
fn test_parse_build_output_in_stderr() {
    let stderr = "Step 1/3: FROM ubuntu\nStep 2/3: RUN apt-get update\nSuccessfully built xyz789";
    assert_eq!(parse_build_output("", stderr), Some("xyz789".to_string()));
}

#[test]
fn test_parse_build_output_prefers_first_match_in_stdout() {
    let stdout = "Successfully built first_id\nSuccessfully built second_id";
    assert_eq!(parse_build_output(stdout, ""), Some("first_id".to_string()));
}

// =========================================================================
// truncate_output tests
// =========================================================================

#[test]
fn test_truncate_output_short() {
    let short = "hello world";
    assert_eq!(truncate_output(short, 100), short);
}

#[test]
fn test_truncate_output_exact() {
    let s = "12345";
    assert_eq!(truncate_output(s, 5), "12345");
}

#[test]
fn test_truncate_output_long() {
    let long = "x".repeat(1000);
    let result = truncate_output(&long, 50);
    assert!(result.len() < 1000);
    assert!(result.contains("truncated"));
}

#[test]
fn test_truncate_output_empty() {
    assert_eq!(truncate_output("", 100), "");
}

// =========================================================================
// Tool name tests
// =========================================================================

#[test]
fn test_container_run_name() {
    assert_eq!(ContainerRun.name(), "container_run");
}

#[test]
fn test_container_stop_name() {
    assert_eq!(ContainerStop.name(), "container_stop");
}

#[test]
fn test_container_list_name() {
    assert_eq!(ContainerList.name(), "container_list");
}

#[test]
fn test_container_logs_name() {
    assert_eq!(ContainerLogs.name(), "container_logs");
}

#[test]
fn test_container_exec_name() {
    assert_eq!(ContainerExec.name(), "container_exec");
}

#[test]
fn test_container_build_name() {
    assert_eq!(ContainerBuild.name(), "container_build");
}

#[test]
fn test_container_images_name() {
    assert_eq!(ContainerImages.name(), "container_images");
}

#[test]
fn test_container_pull_name() {
    assert_eq!(ContainerPull.name(), "container_pull");
}

#[test]
fn test_container_remove_name() {
    assert_eq!(ContainerRemove.name(), "container_remove");
}

#[test]
fn test_compose_up_name() {
    assert_eq!(ComposeUp.name(), "compose_up");
}

// =========================================================================
// Tool description tests
// =========================================================================

#[test]
fn test_all_descriptions_non_empty() {
    assert!(!ContainerRun.description().is_empty());
    assert!(!ContainerStop.description().is_empty());
    assert!(!ContainerList.description().is_empty());
    assert!(!ContainerLogs.description().is_empty());
    assert!(!ContainerExec.description().is_empty());
    assert!(!ContainerBuild.description().is_empty());
    assert!(!ContainerImages.description().is_empty());
    assert!(!ContainerPull.description().is_empty());
    assert!(!ContainerRemove.description().is_empty());
    assert!(!ComposeUp.description().is_empty());
}

// =========================================================================
// Tool schema tests
// =========================================================================

#[test]
fn test_container_run_schema_has_image() {
    let schema = ContainerRun.schema();
    assert!(schema["properties"].get("image").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("image")));
}

#[test]
fn test_container_run_schema_has_ports() {
    let schema = ContainerRun.schema();
    assert!(schema["properties"].get("ports").is_some());
}

#[test]
fn test_container_run_schema_has_volumes() {
    let schema = ContainerRun.schema();
    assert!(schema["properties"].get("volumes").is_some());
}

#[test]
fn test_container_run_schema_has_env() {
    let schema = ContainerRun.schema();
    assert!(schema["properties"].get("env").is_some());
}

#[test]
fn test_container_stop_schema_has_container() {
    let schema = ContainerStop.schema();
    assert!(schema["properties"].get("container").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("container")));
}

#[test]
fn test_container_exec_schema_has_command() {
    let schema = ContainerExec.schema();
    assert!(schema["properties"].get("command").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("container")));
    assert!(required.contains(&json!("command")));
}

#[test]
fn test_container_build_schema_has_tag() {
    let schema = ContainerBuild.schema();
    assert!(schema["properties"].get("tag").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("tag")));
}

#[test]
fn test_container_pull_schema_has_image() {
    let schema = ContainerPull.schema();
    assert!(schema["properties"].get("image").is_some());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&json!("image")));
}

#[test]
fn test_container_remove_schema_has_force() {
    let schema = ContainerRemove.schema();
    assert!(schema["properties"].get("force").is_some());
}

#[test]
fn test_container_logs_schema_has_tail() {
    let schema = ContainerLogs.schema();
    assert!(schema["properties"].get("tail").is_some());
    assert!(schema["properties"].get("since").is_some());
}

#[test]
fn test_compose_up_schema_has_path() {
    let schema = ComposeUp.schema();
    assert!(schema["properties"].get("path").is_some());
    assert!(schema["properties"].get("services").is_some());
}

// =========================================================================
// ContainerInfo serialization tests
// =========================================================================

#[test]
fn test_container_info_serialization() {
    let info = ContainerInfo {
        id: "abc123".to_string(),
        image: "nginx:latest".to_string(),
        command: "/docker-entrypoint.sh".to_string(),
        created: "2024-01-01".to_string(),
        status: "Up 5 minutes".to_string(),
        ports: "0.0.0.0:80->80/tcp".to_string(),
        names: "my-nginx".to_string(),
    };
    let json = serde_json::to_string(&info).unwrap();
    assert!(json.contains("abc123"));
    assert!(json.contains("nginx:latest"));
    assert!(json.contains("my-nginx"));
}

#[test]
fn test_image_info_serialization() {
    let info = ImageInfo {
        id: "sha256:abc".to_string(),
        repository: "nginx".to_string(),
        tag: "latest".to_string(),
        created: "3 days ago".to_string(),
        size: "142MB".to_string(),
    };
    let json = serde_json::to_string(&info).unwrap();
    assert!(json.contains("nginx"));
    assert!(json.contains("latest"));
    assert!(json.contains("142MB"));
}

// =========================================================================
// Runtime-specific schema field tests
// =========================================================================

#[test]
fn test_all_schemas_have_runtime_field() {
    let tools: Vec<Box<dyn Tool>> = vec![
        Box::new(ContainerRun),
        Box::new(ContainerStop),
        Box::new(ContainerList),
        Box::new(ContainerLogs),
        Box::new(ContainerExec),
        Box::new(ContainerBuild),
        Box::new(ContainerImages),
        Box::new(ContainerPull),
        Box::new(ContainerRemove),
        Box::new(ComposeUp),
    ];
    for tool in &tools {
        let schema = tool.schema();
        assert!(
            schema["properties"].get("runtime").is_some(),
            "Tool {} is missing runtime field in schema",
            tool.name()
        );
    }
}

// ---------------------------------------------------------------------------
// Option-shaped positional operands are refused before any runtime is probed
// or spawned (review, 0.9.2). `image: "--privileged"` used to yield a
// privileged container and `image: "--volume=/:/host"` bypassed
// validate_volume_spec and the Yolo volume guard.
// ---------------------------------------------------------------------------

async fn assert_refused_as_option(tool: &dyn Tool, args: serde_json::Value) {
    let err = tool
        .execute(args.clone())
        .await
        .expect_err("option-shaped operand must be refused");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("must be a name, not an option"),
        "{} {args}: {msg}",
        tool.name()
    );
}

#[tokio::test]
async fn container_run_refuses_option_shaped_image() {
    for image in [
        "--privileged",
        "--volume=/:/host",
        "-v/:/host",
        " --pid=host",
    ] {
        assert_refused_as_option(&ContainerRun, serde_json::json!({ "image": image })).await;
    }
}

#[tokio::test]
async fn container_operand_tools_refuse_option_shaped_names() {
    let exec_args = serde_json::json!({"container": "--privileged", "command": ["id"]});
    assert_refused_as_option(&ContainerExec, exec_args).await;
    assert_refused_as_option(
        &ContainerExec,
        serde_json::json!({"container": "--user=root", "command": ["id"]}),
    )
    .await;
    assert_refused_as_option(&ContainerStop, serde_json::json!({"container": "-t0"})).await;
    assert_refused_as_option(&ContainerLogs, serde_json::json!({"container": "--help"})).await;
    assert_refused_as_option(
        &ContainerRemove,
        serde_json::json!({"container": "--force"}),
    )
    .await;
    assert_refused_as_option(&ContainerPull, serde_json::json!({"image": "--all-tags"})).await;
    assert_refused_as_option(
        &ContainerBuild,
        serde_json::json!({"tag": "t", "path": "--file=/etc/passwd"}),
    )
    .await;
    assert_refused_as_option(
        &ContainerBuild,
        serde_json::json!({"tag": "t", "path": ".", "dockerfile": "-"}),
    )
    .await;
    assert_refused_as_option(
        &ComposeUp,
        serde_json::json!({"path": ".", "services": ["web", "--project-directory=/"]}),
    )
    .await;
    assert_refused_as_option(&ComposeUp, serde_json::json!({"path": ".", "file": "-"})).await;
    assert_refused_as_option(&ComposeDown, serde_json::json!({"path": "--x"})).await;
}

#[tokio::test]
async fn container_build_and_compose_refuse_paths_outside_policy() {
    crate::tools::file::reset_safety_config_for_tests();
    for (tool, args) in [
        (
            &ContainerBuild as &dyn Tool,
            serde_json::json!({"tag": "t", "path": "/etc"}),
        ),
        (
            &ContainerBuild as &dyn Tool,
            serde_json::json!({"tag": "t", "path": ".", "dockerfile": "/etc/passwd"}),
        ),
        (&ComposeUp as &dyn Tool, serde_json::json!({"path": "/etc"})),
        (
            &ComposeDown as &dyn Tool,
            serde_json::json!({"path": ".", "file": "/etc/passwd"}),
        ),
    ] {
        let err = tool
            .execute(args.clone())
            .await
            .expect_err("path outside policy must be refused");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("outside the allowed paths"),
            "{} {args}: {msg}",
            tool.name()
        );
    }
}

// =========================================================================
// container_run cancelled mid-run: still recorded, drained at task/session end
// =========================================================================
//
// A stub `docker` on PATH (under the shared env lock) records its argv and
// hangs, like `docker run` attached to a container. The test drops the
// tool future (what `run_tool_bounded` does on Ctrl-C) before any cidfile
// exists, then drains with the scripted FakeDriver — no real docker.

#[cfg(unix)]
fn write_dead_container_stubs(dir: &std::path::Path, names: &[&str]) {
    use std::os::unix::fs::PermissionsExt;
    for name in names {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[cfg(unix)]
struct StubDocker {
    _env: crate::test_support::EnvGuard,
    _dir: tempfile::TempDir,
    args_file: std::path::PathBuf,
}

/// `write_cid`: write a container id into the `--cidfile` operand and exit
/// 0 (a normal detached run); otherwise hang without writing it.
#[cfg(unix)]
fn stub_docker(write_cid: Option<&str>) -> StubDocker {
    use std::os::unix::fs::PermissionsExt;
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    let dir = tempfile::tempdir().unwrap();
    write_dead_container_stubs(dir.path(), &["podman", "podman-compose", "docker-compose"]);
    let args_file = dir.path().join("args");
    let tail = match write_cid {
        Some(cid) => format!(
            "prev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"--cidfile\" ]; then echo {cid} > \"$a\"; fi\n  prev=\"$a\"\ndone\necho {cid}\n"
        ),
        None => "sleep 60 &\nwait\n".to_string(),
    };
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ] || [ \"$1\" = \"info\" ] || ( [ \"$1\" = \"compose\" ] && [ \"$2\" = \"version\" ] ); then exit 0; fi\nprintf '%s\\n' \"$@\" > '{}.tmp' && mv '{}.tmp' '{}'\n{tail}",
        args_file.display(),
        args_file.display(),
        args_file.display()
    );
    let stub = dir.path().join("docker");
    std::fs::write(&stub, script).unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old}", dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "docker");
    StubDocker {
        _env: env,
        _dir: dir,
        args_file,
    }
}

/// The `selfware.run=<value>` label the stub was invoked with.
#[cfg(unix)]
fn run_label_from(args_file: &std::path::Path) -> String {
    let args = std::fs::read_to_string(args_file).unwrap();
    args.lines()
        .find_map(|l| l.strip_prefix("selfware.run="))
        .expect("docker run carries a selfware.run label")
        .to_string()
}

#[cfg(unix)]
fn entry_with_run_label(run: &str) -> crate::resources::Resource {
    crate::resources::ResourceRegistry::global()
        .snapshot()
        .resources
        .into_iter()
        .find(|r| {
            matches!(&r.handle,
                crate::resources::ResourceHandle::Container { run_label: Some(l), .. } if l == run)
        })
        .expect("container_run registered its container")
}

/// Start `container_run` (attached, so the stub's hang is the container
/// running), wait until the stub was invoked, then drop the future.
#[cfg(unix)]
async fn cancel_container_run_mid_run(owner: Option<crate::resources::Owner>) -> String {
    let stub = stub_docker(None);
    let args = serde_json::json!({"image": "alpine", "detach": false, "runtime": "docker"});
    let run = ContainerRun.execute(args);
    let mut fut: std::pin::Pin<Box<dyn std::future::Future<Output = _>>> = match owner {
        Some(owner) => Box::pin(crate::resources::context::scope(owner, run)),
        None => Box::pin(run),
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        tokio::select! {
            res = &mut fut => panic!("container_run returned before it was cancelled: {res:?}"),
            _ = tokio::time::sleep(std::time::Duration::from_millis(25)) => {}
        }
        if stub.args_file.exists() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "stub docker never ran"
        );
    }
    drop(fut);
    run_label_from(&stub.args_file)
}

#[tokio::test]
#[cfg(unix)]
async fn cancelled_container_run_is_recorded_and_drained_at_task_end() {
    use crate::resources::fake::FakeDriver;
    use crate::resources::teardown::{teardown_task, TeardownPolicy};
    use crate::resources::{Owner, ResourceHandle, ResourceRegistry, ResourceState};

    let task = format!("t-cancel-{}", uuid::Uuid::new_v4().simple());
    let run = cancel_container_run_mid_run(Some(Owner::for_task(task.clone()))).await;

    let entry = entry_with_run_label(&run);
    assert_eq!(entry.owner_task, task);
    assert_eq!(entry.state, ResourceState::Starting, "{entry:?}");
    assert!(
        matches!(&entry.handle, ResourceHandle::Container { id, task_label, .. }
            if id.is_empty() && task_label == &task),
        "{entry:?}"
    );

    let driver = FakeDriver::new();
    driver
        .run_labels
        .lock()
        .unwrap()
        .insert(run.clone(), "c0ffee0123456789".into());
    let policy = TeardownPolicy {
        deadline: std::time::Duration::from_millis(40),
        force_grace: std::time::Duration::from_millis(40),
        poll: std::time::Duration::from_millis(5),
    };
    let report = teardown_task(ResourceRegistry::global(), &driver, &task, policy).await;

    assert_eq!(report.released.len(), 1, "{report:?}");
    assert!(report.leaked.is_empty(), "{report:?}");
    assert_eq!(
        driver.calls(),
        vec![
            format!("lookup:docker:{run}"),
            "polite:container c0ffee012345".to_string(),
            "finalize:container c0ffee012345".to_string(),
        ]
    );
    let after = ResourceRegistry::global().get(&entry.id).unwrap();
    assert_eq!(after.state, ResourceState::Released);
    assert!(
        matches!(&after.handle, ResourceHandle::Container { id, .. } if id == "c0ffee0123456789"),
        "the resolved id is recorded: {after:?}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn cancelled_container_run_outside_a_task_is_drained_at_session_end() {
    use crate::resources::context::session_owner;
    use crate::resources::fake::FakeDriver;
    use crate::resources::teardown::{teardown_session, TeardownPolicy};
    use crate::resources::{ResourceRegistry, ResourceState};

    let run = cancel_container_run_mid_run(None).await;
    let entry = entry_with_run_label(&run);
    assert_eq!(entry.owner_task, session_owner());
    assert_eq!(entry.state, ResourceState::Starting);

    // Session teardown on a registry holding just this entry (the global
    // one is shared with concurrent tests); same session id.
    let reg = ResourceRegistry::in_memory();
    reg.adopt(entry.clone()).unwrap();
    let driver = FakeDriver::new();
    driver
        .run_labels
        .lock()
        .unwrap()
        .insert(run.clone(), "feedface01234567".into());
    let policy = TeardownPolicy {
        deadline: std::time::Duration::from_millis(40),
        force_grace: std::time::Duration::from_millis(40),
        poll: std::time::Duration::from_millis(5),
    };
    let report = teardown_session(&reg, &driver, policy).await;
    assert_eq!(report.released.len(), 1, "{report:?}");
    assert!(driver
        .calls()
        .contains(&"polite:container feedface0123".to_string()));
    assert_eq!(reg.get(&entry.id).unwrap().state, ResourceState::Released);
}

#[tokio::test]
#[cfg(unix)]
async fn container_run_that_returns_records_the_cidfile_id_as_live() {
    use crate::resources::{Owner, ResourceHandle, ResourceState};
    let stub = stub_docker(Some("abcabc0123456789"));
    let task = format!("t-live-{}", uuid::Uuid::new_v4().simple());
    let out = crate::resources::context::scope(
        Owner::for_task(task.clone()),
        ContainerRun.execute(serde_json::json!({"image": "alpine", "runtime": "docker"})),
    )
    .await
    .unwrap();
    assert_eq!(out["success"], true, "{out}");
    let entry = entry_with_run_label(&run_label_from(&stub.args_file));
    assert_eq!(entry.state, ResourceState::Live);
    assert_eq!(entry.owner_task, task);
    assert!(
        matches!(&entry.handle, ResourceHandle::Container { id, .. } if id == "abcabc0123456789"),
        "{entry:?}"
    );
}

#[tokio::test]
async fn container_exec_and_build_reject_invalid_env_and_build_arg_keys() {
    let bad_exec_key = ContainerExec
        .execute(serde_json::json!({
            "container": "app",
            "command": ["echo", "ok"],
            "env": {"BAD-KEY": "1"}
        }))
        .await;
    assert!(bad_exec_key.is_err());
    assert!(bad_exec_key
        .unwrap_err()
        .to_string()
        .contains("Invalid env var name"));

    let bad_exec_val = ContainerExec
        .execute(serde_json::json!({
            "container": "app",
            "command": ["echo", "ok"],
            "env": {"GOOD_KEY": "bad\0val"}
        }))
        .await;
    assert!(bad_exec_val.is_err());

    let bad_build_key = ContainerBuild
        .execute(serde_json::json!({
            "tag": "myapp:latest",
            "build_args": {"BAD=KEY": "1"}
        }))
        .await;
    assert!(bad_build_key.is_err());
    assert!(bad_build_key
        .unwrap_err()
        .to_string()
        .contains("Invalid build arg name"));
}

#[test]
fn container_volume_validation_blocks_macos_homes_and_case_varied_credentials() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();
    std::fs::create_dir_all(ws.join(".SSH")).unwrap();
    std::fs::create_dir_all(ws.join(".Claude")).unwrap();
    std::fs::create_dir_all(ws.join(".Selfware")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(ws.join(".SSH"), ws.join("keys_link")).unwrap();

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        for blocked in [
            "/Users:/data",
            "/Users/ivo:/data",
            "/users/ivo:/data",
            "/Users/ivo/.ssh:/data",
            "/Users/ivo/.SSH:/data",
            "/Users/ivo/.claude:/data",
            "/Users/ivo/.Claude:/data",
            "/Users/ivo/.codex:/data",
            "/Users/ivo/.agents:/data",
            "/Users/ivo/.qwen:/data",
            "/Users/ivo/.superpowers:/data",
            "/Users/ivo/.Selfware:/data",
            "/Users/ivo/Library/Keychains:/data",
            "~/Library/Keychains:/data",
            "./.SSH:/data",
            "./.Claude:/data",
            "./.Selfware:/data",
            "./.GIT/config:/data",
            &format!("{}/.SSH:/data", ws.display()),
            &format!("{}/.Claude:/data", ws.display()),
            &format!("{}/.Selfware:/data", ws.display()),
        ] {
            assert!(
                !crate::tools::container::validate_volume_spec(blocked),
                "expected volume spec `{blocked}` to be rejected"
            );
        }

        #[cfg(unix)]
        {
            let link_spec = format!("{}/keys_link:/data", ws.display());
            assert!(
                !crate::tools::container::validate_volume_spec(&link_spec),
                "symlink to .SSH inside workspace must be rejected: {link_spec}"
            );
        }

        for allowed in [
            "./data:/data:ro",
            &format!("{}/data:/data:rw", ws.display()),
        ] {
            assert!(
                crate::tools::container::validate_volume_spec(allowed),
                "expected clean workspace volume `{allowed}` to be allowed"
            );
        }
    });
}

#[tokio::test]
#[cfg(unix)]
async fn container_run_and_compose_up_fail_before_spawn_when_registry_persist_fails() {
    let stub = stub_docker(Some("deadbeef01234567"));
    let blocker_dir = tempfile::tempdir().unwrap();
    let blocker = blocker_dir.path().join("not-a-directory");
    std::fs::write(&blocker, b"blocker").unwrap();
    let failing_registry =
        crate::resources::ResourceRegistry::at_path(blocker.join("resources.json"));

    let run_err = ContainerRun
        .execute_with_registry(
            serde_json::json!({"image": "alpine", "runtime": "docker"}),
            &failing_registry,
        )
        .await
        .expect_err("container_run must fail when resource registry persist fails");
    assert!(
        format!("{run_err:#}").contains("Failed to persist container_run resource entry"),
        "unexpected error: {run_err:#}"
    );
    assert!(
        !stub.args_file.exists(),
        "docker run must not be spawned when resource registration fails"
    );

    let compose_ws = tempfile::tempdir().unwrap();
    std::fs::write(
        compose_ws.path().join("compose.yaml"),
        "services:\n  web:\n    image: alpine\n",
    )
    .unwrap();
    let compose_root =
        crate::tools::workspace_root::WorkspaceRoot::fixed(compose_ws.path().to_path_buf());
    let compose_err = crate::tools::workspace_root::scope(compose_root, async {
        ComposeUp
            .execute_with_registry(
                serde_json::json!({"path": ".", "runtime": "docker"}),
                &failing_registry,
            )
            .await
    })
    .await
    .expect_err("compose_up must fail when resource registry persist fails");
    assert!(
        format!("{compose_err:#}").contains("Failed to persist compose_up resource entry"),
        "unexpected error: {compose_err:#}"
    );
    assert!(
        !stub.args_file.exists(),
        "docker compose up must not be spawned when resource registration fails"
    );
    assert!(failing_registry.unreleased().is_empty());
}

#[tokio::test]
#[cfg(unix)]
async fn container_run_removes_started_container_when_post_spawn_set_handle_fails() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    write_dead_container_stubs(dir.path(), &["podman", "podman-compose", "docker-compose"]);
    let reg_file = dir.path().join("resources.json");
    let calls_log = dir.path().join("docker_calls.log");
    let cid = "deadbeef01234567";

    // Stub `docker`: on `run`, writes cidfile AND replaces `resources.json` with a
    // directory so the post-spawn `registry.set_handle` persist fails; logs every
    // invocation so we can verify `docker rm -f deadbeef01234567` ran.
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nif [ \"$1\" = \"run\" ]; then\n  prev=\"\"\n  for a in \"$@\"; do\n    if [ \"$prev\" = \"--cidfile\" ]; then echo {cid} > \"$a\"; fi\n    prev=\"$a\"\n  done\n  rm -f '{}' && mkdir '{}'\n  echo {cid}\nfi\n",
        calls_log.display(),
        reg_file.display(),
        reg_file.display()
    );
    let stub = dir.path().join("docker");
    std::fs::write(&stub, script).unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old_path}", dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "docker");

    let registry = crate::resources::ResourceRegistry::at_path(&reg_file);
    let err = ContainerRun
        .execute_with_registry(
            serde_json::json!({"image": "alpine", "runtime": "docker"}),
            &registry,
        )
        .await
        .expect_err("post-spawn set_handle failure must return Err after removing container");

    let msg = format!("{err:#}");
    assert!(
        msg.contains("Failed to persist started container") && msg.contains(cid),
        "unexpected error: {msg}"
    );
    let calls = std::fs::read_to_string(&calls_log).unwrap();
    assert!(
        calls.lines().any(|line| line == format!("rm -f {cid}")),
        "expected `docker rm -f {cid}` cleanup invocation, got:\n{calls}"
    );
}

#[test]
fn compose_project_validation_rejects_privileged_host_ns_unsafe_mounts_devices_and_includes() {
    use crate::tools::container::validation::validate_compose_project;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join(".claude")).unwrap();
    std::fs::create_dir_all(ws.join("sub")).unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();

    // 1. Missing compose file fails closed.
    assert!(validate_compose_project(&ws, None, &ws).is_err());

    let cases = [
        ("invalid yaml", "services: [\n"),
        (
            "privileged true",
            "services:\n  app:\n    image: alpine\n    privileged: true\n",
        ),
        (
            "network_mode host",
            "services:\n  app:\n    image: alpine\n    network_mode: host\n",
        ),
        (
            "pid host",
            "services:\n  app:\n    image: alpine\n    pid: host\n",
        ),
        (
            "ipc host",
            "services:\n  app:\n    image: alpine\n    ipc: host\n",
        ),
        (
            "userns_mode host",
            "services:\n  app:\n    image: alpine\n    userns_mode: host\n",
        ),
        (
            "docker.sock short volume",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n",
        ),
        (
            "root long bind volume",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: /\n        target: /host\n",
        ),
        (
            "private .claude volume",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - ./.claude:/mnt\n",
        ),
        (
            "driver_opts.device /etc",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: /etc\nservices:\n  app:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "host device mapping",
            "services:\n  app:\n    image: alpine\n    devices:\n      - /dev/sda:/dev/sda\n",
        ),
        (
            "denied env_file .env",
            "services:\n  app:\n    image: alpine\n    env_file: .env\n",
        ),
        (
            "outside build context",
            "services:\n  app:\n    build:\n      context: ../outside\n",
        ),
        (
            "private discovery command",
            "services:\n  app:\n    image: alpine\n    command: [\"cat\", \"/work/.claude/secret.txt\"]\n",
        ),
    ];

    for (label, yaml) in cases {
        std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
        let err = validate_compose_project(&ws, None, &ws)
            .expect_err(&format!("{label} must be rejected"));
        assert!(!err.to_string().is_empty(), "{label}");
    }

    // Recursive `include` and `extends.file` inspection.
    std::fs::write(
        ws.join("sub/evil.yaml"),
        "services:\n  helper:\n    image: alpine\n    volumes:\n      - /var/run/docker.sock:/sock\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - ./sub/evil.yaml\nservices:\n  web:\n    image: alpine\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "unsafe include must fail closed"
    );

    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  web:\n    extends:\n      file: ./sub/evil.yaml\n      service: helper\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "unsafe extends.file must fail closed"
    );

    // Valid compose file with declared named volume + clean workspace bind mount succeeds.
    std::fs::write(
        ws.join("compose.yaml"),
        "volumes:\n  db_data: {}\nservices:\n  db:\n    image: postgres:16\n    volumes:\n      - db_data:/var/lib/postgresql/data\n      - ./data:/data:ro\n",
    )
    .unwrap();
    let ok = validate_compose_project(&ws, None, &ws).expect("clean compose file must pass");
    assert_eq!(ok.bind_mounts.len(), 1);
    assert_eq!(ok.bind_mounts[0].service, "db");
    assert_eq!(ok.bind_mounts[0].target, "/data");
}

#[tokio::test]
async fn container_tools_enforce_session_ownership_in_execute() {
    use crate::resources::{
        NewResource, ResourceHandle, ResourceKind, ResourceRegistry, SessionRecord,
    };

    let own_reg = ResourceRegistry::in_memory();
    let foreign_session = SessionRecord {
        id: "foreign-session-999".to_string(),
        pid: 999_999,
        start_time: None,
        started_at: chrono::Utc::now(),
    };
    let foreign_reg = ResourceRegistry::in_memory_as(foreign_session);

    // Register a container in `foreign_reg`, NOT in `own_reg`.
    foreign_reg
        .register(NewResource::new(
            ResourceKind::Container,
            ResourceHandle::Container {
                runtime: "docker".into(),
                id: "1122334455667788".into(),
                task_label: "t1".into(),
                run_label: None,
            },
            "alpine foreign-c",
        ))
        .unwrap();

    // Unregistered / foreign containers are refused BEFORE spawning any runtime.
    for cid in [
        "unregistered-c",
        "1122334455667788",
        "112233445566",
        "foreign-c",
    ] {
        assert!(ContainerExec
            .execute_with_registry(json!({"container": cid, "command": ["id"]}), &own_reg)
            .await
            .unwrap_err()
            .to_string()
            .contains("not registered by this session"));
        assert!(ContainerStop
            .execute_with_registry(json!({"container": cid}), &own_reg)
            .await
            .unwrap_err()
            .to_string()
            .contains("not registered by this session"));
        assert!(ContainerLogs
            .execute_with_registry(json!({"container": cid}), &own_reg)
            .await
            .unwrap_err()
            .to_string()
            .contains("not registered by this session"));
        assert!(ContainerRemove
            .execute_with_registry(json!({"container": cid}), &own_reg)
            .await
            .unwrap_err()
            .to_string()
            .contains("not registered by this session"));
    }

    // ComposeDown also refuses unregistered compose projects.
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_tmp.path().to_path_buf());
    let down_err = crate::tools::workspace_root::scope(ws_root, async {
        ComposeDown
            .execute_with_registry(json!({"path": "."}), &own_reg)
            .await
    })
    .await
    .expect_err("unregistered compose_down must be refused");
    assert!(down_err
        .to_string()
        .contains("not registered by this session"));
}

#[tokio::test]
#[cfg(unix)]
async fn container_build_stages_filtered_context_and_container_run_masks_private_dirs_and_blocks_private_argv(
) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let outside_tmp = tempfile::tempdir().unwrap();

    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM scratch\nCOPY src /src\n").unwrap();
    std::fs::write(ws.join(".env"), "SECRET=1\n").unwrap();
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(&app_data).unwrap();
    std::fs::write(app_data.join(".env"), "SUB_SECRET=1\n").unwrap();
    for priv_dir in [
        ".git",
        ".selfware",
        ".claude",
        ".codex",
        ".agents",
        ".qwen",
        ".superpowers",
    ] {
        std::fs::create_dir_all(ws.join(priv_dir)).unwrap();
        std::fs::write(ws.join(priv_dir).join("secret.txt"), "private\n").unwrap();
        std::fs::create_dir_all(app_data.join(priv_dir)).unwrap();
        std::fs::write(app_data.join(priv_dir).join("secret.txt"), "private\n").unwrap();
    }
    let ext_file = outside_tmp.path().join("ext.txt");
    std::fs::write(&ext_file, "hardlinked\n").unwrap();
    std::fs::hard_link(&ext_file, ws.join("hardlinked.txt")).unwrap();
    std::os::unix::fs::symlink(&ext_file, ws.join("symlinked.txt")).unwrap();

    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(ws_root.clone(), || {
        let (staged, _) = stage_filtered_build_context(".", None).unwrap();
        let sp = staged.path();
        assert!(sp.join("src/main.rs").is_file());
        assert!(sp.join("Dockerfile").is_file());
        assert!(!sp.join(".env").exists(), ".env must be omitted");
        assert!(
            !sp.join("hardlinked.txt").exists(),
            "nlink!=1 hardlink must be omitted"
        );
        assert!(
            !sp.join("symlinked.txt").exists(),
            "symlink must be omitted"
        );
        for priv_dir in [
            ".git",
            ".selfware",
            ".claude",
            ".codex",
            ".agents",
            ".qwen",
            ".superpowers",
        ] {
            assert!(
                !sp.join(priv_dir).exists(),
                "{priv_dir} must be omitted from staged build context"
            );
        }
    });

    // ContainerRun and ContainerExec reject private discovery argv (including python -c payloads).
    for bad_cmd in [
        vec!["cat", "/work/.claude/secret.txt"],
        vec!["python3", ".codex/script.py"],
        vec!["tar", "-cf", "-", "./.superpowers"],
    ] {
        let run_err = crate::tools::workspace_root::scope(ws_root.clone(), async {
            ContainerRun
                .execute(json!({
                    "image": "alpine",
                    "volumes": ["./app_data:/work"],
                    "command": bad_cmd
                }))
                .await
        })
        .await
        .expect_err("private discovery argv in container_run must be refused");
        assert!(
            run_err.to_string().contains("private discovery"),
            "{run_err}"
        );

        let exec_err = ContainerExec
            .execute(json!({
                "container": "any",
                "command": bad_cmd
            }))
            .await
            .expect_err("private discovery argv in container_exec must be refused");
        assert!(
            exec_err.to_string().contains("private discovery"),
            "{exec_err}"
        );
    }

    // ContainerRun rejects mounting the workspace root itself (`.`, `./`, or explicit root path),
    // while allowing strict workspace subpaths and masking all private discovery children inside them.
    let stub = stub_docker(Some("feedbeef12345678"));
    let reg = crate::resources::ResourceRegistry::in_memory();
    for root_vol in [
        ".:/work".to_string(),
        "./:/work".to_string(),
        format!("{}:/work", ws.display()),
    ] {
        let root_err = crate::tools::workspace_root::scope(ws_root.clone(), async {
            ContainerRun
                .execute_with_registry(
                    json!({
                        "image": "alpine",
                        "runtime": "docker",
                        "volumes": [root_vol]
                    }),
                    &reg,
                )
                .await
        })
        .await
        .expect_err("workspace-root volume bind in container_run must be refused");
        assert!(
            root_err.to_string().contains("Invalid volume spec"),
            "{root_err}"
        );
    }

    let out = crate::tools::workspace_root::scope(ws_root, async {
        ContainerRun
            .execute_with_registry(
                json!({
                    "image": "alpine",
                    "runtime": "docker",
                    "volumes": ["./app_data:/work"]
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("clean container_run with workspace subpath mount must succeed");
    assert_eq!(out["success"], true);
    let argv = std::fs::read_to_string(&stub.args_file).unwrap();
    for priv_dir in [
        ".git",
        ".selfware",
        ".claude",
        ".codex",
        ".agents",
        ".qwen",
        ".superpowers",
        ".env",
    ] {
        assert!(
            argv.contains(&format!(":/work/{priv_dir}:ro")),
            "expected read-only mask mount for {priv_dir} in docker argv:\n{argv}"
        );
    }
}

#[tokio::test]
#[cfg(unix)]
async fn compose_up_masks_top_level_driver_opts_device_and_stages_filtered_build_contexts() {
    use crate::tools::container::validation::validate_compose_project;
    use std::os::unix::fs::PermissionsExt;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let outside_tmp = tempfile::tempdir().unwrap();

    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir_all(ws.join("docker")).unwrap();
    std::fs::write(
        ws.join("docker/Dockerfile.app"),
        "FROM scratch\nCOPY . /app\n",
    )
    .unwrap();
    std::fs::write(ws.join(".env"), "DB_SECRET=top-secret\n").unwrap();
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(&app_data).unwrap();
    std::fs::write(app_data.join(".env"), "SUB_DB_SECRET=top-secret\n").unwrap();
    for priv_dir in [".git", ".selfware", ".claude", ".ssh"] {
        std::fs::create_dir_all(ws.join(priv_dir)).unwrap();
        std::fs::write(ws.join(priv_dir).join("secret.txt"), "do-not-expose\n").unwrap();
        std::fs::create_dir_all(app_data.join(priv_dir)).unwrap();
        std::fs::write(
            app_data.join(priv_dir).join("secret.txt"),
            "do-not-expose\n",
        )
        .unwrap();
    }
    let ext_file = outside_tmp.path().join("outside.txt");
    std::fs::write(&ext_file, "outside-hardlink\n").unwrap();
    std::fs::hard_link(&ext_file, ws.join("hardlinked.txt")).unwrap();
    std::os::unix::fs::symlink(&ext_file, ws.join("symlinked.txt")).unwrap();

    // 1. Top-level volume `o: bind` without `device`, `device: .` / `./` (workspace root),
    //    service bind `.:/work`, or `device` pointing at `.claude` / `.env`, must fail closed.
    for (label, bad_yaml) in [
        (
            "o: bind without device",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\nservices:\n  web:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "driver_opts.device workspace root .",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: .\nservices:\n  web:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "driver_opts.device workspace root ./",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: ./\nservices:\n  web:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "service short-syntax bind workspace root .",
            "services:\n  web:\n    image: alpine\n    volumes:\n      - .:/mnt\n",
        ),
        (
            "service long-syntax bind workspace root .",
            "services:\n  web:\n    image: alpine\n    volumes:\n      - type: bind\n        source: .\n        target: /mnt\n",
        ),
        (
            "driver_opts.device .claude",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: ./.claude\nservices:\n  web:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "driver_opts.device .env",
            "volumes:\n  sneaky:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: ./.env\nservices:\n  web:\n    image: alpine\n    volumes:\n      - sneaky:/mnt\n",
        ),
        (
            "top-level secret .env",
            "secrets:\n  db_pw:\n    file: ./.env\nservices:\n  web:\n    image: alpine\n",
        ),
    ] {
        std::fs::write(ws.join("compose.yaml"), bad_yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "{label} must be rejected by validate_compose_project"
        );
    }

    // 2. Top-level named volume with `driver_opts.device: ./app_data` + service `build: .` and explicit dockerfile:
    //    - `validate_compose_project` records `bind_mounts` for BOTH short-syntax (`proj_bind:/work`)
    //      and long-syntax (`type: volume, source: proj_bind, target: /longwork`), AND records `builds`.
    //    - `ComposeUp` rewrites `build.context` in the override `-f` YAML to a staged filtered temp
    //      directory (never the raw project dir) and masks `.git`, `.claude`, `.selfware`, `.ssh`, `.env`.
    let compose_yaml = "\
volumes:
  proj_bind:
    driver: local
    driver_opts:
      type: none
      o: bind
      device: ./app_data
services:
  web:
    build: .
    volumes:
      - proj_bind:/work
  worker:
    build:
      context: .
      dockerfile: docker/Dockerfile.app
    volumes:
      - type: volume
        source: proj_bind
        target: /longwork
";
    std::fs::write(ws.join("compose.yaml"), compose_yaml).unwrap();

    let validated = validate_compose_project(&ws, None, &ws)
        .expect("workspace driver_opts.device + build compose should validate for masking/staging");
    assert_eq!(
        validated.bind_mounts.len(),
        2,
        "{:?}",
        validated.bind_mounts
    );
    assert_eq!(validated.builds.len(), 2, "{:?}", validated.builds);

    let stub_dir = tempfile::tempdir().unwrap();
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    write_dead_container_stubs(
        stub_dir.path(),
        &["podman", "podman-compose", "docker-compose"],
    );
    let args_log = stub_dir.path().join("args.txt");
    let override_copy = stub_dir.path().join("override_captured.yaml");
    // Stub docker captures argv and copies the last `-f <file>` override YAML while it exists,
    // and inspects the staged build context referenced inside it before temp guards drop.
    let ctx_listing = stub_dir.path().join("staged_ctx_files.txt");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'Docker version 27.0.0'; exit 0; fi\n\
         printf '%s\\n' \"$@\" > '{}'\n\
         last_f=\"\"\n\
         prev=\"\"\n\
         for a in \"$@\"; do\n\
           if [ \"$prev\" = \"-f\" ]; then last_f=\"$a\"; fi\n\
           prev=\"$a\"\n\
         done\n\
         if [ -n \"$last_f\" ] && [ -f \"$last_f\" ]; then\n\
           cp \"$last_f\" '{}'\n\
           ctx_dir=$(awk '/context:/ {{print $2; exit}}' \"$last_f\")\n\
           if [ -n \"$ctx_dir\" ] && [ -d \"$ctx_dir\" ]; then\n\
             (cd \"$ctx_dir\" && find . -maxdepth 3 | sort) > '{}'\n\
           fi\n\
         fi\n\
         exit 0\n",
        args_log.display(),
        override_copy.display(),
        ctx_listing.display(),
    );
    let docker_bin = stub_dir.path().join("docker");
    std::fs::write(&docker_bin, script).unwrap();
    std::fs::set_permissions(&docker_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old_path}", stub_dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "docker");

    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    let out = crate::tools::workspace_root::scope(ws_root, async {
        ComposeUp
            .execute_with_registry(
                json!({
                    "path": ".",
                    "runtime": "docker",
                    "build": true
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("compose_up with staged build context and masked top-level bind device must succeed");
    assert_eq!(out["success"], true);

    let captured_yaml = std::fs::read_to_string(&override_copy)
        .expect("override YAML must be passed to docker compose via -f");
    let parsed_override: serde_yaml::Value = serde_yaml::from_str(&captured_yaml).unwrap();

    // Verify both services had read-only masks emitted for their top-level driver_opts.device volume!
    for (svc, target_prefix) in [("web", "/work"), ("worker", "/longwork")] {
        let vols = parsed_override["services"][svc]["volumes"]
            .as_sequence()
            .expect("service volumes override sequence");
        let vol_strs: Vec<&str> = vols.iter().filter_map(|v| v.as_str()).collect();
        for priv_item in [".git", ".selfware", ".claude", ".ssh", ".env"] {
            let expected_suffix = format!(":{target_prefix}/{priv_item}:ro");
            assert!(
                vol_strs.iter().any(|s| s.ends_with(&expected_suffix)),
                "service '{svc}' missing mask '{expected_suffix}' in override:\n{captured_yaml}"
            );
        }
    }

    // Verify both services had `build.context` rewritten away from the raw workspace/project dir,
    // that private/denied/hardlinked/symlinked files were omitted during `compose up`,
    // and that the staged temp dirs were cleaned up once `compose_up` completed.
    for svc in ["web", "worker"] {
        let staged_ctx_str = parsed_override["services"][svc]["build"]["context"]
            .as_str()
            .expect("staged build.context string");
        let staged_path = std::path::Path::new(staged_ctx_str);
        assert_ne!(
            staged_path, ws,
            "service '{svc}' build.context must not be raw workspace dir"
        );
        assert!(
            !staged_path.starts_with(&ws),
            "service '{svc}' staged context must live outside raw project dir: {staged_ctx_str}"
        );
        assert!(
            !staged_path.exists(),
            "staged build context '{staged_ctx_str}' must be cleaned up after compose_up"
        );
    }
    assert_eq!(
        parsed_override["services"]["worker"]["build"]["dockerfile"].as_str(),
        Some(".selfware_staged.Dockerfile"),
        "explicit dockerfile must be staged inside the filtered context:\n{captured_yaml}"
    );

    let staged_files = std::fs::read_to_string(&ctx_listing).unwrap();
    assert!(
        staged_files.contains("./src/main.rs"),
        "expected allowed source file in staged context:\n{staged_files}"
    );
    for forbidden in [
        ".git",
        ".selfware",
        ".claude",
        ".ssh",
        ".env",
        "hardlinked.txt",
        "symlinked.txt",
    ] {
        assert!(
            !staged_files.contains(forbidden),
            "forbidden entry '{forbidden}' leaked into staged compose build context:\n{staged_files}"
        );
    }
}

#[tokio::test]
#[cfg(unix)]
async fn compose_cross_file_named_volume_devices_and_extends_propagate_masks_and_staged_builds() {
    use crate::tools::container::validation::validate_compose_project;
    use std::os::unix::fs::PermissionsExt;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM scratch\nCOPY src /src\n").unwrap();
    std::fs::create_dir_all(ws.join("sub")).unwrap();
    std::fs::write(ws.join(".env"), "DB_SECRET=top-secret\n").unwrap();
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(&app_data).unwrap();
    std::fs::write(app_data.join(".env"), "SUB_DB_SECRET=top-secret\n").unwrap();
    for priv_dir in [".git", ".selfware", ".claude", ".ssh"] {
        std::fs::create_dir_all(ws.join(priv_dir)).unwrap();
        std::fs::write(ws.join(priv_dir).join("secret.txt"), "do-not-expose\n").unwrap();
        std::fs::create_dir_all(app_data.join(priv_dir)).unwrap();
        std::fs::write(
            app_data.join(priv_dir).join("secret.txt"),
            "do-not-expose\n",
        )
        .unwrap();
    }

    // 1. Undeclared short-syntax and long-syntax named volumes must fail closed
    //    instead of falling through to `resolve_compose_host_str("undeclared_vol", ...)`.
    for bad_yaml in [
        "services:\n  web:\n    image: alpine\n    volumes:\n      - undeclared_vol:/work\n",
        "services:\n  web:\n    image: alpine\n    volumes:\n      - type: volume\n        source: undeclared_vol\n        target: /work\n",
    ] {
        std::fs::write(ws.join("docker-compose.yml"), bad_yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "undeclared named volume must fail closed:\n{bad_yaml}"
        );
    }

    // 2. `extends` cycles (self, same-file, cross-file) and missing targets must fail closed.
    std::fs::write(
        ws.join("sub/cycle.yml"),
        "services:\n  remote:\n    extends:\n      file: ../docker-compose.yml\n      service: app\n",
    )
    .unwrap();
    for bad_extends in [
        "services:\n  app:\n    extends: app\n",
        "services:\n  a:\n    extends: b\n  b:\n    extends: a\n",
        "services:\n  app:\n    extends: nonexistent_base\n",
        "services:\n  app:\n    extends:\n      file: ./sub/cycle.yml\n      service: remote\n",
    ] {
        std::fs::write(ws.join("docker-compose.yml"), bad_extends).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "invalid/cyclic extends must fail closed:\n{bad_extends}"
        );
    }

    // 2b. Relative `..:/leafwork` from `sub/templates.yml` (resolving to workspace root)
    //     must be rejected while `build: ..` remains staged.
    std::fs::write(
        ws.join("sub/root_escape_template.yml"),
        "services:\n  tmpl_root:\n    image: alpine\n    volumes:\n      - ..:/leafwork\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("docker-compose.yml"),
        "services:\n  app:\n    extends:\n      file: ./sub/root_escape_template.yml\n      service: tmpl_root\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "`..:/leafwork` resolving to workspace root must be rejected"
    );

    // 3. Cross-file named volume `driver_opts.device: ./app_data` declared in `docker-compose.override.yml`
    //    + multi-hop `extends` (both same-file `extends: base` / `extends: { service: ... }` and
    //    cross-file `extends: { file: ./sub/templates.yml, service: tmpl_mid }`):
    //    - `docker-compose.yml` mounts `wsbind` BEFORE `docker-compose.override.yml` declares it.
    //    - `sub/templates.yml` (`depth > 0`) defines `tmpl_leaf` (`build: ..`, `volumes: ["../app_data:/leafwork", "wsbind:/leafnamed"]`)
    //      and `tmpl_mid` (`extends: tmpl_leaf`), neither of which is a top-level service in root `docker-compose.yml`.
    std::fs::write(
        ws.join("sub/templates.yml"),
        "\
services:
  tmpl_leaf:
    build: ..
    volumes:
      - ../app_data:/leafwork
      - wsbind:/leafnamed
  tmpl_mid:
    extends:
      service: tmpl_leaf
",
    )
    .unwrap();

    std::fs::write(
        ws.join("docker-compose.yml"),
        "\
services:
  local_base:
    build: .
    volumes:
      - wsbind:/shortnamed
  local_app:
    extends: local_base
    volumes:
      - type: volume
        source: wsbind
        target: /longnamed
  ext_app:
    extends:
      file: ./sub/templates.yml
      service: tmpl_mid
",
    )
    .unwrap();

    std::fs::write(
        ws.join("docker-compose.override.yml"),
        "\
volumes:
  wsbind:
    driver: local
    driver_opts:
      type: none
      o: bind
      device: ./app_data
",
    )
    .unwrap();

    let validated = validate_compose_project(&ws, None, &ws)
        .expect("cross-file named volume + multi-hop extends project must validate");

    // Only the 3 root services exist in `root_services`, `builds`, and `bind_mounts`;
    // `tmpl_leaf` and `tmpl_mid` from `sub/templates.yml` must NOT appear as top-level overrides.
    let expected_roots: std::collections::BTreeSet<String> = ["ext_app", "local_app", "local_base"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(validated.root_services, expected_roots);
    assert!(
        validated
            .builds
            .iter()
            .all(|b| expected_roots.contains(&b.service)),
        "spurious non-root build entries emitted: {:?}",
        validated.builds
    );
    assert_eq!(validated.builds.len(), 3, "{:?}", validated.builds);
    assert!(
        validated
            .bind_mounts
            .iter()
            .all(|m| expected_roots.contains(&m.service)),
        "spurious non-root bind_mount entries emitted: {:?}",
        validated.bind_mounts
    );

    let stub_dir = tempfile::tempdir().unwrap();
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    write_dead_container_stubs(
        stub_dir.path(),
        &["podman", "podman-compose", "docker-compose"],
    );
    let override_copy = stub_dir.path().join("override_captured.yaml");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'Docker version 27.0.0'; exit 0; fi\n\
         last_f=\"\"\n\
         prev=\"\"\n\
         for a in \"$@\"; do\n\
           if [ \"$prev\" = \"-f\" ]; then last_f=\"$a\"; fi\n\
           prev=\"$a\"\n\
         done\n\
         if [ -n \"$last_f\" ] && [ -f \"$last_f\" ]; then cp \"$last_f\" '{}'; fi\n\
         exit 0\n",
        override_copy.display(),
    );
    let docker_bin = stub_dir.path().join("docker");
    std::fs::write(&docker_bin, script).unwrap();
    std::fs::set_permissions(&docker_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old_path}", stub_dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "docker");

    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    let out = crate::tools::workspace_root::scope(ws_root, async {
        ComposeUp
            .execute_with_registry(
                json!({
                    "path": ".",
                    "runtime": "docker",
                    "build": true
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("compose_up must succeed with cross-file named volumes and extends");
    assert_eq!(out["success"], true);

    let captured_yaml = std::fs::read_to_string(&override_copy).unwrap();
    let parsed_override: serde_yaml::Value = serde_yaml::from_str(&captured_yaml).unwrap();
    let override_svcs = parsed_override["services"]
        .as_mapping()
        .expect("override services mapping");

    // Spurious template service names must NOT be emitted in `compose.mask.override.yaml`.
    assert!(
        !override_svcs.contains_key(serde_yaml::Value::String("tmpl_leaf".into()))
            && !override_svcs.contains_key(serde_yaml::Value::String("tmpl_mid".into())),
        "template services leaked into top-level override:\n{captured_yaml}"
    );

    // Every extending root service must have its inherited build staged and inherited mounts masked!
    for (svc, targets) in [
        ("local_base", vec!["/shortnamed"]),
        ("local_app", vec!["/shortnamed", "/longnamed"]),
        ("ext_app", vec!["/leafwork", "/leafnamed"]),
    ] {
        let staged_ctx = parsed_override["services"][svc]["build"]["context"]
            .as_str()
            .unwrap_or_else(|| panic!("missing staged build.context on '{svc}':\n{captured_yaml}"));
        assert_ne!(std::path::Path::new(staged_ctx), ws);
        let vols: Vec<&str> = parsed_override["services"][svc]["volumes"]
            .as_sequence()
            .unwrap_or_else(|| panic!("missing mask volumes on '{svc}':\n{captured_yaml}"))
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        for target_prefix in targets {
            for priv_item in [".git", ".selfware", ".claude", ".ssh", ".env"] {
                let expected_suffix = format!(":{target_prefix}/{priv_item}:ro");
                assert!(
                    vols.iter().any(|s| s.ends_with(&expected_suffix)),
                    "service '{svc}' missing mask '{expected_suffix}':\n{captured_yaml}"
                );
            }
        }
    }
}

#[test]
fn validate_volume_spec_rejects_workspace_root_spellings_and_allows_subpaths() {
    use crate::tools::container::validation::validate_volume_spec_in_workspace;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&ws, ws.join("root_alias")).unwrap();

    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(ws_root, || {
        for blocked in [
            ".:/work".to_string(),
            "./:/work".to_string(),
            "./.:/work".to_string(),
            format!("{}:/work", ws.display()),
            format!("{}/:/work:ro", ws.display()),
        ] {
            assert!(
                !crate::tools::container::validate_volume_spec(&blocked),
                "workspace-root mount `{blocked}` must be rejected"
            );
        }
        #[cfg(unix)]
        assert!(
            !crate::tools::container::validate_volume_spec("./root_alias:/work"),
            "symlink resolving to workspace root must be rejected"
        );

        assert!(crate::tools::container::validate_volume_spec("./src:/app"));
        assert!(crate::tools::container::validate_volume_spec(&format!(
            "{}/src:/app:ro",
            ws.display()
        )));
    });

    // Also verify user-home workspace roots (`/Users/<user>/<repo>` on macOS,
    // `/home/<user>/<repo>` on Linux — note macOS maps `/home` to `/System/Volumes/Data/home`
    // under `/System`, which `host_path_is_safe` rightly blocks) are rejected, while
    // strict subpaths (`.../src`) remain allowed.
    #[cfg(target_os = "macos")]
    let synthetic_workspaces: &[&str] = &["/Users/alice/repo"];
    #[cfg(not(target_os = "macos"))]
    let synthetic_workspaces: &[&str] = &["/Users/alice/repo", "/home/alice/repo"];
    for synthetic_ws in synthetic_workspaces {
        let syn_path = std::path::Path::new(synthetic_ws);
        assert!(!validate_volume_spec_in_workspace(
            &format!("{synthetic_ws}:/work"),
            syn_path
        ));
        assert!(!validate_volume_spec_in_workspace(".:/work", syn_path));
        assert!(!validate_volume_spec_in_workspace("./:/work", syn_path));
        assert!(validate_volume_spec_in_workspace(
            &format!("{synthetic_ws}/src:/work"),
            syn_path
        ));
    }
}

#[tokio::test]
#[cfg(unix)]
async fn mask_and_staged_build_walks_fail_closed_on_traversal_error() {
    use std::os::unix::fs::PermissionsExt;

    // Root bypasses mode 000 directory read checks on Unix.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    struct RestorePerms(std::path::PathBuf);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(app_data.join("aa_locked")).unwrap();
    std::fs::create_dir_all(app_data.join("zz_after/.claude")).unwrap();
    std::fs::write(app_data.join("zz_after/.claude/secret.txt"), "secret\n").unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM scratch\nCOPY . /app\n").unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  web:\n    image: alpine\n    volumes:\n      - ./app_data:/work\n",
    )
    .unwrap();

    let locked = app_data.join("aa_locked");
    let _restore = RestorePerms(locked.clone());
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    // 1. Direct mask walk fails closed instead of returning partial masks.
    assert!(
        crate::tools::container::validation::existing_private_discovery_subpaths(&app_data)
            .is_err(),
        "mask walk must fail closed on unreadable subdirectory"
    );

    // 2. Staged build-context walk fails closed instead of staging a partial context.
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(ws_root.clone(), || {
        assert!(
            stage_filtered_build_context(".", None).is_err(),
            "build-context walk must fail closed on unreadable subdirectory"
        );
    });

    // 3. ContainerRun, ComposeUp, and ContainerBuild all fail closed before spawning docker.
    let stub = stub_docker(Some("deadbeef12345678"));
    let reg = crate::resources::ResourceRegistry::in_memory();

    let run_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ContainerRun
            .execute_with_registry(
                json!({
                    "image": "alpine",
                    "runtime": "docker",
                    "volumes": ["./app_data:/work"]
                }),
                &reg,
            )
            .await
    })
    .await;
    assert!(
        run_res.is_err(),
        "container_run must fail closed when mask walk errors"
    );
    let logged_after_run = std::fs::read_to_string(&stub.args_file).unwrap_or_default();
    assert!(
        !logged_after_run.lines().any(|l| l == "run"),
        "docker run must not be spawned on failed mask walk: {logged_after_run}"
    );

    let compose_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ComposeUp
            .execute_with_registry(
                json!({
                    "path": ".",
                    "runtime": "docker"
                }),
                &reg,
            )
            .await
    })
    .await;
    assert!(
        compose_res.is_err(),
        "compose_up must fail closed when mask walk errors"
    );
    let logged_after_compose = std::fs::read_to_string(&stub.args_file).unwrap_or_default();
    assert!(
        !logged_after_compose
            .lines()
            .any(|l| l == "compose" || l == "up"),
        "docker compose must not be spawned on failed mask walk: {logged_after_compose}"
    );

    let build_res = crate::tools::workspace_root::scope(ws_root, async {
        ContainerBuild
            .execute(json!({
                "tag": "test:partial",
                "path": ".",
                "runtime": "docker"
            }))
            .await
    })
    .await;
    assert!(
        build_res.is_err(),
        "container_build must fail closed when staged-context walk errors"
    );
    let logged_after_build = std::fs::read_to_string(&stub.args_file).unwrap_or_default();
    assert!(
        !logged_after_build.lines().any(|l| l == "build"),
        "docker build must not be spawned on failed staged-context walk: {logged_after_build}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn staged_build_context_fails_closed_on_unreadable_regular_file_while_omitting_policy_exclusions(
) {
    use std::os::unix::fs::PermissionsExt;

    // Root bypasses mode 000 file read checks on Unix.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    struct RestoreFilePerms(std::path::PathBuf);
    impl Drop for RestoreFilePerms {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o644));
        }
    }

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let outside_tmp = tempfile::tempdir().unwrap();

    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
    let unreadable = ws.join("src/locked.rs");
    std::fs::write(&unreadable, "pub fn locked() {}\n").unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM scratch\nCOPY src /src\n").unwrap();

    // Policy-excluded entries that must continue to be omitted cleanly:
    std::fs::write(ws.join(".env"), "SECRET=1\n").unwrap();
    std::fs::create_dir_all(ws.join(".claude")).unwrap();
    std::fs::write(ws.join(".claude/secret.txt"), "private\n").unwrap();
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    std::fs::write(ws.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let ext_file = outside_tmp.path().join("ext.txt");
    std::fs::write(&ext_file, "hardlinked\n").unwrap();
    std::fs::hard_link(&ext_file, ws.join("hardlinked.txt")).unwrap();
    std::os::unix::fs::symlink(&ext_file, ws.join("symlinked.txt")).unwrap();

    let _restore = RestoreFilePerms(unreadable.clone());
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();

    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());

    // 1. Direct `stage_filtered_build_context_paths` fails closed naming the relative path.
    crate::tools::workspace_root::sync_scope(ws_root.clone(), || {
        let Err(stage_err) = stage_filtered_build_context_paths(&ws, None) else {
            panic!("unreadable regular single-link source file must fail build-context staging");
        };
        let msg = format!("{stage_err:#}");
        assert!(
            msg.contains("src/locked.rs"),
            "expected relative path 'src/locked.rs' in error, got: {msg}"
        );
    });

    // 2. `ContainerBuild` fails closed before spawning `docker build`.
    let stub = stub_docker(Some("deadbeef87654321"));
    let Err(build_err) = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ContainerBuild
            .execute(json!({
                "tag": "test:unreadable-src",
                "path": ".",
                "runtime": "docker"
            }))
            .await
    })
    .await
    else {
        panic!("ContainerBuild must return Err on unreadable regular single-link source file");
    };
    let build_msg = format!("{build_err:#}");
    assert!(
        build_msg.contains("src/locked.rs"),
        "expected 'src/locked.rs' in ContainerBuild error, got: {build_msg}"
    );
    let logged = std::fs::read_to_string(&stub.args_file).unwrap_or_default();
    assert!(
        !logged.lines().any(|l| l == "build"),
        "docker build must not spawn when staging fails on unreadable source file: {logged}"
    );

    // 3. Once readable again, staging succeeds while `.env`, private dirs, symlinks, and hardlinks stay omitted.
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o644)).unwrap();
    crate::tools::workspace_root::sync_scope(ws_root, || {
        let (staged, _) = stage_filtered_build_context_paths(&ws, None)
            .expect("readable workspace with policy-excluded entries must stage cleanly");
        let sp = staged.path();
        assert!(sp.join("src/main.rs").is_file());
        assert!(sp.join("src/locked.rs").is_file());
        assert!(sp.join("Dockerfile").is_file());
        assert!(!sp.join(".env").exists(), ".env must be omitted");
        assert!(!sp.join(".claude").exists(), ".claude must be omitted");
        assert!(!sp.join(".git").exists(), ".git must be omitted");
        assert!(
            !sp.join("hardlinked.txt").exists(),
            "hardlink must be omitted"
        );
        assert!(
            !sp.join("symlinked.txt").exists(),
            "symlink must be omitted"
        );
    });
}

#[tokio::test]
#[cfg(unix)]
async fn container_build_fails_closed_when_intermediate_directory_swaps_to_outside_tree() {
    struct ClearHookOnDrop;
    impl Drop for ClearHookOnDrop {
        fn drop(&mut self) {
            super::clear_before_build_context_file_open_hook();
        }
    }

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let outside_tmp = tempfile::tempdir().unwrap();
    let outside = outside_tmp.path().canonicalize().unwrap();

    std::fs::create_dir_all(ws.join("sub")).unwrap();
    std::fs::write(ws.join("sub/app.txt"), "inside\n").unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM scratch\nCOPY sub /sub\n").unwrap();
    // Single-link non-private file outside the workspace.
    std::fs::write(outside.join("app.txt"), "OUTSIDE_SECRET\n").unwrap();

    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());

    // 1. Direct staging fails closed when `ws/sub` is swapped for a symlink to
    //    `outside` right after path validation and before descriptor open.
    {
        let _guard = ClearHookOnDrop;
        let ws_for_hook = ws.clone();
        let outside_for_hook = outside.clone();
        super::set_before_build_context_file_open_hook(Box::new(move |rel| {
            if rel == std::path::Path::new("sub/app.txt") {
                std::fs::rename(ws_for_hook.join("sub"), ws_for_hook.join("sub_orig")).unwrap();
                std::os::unix::fs::symlink(&outside_for_hook, ws_for_hook.join("sub")).unwrap();
            }
        }));
        crate::tools::workspace_root::sync_scope(ws_root.clone(), || {
            let err = stage_filtered_build_context(".", None)
                .expect_err("swapped intermediate directory escaping workspace must fail closed");
            let msg = format!("{err:#}");
            assert!(
                msg.contains("sub/app.txt"),
                "expected relative entry name in error, got: {msg}"
            );
            assert!(
                !msg.contains("OUTSIDE_SECRET"),
                "error must not leak outside file contents: {msg}"
            );
        });
    }

    // Restore `ws/sub` and verify `ContainerBuild::execute` also fails closed
    // (never spawning `docker build` and never reporting `"success": true`).
    std::fs::remove_file(ws.join("sub")).unwrap();
    std::fs::rename(ws.join("sub_orig"), ws.join("sub")).unwrap();

    let stub = stub_docker(Some("abcdef0123456789"));
    {
        let _guard = ClearHookOnDrop;
        let ws_for_hook = ws.clone();
        let outside_for_hook = outside.clone();
        super::set_before_build_context_file_open_hook(Box::new(move |rel| {
            if rel == std::path::Path::new("sub/app.txt") {
                std::fs::rename(ws_for_hook.join("sub"), ws_for_hook.join("sub_orig")).unwrap();
                std::os::unix::fs::symlink(&outside_for_hook, ws_for_hook.join("sub")).unwrap();
            }
        }));
        let build_err = crate::tools::workspace_root::scope(ws_root, async {
            ContainerBuild
                .execute(json!({
                    "tag": "test:swapped-sub",
                    "path": ".",
                    "runtime": "docker"
                }))
                .await
        })
        .await
        .expect_err("ContainerBuild must fail closed on swapped intermediate directory");
        let build_msg = format!("{build_err:#}");
        assert!(
            build_msg.contains("sub/app.txt"),
            "expected 'sub/app.txt' in ContainerBuild error, got: {build_msg}"
        );
    }
    let logged = std::fs::read_to_string(&stub.args_file).unwrap_or_default();
    assert!(
        !logged.lines().any(|l| l == "build"),
        "docker build must not spawn when intermediate directory escapes workspace: {logged}"
    );
}

#[test]
fn security_flags_for_runtime_omits_memory_swap_when_unsupported() {
    let args = json!({"memory": "2g"});
    // Original Lean-verified `security_flags()` must stay unchanged (12 flags).
    assert_eq!(security_flags(&args).unwrap().len(), 12);

    let no_swap = super::super::runtime::RuntimeCapabilities {
        rootless: true,
        memory_swap: false,
    };
    let filtered = security_flags_for_runtime(&args, no_swap).unwrap();
    assert!(filtered.windows(2).any(|w| w == ["--memory", "2g"]));
    assert!(!filtered.iter().any(|f| f == "--memory-swap"));
    assert_eq!(filtered.len(), 10);
}

#[tokio::test]
#[cfg(unix)]
async fn container_run_and_compose_up_support_podman_rootless_selinux_and_compose_fallback() {
    use std::os::unix::fs::PermissionsExt;

    let stub_dir = tempfile::tempdir().unwrap();
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    write_dead_container_stubs(stub_dir.path(), &["docker-compose"]);
    let run_args_file = stub_dir.path().join("podman_run_args.txt");
    let compose_args_file = stub_dir.path().join("podman_compose_args.txt");

    // Dead docker stub (info fails) + live rootless podman stub (no swap)
    let docker_stub = stub_dir.path().join("docker");
    std::fs::write(
        &docker_stub,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'Docker version 29.0'; exit 0; fi\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&docker_stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let podman_stub = stub_dir.path().join("podman");
    let podman_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"info\" ] && [ \"$2\" = \"--format\" ]; then\n\
           echo '{{\"host\":{{\"security\":{{\"rootless\":true}},\"swapTotal\":0}}}}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"info\" ]; then exit 0; fi\n\
         if [ \"$1\" = \"compose\" ] && [ \"$2\" = \"version\" ]; then exit 1; fi\n\
         if [ \"$1\" = \"run\" ]; then\n\
           printf '%s\\n' \"$@\" > '{}'\n\
           prev=\"\"\n\
           for a in \"$@\"; do\n\
             if [ \"$prev\" = \"--cidfile\" ]; then echo podcid1234567890ab > \"$a\"; fi\n\
             prev=\"$a\"\n\
           done\n\
           echo podcid1234567890ab\n\
           exit 0\n\
         fi\n\
         exit 0\n",
        run_args_file.display()
    );
    std::fs::write(&podman_stub, podman_script).unwrap();
    std::fs::set_permissions(&podman_stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let podman_compose_stub = stub_dir.path().join("podman-compose");
    let pc_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'podman-compose 1.0.6'; exit 0; fi\n\
         printf '%s\\n' \"$@\" > '{}'\n\
         exit 0\n",
        compose_args_file.display()
    );
    std::fs::write(&podman_compose_stub, pc_script).unwrap();
    std::fs::set_permissions(&podman_compose_stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let old_path = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old_path}", stub_dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "auto");

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("app_data/.git")).unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  web:\n    image: alpine\n",
    )
    .unwrap();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws);
    let reg = crate::resources::ResourceRegistry::in_memory();

    let run_out = crate::tools::workspace_root::scope(
        ws_root.clone(),
        super::super::runtime::TEST_SELINUX_ENFORCING_OVERRIDE.scope(true, async {
            ContainerRun
                .execute_with_registry(
                    json!({
                        "image": "alpine",
                        "volumes": ["./app_data:/work"]
                    }),
                    &reg,
                )
                .await
        }),
    )
    .await
    .expect("Podman auto-fallback container_run must succeed");
    assert_eq!(run_out["runtime"], "Podman");
    let run_args = std::fs::read_to_string(&run_args_file).unwrap();
    assert!(
        !run_args.lines().any(|l| l == "--memory-swap"),
        "{run_args}"
    );
    assert!(
        run_args.lines().any(|l| l == "--userns=keep-id"),
        "{run_args}"
    );
    assert!(run_args.contains("./app_data:/work:Z"), "{run_args}");
    assert!(run_args.contains(":/work/.git:ro,z"), "{run_args}");

    let compose_out = crate::tools::workspace_root::scope(ws_root, async {
        ComposeUp
            .execute_with_registry(json!({"path": "."}), &reg)
            .await
    })
    .await
    .expect("Podman fallback compose_up via podman-compose must succeed");
    assert_eq!(compose_out["runtime"], "Podman");
    let compose_args = std::fs::read_to_string(&compose_args_file).unwrap();
    assert!(compose_args.lines().any(|l| l == "up"), "{compose_args}");
}

#[tokio::test]
#[cfg(unix)]
async fn bind_mount_masks_hardlinked_files_and_refuses_hardlinked_single_file_mounts() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let secret = ws.join(".env");
    std::fs::write(&secret, "API_KEY=super-secret\n").unwrap();

    // 1. Directory bind mount containing a hardlinked benign filename (`innocent.txt`).
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(&app_data).unwrap();
    let hardlinked_benign = app_data.join("innocent.txt");
    std::fs::hard_link(&secret, &hardlinked_benign).unwrap();
    std::fs::write(app_data.join("normal.txt"), "safe").unwrap();

    // 2. Single-file bind mount (`single_hardlink.txt` with nlink == 2 vs `single_ok.txt` with nlink == 1).
    let single_hardlink = ws.join("single_hardlink.txt");
    std::fs::hard_link(&secret, &single_hardlink).unwrap();
    let single_ok = ws.join("single_ok.txt");
    std::fs::write(&single_ok, "hello").unwrap();

    // Direct validation checks
    let subpaths =
        crate::tools::container::validation::existing_private_discovery_subpaths(&app_data)
            .expect("directory with hardlink masks hardlinked file");
    assert!(
        subpaths.contains(&("innocent.txt".to_string(), false)),
        "expected hardlinked innocent.txt to be masked: {subpaths:?}"
    );
    assert!(
        !subpaths.iter().any(|(p, _)| p == "normal.txt"),
        "single-link normal.txt must not be masked: {subpaths:?}"
    );

    assert!(
        crate::tools::container::validation::existing_private_discovery_subpaths(&single_ok)
            .expect("single-link regular file is allowed")
            .is_empty()
    );
    let single_err =
        crate::tools::container::validation::existing_private_discovery_subpaths(&single_hardlink)
            .expect_err("hardlinked single-file bind mount must fail closed");
    assert!(
        single_err.to_string().contains("hardlink count"),
        "unexpected error: {single_err}"
    );

    // ContainerRun: masks `innocent.txt` inside `./app_data:/work` and refuses `./single_hardlink.txt:/cfg:ro`.
    let stub = stub_docker(Some("deadbeef12345678"));
    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());

    let run_ok = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ContainerRun
            .execute_with_registry(
                json!({
                    "image": "alpine",
                    "runtime": "docker",
                    "volumes": ["./app_data:/work"]
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("directory bind mount with masked hardlink must succeed");
    assert_eq!(run_ok["success"], true);
    let run_args = std::fs::read_to_string(&stub.args_file).unwrap();
    assert!(
        run_args.contains(":/work/innocent.txt:ro"),
        "ContainerRun must mask hardlinked innocent.txt: {run_args}"
    );

    let run_err = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ContainerRun
            .execute_with_registry(
                json!({
                    "image": "alpine",
                    "runtime": "docker",
                    "volumes": ["./single_hardlink.txt:/cfg:ro"]
                }),
                &reg,
            )
            .await
    })
    .await
    .expect_err("ContainerRun must refuse hardlinked single-file bind mount");
    assert!(run_err.to_string().contains("hardlink count"), "{run_err}");

    // ComposeUp: refuses compose project with hardlinked single-file bind mount.
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  web:\n    image: alpine\n    volumes:\n      - ./single_hardlink.txt:/cfg:ro\n",
    )
    .unwrap();
    let compose_err = crate::tools::workspace_root::scope(ws_root, async {
        ComposeUp
            .execute_with_registry(json!({"path": ".", "runtime": "docker"}), &reg)
            .await
    })
    .await
    .expect_err("ComposeUp must refuse hardlinked single-file bind mount");
    assert!(
        compose_err.to_string().contains("hardlink count"),
        "{compose_err}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn env_and_secrets_bind_mount_roots_and_symlinks_rejected_across_all_gates() {
    use crate::api::types::{ToolCall, ToolFunction};
    use crate::safety::checker::SafetyChecker;
    use crate::safety::yolo::{YoloConfig, YoloDecision, YoloManager};
    use crate::tools::container::validation::{
        existing_private_discovery_subpaths, validate_compose_project,
    };

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::write(ws.join(".env"), "API_KEY=secret\n").unwrap();
    std::fs::write(ws.join(".env.production"), "DB_PASS=secret\n").unwrap();
    std::fs::write(ws.join("production.env"), "TOKEN=secret\n").unwrap();
    std::fs::create_dir_all(ws.join("secrets")).unwrap();
    std::fs::write(ws.join("secrets/api.key"), "top-secret\n").unwrap();
    std::os::unix::fs::symlink(ws.join(".env"), ws.join("env_link")).unwrap();
    std::os::unix::fs::symlink(ws.join("secrets"), ws.join("secrets_link")).unwrap();

    // Parent directory mount (`./app_data`) must still succeed and mask nested `.env` and `secrets`.
    let app_data = ws.join("app_data");
    std::fs::create_dir_all(app_data.join("secrets")).unwrap();
    std::fs::write(app_data.join(".env"), "NESTED=1\n").unwrap();
    std::fs::write(app_data.join("secrets/k.txt"), "K=1\n").unwrap();
    let masked_children = existing_private_discovery_subpaths(&app_data)
        .expect("parent-directory bind mount must still enumerate nested masks");
    assert!(masked_children.contains(&(".env".to_string(), false)));
    assert!(masked_children.contains(&("secrets".to_string(), true)));

    // Direct root mounts on `.env`, `*.env`, `.env.*`, `secrets`, and symlinks to them must fail closed.
    for root_rel in [
        ".env",
        ".env.production",
        "production.env",
        "secrets",
        "env_link",
        "secrets_link",
    ] {
        assert!(
            existing_private_discovery_subpaths(&ws.join(root_rel)).is_err(),
            "existing_private_discovery_subpaths must refuse sensitive mount root `{root_rel}`"
        );
    }

    let stub = stub_docker(Some("deadbeef12345678"));
    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    let checker =
        SafetyChecker::with_working_dir(&crate::config::SafetyConfig::default(), ws.clone());
    let yolo = YoloManager::new(YoloConfig {
        enabled: true,
        ..YoloConfig::default()
    });

    for bad_spec in [
        "./.env:/mnt",
        "./.ENV:/mnt",
        "./.env.production:/mnt",
        "./production.env:/mnt",
        "./Prod.ENV:/mnt",
        "./secrets:/data",
        "./SECRETS:/data",
        "./env_link:/mnt",
        "./secrets_link:/data",
    ] {
        let run_args = json!({
            "image": "alpine",
            "runtime": "docker",
            "volumes": [bad_spec]
        });
        let run_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
            ContainerRun
                .execute_with_registry(run_args.clone(), &reg)
                .await
        })
        .await;
        assert!(run_res.is_err(), "ContainerRun must reject `{bad_spec}`");

        let call = ToolCall {
            id: "t-vol".to_string(),
            call_type: "function".to_string(),
            function: ToolFunction {
                name: "container_run".to_string(),
                arguments: run_args.to_string(),
            },
        };
        assert!(
            checker.check_tool_call(&call).is_err(),
            "SafetyChecker must reject `{bad_spec}`"
        );
        let yolo_dec = crate::tools::workspace_root::sync_scope(ws_root.clone(), || {
            yolo.should_auto_approve("container_run", &run_args)
        });
        assert!(
            matches!(yolo_dec, YoloDecision::Block(_)),
            "YoloManager must block `{bad_spec}`, got {yolo_dec:?}"
        );

        let host_src = bad_spec.split(':').next().unwrap();
        for bad_yaml in [
            format!("services:\n  web:\n    image: alpine\n    volumes:\n      - {bad_spec}\n"),
            format!("services:\n  web:\n    image: alpine\n    volumes:\n      - type: bind\n        source: {host_src}\n        target: /mnt\n"),
        ] {
            std::fs::write(ws.join("compose.yaml"), &bad_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "validate_compose_project must reject:\n{bad_yaml}"
            );
        }
    }
    let _ = stub;
}

#[test]
fn compose_rejects_yaml_merge_keys_across_root_override_and_include() {
    use crate::tools::container::validation::validate_compose_project;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("sub")).unwrap();

    for (label, bad_yaml) in [
        (
            "x- anchor + <<: *alias carrying privileged: true",
            "x-base: &evil\n  privileged: true\nservices:\n  app:\n    image: alpine\n    <<: *evil\n",
        ),
        (
            "x- anchor + <<: *alias carrying host bind mounts and cap_add",
            "x-mounts: &mounts\n  cap_add:\n    - SYS_ADMIN\n  volumes:\n    - /etc/passwd:/host_passwd:ro\nservices:\n  app:\n    image: alpine\n    <<: *mounts\n",
        ),
        (
            "sequence merge <<: [*a, *b] on build.privileged",
            "x-b1: &b1\n  context: .\nx-b2: &b2\n  privileged: true\nservices:\n  app:\n    build:\n      <<: [*b1, *b2]\n",
        ),
        (
            "merge key inside pre_start hook",
            "x-hook: &hk\n  privileged: true\nservices:\n  app:\n    image: alpine\n    pre_start:\n      - command: [\"id\"]\n        <<: *hk\n",
        ),
        (
            "top-level merge key splicing jobs",
            "x-top: &top\n  jobs:\n    sneaky:\n      image: alpine\n<<: *top\nservices:\n  app:\n    image: alpine\n",
        ),
    ] {
        std::fs::write(ws.join("compose.yaml"), bad_yaml).unwrap();
        let err = validate_compose_project(&ws, None, &ws)
            .expect_err(&format!("{label} must fail closed"))
            .to_string();
        assert!(
            err.contains("merge key") || err.contains("<<"),
            "unexpected error for `{label}`: {err}"
        );
    }

    // Merge key hidden inside `compose.override.yaml` must also fail closed.
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  app:\n    image: alpine\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("compose.override.yaml"),
        "x-priv: &priv\n  privileged: true\nservices:\n  app:\n    <<: *priv\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "merge key in compose.override.yaml must fail closed"
    );
    std::fs::remove_file(ws.join("compose.override.yaml")).unwrap();

    // Merge key hidden inside an `include` file must also fail closed.
    std::fs::write(
        ws.join("sub/included.yaml"),
        "x-bind: &bind\n  volumes:\n    - /var/run/docker.sock:/sock\nservices:\n  helper:\n    image: alpine\n    <<: *bind\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - ./sub/included.yaml\nservices:\n  app:\n    image: alpine\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "merge key in included compose file must fail closed"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn compose_rejects_hook_local_volumes_exposing_credentials_git_or_hardlinks() {
    use crate::tools::container::validation::validate_compose_project;

    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    let outside_tmp = tempfile::tempdir().unwrap();
    let ext_secret = outside_tmp.path().join("outside_secret.txt");
    std::fs::write(&ext_secret, "host-secret\n").unwrap();

    let git_dir = ws.join("with_git");
    std::fs::create_dir_all(git_dir.join(".git")).unwrap();
    std::fs::write(git_dir.join(".git/config"), "[core]\n").unwrap();

    let aws_dir = ws.join("with_aws");
    std::fs::create_dir_all(aws_dir.join(".aws")).unwrap();
    std::fs::write(aws_dir.join(".aws/credentials"), "AKIA...\n").unwrap();

    let hardlink_dir = ws.join("with_hardlink");
    std::fs::create_dir_all(&hardlink_dir).unwrap();
    std::fs::hard_link(&ext_secret, hardlink_dir.join("linked.txt")).unwrap();

    let clean_dir = ws.join("clean_hook_data");
    std::fs::create_dir_all(&clean_dir).unwrap();
    std::fs::write(clean_dir.join("readme.txt"), "safe\n").unwrap();

    for hook in ["pre_start", "post_start", "pre_stop"] {
        for sub in ["with_git", "with_aws", "with_hardlink"] {
            let short_yaml = format!(
                "services:\n  app:\n    image: alpine\n    {hook}:\n      - command: [\"ls\", \"/hook_mnt\"]\n        volumes:\n          - ./{sub}:/hook_mnt:ro\n"
            );
            std::fs::write(ws.join("compose.yaml"), &short_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "{hook} short-syntax volume mounting `{sub}` must fail closed"
            );

            let long_yaml = format!(
                "services:\n  app:\n    image: alpine\n    {hook}:\n      - command: [\"ls\", \"/hook_mnt\"]\n        volumes:\n          - type: bind\n            source: ./{sub}\n            target: /hook_mnt\n"
            );
            std::fs::write(ws.join("compose.yaml"), &long_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "{hook} long-syntax bind mounting `{sub}` must fail closed"
            );

            let driver_opts_yaml = format!(
                "volumes:\n  sneaky_bind:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: ./{sub}\nservices:\n  app:\n    image: alpine\n    {hook}:\n      - command: [\"ls\", \"/hook_mnt\"]\n        volumes:\n          - sneaky_bind:/hook_mnt\n"
            );
            std::fs::write(ws.join("compose.yaml"), &driver_opts_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "{hook} driver_opts.device named volume mounting `{sub}` must fail closed"
            );
        }
    }

    // `ComposeUp` itself must also refuse a hook-local volume exposing `.git` before spawning docker.
    let stub = stub_docker(None);
    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  app:\n    image: alpine\n    pre_start:\n      - command: [\"cat\", \"/hook_mnt/.git/config\"]\n        volumes:\n          - ./with_git:/hook_mnt:ro\n",
    )
    .unwrap();
    let res = crate::tools::workspace_root::scope(ws_root, async {
        ComposeUp
            .execute_with_registry(json!({"path": ".", "runtime": "docker"}), &reg)
            .await
    })
    .await;
    assert!(
        res.is_err(),
        "ComposeUp must fail closed when pre_start mounts directory containing .git"
    );
    let _ = stub;
}
