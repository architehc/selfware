//! Container Tools Tests

use super::*;

#[test]
fn test_port_validation() {
    assert!(is_valid_port("1"));
    assert!(is_valid_port("80"));
    assert!(is_valid_port("8080"));
    assert!(is_valid_port("65535"));
    assert!(!is_valid_port("0"));
    assert!(!is_valid_port("65536"));
    assert!(!is_valid_port(""));
    assert!(!is_valid_port("abc"));
}

#[test]
fn test_validate_port_mapping() {
    assert!(validate_port_mapping("8080:80"));
    assert!(validate_port_mapping("127.0.0.1:8080:80"));
    assert!(!validate_port_mapping("80"));
    assert!(!validate_port_mapping("invalid"));
    assert!(!validate_port_mapping(""));
}

#[test]
fn test_validate_volume_spec() {
    // Valid specs
    assert!(validate_volume_spec("/host:/container"));
    assert!(validate_volume_spec("/host:/container:ro"));
    assert!(validate_volume_spec("named_volume:/container"));

    // Syntax failures
    assert!(!validate_volume_spec(""));
    assert!(!validate_volume_spec("/host"));
    assert!(!validate_volume_spec("/host:/container:invalid"));

    // Host path security refusals
    assert!(!validate_volume_spec("/:/host"));
    assert!(!validate_volume_spec("/:/host:rw"));
    assert!(!validate_volume_spec(
        "/var/run/docker.sock:/var/run/docker.sock"
    ));
    assert!(!validate_volume_spec("docker.sock:/var/run/docker.sock"));
    assert!(!validate_volume_spec("/etc:/etc:ro"));
    assert!(!validate_volume_spec("/etc/shadow:/etc/shadow:ro"));
    assert!(!validate_volume_spec("/proc/sys:/mnt/sys:rw"));
    assert!(!validate_volume_spec("/dev/sda:/dev/sda"));
    assert!(!validate_volume_spec("/root/.ssh:/root/.ssh"));
    assert!(!validate_volume_spec("~/.ssh:/root/.ssh:ro"));
    assert!(!validate_volume_spec("~/.aws:/root/.aws:ro"));
    assert!(!validate_volume_spec("../:/app"));
    assert!(!validate_volume_spec("./src/../../etc:/app"));
    assert!(!validate_volume_spec(".git:/app/.git"));
}

#[test]
fn test_validate_volume_spec_blocks_macos_roots_and_tilde_user_paths() {
    for blocked in [
        "/private:/host",
        "/private/:/host",
        "/private/etc:/host",
        "/private/var:/host",
        "/private/tmp:/host",
        "/Library:/host",
        "/Library/Preferences:/host",
        "/Volumes:/host",
        "/Volumes/External:/host",
        "/System:/host",
        "/System/Library:/host",
        "~ivo:/host",
        "~ivo/.ssh:/host",
        "~/project:/host",
        "~:/host",
        "~/:/host",
    ] {
        assert!(
            !validate_volume_spec(blocked),
            "expected volume spec `{blocked}` to be rejected"
        );
    }

    // Strict subpaths inside a workspace living under `/private/var` or `/private/tmp`
    // remain permitted while bare `/private`, `/private/var`, and `/private/tmp` stay blocked.
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("data")).unwrap();
    let ws_canon = ws.path().canonicalize().unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        assert!(validate_volume_spec(&format!(
            "{}/data:/data:ro",
            ws_canon.display()
        )));
        assert!(!validate_volume_spec("/private:/host"));
        assert!(!validate_volume_spec("/private/var:/host"));
        assert!(!validate_volume_spec("/private/tmp:/host"));
    });
}

#[cfg(unix)]
#[test]
fn test_validate_volume_spec_follows_symlinks() {
    // The runtime binds what a symlink points at: `<workspace>/data -> /`
    // is the root mount `/:/host` refuses.
    let workspace = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/", workspace.path().join("data")).unwrap();
    std::os::unix::fs::symlink("/etc", workspace.path().join("cfg")).unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    let ws = workspace.path().canonicalize().unwrap();
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    crate::tools::workspace_root::sync_scope(root, || {
        assert!(!validate_volume_spec(&format!(
            "{}/data:/host",
            ws.display()
        )));
        assert!(!validate_volume_spec("./data:/host"));
        assert!(!validate_volume_spec("cfg:/cfg:ro"));
        assert!(validate_volume_spec(&format!("{}/src:/app", ws.display())));
        assert!(validate_volume_spec("./src:/app"));
        assert!(validate_volume_spec("named_volume:/container"));
    });
}

#[test]
fn test_is_valid_memory() {
    assert!(is_valid_memory("512m"));
    assert!(is_valid_memory("2g"));
    assert!(is_valid_memory("1024"));
    assert!(is_valid_memory("4G"));
    assert!(!is_valid_memory(""));
    assert!(!is_valid_memory("2gb"));
    assert!(!is_valid_memory("-1g"));
    assert!(!is_valid_memory("--privileged"));
    assert!(!is_valid_memory("g"));
}

#[test]
fn test_is_valid_user() {
    assert!(is_valid_user("1000"));
    assert!(is_valid_user("1000:1000"));
    assert!(is_valid_user("65534:65534"));
    assert!(is_valid_user("node"));
    assert!(!is_valid_user(""));
    assert!(!is_valid_user("-rm"));
    assert!(!is_valid_user("root; rm -rf /"));
}

#[test]
fn test_security_flags_hardened_is_default() {
    // No profile -> hardened defaults are applied.
    let flags = security_flags(&serde_json::json!({})).unwrap();
    assert!(flags
        .windows(2)
        .any(|w| w == ["--security-opt", "no-new-privileges"]));
    assert!(flags.iter().any(|f| f == "--pids-limit"));
    assert!(flags.windows(2).any(|w| w == ["--memory", "4g"]));
    assert!(flags.windows(2).any(|w| w == ["--cap-drop", "NET_RAW"]));
    // hardened stays usable: no read-only rootfs, no forced non-root user.
    assert!(!flags.iter().any(|f| f == "--read-only"));
    assert!(!flags.iter().any(|f| f == "--user"));
}

#[test]
fn test_security_flags_sealed_adds_full_isolation() {
    let flags = security_flags(&serde_json::json!({"profile": "sealed"})).unwrap();
    assert!(flags.windows(2).any(|w| w == ["--cap-drop", "ALL"]));
    assert!(flags.iter().any(|f| f == "--read-only"));
    assert!(flags.windows(2).any(|w| w == ["--user", "65534:65534"]));
}

#[test]
fn test_security_flags_unsafe_is_empty() {
    let flags = security_flags(&serde_json::json!({"profile": "unsafe"})).unwrap();
    assert!(flags.is_empty());
}

#[test]
fn test_security_flags_overrides_and_rejects_bad_input() {
    let flags = security_flags(&serde_json::json!({"memory": "512m", "pids_limit": 256})).unwrap();
    assert!(flags.windows(2).any(|w| w == ["--memory", "512m"]));
    assert!(flags.windows(2).any(|w| w == ["--pids-limit", "256"]));
    // Adversarial values are rejected, never forwarded to the runtime.
    assert!(security_flags(&serde_json::json!({"memory": "--privileged"})).is_err());
    assert!(security_flags(&serde_json::json!({"profile": "bogus"})).is_err());
    assert!(security_flags(&serde_json::json!({"pids_limit": 0})).is_err());
    assert!(security_flags(&serde_json::json!({"profile": "sealed", "user": "-x"})).is_err());
}

#[tokio::test]
async fn test_detect_runtime_falls_back_from_dead_docker_to_live_podman_and_fails_closed() {
    use super::runtime::{
        detect_runtime_with_probe, parse_podman_capabilities_json,
        resolve_compose_command_with_probe,
    };

    // Dead docker + live podman -> auto picks Podman
    let rt = detect_runtime_with_probe(None, Some("auto"), |candidate| async move {
        candidate == ContainerRuntime::Podman
    })
    .await
    .expect("auto mode must fall back to live Podman when Docker daemon is down");
    assert_eq!(rt, ContainerRuntime::Podman);

    // Pinned podman while docker is live -> Podman
    let pinned_podman = detect_runtime_with_probe(None, Some("Podman "), |_| async { true })
        .await
        .expect("SELFWARE_CONTAINER_RUNTIME=podman must select Podman");
    assert_eq!(pinned_podman, ContainerRuntime::Podman);

    // Pinned dead docker must fail closed (no fallback to live Podman)
    let pinned_dead = detect_runtime_with_probe(None, Some("docker"), |candidate| async move {
        candidate == ContainerRuntime::Podman
    })
    .await;
    assert!(pinned_dead.is_err(), "pinned dead docker must fail closed");

    // Unknown runtime in env or preferred arg must fail closed
    assert!(
        detect_runtime_with_probe(None, Some("nerdctl"), |_| async { true })
            .await
            .is_err()
    );
    assert!(
        detect_runtime_with_probe(Some("nerdctl"), None, |_| async { true })
            .await
            .is_err()
    );
    assert!(
        detect_runtime_with_probe(Some(""), None, |_| async { true })
            .await
            .is_err()
    );

    // Empty env var falls back to auto
    let empty_env = detect_runtime_with_probe(None, Some("   "), |candidate| async move {
        candidate == ContainerRuntime::Podman
    })
    .await
    .expect("empty env var must treat preference as auto");
    assert_eq!(empty_env, ContainerRuntime::Podman);

    // Compose command prefers `podman compose`, falls back to `podman-compose`
    let native_podman_compose =
        resolve_compose_command_with_probe(ContainerRuntime::Podman, |prog, args| async move {
            prog == "podman" && args == ["compose", "version"]
        })
        .await;
    assert_eq!(native_podman_compose.program, "podman");
    assert_eq!(native_podman_compose.subcommand, Some("compose"));
    assert_eq!(native_podman_compose.display(), "podman compose");

    let legacy_podman_compose =
        resolve_compose_command_with_probe(ContainerRuntime::Podman, |prog, _| async move {
            prog == "podman-compose"
        })
        .await;
    assert_eq!(legacy_podman_compose.program, "podman-compose");
    assert_eq!(legacy_podman_compose.subcommand, None);
    assert_eq!(legacy_podman_compose.display(), "podman-compose");

    // Podman capabilities JSON parsing
    let rootless = parse_podman_capabilities_json(
        r#"{"host":{"security":{"rootless":true},"swapTotal":1073741824}}"#,
    );
    assert!(rootless.rootless);
    assert!(!rootless.memory_swap);

    let rootful_swap = parse_podman_capabilities_json(
        r#"{"host":{"security":{"rootless":false},"swapTotal":1073741824}}"#,
    );
    assert!(!rootful_swap.rootless);
    assert!(rootful_swap.memory_swap);
}

#[test]
fn test_validate_compose_rejects_confinement_escapes() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();

    let blocked_cases = [
        (
            "cap_add SYS_ADMIN",
            "services:\n  app:\n    image: alpine\n    cap_add:\n      - SYS_ADMIN\n",
        ),
        (
            "cap_add ALL",
            "services:\n  app:\n    image: alpine\n    cap_add: [ALL]\n",
        ),
        (
            "security_opt apparmor:unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - apparmor:unconfined\n",
        ),
        (
            "security_opt apparmor=unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - apparmor=unconfined\n",
        ),
        (
            "security_opt seccomp:unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - seccomp:unconfined\n",
        ),
        (
            "security_opt seccomp=unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - seccomp=unconfined\n",
        ),
        (
            "security_opt label:disable",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - label:disable\n",
        ),
        (
            "security_opt label=disable",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - label=disable\n",
        ),
        (
            "security_opt no-new-privileges:false",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - no-new-privileges:false\n",
        ),
        (
            "security_opt no-new-privileges=false",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - no-new-privileges=false\n",
        ),
        (
            "security_opt systempaths=unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - systempaths=unconfined\n",
        ),
        (
            "security_opt bare unconfined",
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - unconfined\n",
        ),
        (
            "volumes_from",
            "services:\n  app:\n    image: alpine\n    volumes_from:\n      - container:other\n",
        ),
        (
            "sysctls mapping",
            "services:\n  app:\n    image: alpine\n    sysctls:\n      net.ipv4.ip_forward: '1'\n",
        ),
        (
            "sysctls sequence",
            "services:\n  app:\n    image: alpine\n    sysctls:\n      - kernel.shmmax=100000\n",
        ),
        (
            "cgroup host",
            "services:\n  app:\n    image: alpine\n    cgroup: host\n",
        ),
        (
            "cgroup_parent host slice",
            "services:\n  app:\n    image: alpine\n    cgroup_parent: /\n",
        ),
        (
            "bind.propagation rshared",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: rshared\n",
        ),
        (
            "bind.propagation shared",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: shared\n",
        ),
        (
            "bind.propagation rslave",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: rslave\n",
        ),
        (
            "bind.propagation slave",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: slave\n",
        ),
        (
            "bind.propagation unknown",
            "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: custom_mode\n",
        ),
    ];

    for (label, yaml) in blocked_cases {
        std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "compose escape `{label}` must fail closed"
        );
    }

    // Allowed hardening security_opt + explicit rprivate/private bind propagation pass.
    for allowed_prop in ["rprivate", "private"] {
        let ok_yaml = format!(
            "services:\n  app:\n    image: alpine\n    security_opt:\n      - no-new-privileges:true\n    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind:\n          propagation: {allowed_prop}\n"
        );
        std::fs::write(ws.join("compose.yaml"), ok_yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_ok(),
            "allowed propagation `{allowed_prop}` with no-new-privileges:true must pass"
        );
    }
}

#[test]
fn test_validate_compose_rejects_credential_refs_symlinks_and_hardlinks() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    for dir in [".aws", ".kube", ".gnupg", ".docker", ".azure", "cfg"] {
        std::fs::create_dir_all(ws.join(dir)).unwrap();
    }
    std::fs::write(ws.join(".aws/credentials"), "[default]\n").unwrap();
    std::fs::write(ws.join(".kube/config"), "apiVersion: v1\n").unwrap();
    std::fs::write(ws.join(".gnupg/secring.gpg"), "gpg\n").unwrap();
    std::fs::write(ws.join(".docker/config.json"), "{}\n").unwrap();
    std::fs::write(ws.join(".azure/accessTokens.json"), "[]\n").unwrap();
    std::fs::write(ws.join(".netrc"), "machine x\n").unwrap();
    std::fs::write(ws.join(".npmrc"), "//registry/:_authToken=x\n").unwrap();
    std::fs::write(ws.join(".pypirc"), "[pypi]\n").unwrap();
    std::fs::write(ws.join("cfg/app.conf"), "PORT=8080\n").unwrap();

    for (label, yaml) in [
        (
            "env_file .aws/credentials",
            "services:\n  app:\n    image: alpine\n    env_file: ./.aws/credentials\n",
        ),
        (
            "env_file .gnupg",
            "services:\n  app:\n    image: alpine\n    env_file:\n      - ./.gnupg/secring.gpg\n",
        ),
        (
            "env_file .netrc",
            "services:\n  app:\n    image: alpine\n    env_file: ./.netrc\n",
        ),
        (
            "env_file .npmrc",
            "services:\n  app:\n    image: alpine\n    env_file: ./.npmrc\n",
        ),
        (
            "env_file .pypirc",
            "services:\n  app:\n    image: alpine\n    env_file: ./.pypirc\n",
        ),
        (
            "top-level secret .kube/config",
            "secrets:\n  k8s:\n    file: ./.kube/config\nservices:\n  app:\n    image: alpine\n",
        ),
        (
            "top-level config .docker/config.json",
            "configs:\n  dkr:\n    file: ./.docker/config.json\nservices:\n  app:\n    image: alpine\n",
        ),
        (
            "top-level secret .azure/accessTokens.json",
            "secrets:\n  az:\n    file: ./.azure/accessTokens.json\nservices:\n  app:\n    image: alpine\n",
        ),
    ] {
        std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "`{label}` must be rejected"
        );
    }

    // Legitimate non-sensitive config file passes.
    std::fs::write(
        ws.join("compose.yaml"),
        "configs:\n  app_cfg:\n    file: ./cfg/app.conf\nservices:\n  app:\n    image: alpine\n    env_file: ./cfg/app.conf\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_ok(),
        "clean workspace config/env_file must pass"
    );

    #[cfg(unix)]
    {
        // Symlink inside `cfg/` pointing to `.aws/credentials` or `.kube/config` is rejected.
        std::os::unix::fs::symlink(ws.join(".aws/credentials"), ws.join("cfg/aws_alias")).unwrap();
        std::os::unix::fs::symlink(ws.join(".kube/config"), ws.join("cfg/kube_alias")).unwrap();

        for (label, yaml) in [
            (
                "symlink env_file -> .aws/credentials",
                "services:\n  app:\n    image: alpine\n    env_file: ./cfg/aws_alias\n",
            ),
            (
                "symlink secret -> .kube/config",
                "secrets:\n  k8s:\n    file: ./cfg/kube_alias\nservices:\n  app:\n    image: alpine\n",
            ),
        ] {
            std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "`{label}` must be rejected after canonicalization"
            );
        }

        // Hardlink (`nlink == 2`) to `.aws/credentials` under a benign name `cfg/hardlinked.conf` is rejected.
        std::fs::hard_link(ws.join(".aws/credentials"), ws.join("cfg/hardlinked.conf")).unwrap();
        for (label, yaml) in [
            (
                "hardlinked env_file",
                "services:\n  app:\n    image: alpine\n    env_file: ./cfg/hardlinked.conf\n",
            ),
            (
                "hardlinked secret",
                "secrets:\n  s:\n    file: ./cfg/hardlinked.conf\nservices:\n  app:\n    image: alpine\n",
            ),
            (
                "hardlinked config",
                "configs:\n  c:\n    file: ./cfg/hardlinked.conf\nservices:\n  app:\n    image: alpine\n",
            ),
        ] {
            std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "`{label}` with nlink != 1 must be rejected"
            );
        }
    }
}

#[test]
fn test_validate_compose_include_project_directory_and_env_file_parity() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();

    // Workspace layout:
    // - `ws/.ssh/id_rsa` and `ws/.aws/credentials` (sensitive at root)
    // - `ws/includes/` (clean directory holding included YAML files, plus benign `includes/data` & `includes/base.yaml`)
    // - `ws/proj_near_creds/` (contains `.aws/credentials` and `evil_base.yaml`, and `../.ssh` from here hits `ws/.ssh`)
    // - `ws/proj_safe/` (contains `data/` and `base.yaml`, NO `.env`)
    // - `ws/proj_with_dotenv/` (contains `data/` AND an implicit `.env`)
    std::fs::create_dir_all(ws.join(".ssh")).unwrap();
    std::fs::write(ws.join(".ssh/id_rsa"), "PRIVATE KEY\n").unwrap();
    std::fs::create_dir_all(ws.join(".aws")).unwrap();
    std::fs::write(ws.join(".aws/credentials"), "[default]\n").unwrap();
    std::fs::write(ws.join("declaring_vars.cfg"), "APP_MODE=prod\n").unwrap();

    std::fs::create_dir_all(ws.join("includes/data")).unwrap();
    std::fs::write(
        ws.join("includes/base.yaml"),
        "services:\n  base_svc:\n    image: alpine\n",
    )
    .unwrap();

    std::fs::create_dir_all(ws.join("proj_near_creds/.aws")).unwrap();
    std::fs::write(ws.join("proj_near_creds/.aws/credentials"), "[evil]\n").unwrap();
    std::fs::write(
        ws.join("proj_near_creds/base.yaml"),
        "services:\n  base_svc:\n    image: alpine\n    privileged: true\n",
    )
    .unwrap();

    std::fs::create_dir_all(ws.join("proj_safe/data")).unwrap();
    std::fs::write(
        ws.join("proj_safe/base.yaml"),
        "services:\n  base_svc:\n    image: alpine\n",
    )
    .unwrap();

    std::fs::create_dir_all(ws.join("proj_with_dotenv/data")).unwrap();
    std::fs::write(ws.join("proj_with_dotenv/.env"), "SECRET_TOKEN=1\n").unwrap();

    // 1. Relative paths inside an included file MUST be resolved against `include.project_directory`
    //    (NOT `includes/`), catching `./../.ssh`, `./.aws/credentials`, and `extends.file` in `proj_near_creds`.
    for (label, included_yaml) in [
        (
            "volume ./../.ssh from project_directory",
            "services:\n  inc_app:\n    image: alpine\n    volumes:\n      - ./../.ssh:/keys:ro\n",
        ),
        (
            "long bind ./.aws from project_directory",
            "services:\n  inc_app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: ./.aws\n        target: /aws\n",
        ),
        (
            "service env_file ./.aws/credentials from project_directory",
            "services:\n  inc_app:\n    image: alpine\n    env_file: ./.aws/credentials\n",
        ),
        (
            "top-level secret ./.aws/credentials from project_directory",
            "secrets:\n  aws_sec:\n    file: ./.aws/credentials\nservices:\n  inc_app:\n    image: alpine\n",
        ),
        (
            "extends.file ./base.yaml resolved from project_directory",
            "services:\n  inc_app:\n    extends:\n      file: ./base.yaml\n      service: base_svc\n",
        ),
    ] {
        std::fs::write(ws.join("includes/sub.yaml"), included_yaml).unwrap();
        std::fs::write(
            ws.join("compose.yaml"),
            "include:\n  - path: ./includes/sub.yaml\n    project_directory: ./proj_near_creds\n    env_file: ./declaring_vars.cfg\n",
        )
        .unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "`{label}` must be rejected against include.project_directory"
        );
    }

    // 2. When `include.project_directory` is `./proj_safe`, relative `./data:/data` and `./base.yaml`
    //    resolve against `proj_safe`, succeed, and record `ws/proj_safe/data` in `validated.bind_mounts`.
    std::fs::write(
        ws.join("includes/sub.yaml"),
        "services:\n  inc_app:\n    extends:\n      file: ./base.yaml\n      service: base_svc\n    volumes:\n      - ./data:/data:ro\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - path: ./includes/sub.yaml\n    project_directory: ./proj_safe\n    env_file: ./declaring_vars.cfg\n",
    )
    .unwrap();
    let ok = validate_compose_project(&ws, None, &ws)
        .expect("clean include with explicit safe env_file and project_directory must validate");
    assert_eq!(ok.bind_mounts.len(), 1);
    assert_eq!(ok.bind_mounts[0].service, "inc_app");
    assert_eq!(ok.bind_mounts[0].host_path, ws.join("proj_safe/data"));

    // 3. `include.env_file` itself resolves against the DECLARING file's directory (`ws`), NOT `proj_safe`:
    //    `env_file: ./.aws/credentials` must be rejected even though `proj_safe/.aws/credentials` does not exist.
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - path: ./includes/sub.yaml\n    project_directory: ./proj_safe\n    env_file: ./.aws/credentials\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "include.env_file must resolve against declaring file directory and reject ./.aws/credentials"
    );

    // 4. Omitted `include.env_file` checks `<project_directory>/.env` (including dangling symlinks) and refuses it.
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - path: ./includes/sub.yaml\n    project_directory: ./proj_with_dotenv\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "omitted include.env_file must refuse implicit project_directory/.env"
    );

    #[cfg(unix)]
    {
        std::fs::create_dir_all(ws.join("proj_dangling_dotenv/data")).unwrap();
        std::os::unix::fs::symlink(
            "nonexistent_env_target",
            ws.join("proj_dangling_dotenv/.env"),
        )
        .unwrap();
        std::fs::write(
            ws.join("includes/clean_only.yaml"),
            "services:\n  inc_app:\n    image: alpine\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("compose.yaml"),
            "include:\n  - path: ./includes/clean_only.yaml\n    project_directory: ./proj_dangling_dotenv\n",
        )
        .unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "dangling symlink at include project_directory/.env must also be refused"
        );
    }
}

#[test]
fn test_validate_compose_rejects_build_privileged_and_entitlements() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM alpine:3.20\n").unwrap();

    for (label, yaml) in [
        (
            "build.privileged true",
            "services:\n  app:\n    build:\n      context: .\n      privileged: true\n",
        ),
        (
            "build.privileged interpolated",
            "services:\n  app:\n    build:\n      context: .\n      privileged: \"${BUILD_PRIV}\"\n",
        ),
        (
            "build.privileged string true",
            "services:\n  app:\n    build:\n      context: .\n      privileged: \"true\"\n",
        ),
        (
            "build.privileged numeric 1",
            "services:\n  app:\n    build:\n      context: .\n      privileged: 1\n",
        ),
        (
            "build.entitlements security.insecure",
            "services:\n  app:\n    build:\n      context: .\n      entitlements:\n        - security.insecure\n",
        ),
        (
            "build.entitlements network.host",
            "services:\n  app:\n    build:\n      context: .\n      entitlements:\n        - network.host\n",
        ),
        (
            "build.entitlements interpolated",
            "services:\n  app:\n    build:\n      context: .\n      entitlements:\n        - \"${ENT}\"\n",
        ),
        (
            "build.entitlements non-sequence scalar",
            "services:\n  app:\n    build:\n      context: .\n      entitlements: security.insecure\n",
        ),
    ] {
        std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "`{label}` must be rejected"
        );
    }

    // Explicit `privileged: false` and empty `entitlements: []` pass.
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  app:\n    build:\n      context: .\n      privileged: false\n      entitlements: []\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_ok(),
        "explicit build.privileged=false and empty entitlements=[] must pass"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_compose_symlink_refusal_canonical_cli_flags_and_lifecycle_hook_confinement() {
    use super::validation::validate_compose_project;
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("real")).unwrap();
    std::fs::create_dir_all(ws.join("sym_holder")).unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();
    std::fs::write(
        ws.join("real/compose.yaml"),
        "services:\n  web:\n    image: alpine\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        ws.join("real/compose.yaml"),
        ws.join("sym_holder/link.yaml"),
    )
    .unwrap();

    // 1. Symlinked compose `-f` file is refused by `validate_compose_project`.
    assert!(
        validate_compose_project(&ws, Some("sym_holder/link.yaml"), &ws).is_err(),
        "symlinked explicit compose file must be refused"
    );
    // Symlinked default `compose.yaml` is also refused.
    std::os::unix::fs::symlink(ws.join("real/compose.yaml"), ws.join("compose.yaml")).unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "symlinked default compose.yaml must be refused"
    );
    std::fs::remove_file(ws.join("compose.yaml")).unwrap();

    // 2. Service lifecycle hooks `pre_start`, `post_start`, and `pre_stop`:
    //    non-sequence, non-mapping, and confinement-violating hooks all fail closed.
    for hook in ["pre_start", "post_start", "pre_stop"] {
        for (label, hook_body) in [
            ("scalar string hook", format!("    {hook}: \"echo hi\"\n")),
            (
                "sequence of scalar string",
                format!("    {hook}:\n      - \"echo hi\"\n"),
            ),
            (
                "interpolated item",
                format!("    {hook}:\n      - \"${{HOOK_CMD}}\"\n"),
            ),
            (
                "privileged true",
                format!("    {hook}:\n      - command: [\"id\"]\n        privileged: true\n"),
            ),
            (
                "privileged interpolated",
                format!("    {hook}:\n      - command: [\"id\"]\n        privileged: \"${{PRIV}}\"\n"),
            ),
            (
                "cap_add SYS_ADMIN",
                format!("    {hook}:\n      - command: [\"id\"]\n        cap_add:\n          - SYS_ADMIN\n"),
            ),
            (
                "security_opt unconfined",
                format!("    {hook}:\n      - command: [\"id\"]\n        security_opt:\n          - apparmor:unconfined\n"),
            ),
            (
                "network_mode host",
                format!("    {hook}:\n      - command: [\"id\"]\n        network_mode: host\n"),
            ),
            (
                "pid host",
                format!("    {hook}:\n      - command: [\"id\"]\n        pid: host\n"),
            ),
            (
                "volumes docker.sock",
                format!("    {hook}:\n      - command: [\"id\"]\n        volumes:\n          - /var/run/docker.sock:/sock\n"),
            ),
            (
                "devices /dev/sda",
                format!("    {hook}:\n      - command: [\"id\"]\n        devices:\n          - /dev/sda:/dev/sda\n"),
            ),
            (
                "private discovery command",
                format!("    {hook}:\n      - command: [\"cat\", \"/work/.claude/secret.txt\"]\n"),
            ),
        ] {
            let yaml = format!("services:\n  app:\n    image: alpine\n{hook_body}");
            std::fs::write(ws.join("compose.yaml"), &yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "`{hook}` `{label}` must be rejected:\n{yaml}"
            );
        }
    }

    // Benign hooks with valid workspace bind mount pass and record the bind mount for masking.
    std::fs::write(
        ws.join("compose.yaml"),
        "services:\n  app:\n    image: alpine\n    pre_start:\n      - command: [\"echo\", \"init\"]\n        privileged: false\n        volumes:\n          - ./data:/hook_data:ro\n    post_start:\n      - command: [\"echo\", \"ready\"]\n    pre_stop:\n      - command: [\"echo\", \"stopping\"]\n",
    )
    .unwrap();
    let valid_hooks = validate_compose_project(&ws, None, &ws)
        .expect("benign lifecycle hooks with valid workspace bind mount must pass");
    assert!(
        valid_hooks.bind_mounts.iter().any(|bm| bm.service == "app"
            && bm.host_path == ws.join("data")
            && bm.target == "/hook_data"),
        "hook bind mount must be recorded in validated.bind_mounts: {:?}",
        valid_hooks.bind_mounts
    );

    // 3. `ComposeUp` and `ComposeDown` pass canonical `--project-directory` and `-f`
    //    (never the raw caller `file` spelling), and `ComposeDown` refuses a malicious `pre_stop`
    //    hook injected on disk before spawning `compose down`.
    let stub_dir = tempfile::tempdir().unwrap();
    let env = crate::test_support::EnvGuard::capture(&["PATH", "SELFWARE_CONTAINER_RUNTIME"]);
    for dead in ["podman", "podman-compose", "docker-compose"] {
        let p = stub_dir.path().join(dead);
        std::fs::write(&p, "#!/bin/sh\nexit 127\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let calls_log = stub_dir.path().join("docker_compose_calls.log");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'Docker version 27.0.0'; exit 0; fi\n\
         if [ \"$1\" = \"compose\" ] && [ \"$2\" = \"version\" ]; then echo 'Docker Compose version v2.29.0'; exit 0; fi\n\
         printf 'PWD=%s ARGS=%s\\n' \"$(pwd)\" \"$*\" >> '{}'\n\
         exit 0\n",
        calls_log.display()
    );
    let docker_bin = stub_dir.path().join("docker");
    std::fs::write(&docker_bin, script).unwrap();
    std::fs::set_permissions(&docker_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    env.set("PATH", format!("{}:{old_path}", stub_dir.path().display()));
    env.set("SELFWARE_CONTAINER_RUNTIME", "docker");

    let reg = crate::resources::ResourceRegistry::in_memory();
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.clone());
    let raw_caller_file = "./real/../real/compose.yaml";
    let expected_canon_file = ws.join("real/compose.yaml");

    // Symlinked `-f` is refused by `ComposeUp` before spawning docker.
    let sym_up = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ComposeUp
            .execute_with_registry(
                serde_json::json!({
                    "path": ".",
                    "file": "sym_holder/link.yaml",
                    "runtime": "docker"
                }),
                &reg,
            )
            .await
    })
    .await;
    assert!(sym_up.is_err(), "ComposeUp must refuse symlinked -f file");
    assert!(
        !calls_log.exists(),
        "docker compose must not be spawned when -f is a symlink"
    );

    // Non-canonical caller spelling `./real/../real/compose.yaml` is canonicalized on `-f`
    // and paired with `--project-directory <ws>`.
    let up_res = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ComposeUp
            .execute_with_registry(
                serde_json::json!({
                    "path": ".",
                    "file": raw_caller_file,
                    "runtime": "docker"
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("ComposeUp on real compose file must succeed");
    assert_eq!(up_res["success"], true);

    let log_after_up = std::fs::read_to_string(&calls_log).unwrap();
    assert!(
        log_after_up.contains(&format!(
            "--project-directory {} -f {} up",
            ws.display(),
            expected_canon_file.display()
        )),
        "ComposeUp must pass canonical --project-directory and -f, got:\n{log_after_up}"
    );
    assert!(
        !log_after_up.contains(raw_caller_file),
        "ComposeUp must not forward raw caller file string:\n{log_after_up}"
    );

    // Injecting a `pre_stop` confinement violation before `ComposeDown` must fail closed
    // BEFORE running `docker compose down`.
    std::fs::write(
        &expected_canon_file,
        "services:\n  web:\n    image: alpine\n    pre_stop:\n      - command: [\"id\"]\n        privileged: true\n",
    )
    .unwrap();
    let lines_before_bad_down = std::fs::read_to_string(&calls_log).unwrap().lines().count();
    let bad_down = crate::tools::workspace_root::scope(ws_root.clone(), async {
        ComposeDown
            .execute_with_registry(
                serde_json::json!({
                    "path": ".",
                    "file": raw_caller_file,
                    "runtime": "docker"
                }),
                &reg,
            )
            .await
    })
    .await;
    assert!(
        bad_down.is_err(),
        "ComposeDown must refuse compose file with privileged pre_stop hook"
    );
    assert_eq!(
        std::fs::read_to_string(&calls_log).unwrap().lines().count(),
        lines_before_bad_down,
        "ComposeDown must fail before spawning docker compose down"
    );

    // Restore clean file: `ComposeDown` validates and passes canonical `--project-directory` and `-f`.
    std::fs::write(
        &expected_canon_file,
        "services:\n  web:\n    image: alpine\n",
    )
    .unwrap();
    let down_res = crate::tools::workspace_root::scope(ws_root, async {
        ComposeDown
            .execute_with_registry(
                serde_json::json!({
                    "path": ".",
                    "file": raw_caller_file,
                    "runtime": "docker"
                }),
                &reg,
            )
            .await
    })
    .await
    .expect("ComposeDown on clean compose file must succeed");
    assert_eq!(down_res["success"], true);
    let log_after_down = std::fs::read_to_string(&calls_log).unwrap();
    assert!(
        log_after_down.contains(&format!(
            "--project-directory {} -f {} down",
            ws.display(),
            expected_canon_file.display()
        )),
        "ComposeDown must pass canonical --project-directory and -f, got:\n{log_after_down}"
    );
    assert!(
        !log_after_down.contains(raw_caller_file),
        "ComposeDown must not forward raw caller file string:\n{log_after_down}"
    );
}

#[test]
fn test_validate_compose_rejects_bare_dollar_interpolation_across_host_paths() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("data")).unwrap();
    std::fs::write(ws.join("Dockerfile"), "FROM alpine:3.20\n").unwrap();

    for var_expr in ["$H/notes", "$UNSET/etc", "$HOME/.ssh"] {
        let cases = [
            (
                "long-form bind source",
                format!(
                    "services:\n  app:\n    image: alpine\n    volumes:\n      - type: bind\n        source: \"{var_expr}\"\n        target: /mnt\n"
                ),
            ),
            (
                "service env_file scalar",
                format!("services:\n  app:\n    image: alpine\n    env_file: \"{var_expr}\"\n"),
            ),
            (
                "service env_file mapping path",
                format!(
                    "services:\n  app:\n    image: alpine\n    env_file:\n      - path: \"{var_expr}\"\n"
                ),
            ),
            (
                "devices short string",
                format!(
                    "services:\n  app:\n    image: alpine\n    devices:\n      - \"{var_expr}:/dev/xvda\"\n"
                ),
            ),
            (
                "devices mapping source",
                format!(
                    "services:\n  app:\n    image: alpine\n    devices:\n      - source: \"{var_expr}\"\n        target: /dev/xvda\n"
                ),
            ),
            (
                "top-level secrets.file",
                format!(
                    "secrets:\n  s:\n    file: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "top-level configs.file",
                format!(
                    "configs:\n  c:\n    file: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "service inline secrets.file",
                format!(
                    "services:\n  app:\n    image: alpine\n    secrets:\n      - source: s\n        file: \"{var_expr}\"\n"
                ),
            ),
            (
                "include.path",
                format!(
                    "include:\n  - path: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "include.project_directory",
                format!(
                    "include:\n  - path: ./sub.yaml\n    project_directory: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "include.env_file",
                format!(
                    "include:\n  - path: ./sub.yaml\n    env_file: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "extends.file",
                format!(
                    "services:\n  app:\n    extends:\n      file: \"{var_expr}\"\n      service: base\n"
                ),
            ),
            (
                "build.context",
                format!(
                    "services:\n  app:\n    build:\n      context: \"{var_expr}\"\n"
                ),
            ),
            (
                "build.dockerfile",
                format!(
                    "services:\n  app:\n    build:\n      context: .\n      dockerfile: \"{var_expr}\"\n"
                ),
            ),
            (
                "build.additional_contexts",
                format!(
                    "services:\n  app:\n    build:\n      context: .\n      additional_contexts:\n        extra: \"{var_expr}\"\n"
                ),
            ),
            (
                "volume driver_opts.device",
                format!(
                    "volumes:\n  v:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: \"{var_expr}\"\nservices:\n  app:\n    image: alpine\n"
                ),
            ),
            (
                "label_file",
                format!("services:\n  app:\n    image: alpine\n    label_file: \"{var_expr}\"\n"),
            ),
        ];

        std::fs::write(
            ws.join("sub.yaml"),
            "services:\n  helper:\n    image: alpine\n",
        )
        .unwrap();

        for (field, yaml) in cases {
            std::fs::write(ws.join("compose.yaml"), &yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "bare `$` interpolation `{var_expr}` in `{field}` must be rejected:\n{yaml}"
            );
        }
    }
}

#[test]
fn test_validate_compose_label_file_confinement_on_services_and_hooks() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("cfg")).unwrap();
    std::fs::create_dir_all(ws.join(".aws")).unwrap();
    std::fs::write(ws.join("cfg/labels.txt"), "com.example.env=dev\n").unwrap();
    std::fs::write(ws.join(".aws/credentials"), "[default]\n").unwrap();
    std::fs::write(ws.join(".npmrc"), "//registry/:_authToken=secret\n").unwrap();

    let bad_refs = [
        "~/.ssh/id_rsa",
        "/etc/passwd",
        "../outside",
        "$VAR/labels.txt",
        "./.aws/credentials",
        "./.npmrc",
    ];

    for bad in bad_refs {
        // Service-level scalar & sequence
        for yaml in [
            format!("services:\n  app:\n    image: alpine\n    label_file: \"{bad}\"\n"),
            format!("services:\n  app:\n    image: alpine\n    label_file:\n      - \"{bad}\"\n"),
        ] {
            std::fs::write(ws.join("compose.yaml"), &yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "service label_file `{bad}` must be rejected"
            );
        }
        // Lifecycle hooks (`pre_start`, `post_start`, `pre_stop`)
        for hook in ["pre_start", "post_start", "pre_stop"] {
            let yaml = format!(
                "services:\n  app:\n    image: alpine\n    {hook}:\n      - command: [\"echo\", \"ok\"]\n        label_file:\n          - \"{bad}\"\n"
            );
            std::fs::write(ws.join("compose.yaml"), &yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "{hook} label_file `{bad}` must be rejected"
            );
        }
    }

    // Reject non-string / non-sequence YAML types fail-closed.
    for invalid_yaml in [
        "services:\n  app:\n    image: alpine\n    label_file:\n      path: ./cfg/labels.txt\n",
        "services:\n  app:\n    image: alpine\n    label_file: 42\n",
        "services:\n  app:\n    image: alpine\n    label_file: null\n",
        "services:\n  app:\n    image: alpine\n    label_file:\n      - 123\n",
    ] {
        std::fs::write(ws.join("compose.yaml"), invalid_yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "malformed label_file YAML type must fail closed:\n{invalid_yaml}"
        );
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/passwd", ws.join("cfg/passwd_link")).unwrap();
        std::os::unix::fs::symlink(ws.join("cfg/labels.txt"), ws.join("cfg/internal_link"))
            .unwrap();
        std::fs::hard_link(ws.join("cfg/labels.txt"), ws.join("cfg/hardlinked_labels")).unwrap();
        std::fs::write(ws.join("cfg/clean_labels.txt"), "com.example.ok=1\n").unwrap();

        for sym_or_hard in [
            "./cfg/passwd_link",
            "./cfg/internal_link",
            "./cfg/hardlinked_labels",
        ] {
            let svc_yaml = format!(
                "services:\n  app:\n    image: alpine\n    label_file: \"{sym_or_hard}\"\n"
            );
            std::fs::write(ws.join("compose.yaml"), &svc_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "symlink/hardlink service label_file `{sym_or_hard}` must be rejected"
            );

            let hook_yaml = format!(
                "services:\n  app:\n    image: alpine\n    pre_start:\n      - command: [\"id\"]\n        label_file: \"{sym_or_hard}\"\n"
            );
            std::fs::write(ws.join("compose.yaml"), &hook_yaml).unwrap();
            assert!(
                validate_compose_project(&ws, None, &ws).is_err(),
                "symlink/hardlink pre_start label_file `{sym_or_hard}` must be rejected"
            );
        }

        std::fs::write(
            ws.join("compose.yaml"),
            "services:\n  app:\n    image: alpine\n    label_file: ./cfg/clean_labels.txt\n    pre_start:\n      - command: [\"echo\", \"ok\"]\n        label_file:\n          - ./cfg/clean_labels.txt\n",
        )
        .unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_ok(),
            "clean regular single-link workspace label_file must pass"
        );
    }
}

#[test]
fn test_validate_compose_rejects_top_level_jobs_in_root_and_included_files() {
    use super::validation::validate_compose_project;

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(ws.join("sub")).unwrap();

    for (label, yaml) in [
        (
            "scheduled privileged job",
            "services:\n  app:\n    image: alpine\njobs:\n  nightly:\n    image: alpine\n    privileged: true\n    schedule: \"@hourly\"\n",
        ),
        (
            "job with host bind and cap_add",
            "services:\n  app:\n    image: alpine\njobs:\n  sweep:\n    image: alpine\n    cap_add: [SYS_ADMIN]\n    volumes:\n      - /:/host\n",
        ),
        (
            "job with label_file and pre_start hook",
            "services:\n  app:\n    image: alpine\njobs:\n  runner:\n    image: alpine\n    label_file: /etc/passwd\n    pre_start:\n      - command: [\"id\"]\n",
        ),
        (
            "empty jobs mapping",
            "services:\n  app:\n    image: alpine\njobs: {}\n",
        ),
    ] {
        std::fs::write(ws.join("compose.yaml"), yaml).unwrap();
        assert!(
            validate_compose_project(&ws, None, &ws).is_err(),
            "top-level jobs `{label}` must be rejected fail-closed"
        );
    }

    // Included compose file containing top-level `jobs` must also be rejected.
    std::fs::write(
        ws.join("sub/jobs_inc.yaml"),
        "jobs:\n  sneaky:\n    image: alpine\n    privileged: true\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("compose.yaml"),
        "include:\n  - ./sub/jobs_inc.yaml\nservices:\n  app:\n    image: alpine\n",
    )
    .unwrap();
    assert!(
        validate_compose_project(&ws, None, &ws).is_err(),
        "top-level jobs inside included compose file must fail closed"
    );
}
