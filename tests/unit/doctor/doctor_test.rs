use super::*;

#[test]
fn test_extract_version_semver() {
    assert_eq!(
        extract_version("rustc 1.79.0 (129f3b996 2024-06-10)"),
        Some("1.79.0".to_string())
    );
}

#[test]
fn test_extract_version_with_v_prefix() {
    assert_eq!(extract_version("v20.11.1"), Some("20.11.1".to_string()));
}

#[test]
fn test_extract_version_git() {
    assert_eq!(
        extract_version("git version 2.45.2"),
        Some("2.45.2".to_string())
    );
}

#[test]
fn test_extract_version_none() {
    assert_eq!(extract_version("no version here"), None);
}

#[test]
fn test_category_display() {
    assert_eq!(Category::Core.to_string(), "Core (Required)");
    assert_eq!(Category::Languages.to_string(), "Languages (Optional)");
    assert_eq!(Category::Platform.to_string(), "Platform Tools");
    assert_eq!(Category::Configuration.to_string(), "Configuration");
}

#[test]
fn test_overall_health_display() {
    assert_eq!(OverallHealth::Healthy.to_string(), "healthy");
    assert_eq!(OverallHealth::Degraded.to_string(), "degraded");
    assert_eq!(OverallHealth::Broken.to_string(), "broken");
}

#[test]
fn test_health_determination() {
    // All OK => Healthy
    let report = DoctorReport {
        checks: vec![DoctorCheck {
            name: "test".into(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: Some("1.0.0".into()),
            message: "ok".into(),
            fix_hint: None,
        }],
        health: OverallHealth::Healthy,
        languages: vec![],
        skipped_other_languages: 0,
    };
    assert_eq!(report.health, OverallHealth::Healthy);
    assert_eq!(report.exit_code(), 0);

    // Missing required setup/config => Broken => exit 2 (EXIT_CONFIG_ERROR)
    let report = DoctorReport {
        checks: vec![DoctorCheck {
            name: "test".into(),
            category: Category::Core,
            status: CheckStatus::Missing,
            version: None,
            message: "missing".into(),
            fix_hint: Some("install it".into()),
        }],
        health: OverallHealth::Broken,
        languages: vec![],
        skipped_other_languages: 0,
    };
    assert_eq!(report.health, OverallHealth::Broken);
    assert_eq!(
        report.exit_code(),
        i32::from(crate::errors::EXIT_CONFIG_ERROR)
    );
    assert_eq!(report.exit_code(), 2);

    // Valid setup + dead/unreachable LLM endpoint => combined_exit_code 4 (EXIT_ENDPOINT_ERROR)
    let valid_setup_report = DoctorReport {
        checks: vec![DoctorCheck {
            name: "git".into(),
            category: Category::Core,
            status: CheckStatus::Ok,
            version: Some("2.45.2".into()),
            message: "ok".into(),
            fix_hint: None,
        }],
        health: OverallHealth::Healthy,
        languages: vec![],
        skipped_other_languages: 0,
    };
    let dead_llm = serde_json::json!({
        "healthy": false,
        "status": "failed",
        "detail": "connection refused"
    });
    assert_eq!(
        valid_setup_report.combined_exit_code(Some(&dead_llm)),
        i32::from(crate::errors::EXIT_ENDPOINT_ERROR)
    );
    assert_eq!(valid_setup_report.combined_exit_code(Some(&dead_llm)), 4);
}

// ---- version_at_least ----

#[test]
fn test_version_at_least_equal() {
    assert!(version_at_least("1.95.0", "1.95"));
    assert!(version_at_least("1.95.0", "1.95.0"));
}

#[test]
fn test_version_at_least_higher() {
    assert!(version_at_least("1.96.0", "1.95"));
    assert!(version_at_least("2.0.0", "1.95.0"));
}

#[test]
fn test_version_at_least_lower() {
    assert!(!version_at_least("1.94.0", "1.95"));
    assert!(!version_at_least("1.95.0", "1.96.0"));
}

#[test]
fn test_version_at_least_with_suffix() {
    assert!(version_at_least("1.95.0-nightly", "1.95"));
}

// ---- install_hint_for ----

#[test]
fn test_install_hint_for_known() {
    assert!(install_hint_for("rustc", &["rustc"]).is_some());
    assert!(install_hint_for("git", &["git"]).is_some());
    assert!(install_hint_for("wmctrl", &["wmctrl"]).is_some());
    assert!(install_hint_for("xdotool", &["xdotool"]).is_some());
}

#[test]
fn test_install_hint_for_unknown() {
    assert!(install_hint_for("totally-made-up", &["totally-made-up"]).is_none());
}

// ---- glob_root ----

#[test]
fn test_glob_root_simple() {
    assert_eq!(glob_root("./**"), ".");
}

#[test]
fn test_glob_root_absolute() {
    assert_eq!(glob_root("/srv/foo/**/*.rs"), "/srv/foo");
}

#[test]
fn test_glob_root_pure_glob() {
    assert_eq!(glob_root("**"), "");
}

#[test]
fn test_glob_root_no_glob() {
    assert_eq!(glob_root("/etc/passwd"), "/etc/passwd");
}

// ---- config_checks ----

#[test]
fn test_config_checks_default_endpoint_local() {
    // A localhost endpoint with no api_key should NOT fail (treated as
    // local). Constructed explicitly; the remote no-key failure path is
    // covered by test_config_checks_remote_no_api_key_fails.
    let cfg = crate::config::Config {
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        api_key: None,
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    // endpoint URL should pass
    assert!(checks
        .iter()
        .any(|c| c.name == "endpoint URL" && c.status == CheckStatus::Ok));
    // api_key should not be Missing for local default
    let api_check = checks.iter().find(|c| c.name == "api_key").unwrap();
    assert_ne!(api_check.status, CheckStatus::Missing);
}

#[test]
fn test_config_checks_invalid_endpoint() {
    let cfg = crate::config::Config {
        endpoint: "not a url".to_string(),
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    let url_check = checks.iter().find(|c| c.name == "endpoint URL").unwrap();
    assert_eq!(url_check.status, CheckStatus::Missing);
    assert!(url_check.fix_hint.is_some());
}

#[test]
fn test_config_checks_remote_no_api_key_fails() {
    let cfg = crate::config::Config {
        endpoint: "https://api.example.com/v1".to_string(),
        api_key: None,
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    let api_check = checks.iter().find(|c| c.name == "api_key").unwrap();
    assert_eq!(api_check.status, CheckStatus::Missing);
    assert!(api_check.fix_hint.is_some());
}

#[test]
fn test_config_checks_default_keyless_endpoint_without_key_passes() {
    // The shipped default endpoint is keyless, so a fresh install with no
    // api_key must not FAIL the doctor (it used to exit 1 on its own default).
    let cfg = crate::config::Config {
        endpoint: format!("{}/", crate::config::default_endpoint()),
        api_key: None,
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    let api_check = checks.iter().find(|c| c.name == "api_key").unwrap();
    assert_eq!(api_check.status, CheckStatus::Ok);
    assert!(
        api_check.message.contains("keyless"),
        "{}",
        api_check.message
    );
}

#[test]
fn test_config_checks_local_detection_is_url_parsed_not_substring() {
    // One predicate with the loader; the old substring matcher took these
    // remote hosts for local and passed them without a key.
    let api_status = |endpoint: &str| {
        let cfg = crate::config::Config {
            endpoint: endpoint.to_string(),
            api_key: None,
            ..crate::config::Config::default()
        };
        config_checks(&cfg)
            .into_iter()
            .find(|c| c.name == "api_key")
            .unwrap()
            .status
    };
    for remote in [
        "http://localhost.evil.com/v1",
        "http://localhost@evil.com/v1",
        "http://10.example.com/v1",
        "https://api.example.com/v1?h=127.0.0.1",
    ] {
        assert_eq!(api_status(remote), CheckStatus::Missing, "{remote}");
    }
    for local in [
        "http://localhost:1234/v1",
        "http://127.0.0.1:8000/v1",
        "http://192.168.1.5:1234/v1",
        "http://10.0.0.7:8080/v1",
    ] {
        assert_eq!(api_status(local), CheckStatus::Ok, "{local}");
    }
}

#[test]
fn test_config_checks_redacts_endpoint_credentials_and_rejects_non_http_schemes() {
    let cfg = crate::config::Config {
        endpoint: "https://user:supersecretpass@api.example.com/v1?api_key=querysecret".to_string(),
        api_key: Some(crate::config::RedactedString::new("sk-test")),
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    for c in &checks {
        assert!(
            !c.message.contains("supersecretpass") && !c.message.contains("querysecret"),
            "check '{}' leaked endpoint secret in message: {}",
            c.name,
            c.message
        );
    }
    let api_check = checks.iter().find(|c| c.name == "api_key").unwrap();
    assert_eq!(
        api_check.status,
        CheckStatus::Missing,
        "userinfo endpoint with api_key must fail api_key safety check"
    );

    for bad_scheme in ["ftp://example.com/v1", "file:///tmp/socket"] {
        let cfg = crate::config::Config {
            endpoint: bad_scheme.to_string(),
            ..crate::config::Config::default()
        };
        let checks = config_checks(&cfg);
        let url_check = checks.iter().find(|c| c.name == "endpoint URL").unwrap();
        assert_eq!(
            url_check.status,
            CheckStatus::Missing,
            "non-HTTP endpoint {bad_scheme} must fail endpoint URL check"
        );
    }
}

#[test]
fn test_config_checks_rejects_api_key_over_plaintext_remote() {
    let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_ALLOW_PLAINTEXT_REMOTE"]);
    std::env::remove_var("SELFWARE_ALLOW_PLAINTEXT_REMOTE");
    let cfg = crate::config::Config {
        endpoint: "http://api.example.com/v1".to_string(),
        api_key: Some(crate::config::RedactedString::new("sk-test")),
        ..crate::config::Config::default()
    };
    let checks = config_checks(&cfg);
    let api_check = checks.iter().find(|c| c.name == "api_key").unwrap();
    assert_eq!(
        api_check.status,
        CheckStatus::Missing,
        "plaintext remote endpoint with api_key must fail when SELFWARE_ALLOW_PLAINTEXT_REMOTE is unset"
    );
    assert!(api_check.fix_hint.is_some());
}

#[cfg(feature = "log-analysis")]
#[test]
fn analyze_log_file_counts_errors_and_anomalies() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("selfware.log");
    // Lines shaped like real selfware logs ("<ts>  LEVEL target: msg") —
    // the Plain parser recognizes `[LEVEL]` or space-delimited ` LEVEL `.
    std::fs::write(
        &log,
        "2026-07-17T00:00:00Z  INFO selfware: boot\n\
             2026-07-17T00:00:01Z  ERROR selfware: failed to connect\n\
             2026-07-17T00:00:02Z  ERROR selfware: failed to connect\n\
             2026-07-17T00:00:03Z  WARN selfware: retry\n",
    )
    .unwrap();
    let (errors, _anomalies) = analyze_log_file(&log, 500).unwrap();
    assert_eq!(errors, 2);
}

#[tokio::test]
async fn test_run_doctor_completes() {
    let _env = crate::test_support::EnvGuard::capture(&["PATH", "HOME"]);
    // Smoke test: just ensure it doesn't panic or hang.
    let report = run_doctor(None).await;
    assert!(!report.checks.is_empty());
    // rustc must be present in a Rust build environment
    let rustc = report
        .checks
        .iter()
        .find(|c| c.name == "rustc")
        .expect("rustc check present");
    assert_eq!(
        rustc.status,
        CheckStatus::Ok,
        "rustc probe failed during run_doctor: {rustc:?}"
    );
    // MSRV check present
    assert!(report.checks.iter().any(|c| c.name == MSRV_CHECK_NAME));
}

fn check(name: &str, category: Category) -> DoctorCheck {
    DoctorCheck {
        name: name.to_string(),
        category,
        status: CheckStatus::Warning,
        version: None,
        message: String::new(),
        fix_hint: None,
    }
}

#[test]
fn project_languages_come_from_manifests() {
    let dir = tempfile::tempdir().unwrap();
    assert!(detect_project_languages(dir.path()).is_empty());
    std::fs::write(dir.path().join("Cargo.toml"), "").unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    assert_eq!(
        detect_project_languages(dir.path()),
        vec![ProjectLanguage::Rust, ProjectLanguage::Node]
    );
}

#[test]
fn rust_workspace_skips_other_language_tools_unless_all() {
    // 0.9.1 field finding: 17 WARN lines for Go/Node/linters on a Rust repo.
    let checks = vec![
        check("rustc", Category::Core),
        check("node", Category::Languages),
        check("python", Category::Languages),
        check("go", Category::Languages),
        check("cargo-clippy", Category::RustTools),
        check("ruff", Category::PythonTools),
        check("eslint", Category::NodeTools),
        check("gofmt", Category::GoTools),
        check("cargo-audit", Category::Security),
        check("safety", Category::Security),
        check("docker", Category::ContainerTools),
    ];
    let (kept, skipped) =
        scope_checks_to_languages(checks.clone(), &[ProjectLanguage::Rust], false);
    let names: Vec<&str> = kept.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["rustc", "cargo-clippy", "cargo-audit", "docker"]);
    assert_eq!(skipped, 7);
    // --all keeps everything.
    let (kept, skipped) = scope_checks_to_languages(checks, &[ProjectLanguage::Rust], true);
    assert_eq!(kept.len(), 11);
    assert_eq!(skipped, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn probes_run_from_the_home_dir_not_the_workspace() {
    // A checkout's `.cargo/config.toml` alias or `rust-toolchain.toml` path
    // override would turn `cargo clippy --version` into a build-and-run of
    // the checkout; cargo and rustup only look at the cwd and its parents.
    let _env = crate::test_support::EnvGuard::capture(&["HOME", "SELFWARE_API_KEY"]);
    let home = std::fs::canonicalize(dirs::home_dir().expect("home dir")).unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("SELFWARE_API_KEY", "secret-probe-leak-check");
    let cwd = run_cmd("sh", &["-c", "pwd -P"]).await.expect("sh runs");
    assert_eq!(std::path::Path::new(&cwd), home);
    // Probes get the scrubbed child environment, never the operator's secrets.
    let key = run_cmd("sh", &["-c", "printf %s \"${SELFWARE_API_KEY-unset}\""]).await;
    assert_eq!(key.as_deref(), Some("unset"));
}

#[test]
fn test_glob_root_expands_bare_tilde() {
    let _env = crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE"]);
    let root = glob_root("~");
    if let Some(home) = dirs::home_dir() {
        assert_eq!(root, home);
    }
}

#[cfg(all(unix, feature = "log-analysis"))]
#[test]
fn test_newest_log_file_and_analyze_log_file_ignore_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let real_target = outside.path().join("target.log");
    std::fs::write(
        &real_target,
        "2026-07-17T00:00:01Z  ERROR selfware: symlinked error\n",
    )
    .unwrap();

    let symlink_log = dir.path().join("symlink.log");
    std::os::unix::fs::symlink(&real_target, &symlink_log).unwrap();

    assert!(
        newest_log_file(dir.path()).is_none(),
        "newest_log_file must ignore symlinked .log entries"
    );
    assert!(
        analyze_log_file(&symlink_log, 100).is_none(),
        "analyze_log_file must reject symlinked log paths"
    );
}

#[test]
fn container_runtime_hints_and_probe_evaluation_handle_podman_and_down_daemons() {
    assert!(install_hint_for("podman", &["podman"]).is_some());
    assert!(install_hint_for("docker-compose", &["docker-compose"]).is_some());
    assert!(install_hint_for("podman-compose", &["podman-compose"]).is_some());

    let missing = evaluate_container_runtime_probe("podman", "podman", None, None);
    assert_eq!(missing.status, CheckStatus::Warning);
    assert!(missing.fix_hint.is_some());

    let daemon_down = evaluate_container_runtime_probe(
        "podman",
        "podman",
        Some("podman version 5.2.0".to_string()),
        None,
    );
    assert_eq!(daemon_down.status, CheckStatus::Warning);
    assert_eq!(daemon_down.version.as_deref(), Some("5.2.0"));
    assert!(daemon_down.message.contains("not responsive"));
    assert!(daemon_down.fix_hint.is_some());

    let responsive = evaluate_container_runtime_probe(
        "podman",
        "podman",
        Some("podman version 5.2.0".to_string()),
        Some("host: ...".to_string()),
    );
    assert_eq!(responsive.status, CheckStatus::Ok);
    assert_eq!(responsive.version.as_deref(), Some("5.2.0"));
    assert!(responsive.fix_hint.is_none());
}

#[test]
fn doctor_cli_overrides_from_args_parses_endpoint_and_model_flags() {
    let parsed = DoctorCliOverrides::from_args([
        "selfware",
        "doctor",
        "--endpoint",
        "http://127.0.0.1:59999/v1",
        "--model=qwen3.5-27b",
        "--offline",
        "--output-format",
        "json",
    ]);
    assert_eq!(
        parsed.endpoint.as_deref(),
        Some("http://127.0.0.1:59999/v1")
    );
    assert_eq!(parsed.model.as_deref(), Some("qwen3.5-27b"));
    assert!(parsed.offline);

    // Value of `-p` or tokens after `--` must never be treated as `--endpoint`.
    let ignored = DoctorCliOverrides::from_args([
        "selfware",
        "-p",
        "--endpoint=http://127.0.0.1:9999/v1",
        "--",
        "--endpoint",
        "http://127.0.0.1:8888/v1",
    ]);
    assert!(ignored.endpoint.is_none());
    assert!(ignored.model.is_none());
}

#[tokio::test]
async fn doctor_explicit_endpoint_and_model_override_updates_configuration_checks_consistently() {
    let _env = crate::test_support::EnvGuard::capture(&[
        "SELFWARE_CONFIG",
        "SELFWARE_ENDPOINT",
        "SELFWARE_MODEL",
        "SELFWARE_API_KEY",
    ]);
    std::env::remove_var("SELFWARE_CONFIG");
    std::env::remove_var("SELFWARE_ENDPOINT");
    std::env::remove_var("SELFWARE_MODEL");
    std::env::remove_var("SELFWARE_API_KEY");

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("selfware.toml");
    // Disk config points at default hosted endpoint; CLI passes `--endpoint http://127.0.0.1:59999/v1`.
    std::fs::write(
        &cfg_path,
        "endpoint = \"https://llm.selfware.design/v1\"\nmodel = \"qwen3.5-122b-a10b\"\n",
    )
    .unwrap();

    let overrides = DoctorCliOverrides {
        endpoint: Some("http://127.0.0.1:59999/v1".to_string()),
        model: Some("deepseek-v4".to_string()),
        profile: None,
        offline: false,
    };

    let (loaded, checks) = load_and_check_doctor_config_with_overrides(
        Some(cfg_path.to_str().unwrap()),
        true,
        dir.path(),
        &overrides,
    );
    let cfg = loaded.expect("overridden config must validate");
    assert_eq!(cfg.endpoint, "http://127.0.0.1:59999/v1");
    assert_eq!(cfg.model, "deepseek-v4");

    let endpoint_check = checks
        .iter()
        .find(|c| c.category == Category::Configuration && c.name == "endpoint URL")
        .expect("Configuration `endpoint URL` check must be present");
    assert_eq!(endpoint_check.status, CheckStatus::Ok);
    assert_eq!(
        endpoint_check.message,
        "http://127.0.0.1:59999/v1 (host: 127.0.0.1)",
        "doctor `endpoint URL` check must report the active CLI `--endpoint` override, not the disk/default URL"
    );
    assert!(!endpoint_check.message.contains("llm.selfware.design"));

    let api_key_check = checks
        .iter()
        .find(|c| c.category == Category::Configuration && c.name == "api_key")
        .expect("Configuration `api_key` check must be present");
    assert_eq!(api_key_check.status, CheckStatus::Ok);
    assert!(
        api_key_check.message.contains("endpoint is local"),
        "expected local-endpoint api_key message after `--endpoint` override, got: {}",
        api_key_check.message
    );

    // Full `run_doctor_scoped_with_overrides` JSON output also carries the overridden URL in `checks[]`.
    let (report, full_cfg) =
        run_doctor_scoped_with_overrides(Some(cfg_path.to_str().unwrap()), true, false, &overrides)
            .await;
    let full_cfg = full_cfg.expect("full doctor config must load");
    assert_eq!(full_cfg.endpoint, "http://127.0.0.1:59999/v1");
    assert_eq!(full_cfg.model, "deepseek-v4");
    let json = report.to_json_value(Some(serde_json::json!({
        "healthy": true,
        "status": "healthy",
        "endpoint": full_cfg.endpoint,
        "model": full_cfg.model,
    })));
    let json_ep_check = json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "endpoint URL")
        .expect("JSON checks[] must include `endpoint URL`");
    assert_eq!(
        json_ep_check["message"],
        "http://127.0.0.1:59999/v1 (host: 127.0.0.1)"
    );
    assert_eq!(
        json["llm_endpoint"]["endpoint"],
        "http://127.0.0.1:59999/v1"
    );
}

#[test]
fn doctor_with_no_config_file_never_reports_pass_or_healthy_and_exits_nonzero() {
    let bare = crate::config::Config::default();
    assert!(bare.loaded_config_path().is_none());
    let checks = config_checks(&bare);
    let cfg_file_check = checks
        .iter()
        .find(|c| c.name == "config file")
        .expect("config file check present");
    assert_eq!(
        cfg_file_check.status,
        CheckStatus::Missing,
        "missing config file with default provider must be CheckStatus::Missing ([FAIL]), never [PASS]"
    );

    let report = DoctorReport {
        checks,
        health: OverallHealth::Broken,
        languages: vec![ProjectLanguage::Rust],
        skipped_other_languages: 0,
    };
    assert_eq!(
        report.exit_code(),
        i32::from(crate::errors::EXIT_CONFIG_ERROR)
    );
    let json = report.to_json_value(None);
    assert_eq!(json["ok"], false);
    assert_eq!(json["health"], "broken");
    assert_eq!(
        json["exit_code"],
        i32::from(crate::errors::EXIT_CONFIG_ERROR)
    );

    // Even with an explicit CLI `--endpoint` override and no config file on disk,
    // `config file` is Warning ([WARN], degraded), never [PASS] or healthy.
    let mut cli_ep_cfg = crate::config::Config {
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        ..crate::config::Config::default()
    };
    cli_ep_cfg.sources.set(
        "endpoint",
        crate::config::ConfigSource::CliArg("--endpoint".to_string()),
    );
    let cli_checks = config_checks(&cli_ep_cfg);
    let cli_file_check = cli_checks
        .iter()
        .find(|c| c.name == "config file")
        .expect("config file check present");
    assert_eq!(cli_file_check.status, CheckStatus::Warning);
}
