use super::*;
use std::fs;
use tempfile::TempDir;

/// Create a permissive `SafetyConfig` for tests that need to access temp dirs.
/// Mirrors the approach used by the file tool tests: the search tools now
/// enforce the workspace path policy, so fixtures outside the workspace need
/// an explicit allow-list.
fn permissive_safety_config() -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    }
}

/// Allow only `root` and its children — used to prove that a symlink escaping
/// `root` is rejected while a symlink staying inside it is fine.
fn restricted_safety_config(root: &std::path::Path) -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec![format!("{}/**", root.display())],
        ..SafetyConfig::default()
    }
}

#[test]
fn test_grep_search_name() {
    let tool = GrepSearch::new();
    assert_eq!(tool.name(), "grep_search");
}

#[test]
fn test_grep_search_description() {
    let tool = GrepSearch::new();
    assert!(tool.description().contains("regex"));
}

#[test]
fn test_grep_search_schema() {
    let tool = GrepSearch::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["required"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("pattern")));
}

#[tokio::test]
async fn test_grep_search_basic() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line one\nline two\nline three").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "pattern": "line two",
        "path": temp_dir.path().to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert!(matches[0]["content"].as_str().unwrap().contains("line two"));
}

#[tokio::test]
async fn test_grep_search_case_insensitive() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "HELLO world").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "pattern": "hello",
        "path": temp_dir.path().to_str().unwrap(),
        "case_insensitive": true
    });

    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
}

#[tokio::test]
async fn test_grep_search_with_context() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line 1\nline 2\nline 3\nline 4\nline 5").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "pattern": "line 3",
        "path": temp_dir.path().to_str().unwrap(),
        "context_lines": 1
    });

    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);

    let match_obj = &matches[0];
    let context_before = match_obj["context_before"].as_array().unwrap();
    let context_after = match_obj["context_after"].as_array().unwrap();

    assert_eq!(context_before.len(), 1);
    assert_eq!(context_after.len(), 1);
}

#[tokio::test]
async fn test_grep_search_pagination() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "match\nmatch\nmatch\nmatch\nmatch").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "pattern": "match",
        "path": temp_dir.path().to_str().unwrap(),
        "max_matches": 2,
        "offset": 0
    });

    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(result["total_matches"], 5);
}

/// The search must honor the workspace path policy: `/etc/passwd` is outside
/// the workspace and must be rejected with the policy error before any file
/// is opened (regression for the search-tools bypass of path validation).
#[tokio::test]
async fn test_grep_search_rejects_out_of_workspace_path() {
    let tool = GrepSearch::with_safety_config(SafetyConfig::default());
    let args = serde_json::json!({
        "pattern": "root",
        "path": "/etc/passwd"
    });

    let result = tool.execute(args).await;
    let err = result.expect_err("grep_search on /etc/passwd must be rejected");
    let message = err.to_string();
    assert!(
        message.contains("outside working directory")
            || message.contains("not in allowed list")
            || message.contains("protected system path"),
        "expected a path-policy rejection, got: {}",
        message
    );
}

/// A `..`-based escape from a legal search root must be rejected as path
/// traversal.
#[tokio::test]
async fn test_grep_search_rejects_parent_escape() {
    let temp_dir = TempDir::new().unwrap();
    let escape_path = format!("{}/../..", temp_dir.path().to_str().unwrap());

    let tool = GrepSearch::with_safety_config(SafetyConfig::default());
    let args = serde_json::json!({
        "pattern": "root",
        "path": escape_path
    });

    let result = tool.execute(args).await;
    let err = result.expect_err("grep_search with .. escape must be rejected");
    let message = err.to_string();
    assert!(
        message.contains("outside working directory")
            || message.contains("traversal")
            || message.contains("not in allowed list"),
        "expected a path-policy rejection, got: {}",
        message
    );
}

/// A search root that is a symlink pointing outside the allowed tree must be
/// rejected (the validator resolves symlinks before the allow-list check).
#[cfg(unix)]
#[tokio::test]
async fn test_grep_search_rejects_symlink_escape() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new().unwrap();
    let allowed_root = TempDir::new().unwrap();
    let escape_link = allowed_root.path().join("escape");
    symlink(outside.path(), &escape_link).unwrap();

    let tool = GrepSearch::with_safety_config(restricted_safety_config(allowed_root.path()));
    let args = serde_json::json!({
        "pattern": "root",
        "path": escape_link.to_str().unwrap()
    });

    let result = tool.execute(args).await;
    let err = result.expect_err("grep_search through an escaping symlink must be rejected");
    let message = err.to_string();
    assert!(
        message.contains("not in allowed list") || message.contains("outside working directory"),
        "expected a path-policy rejection, got: {}",
        message
    );
}

/// A symlink that stays inside the allowed tree must still work.
#[cfg(unix)]
#[tokio::test]
async fn test_grep_search_allows_internal_symlink() {
    use std::os::unix::fs::symlink;

    let root = TempDir::new().unwrap();
    let real_dir = root.path().join("real");
    fs::create_dir_all(&real_dir).unwrap();
    fs::write(real_dir.join("test.txt"), "needle inside\n").unwrap();
    let link = root.path().join("link");
    symlink(&real_dir, &link).unwrap();

    let tool = GrepSearch::with_safety_config(restricted_safety_config(root.path()));
    let args = serde_json::json!({
        "pattern": "needle",
        "path": link.to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
}

#[test]
fn test_standalone_grep_search() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "hello world\nfoo bar\nhello again").unwrap();

    let result = grep_search("hello", temp_dir.path().to_str().unwrap(), true, 100, 0);
    assert_eq!(result.matches.len(), 2);
    assert_eq!(result.total_matches, 2);
}

/// P1 regression: a denied subdirectory inside an allowed search root must
/// not leak matches. The root passes the path policy, but the per-file policy
/// is applied to every discovered result (same rule `file_read` enforces), so
/// matches under `denied_dir` are dropped in both the ripgrep and the
/// built-in backend.
#[tokio::test]
async fn test_grep_search_denied_child_inside_allowed_root_yields_no_results() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join("denied_dir")).unwrap();
    fs::write(dir.path().join("public.txt"), "needle in the open\n").unwrap();
    fs::write(
        dir.path().join("denied_dir/secret.txt"),
        "needle in a denied dir\n",
    )
    .unwrap();

    let tool = GrepSearch::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        denied_paths: vec!["denied_dir".to_string()],
        ..SafetyConfig::default()
    });
    let result = tool
        .execute(serde_json::json!({
            "pattern": "needle",
            "path": dir.path().to_str().unwrap()
        }))
        .await
        .unwrap();

    let matches = result["matches"].as_array().unwrap();
    assert!(!matches.is_empty(), "the allowed file must still match");
    for m in matches {
        let file = m["file"].as_str().unwrap();
        assert!(
            !file.contains("denied_dir"),
            "match from a denied subdirectory leaked: {}",
            file
        );
    }
    let leaked = matches
        .iter()
        .any(|m| m["file"].as_str().unwrap().contains("public.txt"));
    assert!(leaked, "the allowed file's match must be present");
}

/// P1 regression: a root that is itself denied is still rejected outright
/// (pre-existing root behavior preserved).
#[tokio::test]
async fn test_grep_search_denied_root_still_rejected() {
    let holder = TempDir::new().unwrap();
    let denied_root = holder.path().join("denied_root");
    fs::create_dir_all(&denied_root).unwrap();
    fs::write(denied_root.join("secret.txt"), "needle\n").unwrap();

    let tool = GrepSearch::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        denied_paths: vec!["denied_root".to_string()],
        ..SafetyConfig::default()
    });
    let result = tool
        .execute(serde_json::json!({
            "pattern": "needle",
            "path": denied_root.to_str().unwrap()
        }))
        .await;
    let err = result.expect_err("searching a denied root must be rejected");
    assert!(
        err.to_string().contains("denied"),
        "expected a denied-pattern rejection, got: {}",
        err
    );
}

fn rg_args(cmd: &std::process::Command) -> Vec<String> {
    cmd.get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// `{"pattern":"--pre=sh"}` used to reach rg as a bare positional, which rg
/// parses as `--pre=sh` and then runs `sh <file>` for every searched file.
/// The pattern must be bound to `--regexp=` and the path must follow `--`.
#[test]
fn rg_argv_binds_option_shaped_pattern_and_path() {
    let cmd = build_rg_command("--pre=sh", "--help", true, Some("-x"), Some("--y"));
    let args = rg_args(&cmd);
    assert!(
        !args.iter().any(|a| a == "--pre=sh"),
        "pattern reached rg as a bare option: {args:?}"
    );
    assert!(args.contains(&"--regexp=--pre=sh".to_string()), "{args:?}");
    assert!(args.contains(&"--glob=-x".to_string()), "{args:?}");
    assert!(args.contains(&"--glob=!--y".to_string()), "{args:?}");
    let dd = args.iter().position(|a| a == "--").expect("-- terminator");
    assert_eq!(&args[dd + 1..], &["--help".to_string()], "{args:?}");
    // Nothing option-shaped may follow the terminator except the path.
    assert_eq!(dd, args.len() - 2);
}

/// Functional check (benign flag): a pattern that is also an rg flag
/// (`--count`) is searched for literally rather than changing rg's output.
#[tokio::test]
async fn test_grep_search_option_shaped_pattern_is_searched_literally() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("a.txt"), "x\nuse --count here\ny\n").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "pattern": "--count",
        "path": temp_dir.path().to_str().unwrap()
    });
    let result = tool.execute(args).await.unwrap();
    let matches = result["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{result}");
    assert_eq!(matches[0]["line"], 2);
    assert!(matches[0]["content"]
        .as_str()
        .unwrap()
        .contains("use --count here"));
}

#[tokio::test]
async fn test_grep_search_exact_boundary_not_truncated_and_oversized_file_marks_truncated() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("two.txt"), "hit one\nhit two\n").unwrap();

    let tool = GrepSearch::with_safety_config(permissive_safety_config());
    let exact = tool
        .execute(serde_json::json!({
            "pattern": "hit",
            "path": temp_dir.path().to_str().unwrap(),
            "max_matches": 2
        }))
        .await
        .unwrap();
    assert_eq!(exact["count"], 2);
    assert_eq!(exact["total_matches"], 2);
    assert_eq!(
        exact["truncated"], false,
        "exact max_matches boundary with 0 remaining must not report truncated"
    );
    assert_eq!(exact["pagination"]["has_more"], false);
    assert_eq!(exact["incomplete_corpus"], false);

    // Add a > 10 MiB file (`MAX_SOURCE_READ_SIZE + 1`): both ripgrep and builtin
    // must report `skipped_large_files == 1`, `incomplete_corpus == true`, `truncated == true`.
    fs::File::create(temp_dir.path().join("oversized.txt"))
        .unwrap()
        .set_len(MAX_SOURCE_READ_SIZE + 1)
        .unwrap();

    let with_large = tool
        .execute(serde_json::json!({
            "pattern": "hit",
            "path": temp_dir.path().to_str().unwrap(),
            "max_matches": 10
        }))
        .await
        .unwrap();
    assert_eq!(with_large["count"], 2);
    assert_eq!(with_large["skipped_large_files"], 1);
    assert_eq!(with_large["incomplete_corpus"], true);
    assert_eq!(with_large["truncated"], true);
}

#[tokio::test]
async fn test_grep_search_marks_truncated_on_omitted_symlinks_hardlinks_and_non_utf8_paths() {
    // 1. `record_grep_file_read_error` must count broad-discovery refusals (`nlink != 1`, etc.).
    let mut skipped_large = 0usize;
    let mut unreadable = 0usize;
    let broad_err = anyhow::Error::from(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "broad discovery refuses files with multiple hard links",
    ));
    record_grep_file_read_error(&broad_err, false, &mut skipped_large, &mut unreadable);
    assert_eq!(skipped_large, 0);
    assert_eq!(unreadable, 1);

    // 2. Ripgrep JSON non-UTF-8 `"bytes"` path object is rejected strictly without `U+FFFD`.
    assert_eq!(
        extract_rg_json_match_path(&serde_json::json!({"text": "src/clean.rs"})),
        Ok(Some("src/clean.rs"))
    );
    assert_eq!(
        extract_rg_json_match_path(&serde_json::json!({"bytes": "YmFkX/8ucnM="})),
        Err(Some("YmFkX/8ucnM="))
    );

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        let tool = GrepSearch::with_safety_config(permissive_safety_config());

        // 3. Omitted symlinks set `truncated == true` and `incomplete_corpus == true` in both backends.
        let sym_root = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        fs::write(sym_root.path().join("visible.txt"), "sym_check_needle\n").unwrap();
        fs::write(outside.path().join("ext.txt"), "sym_check_needle\n").unwrap();
        symlink(
            outside.path().join("ext.txt"),
            sym_root.path().join("sym.txt"),
        )
        .unwrap();

        for recursive in [true, false] {
            let out = tool
                .execute(serde_json::json!({
                    "pattern": "sym_check_needle",
                    "path": sym_root.path().to_str().unwrap(),
                    "recursive": recursive
                }))
                .await
                .unwrap();
            assert_eq!(out["count"], 1, "recursive={recursive}: {out}");
            assert_eq!(out["truncated"], true, "recursive={recursive}: {out}");
            assert_eq!(
                out["incomplete_corpus"], true,
                "recursive={recursive}: {out}"
            );
            assert!(
                out["walk_errors"].as_u64().unwrap_or(0) >= 1,
                "recursive={recursive}: {out}"
            );
        }

        // 4. Omitted hard links set `truncated == true` and `incomplete_corpus == true` in both backends.
        let hl_root = TempDir::new().unwrap();
        fs::write(hl_root.path().join("visible.txt"), "hl_check_needle\n").unwrap();
        let hl_secret = outside.path().join("hl_secret.txt");
        fs::write(&hl_secret, "hl_check_needle\n").unwrap();
        fs::hard_link(&hl_secret, hl_root.path().join("linked.txt")).unwrap();

        for recursive in [true, false] {
            let out = tool
                .execute(serde_json::json!({
                    "pattern": "hl_check_needle",
                    "path": hl_root.path().to_str().unwrap(),
                    "recursive": recursive
                }))
                .await
                .unwrap();
            assert_eq!(out["count"], 1, "recursive={recursive}: {out}");
            assert_eq!(out["truncated"], true, "recursive={recursive}: {out}");
            assert_eq!(
                out["incomplete_corpus"], true,
                "recursive={recursive}: {out}"
            );
            assert!(
                out["unreadable_files"].as_u64().unwrap_or(0) >= 1,
                "recursive={recursive}: {out}"
            );
        }

        // 5. Strict non-UTF-8 path check (APFS & ext4) + end-to-end walk on filesystems allowing raw bytes.
        let raw_name = OsStr::from_bytes(b"bad_\xff.txt");
        let raw_dir = TempDir::new().unwrap();
        fs::write(raw_dir.path().join("ok.txt"), "utf8_needle\n").unwrap();
        let raw_bad = raw_dir.path().join(raw_name);
        assert!(strict_builtin_entry_utf8(raw_name, &raw_bad).is_none());

        if fs::write(&raw_bad, "utf8_needle\n").is_ok() {
            for recursive in [true, false] {
                let out = tool
                    .execute(serde_json::json!({
                        "pattern": "utf8_needle",
                        "path": raw_dir.path().to_str().unwrap(),
                        "recursive": recursive
                    }))
                    .await
                    .unwrap();
                assert_eq!(out["truncated"], true, "recursive={recursive}: {out}");
                assert_eq!(
                    out["incomplete_corpus"], true,
                    "recursive={recursive}: {out}"
                );
                assert!(out["matches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|m| !m["file"].as_str().unwrap().contains('\u{fffd}')));
            }
        }
    }
}

#[tokio::test]
async fn test_grep_search_searches_safe_hidden_files_enforces_exact_file_globs_and_paginates_verified_matches(
) {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(".gitignore"), "hidden_safe_needle\n").unwrap();
    fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
    fs::write(
        dir.path().join(".github/workflows/ci.yml"),
        "hidden_safe_needle\n",
    )
    .unwrap();
    fs::create_dir_all(dir.path().join(".selfware")).unwrap();
    fs::write(
        dir.path().join(".selfware/secret.txt"),
        "hidden_safe_needle\n",
    )
    .unwrap();
    fs::write(dir.path().join(".env"), "hidden_safe_needle\n").unwrap();
    let exact_rs = dir.path().join("note.rs");
    fs::write(&exact_rs, "exact_glob_needle\n").unwrap();

    let safety = SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        denied_paths: vec![".env".to_string(), "**/.env".to_string()],
        ..SafetyConfig::default()
    };
    let tool = GrepSearch::with_safety_config(safety.clone());

    // 1. Both GrepSearch::execute and run_builtin_grep find safe hidden files while omitting `.selfware` and `.env`.
    let exec_hidden = tool
        .execute(serde_json::json!({
            "pattern": "hidden_safe_needle",
            "path": dir.path().to_str().unwrap()
        }))
        .await
        .unwrap();
    assert_eq!(exec_hidden["total_matches"], 2, "{exec_hidden}");
    for m in exec_hidden["matches"].as_array().unwrap() {
        let f = m["file"].as_str().unwrap();
        assert!(!f.contains(".selfware") && !f.ends_with("/.env"), "{f}");
    }

    let builtin_hidden = run_builtin_grep(
        "hidden_safe_needle",
        dir.path().to_str().unwrap(),
        true,
        false,
        0,
        50,
        0,
        None,
        None,
        Some(&safety),
    )
    .unwrap();
    assert_eq!(builtin_hidden.total_matches, 2);
    assert!(builtin_hidden
        .matches
        .iter()
        .any(|m| m.file.ends_with(".gitignore")));
    assert!(builtin_hidden
        .matches
        .iter()
        .any(|m| m.file.ends_with("ci.yml")));

    // 2. Exact-file searches honor `include` and `exclude` globs consistently across both backends.
    let mismatch_inc = tool
        .execute(serde_json::json!({
            "pattern": "exact_glob_needle",
            "path": exact_rs.to_str().unwrap(),
            "include": "*.py"
        }))
        .await
        .unwrap();
    assert_eq!(mismatch_inc["total_matches"], 0, "{mismatch_inc}");
    assert_eq!(
        run_builtin_grep(
            "exact_glob_needle",
            exact_rs.to_str().unwrap(),
            true,
            false,
            0,
            50,
            0,
            Some("*.py"),
            None,
            Some(&safety),
        )
        .unwrap()
        .total_matches,
        0
    );

    let match_inc = tool
        .execute(serde_json::json!({
            "pattern": "exact_glob_needle",
            "path": exact_rs.to_str().unwrap(),
            "include": "*.rs"
        }))
        .await
        .unwrap();
    assert_eq!(match_inc["total_matches"], 1, "{match_inc}");

    let excluded = tool
        .execute(serde_json::json!({
            "pattern": "exact_glob_needle",
            "path": exact_rs.to_str().unwrap(),
            "exclude": "*.rs"
        }))
        .await
        .unwrap();
    assert_eq!(excluded["total_matches"], 0, "{excluded}");

    // 3. Dropped unverified matches (hard-linked file) never inflate `total_matches` or starve pagination.
    #[cfg(unix)]
    {
        let page_dir = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let ext_hl = outside.path().join("ext.txt");
        fs::write(&ext_hl, "page_needle\npage_needle\n").unwrap();
        fs::hard_link(&ext_hl, page_dir.path().join("00_hardlinked.txt")).unwrap();
        fs::write(
            page_dir.path().join("99_regular.txt"),
            "page_needle one\npage_needle two\n",
        )
        .unwrap();

        let paged = tool
            .execute(serde_json::json!({
                "pattern": "page_needle",
                "path": page_dir.path().to_str().unwrap(),
                "max_matches": 2,
                "offset": 0
            }))
            .await
            .unwrap();
        assert_eq!(paged["count"], 2, "{paged}");
        assert_eq!(paged["total_matches"], 2, "{paged}");
        assert!(paged["unreadable_files"].as_u64().unwrap_or(0) >= 1);
        assert_eq!(paged["incomplete_corpus"], true);
        assert_eq!(paged["truncated"], true);
    }
}
