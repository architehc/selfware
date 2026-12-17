use super::*;

fn make_config(allowed: Vec<&str>, denied: Vec<&str>) -> SafetyConfig {
    SafetyConfig {
        allowed_paths: allowed.into_iter().map(|s| s.to_string()).collect(),
        denied_paths: denied.into_iter().map(|s| s.to_string()).collect(),
        protected_branches: vec![],
        require_confirmation: vec![],
        strict_permissions: false,
        permissions: vec![],
        trust_gate_tool_results: true,
    }
}

// ===== lexical_normalize_path tests =====

#[cfg(unix)]
#[test]
fn test_normalize_simple_absolute() {
    let path = lexical_normalize_path(Path::new("/foo/bar/baz"));
    assert_eq!(path, PathBuf::from("/foo/bar/baz"));
}

#[cfg(unix)]
#[test]
fn test_normalize_with_dot() {
    let path = lexical_normalize_path(Path::new("/foo/./bar"));
    assert_eq!(path, PathBuf::from("/foo/bar"));
}

#[cfg(unix)]
#[test]
fn test_normalize_with_dotdot() {
    let path = lexical_normalize_path(Path::new("/foo/bar/../baz"));
    assert_eq!(path, PathBuf::from("/foo/baz"));
}

#[cfg(unix)]
#[test]
fn test_normalize_multiple_dotdot() {
    let path = lexical_normalize_path(Path::new("/foo/bar/baz/../../qux"));
    assert_eq!(path, PathBuf::from("/foo/qux"));
}

#[cfg(unix)]
#[test]
fn test_normalize_dotdot_at_root() {
    // `..` at the root stays at the root: an absolute path stays absolute.
    // Rule 2 note: this asserted `""` (the root itself was popped), which
    // turned `/ws/../../etc/passwd` into the RELATIVE `etc/passwd` —
    // normalize_checkpoint_path then canonicalized it against the process
    // cwd, a different file.
    let path = lexical_normalize_path(Path::new("/foo/../.."));
    assert_eq!(path, PathBuf::from("/"));
    assert_eq!(
        lexical_normalize_path(Path::new("/ws/../../etc/passwd")),
        PathBuf::from("/etc/passwd")
    );
}

/// formal/SafetyBounds.lean S1/S2 on the real normalizer: no `..` survives,
/// `..` never climbs above the root, a leading `..` of a relative path is
/// dropped, and an absolute input stays absolute.
#[cfg(unix)]
#[test]
fn lexical_normalize_path_matches_the_formal_model() {
    for (input, expected) in [
        ("/ws/../../etc/passwd", "/etc/passwd"),
        ("/..", "/"),
        ("/../..", "/"),
        ("/ws/sub/../ok.txt", "/ws/ok.txt"),
        ("../a", "a"),
        ("a/../../b", "b"),
        ("./a/./b/..", "a"),
        ("/a/b/c/../../../..", "/"),
    ] {
        assert_eq!(
            lexical_normalize_path(Path::new(input)),
            PathBuf::from(expected),
            "{input}"
        );
    }
    // Every path of 1..=4 segments over {a, b, .., .}, absolute and
    // relative: the model's invariants hold on the real function.
    let segments = ["a", "b", "..", "."];
    let mut paths: Vec<String> = segments.iter().map(|s| s.to_string()).collect();
    let mut frontier = paths.clone();
    for _ in 1..4 {
        frontier = frontier
            .iter()
            .flat_map(|p| segments.iter().map(move |s| format!("{p}/{s}")))
            .collect();
        paths.extend(frontier.iter().cloned());
    }
    for rel in &paths {
        for input in [rel.clone(), format!("/{rel}")] {
            let out = lexical_normalize_path(Path::new(&input));
            assert!(
                !out.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
                "{input} -> {out:?} keeps a `..`"
            );
            assert_eq!(
                out.is_absolute(),
                input.starts_with('/'),
                "{input} -> {out:?}"
            );
            // Idempotent.
            assert_eq!(lexical_normalize_path(&out), out, "{input}");
        }
    }
}

/// formal/SafetyBounds.lean S3 on the real validator: every built-in
/// `denied_paths` entry refuses a concrete path it matches INSIDE the
/// workspace — containment never re-allows a denied path.
#[cfg(unix)]
#[test]
fn every_default_denied_path_is_refused_inside_the_workspace() {
    let ws = tempfile::tempdir().unwrap();
    let denied = crate::config::default_denied_paths();
    let config = SafetyConfig {
        denied_paths: denied.clone(),
        ..make_config(vec![], vec![])
    };
    let validator = PathValidator::new(&config, ws.path().to_path_buf());
    // Sanity: an ordinary file in the same workspace is allowed.
    assert!(validator
        .validate(&ws.path().join("src/main.rs").to_string_lossy())
        .is_ok());
    for pattern in &denied {
        // A concrete instance of the glob: `**/` dropped, `/**/` and a
        // trailing `/**` given one directory, `*` a filename part.
        let instance = pattern
            .trim_start_matches("**/")
            .replace("/**/", "/x/")
            .replace("/**", "/x")
            .replace('*', "x");
        let path = ws.path().join(&instance);
        assert!(
            validator.validate(&path.to_string_lossy()).is_err(),
            "{pattern}: {instance} inside the workspace must be refused"
        );
    }
}

/// Git reads `core.fsmonitor` / `core.hooksPath` from more than
/// `.git/config`: a submodule's or linked worktree's own git dir, the git
/// dir `.git/commondir` redirects to, and `config.worktree`. The defaults
/// refuse each of them while ordinary repository metadata stays readable.
#[cfg(unix)]
#[test]
fn default_denied_paths_refuse_every_git_dir_config_location() {
    let ws = tempfile::tempdir().unwrap();
    let config = SafetyConfig {
        denied_paths: crate::config::default_denied_paths(),
        ..make_config(vec![], vec![])
    };
    let validator = PathValidator::new(&config, ws.path().to_path_buf());
    for path in [
        ".git/modules/sub/config",
        ".git/modules/sub/hooks/pre-commit",
        ".git/modules/nested/deeper/config",
        ".git/worktrees/wt/config.worktree",
        ".git/worktrees/wt/commondir",
        ".git/commondir",
        ".git/config.worktree",
        "sub/.git/modules/inner/config",
    ] {
        let err = validator.validate(path).expect_err(&format!(
            "{path} is git executable config and must be refused"
        ));
        assert!(
            err.to_string().contains("denied pattern"),
            "{path}: expected a denied-pattern error, got: {err}"
        );
    }
    assert!(
        validator.validate(".git/HEAD").is_err(),
        ".git/HEAD is inside private .git state and must be refused"
    );
    for path in [".gitmodules", ".gitignore", "sub/.gitattributes"] {
        assert!(
            validator.validate(path).is_ok(),
            "{path} is ordinary repository metadata and must stay allowed"
        );
    }
}

/// formal/SafetyBounds.lean S2 on the real validator: a `..` escape out of
/// the workspace is refused, an inner `..` that stays inside is not.
#[cfg(unix)]
#[test]
fn traversal_out_of_the_workspace_is_refused_and_inner_dotdot_is_not() {
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("sub")).unwrap();
    let validator = PathValidator::new(&make_config(vec![], vec![]), ws.path().to_path_buf());
    assert!(validator.validate("../outside.txt").is_err());
    assert!(validator.validate("sub/../../outside.txt").is_err());
    assert!(validator.validate("sub/../ok.txt").is_ok());
}

#[test]
fn test_normalize_relative() {
    let path = lexical_normalize_path(Path::new("foo/./bar/../baz"));
    assert_eq!(path, PathBuf::from("foo/baz"));
}

// ===== strip_unc_prefix tests =====

#[test]
fn test_strip_unc_prefix_normal_path() {
    assert_eq!(strip_unc_prefix("/foo/bar"), "/foo/bar");
}

#[test]
fn test_strip_unc_prefix_empty() {
    assert_eq!(strip_unc_prefix(""), "");
}

// ===== is_path_in_allowed_list tests =====

#[test]
fn test_allowed_list_empty() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Empty allowed list => nothing matches
    assert!(!validator
        .is_path_in_allowed_list("/some/path", "/some/path")
        .unwrap());
}

#[test]
fn test_allowed_list_absolute_glob() {
    let config = make_config(vec!["/tmp/**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    assert!(validator
        .is_path_in_allowed_list("/tmp/foo/bar", "/tmp/foo/bar")
        .unwrap());
    assert!(!validator
        .is_path_in_allowed_list("/etc/passwd", "/etc/passwd")
        .unwrap());
}

#[test]
fn test_allowed_list_relative_glob() {
    let config = make_config(vec!["./**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let cwd_str = cwd.to_string_lossy();
    let validator = PathValidator::new(&config, cwd.clone());
    let test_path = format!("{}/src/main.rs", cwd_str);
    assert!(validator
        .is_path_in_allowed_list(&test_path, "./src/main.rs")
        .unwrap());
}

// ===== validate tests =====

#[test]
fn test_validate_denied_env_file() {
    let config = make_config(vec![], vec!["**/.env"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate(".env");
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("denied pattern"));
}

#[test]
fn test_validate_denied_ssh() {
    let config = make_config(vec![], vec!["**/.ssh/**"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/home/user/.ssh/id_rsa");
    assert!(result.is_err());
}

#[test]
fn test_validate_allowed_path() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd.clone());
    // A path within the working dir with no denied patterns should be OK
    let result = validator.validate("src/main.rs");
    assert!(result.is_ok());
}

#[test]
fn test_validate_denied_secrets_dir() {
    let config = make_config(vec![], vec!["**/secrets/**"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("config/secrets/api_key.txt");
    assert!(result.is_err());
}

#[test]
fn test_validate_path_traversal_detected() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Traversal that goes outside working dir
    let result = validator.validate("../../../../etc/passwd");
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("Path traversal") || err_msg.contains("denied"),
        "Expected traversal or denied error, got: {}",
        err_msg
    );
}

#[test]
fn test_validate_not_in_allowed_list() {
    let config = make_config(vec!["/allowed/**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/not-allowed/file.txt");
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("not in allowed list") || err.contains("Failed to canonicalize"),
        "Expected not-in-allowed-list or canonicalization error, got: {}",
        err
    );
}

#[test]
fn test_validate_env_local_denied() {
    let config = make_config(vec![], vec!["**/.env.local"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate(".env.local");
    assert!(result.is_err());
}

#[test]
fn test_validate_null_byte_rejected() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("safe_path\0/etc/passwd");
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("null bytes"));
}

#[test]
fn test_validate_null_byte_at_end_rejected() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("some/file.txt\0");
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("null bytes"));
}

/// Verify the SELFWARE_TEST_MODE env-var bypass is gone (issue #59).
/// Setting the env var must NOT cause denied paths to be allowed.
#[test]
fn test_no_test_mode_bypass() {
    // SAFETY: This test is single-threaded w.r.t. this env var. We set
    // and remove it within the same test to avoid leaking state.
    unsafe {
        std::env::set_var("SELFWARE_TEST_MODE", "1");
    }

    let config = make_config(vec![], vec!["**/.env"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);

    // Even with SELFWARE_TEST_MODE set, denied paths must still be denied.
    let result = validator.validate(".env");
    assert!(
        result.is_err(),
        "SELFWARE_TEST_MODE must not bypass path validation"
    );
    assert!(
        result.unwrap_err().to_string().contains("denied pattern"),
        "Expected 'denied pattern' error"
    );

    unsafe {
        std::env::remove_var("SELFWARE_TEST_MODE");
    }
}

/// Test that encoding-based path bypasses are blocked.
/// These tests verify defense against path traversal using Unicode homoglyphs.
#[test]
fn test_validate_rejects_fullwidth_dot() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Fullwidth full stop (U+FF0E) looks like a period
    let result = validator.validate("src\u{FF0E}./etc/passwd");
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("Unicode"));
}

#[test]
fn test_validate_rejects_fullwidth_slash() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Fullwidth solidus (U+FF0F) looks like a forward slash
    let result = validator.validate(".\u{FF0F}..\u{FF0F}etc\u{FF0F}passwd");
    assert!(result.is_err());
}

#[test]
fn test_validate_rejects_two_dot_leader() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Two dot leader (U+2025) looks like two periods
    let result = validator.validate("src\u{2025}\u{2025}/etc/passwd");
    assert!(result.is_err());
}

/// Test for path traversal with mixed ASCII and non-ASCII characters
#[test]
fn test_validate_rejects_suspicious_mix() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Mixing dots with non-ASCII characters in a short component
    let result = validator.validate("foo./\u{FF0E}/etc/passwd");
    assert!(result.is_err());
}

/// Test for absolute path access outside workspace
#[test]
fn test_validate_rejects_absolute_system_path() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    // Direct access to system files should be blocked
    let result = validator.validate("/etc/passwd");
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("outside") || err.contains("traversal") || err.contains("system"),
        "Expected outside/traversal/system error, got: {}",
        err
    );
}

#[test]
fn test_validate_rejects_absolute_root() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/");
    assert!(result.is_err());
}

/// Test for dangerous system paths
#[test]
fn test_validate_rejects_etc_passwd() {
    let config = make_config(vec!["./**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/etc/passwd");
    assert!(result.is_err());
    // Path is outside working dir (either "system" or "outside" error)
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("system") || err.contains("outside") || err.contains("allowed"),
        "Expected security error, got: {}",
        err
    );
}

#[test]
fn test_validate_rejects_etc_shadow() {
    let config = make_config(vec!["./**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/etc/shadow");
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("system") || err.contains("outside") || err.contains("allowed"),
        "Expected security error, got: {}",
        err
    );
}

#[test]
fn test_validate_rejects_proc_access() {
    let config = make_config(vec!["./**"], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/proc/self/environ");
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("system") || err.contains("outside") || err.contains("allowed"),
        "Expected security error, got: {}",
        err
    );
}

#[test]
fn test_validate_rejects_ssh_directory() {
    let config = make_config(vec![], vec!["**/.ssh/**"]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);
    let result = validator.validate("/home/user/.ssh/id_rsa");
    assert!(result.is_err());
}

/// Test for double encoding/path normalization bypass attempts
#[test]
fn test_validate_rejects_double_dot_variations() {
    let config = make_config(vec![], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);

    // Classic path traversal
    let result = validator.validate("../../etc/passwd");
    assert!(result.is_err(), "Classic path traversal should be blocked");
}

#[test]
fn test_validate_rejects_sibling_prefix_escape() {
    let base = tempfile::tempdir().unwrap();
    let proj = base.path().join("proj");
    let evil = base.path().join("proj-evil");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&evil).unwrap();
    let secret = evil.join("secret.txt");
    std::fs::write(&secret, b"x").unwrap();

    let config = make_config(vec!["./**"], vec![]);
    let validator = PathValidator::new(&config, proj.clone());

    // A sibling dir sharing only the name PREFIX must be rejected.
    let result = validator.validate(secret.to_str().unwrap());
    assert!(
        result.is_err(),
        "sibling-prefix path must be rejected, got: {:?}",
        result
    );

    // A genuine child of the working dir is still allowed.
    let child = proj.join("ok.txt");
    std::fs::write(&child, b"y").unwrap();
    assert!(
        validator.validate(child.to_str().unwrap()).is_ok(),
        "real child of working dir must be allowed"
    );
}

/// `<path>/**` allow-list patterns must match even when the pattern's
/// parent differs from the canonical form of the input (symlinked or
/// Windows 8.3-short-named parent): the parent is canonicalized before
/// matching. Regression test for the branch that was unreachable inside
/// the no-metacharacters gate.
#[cfg(unix)]
#[test]
fn test_allow_list_globstar_pattern_canonicalizes_symlinked_parent() {
    let real = tempfile::tempdir().unwrap();
    let link_dir = real
        .path()
        .parent()
        .unwrap()
        .join(format!("sw-pv-link-{}", std::process::id()));
    std::os::unix::fs::symlink(real.path(), &link_dir).unwrap();

    let pattern = format!("{}/**", link_dir.display());
    let config = make_config(vec![pattern.as_str()], vec![]);
    let cwd = std::env::current_dir().unwrap();
    let validator = PathValidator::new(&config, cwd);

    // The canonical input lives under the REAL dir; the pattern points at
    // the SYMLINK. Pre-fix this missed; parent canonicalization must line
    // them up.
    let canonical_child = real.path().canonicalize().unwrap().join("file.txt");
    let allowed = validator
        .is_path_in_allowed_list(&canonical_child.to_string_lossy(), "ignored")
        .unwrap();
    let _ = std::fs::remove_dir_all(&link_dir);
    assert!(
        allowed,
        "<symlink>/** must match a canonical child of the real dir"
    );
}

#[test]
fn protected_magic_link_namespace_is_refused_before_canonicalization() {
    let dir = tempfile::tempdir().unwrap();
    let validator = PathValidator::new(&make_config(vec!["/**"], vec![]), dir.path().to_path_buf());
    for path in [
        "/proc/self/cwd",
        "/proc/self/cwd/new.txt",
        "/proc/self/exe",
        "/proc/self/fd/0",
        "/proc/thread-self/cwd",
        "/proc/123/fd/4",
        "../../../../../../proc/self/cwd",
        "/%70roc/self/cwd",
        "/sys/kernel",
        "/dev/fd/0",
    ] {
        assert!(
            matches!(
                validator.validate(path),
                Err(SelfwareError::Safety(
                    SafetyError::PathProtectedSystem { .. }
                ))
            ),
            "must reject protected input before OS-dependent resolution: {path}"
        );
    }
    // A local directory with the same name is ordinary workspace data.
    assert!(validator.validate("proc/self/cwd").is_ok());
}

#[test]
fn missing_path_ancestry_has_a_bounded_resolution_budget() {
    let dir = tempfile::tempdir().unwrap();
    let validator = PathValidator::new(&make_config(vec!["/**"], vec![]), dir.path().to_path_buf());
    let deep = (0..1000)
        .map(|i| format!("missing_{i}"))
        .collect::<Vec<_>>()
        .join("/");
    assert!(matches!(
        validator.validate(&deep),
        Err(SelfwareError::Safety(
            SafetyError::PathCanonicalizationFailed { .. }
        ))
    ));
    assert!(validator.validate("new/nested/module/file.rs").is_ok());
}

// ===== descriptor-level TOCTOU + FIFO tests =====

#[cfg(unix)]
mod fd_checked_io {
    use super::*;
    use std::os::unix::fs::symlink;

    /// `<root>/ws/sub/file.txt` (inside) and `<root>/outside/file.txt`.
    /// Only `ws/**` is allowed.
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathValidator) {
        let root = tempfile::tempdir().unwrap();
        let root_c = root.path().canonicalize().unwrap();
        let ws = root_c.join("ws");
        let outside = root_c.join("outside");
        std::fs::create_dir_all(ws.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(ws.join("sub/file.txt"), "inside").unwrap();
        std::fs::write(outside.join("file.txt"), "SECRET").unwrap();
        let allowed = format!("{}/**", ws.display());
        let validator = PathValidator::new(&make_config(vec![&allowed], vec![]), ws.clone());
        (root, ws, outside, validator)
    }

    /// Replace the intermediate directory `ws/sub` with a symlink to `outside`.
    fn swap_sub_for_symlink(ws: &Path, outside: &Path) {
        std::fs::rename(ws.join("sub"), ws.join("sub_old")).unwrap();
        symlink(outside, ws.join("sub")).unwrap();
    }

    #[test]
    fn open_regular_file_reads_normal_file() {
        let (_root, ws, _outside, v) = setup();
        let mut vf = v
            .open_regular_file(&ws.join("sub/file.txt").to_string_lossy())
            .unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut vf.file, &mut s).unwrap();
        assert_eq!(s, "inside");
    }

    #[test]
    fn open_regular_file_refuses_dir_swapped_after_validation() {
        let (_root, ws, outside, v) = setup();
        let target = ws.join("sub/file.txt");
        // The lexical path passes validation; the swap happens inside the
        // race window, before the descriptor is opened.
        assert!(v.validate(&target.to_string_lossy()).is_ok());
        let (ws2, out2) = (ws.clone(), outside.clone());
        set_after_lexical_validate_hook(Box::new(move || swap_sub_for_symlink(&ws2, &out2)));
        let err = v
            .open_regular_file(&target.to_string_lossy())
            .expect_err("descriptor resolved outside the allowed root must be refused");
        assert!(
            err.to_string().contains("not in allowed list"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn open_parent_dir_refuses_dir_swapped_after_validation() {
        let (_root, ws, outside, v) = setup();
        let target = ws.join("sub/new.txt");
        let (ws2, out2) = (ws.clone(), outside.clone());
        set_after_lexical_validate_hook(Box::new(move || swap_sub_for_symlink(&ws2, &out2)));
        assert!(v.open_parent_dir(&target.to_string_lossy(), true).is_err());
        assert!(!outside.join("new.txt").exists());
    }

    #[test]
    fn open_parent_dir_refuses_before_creating_under_swapped_ancestor() {
        let (_root, ws, outside, v) = setup();
        let target = ws.join("sub/deep/er/new.txt");
        let (ws2, out2) = (ws.clone(), outside.clone());
        set_after_lexical_validate_hook(Box::new(move || swap_sub_for_symlink(&ws2, &out2)));
        assert!(v.open_parent_dir(&target.to_string_lossy(), true).is_err());
        assert!(
            !outside.join("deep").exists(),
            "no directory may be created under a swapped-in ancestor"
        );
    }

    #[test]
    fn open_parent_dir_creates_missing_directories() {
        let (_root, ws, _outside, v) = setup();
        let target = ws.join("new/nested/dir/file.txt");
        let (_dir, name) = v.open_parent_dir(&target.to_string_lossy(), true).unwrap();
        assert_eq!(name, std::ffi::OsString::from("file.txt"));
        assert!(ws.join("new/nested/dir").is_dir());
    }

    /// A `.git` FILE is a gitdir pointer: writing `sub/.git` = `gitdir:
    /// ../evil` makes git take config and hooks from `evil/`, which no
    /// `.git/…` deny-glob matches. The write pin refuses the name itself —
    /// new, existing (a submodule's real pointer) or the workspace's own.
    #[test]
    fn open_parent_dir_refuses_a_gitdir_pointer_file() {
        let (_root, ws, _outside, v) = setup();
        std::fs::write(ws.join("sub/.git"), "gitdir: ../.git/modules/sub\n").unwrap();
        for target in [ws.join("sub/.git"), ws.join("other/.git"), ws.join(".git")] {
            let err = v
                .open_parent_dir(&target.to_string_lossy(), true)
                .expect_err("a .git entry must never be written by file tools");
            assert!(
                matches!(err, SelfwareError::Safety(SafetyError::BlockedPath { .. })),
                "unexpected error for {}: {err}",
                target.display()
            );
        }
        assert!(
            !ws.join("other").exists(),
            "refused before creating anything"
        );
        // Files merely NAMED like git metadata are ordinary workspace files.
        assert!(v
            .open_parent_dir(&ws.join("sub/.gitignore").to_string_lossy(), true)
            .is_ok());

        // Case-varied `.GIT` / `.Git` entries are refused in both `validate` and `open_parent_dir`.
        for target in [ws.join(".GIT"), ws.join("sub/.GIT"), ws.join("other/.Git")] {
            assert!(
                v.validate(&target.to_string_lossy()).is_err(),
                "validate must refuse alternate-case git entry {}",
                target.display()
            );
            assert!(
                v.open_parent_dir(&target.to_string_lossy(), true).is_err(),
                "open_parent_dir must refuse alternate-case git entry {}",
                target.display()
            );
        }
        // Existing `.git` regular file (gitdir pointer) is also refused by `validate`.
        assert!(
            v.validate(&ws.join("sub/.git").to_string_lossy()).is_err(),
            "validate must refuse an existing .git gitdir pointer file"
        );
        // Not-yet-existing `.git` / `sub/.git` paths are also refused by `validate`
        // so write/create callers cannot plant a new gitdir pointer file or symlink.
        for missing in [ws.join(".git"), ws.join("other/.git")] {
            assert!(
                matches!(
                    v.validate(&missing.to_string_lossy()),
                    Err(SelfwareError::Safety(SafetyError::BlockedPath { .. }))
                ),
                "validate must refuse prospective .git creation at {}",
                missing.display()
            );
        }
        // Directory-creation validation permits a not-yet-existing lowercase `.git`
        // (for `mkdir .git`), while still refusing alternate-case `.GIT` and
        // existing `.git` non-directories.
        assert!(
            v.validate_for_dir_create(&ws.join(".git").to_string_lossy())
                .is_ok(),
            "validate_for_dir_create must allow new lowercase .git directory"
        );
        assert!(
            v.validate_for_dir_create(&ws.join(".GIT").to_string_lossy())
                .is_err(),
            "validate_for_dir_create must refuse alternate-case .GIT"
        );
        assert!(
            v.validate_for_dir_create(&ws.join("sub/.git").to_string_lossy())
                .is_err(),
            "validate_for_dir_create must refuse existing .git regular file"
        );
        // Once `.git` exists as a directory, private-discovery enforcement refuses
        // reading or mutating `.git` directly while `.selfware/tool_results/**` stays
        // readable via `validate` (and refused via `validate_for_write`).
        std::fs::create_dir(ws.join(".git")).unwrap();
        assert!(
            v.validate(&ws.join(".git").to_string_lossy()).is_err(),
            "validate must refuse private .git directory"
        );
        std::fs::create_dir_all(ws.join(".selfware/tool_results")).unwrap();
        let spill = ws.join(".selfware/tool_results/out.json");
        std::fs::write(&spill, "{}\n").unwrap();
        assert!(
            v.validate(&spill.to_string_lossy()).is_ok(),
            "validate must allow reading spilled tool results under .selfware/tool_results/**"
        );
        assert!(
            v.validate_for_write(&spill.to_string_lossy()).is_err(),
            "validate_for_write must refuse mutating .selfware/tool_results/**"
        );
    }

    #[test]
    fn default_denied_paths_match_case_insensitively() {
        let ws = tempfile::tempdir().unwrap();
        let config = SafetyConfig {
            denied_paths: crate::config::default_denied_paths(),
            ..make_config(vec![], vec![])
        };
        let validator = PathValidator::new(&config, ws.path().to_path_buf());
        for denied in [
            ".ENV",
            ".ENV.LOCAL",
            "PROD.ENV",
            ".SSH/id_rsa",
            ".GIT/config",
            ".GIT/hooks/pre-commit",
            ".Selfware/skills/evil.md",
            ".Selfware/active_policy.json",
            ".ADMITTED_LEDGER.JSON",
        ] {
            let err = validator
                .validate(denied)
                .expect_err(&format!("case variant `{denied}` must be denied"));
            let msg = err.to_string().to_ascii_lowercase();
            assert!(
                msg.contains("denied pattern") || msg.contains("blocked"),
                "unexpected error for `{denied}`: {err}"
            );
        }
    }

    #[test]
    fn fifo_is_rejected_without_hanging() {
        let (_root, ws, _outside, v) = setup();
        let fifo = ws.join("sub/pipe");
        let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);

        let (tx, rx) = std::sync::mpsc::channel();
        let fifo_s = fifo.to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let validated = v.validate(&fifo_s).is_ok();
            let opened = v
                .open_regular_file(&fifo_s)
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send((validated, opened));
        });
        let (validated, opened) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("validation/open of a FIFO must not block");
        assert!(
            validated,
            "a FIFO path inside the workspace is a valid path"
        );
        let err = opened.expect_err("a FIFO must be refused for file I/O");
        assert!(err.contains("FIFO"), "error should name the FIFO: {err}");
    }

    #[test]
    fn rejects_in_workspace_credential_segments_and_symlinks_without_denied_globs() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path().canonicalize().unwrap().join("ws");
        for dir in [
            "src",
            ".ssh",
            ".aws",
            ".gnupg",
            ".kube",
            ".docker",
            ".azure",
            "secrets",
            ".config/gcloud",
            "Library/Keychains",
        ] {
            std::fs::create_dir_all(ws.join(dir)).unwrap();
        }
        std::fs::write(ws.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(ws.join("src/env.rs"), "pub fn env_ok() {}\n").unwrap();
        std::fs::write(ws.join("src/my_secrets.rs"), "pub fn sec_ok() {}\n").unwrap();
        std::fs::write(ws.join("src/secret_redactor.rs"), "pub fn red_ok() {}\n").unwrap();
        std::fs::write(ws.join(".dockerignore"), "target\n").unwrap();
        std::fs::write(ws.join(".env"), "API_KEY=secret\n").unwrap();
        std::fs::write(ws.join(".env.production"), "PROD_KEY=secret\n").unwrap();
        std::fs::write(ws.join("db.env"), "DB_PASS=secret\n").unwrap();
        std::fs::write(ws.join("secrets/api_key.txt"), "top-secret\n").unwrap();
        std::fs::write(ws.join(".ssh/id_ed25519"), "KEY\n").unwrap();
        std::fs::write(ws.join(".aws/credentials"), "[default]\n").unwrap();
        std::fs::write(ws.join(".gnupg/secring.gpg"), "gpg\n").unwrap();
        std::fs::write(ws.join(".kube/config"), "apiVersion: v1\n").unwrap();
        std::fs::write(ws.join(".docker/config.json"), "{}\n").unwrap();
        std::fs::write(ws.join(".azure/accessTokens.json"), "[]\n").unwrap();
        std::fs::write(ws.join(".netrc"), "machine x\n").unwrap();
        std::fs::write(ws.join(".npmrc"), "//registry/:_authToken=x\n").unwrap();
        std::fs::write(ws.join(".pypirc"), "[pypi]\n").unwrap();
        std::fs::write(ws.join(".config/gcloud/credentials.db"), "db\n").unwrap();
        std::fs::write(ws.join("Library/Keychains/login.keychain-db"), "kc\n").unwrap();

        // Even with empty `denied_paths`, PathValidator must reject every credential segment.
        let validator = PathValidator::new(&make_config(vec![], vec![]), ws.clone());

        for rel in [
            ".ssh/id_ed25519",
            ".aws/credentials",
            ".AWS/credentials",
            ".gnupg/secring.gpg",
            ".kube/config",
            ".docker/config.json",
            ".azure/accessTokens.json",
            ".netrc",
            ".npmrc",
            ".NPMRC",
            ".pypirc",
            ".env",
            ".ENV",
            ".env.production",
            "db.env",
            "DB.ENV",
            "secrets",
            "secrets/api_key.txt",
            "SECRETS/api_key.txt",
            ".config/gcloud/credentials.db",
            "Library/Keychains/login.keychain-db",
        ] {
            assert!(
                validator.validate(rel).is_err(),
                "validate must reject direct in-workspace credential path `{rel}`"
            );
            assert!(
                validator.validate_for_write(rel).is_err(),
                "validate_for_write must reject direct in-workspace credential path `{rel}`"
            );
        }

        // Workspace symlinks pointing to `.aws`, `.aws/credentials`, `.npmrc`, `.env`, or `secrets`
        // must be rejected by both `check_symlink_safety` and `validate` / `validate_for_write`.
        symlink(ws.join(".aws"), ws.join("src/aws_dir_link")).unwrap();
        symlink(ws.join(".aws/credentials"), ws.join("src/aws_creds_link")).unwrap();
        symlink(ws.join(".npmrc"), ws.join("src/npmrc_link")).unwrap();
        symlink(ws.join(".env"), ws.join("src/dotenv_link")).unwrap();
        symlink(ws.join("db.env"), ws.join("src/db_env_link")).unwrap();
        symlink(ws.join("secrets"), ws.join("src/secrets_dir_link")).unwrap();

        for sym in [
            ws.join("src/aws_dir_link"),
            ws.join("src/aws_creds_link"),
            ws.join("src/npmrc_link"),
            ws.join("src/dotenv_link"),
            ws.join("src/db_env_link"),
            ws.join("src/secrets_dir_link"),
        ] {
            assert!(
                validator.check_symlink_safety(&sym).is_err(),
                "check_symlink_safety must reject symlink to credential target `{}`",
                sym.display()
            );
            assert!(
                validator.validate(&sym.to_string_lossy()).is_err(),
                "validate must reject symlink to credential target `{}`",
                sym.display()
            );
            assert!(
                validator
                    .validate_for_write(&sym.to_string_lossy())
                    .is_err(),
                "validate_for_write must reject symlink to credential target `{}`",
                sym.display()
            );
        }
        assert!(
            validator.validate("src/aws_dir_link/credentials").is_err(),
            "validate must reject file accessed through directory symlink to `.aws`"
        );
        assert!(
            validator
                .validate("src/secrets_dir_link/api_key.txt")
                .is_err(),
            "validate must reject file accessed through directory symlink to `secrets`"
        );

        // Benign siblings (`.dockerignore`, `src/lib.rs`, `src/env.rs`, `src/my_secrets.rs`,
        // `src/secret_redactor.rs`, `.config/app.toml`) stay allowed.
        std::fs::write(ws.join(".config/app.toml"), "ok = true\n").unwrap();
        assert!(validator.validate(".dockerignore").is_ok());
        assert!(validator.validate("src/lib.rs").is_ok());
        assert!(validator.validate("src/env.rs").is_ok());
        assert!(validator.validate("src/my_secrets.rs").is_ok());
        assert!(validator.validate("src/secret_redactor.rs").is_ok());
        assert!(validator.validate(".config/app.toml").is_ok());
    }
}

#[cfg(windows)]
#[test]
fn descriptor_real_path_matches_the_opened_windows_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("opened.txt");
    std::fs::write(&path, "bound to this handle").unwrap();
    let file = std::fs::File::open(&path).unwrap();

    let from_handle = super::fd_real_path(&file, &path).unwrap();
    assert_eq!(
        crate::safety::checker::normalize_path(&from_handle),
        crate::safety::checker::normalize_path(&path)
    );
}
