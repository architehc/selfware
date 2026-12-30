use std::collections::BTreeMap;

use selfware::access::{
    check_access, set_access, AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport,
    AccessSetRequest, AccessStatus, FolderAction, FolderListTarget,
};
use selfware::config::trust::{add_trusted_config_to, inspect_config_trust_in, TrustState};
use selfware::safety::functiongemma_guardrail::{
    validate_functiongemma_cross_device_tool_call, validate_functiongemma_desktop_tool_call,
};
use selfware::tools::workspace_root;
use selfware::tools::{AccessCheckTool, AccessSetTool, Tool, ToolRegistry};

#[tokio::test]
async fn pre_config_resilience_handles_missing_and_malformed_and_symlinked_toml() {
    let dir = tempfile::tempdir().unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");

    // 1. Missing selfware.toml
    let mut req = AccessCheckRequest::for_cwd(AccessKind::All, dir.path().to_path_buf());
    req.skip_adb = true;
    req.skip_keyring = true;
    req.simulated = true;
    req.trust_file_override = Some(trust_file.clone());
    req.home_override = Some(dir.path().to_path_buf());
    req.tmp_dir_override = Some(dir.path().to_path_buf());
    let rep = check_access(&req).await;
    // Keyless/local default endpoint + missing trust -> trust check fails cleanly without crashing
    assert_eq!(rep.kind, AccessKind::All);
    assert!(rep.checks.iter().any(|c| c.id == "trust" && !c.ok));

    // 2. Malformed TOML: check works, set folder --apply fails closed and preserves corrupt bytes
    let cfg = dir.path().join("selfware.toml");
    let corrupt_bytes = b"this = [not valid toml\n";
    std::fs::write(&cfg, corrupt_bytes).unwrap();

    let mut folder_req = AccessSetRequest::dry_run(
        AccessKind::Folder,
        dir.path().join("project").display().to_string(),
        dir.path().to_path_buf(),
    );
    folder_req.apply = true;
    folder_req.config_path = Some(cfg.clone());
    folder_req.trust_file_override = Some(trust_file.clone());
    let set_rep = set_access(&folder_req).await;
    assert!(!set_rep.ok);
    assert_eq!(set_rep.status, AccessStatus::Misconfigured);
    assert!(set_rep
        .guardrails_triggered
        .contains(&"corrupt_or_symlink_config".to_string()));
    assert_eq!(
        std::fs::read(&cfg).unwrap(),
        corrupt_bytes,
        "corrupt selfware.toml must never be overwritten"
    );

    // 3. Symlinked config file: probe records symlink without reading
    #[cfg(unix)]
    {
        let real = dir.path().join("real.toml");
        std::fs::write(&real, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();
        let sym = dir.path().join("sym.toml");
        std::os::unix::fs::symlink(&real, &sym).unwrap();
        let ctx = AccessConfigContext::probe(Some(&sym), dir.path(), Some(&trust_file), None);
        assert!(ctx.is_symlink);
        assert!(ctx.parsed_toml.is_none());
    }
}

#[tokio::test]
async fn api_key_and_endpoint_guardrails_and_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "endpoint = \"https://api.example.com/v1\"\n").unwrap();

    // Embedded userinfo ALWAYS refused even with allow_plaintext_remote = true
    let mut userinfo_req = AccessSetRequest::dry_run(
        AccessKind::Api,
        "https://alice:supersecretpass@api.example.com/v1",
        dir.path().to_path_buf(),
    );
    userinfo_req.value = Some("sk-test-1234567890abcdef123456".to_string());
    userinfo_req.allow_plaintext_remote = true;
    userinfo_req.config_path = Some(cfg.clone());
    let rep = set_access(&userinfo_req).await;
    assert!(!rep.ok);
    assert_eq!(rep.status, AccessStatus::BlockedByGuardrail);
    assert!(rep
        .guardrails_triggered
        .contains(&"embedded_url_credentials".to_string()));
    let json_str = serde_json::to_string(&rep).unwrap();
    assert!(!json_str.contains("supersecretpass"));
    assert!(!json_str.contains("sk-test-1234567890abcdef123456"));

    // Remote http:// refused without opt-in
    let mut remote_http = AccessSetRequest::dry_run(
        AccessKind::Api,
        "http://lan-box.example.com:8000/v1",
        dir.path().to_path_buf(),
    );
    remote_http.value = Some("sk-remote-abcdef12345678901234".to_string());
    remote_http.simulated = true;
    let rep = set_access(&remote_http).await;
    assert!(!rep.ok);
    assert_eq!(rep.status, AccessStatus::BlockedByGuardrail);
    assert!(rep
        .guardrails_triggered
        .contains(&"insecure_remote_plaintext_http".to_string()));

    // Allowed when allow_plaintext_remote = true (dry-run and simulated apply)
    remote_http.allow_plaintext_remote = true;
    let rep_dry = set_access(&remote_http).await;
    assert!(rep_dry.ok);
    assert_eq!(rep_dry.status, AccessStatus::DryRunPlanned);
    assert!(!serde_json::to_string(&rep_dry)
        .unwrap()
        .contains("sk-remote-abcdef12345678901234"));

    remote_http.apply = true;
    let rep_sim = set_access(&remote_http).await;
    assert!(
        !rep_sim.ok,
        "simulated apply must NOT report ok=true or Applied when nothing was persisted: {rep_sim:?}"
    );
    assert_eq!(rep_sim.status, AccessStatus::SimulatedNoOp);
    assert_eq!(rep_sim.details["applied"], serde_json::json!(false));
    assert_eq!(rep_sim.details["persisted"], serde_json::json!(false));
    assert_eq!(rep_sim.details["simulated"], serde_json::json!(true));
    assert!(!serde_json::to_string(&rep_sim)
        .unwrap()
        .contains("sk-remote-abcdef12345678901234"));

    // Localhost HTTP allowed without opt-in
    let mut local_req = AccessSetRequest::dry_run(
        AccessKind::Api,
        "http://127.0.0.1:8787/v1",
        dir.path().to_path_buf(),
    );
    local_req.value = Some("sk-local-abcdef12345678901234".to_string());
    local_req.simulated = true;
    let local_rep = set_access(&local_req).await;
    assert!(local_rep.ok);
    assert_eq!(local_rep.status, AccessStatus::DryRunPlanned);

    // Empty key refused
    let mut empty_req = AccessSetRequest::dry_run(
        AccessKind::Api,
        "https://api.example.com/v1",
        dir.path().to_path_buf(),
    );
    empty_req.value = Some("   ".to_string());
    let empty_rep = set_access(&empty_req).await;
    assert!(!empty_rep.ok);
    assert!(empty_rep
        .guardrails_triggered
        .contains(&"empty_api_key".to_string()));

    // Keyless selfware.design endpoint checks credentials OK with no key while
    // unprobed live reachability remains honestly Unverified (`AGENTS.md` Rule 3).
    let mut check_keyless =
        AccessCheckRequest::for_cwd(AccessKind::Endpoint, dir.path().to_path_buf());
    check_keyless.endpoint = Some("https://llm.selfware.design/v1".to_string());
    check_keyless.skip_keyring = true;
    check_keyless.simulated = true;
    let keyless_rep = check_access(&check_keyless).await;
    assert!(!keyless_rep.ok);
    assert_eq!(keyless_rep.status, AccessStatus::Unverified);
    assert!(keyless_rep.guardrails_triggered.is_empty());
    assert!(keyless_rep
        .checks
        .iter()
        .any(|c| c.id == "api_credentials" && c.ok));
}

#[tokio::test]
async fn proxy_and_tls_validation_catches_traps_and_symlinks() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Proxy localhost trap detected
    let mut env = BTreeMap::new();
    env.insert(
        "HTTPS_PROXY".to_string(),
        "http://alice:pw@proxy.corp:8080".to_string(),
    );
    let mut check_req = AccessCheckRequest::for_cwd(AccessKind::Proxy, dir.path().to_path_buf());
    check_req.env_override = Some(env);
    let rep = check_access(&check_req).await;
    assert!(!rep.ok);
    assert!(rep
        .guardrails_triggered
        .contains(&"proxy_localhost_trap".to_string()));
    assert!(rep
        .guardrails_triggered
        .contains(&"embedded_url_credentials".to_string()));
    assert!(!serde_json::to_string(&rep).unwrap().contains("alice:pw"));

    // 2. set proxy refuses SSRF metadata proxy host
    let mut set_ssrf =
        AccessSetRequest::dry_run(AccessKind::Proxy, "proxy", dir.path().to_path_buf());
    set_ssrf.https_proxy = Some("http://169.254.169.254:8080".to_string());
    set_ssrf.no_proxy = Some("127.0.0.1,localhost".to_string());
    set_ssrf.env_override = Some(BTreeMap::new());
    let ssrf_rep = set_access(&set_ssrf).await;
    assert!(!ssrf_rep.ok);
    assert!(ssrf_rep
        .guardrails_triggered
        .contains(&"ssrf_metadata_blocked".to_string()));

    // 3. set proxy refuses symlinked CA cert file
    #[cfg(unix)]
    {
        let ca_real = dir.path().join("ca.pem");
        std::fs::write(
            &ca_real,
            "-----BEGIN CERTIFICATE-----\ntest\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        let ca_link = dir.path().join("ca_link.pem");
        std::os::unix::fs::symlink(&ca_real, &ca_link).unwrap();
        let mut set_ca =
            AccessSetRequest::dry_run(AccessKind::Proxy, "proxy", dir.path().to_path_buf());
        set_ca.ssl_cert_file = Some(ca_link.display().to_string());
        set_ca.env_override = Some(BTreeMap::new());
        let ca_rep = set_access(&set_ca).await;
        assert!(!ca_rep.ok);
        assert!(ca_rep
            .guardrails_triggered
            .contains(&"symlink_ca_cert_blocked".to_string()));
    }

    // 4. Valid proxy + NO_PROXY + regular CA cert passes and emits export lines
    let ca_file = dir.path().join("valid-ca.pem");
    std::fs::write(&ca_file, "CERT").unwrap();
    let mut set_ok =
        AccessSetRequest::dry_run(AccessKind::Proxy, "proxy", dir.path().to_path_buf());
    set_ok.https_proxy = Some("http://proxy.corp:8080".to_string());
    set_ok.no_proxy = Some("127.0.0.1,localhost,::1".to_string());
    set_ok.ssl_cert_file = Some(ca_file.display().to_string());
    set_ok.env_override = Some(BTreeMap::new());
    let ok_rep = set_access(&set_ok).await;
    assert!(ok_rep.ok);
    assert_eq!(ok_rep.status, AccessStatus::DryRunPlanned);
    assert!(ok_rep
        .remediation
        .iter()
        .any(|r| r.contains("export HTTPS_PROXY=\"http://proxy.corp:8080")));

    // 5. `set proxy --apply` must NOT report Applied or ok=true because a subprocess cannot
    //    persist environment variables into the parent shell (`Unapplied`, `persisted: false`).
    set_ok.apply = true;
    let apply_proxy_rep = set_access(&set_ok).await;
    assert!(
        !apply_proxy_rep.ok,
        "unbacked proxy apply must not claim ok=true: {apply_proxy_rep:?}"
    );
    assert_eq!(apply_proxy_rep.status, AccessStatus::Unapplied);
    assert_eq!(apply_proxy_rep.details["applied"], serde_json::json!(false));
    assert_eq!(
        apply_proxy_rep.details["persisted"],
        serde_json::json!(false)
    );
    assert!(apply_proxy_rep
        .remediation
        .iter()
        .any(|r| r.contains("export HTTPS_PROXY=\"http://proxy.corp:8080")));
}

#[tokio::test]
async fn folder_set_preserves_toml_and_trust_and_blocks_escapes_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    let cfg = dir.path().join("selfware.toml");
    let initial_toml = r#"endpoint = "http://127.0.0.1:8787/v1"
model = "unsloth/functiongemma-270m-it"
context_length = 32768
max_tokens = 4096

[agent]
max_iterations = 42

[safety]
allowed_paths = ["./**"]
protected_branches = ["main", "release"]
strict_permissions = true
"#;
    std::fs::write(&cfg, initial_toml).unwrap();
    add_trusted_config_to(&trust_file, &cfg).unwrap();
    assert_eq!(
        inspect_config_trust_in(&trust_file, &cfg),
        TrustState::Trusted
    );

    let safe_repo = dir.path().join("datasets");
    std::fs::create_dir_all(&safe_repo).unwrap();

    // 1. Dry-run does not modify config
    let mut dry_req = AccessSetRequest::dry_run(
        AccessKind::Folder,
        safe_repo.display().to_string(),
        dir.path().to_path_buf(),
    );
    dry_req.config_path = Some(cfg.clone());
    dry_req.trust_file_override = Some(trust_file.clone());
    let dry_rep = set_access(&dry_req).await;
    assert!(dry_rep.ok);
    assert_eq!(dry_rep.status, AccessStatus::DryRunPlanned);
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), initial_toml);

    // 2. --apply updates only [safety].allowed_paths, preserves other keys, and re-trusts
    dry_req.apply = true;
    let apply_rep = set_access(&dry_req).await;
    assert!(apply_rep.ok, "apply failed: {:?}", apply_rep);
    assert_eq!(apply_rep.status, AccessStatus::Applied);
    assert_eq!(apply_rep.details["retrusted"], serde_json::json!(true));
    assert_eq!(
        inspect_config_trust_in(&trust_file, &cfg),
        TrustState::Trusted
    );

    let updated_raw = std::fs::read_to_string(&cfg).unwrap();
    let updated_val: toml::Value = toml::from_str(&updated_raw).unwrap();
    assert_eq!(
        updated_val["agent"]["max_iterations"].as_integer(),
        Some(42)
    );
    assert_eq!(
        updated_val["safety"]["strict_permissions"].as_bool(),
        Some(true)
    );
    let canon_repo = std::fs::canonicalize(&safe_repo).unwrap();
    let expected_glob = format!("{}/**", canon_repo.display());
    let allowed = updated_val["safety"]["allowed_paths"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>();
    assert!(allowed.contains(&"./**"));
    assert!(allowed.contains(&expected_glob.as_str()));

    // 3. Refuse blanket wildcards, denied paths, and system paths
    for bad in [
        "/**",
        "~/**",
        "/*",
        "*",
        "/etc",
        "~/.ssh",
        ".env",
        ".git/hooks",
        ".selfware/KILLSWITCH",
    ] {
        let mut bad_req =
            AccessSetRequest::dry_run(AccessKind::Folder, bad, dir.path().to_path_buf());
        bad_req.apply = true;
        bad_req.config_path = Some(cfg.clone());
        bad_req.trust_file_override = Some(trust_file.clone());
        let bad_rep = set_access(&bad_req).await;
        assert!(!bad_rep.ok, "expected `{bad}` to be refused");
        assert_eq!(bad_rep.status, AccessStatus::BlockedByGuardrail);
    }

    // 4. Refuse symlink escape into /etc or .ssh
    #[cfg(unix)]
    {
        let escape_link = dir.path().join("innocent_dir");
        std::os::unix::fs::symlink("/etc", &escape_link).unwrap();
        let mut esc_req = AccessSetRequest::dry_run(
            AccessKind::Folder,
            escape_link.display().to_string(),
            dir.path().to_path_buf(),
        );
        esc_req.apply = true;
        esc_req.config_path = Some(cfg.clone());
        esc_req.trust_file_override = Some(trust_file.clone());
        let esc_rep = set_access(&esc_req).await;
        assert!(!esc_rep.ok);
        assert_eq!(esc_rep.status, AccessStatus::BlockedByGuardrail);
        assert!(esc_rep
            .guardrails_triggered
            .contains(&"symlink_escape_blocked".to_string()));
    }

    // 5. Refuse removing built-in default_denied_paths from denied_paths
    let mut rm_denied =
        AccessSetRequest::dry_run(AccessKind::Folder, "**/.env", dir.path().to_path_buf());
    rm_denied.list = FolderListTarget::Denied;
    rm_denied.folder_action = FolderAction::Remove;
    rm_denied.apply = true;
    rm_denied.config_path = Some(cfg.clone());
    let rm_rep = set_access(&rm_denied).await;
    assert!(!rm_rep.ok);
    assert!(rm_rep
        .guardrails_triggered
        .contains(&"default_denied_path_immutable".to_string()));
}

#[tokio::test]
async fn trust_check_and_set_cover_add_stale_and_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();

    // Untrusted initially
    let mut chk = AccessCheckRequest::for_cwd(AccessKind::Trust, dir.path().to_path_buf());
    chk.config_path = Some(cfg.clone());
    chk.trust_file_override = Some(trust_file.clone());
    let rep = check_access(&chk).await;
    assert!(!rep.ok);
    assert_eq!(rep.status, AccessStatus::Untrusted);

    // Apply trust
    let mut set_t = AccessSetRequest::dry_run(
        AccessKind::Trust,
        cfg.display().to_string(),
        dir.path().to_path_buf(),
    );
    set_t.apply = true;
    set_t.config_path = Some(cfg.clone());
    set_t.trust_file_override = Some(trust_file.clone());
    assert!(set_access(&set_t).await.ok);
    assert!(check_access(&chk).await.ok);

    // Modify -> StaleTrust
    std::fs::write(&cfg, "endpoint = \"https://example.com/v1\"\n").unwrap();
    let stale = check_access(&chk).await;
    assert!(!stale.ok);
    assert_eq!(stale.status, AccessStatus::StaleTrust);

    // Revoke trust
    set_t.revoke_trust = true;
    let rev = set_access(&set_t).await;
    assert!(rev.ok);
    assert_eq!(check_access(&chk).await.status, AccessStatus::Untrusted);
}

#[tokio::test]
async fn device_permissions_mode_repair_and_os_tcc_immutable_and_consent() {
    let dir = tempfile::tempdir().unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    std::fs::create_dir_all(trust_file.parent().unwrap()).unwrap();
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "api_key = \"sk-1234567890abcdef123456\"\n").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).unwrap();

        let mut chk = AccessCheckRequest::for_cwd(AccessKind::Device, dir.path().to_path_buf());
        chk.config_path = Some(cfg.clone());
        chk.trust_file_override = Some(trust_file.clone());
        chk.home_override = Some(dir.path().to_path_buf());
        chk.tmp_dir_override = Some(dir.path().to_path_buf());
        chk.skip_adb = true;
        let rep = check_access(&chk).await;
        assert!(!rep.ok);
        assert!(rep
            .guardrails_triggered
            .contains(&"insecure_file_permissions".to_string()));

        // Repair mode via set device --apply
        let mut fix = AccessSetRequest::dry_run(
            AccessKind::Device,
            cfg.display().to_string(),
            dir.path().to_path_buf(),
        );
        fix.apply = true;
        let fix_rep = set_access(&fix).await;
        assert!(fix_rep.ok);
        let new_mode = std::fs::symlink_metadata(&cfg)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(new_mode, 0o600);
    }

    // Refuse OS TCC mutation
    let mut tcc_req = AccessSetRequest::dry_run(
        AccessKind::Device,
        "macos_tcc_accessibility",
        dir.path().to_path_buf(),
    );
    tcc_req.apply = true;
    let tcc_rep = set_access(&tcc_req).await;
    assert!(!tcc_rep.ok);
    assert_eq!(tcc_rep.status, AccessStatus::OsLocked);
    assert!(tcc_rep
        .guardrails_triggered
        .contains(&"os_tcc_immutable".to_string()));

    // Foreground-only & sensitive consent
    let mut fg_bg = AccessSetRequest::dry_run(
        AccessKind::Device,
        "camera_optical",
        dir.path().to_path_buf(),
    );
    fg_bg.app_in_foreground = false;
    fg_bg.user_confirmed = true;
    let bg_rep = set_access(&fg_bg).await;
    assert!(!bg_rep.ok);
    assert!(bg_rep
        .guardrails_triggered
        .contains(&"foreground_consent_violation".to_string()));

    fg_bg.app_in_foreground = true;
    fg_bg.user_confirmed = false;
    let unconfirmed_rep = set_access(&fg_bg).await;
    assert!(!unconfirmed_rep.ok);
    assert!(unconfirmed_rep
        .guardrails_triggered
        .contains(&"sensitive_consent_unconfirmed".to_string()));

    fg_bg.user_confirmed = true;
    fg_bg.apply = true;
    assert!(set_access(&fg_bg).await.ok);
}

#[tokio::test]
async fn tools_and_guardrails_parity_for_access_check_and_access_set() {
    let registry = ToolRegistry::new();
    assert!(registry.get("access_check").is_some());
    assert!(registry.get("access_set").is_some());

    assert!(validate_functiongemma_desktop_tool_call("access_check", "{}").is_allowed());
    assert!(validate_functiongemma_cross_device_tool_call("access_set", "{}").is_allowed());
    assert!(validate_functiongemma_desktop_tool_call(
        "access_set",
        r#"{"kind":"folder","target":"~/.ssh"}"#
    )
    .is_blocked());
    assert!(validate_functiongemma_desktop_tool_call(
        "access_set",
        r#"{"kind":"device","target":"tccutil_reset"}"#
    )
    .is_blocked());

    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();
    let sub = dir.path().join("repo");
    std::fs::create_dir_all(&sub).unwrap();

    let check_tool = AccessCheckTool::new();
    let set_tool = AccessSetTool::new();
    let res: AccessReport = serde_json::from_value(
        workspace_root::scope(
            workspace_root::WorkspaceRoot::fixed(dir.path()),
            check_tool.execute(serde_json::json!({ "kind": "endpoint" })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(!res.ok);
    assert_eq!(res.status, AccessStatus::Unverified);
    assert!(res.guardrails_triggered.is_empty());

    let folder_res: AccessReport = serde_json::from_value(
        workspace_root::scope(
            workspace_root::WorkspaceRoot::fixed(dir.path()),
            check_tool.execute(serde_json::json!({ "kind": "folder", "path": "repo" })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(folder_res.ok, "{folder_res:?}");
    assert_eq!(folder_res.status, AccessStatus::Ok);
    assert!(folder_res.guardrails_triggered.is_empty());

    let set_res: AccessReport = serde_json::from_value(
        workspace_root::scope(
            workspace_root::WorkspaceRoot::fixed(dir.path()),
            set_tool.execute(serde_json::json!({
                "kind": "folder",
                "target": "repo",
                "apply": false
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(set_res.ok);
    assert_eq!(set_res.status, AccessStatus::DryRunPlanned);

    // SafetyChecker::check_tool_call allows valid access_check / access_set and blocks unsafe ones
    let checker = selfware::SafetyChecker::new(&selfware::config::SafetyConfig::default());
    let mk_call = |name: &str, args: serde_json::Value| selfware::api::types::ToolCall {
        id: "call_1".to_string(),
        call_type: "function".to_string(),
        function: selfware::api::types::ToolFunction {
            name: name.to_string(),
            arguments: args.to_string(),
        },
    };
    assert!(checker
        .check_tool_call(&mk_call(
            "access_check",
            serde_json::json!({"kind": "endpoint", "endpoint": "http://127.0.0.1:8787/v1"})
        ))
        .is_ok());
    assert!(checker
        .check_tool_call(&mk_call(
            "access_check",
            serde_json::json!({"kind": "endpoint", "endpoint": "http://169.254.169.254/latest/meta-data/"})
        ))
        .is_err());
    assert!(checker
        .check_tool_call(&mk_call(
            "access_set",
            serde_json::json!({"kind": "folder", "target": sub.display().to_string(), "apply": false})
        ))
        .is_ok());
    assert!(checker
        .check_tool_call(&mk_call(
            "access_set",
            serde_json::json!({"kind": "folder", "target": "**/.env", "apply": true})
        ))
        .is_err());
}

async fn spawn_mock_http_endpoint(
    status_line: &'static str,
    content_type: &'static str,
    models_body: &'static str,
    health_body: Option<&'static str>,
) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let is_health = first_line.contains("GET /health");
                let (st, ct, body) = if is_health {
                    if let Some(hb) = health_body {
                        ("200 OK", "application/json", hb)
                    } else {
                        ("404 Not Found", "application/json", "{}")
                    }
                } else {
                    (status_line, content_type, models_body)
                };
                let resp = format!(
                    "HTTP/1.1 {st}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn live_endpoint_check_fails_on_non_healthy_failure_classes_and_surfaces_remediation() {
    let dir = tempfile::tempdir().unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "model = \"expected-model\"\n").unwrap();
    add_trusted_config_to(&trust_file, &cfg).unwrap();

    let cases = [
        (
            "401 Unauthorized",
            "application/json",
            r#"{"error":"unauthorized"}"#,
            None,
            AccessStatus::NeedsSetup,
            "AuthUnauthorized",
        ),
        (
            "404 Not Found",
            "application/json",
            r#"{"error":"not found"}"#,
            None,
            AccessStatus::Misconfigured,
            "MissingV1Path404",
        ),
        (
            "502 Bad Gateway",
            "application/json",
            r#"{"error":"bad gateway"}"#,
            None,
            AccessStatus::Misconfigured,
            "TunnelBadGateway5xx",
        ),
        (
            "200 OK",
            "text/html",
            "<html><body>Login required</body></html>",
            None,
            AccessStatus::Misconfigured,
            "HtmlInterstitial",
        ),
        (
            "200 OK",
            "application/json",
            r#"{"is_stub":true,"neural_inference":false,"data":[{"id":"expected-model"}]}"#,
            None,
            AccessStatus::Misconfigured,
            "StubNotNeural",
        ),
        (
            "200 OK",
            "application/json",
            r#"{"data":[{"id":"different-model","owned_by":"selfware-rust-native"}]}"#,
            Some(
                r#"{"status":"ok","model":"different-model","engine":"selfware-rust-native","neural_inference":true}"#,
            ),
            AccessStatus::Misconfigured,
            "ModelMismatch",
        ),
    ];

    for (status_line, ct, body, health, expected_status, expected_class) in cases {
        let ep = spawn_mock_http_endpoint(status_line, ct, body, health).await;
        let mut req = AccessCheckRequest::for_cwd(AccessKind::Endpoint, dir.path().to_path_buf());
        req.endpoint = Some(ep);
        req.config_path = Some(cfg.clone());
        req.trust_file_override = Some(trust_file.clone());
        req.allow_network = true;
        req.skip_keyring = true;
        let rep = check_access(&req).await;
        assert!(
            !rep.ok,
            "non-healthy endpoint `{expected_class}` must return ok=false: {rep:?}"
        );
        assert_eq!(rep.status, expected_status, "case {expected_class}");
        assert!(
            !rep.remediation.is_empty(),
            "non-healthy endpoint `{expected_class}` must surface diag.remediation: {rep:?}"
        );
        assert_eq!(
            rep.details["live_diagnostic"]["failure_class"].as_str(),
            Some(expected_class)
        );
    }

    // Healthy local endpoint returns ok: true
    let healthy_ep = spawn_mock_http_endpoint(
        "200 OK",
        "application/json",
        r#"{"data":[{"id":"expected-model","owned_by":"selfware-rust-native"}]}"#,
        Some(r#"{"status":"ok","model":"expected-model","engine":"selfware-rust-native","neural_inference":true}"#),
    )
    .await;
    let mut ok_req = AccessCheckRequest::for_cwd(AccessKind::Endpoint, dir.path().to_path_buf());
    ok_req.endpoint = Some(healthy_ep);
    ok_req.config_path = Some(cfg);
    ok_req.trust_file_override = Some(trust_file);
    ok_req.allow_network = true;
    ok_req.skip_keyring = true;
    let ok_rep = check_access(&ok_req).await;
    assert!(ok_rep.ok, "healthy endpoint should pass: {ok_rep:?}");
    assert_eq!(ok_rep.status, AccessStatus::Ok);
}

#[tokio::test]
async fn untrusted_config_resets_allowed_paths_in_check_folder() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    let cfg = repo.join("selfware.toml");
    std::fs::write(
        &cfg,
        format!(
            "endpoint = \"http://127.0.0.1:8787/v1\"\n[safety]\nallowed_paths = [\"{}/**\"]\n",
            outside.display()
        ),
    )
    .unwrap();

    let mut req = AccessCheckRequest::for_cwd(AccessKind::Folder, repo.clone());
    req.path = Some(outside.display().to_string());
    req.trust_file_override = Some(trust_file.clone());
    let rep = check_access(&req).await;
    assert!(
        !rep.ok,
        "untrusted config must NOT authorize external allowed_paths: {rep:?}"
    );
    assert_eq!(rep.status, AccessStatus::Untrusted);
    assert_eq!(
        rep.details["covered_by_allowed_paths"],
        serde_json::json!(false)
    );
    assert_eq!(rep.details["untrusted_reset"], serde_json::json!(true));

    // Inside default ./ still passes
    let mut inner_req = AccessCheckRequest::for_cwd(AccessKind::Folder, repo);
    inner_req.path = Some(".".to_string());
    inner_req.trust_file_override = Some(trust_file);
    let inner_rep = check_access(&inner_req).await;
    assert!(inner_rep.ok);
}

#[tokio::test]
async fn folder_add_remove_round_trip_and_noop_remove_honesty() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let other_dir = dir.path().join("other_dir");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();

    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");
    let cfg = repo.join("selfware.toml");
    std::fs::write(
        &cfg,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"unsloth/functiongemma-270m-it\"\ncontext_length = 32768\nmax_tokens = 4096\n[safety]\nallowed_paths = [\"./**\"]\n",
    )
    .unwrap();
    add_trusted_config_to(&trust_file, &cfg).unwrap();

    // 1. Add other_dir (without /**)
    let mut add_req = AccessSetRequest::dry_run(
        AccessKind::Folder,
        other_dir.display().to_string(),
        repo.clone(),
    );
    add_req.apply = true;
    add_req.config_path = Some(cfg.clone());
    add_req.trust_file_override = Some(trust_file.clone());
    let add_rep = set_access(&add_req).await;
    assert!(add_rep.ok, "add failed: {add_rep:?}");
    assert_eq!(add_rep.status, AccessStatus::Applied);
    assert_eq!(add_rep.details["persisted"], serde_json::json!(true));

    // 2. Remove other_dir (without /**) -> removes <resolved_base>/** and re-trusts
    let mut rm_req = add_req.clone();
    rm_req.folder_action = FolderAction::Remove;
    let rm_rep = set_access(&rm_req).await;
    assert!(rm_rep.ok, "remove failed: {rm_rep:?}");
    assert_eq!(rm_rep.status, AccessStatus::Applied);
    assert_eq!(rm_rep.details["persisted"], serde_json::json!(true));
    assert_eq!(rm_rep.details["retrusted"], serde_json::json!(true));
    let updated_toml: toml::Value =
        toml::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    let allowed: Vec<&str> = updated_toml["safety"]["allowed_paths"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(allowed, vec!["./**"]);

    // 3. Second remove (no matching entry) -> honest non-mutating failure
    let bytes_before = std::fs::read(&cfg).unwrap();
    let rm_again = set_access(&rm_req).await;
    assert!(!rm_again.ok);
    assert_eq!(rm_again.status, AccessStatus::NeedsSetup);
    assert_eq!(rm_again.details["persisted"], serde_json::json!(false));
    assert!(rm_again.action_taken.contains("No matching entry found"));
    assert_eq!(std::fs::read(&cfg).unwrap(), bytes_before);
}

#[tokio::test]
async fn ipv6_unspecified_and_percent_traversal_and_killswitch_wildcard_guards() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(
        &cfg,
        "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"unsloth/functiongemma-270m-it\"\ncontext_length = 32768\nmax_tokens = 4096\n",
    )
    .unwrap();

    // IPv4/IPv6 local endpoints pass URL/credential validation without triggering SSRF
    // guardrails (while unprobed reachability stays Unverified); [::ffff:127.0.0.1]
    // remains SSRF-blocked.
    for local_ep in [
        "http://127.0.0.1:8787/v1",
        "http://0.0.0.0:8787/v1",
        "http://[::1]:8787/v1",
        "http://[::]:8787/v1",
    ] {
        let mut req = AccessCheckRequest::for_cwd(AccessKind::Endpoint, dir.path().to_path_buf());
        req.endpoint = Some(local_ep.to_string());
        req.config_path = Some(cfg.clone());
        req.skip_keyring = true;
        let rep = check_access(&req).await;
        assert!(
            !rep.ok,
            "expected `{local_ep}` without live probe to be unverified: {rep:?}"
        );
        assert_eq!(rep.status, AccessStatus::Unverified);
        assert!(rep.guardrails_triggered.is_empty());
        assert!(rep.checks.iter().any(|c| c.id == "endpoint_url" && c.ok));
        assert_eq!(rep.details["is_local_endpoint"], serde_json::json!(true));
    }

    let mut mapped_req =
        AccessCheckRequest::for_cwd(AccessKind::Endpoint, dir.path().to_path_buf());
    mapped_req.endpoint = Some("http://[::ffff:127.0.0.1]:8787/v1".to_string());
    mapped_req.config_path = Some(cfg.clone());
    mapped_req.skip_keyring = true;
    let mapped_rep = check_access(&mapped_req).await;
    assert!(!mapped_rep.ok);
    assert!(mapped_rep
        .guardrails_triggered
        .contains(&"ssrf_metadata_blocked".to_string()));

    // Percent-encoded traversal blocked
    for bad in ["%2e./etc", "safe/%2e./etc", "%2e."] {
        let mut req = AccessSetRequest::dry_run(AccessKind::Folder, bad, dir.path().to_path_buf());
        req.apply = true;
        req.config_path = Some(cfg.clone());
        let rep = set_access(&req).await;
        assert!(!rep.ok, "expected `{bad}` to be refused");
        assert_eq!(rep.status, AccessStatus::BlockedByGuardrail);
    }

    // Wildcard overlap against default_denied_paths() blocked
    for bad_denied in ["**/.selfware/KILLSWITCH*", "**/.ssh*", "**/.env*"] {
        let mut req =
            AccessSetRequest::dry_run(AccessKind::Folder, bad_denied, dir.path().to_path_buf());
        req.list = FolderListTarget::Denied;
        req.folder_action = FolderAction::Remove;
        req.apply = true;
        req.config_path = Some(cfg.clone());
        let rep = set_access(&req).await;
        assert!(!rep.ok, "expected `{bad_denied}` removal to be refused");
        assert!(rep
            .guardrails_triggered
            .contains(&"default_denied_path_immutable".to_string()));
    }
}

#[tokio::test]
async fn selfware_config_env_home_override_no_proxy_ipv6_and_all_severity() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let proj_cfg = proj.join("selfware.toml");
    std::fs::write(&proj_cfg, "endpoint = \"http://127.0.0.1:1111/v1\"\n").unwrap();
    let custom_cfg = dir.path().join("custom.toml");
    std::fs::write(
        &custom_cfg,
        "endpoint = \"https://custom.example.com/v1\"\n",
    )
    .unwrap();

    // 1. SELFWARE_CONFIG overrides ./selfware.toml in AccessConfigContext::probe_with_env
    let mut env_map = BTreeMap::new();
    env_map.insert(
        "SELFWARE_CONFIG".to_string(),
        custom_cfg.display().to_string(),
    );
    let ctx =
        AccessConfigContext::probe_with_env(None, &proj, None, Some(dir.path()), Some(&env_map));
    assert_eq!(ctx.config_path, custom_cfg);
    assert_eq!(
        ctx.endpoint.as_deref(),
        Some("https://custom.example.com/v1")
    );
    // home_override derives trust_file_path when trust_file_override is None
    assert_eq!(
        ctx.trust_file_path,
        Some(dir.path().join(".selfware").join("trusted_repos"))
    );

    // 2. trust check/set respects home_override when trust_file_override is None
    let mut set_t = AccessSetRequest::dry_run(
        AccessKind::Trust,
        custom_cfg.display().to_string(),
        proj.clone(),
    );
    set_t.apply = true;
    set_t.home_override = Some(dir.path().to_path_buf());
    set_t.env_override = Some(env_map.clone());
    assert!(set_access(&set_t).await.ok);
    assert!(dir.path().join(".selfware").join("trusted_repos").is_file());

    let mut chk_t = AccessCheckRequest::for_cwd(AccessKind::Trust, proj.clone());
    chk_t.home_override = Some(dir.path().to_path_buf());
    chk_t.env_override = Some(env_map);
    assert!(check_access(&chk_t).await.ok);

    // 3. NO_PROXY IPv6 loopback check
    let mut proxy_env = BTreeMap::new();
    proxy_env.insert(
        "HTTP_PROXY".to_string(),
        "http://proxy.corp:8080".to_string(),
    );
    proxy_env.insert("NO_PROXY".to_string(), "127.0.0.1,localhost".to_string());

    let mut proxy_v4 = AccessCheckRequest::for_cwd(AccessKind::Proxy, proj.clone());
    proxy_v4.endpoint = Some("http://127.0.0.1:8787/v1".to_string());
    proxy_v4.env_override = Some(proxy_env.clone());
    assert!(check_access(&proxy_v4).await.ok);

    let mut proxy_v6 = AccessCheckRequest::for_cwd(AccessKind::Proxy, proj.clone());
    proxy_v6.endpoint = Some("http://[::1]:8787/v1".to_string());
    proxy_v6.env_override = Some(proxy_env.clone());
    let v6_rep = check_access(&proxy_v6).await;
    assert!(!v6_rep.ok);
    assert!(v6_rep
        .guardrails_triggered
        .contains(&"proxy_localhost_trap".to_string()));

    proxy_env.insert(
        "NO_PROXY".to_string(),
        "127.0.0.1,localhost,::1".to_string(),
    );
    proxy_v6.env_override = Some(proxy_env);
    assert!(check_access(&proxy_v6).await.ok);

    // 4. Device 0o700 mode phrasing does not claim "0700 satisfy <= 0600"
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.path().join("private_tool.sh");
        std::fs::write(&script, "#!/bin/sh\necho ok\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut dev_req = AccessCheckRequest::for_cwd(AccessKind::Device, dir.path().to_path_buf());
        dev_req.path = Some(script.display().to_string());
        dev_req.home_override = Some(dir.path().to_path_buf());
        dev_req.tmp_dir_override = Some(dir.path().to_path_buf());
        dev_req.skip_adb = true;
        let dev_rep = check_access(&dev_req).await;
        let target_check = dev_rep
            .checks
            .iter()
            .find(|c| c.id == "target_mode")
            .unwrap();
        assert!(target_check.ok);
        assert!(
            !target_check.summary.contains("0700 satisfy <= 0600"),
            "misleading 0700 phrasing should be fixed: {}",
            target_check.summary
        );
    }

    // 5. AccessKind::All prioritizes BlockedByGuardrail over NeedsSetup
    let mut all_req = AccessCheckRequest::for_cwd(AccessKind::All, proj);
    all_req.endpoint = Some("https://api.example.com/v1".to_string()); // NeedsSetup (missing key)
    all_req.path = Some("/etc".to_string()); // BlockedByGuardrail
    all_req.home_override = Some(dir.path().to_path_buf());
    all_req.tmp_dir_override = Some(dir.path().to_path_buf());
    all_req.skip_adb = true;
    all_req.skip_keyring = true;
    all_req.env_override = Some(BTreeMap::new());
    let all_rep = check_access(&all_req).await;
    assert!(!all_rep.ok);
    assert_eq!(all_rep.status, AccessStatus::BlockedByGuardrail);
}

#[tokio::test]
async fn simulated_and_unbacked_access_set_never_report_applied_across_all_domains() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("selfware.toml");
    let orig_toml = "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"unsloth/functiongemma-270m-it\"\ncontext_length = 32768\nmax_tokens = 4096\n";
    std::fs::write(&cfg, orig_toml).unwrap();
    let sub = dir.path().join("extra_repo");
    std::fs::create_dir_all(&sub).unwrap();
    let trust_file = dir.path().join("dot_selfware").join("trusted_repos");

    // 1. Simulated Trust --apply -> SimulatedNoOp, trusted_repos untouched
    let mut sim_trust = AccessSetRequest::dry_run(
        AccessKind::Trust,
        cfg.display().to_string(),
        dir.path().to_path_buf(),
    );
    sim_trust.apply = true;
    sim_trust.simulated = true;
    sim_trust.trust_file_override = Some(trust_file.clone());
    let rep_trust = set_access(&sim_trust).await;
    assert!(!rep_trust.ok);
    assert_eq!(rep_trust.status, AccessStatus::SimulatedNoOp);
    assert_eq!(rep_trust.details["applied"], serde_json::json!(false));
    assert_eq!(rep_trust.details["persisted"], serde_json::json!(false));
    assert!(!trust_file.exists());

    // 2. Simulated Folder --apply -> SimulatedNoOp, selfware.toml untouched on disk
    let mut sim_folder = AccessSetRequest::dry_run(
        AccessKind::Folder,
        sub.display().to_string(),
        dir.path().to_path_buf(),
    );
    sim_folder.apply = true;
    sim_folder.simulated = true;
    sim_folder.config_path = Some(cfg.clone());
    sim_folder.trust_file_override = Some(trust_file.clone());
    let rep_folder = set_access(&sim_folder).await;
    assert!(!rep_folder.ok);
    assert_eq!(rep_folder.status, AccessStatus::SimulatedNoOp);
    assert_eq!(rep_folder.details["applied"], serde_json::json!(false));
    assert_eq!(rep_folder.details["persisted"], serde_json::json!(false));
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), orig_toml);

    // 3. Simulated Device --apply -> SimulatedNoOp
    let mut sim_dev = AccessSetRequest::dry_run(
        AccessKind::Device,
        cfg.display().to_string(),
        dir.path().to_path_buf(),
    );
    sim_dev.apply = true;
    sim_dev.simulated = true;
    let rep_dev = set_access(&sim_dev).await;
    assert!(!rep_dev.ok);
    assert_eq!(rep_dev.status, AccessStatus::SimulatedNoOp);
    assert_eq!(rep_dev.details["applied"], serde_json::json!(false));
    assert_eq!(rep_dev.details["persisted"], serde_json::json!(false));

    // 4. Simulated Proxy --apply -> SimulatedNoOp (nothing written); unbacked/unwritable Proxy -> Unapplied;
    //    live writable Proxy --apply genuinely persists `.selfware/proxy_env.json` on disk (`0600`),
    //    even on Linux/Ubuntu hosts whose inherited environment defines a symlinked `SSL_CERT_DIR`.
    #[cfg(unix)]
    let mut inherited_ubuntu_env = BTreeMap::new();
    #[cfg(not(unix))]
    let inherited_ubuntu_env = BTreeMap::new();
    #[cfg(unix)]
    {
        let sys_certs_real = dir.path().join("etc_ssl_certs");
        std::fs::create_dir_all(&sys_certs_real).unwrap();
        let sys_certs_link = dir.path().join("usr_lib_ssl_certs");
        std::os::unix::fs::symlink(&sys_certs_real, &sys_certs_link).unwrap();
        inherited_ubuntu_env.insert(
            "SSL_CERT_DIR".to_string(),
            sys_certs_link.display().to_string(),
        );
    }
    let mut sim_proxy = AccessSetRequest::dry_run(
        AccessKind::Proxy,
        "NO_PROXY".to_string(),
        dir.path().to_path_buf(),
    );
    sim_proxy.env_override = Some(inherited_ubuntu_env.clone());
    sim_proxy.value = Some("127.0.0.1,localhost,::1".to_string());
    sim_proxy.apply = true;
    sim_proxy.simulated = true;
    let sim_proxy_rep = set_access(&sim_proxy).await;
    assert!(!sim_proxy_rep.ok);
    assert_eq!(sim_proxy_rep.status, AccessStatus::SimulatedNoOp);
    assert_eq!(sim_proxy_rep.details["applied"], serde_json::json!(false));
    assert_eq!(sim_proxy_rep.details["persisted"], serde_json::json!(false));
    assert!(!dir.path().join(".selfware/proxy_env.json").exists());

    let mut unbacked_proxy = AccessSetRequest::dry_run(
        AccessKind::Proxy,
        "NO_PROXY".to_string(),
        dir.path().join("missing_parent_dir"),
    );
    unbacked_proxy.env_override = Some(inherited_ubuntu_env);
    unbacked_proxy.config_path = Some(dir.path().join("missing_parent_dir").join("selfware.toml"));
    unbacked_proxy.value = Some("127.0.0.1,localhost,::1".to_string());
    unbacked_proxy.apply = true;
    let unbacked_rep = set_access(&unbacked_proxy).await;
    assert!(!unbacked_rep.ok);
    assert_eq!(unbacked_rep.status, AccessStatus::Unapplied);
    assert_eq!(unbacked_rep.details["applied"], serde_json::json!(false));
    assert_eq!(unbacked_rep.details["persisted"], serde_json::json!(false));

    let set_tool = AccessSetTool::new();
    let proxy_tool_rep: AccessReport = serde_json::from_value(
        workspace_root::scope(
            workspace_root::WorkspaceRoot::fixed(dir.path()),
            set_tool.execute(serde_json::json!({
                "kind": "proxy",
                "target": "NO_PROXY",
                "value": "127.0.0.1,localhost,::1",
                "apply": true
            })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(proxy_tool_rep.ok);
    assert_eq!(proxy_tool_rep.status, AccessStatus::Applied);
    assert_eq!(proxy_tool_rep.details["applied"], serde_json::json!(true));
    assert_eq!(proxy_tool_rep.details["persisted"], serde_json::json!(true));
    let saved_proxy = dir.path().join(".selfware/proxy_env.json");
    assert!(saved_proxy.is_file());
    let saved_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&saved_proxy).unwrap()).unwrap();
    assert_eq!(
        saved_json["env"]["NO_PROXY"],
        serde_json::json!("127.0.0.1,localhost,::1")
    );
}

#[tokio::test]
async fn device_check_with_skip_adb_reports_unverified_while_host_checks_pass() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let selfware_dir = home.join(".selfware");
    let boot_dir = dir.path().join("boot");
    std::fs::create_dir_all(&selfware_dir).unwrap();
    std::fs::create_dir_all(&boot_dir).unwrap();
    let cfg = dir.path().join("selfware.toml");
    std::fs::write(&cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&selfware_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&boot_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let mut req = AccessCheckRequest::for_cwd(AccessKind::Device, dir.path().to_path_buf());
    req.config_path = Some(cfg);
    req.home_override = Some(home);
    req.trust_file_override = Some(selfware_dir.join("trusted_repos"));
    req.boot_dir_override = Some(boot_dir);
    req.tmp_dir_override = Some(dir.path().to_path_buf());
    req.skip_adb = true;

    let rep = check_access(&req).await;
    assert!(
        !rep.ok,
        "--skip-adb must report ok=false when ADB connectivity was not verified: {rep:?}"
    );
    assert_eq!(rep.status, AccessStatus::Unverified);
    assert!(rep.guardrails_triggered.is_empty());
    assert_eq!(rep.details["adb"]["skipped"], serde_json::json!(true));
    assert_eq!(rep.details["adb"]["verified"], serde_json::json!(false));

    let adb_check = rep
        .checks
        .iter()
        .find(|c| c.id == "adb_device")
        .expect("adb_device sub-check must be emitted when skip_adb=true");
    assert!(!adb_check.ok);
    assert_eq!(adb_check.status, AccessStatus::Unverified);
    assert_eq!(
        adb_check.summary,
        "ADB device check skipped (--skip-adb; unverified)."
    );
    assert_eq!(
        adb_check.remediation,
        vec!["Re-run without `--skip-adb` to verify Android ADB connectivity.".to_string()]
    );
    assert!(rep
        .remediation
        .contains(&"Re-run without `--skip-adb` to verify Android ADB connectivity.".to_string()));

    for host_id in [
        "selfware_home_dir_mode",
        "boot_dir",
        "selfware_dir_writable",
    ] {
        let sub = rep
            .checks
            .iter()
            .find(|c| c.id == host_id)
            .unwrap_or_else(|| panic!("missing host sub-check `{host_id}` in {rep:?}"));
        assert!(sub.ok, "host sub-check `{host_id}` should pass: {sub:?}");
        assert_eq!(sub.status, AccessStatus::Ok);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let tcc = rep
            .checks
            .iter()
            .find(|c| c.id == "os_tcc_passive")
            .expect("os_tcc_passive present");
        assert!(tcc.ok);
        assert_eq!(tcc.status, AccessStatus::Ok);
    }
}
