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
#[cfg(unix)]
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

    // 1. Both GrepSearch::execute and run_builtin_grep find safe root hidden files (`.gitignore`)
    // while pruning dot-directories (`.github`, `.selfware`) with `incomplete_corpus: true` and omitting `.env`.
    let exec_hidden = tool
        .execute(serde_json::json!({
            "pattern": "hidden_safe_needle",
            "path": dir.path().to_str().unwrap()
        }))
        .await
        .unwrap();
    assert_eq!(exec_hidden["total_matches"], 1, "{exec_hidden}");
    assert_eq!(exec_hidden["incomplete_corpus"], true, "{exec_hidden}");
    assert_eq!(exec_hidden["truncated"], true, "{exec_hidden}");
    for m in exec_hidden["matches"].as_array().unwrap() {
        let f = m["file"].as_str().unwrap();
        assert!(
            !f.contains(".selfware") && !f.contains(".github") && !f.ends_with("/.env"),
            "{f}"
        );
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
    assert_eq!(builtin_hidden.total_matches, 1);
    assert!(builtin_hidden.walk_errors > 0);
    assert!(builtin_hidden
        .matches
        .iter()
        .any(|m| m.file.ends_with(".gitignore")));
    assert!(!builtin_hidden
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

#[tokio::test]
async fn depth_one_gitfile_git_symlink_and_hardlinked_env_mark_grep_incomplete_while_single_link_env_stays_clean(
) {
    // 1. Depth-1 `.git` regular file (gitfile) counts in `walk_errors` across both
    // `GrepSearch::execute` (external rg + scan_grep_corpus_skips) and `run_builtin_grep`.
    let gitfile_dir = TempDir::new().unwrap();
    fs::create_dir_all(gitfile_dir.path().join("src")).unwrap();
    fs::write(
        gitfile_dir.path().join("src/lib.rs"),
        "pub fn gitfile_grep_needle() {}\n",
    )
    .unwrap();
    fs::write(
        gitfile_dir.path().join(".git"),
        "gitdir: /tmp/external_gitfile_grep_needle\n",
    )
    .unwrap();

    let gf_safety = SafetyConfig {
        allowed_paths: vec![format!("{}/**", gitfile_dir.path().display())],
        ..SafetyConfig::default()
    };
    let gf_tool = GrepSearch::with_safety_config(gf_safety.clone());
    let gf_exec = gf_tool
        .execute(serde_json::json!({
            "pattern": "gitfile_grep_needle",
            "path": gitfile_dir.path().to_str().unwrap()
        }))
        .await
        .unwrap();
    assert_eq!(gf_exec["count"], 1, "{gf_exec}");
    assert_eq!(gf_exec["total_matches"], 1, "{gf_exec}");
    assert_eq!(gf_exec["truncated"], true, "{gf_exec}");
    assert_eq!(gf_exec["incomplete_corpus"], true, "{gf_exec}");
    assert!(
        gf_exec["walk_errors"].as_u64().unwrap_or(0) >= 1,
        "{gf_exec}"
    );

    let gf_builtin = run_builtin_grep(
        "gitfile_grep_needle",
        gitfile_dir.path().to_str().unwrap(),
        true,
        false,
        0,
        20,
        0,
        None,
        None,
        Some(&gf_safety),
    )
    .unwrap();
    assert_eq!(gf_builtin.matches.len(), 1, "{gf_builtin:?}");
    assert_eq!(gf_builtin.walk_errors, 1, "{gf_builtin:?}");

    // 2. Depth-1 `.git` symlink counts in `walk_errors` across both backends.
    #[cfg(unix)]
    {
        let gitsym_dir = TempDir::new().unwrap();
        let ext_git = TempDir::new().unwrap();
        fs::write(ext_git.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(gitsym_dir.path().join("src")).unwrap();
        fs::write(
            gitsym_dir.path().join("src/lib.rs"),
            "pub fn gitsym_grep_needle() {}\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(ext_git.path(), gitsym_dir.path().join(".git")).unwrap();

        let gs_safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", gitsym_dir.path().display())],
            ..SafetyConfig::default()
        };
        let gs_tool = GrepSearch::with_safety_config(gs_safety.clone());
        let gs_exec = gs_tool
            .execute(serde_json::json!({
                "pattern": "gitsym_grep_needle",
                "path": gitsym_dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();
        assert_eq!(gs_exec["count"], 1, "{gs_exec}");
        assert_eq!(gs_exec["truncated"], true, "{gs_exec}");
        assert_eq!(gs_exec["incomplete_corpus"], true, "{gs_exec}");
        assert!(
            gs_exec["walk_errors"].as_u64().unwrap_or(0) >= 1,
            "{gs_exec}"
        );

        let gs_builtin = run_builtin_grep(
            "gitsym_grep_needle",
            gitsym_dir.path().to_str().unwrap(),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            Some(&gs_safety),
        )
        .unwrap();
        assert_eq!(gs_builtin.matches.len(), 1, "{gs_builtin:?}");
        assert_eq!(gs_builtin.walk_errors, 1, "{gs_builtin:?}");
    }

    // 3. Single-link regular `.env` stays silent (`unreadable_files == 0`, `truncated == false`),
    // whereas hard-linked `.env` (`nlink > 1`) increments `unreadable_files` and sets `truncated == true`.
    #[cfg(unix)]
    {
        let clean_env_dir = TempDir::new().unwrap();
        fs::create_dir_all(clean_env_dir.path().join("src")).unwrap();
        fs::write(
            clean_env_dir.path().join("src/lib.rs"),
            "pub fn env_policy_needle() {}\n",
        )
        .unwrap();
        fs::write(
            clean_env_dir.path().join(".env"),
            "SECRET=env_policy_needle\n",
        )
        .unwrap();

        let clean_env_safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", clean_env_dir.path().display())],
            ..SafetyConfig::default()
        };
        let clean_env_tool = GrepSearch::with_safety_config(clean_env_safety.clone());
        let clean_env_exec = clean_env_tool
            .execute(serde_json::json!({
                "pattern": "env_policy_needle",
                "path": clean_env_dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();
        assert_eq!(clean_env_exec["count"], 1, "{clean_env_exec}");
        assert_eq!(clean_env_exec["unreadable_files"], 0, "{clean_env_exec}");
        assert_eq!(clean_env_exec["walk_errors"], 0, "{clean_env_exec}");
        assert_eq!(clean_env_exec["truncated"], false, "{clean_env_exec}");
        assert_eq!(
            clean_env_exec["incomplete_corpus"], false,
            "{clean_env_exec}"
        );

        let clean_env_builtin = run_builtin_grep(
            "env_policy_needle",
            clean_env_dir.path().to_str().unwrap(),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            Some(&clean_env_safety),
        )
        .unwrap();
        assert_eq!(clean_env_builtin.matches.len(), 1);
        assert_eq!(clean_env_builtin.unreadable_files, 0);
        assert_eq!(clean_env_builtin.walk_errors, 0);

        let hl_env_dir = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let ext_env = outside.path().join("ext.env");
        fs::write(&ext_env, "SECRET=env_policy_needle\n").unwrap();
        fs::create_dir_all(hl_env_dir.path().join("src")).unwrap();
        fs::write(
            hl_env_dir.path().join("src/lib.rs"),
            "pub fn env_policy_needle() {}\n",
        )
        .unwrap();
        fs::hard_link(&ext_env, hl_env_dir.path().join(".env")).unwrap();

        let hl_env_safety = SafetyConfig {
            allowed_paths: vec![format!("{}/**", hl_env_dir.path().display())],
            ..SafetyConfig::default()
        };
        let hl_env_tool = GrepSearch::with_safety_config(hl_env_safety.clone());
        let hl_env_exec = hl_env_tool
            .execute(serde_json::json!({
                "pattern": "env_policy_needle",
                "path": hl_env_dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();
        assert_eq!(hl_env_exec["count"], 1, "{hl_env_exec}");
        assert_eq!(hl_env_exec["unreadable_files"], 1, "{hl_env_exec}");
        assert_eq!(hl_env_exec["truncated"], true, "{hl_env_exec}");
        assert_eq!(hl_env_exec["incomplete_corpus"], true, "{hl_env_exec}");

        let hl_env_builtin = run_builtin_grep(
            "env_policy_needle",
            hl_env_dir.path().to_str().unwrap(),
            true,
            false,
            0,
            20,
            0,
            None,
            None,
            Some(&hl_env_safety),
        )
        .unwrap();
        assert_eq!(hl_env_builtin.matches.len(), 1);
        assert_eq!(hl_env_builtin.unreadable_files, 1);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn hardlinked_env_and_hardlinked_nonmatching_files_mark_grep_incomplete_under_include_and_exclude_globs(
) {
    use std::os::unix::fs::MetadataExt;

    // 1. Hard-linked `.env` (`nlink == 2`) must increment `unreadable_files` and set
    // `incomplete_corpus == true`, `truncated == true`, and `pagination.incomplete_corpus == true`
    // even when `include: "*.rs"` misses `.env` or `exclude: "*.env"` matches `.env`.
    let hl_dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let ext_env = outside.path().join("ext.env");
    fs::write(&ext_env, "SECRET=glob_hl_env_needle\n").unwrap();
    fs::create_dir_all(hl_dir.path().join("src")).unwrap();
    fs::write(
        hl_dir.path().join("src/lib.rs"),
        "pub fn glob_hl_env_needle() {}\n",
    )
    .unwrap();
    let linked_env = hl_dir.path().join(".env");
    fs::hard_link(&ext_env, &linked_env).unwrap();
    assert_eq!(fs::symlink_metadata(&linked_env).unwrap().nlink(), 2);

    let hl_safety = SafetyConfig {
        allowed_paths: vec![format!("{}/**", hl_dir.path().display())],
        ..SafetyConfig::default()
    };
    let hl_tool = GrepSearch::with_safety_config(hl_safety.clone());

    for (include_pat, exclude_pat) in [
        (Some("*.rs"), None),
        (None, Some("*.env")),
        (Some("*.rs"), Some("*.env")),
    ] {
        let mut args = serde_json::json!({
            "pattern": "glob_hl_env_needle",
            "path": hl_dir.path().to_str().unwrap()
        });
        if let Some(inc) = include_pat {
            args["include"] = serde_json::json!(inc);
        }
        if let Some(exc) = exclude_pat {
            args["exclude"] = serde_json::json!(exc);
        }
        let resp = hl_tool.execute(args).await.unwrap();
        assert_eq!(
            resp["count"], 1,
            "inc={include_pat:?} exc={exclude_pat:?}: {resp}"
        );
        assert_eq!(
            resp["unreadable_files"], 1,
            "inc={include_pat:?} exc={exclude_pat:?}: {resp}"
        );
        assert_eq!(
            resp["incomplete_corpus"], true,
            "inc={include_pat:?} exc={exclude_pat:?}: {resp}"
        );
        assert_eq!(
            resp["truncated"], true,
            "inc={include_pat:?} exc={exclude_pat:?}: {resp}"
        );
        assert_eq!(
            resp["pagination"]["incomplete_corpus"], true,
            "inc={include_pat:?} exc={exclude_pat:?}: {resp}"
        );

        let builtin = run_builtin_grep(
            "glob_hl_env_needle",
            hl_dir.path().to_str().unwrap(),
            true,
            false,
            0,
            20,
            0,
            include_pat,
            exclude_pat,
            Some(&hl_safety),
        )
        .unwrap();
        assert_eq!(
            builtin.matches.len(),
            1,
            "inc={include_pat:?} exc={exclude_pat:?}: {builtin:?}"
        );
        assert_eq!(
            builtin.unreadable_files, 1,
            "inc={include_pat:?} exc={exclude_pat:?}: {builtin:?}"
        );
    }

    // 2. Non-denied hard-linked file (`notes.txt`, `nlink == 2`) filtered out by `include: "*.rs"`
    // or `exclude: "*.txt"` also increments `unreadable_files`.
    let hl_txt_dir = TempDir::new().unwrap();
    let ext_txt = outside.path().join("ext.txt");
    fs::write(&ext_txt, "glob_hl_txt_needle\n").unwrap();
    fs::create_dir_all(hl_txt_dir.path().join("src")).unwrap();
    fs::write(
        hl_txt_dir.path().join("src/lib.rs"),
        "pub fn glob_hl_txt_needle() {}\n",
    )
    .unwrap();
    fs::hard_link(&ext_txt, hl_txt_dir.path().join("notes.txt")).unwrap();

    let hl_txt_safety = SafetyConfig {
        allowed_paths: vec![format!("{}/**", hl_txt_dir.path().display())],
        ..SafetyConfig::default()
    };
    let hl_txt_tool = GrepSearch::with_safety_config(hl_txt_safety.clone());
    let hl_txt_resp = hl_txt_tool
        .execute(serde_json::json!({
            "pattern": "glob_hl_txt_needle",
            "path": hl_txt_dir.path().to_str().unwrap(),
            "include": "*.rs",
            "exclude": "*.txt"
        }))
        .await
        .unwrap();
    assert_eq!(hl_txt_resp["count"], 1, "{hl_txt_resp}");
    assert_eq!(hl_txt_resp["unreadable_files"], 1, "{hl_txt_resp}");
    assert_eq!(hl_txt_resp["incomplete_corpus"], true, "{hl_txt_resp}");
    assert_eq!(hl_txt_resp["truncated"], true, "{hl_txt_resp}");
    assert_eq!(
        hl_txt_resp["pagination"]["incomplete_corpus"], true,
        "{hl_txt_resp}"
    );

    // 3. Normal single-link `.env` (`nlink == 1`) with `include: "*.rs"` and `exclude: "*.env"`
    // preserves clean policy behavior (`unreadable_files == 0`, `truncated == false`).
    let single_dir = TempDir::new().unwrap();
    fs::create_dir_all(single_dir.path().join("src")).unwrap();
    fs::write(
        single_dir.path().join("src/lib.rs"),
        "pub fn glob_single_env_needle() {}\n",
    )
    .unwrap();
    fs::write(
        single_dir.path().join(".env"),
        "SECRET=glob_single_env_needle\n",
    )
    .unwrap();
    let single_safety = SafetyConfig {
        allowed_paths: vec![format!("{}/**", single_dir.path().display())],
        ..SafetyConfig::default()
    };
    let single_tool = GrepSearch::with_safety_config(single_safety);
    let single_resp = single_tool
        .execute(serde_json::json!({
            "pattern": "glob_single_env_needle",
            "path": single_dir.path().to_str().unwrap(),
            "include": "*.rs",
            "exclude": "*.env"
        }))
        .await
        .unwrap();
    assert_eq!(single_resp["count"], 1, "{single_resp}");
    assert_eq!(single_resp["unreadable_files"], 0, "{single_resp}");
    assert_eq!(single_resp["incomplete_corpus"], false, "{single_resp}");
    assert_eq!(single_resp["truncated"], false, "{single_resp}");
    assert_eq!(
        single_resp["pagination"]["incomplete_corpus"], false,
        "{single_resp}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_ripgrep_timeout_and_cancel_kill_and_reap_entire_child_process_group() {
    use std::os::unix::fs::PermissionsExt;

    fn pid_is_dead(pid: i32) -> bool {
        if pid <= 1 {
            return false;
        }
        // SAFETY: `kill(pid, 0)` performs a kernel existence check without sending a signal.
        let rc = unsafe { libc::kill(pid, 0) };
        rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    let dir = TempDir::new().unwrap();
    let search_dir = dir.path().join("corpus");
    fs::create_dir_all(&search_dir).unwrap();
    fs::write(search_dir.join("a.txt"), "needle\n").unwrap();

    // 1. Timeout path: helper spawns a background child in the same process group and blocks.
    let pids_file = dir.path().join("timeout_pids.txt");
    let pids_tmp = dir.path().join("timeout_pids.tmp");
    let script_path = dir.path().join("slow_rg_pg.sh");
    fs::write(
        &script_path,
        format!(
            "#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\nchild=$!\nprintf '%s\\n%s\\n' \"$$\" \"$child\" > '{}'\nmv '{}' '{}'\nwait\n",
            pids_tmp.display(),
            pids_tmp.display(),
            pids_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();

    let mut tool = GrepSearch::with_safety_config(permissive_safety_config());
    tool.rg_program_override = Some(script_path.clone());
    // Use 3s (matching shell_exec's loaded-runner margin) so `/bin/sh`, `sleep`,
    // and `mv` finish recording PIDs even under full-suite parallel fork/exec load.
    tool.timeout_override = Some(Duration::from_secs(3));

    let err = tool
        .execute(serde_json::json!({
            "pattern": "needle",
            "path": search_dir.to_str().unwrap()
        }))
        .await
        .expect_err("slow ripgrep process group must time out");
    assert!(
        err.to_string().contains("timed out"),
        "expected timeout error without falling back to builtin grep, got: {err}"
    );

    let pids_raw = fs::read_to_string(&pids_file).expect("helper must record leader & child PIDs");
    let pids: Vec<i32> = pids_raw
        .lines()
        .filter_map(|l| l.trim().parse::<i32>().ok())
        .collect();
    assert_eq!(
        pids.len(),
        2,
        "expected leader + grandchild PIDs, got {pids_raw:?}"
    );
    let (leader_pid, grandchild_pid) = (pids[0], pids[1]);

    assert!(
        crate::tools::process_guard::verify_process_group_empty_bounded(
            leader_pid as u32,
            Duration::from_secs(2),
        )
        .is_verified_empty(),
        "process group {leader_pid} still had survivors after timeout return"
    );
    assert!(
        pid_is_dead(leader_pid),
        "leader PID {leader_pid} remained alive/unreaped after grep_search timeout"
    );
    assert!(
        pid_is_dead(grandchild_pid),
        "grandchild PID {grandchild_pid} remained alive after grep_search timeout"
    );

    // 2. Outer future cancellation/drop path: wait until the helper atomically
    // publishes `drop_pids_file`, then drop `tool.execute(...)` and verify reaping.
    let drop_pids_file = dir.path().join("drop_pids.txt");
    let drop_pids_tmp = dir.path().join("drop_pids.tmp");
    let drop_script = dir.path().join("drop_rg_pg.sh");
    fs::write(
        &drop_script,
        format!(
            "#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\nchild=$!\nprintf '%s\\n%s\\n' \"$$\" \"$child\" > '{}'\nmv '{}' '{}'\nwait\n",
            drop_pids_tmp.display(),
            drop_pids_tmp.display(),
            drop_pids_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&drop_script, fs::Permissions::from_mode(0o755)).unwrap();

    let mut drop_tool = GrepSearch::with_safety_config(permissive_safety_config());
    drop_tool.rg_program_override = Some(drop_script);
    drop_tool.timeout_override = Some(Duration::from_secs(30));

    let dropped_after_ready = tokio::select! {
        res = drop_tool.execute(serde_json::json!({
            "pattern": "needle",
            "path": search_dir.to_str().unwrap()
        })) => {
            panic!("slow helper should still be blocked in `wait`, got: {res:?}");
        }
        ready = async {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !drop_pids_file.exists() {
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            true
        } => ready,
    };
    assert!(
        dropped_after_ready,
        "drop helper did not publish PIDs within 10s"
    );

    let drop_raw = fs::read_to_string(&drop_pids_file).expect("drop helper recorded PIDs");
    let drop_pids: Vec<i32> = drop_raw
        .lines()
        .filter_map(|l| l.trim().parse::<i32>().ok())
        .collect();
    assert_eq!(drop_pids.len(), 2);
    assert!(
        crate::tools::process_guard::verify_process_group_empty_bounded(
            drop_pids[0] as u32,
            Duration::from_secs(2),
        )
        .is_verified_empty(),
        "process group {} survived future drop cancellation",
        drop_pids[0]
    );
    assert!(pid_is_dead(drop_pids[0]));
    assert!(pid_is_dead(drop_pids[1]));
}

#[tokio::test]
async fn test_ripgrep_large_output_byte_cap_kills_process_group_and_sets_truncated_metadata() {
    let dir = TempDir::new().unwrap();
    let target_file = dir.path().join("dense.txt");
    let mut content = String::with_capacity(20_000 * 110);
    let line_str = format!("cap_stream_needle_{}\n", "x".repeat(80));
    for _ in 0..20_000 {
        content.push_str(&line_str);
    }
    fs::write(&target_file, &content).unwrap();

    // 1. Real `rg` (when available) exceeding the 4 MiB default cap across 2 files (~8 MiB JSON).
    if rg_available() {
        let second_file = dir.path().join("dense2.txt");
        fs::write(&second_file, &content).unwrap();

        let tool = GrepSearch::with_safety_config(permissive_safety_config());
        let res = tool
            .execute(serde_json::json!({
                "pattern": "cap_stream_needle_",
                "path": dir.path().to_str().unwrap(),
                "max_matches": 100_000,
                "context_lines": 0
            }))
            .await
            .expect("capped ripgrep search must return truncated prefix cleanly");

        assert!(
            res["count"].as_u64().unwrap_or(0) > 0,
            "expected verified matches from captured prefix: {res}"
        );
        assert_eq!(res["output_capped"], true, "{res}");
        assert_eq!(res["incomplete_corpus"], true, "{res}");
        assert_eq!(res["truncated"], true, "{res}");
        assert_eq!(res["pagination"]["incomplete_corpus"], true, "{res}");
        assert!(res["walk_errors"].as_u64().unwrap_or(0) >= 1, "{res}");
        assert!(
            res["first_walk_error"]
                .as_str()
                .unwrap_or_default()
                .contains("stream cap"),
            "{res}"
        );
    }

    // 2. Unix process-group liveness on output-cap overflow: helper spawns a background child
    // and floods valid `rg --json` match lines past `max_output_bytes_override`; verify child dies.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let cap_dir = TempDir::new().unwrap();
        let corpus_file = cap_dir.path().join("hit.txt");
        let mut small_corpus = String::new();
        for _ in 0..500 {
            small_corpus.push_str("flood_match_line\n");
        }
        fs::write(&corpus_file, &small_corpus).unwrap();

        let pid_marker = cap_dir.path().join("cap_child_pid.txt");
        let flood_script = cap_dir.path().join("flood_rg.sh");
        let escaped_file = corpus_file.to_str().unwrap();
        fs::write(
            &flood_script,
            format!(
                "#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\nprintf '%s\\n' \"$!\" > '{}'\ni=1\nwhile [ \"$i\" -le 500 ]; do\n  printf '{{\"type\":\"match\",\"data\":{{\"path\":{{\"text\":\"{}\"}},\"lines\":{{\"text\":\"flood_match_line\\\\n\"}},\"line_number\":%d,\"submatches\":[{{\"start\":0,\"end\":16}}]}}}}\\n' \"$i\"\n  i=$((i + 1))\ndone\nwait\n",
                pid_marker.display(),
                escaped_file
            ),
        )
        .unwrap();
        fs::set_permissions(&flood_script, fs::Permissions::from_mode(0o755)).unwrap();

        let mut cap_tool = GrepSearch::with_safety_config(permissive_safety_config());
        cap_tool.rg_program_override = Some(flood_script);
        cap_tool.max_output_bytes_override = Some(8 * 1024);

        let cap_res = cap_tool
            .execute(serde_json::json!({
                "pattern": "flood_match_line",
                "path": cap_dir.path().to_str().unwrap(),
                "max_matches": 10_000,
                "context_lines": 0
            }))
            .await
            .expect("flood_rg output cap must succeed with truncated metadata");

        assert_eq!(cap_res["output_capped"], true, "{cap_res}");
        assert_eq!(cap_res["incomplete_corpus"], true, "{cap_res}");
        assert_eq!(cap_res["truncated"], true, "{cap_res}");
        assert!(cap_res["count"].as_u64().unwrap_or(0) > 0, "{cap_res}");

        let bg_pid: i32 = fs::read_to_string(&pid_marker)
            .expect("cap child pid recorded")
            .trim()
            .parse()
            .expect("valid pid");
        let deadline = std::time::Instant::now() + Duration::from_millis(300);
        let mut dead = false;
        while std::time::Instant::now() < deadline {
            let rc = unsafe { libc::kill(bg_pid, 0) };
            if rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                dead = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            dead,
            "background child PID {bg_pid} survived ripgrep output-cap termination"
        );
    }
}
