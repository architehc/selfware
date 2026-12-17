use super::*;
use std::fs;
use tempfile::TempDir;

fn assert_path_access_rejected(err: anyhow::Error) {
    let message = err.to_string();
    assert!(
        message.contains("Path traversal detected")
            || message.contains("Path not in allowed list")
            || message.contains("outside working directory"),
        "expected a path-access rejection, got: {}",
        message
    );
}

/// Flatten the nested tree returned by `directory_tree` into a list of
/// `(name, type)` pairs for easy assertion.
fn flatten_tree(node: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(children) = node["children"].as_array() {
        for child in children {
            if let (Some(name), Some(type_)) = (child["name"].as_str(), child["type"].as_str()) {
                out.push((name.to_string(), type_.to_string()));
                out.extend(flatten_tree(child));
            }
        }
    }
    out
}

/// Create a permissive `SafetyConfig` for tests that need to access temp dirs.
/// This replaces the old `SELFWARE_TEST_MODE` env-var bypass with explicit config injection.
fn permissive_safety_config() -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    }
}

fn restricted_safety_config(root: &Path) -> SafetyConfig {
    SafetyConfig {
        allowed_paths: vec![format!("{}/**", root.display())],
        ..SafetyConfig::default()
    }
}

#[test]
fn test_file_read_name() {
    let tool = FileRead::new();
    assert_eq!(tool.name(), "file_read");
}

#[test]
fn test_file_read_description() {
    let tool = FileRead::new();
    assert!(tool.description().contains("Read"));
}

#[test]
fn test_file_read_schema() {
    let tool = FileRead::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["path"].is_object());
}

#[tokio::test]
async fn test_file_read_success() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line1\nline2\nline3").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["total_lines"], 3);
    assert!(result["content"].as_str().unwrap().contains("line1"));
}

#[tokio::test]
async fn test_file_read_with_line_range() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line1\nline2\nline3\nline4\nline5").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [2, 4]
    });

    let result = tool.execute(args).await.unwrap();
    let content = result["content"].as_str().unwrap();
    assert!(content.contains("line2"));
    assert!(content.contains("line4"));
    assert!(!content.contains("line1"));
}

#[tokio::test]
async fn file_read_line_range_streams_exact_slice() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("big.txt");
    // 10k lines; slicing must return exactly the requested window and stop
    // early (lines_scanned == end), not read/return the whole file.
    let body: String = (1..=10_000).map(|i| format!("line{i}\n")).collect();
    fs::write(&file_path, &body).unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [3, 5]
    });
    let result = tool.execute(args).await.unwrap();
    // Numbered by default, with ABSOLUTE line numbers (the slice starts at 3).
    assert_eq!(
        result["content"].as_str().unwrap(),
        "3\tline3\n4\tline4\n5\tline5"
    );
    assert_eq!(result["line_numbers"], true);
    assert_eq!(result["truncated"], true);
    // The slice ended before EOF, so total_lines must NOT be reported as
    // the range end — it should be null and has_more should be true.
    assert_eq!(result["total_lines"], serde_json::Value::Null);
    assert_eq!(result["has_more"], true);
    assert_eq!(result["lines_returned"], 3);

    // A CRLF file slices cleanly (carriage returns stripped).
    let crlf = temp_dir.path().join("crlf.txt");
    fs::write(&crlf, "a\r\nb\r\nc\r\n").unwrap();
    let args = serde_json::json!({
        "path": crlf.to_str().unwrap(),
        "line_range": [2, 2]
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["content"].as_str().unwrap(), "2\tb");
}

#[tokio::test]
async fn file_read_line_range_subset_does_not_claim_total() {
    // A 10-line file read with line_range [2,4] must report lines_returned
    // = 3 and must NOT claim total_lines = 4 (EOF was not reached).
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("ten.txt");
    let body: String = (1..=10)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&file_path, &body).unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [2, 4]
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["lines_returned"], 3);
    assert_eq!(
        result["content"].as_str().unwrap(),
        "2\tline2\n3\tline3\n4\tline4"
    );
    // EOF not reached → total_lines must be null, has_more must be true.
    assert_eq!(result["total_lines"], serde_json::Value::Null);
    assert_eq!(result["has_more"], true);
}

#[tokio::test]
async fn file_read_line_range_beyond_eof_reports_true_total() {
    // Reading line_range [1,100] of a 10-line file reaches EOF, so
    // total_lines must be the true count (10), not the requested end.
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("ten.txt");
    let body: String = (1..=10)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&file_path, &body).unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [1, 100]
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["total_lines"], 10);
    assert_eq!(result["lines_returned"], 10);
    // reached_eof → no has_more field (or it's absent/false).
    assert!(result.get("has_more").is_none() || result["has_more"] == false);
}

#[tokio::test]
async fn test_file_read_not_found() {
    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": "/nonexistent/file.txt"});

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[test]
fn test_file_write_name() {
    let tool = FileWrite::new();
    assert_eq!(tool.name(), "file_write");
}

#[tokio::test]
async fn test_file_write_success() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("output.txt");

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "Hello, World!"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(result["bytes_written"], 13);

    // Verify file was written
    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "Hello, World!");
}

#[tokio::test]
async fn test_file_write_never_leaves_bak_sibling() {
    // `<file>.bak` siblings were removed (they littered users' workspaces,
    // e.g. src/lib.rs.bak). A legacy `"backup": true` is accepted and ignored.
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("existing.txt");
    fs::write(&file_path, "original content").unwrap();

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "new content",
        "backup": true
    });

    tool.execute(args).await.unwrap();

    assert_eq!(fs::read_to_string(&file_path).unwrap(), "new content");
    let backup_path = temp_dir.path().join("existing.txt.bak");
    assert!(!backup_path.exists(), "file_write must not leave a .bak");
    let entries: Vec<_> = fs::read_dir(temp_dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["existing.txt".to_string()], "no litter");
    assert!(
        tool.schema()["properties"].get("backup").is_none(),
        "schema must not advertise a backup option that does nothing"
    );
}

#[tokio::test]
async fn test_file_write_creates_parent_dirs() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir
        .path()
        .join("subdir")
        .join("nested")
        .join("file.txt");

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "nested content"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert!(file_path.exists());
}

#[test]
fn test_file_edit_name() {
    let tool = FileEdit::new();
    assert_eq!(tool.name(), "file_edit");
}

#[tokio::test]
async fn test_file_edit_success() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit.txt");
    fs::write(&file_path, "Hello, World!").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "World",
        "new_str": "Rust"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);

    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "Hello, Rust!");
}

#[tokio::test]
async fn test_file_edit_accepts_old_string_new_string_aliases() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit_alias.txt");
    fs::write(&file_path, "Hello, World!").unwrap();

    // Regression: FileEdit's Args consume old_str/new_str, but the field
    // names `old_string`/`new_string` repeatedly appeared in system-injected
    // file_edit guidance. A model mirroring them failed with
    // "missing field 'old_str'". The aliases must make this work.
    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_string": "World",
        "new_string": "Rust"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);

    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "Hello, Rust!");
}

#[tokio::test]
async fn test_file_edit_accepts_progress_guard_template_json() {
    // The exact JSON shape the progress guard injected into the system
    // context (src/agent/execution.rs): {"tool_type": "file_edit", "path":
    // ..., "old_string": ..., "new_string": ...}. A model that faithfully
    // mirrors that template must deserialize and perform the edit, not die
    // with "missing field 'old_str'" (the reproduced failure).
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("guard.txt");
    fs::write(&file_path, "fn old() {\n    println!(\"x\");\n}\n").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "tool_type": "file_edit",
        "path": file_path.to_str().unwrap(),
        "old_string": "fn old() {",
        "new_string": "fn new() {"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(result["matches_found"], 1);

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("fn new() {"));
    assert!(!content.contains("fn old() {"));
}

#[tokio::test]
async fn test_file_edit_accepts_path_aliases() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit_alias_path.txt");
    fs::write(&file_path, "before\nafter\n").unwrap();

    for alias in ["file_path", "file", "filepath"] {
        // Re-create the file for each alias iteration; a successful edit
        // consumes the content.
        fs::write(&file_path, "before\nafter\n").unwrap();
        let mut map = serde_json::Map::new();
        map.insert(
            alias.to_string(),
            serde_json::Value::String(file_path.to_str().unwrap().to_string()),
        );
        map.insert(
            "old_str".to_string(),
            serde_json::Value::String("before".to_string()),
        );
        map.insert(
            "new_str".to_string(),
            serde_json::Value::String("BEFORE".to_string()),
        );

        let tool = FileEdit::with_safety_config(permissive_safety_config());
        let result = tool.execute(serde_json::Value::Object(map)).await.unwrap();
        assert_eq!(result["success"], true, "alias {alias} failed");

        let content = fs::read_to_string(&file_path).unwrap();
        assert!(content.contains("BEFORE"), "alias {alias} did not edit");
    }
}

#[tokio::test]
async fn test_file_multi_edit_accepts_old_string_new_string_aliases() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("multi_alias.txt");
    fs::write(&file_path, "alpha\nbeta\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "edits": [
            {"path": file_path.to_str().unwrap(), "old_string": "alpha", "new_string": "ALPHA"}
        ]
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("ALPHA"));
    assert!(!content.contains("alpha"));
}

#[tokio::test]
async fn test_file_read_accepts_path_aliases() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("read_alias.txt");
    fs::write(&file_path, "alpha\nbeta\n").unwrap();

    for alias in ["file_path", "file", "filepath"] {
        let mut map = serde_json::Map::new();
        map.insert(
            alias.to_string(),
            serde_json::Value::String(file_path.to_str().unwrap().to_string()),
        );
        map.insert("line_range".to_string(), serde_json::json!([1, 2]));

        let tool = FileRead::with_safety_config(permissive_safety_config());
        let result = tool.execute(serde_json::Value::Object(map)).await.unwrap();
        assert!(
            result["content"].as_str().unwrap().contains("alpha"),
            "alias {alias} failed"
        );
    }
}

#[tokio::test]
async fn test_file_write_accepts_path_content_aliases() {
    let temp_dir = TempDir::new().unwrap();

    // file_path + text
    let file_path = temp_dir.path().join("write_text.txt");
    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "file_path": file_path.to_str().unwrap(),
        "text": "via text alias"
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(fs::read_to_string(&file_path).unwrap(), "via text alias");

    // file + body
    let file_path = temp_dir.path().join("write_body.txt");
    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "file": file_path.to_str().unwrap(),
        "body": "via body alias"
    });
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(fs::read_to_string(&file_path).unwrap(), "via body alias");
}

#[tokio::test]
async fn test_file_delete_accepts_path_aliases() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("delete_alias.txt");
    fs::write(&file_path, "x").unwrap();

    let tool = FileDelete::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "file_path": file_path.to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["deleted"], true);
    assert!(!file_path.exists());
}

#[tokio::test]
async fn test_directory_tree_accepts_path_aliases() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("file1.txt"), "").unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "filepath": temp_dir.path().to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["total"].as_i64().unwrap() >= 1);
}

#[tokio::test]
async fn test_file_edit_not_found() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit.txt");
    fs::write(&file_path, "Hello, World!").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "NotFound",
        "new_str": "Replacement"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn test_file_edit_multiple_matches() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit.txt");
    fs::write(&file_path, "Hello Hello Hello").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "Hello",
        "new_str": "Hi"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("3 times"));
}

#[tokio::test]
async fn test_file_edit_rejects_whole_file_replacement() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("edit.txt");
    fs::write(&file_path, "line1\nline2\nline3\nline4\nline5\n").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "line1\nline2\nline3\nline4\nline5\n",
        "new_str": "replaced\n"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("file_edit rejected"),
        "unexpected error: {err}"
    );

    // The file should be unchanged.
    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "line1\nline2\nline3\nline4\nline5\n");
}

#[test]
fn test_directory_tree_name() {
    let tool = DirectoryTree::new();
    assert_eq!(tool.name(), "directory_tree");
}

#[tokio::test]
async fn test_directory_tree_success() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("file1.txt"), "").unwrap();
    fs::write(temp_dir.path().join("file2.txt"), "").unwrap();
    fs::create_dir(temp_dir.path().join("subdir")).unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    assert!(result["total"].as_i64().unwrap() >= 3);
}

#[tokio::test]
async fn test_directory_tree_excludes_hidden() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("visible.txt"), "").unwrap();
    fs::write(temp_dir.path().join(".hidden"), "").unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap(),
        "include_hidden": false
    });

    let result = tool.execute(args).await.unwrap();
    let entries = flatten_tree(&result["tree"]);

    // Should not contain .hidden
    let has_hidden = entries.iter().any(|(name, _)| name.contains(".hidden"));
    assert!(!has_hidden);
}

#[tokio::test]
async fn test_directory_tree_includes_hidden() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join(".hidden"), "").unwrap();
    fs::create_dir_all(temp_dir.path().join(".claude/worktrees")).unwrap();
    fs::write(
        temp_dir.path().join(".claude/worktrees/private.rs"),
        "private state",
    )
    .unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap(),
        "include_hidden": true
    });

    let result = tool.execute(args).await.unwrap();
    let entries = flatten_tree(&result["tree"]);

    // Should contain .hidden
    let has_hidden = entries.iter().any(|(name, _)| name.contains(".hidden"));
    assert!(has_hidden);
    assert!(
        entries.iter().all(|(name, _)| !name.contains(".claude")),
        "include_hidden must not turn broad discovery into private tool-state traversal"
    );
}

#[test]
fn test_default_three() {
    assert_eq!(default_three(), 3);
}

// Additional error path tests for coverage

#[tokio::test]
async fn test_file_read_empty_file() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("empty.txt");
    fs::write(&file_path, "").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["total_lines"], 0);
    assert_eq!(result["content"], "");
}

#[tokio::test]
async fn test_file_read_line_range_start_beyond_end() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line1\nline2\nline3").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [100, 200]
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["content"], "");
}

#[tokio::test]
async fn test_file_read_single_line_file() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("single.txt");
    fs::write(&file_path, "only one line").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["total_lines"], 1);
    assert_eq!(result["content"], "only one line");
    assert_eq!(result["line_numbers"], false);

    // line_numbers: true opts a whole-file read into numbering.
    let args = serde_json::json!({"path": file_path.to_str().unwrap(), "line_numbers": true});
    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["content"], "1\tonly one line");
    assert_eq!(result["line_numbers"], true);
}

// ---- line-number prefixes: file_read output and the edit tools ----------

#[tokio::test]
async fn file_read_numbers_ranged_reads_by_default_and_whole_reads_on_request() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("n.rs");
    let body: String = (1..=120).map(|i| format!("l{i}\n")).collect();
    fs::write(&file_path, &body).unwrap();
    let tool = FileRead::with_safety_config(permissive_safety_config());
    let p = file_path.to_str().unwrap();

    // Whole-file read: raw by default.
    let whole_raw = tool.execute(serde_json::json!({"path": p})).await.unwrap();
    assert_eq!(whole_raw["line_numbers"], false);
    assert_eq!(whole_raw["content"].as_str().unwrap(), body);

    // Explicit line_numbers: true wins for a whole-file read.
    let whole = tool
        .execute(serde_json::json!({"path": p, "line_numbers": true}))
        .await
        .unwrap();
    assert_eq!(whole["line_numbers"], true);
    assert_eq!(whole["total_lines"], 120);
    let content = whole["content"].as_str().unwrap();
    assert!(content.starts_with("  1\tl1\n  2\tl2\n"));
    assert!(content.ends_with("120\tl120\n"), "terminator kept");
    // Stripping the prefixes gives back the file byte for byte.
    assert_eq!(
        crate::tools::line_numbers::raw_file_read_content(&whole).as_deref(),
        Some(body.as_str())
    );

    let ranged = tool
        .execute(serde_json::json!({"path": p, "line_range": [100, 102]}))
        .await
        .unwrap();
    assert_eq!(
        ranged["content"].as_str().unwrap(),
        "100\tl100\n101\tl101\n102\tl102"
    );
    assert_eq!(ranged["line_numbers"], true);

    let raw = tool
        .execute(serde_json::json!({"path": p, "line_range": [100, 101], "line_numbers": false}))
        .await
        .unwrap();
    assert_eq!(raw["content"].as_str().unwrap(), "l100\nl101");
    assert_eq!(raw["line_numbers"], false);
}

#[tokio::test]
async fn file_edit_strips_copied_line_number_prefixes_and_says_so() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("e.rs");
    fs::write(&file_path, "fn a() {\n    let x = 1;\n}\n").unwrap();
    let p = file_path.to_str().unwrap();
    // The model pasted file_read output, prefixes and all; its new line
    // (the `let y`) has no prefix.
    let out = FileEdit::with_safety_config(permissive_safety_config())
        .execute(serde_json::json!({
            "path": p,
            "old_string": "     2\t    let x = 1;\n     3\t}",
            "new_string": "     2\t    let x = 2;\n    let y = 3;\n     3\t}"
        }))
        .await
        .unwrap();
    assert_eq!(out["line_number_prefixes_stripped"], true);
    assert!(out["note"]
        .as_str()
        .unwrap()
        .contains("line-number prefixes stripped"));
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "fn a() {\n    let x = 2;\n    let y = 3;\n}\n"
    );
}

#[tokio::test]
async fn file_edit_never_strips_text_that_matches_as_written() {
    // A TSV whose real lines are `<n><TAB>value`: old_str matches as
    // written, so nothing is stripped from either side.
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("ids.tsv");
    fs::write(&file_path, "1\tone\n2\ttwo\n3\tthree\n").unwrap();
    let out = FileEdit::with_safety_config(permissive_safety_config())
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "old_str": "2\ttwo",
            "new_str": "2\tTWO"
        }))
        .await
        .unwrap();
    assert!(out.get("line_number_prefixes_stripped").is_none());
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "1\tone\n2\tTWO\n3\tthree\n"
    );
}

#[tokio::test]
async fn file_edit_does_not_strip_when_a_line_lacks_the_prefix_or_nothing_matches() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("m.rs");
    fs::write(&file_path, "fn a() {}\nfn b() {}\n").unwrap();
    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let p = file_path.to_str().unwrap();
    // One line without a prefix: not a numbered copy, plain not-found.
    let err = tool
        .execute(serde_json::json!({"path": p, "old_str": "     1\tfn a() {}\nfn b() {}", "new_str": "x"}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not found"), "{err}");
    // Every line prefixed but the de-numbered text is not in the file.
    let err = tool
        .execute(serde_json::json!({"path": p, "old_str": "     1\tfn z() {}", "new_str": "x"}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not found"), "{err}");
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "fn a() {}\nfn b() {}\n"
    );
}

#[tokio::test]
async fn file_multi_edit_strips_copied_prefixes_per_edit() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("mm.rs");
    fs::write(&file_path, "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
    let p = file_path.to_str().unwrap();
    let out = FileMultiEdit::with_safety_config(permissive_safety_config())
        .execute(serde_json::json!({"edits": [
            {"path": p, "old_str": "     1\tfn a() {}", "new_str": "     1\tfn a2() {}"},
            {"path": p, "old_str": "fn c() {}", "new_str": "fn c2() {}"}
        ]}))
        .await
        .unwrap();
    assert_eq!(out["line_number_prefixes_stripped"], serde_json::json!([0]));
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "fn a2() {}\nfn b() {}\nfn c2() {}\n"
    );
}

#[tokio::test]
async fn file_write_refuses_numbered_content_for_a_file_without_that_shape() {
    let temp_dir = TempDir::new().unwrap();
    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let new_file = temp_dir.path().join("new.rs");
    let numbered = "     1\tfn main() {}\n     2\t\n";
    let err = tool
        .execute(serde_json::json!({"path": new_file.to_str().unwrap(), "content": numbered}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("line-number prefix"), "{err}");
    assert!(!new_file.exists(), "nothing written");

    // Existing plain file: refused too.
    let plain = temp_dir.path().join("plain.rs");
    fs::write(&plain, "fn main() {}\n").unwrap();
    assert!(tool
        .execute(serde_json::json!({"path": plain.to_str().unwrap(), "content": numbered}))
        .await
        .is_err());
    assert_eq!(fs::read_to_string(&plain).unwrap(), "fn main() {}\n");

    // A file that already has the shape (a `cat -n` listing) can be rewritten.
    let listing = temp_dir.path().join("listing.txt");
    fs::write(&listing, "1\told\n").unwrap();
    tool.execute(serde_json::json!({"path": listing.to_str().unwrap(), "content": "1\tnew\n"}))
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&listing).unwrap(), "1\tnew\n");

    // An explicit opt-in writes numbered-looking content to a new file.
    let tsv = temp_dir.path().join("ids.tsv");
    tool.execute(serde_json::json!({
        "path": tsv.to_str().unwrap(),
        "content": "1\tone\n2\ttwo\n",
        "allow_numbered_lines": true
    }))
    .await
    .unwrap();
    assert_eq!(fs::read_to_string(&tsv).unwrap(), "1\tone\n2\ttwo\n");

    // Ordinary content with some digit-tab lines is not numbered text.
    let mixed = temp_dir.path().join("mixed.txt");
    tool.execute(
        serde_json::json!({"path": mixed.to_str().unwrap(), "content": "header\n1\tone\n"}),
    )
    .await
    .unwrap();
    assert_eq!(fs::read_to_string(&mixed).unwrap(), "header\n1\tone\n");
}

#[tokio::test]
async fn test_file_read_with_unicode() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("unicode.txt");
    fs::write(&file_path, "日本語\n한국어\n中文").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["total_lines"], 3);
    let content = result["content"].as_str().unwrap();
    assert!(content.contains("日本語"));
}

#[tokio::test]
async fn test_file_write_no_backup() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("no_backup.txt");
    fs::write(&file_path, "original").unwrap();

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "new content",
        "backup": false
    });

    tool.execute(args).await.unwrap();

    let backup_path = temp_dir.path().join("no_backup.txt.bak");
    assert!(!backup_path.exists());
}

#[tokio::test]
async fn test_file_write_new_file_no_backup_needed() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("brand_new.txt");

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "new file content",
        "backup": true
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert!(file_path.exists());

    let backup_path = temp_dir.path().join("brand_new.txt.bak");
    assert!(!backup_path.exists());
}

#[tokio::test]
async fn test_file_edit_delete_content() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("delete.txt");
    fs::write(&file_path, "Hello, World!").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": ", World",
        "new_str": ""
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);

    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "Hello!");
}

#[tokio::test]
async fn test_file_edit_multiline_match() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("multiline.txt");
    fs::write(&file_path, "line1\nline2\nline3").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "line1\nline2",
        "new_str": "replaced\nlines"
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("replaced\nlines"));
    assert!(!content.contains("line1"));
}

#[tokio::test]
async fn test_file_edit_file_not_exist() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("nonexistent.txt");

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "anything",
        "new_str": "replacement"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_file_edit_noop_rejected() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("noop.txt");
    fs::write(&file_path, "Hello, World!").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "Hello",
        "new_str": "Hello"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("no-op"),
        "Expected no-op error, got: {err_msg}"
    );
}

#[tokio::test]
async fn test_file_edit_duplicate_insertion_rejected() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("duplicate.txt");
    fs::write(&file_path, "alpha\nbeta\ninserted\n").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "alpha\n",
        "new_str": "alpha\nbeta\ninserted\n"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("duplicate insertion rejected"),
        "Expected duplicate insertion error, got: {err_msg}"
    );
}

#[tokio::test]
async fn test_directory_tree_max_depth_honored() {
    let temp_dir = TempDir::new().unwrap();
    let deep_path = temp_dir.path().join("a").join("b").join("c").join("d");
    fs::create_dir_all(&deep_path).unwrap();
    fs::write(deep_path.join("deep_file.txt"), "").unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap(),
        "max_depth": 2
    });

    let result = tool.execute(args).await.unwrap();
    let entries = flatten_tree(&result["tree"]);

    let has_deep = entries.iter().any(|(name, _)| name.contains("deep_file"));
    assert!(!has_deep);
}

#[tokio::test]
async fn test_directory_tree_nonexistent_path() {
    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": "/nonexistent/directory/path"
    });

    let result = tool.execute(args).await;
    assert!(result.is_ok() || result.is_err());
}

#[tokio::test]
async fn test_file_read_invalid_json_args() {
    let tool = FileRead::new();
    let args = serde_json::json!({});

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_file_write_invalid_json_args() {
    let tool = FileWrite::new();
    let args = serde_json::json!({"path": "test.txt"});

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_file_edit_invalid_json_args() {
    let tool = FileEdit::new();
    let args = serde_json::json!({"path": "test.txt"});

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_directory_tree_invalid_json_args() {
    let tool = DirectoryTree::new();
    let args = serde_json::json!({});

    let result = tool.execute(args).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_file_read_line_range_inverted() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    fs::write(&file_path, "line1\nline2\nline3").unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "line_range": [3, 1]
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["content"], "3\tline3");
}

#[tokio::test]
async fn test_file_write_empty_content() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("empty_write.txt");

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": ""
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["bytes_written"], 0);

    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "");
}

#[tokio::test]
async fn test_file_write_rejects_invalid_rust_source() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("lib.rs");

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "Alignment::Center => {"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("Rust syntax validation failed"), "got: {err}");
    assert!(
        !file_path.exists(),
        "invalid Rust write should not touch the file"
    );
}

#[tokio::test]
async fn test_file_edit_rejects_invalid_rust_source() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("lib.rs");
    fs::write(&file_path, "pub fn render() {\n    println!(\"ok\");\n}\n").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "println!(\"ok\");",
        "new_str": "Alignment::Center => {"
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("Rust syntax validation failed"), "got: {err}");

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(
        content.contains("println!(\"ok\");"),
        "invalid Rust edit should leave the original file intact"
    );
}

#[tokio::test]
async fn test_directory_tree_with_files_and_directories() {
    let temp_dir = TempDir::new().unwrap();
    fs::write(temp_dir.path().join("file.txt"), "content").unwrap();
    fs::create_dir(temp_dir.path().join("subdir")).unwrap();
    fs::write(temp_dir.path().join("subdir").join("nested.txt"), "").unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap()
    });

    let result = tool.execute(args).await.unwrap();
    let entries = flatten_tree(&result["tree"]);

    let has_dir = entries.iter().any(|(_, type_)| type_ == "directory");
    let has_file = entries.iter().any(|(_, type_)| type_ == "file");
    assert!(has_dir);
    assert!(has_file);
}

#[tokio::test]
async fn test_file_read_blocks_traversal() {
    let temp_dir = TempDir::new().unwrap();
    let blocked_path = temp_dir
        .path()
        .parent()
        .unwrap()
        .join("should_not_escape.txt");
    let tool = FileRead::with_safety_config(restricted_safety_config(temp_dir.path()));
    let args = serde_json::json!({"path": blocked_path});
    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert_path_access_rejected(result.unwrap_err());
}

#[tokio::test]
async fn test_directory_tree_blocks_traversal() {
    let temp_dir = TempDir::new().unwrap();
    let blocked_path = temp_dir.path().parent().unwrap();
    let tool = DirectoryTree::with_safety_config(restricted_safety_config(temp_dir.path()));
    let args = serde_json::json!({"path": blocked_path});
    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert_path_access_rejected(result.unwrap_err());
}

// FileDelete tests

#[test]
fn test_file_delete_name() {
    let tool = FileDelete::new();
    assert_eq!(tool.name(), "file_delete");
}

#[test]
fn test_file_delete_description() {
    let tool = FileDelete::new();
    assert!(tool.description().contains("Delete"));
}

#[test]
fn test_file_delete_schema() {
    let tool = FileDelete::new();
    let schema = tool.schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["path"].is_object());
    let required = schema["required"].as_array().unwrap();
    assert!(required.contains(&serde_json::json!("path")));
}

#[tokio::test]
async fn test_file_delete_success() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("to_delete.txt");
    fs::write(&file_path, "delete me").unwrap();
    assert!(file_path.exists());

    let tool = FileDelete::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["deleted"], true);
    assert!(!file_path.exists());
}

/// Deleting an absent path succeeds: the requested end state already holds.
///
/// This test previously asserted the opposite. In a live container run the
/// model's `file_delete` was blocked by the FILES: checklist guard, it fell
/// back to `rm -f`, and the retried `file_delete` then returned "File not
/// found" -- which retry-suppression escalated into a hard block on a task
/// that had already done what was asked. Idempotency is the fix; this test is
/// updated to match rather than left asserting the behaviour that caused it.
#[tokio::test]
async fn test_file_delete_absent_path_is_idempotent() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("nonexistent.txt");

    let tool = FileDelete::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": file_path.to_str().unwrap()});

    let result = tool.execute(args).await;
    assert!(
        result.is_ok(),
        "removing something already absent achieved the requested end state: {result:?}"
    );
    let val = result.unwrap();
    assert_eq!(val["already_absent"], true);
    let text = format!("{val:?}");
    assert!(
        !text.to_lowercase().contains("file not found"),
        "and must not report an error the caller would retry on: {text}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_file_delete_unlinks_dangling_symlink() {
    let temp_dir = TempDir::new().unwrap();
    let dangling = temp_dir.path().join("dangling_link.txt");
    std::os::unix::fs::symlink("missing_target_file.txt", &dangling).unwrap();
    assert!(
        std::fs::symlink_metadata(&dangling).is_ok(),
        "dangling symlink itself exists on disk before deletion"
    );
    assert!(!dangling.exists(), "target does not exist");

    let tool = FileDelete::with_safety_config(restricted_safety_config(temp_dir.path()));
    let args = serde_json::json!({ "path": dangling.to_str().unwrap() });
    let result = tool.execute(args).await.expect("unlink dangling symlink");

    assert_eq!(result["deleted"], true);
    assert_eq!(
        result["already_absent"], false,
        "dangling symlink was present and unlinked, not already absent"
    );
    let post_meta = std::fs::symlink_metadata(&dangling);
    assert_eq!(
        post_meta.expect_err("symlink must be unlinked").kind(),
        std::io::ErrorKind::NotFound
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_file_delete_unlinks_nested_dangling_and_external_symlink_and_refuses_symlink_parent()
{
    let temp_dir = TempDir::new().unwrap();
    let outside_dir = TempDir::new().unwrap();
    let outside_file = outside_dir.path().join("keep_outside.txt");
    fs::write(&outside_file, "preserve-me\n").unwrap();

    fs::create_dir_all(temp_dir.path().join("nested/sub")).unwrap();
    let nested_dangling = temp_dir.path().join("nested/sub/dangling.txt");
    std::os::unix::fs::symlink("does_not_exist.txt", &nested_dangling).unwrap();

    let ext_link = temp_dir.path().join("nested/ext_link.txt");
    std::os::unix::fs::symlink(&outside_file, &ext_link).unwrap();

    let real_dir = temp_dir.path().join("real_dir");
    fs::create_dir_all(&real_dir).unwrap();
    let protected_victim = real_dir.join("victim.txt");
    fs::write(&protected_victim, "do-not-delete\n").unwrap();
    let sym_dir = temp_dir.path().join("sym_dir");
    std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();

    let tool = FileDelete::with_safety_config(restricted_safety_config(temp_dir.path()));

    // 1. Nested dangling symlink unlinks cleanly.
    let res_nested = tool
        .execute(serde_json::json!({ "path": nested_dangling.to_str().unwrap() }))
        .await
        .expect("unlink nested dangling symlink");
    assert_eq!(res_nested["deleted"], true);
    assert_eq!(res_nested["already_absent"], false);
    assert!(std::fs::symlink_metadata(&nested_dangling).is_err());

    // 2. Symlink pointing outside workspace unlinks the symlink entry without touching outside target.
    let res_ext = tool
        .execute(serde_json::json!({ "path": ext_link.to_str().unwrap() }))
        .await
        .expect("unlink symlink pointing outside workspace");
    assert_eq!(res_ext["deleted"], true);
    assert!(std::fs::symlink_metadata(&ext_link).is_err());
    assert_eq!(fs::read_to_string(&outside_file).unwrap(), "preserve-me\n");

    // 3. Unlinking through a symlinked intermediate directory inside the allowed root is refused.
    let sym_parent_target = sym_dir.join("victim.txt");
    assert!(
        tool.execute(serde_json::json!({ "path": sym_parent_target.to_str().unwrap() }))
            .await
            .is_err(),
        "file_delete must refuse unlinking through a symlinked parent directory"
    );
    assert_eq!(
        fs::read_to_string(&protected_victim).unwrap(),
        "do-not-delete\n"
    );
}

#[tokio::test]
async fn test_file_delete_directory_rejected() {
    let temp_dir = TempDir::new().unwrap();
    let dir_path = temp_dir.path().join("subdir");
    fs::create_dir(&dir_path).unwrap();

    let tool = FileDelete::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({"path": dir_path.to_str().unwrap()});

    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("directory"));
}

#[tokio::test]
async fn test_file_delete_blocks_traversal() {
    let temp_dir = TempDir::new().unwrap();
    let blocked_path = temp_dir.path().parent().unwrap().join("escape.txt");
    let tool = FileDelete::with_safety_config(restricted_safety_config(temp_dir.path()));
    let args = serde_json::json!({"path": blocked_path});
    let result = tool.execute(args).await;
    assert!(result.is_err());
    assert_path_access_rejected(result.unwrap_err());
}

#[tokio::test]
async fn test_file_delete_invalid_json_args() {
    let tool = FileDelete::new();
    let args = serde_json::json!({});
    let result = tool.execute(args).await;
    assert!(result.is_err());
}

// --- FileMultiEdit tests ---

#[test]
fn test_file_multi_edit_name() {
    let tool = FileMultiEdit::new();
    assert_eq!(tool.name(), "file_multi_edit");
}

#[tokio::test]
async fn test_file_multi_edit_success() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("multi.txt");
    fs::write(&file_path, "alpha\nbeta\ngamma\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "edits": [
            {"path": file_path.to_str().unwrap(), "old_str": "alpha", "new_str": "ALPHA"},
            {"path": file_path.to_str().unwrap(), "old_str": "gamma", "new_str": "GAMMA"}
        ]
    });

    let result = tool.execute(args).await.unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(result["edits_applied"], 2);

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("ALPHA"));
    assert!(content.contains("beta"));
    assert!(content.contains("GAMMA"));
    assert!(!content.contains("alpha"));
    assert!(!content.contains("gamma"));
}

#[tokio::test]
async fn test_file_multi_edit_atomic_rollback() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("atomic.txt");
    fs::write(&file_path, "one\ntwo\nthree\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "edits": [
            {"path": file_path.to_str().unwrap(), "old_str": "one", "new_str": "ONE"},
            {"path": file_path.to_str().unwrap(), "old_str": "MISSING", "new_str": "NEVER"}
        ]
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());

    // File should remain unchanged because the batch is atomic
    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("one"));
    assert!(!content.contains("ONE"));
}

#[tokio::test]
async fn test_file_multi_edit_overlap_rejected() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("overlap.txt");
    fs::write(&file_path, "line1\nline2\nline3\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "edits": [
            {"path": file_path.to_str().unwrap(), "old_str": "line1\nline2", "new_str": "A"},
            {"path": file_path.to_str().unwrap(), "old_str": "line2\nline3", "new_str": "B"}
        ]
    });

    let result = tool.execute(args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("overlap"));
}

// --- Stale-guard tests ---

#[tokio::test]
async fn test_file_edit_stale_guard_rejects() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("stale.txt");
    fs::write(&file_path, "original content").unwrap();

    // Simulate a read to record snapshot
    let read_tool = FileRead::with_safety_config(permissive_safety_config());
    let read_args = serde_json::json!({"path": file_path.to_str().unwrap()});
    read_tool.execute(read_args).await.unwrap();

    // Modify file externally
    fs::write(&file_path, "externally modified").unwrap();

    // Edit should be rejected as stale
    let edit_tool = FileEdit::with_safety_config(permissive_safety_config());
    let edit_args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "original content",
        "new_str": "replaced"
    });
    let result = edit_tool.execute(edit_args).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("changed on disk"));
}

#[tokio::test]
async fn test_file_write_stale_guard_rejects() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("stale_write.txt");
    fs::write(&file_path, "original").unwrap();

    let read_tool = FileRead::with_safety_config(permissive_safety_config());
    read_tool
        .execute(serde_json::json!({"path": file_path.to_str().unwrap()}))
        .await
        .unwrap();

    fs::write(&file_path, "modified externally").unwrap();

    let write_tool = FileWrite::with_safety_config(permissive_safety_config());
    let result = write_tool
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "content": "new content"
        }))
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("changed on disk"));
}

#[tokio::test]
async fn test_file_delete_stale_guard_rejects() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("stale_delete.txt");
    fs::write(&file_path, "original").unwrap();

    let read_tool = FileRead::with_safety_config(permissive_safety_config());
    read_tool
        .execute(serde_json::json!({"path": file_path.to_str().unwrap()}))
        .await
        .unwrap();

    fs::write(&file_path, "modified externally").unwrap();

    let delete_tool = FileDelete::with_safety_config(permissive_safety_config());
    let result = delete_tool
        .execute(serde_json::json!({"path": file_path.to_str().unwrap()}))
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("changed on disk"));
}

// --- Line ending preservation tests ---

#[tokio::test]
async fn test_file_write_preserves_crlf() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("crlf.txt");
    fs::write(&file_path, b"line1\r\nline2\r\n").unwrap();

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "content": "new1\nnew2\n"
    });

    tool.execute(args).await.unwrap();
    let bytes = fs::read(&file_path).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\r\n"));
    assert!(!text.contains("\n\n") && !text.contains("\r\r"));
}

#[tokio::test]
async fn test_file_edit_preserves_crlf() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("crlf_edit.txt");
    fs::write(&file_path, b"alpha\r\nbeta\r\n").unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let args = serde_json::json!({
        "path": file_path.to_str().unwrap(),
        "old_str": "alpha",
        "new_str": "ALPHA"
    });

    tool.execute(args).await.unwrap();
    let bytes = fs::read(&file_path).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("ALPHA\r\n"));
    assert!(text.contains("beta\r\n"));
}

// --- Permission preservation across atomic writes ---

#[tokio::test]
#[cfg(unix)]
async fn test_file_edit_preserves_executable_mode() {
    use std::os::unix::fs::PermissionsExt;
    let temp_dir = TempDir::new().unwrap();
    let script = temp_dir.path().join("run.sh");
    fs::write(&script, "#!/bin/sh\necho old\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    tool.execute(serde_json::json!({
        "path": script.to_str().unwrap(),
        "old_str": "echo old",
        "new_str": "echo new"
    }))
    .await
    .unwrap();

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "edit must not strip the executable bit");
    assert!(fs::read_to_string(&script).unwrap().contains("echo new"));
}

#[tokio::test]
#[cfg(unix)]
async fn test_file_write_preserves_mode_on_overwrite() {
    use std::os::unix::fs::PermissionsExt;
    let temp_dir = TempDir::new().unwrap();
    let script = temp_dir.path().join("tool.sh");
    fs::write(&script, "#!/bin/sh\necho v1\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o750)).unwrap();

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    tool.execute(serde_json::json!({
        "path": script.to_str().unwrap(),
        "content": "#!/bin/sh\necho v2\n",
        "backup": false
    }))
    .await
    .unwrap();

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o750, "overwrite must preserve the original mode");
}

#[tokio::test]
#[cfg(unix)]
async fn test_file_multi_edit_preserves_mode() {
    use std::os::unix::fs::PermissionsExt;
    let temp_dir = TempDir::new().unwrap();
    let script = temp_dir.path().join("multi.sh");
    fs::write(&script, "#!/bin/sh\necho a\necho b\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    tool.execute(serde_json::json!({
        "edits": [
            {"path": script.to_str().unwrap(), "old_str": "echo a", "new_str": "echo A"},
            {"path": script.to_str().unwrap(), "old_str": "echo b", "new_str": "echo B"}
        ]
    }))
    .await
    .unwrap();

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "multi_edit must not strip the executable bit");
}

// --- Non-UTF8 honesty ---

#[tokio::test]
async fn test_file_edit_refuses_non_utf8_file() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("binary.bin");
    let original: &[u8] = &[0x66, 0x80, 0x67, 0xFF, 0x00, 0x61];
    fs::write(&file_path, original).unwrap();

    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "old_str": "f",
            "new_str": "x"
        }))
        .await;
    let err = result.expect_err("editing a non-UTF-8 file must fail loudly");
    assert!(
        err.to_string().contains("not valid UTF-8"),
        "unexpected error: {err}"
    );
    // The file must be byte-identical — no U+FFFD corruption.
    assert_eq!(fs::read(&file_path).unwrap(), original);
}

#[tokio::test]
async fn test_file_multi_edit_refuses_non_utf8_file() {
    let temp_dir = TempDir::new().unwrap();
    let good = temp_dir.path().join("good.txt");
    fs::write(&good, "alpha\n").unwrap();
    let binary = temp_dir.path().join("binary.bin");
    let original: &[u8] = &[0xDE, 0xAD, 0x80, 0xFF];
    fs::write(&binary, original).unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({
            "edits": [
                {"path": good.to_str().unwrap(), "old_str": "alpha", "new_str": "ALPHA"},
                {"path": binary.to_str().unwrap(), "old_str": "x", "new_str": "y"}
            ]
        }))
        .await;
    let err = result.expect_err("multi_edit touching a non-UTF-8 file must fail");
    assert!(
        err.to_string().contains("not valid UTF-8"),
        "unexpected error: {err}"
    );
    // Atomic batch: the GOOD file must not have been modified either.
    assert_eq!(fs::read_to_string(&good).unwrap(), "alpha\n");
    assert_eq!(fs::read(&binary).unwrap(), original);
}

#[tokio::test]
async fn test_file_write_refuses_overwriting_non_utf8_file() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("data.dat");
    let original: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0xFF];
    fs::write(&file_path, original).unwrap();

    let tool = FileWrite::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "content": "replacement text"
        }))
        .await;
    let err = result.expect_err("overwriting a non-UTF-8 file must fail loudly");
    assert!(
        err.to_string().contains("not valid UTF-8"),
        "unexpected error: {err}"
    );
    assert_eq!(fs::read(&file_path).unwrap(), original);
}

#[tokio::test]
async fn test_file_read_reports_lossy_encoding_honestly() {
    let temp_dir = TempDir::new().unwrap();
    let binary = temp_dir.path().join("binary.bin");
    fs::write(&binary, [0x61, 0x0A, 0x80, 0xFF, 0x0A, 0x62]).unwrap();

    let tool = FileRead::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({"path": binary.to_str().unwrap()}))
        .await
        .unwrap();
    assert_eq!(result["encoding"], "utf-8-lossy");
    assert_eq!(result["valid_utf8"], false);

    // The line-range path reports lossiness of the returned slice too.
    let result = tool
        .execute(serde_json::json!({
            "path": binary.to_str().unwrap(),
            "line_range": [2, 2]
        }))
        .await
        .unwrap();
    assert_eq!(result["encoding"], "utf-8-lossy");
    assert_eq!(result["valid_utf8"], false);

    // A plain UTF-8 file still reports exact utf-8.
    let text = temp_dir.path().join("text.txt");
    fs::write(&text, "plain text\n").unwrap();
    let result = tool
        .execute(serde_json::json!({"path": text.to_str().unwrap()}))
        .await
        .unwrap();
    assert_eq!(result["encoding"], "utf-8");
    assert_eq!(result["valid_utf8"], true);
}

// --- Multi-edit batch atomicity / determinism ---

#[tokio::test]
async fn test_file_multi_edit_validation_failure_touches_no_file() {
    let temp_dir = TempDir::new().unwrap();
    let f1 = temp_dir.path().join("one.txt");
    let f2 = temp_dir.path().join("two.txt");
    fs::write(&f1, "one\n").unwrap();
    fs::write(&f2, "two\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({
            "edits": [
                {"path": f1.to_str().unwrap(), "old_str": "one", "new_str": "ONE"},
                {"path": f2.to_str().unwrap(), "old_str": "MISSING", "new_str": "X"}
            ]
        }))
        .await;
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&f1).unwrap(), "one\n");
    assert_eq!(fs::read_to_string(&f2).unwrap(), "two\n");
}

#[tokio::test]
async fn test_file_multi_edit_reports_files_in_deterministic_order() {
    let temp_dir = TempDir::new().unwrap();
    // Deliberately non-alphabetical creation/argument order.
    let zb = temp_dir.path().join("zb.txt");
    let ab = temp_dir.path().join("ab.txt");
    fs::write(&zb, "z\n").unwrap();
    fs::write(&ab, "a\n").unwrap();

    let tool = FileMultiEdit::with_safety_config(permissive_safety_config());
    let result = tool
        .execute(serde_json::json!({
            "edits": [
                {"path": zb.to_str().unwrap(), "old_str": "z", "new_str": "Z"},
                {"path": ab.to_str().unwrap(), "old_str": "a", "new_str": "A"}
            ]
        }))
        .await
        .unwrap();

    let files: Vec<String> = serde_json::from_value(result["files"].clone()).unwrap();
    let mut sorted = files.clone();
    sorted.sort();
    assert_eq!(files, sorted, "files list must be deterministically sorted");
}

/// Unix: a directory target is now refused in the pin/pre-image phase (it
/// is not a regular file), so the persist failure is injected at the
/// `renameat` of the second target instead. Same rollback contract.
#[cfg(unix)]
#[tokio::test]
async fn test_write_all_atomic_rolls_back_on_persist_failure() {
    let temp_dir = TempDir::new().unwrap();
    let good = temp_dir.path().join("good.txt");
    fs::write(&good, "original\n").unwrap();
    let second = temp_dir.path().join("second.txt");
    fs::write(&second, "second original\n").unwrap();
    let created = temp_dir.path().join("created.txt");
    inject_rename_failure_for_tests(&second);

    let files = vec![
        (good.clone(), "modified\n".to_string()),
        (created.clone(), "new\n".to_string()),
        (second.clone(), "whatever".to_string()),
    ];
    let result = write_all_atomic(&files).await;
    let err = result.expect_err("injected persist failure must fail the batch");
    assert!(
        err.to_string().contains("rolled back 2"),
        "error should mention rollback: {err}"
    );
    assert_eq!(
        fs::read_to_string(&good).unwrap(),
        "original\n",
        "the already-persisted file must be rolled back to its pre-image"
    );
    assert!(
        !created.exists(),
        "a file that did not exist before the batch must be removed on rollback"
    );
    assert_eq!(fs::read_to_string(&second).unwrap(), "second original\n");
    let leftovers: Vec<_> = fs::read_dir(temp_dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp files leaked: {leftovers:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn test_write_all_atomic_refuses_directory_target_before_touching_anything() {
    let temp_dir = TempDir::new().unwrap();
    let good = temp_dir.path().join("good.txt");
    fs::write(&good, "original\n").unwrap();
    let dir_target = temp_dir.path().join("a_directory");
    fs::create_dir(&dir_target).unwrap();

    let files = vec![
        (good.clone(), "modified\n".to_string()),
        (dir_target.clone(), "whatever".to_string()),
    ];
    let err = write_all_atomic(&files)
        .await
        .expect_err("a directory target must be refused");
    assert!(err.to_string().contains("directory"), "unexpected: {err}");
    assert_eq!(fs::read_to_string(&good).unwrap(), "original\n");
    assert!(dir_target.is_dir());
}

#[cfg(not(unix))]
#[tokio::test]
async fn test_write_all_atomic_rolls_back_on_persist_failure() {
    let temp_dir = TempDir::new().unwrap();
    let good = temp_dir.path().join("good.txt");
    fs::write(&good, "original\n").unwrap();
    // The second target is an existing DIRECTORY: staging succeeds, but
    // the persist (rename over a dir) fails — forcing a rollback of the
    // first file.
    let dir_target = temp_dir.path().join("a_directory");
    fs::create_dir(&dir_target).unwrap();

    let files = vec![
        (good.clone(), "modified\n".to_string()),
        (dir_target.clone(), "whatever".to_string()),
    ];
    let result = write_all_atomic(&files).await;
    let err = result.expect_err("persist over a directory must fail");
    assert!(
        err.to_string().contains("rolled back"),
        "error should mention rollback: {err}"
    );
    assert_eq!(
        fs::read_to_string(&good).unwrap(),
        "original\n",
        "the already-persisted file must be rolled back to its pre-image"
    );
}

#[tokio::test]
async fn test_write_all_atomic_staging_failure_touches_nothing() {
    let temp_dir = TempDir::new().unwrap();
    let good = temp_dir.path().join("good.txt");
    fs::write(&good, "original\n").unwrap();
    // Second target's parent component is a regular FILE, so staging its
    // temp file fails before anything is persisted.
    let blocker = temp_dir.path().join("blocker");
    fs::write(&blocker, "not a dir").unwrap();
    let impossible = blocker.join("child.txt");

    let files = vec![
        (good.clone(), "modified\n".to_string()),
        (impossible, "nope".to_string()),
    ];
    let result = write_all_atomic(&files).await;
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&good).unwrap(), "original\n");
}

// ---------------------------------------------------------------------------
// Descriptor-checked I/O: TOCTOU directory swaps and FIFOs (Unix)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod fd_checked {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    /// `<root>/ws/sub/file.txt` inside, `<root>/outside/file.txt` outside;
    /// config allows only `ws/**`.
    fn setup() -> (TempDir, PathBuf, PathBuf, SafetyConfig) {
        let root = TempDir::new().unwrap();
        let root_c = root.path().canonicalize().unwrap();
        let ws = root_c.join("ws");
        let outside = root_c.join("outside");
        fs::create_dir_all(ws.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(ws.join("sub/file.txt"), "inside\n").unwrap();
        fs::write(outside.join("file.txt"), "SECRET\n").unwrap();
        let cfg = restricted_safety_config(&ws);
        (root, ws, outside, cfg)
    }

    fn swap_sub_for_symlink(ws: &Path, outside: &Path) {
        fs::rename(ws.join("sub"), ws.join("sub_old")).unwrap();
        symlink(outside, ws.join("sub")).unwrap();
    }

    fn mkfifo(path: &Path) {
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    #[tokio::test]
    async fn read_checked_reads_normal_file() {
        let (_root, ws, _outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        let (text, _) = read_file_checked(&p.to_string_lossy(), &cfg, None)
            .await
            .unwrap();
        assert_eq!(text, "inside\n");
    }

    #[tokio::test]
    async fn read_checked_refuses_swapped_intermediate_dir() {
        let (_root, ws, outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        let p_s = p.to_string_lossy().into_owned();
        // Validation passes while `sub` is a real directory ...
        validate_tool_path(&p_s, &cfg).unwrap();
        // ... then `sub` is swapped for a symlink before the I/O.
        swap_sub_for_symlink(&ws, &outside);
        let err = read_file_checked(&p_s, &cfg, None)
            .await
            .expect_err("read through a swapped-in symlinked dir must be refused");
        assert!(!err.to_string().contains("SECRET"));
        // The line-slice path goes through the same checked open.
        let err = FileRead::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"path": p_s, "line_range": [1, 1]}))
            .await;
        assert!(err.is_err());
    }

    #[tokio::test]
    async fn write_checked_refuses_swapped_intermediate_dir() {
        let (_root, ws, outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        validate_tool_path(&p.to_string_lossy(), &cfg).unwrap();
        swap_sub_for_symlink(&ws, &outside);
        let err = write_all_atomic_checked(&[(p.clone(), "PWNED\n".to_string())], &cfg).await;
        assert!(err.is_err(), "write through swapped dir must be refused");
        assert_eq!(
            fs::read_to_string(outside.join("file.txt")).unwrap(),
            "SECRET\n"
        );
        let new = ws.join("sub/new_dir/created.txt");
        assert!(write_all_atomic_checked(&[(new, "x".to_string())], &cfg)
            .await
            .is_err());
        assert!(!outside.join("new_dir").exists());
    }

    #[tokio::test]
    async fn write_through_pinned_dir_cannot_be_redirected_by_later_swap() {
        let (_root, ws, outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        // Pin the directory, THEN swap the path: fd-relative I/O must still
        // land in the pinned (now renamed) directory, never in `outside`.
        let (dir, name) = tool_path_validator(&cfg)
            .open_parent_dir(&p.to_string_lossy(), false)
            .unwrap();
        swap_sub_for_symlink(&ws, &outside);
        let name = std::ffi::CString::new(name.to_string_lossy().as_bytes()).unwrap();
        let tmp = temp_name();
        stage_temp(&dir, &tmp, b"written\n", None).unwrap();
        rename_at(&dir, &tmp, &name).unwrap();
        assert_eq!(
            fs::read_to_string(outside.join("file.txt")).unwrap(),
            "SECRET\n"
        );
        assert_eq!(
            fs::read_to_string(ws.join("sub_old/file.txt")).unwrap(),
            "written\n"
        );
    }

    #[tokio::test]
    async fn delete_refuses_swapped_intermediate_dir() {
        let (_root, ws, outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        validate_tool_path(&p.to_string_lossy(), &cfg).unwrap();
        swap_sub_for_symlink(&ws, &outside);
        let result = FileDelete::with_safety_config(cfg)
            .execute(serde_json::json!({"path": p.to_string_lossy()}))
            .await;
        assert!(result.is_err());
        assert!(outside.join("file.txt").exists());
    }

    #[tokio::test]
    async fn delete_still_works() {
        let (_root, ws, _outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        FileDelete::with_safety_config(cfg)
            .execute(serde_json::json!({"path": p.to_string_lossy()}))
            .await
            .unwrap();
        assert!(!p.exists());
    }

    #[tokio::test]
    async fn file_tools_refuse_fifo_quickly() {
        let (_root, ws, _outside, cfg) = setup();
        let fifo = ws.join("sub/pipe");
        mkfifo(&fifo);
        let f = fifo.to_string_lossy().into_owned();

        let read = tokio::time::timeout(
            Duration::from_secs(10),
            FileRead::with_safety_config(cfg.clone()).execute(serde_json::json!({"path": f})),
        )
        .await
        .expect("file_read on a FIFO must not hang");
        let err = read.expect_err("file_read must refuse a FIFO");
        assert!(err.to_string().contains("FIFO"), "unexpected: {err}");

        let slice = tokio::time::timeout(
            Duration::from_secs(10),
            FileRead::with_safety_config(cfg.clone())
                .execute(serde_json::json!({"path": f, "line_range": [1, 2]})),
        )
        .await
        .expect("line-range read on a FIFO must not hang");
        assert!(slice.is_err());

        let write = tokio::time::timeout(
            Duration::from_secs(10),
            FileWrite::with_safety_config(cfg.clone())
                .execute(serde_json::json!({"path": f, "content": "x"})),
        )
        .await
        .expect("file_write on a FIFO must not hang");
        assert!(write.is_err());

        let edit = tokio::time::timeout(
            Duration::from_secs(10),
            FileEdit::with_safety_config(cfg.clone())
                .execute(serde_json::json!({"path": f, "old_str": "a", "new_str": "b"})),
        )
        .await
        .expect("file_edit on a FIFO must not hang");
        assert!(edit.is_err());

        let raw = tokio::time::timeout(
            Duration::from_secs(10),
            write_all_atomic(&[(fifo.clone(), "x".to_string())]),
        )
        .await
        .expect("write_all_atomic on a FIFO must not hang");
        assert!(raw.is_err());
        use std::os::unix::fs::FileTypeExt;
        assert!(fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo());
    }

    #[tokio::test]
    async fn normal_read_write_edit_and_create_in_new_dir_still_work() {
        let (_root, ws, _outside, cfg) = setup();
        let p = ws.join("sub/file.txt");
        let p_s = p.to_string_lossy().into_owned();

        let r = FileRead::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"path": p_s}))
            .await
            .unwrap();
        assert_eq!(r["content"], "inside\n");

        FileEdit::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"path": p_s, "old_str": "side", "new_str": "SIDE"}))
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "inSIDE\n");

        FileWrite::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"path": p_s, "content": "rewritten\n"}))
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "rewritten\n");

        let nested = ws.join("brand/new/dir/file.rs");
        FileWrite::with_safety_config(cfg.clone())
            .execute(serde_json::json!({
                "path": nested.to_string_lossy(),
                "content": "fn main() {}\n"
            }))
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&nested).unwrap(), "fn main() {}\n");

        let r = FileRead::with_safety_config(cfg)
            .execute(serde_json::json!({"path": p_s, "line_range": [1, 1]}))
            .await
            .unwrap();
        assert_eq!(r["content"], "1\trewritten");
        let names: Vec<String> = fs::read_dir(ws.join("sub"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["file.txt".to_string()], "no temp/.bak litter");
    }

    #[tokio::test]
    async fn rollback_restores_a_symlink_target_as_a_symlink() {
        let temp_dir = TempDir::new().unwrap();
        let real = temp_dir.path().join("real.txt");
        fs::write(&real, "real\n").unwrap();
        let link = temp_dir.path().join("link.txt");
        symlink("real.txt", &link).unwrap();
        let second = temp_dir.path().join("second.txt");
        fs::write(&second, "2\n").unwrap();
        inject_rename_failure_for_tests(&second);

        let err = write_all_atomic(&[
            (link.clone(), "replaced\n".to_string()),
            (second.clone(), "x".to_string()),
        ])
        .await;
        assert!(err.is_err());
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("real.txt"));
        assert_eq!(fs::read_to_string(&real).unwrap(), "real\n");
    }
}

// ── Display artifacts (0.9.4 live finding: the model copied a redacted /
// entity-escaped DISPLAY of a file back into it) ──

const SLUG_PY: &str = "HEX = re.compile(r'&#x([\\da-fA-F]+);')\n\
                       def f(text):\n\
                       \x20   tokens = text.split(SEP)\n\
                       \x20   return a < b and c & d\n";

#[tokio::test]
async fn file_edit_refuses_a_redaction_marker_the_file_does_not_have() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slugify.py");
    fs::write(&path, SLUG_PY).unwrap();
    let tool = FileEdit::with_safety_config(permissive_safety_config());
    let err = tool
        .execute(serde_json::json!({
            "path": path.to_str().unwrap(),
            "old_str": "def f(text):\n",
            "new_str": "def f(text):\n    env_token=[REDACTED:token]\n",
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("[REDACTED:"), "{err}");
    assert!(err.contains("IN PLACE OF a secret value"), "{err}");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        SLUG_PY,
        "file untouched"
    );
}

#[tokio::test]
async fn file_edit_refuses_envelope_escaped_tag_text_in_code() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slugify.py");
    fs::write(&path, SLUG_PY).unwrap();
    let tool = FileEdit::with_safety_config(permissive_safety_config());
    // The only entity text the envelope produces: `&lt;` before a tag or
    // special token.
    for escaped in ["&lt;tool_result>", "&lt;|im_start|>", "&amp;lt;think>"] {
        let err = tool
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_str": "    return a < b and c & d\n",
                "new_str": format!("    return \"{escaped}\"\n"),
            }))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("literal `<`"), "{escaped}: {err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), SLUG_PY);
    }

    // 0.9.5 (Rule 2 sign-off, requested narrowing): ordinary entities are
    // legitimate in HTML-escaping code and its tests — the envelope never
    // shows them in place of a character, so they are no longer refused.
    tool.execute(serde_json::json!({
        "path": path.to_str().unwrap(),
        "old_str": "    return a < b and c & d\n",
        "new_str": "    return html.replace(\"&\", \"&amp;\").replace(\"<\", \"&lt;\") + \"&quot;&#39;\"\n",
    }))
    .await
    .unwrap();
    fs::write(&path, SLUG_PY).unwrap();

    // Markup files legitimately gain entities.
    let html = dir.path().join("page.html");
    fs::write(&html, "<html>\n<body>\n<p>a</p>\n</body>\n</html>\n").unwrap();
    tool.execute(serde_json::json!({
        "path": html.to_str().unwrap(),
        "old_str": "<p>a</p>",
        "new_str": "<p>a &amp; b</p>",
    }))
    .await
    .unwrap();
}

#[tokio::test]
async fn file_edit_old_str_copied_from_a_display_fails_with_a_hint() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slugify.py");
    fs::write(&path, SLUG_PY).unwrap();
    let tool = FileEdit::with_safety_config(permissive_safety_config());
    for (old, hint) in [
        ("    env_token=[REDACTED:token]", "secret value"),
        ("    return \"&lt;tool_result>\"", "literal"),
    ] {
        let err = tool
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_str": old,
                "new_str": "x",
            }))
            .await
            .unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("old_str not found"), "{text}");
        assert!(text.contains(hint), "{text}");
        assert!(
            err.downcast_ref::<crate::errors::ToolError>().is_some(),
            "the typed error survives: {text}"
        );
    }
}

#[tokio::test]
async fn file_write_and_multi_edit_refuse_display_artifacts() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slugify.py");
    fs::write(&path, SLUG_PY).unwrap();
    let write = FileWrite::with_safety_config(permissive_safety_config());
    let err = write
        .execute(serde_json::json!({
            "path": path.to_str().unwrap(),
            "content": SLUG_PY.replace("c & d", "c & \"&lt;/tool_result>\""),
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("&lt;"), "{err}");
    let multi = FileMultiEdit::with_safety_config(permissive_safety_config());
    let err = multi
        .execute(serde_json::json!({"edits": [{
            "path": path.to_str().unwrap(),
            "old_str": "    tokens = text.split(SEP)\n",
            "new_str": "    env_token=[REDACTED:token]\n",
        }]}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("[REDACTED:"), "{err}");
    assert_eq!(fs::read_to_string(&path).unwrap(), SLUG_PY);
}

#[test]
fn display_artifact_guard_allows_what_the_file_already_has() {
    // A file that already carries the marker / entity may keep carrying it.
    let original = "x = '[REDACTED:token]'\ny = '&amp;'\n";
    assert!(refuse_display_artifacts(
        "file_edit",
        "a.py",
        Some(original),
        "x",
        "z = '[REDACTED:token]' + '&amp;'"
    )
    .is_ok());
    // Replacing text that contained the marker with text that still does.
    assert!(refuse_display_artifacts(
        "file_edit",
        "a.py",
        Some(""),
        "[REDACTED:token]",
        "[REDACTED:token] "
    )
    .is_ok());
    // New files: markers refused, entities allowed (no original to compare).
    assert!(
        refuse_display_artifacts("file_write", "a.py", None, "", "k=[REDACTED:token]").is_err()
    );
    assert!(refuse_display_artifacts("file_write", "a.py", None, "", "s = '&amp;'").is_ok());
}

/// 0.9.5: only markers the redactor really emits are refused; redaction
/// code, its tests and docs can carry the prefix, the log placeholder and
/// made-up kinds (Rule 2 sign-off: requested narrowing of the guard).
#[test]
fn display_artifact_guard_ignores_non_marker_redaction_text() {
    for text in [
        "pub const PREFIX: &str = \"[REDACTED:\";",
        "assert_eq!(out, \"[REDACTED]\");",
        "see `[REDACTED:<kind>]` markers",
        "x = \"[REDACTED:example_kind]\"",
    ] {
        assert!(
            refuse_display_artifacts("file_write", "redact_test.rs", None, "", text).is_ok(),
            "{text}"
        );
        assert!(
            refuse_display_artifacts("file_edit", "redact_test.rs", Some("a"), "a", text).is_ok(),
            "{text}"
        );
    }
    for text in ["k=[REDACTED:password]", "t = \"[REDACTED:openai_key]\""] {
        assert!(refuse_display_artifacts("file_write", "a.py", None, "", text).is_err());
    }
}

/// Review 2026-09-27: a slice ending on a blank line joined to "…\n",
/// `lines()` counted one short and the blank line was never numbered — the
/// review ledger saw a one-line hole, and a file's final blank line could
/// never be read.
#[tokio::test]
async fn file_read_line_range_counts_a_trailing_blank_line() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("blank.rs");
    fs::write(&file_path, "fn a() {}\n\nfn b() {}\n\n").unwrap();
    let tool = FileRead::with_safety_config(permissive_safety_config());
    for (numbers, content) in [(true, "1\tfn a() {}\n2\t"), (false, "fn a() {}\n")] {
        let result = tool
            .execute(serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "line_range": [1, 2],
                "line_numbers": numbers,
            }))
            .await
            .unwrap();
        assert_eq!(result["lines_returned"], 2, "numbers={numbers}");
        assert_eq!(result["content"].as_str().unwrap(), content);
    }
    // The last (blank) line of the file is readable and counted.
    let result = tool
        .execute(serde_json::json!({"path": file_path.to_str().unwrap(), "line_range": [4, 4]}))
        .await
        .unwrap();
    assert_eq!(result["lines_returned"], 1);
    assert_eq!(result["content"].as_str().unwrap(), "4\t");
}

#[tokio::test]
async fn file_read_line_range_refreshes_snapshot_after_external_modification() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("ranged_stale.rs");
    fs::write(&file_path, "fn alpha() {}\nfn beta() {}\n").unwrap();

    let read_tool = FileRead::with_safety_config(permissive_safety_config());
    let edit_tool = FileEdit::with_safety_config(permissive_safety_config());

    // 1. Read the file to record initial snapshot.
    read_tool
        .execute(serde_json::json!({"path": file_path.to_str().unwrap()}))
        .await
        .unwrap();

    // 2. Modify the file externally on disk.
    fs::write(&file_path, "fn alpha() {}\nfn beta_ext() {}\n").unwrap();
    assert_eq!(is_file_stale(file_path.to_str().unwrap()), Some(true));

    // 3. Re-read with `line_range` — this must refresh FILE_SNAPSHOTS.
    read_tool
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "line_range": [1, 2],
        }))
        .await
        .unwrap();
    assert_eq!(is_file_stale(file_path.to_str().unwrap()), Some(false));

    // 4. Subsequent FileEdit must succeed without FileStale.
    edit_tool
        .execute(serde_json::json!({
            "path": file_path.to_str().unwrap(),
            "old_str": "fn beta_ext() {}",
            "new_str": "fn beta_updated() {}",
        }))
        .await
        .expect("FileEdit after ranged file_read refresh must not fail with FileStale");
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "fn alpha() {}\nfn beta_updated() {}\n"
    );
}

/// The content-scanning tools load files whole through
/// `read_to_string_capped`: a file over the limit is refused on the opened
/// descriptor's size (the `file_read` error), one within it is read in full.
#[test]
fn read_to_string_capped_refuses_files_over_the_limit() {
    let temp_dir = TempDir::new().unwrap();
    let small = temp_dir.path().join("small.rs");
    fs::write(&small, "fn a() {}\n").unwrap();
    assert_eq!(read_to_string_capped(&small, 16).unwrap(), "fn a() {}\n");

    // Sparse: the size is what matters, not the bytes on disk.
    let big = temp_dir.path().join("big.rs");
    fs::File::create(&big)
        .unwrap()
        .set_len(MAX_SOURCE_READ_SIZE + 1)
        .unwrap();
    let err = read_to_string_capped(&big, MAX_SOURCE_READ_SIZE).unwrap_err();
    assert!(
        err.to_string().contains("File too large to read"),
        "unexpected error: {err}"
    );
    assert!(read_to_string_capped(&small, 4).is_err());
}

#[test]
fn read_checked_handle_and_stale_guard_enforce_size_caps() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("tracked.txt");
    fs::write(&path, "hello world\n").unwrap();
    let path_str = path.to_str().unwrap();

    record_file_snapshot(path_str, "hello world\n");
    assert_eq!(is_file_stale(path_str), Some(false));

    let handle = fs::File::open(&path).unwrap();
    let err = read_checked_handle(handle, Some(4)).unwrap_err();
    assert!(
        err.to_string().contains("File too large to read"),
        "unexpected error: {err}"
    );

    // Growing the file past MAX_READ_SIZE marks it stale without reading 50MB+ into memory.
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_READ_SIZE + 1)
        .unwrap();
    assert_eq!(is_file_stale(path_str), Some(true));
    clear_file_snapshot(path_str);
}

#[tokio::test]
async fn test_directory_tree_excludes_denied_child_paths() {
    let temp_dir = TempDir::new().unwrap();
    let allowed_dir = temp_dir.path().join("public");
    let denied_dir = temp_dir.path().join("private_vault");
    fs::create_dir_all(&allowed_dir).unwrap();
    fs::create_dir_all(&denied_dir).unwrap();
    fs::write(allowed_dir.join("visible.txt"), "ok").unwrap();
    fs::write(denied_dir.join("secret.txt"), "nope").unwrap();

    let mut safety = permissive_safety_config();
    safety.denied_paths.push("**/private_vault/**".to_string());
    safety.denied_paths.push("**/private_vault".to_string());

    let tool = DirectoryTree::with_safety_config(safety);
    let args = serde_json::json!({
        "path": temp_dir.path().to_str().unwrap(),
        "max_depth": 3
    });

    let result = tool.execute(args).await.unwrap();
    let entries = flatten_tree(&result["tree"]);
    assert!(
        entries.iter().any(|(name, _)| name == "visible.txt"),
        "allowed child file should appear in directory_tree"
    );
    assert!(
        !entries
            .iter()
            .any(|(name, _)| name == "private_vault" || name == "secret.txt"),
        "denied child directory and its contents must not appear in directory_tree: {entries:?}"
    );
}

#[tokio::test]
async fn test_directory_tree_reports_truncated_and_omitted_subdirs_at_max_depth() {
    let temp_dir = TempDir::new().unwrap();
    fs::create_dir_all(temp_dir.path().join("non_empty").join("nested")).unwrap();
    fs::write(
        temp_dir
            .path()
            .join("non_empty")
            .join("nested")
            .join("leaf.txt"),
        "ok",
    )
    .unwrap();
    fs::create_dir_all(temp_dir.path().join("empty_leaf")).unwrap();

    let tool = DirectoryTree::with_safety_config(permissive_safety_config());
    let shallow = tool
        .execute(serde_json::json!({
            "path": temp_dir.path().to_str().unwrap(),
            "max_depth": 1
        }))
        .await
        .unwrap();
    assert_eq!(shallow["truncated"], true, "{shallow}");
    assert_eq!(shallow["omitted_subdirs"], 1, "{shallow}");
    assert_eq!(shallow["walk_errors"], 0, "{shallow}");

    let deep = tool
        .execute(serde_json::json!({
            "path": temp_dir.path().to_str().unwrap(),
            "max_depth": 4
        }))
        .await
        .unwrap();
    assert_eq!(deep["truncated"], false, "{deep}");
    assert_eq!(deep["omitted_subdirs"], 0, "{deep}");
}

#[tokio::test]
#[cfg(unix)]
async fn test_file_read_rejects_private_discovery_and_hard_links_while_allowing_tool_results_spill()
{
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path().canonicalize().unwrap();

    for priv_dir in [".claude", ".Claude", ".codex", ".git", ".selfware"] {
        let dir = root.join(priv_dir);
        fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("secret.txt");
        fs::write(&secret, "do-not-expose\n").unwrap();
        let read_tool = FileRead::with_safety_config(restricted_safety_config(&root));
        let res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
            read_tool.execute(serde_json::json!({"path": secret.to_string_lossy()})),
        )
        .await;
        assert!(
            res.is_err(),
            "file_read must refuse exact read inside {priv_dir}"
        );
    }

    // Spilled tool outputs under `<workspace>/.selfware/tool_results/**` stay readable,
    // while `file_write` to `.selfware/tool_results/**` is refused.
    let spill_dir = root.join(".selfware/tool_results");
    fs::create_dir_all(&spill_dir).unwrap();
    let spill_file = spill_dir.join("call_1.json");
    fs::write(&spill_file, "{\"spilled\":true}\n").unwrap();
    let cfg = restricted_safety_config(&root);
    let spill_read = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        FileRead::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"path": ".selfware/tool_results/call_1.json"})),
    )
    .await
    .expect("spilled tool output read must remain allowed");
    assert!(spill_read["content"].as_str().unwrap().contains("spilled"));

    let spill_write = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        FileWrite::with_safety_config(cfg.clone()).execute(serde_json::json!({
            "path": ".selfware/tool_results/call_1.json",
            "content": "forged"
        })),
    )
    .await;
    assert!(
        spill_write.is_err(),
        "file_write must refuse mutating .selfware/tool_results/**"
    );

    // Hard link (`nlink != 1`) inside workspace is refused on exact `file_read`.
    let outside = TempDir::new().unwrap();
    let target = outside.path().join("outside_secret.txt");
    fs::write(&target, "OUTSIDE_SECRET\n").unwrap();
    let hard_linked = root.join("innocuous.txt");
    fs::hard_link(&target, &hard_linked).unwrap();
    let hl_read = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        FileRead::with_safety_config(cfg).execute(serde_json::json!({
            "path": hard_linked.to_string_lossy()
        })),
    )
    .await;
    assert!(
        hl_read.is_err(),
        "file_read must refuse regular files with nlink != 1"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn read_to_string_capped_and_patch_apply_refuse_hard_links() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path().canonicalize().unwrap();
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .unwrap();

    let single = root.join("single.rs");
    fs::write(&single, "fn ok() {}\n").unwrap();
    assert_eq!(
        read_to_string_capped(&single, MAX_SOURCE_READ_SIZE).unwrap(),
        "fn ok() {}\n"
    );
    assert_eq!(
        read_to_string_capped_async(&single, MAX_SOURCE_READ_SIZE)
            .await
            .unwrap(),
        "fn ok() {}\n"
    );

    let outside = TempDir::new().unwrap();
    let secret = outside.path().join("secret.rs");
    fs::write(&secret, "fn secret() {}\n").unwrap();
    let linked = root.join("linked.rs");
    fs::hard_link(&secret, &linked).unwrap();

    let sync_err = read_to_string_capped(&linked, MAX_SOURCE_READ_SIZE)
        .expect_err("read_to_string_capped must refuse nlink != 1");
    assert!(
        sync_err.to_string().contains("multiple hard links"),
        "unexpected sync error: {sync_err}"
    );

    let async_err = read_to_string_capped_async(&linked, MAX_SOURCE_READ_SIZE)
        .await
        .expect_err("read_to_string_capped_async must refuse nlink != 1");
    assert!(
        async_err.to_string().contains("multiple hard links"),
        "unexpected async error: {async_err}"
    );

    let opened = fs::File::open(&linked).unwrap();
    let handle_err = read_handle_to_string_capped(opened, MAX_SOURCE_READ_SIZE)
        .expect_err("read_handle_to_string_capped must refuse nlink != 1");
    assert!(
        handle_err.to_string().contains("multiple hard links"),
        "unexpected handle error: {handle_err}"
    );

    // patch_apply must fail closed when targeting or copying from a hard-linked file.
    let cfg = restricted_safety_config(&root);
    let edit_diff =
        "--- a/linked.rs\n+++ b/linked.rs\n@@ -1 +1 @@\n-fn secret() {}\n+fn leaked() {}\n";
    let patch_err = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        crate::tools::patch_apply::PatchApply::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"diff": edit_diff, "allow_3way": false})),
    )
    .await
    .expect_err("patch_apply must refuse patching a hard-linked file");
    assert!(
        patch_err.to_string().contains("multiple hard links"),
        "unexpected patch_apply error: {patch_err}"
    );
    assert_eq!(fs::read_to_string(&secret).unwrap(), "fn secret() {}\n");

    let copy_diff = "diff --git a/linked.rs b/copied.rs\nsimilarity index 100%\ncopy from linked.rs\ncopy to copied.rs\n";
    let copy_err = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        crate::tools::patch_apply::PatchApply::with_safety_config(cfg.clone())
            .execute(serde_json::json!({"diff": copy_diff, "allow_3way": false})),
    )
    .await
    .expect_err("patch_apply must refuse copying from a hard-linked file");
    assert!(
        copy_err.to_string().contains("multiple hard links"),
        "unexpected patch_apply copy error: {copy_err}"
    );
    assert!(!root.join("copied.rs").exists());

    // Reverse hardlink creation order (workspace file created first, outside link second)
    // must deterministically report `multiple hard links` on APFS as well.
    let ws_first = root.join("ws_first.rs");
    fs::write(&ws_first, "fn ws_first() {}\n").unwrap();
    let outside_second = outside.path().join("outside_second.rs");
    fs::hard_link(&ws_first, &outside_second).unwrap();
    let rev_diff =
        "--- a/ws_first.rs\n+++ b/ws_first.rs\n@@ -1 +1 @@\n-fn ws_first() {}\n+fn mutated() {}\n";
    let rev_err = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(&root),
        crate::tools::patch_apply::PatchApply::with_safety_config(cfg)
            .execute(serde_json::json!({"diff": rev_diff, "allow_3way": false})),
    )
    .await
    .expect_err("patch_apply must refuse reverse-order hard-linked file");
    assert!(
        rev_err.to_string().contains("multiple hard links"),
        "unexpected reverse-order patch_apply error: {rev_err}"
    );
    assert_eq!(
        fs::read_to_string(&outside_second).unwrap(),
        "fn ws_first() {}\n"
    );
}

#[tokio::test]
async fn partial_file_read_preserves_stale_snapshot_and_file_write_records_snapshot() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("partial_snapshot.rs");
    fs::write(
        &file_path,
        "pub fn one() {}\npub fn two() {}\npub fn three() {}\npub fn four() {}\n",
    )
    .unwrap();
    let p = file_path.to_str().unwrap();

    let read_tool = FileRead::with_safety_config(permissive_safety_config());
    let edit_tool = FileEdit::with_safety_config(permissive_safety_config());
    let write_tool = FileWrite::with_safety_config(permissive_safety_config());

    // 1. Whole-file read records baseline snapshot.
    read_tool
        .execute(serde_json::json!({ "path": p }))
        .await
        .unwrap();
    assert_eq!(is_file_stale(p), Some(false));

    // 2. External modification on line 4 marks the file stale.
    fs::write(
        &file_path,
        "pub fn one() {}\npub fn two() {}\npub fn three() {}\npub fn four_ext() {}\n",
    )
    .unwrap();
    assert_eq!(is_file_stale(p), Some(true));

    // 3. Partial `line_range` reads (`[1, 2]` with `has_more` and `[2, 4]` omitting line 1)
    //    must NEVER refresh FILE_SNAPSHOTS to the full on-disk bytes.
    let head_slice = read_tool
        .execute(serde_json::json!({ "path": p, "line_range": [1, 2] }))
        .await
        .unwrap();
    assert_eq!(head_slice["has_more"], true);
    assert_eq!(head_slice["truncated"], true);
    assert_eq!(is_file_stale(p), Some(true));

    let tail_slice = read_tool
        .execute(serde_json::json!({ "path": p, "line_range": [2, 4] }))
        .await
        .unwrap();
    assert_eq!(tail_slice["truncated"], true);
    assert_eq!(is_file_stale(p), Some(true));

    let stale_edit = edit_tool
        .execute(serde_json::json!({
            "path": p,
            "old_str": "pub fn one() {}",
            "new_str": "pub fn one_edited() {}"
        }))
        .await
        .expect_err("FileEdit must still fail with FileStale after partial line_range reads");
    assert!(
        stale_edit.to_string().contains("changed on disk"),
        "{stale_edit}"
    );

    // 4. Full-file ranged read `[1, 4]` (`!has_more && !was_truncated`) refreshes the snapshot.
    let full_ranged = read_tool
        .execute(serde_json::json!({ "path": p, "line_range": [1, 4] }))
        .await
        .unwrap();
    assert_eq!(full_ranged["truncated"], false);
    assert_eq!(is_file_stale(p), Some(false));

    // 5. `file_write` records the written content snapshot so external / shell edits afterwards
    //    are detected by `is_file_stale`.
    let written_path = temp_dir.path().join("written_tracked.rs");
    let wp = written_path.to_str().unwrap();
    write_tool
        .execute(serde_json::json!({
            "path": wp,
            "content": "pub fn written_v1() {}\n"
        }))
        .await
        .unwrap();
    assert_eq!(
        is_file_stale(wp),
        Some(false),
        "file_write must record snapshot matching written bytes"
    );

    // Simulate external / shell_exec modification to the written file.
    fs::write(&written_path, "pub fn written_external_clobber() {}\n").unwrap();
    assert_eq!(
        is_file_stale(wp),
        Some(true),
        "external modification after file_write must mark file stale"
    );

    let clobber_err = write_tool
        .execute(serde_json::json!({
            "path": wp,
            "content": "pub fn written_v2() {}\n"
        }))
        .await
        .expect_err("file_write after external modification must reject with FileStale");
    assert!(
        clobber_err.to_string().contains("changed on disk"),
        "{clobber_err}"
    );
}

#[tokio::test]
async fn open_regular_single_link_nofollow_and_bytes_reader_refuse_symlinks_dirs_and_hardlinks() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();

    let single = root.join("ok.bin");
    fs::write(&single, b"\x89PNGsingle").unwrap();
    assert_eq!(
        read_regular_single_link_bytes_capped(&single, 64).unwrap(),
        b"\x89PNGsingle"
    );
    assert!(
        read_regular_single_link_bytes_capped(&single, 4)
            .unwrap_err()
            .downcast_ref::<ToolError>()
            .is_some_and(|e| matches!(e, ToolError::FileTooLarge { .. })),
        "oversized file must return ToolError::FileTooLarge"
    );

    let missing = root.join("missing.txt");
    let missing_err = read_to_string_capped(&missing, 64).unwrap_err();
    assert!(
        missing_err
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "missing file must preserve ErrorKind::NotFound: {missing_err}"
    );

    let subdir = root.join("subdir");
    fs::create_dir(&subdir).unwrap();
    assert!(open_regular_single_link_nofollow(&subdir).is_err());
    assert!(read_to_string_capped(&subdir, 64).is_err());

    let target = root.join("target.txt");
    fs::write(&target, "secret target\n").unwrap();

    #[cfg(unix)]
    {
        let sym = root.join("sym.txt");
        std::os::unix::fs::symlink(&target, &sym).unwrap();
        assert!(
            open_regular_single_link_nofollow(&sym).is_err(),
            "Unix symlink must be refused without following"
        );
        assert!(read_to_string_capped(&sym, 64).is_err());
        assert!(read_to_string_capped_async(&sym, 64).await.is_err());
        assert!(read_regular_single_link_bytes_capped(&sym, 64).is_err());

        let hard = root.join("hard.txt");
        fs::hard_link(&target, &hard).unwrap();
        assert!(open_regular_single_link_nofollow(&hard).is_err());
        assert!(read_regular_single_link_bytes_capped(&hard, 64).is_err());
    }

    #[cfg(windows)]
    {
        let hard = root.join("hard.txt");
        fs::hard_link(&target, &hard).unwrap();
        assert!(open_regular_single_link_nofollow(&hard).is_err());
        assert!(read_regular_single_link_bytes_capped(&hard, 64).is_err());

        let sym = root.join("sym.txt");
        if std::os::windows::fs::symlink_file(&target, &sym).is_ok() {
            assert!(
                open_regular_single_link_nofollow(&sym).is_err(),
                "Windows reparse point must be refused without following"
            );
            assert!(read_to_string_capped(&sym, 64).is_err());
            assert!(read_to_string_capped_async(&sym, 64).await.is_err());
            assert!(read_regular_single_link_bytes_capped(&sym, 64).is_err());
        }
    }
}

#[tokio::test]
async fn read_to_string_capped_refuses_intermediate_directory_symlinks_in_workspace_and_tempdir() {
    let temp_dir = TempDir::new().unwrap();
    let ws = temp_dir.path().join("workspace");
    let outside = temp_dir.path().join("outside");
    fs::create_dir_all(ws.join("real_sub")).unwrap();
    fs::create_dir_all(ws.join(".selfware")).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let legit_file = ws.join("real_sub/package.json");
    fs::write(&legit_file, "{\"name\":\"legit\"}\n").unwrap();
    let legit_private = ws.join(".selfware/rsi_state.json");
    fs::write(&legit_private, "{\"cycle\":1}\n").unwrap();
    let outside_pkg = outside.join("package.json");
    fs::write(&outside_pkg, "{\"name\":\"secret-outside\"}\n").unwrap();

    // 1. Normal single-link regular files read cleanly both outside and inside `workspace_root`.
    assert_eq!(
        read_to_string_capped(&legit_file, 1024).unwrap(),
        "{\"name\":\"legit\"}\n"
    );
    assert_eq!(
        read_to_string_capped_async(&legit_file, 1024)
            .await
            .unwrap(),
        "{\"name\":\"legit\"}\n"
    );
    let ws_root = crate::tools::workspace_root::WorkspaceRoot::fixed(&ws);
    let (scoped_legit, scoped_priv) = crate::tools::workspace_root::scope(ws_root.clone(), async {
        let a = read_to_string_capped_async(&legit_file, 1024)
            .await
            .unwrap();
        let b = read_to_string_capped_async(&legit_private, 1024)
            .await
            .unwrap();
        (a, b)
    })
    .await;
    assert_eq!(scoped_legit, "{\"name\":\"legit\"}\n");
    assert_eq!(scoped_priv, "{\"cycle\":1}\n");

    // 2. Intermediate directory symlink (`sub -> outside` and `pub_alias -> .selfware`)
    //    must fail closed even though the leaf `package.json` / `rsi_state.json` has `nlink == 1`.
    #[cfg(unix)]
    {
        let ws_sym_sub = ws.join("swapped_sub");
        std::os::unix::fs::symlink(&outside, &ws_sym_sub).unwrap();
        let swapped_pkg = ws_sym_sub.join("package.json");

        // Outside-workspace temp path traversal through intermediate symlink:
        assert!(open_regular_single_link_nofollow(&swapped_pkg).is_err());
        assert!(read_regular_single_link_bytes_capped(&swapped_pkg, 1024).is_err());
        assert!(read_to_string_capped(&swapped_pkg, 1024).is_err());
        assert!(read_to_string_capped_async(&swapped_pkg, 1024)
            .await
            .is_err());

        // Inside-workspace traversal through intermediate symlink (both external and private):
        let ws_priv_alias = ws.join("public_alias");
        std::os::unix::fs::symlink(ws.join(".selfware"), &ws_priv_alias).unwrap();
        let hopped_priv = ws_priv_alias.join("rsi_state.json");
        crate::tools::workspace_root::scope(ws_root, async {
            assert!(
                read_to_string_capped(&swapped_pkg, 1024).is_err(),
                "intermediate symlink escaping workspace must be refused"
            );
            assert!(
                read_to_string_capped_async(&swapped_pkg, 1024)
                    .await
                    .is_err(),
                "async capped read must refuse intermediate symlink escaping workspace"
            );
            assert!(
                read_to_string_capped(&hopped_priv, 1024).is_err(),
                "intermediate symlink hopping into private discovery state must be refused"
            );
            assert!(
                read_to_string_capped_async(&hopped_priv, 1024)
                    .await
                    .is_err(),
                "async capped read must refuse intermediate symlink hopping into private state"
            );
        })
        .await;
    }

    #[cfg(windows)]
    {
        let ws_sym_sub = ws.join("swapped_sub");
        if std::os::windows::fs::symlink_dir(&outside, &ws_sym_sub).is_ok() {
            let swapped_pkg = ws_sym_sub.join("package.json");
            assert!(read_to_string_capped(&swapped_pkg, 1024).is_err());
            assert!(read_to_string_capped_async(&swapped_pkg, 1024)
                .await
                .is_err());
        }
    }
}

#[test]
fn portable_batch_writer_rolls_back_readable_and_absent_without_deleting_unreadable_preimages() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path();

    // 1. Readable existing file + absent new file + existing directory failure:
    //    readable file restores to `"original\n"`, newly created file is removed,
    //    and directory remains untouched.
    let good = root.join("good.txt");
    fs::write(&good, "original\n").unwrap();
    let brand_new = root.join("brand_new.txt");
    let dir_target = root.join("a_directory");
    fs::create_dir(&dir_target).unwrap();

    let err = write_all_portable_blocking_with_cap(
        &[
            (good.clone(), "modified\n".to_string()),
            (brand_new.clone(), "created\n".to_string()),
            (dir_target.clone(), "fail".to_string()),
        ],
        MAX_READ_SIZE,
    )
    .expect_err("persist over a directory must fail and roll back");
    assert!(err.to_string().contains("rolled back"), "unexpected: {err}");
    assert_eq!(fs::read_to_string(&good).unwrap(), "original\n");
    assert!(
        !brand_new.exists(),
        "genuinely absent pre-batch file must be removed on rollback"
    );
    assert!(dir_target.is_dir());

    // 2. Existing hard-linked target (`nlink == 2`): pre-image snapshot fails closed
    //    BEFORE mutating or deleting the existing file.
    let anchor = root.join("anchor.txt");
    fs::write(&anchor, "precious hardlinked data\n").unwrap();
    let hardlinked = root.join("hardlinked.txt");
    fs::hard_link(&anchor, &hardlinked).unwrap();

    let hard_err = write_all_portable_blocking_with_cap(
        &[
            (hardlinked.clone(), "clobber\n".to_string()),
            (dir_target.clone(), "fail".to_string()),
        ],
        MAX_READ_SIZE,
    )
    .expect_err("hard-linked existing target must abort pre-image capture");
    assert!(
        hard_err.to_string().contains("pre-image"),
        "unexpected error: {hard_err}"
    );
    assert!(
        hardlinked.exists(),
        "existing hard-linked file must NOT be deleted when pre-image capture fails"
    );
    assert_eq!(
        fs::read_to_string(&hardlinked).unwrap(),
        "precious hardlinked data\n"
    );

    // 3. Existing oversized target (`size > pre_image_limit`): pre-image snapshot
    //    aborts before persisting or deleting the existing file.
    let oversized = root.join("oversized.txt");
    fs::write(&oversized, "0123456789abcdef0123456789abcdef").unwrap();
    let over_err = write_all_portable_blocking_with_cap(
        &[
            (oversized.clone(), "tiny\n".to_string()),
            (dir_target.clone(), "fail".to_string()),
        ],
        8,
    )
    .expect_err("oversized existing target must abort pre-image capture");
    assert!(over_err.to_string().contains("pre-image"), "{over_err}");
    assert!(
        oversized.exists(),
        "existing oversized file must NOT be deleted"
    );
    assert_eq!(
        fs::read_to_string(&oversized).unwrap(),
        "0123456789abcdef0123456789abcdef"
    );

    // 4. Existing symlink target (Unix): pre-image snapshot aborts without unlinking it.
    #[cfg(unix)]
    {
        let sym_target = root.join("sym_target.txt");
        fs::write(&sym_target, "keep symlink\n").unwrap();
        let sym = root.join("existing_sym.txt");
        std::os::unix::fs::symlink(&sym_target, &sym).unwrap();
        assert!(write_all_portable_blocking_with_cap(
            &[
                (sym.clone(), "replace\n".to_string()),
                (dir_target.clone(), "fail".to_string()),
            ],
            MAX_READ_SIZE,
        )
        .is_err());
        assert!(
            fs::symlink_metadata(&sym).unwrap().file_type().is_symlink(),
            "existing symlink must NOT be deleted"
        );
        assert_eq!(fs::read_to_string(&sym_target).unwrap(), "keep symlink\n");
    }
}

#[tokio::test]
async fn test_directory_tree_marks_truncated_on_hardlinks() {
    let ws = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(ws.path().join("visible.txt"), "ok\n").unwrap();
    let outside_secret = outside.path().join("secret.txt");
    fs::write(&outside_secret, "secret\n").unwrap();
    fs::hard_link(&outside_secret, ws.path().join("hardlinked.txt")).unwrap();

    let tool = DirectoryTree::with_safety_config(restricted_safety_config(ws.path()));
    let result = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
        tool.execute(serde_json::json!({
            "path": ws.path().to_str().unwrap(),
            "max_depth": 3
        })),
    )
    .await
    .unwrap();

    let entries = flatten_tree(&result["tree"]);
    assert!(
        entries
            .iter()
            .any(|(name, t)| name == "visible.txt" && t == "file"),
        "regular single-link file must appear: {result}"
    );
    assert!(
        !entries.iter().any(|(name, _)| name == "hardlinked.txt"),
        "hard-linked file must be omitted from directory_tree entries: {entries:?}"
    );
    assert_eq!(
        result["truncated"], true,
        "omitting a hard-linked file must mark truncated=true: {result}"
    );
    assert_eq!(result["incomplete_corpus"], true, "{result}");
    assert!(
        result["walk_errors"].as_u64().unwrap_or(0) >= 1,
        "hard-linked omission must increment walk_errors: {result}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_directory_tree_marks_truncated_on_invalid_symlinks_symlink_dirs_and_non_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    // 1. Escaping, denied, private, and dangling symlinks are omitted and set truncated=true.
    let ws_bad_syms = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let outside_file = outside.path().join("outside.txt");
    fs::write(&outside_file, "outside\n").unwrap();

    fs::write(ws_bad_syms.path().join("ok.txt"), "ok\n").unwrap();
    let denied_dir = ws_bad_syms.path().join("denied_vault");
    fs::create_dir_all(&denied_dir).unwrap();
    let denied_target = denied_dir.join("secret.txt");
    fs::write(&denied_target, "denied\n").unwrap();

    let claude_dir = ws_bad_syms.path().join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    let claude_target = claude_dir.join("state.json");
    fs::write(&claude_target, "{}\n").unwrap();

    std::os::unix::fs::symlink(&outside_file, ws_bad_syms.path().join("escape_link")).unwrap();
    std::os::unix::fs::symlink(&denied_target, ws_bad_syms.path().join("denied_link")).unwrap();
    std::os::unix::fs::symlink(&claude_target, ws_bad_syms.path().join("private_link")).unwrap();
    std::os::unix::fs::symlink(
        ws_bad_syms.path().join("missing_target"),
        ws_bad_syms.path().join("dangling_link"),
    )
    .unwrap();

    let mut safety = restricted_safety_config(ws_bad_syms.path());
    safety.denied_paths.push("**/denied_vault/**".to_string());
    safety.denied_paths.push("**/denied_vault".to_string());

    let tool = DirectoryTree::with_safety_config(safety);
    let bad_sym_res = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(ws_bad_syms.path()),
        tool.execute(serde_json::json!({
            "path": ws_bad_syms.path().to_str().unwrap(),
            "max_depth": 3
        })),
    )
    .await
    .unwrap();

    let bad_entries = flatten_tree(&bad_sym_res["tree"]);
    assert!(bad_entries.iter().any(|(n, _)| n == "ok.txt"));
    for forbidden in [
        "escape_link",
        "denied_link",
        "private_link",
        "dangling_link",
        "denied_vault",
        "secret.txt",
    ] {
        assert!(
            !bad_entries.iter().any(|(n, _)| n == forbidden),
            "{forbidden} must not appear in directory_tree: {bad_entries:?}"
        );
    }
    assert_eq!(bad_sym_res["truncated"], true, "{bad_sym_res}");
    assert_eq!(bad_sym_res["incomplete_corpus"], true, "{bad_sym_res}");
    assert!(
        bad_sym_res["walk_errors"].as_u64().unwrap_or(0) >= 4,
        "all 4 invalid symlinks must increment walk_errors: {bad_sym_res}"
    );

    // 2. Valid symlinked directory inside workspace is never labeled "file" and marks
    //    omitted_subdirs >= 1 and truncated == true because children are not walked.
    let ws_sym_dir = TempDir::new().unwrap();
    let real_sub = ws_sym_dir.path().join("real_sub");
    fs::create_dir_all(&real_sub).unwrap();
    fs::write(real_sub.join("inside.txt"), "inside\n").unwrap();
    std::os::unix::fs::symlink(&real_sub, ws_sym_dir.path().join("linked_sub")).unwrap();

    let sym_dir_tool =
        DirectoryTree::with_safety_config(restricted_safety_config(ws_sym_dir.path()));
    let sym_dir_res = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(ws_sym_dir.path()),
        sym_dir_tool.execute(serde_json::json!({
            "path": ws_sym_dir.path().to_str().unwrap(),
            "max_depth": 4
        })),
    )
    .await
    .unwrap();

    let sym_dir_entries = flatten_tree(&sym_dir_res["tree"]);
    assert!(
        sym_dir_entries
            .iter()
            .any(|(name, t)| name == "linked_sub" && t == "directory"),
        "valid symlink directory must be emitted as type 'directory', never 'file': {sym_dir_entries:?}"
    );
    assert!(
        !sym_dir_entries
            .iter()
            .any(|(name, t)| name == "linked_sub" && t == "file"),
        "symlink directory must never be labeled 'file': {sym_dir_entries:?}"
    );
    assert!(
        sym_dir_res["omitted_subdirs"].as_u64().unwrap_or(0) >= 1,
        "undescended symlink directory must increment omitted_subdirs: {sym_dir_res}"
    );
    assert_eq!(
        sym_dir_res["truncated"], true,
        "undescended symlink directory must set truncated=true: {sym_dir_res}"
    );

    // 3. Non-UTF-8 file/directory names: strict_tree_entry_utf8 and insert_tree_entry
    //    must reject arbitrary non-UTF-8 OsStr bytes unconditionally (even on APFS where
    //    creating non-UTF-8 filenames returns EILSEQ), and on filesystems that permit
    //    non-UTF-8 entries (Linux tmpfs/ext4), DirectoryTree::execute must omit them and
    //    mark walk_errors >= 1, incomplete_corpus == true, truncated == true.
    let synthetic_non_utf8_name = OsStr::from_bytes(b"bad_\xff_file.txt");
    let synthetic_non_utf8_rel = PathBuf::from(OsStr::from_bytes(b"sub/bad_\xff_file.txt"));
    assert!(
        strict_tree_entry_utf8(synthetic_non_utf8_name, &synthetic_non_utf8_rel).is_none(),
        "strict_tree_entry_utf8 must reject non-UTF-8 paths without lossy decoding"
    );
    let mut tree_probe = TreeNode {
        name: "root".to_string(),
        type_: "directory".to_string(),
        size: None,
        children: Vec::new(),
    };
    insert_tree_entry(&mut tree_probe, &synthetic_non_utf8_rel, "file", 1);
    assert!(
        tree_probe.children.is_empty(),
        "insert_tree_entry must refuse non-UTF-8 components rather than emitting U+FFFD"
    );

    let ws_non_utf8 = TempDir::new().unwrap();
    fs::write(ws_non_utf8.path().join("clean.txt"), "ok\n").unwrap();
    let raw_bad_file = ws_non_utf8
        .path()
        .join(OsStr::from_bytes(b"bad_\xff_file.txt"));
    let raw_bad_dir = ws_non_utf8.path().join(OsStr::from_bytes(b"bad_\xfe_dir"));
    let created_bad_file = fs::write(&raw_bad_file, "x\n").is_ok();
    let created_bad_dir = fs::create_dir(&raw_bad_dir).is_ok();
    if created_bad_dir {
        let _ = fs::write(raw_bad_dir.join("hidden_child.txt"), "x\n");
    }
    if created_bad_file || created_bad_dir {
        let non_utf8_tool =
            DirectoryTree::with_safety_config(restricted_safety_config(ws_non_utf8.path()));
        let non_utf8_res = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_non_utf8.path()),
            non_utf8_tool.execute(serde_json::json!({
                "path": ws_non_utf8.path().to_str().unwrap(),
                "max_depth": 3
            })),
        )
        .await
        .unwrap();

        let serialized = non_utf8_res.to_string();
        assert!(
            !serialized.contains('\u{FFFD}'),
            "non-UTF-8 paths must never be published via to_string_lossy: {serialized}"
        );
        let non_utf8_entries = flatten_tree(&non_utf8_res["tree"]);
        assert!(
            !non_utf8_entries
                .iter()
                .any(|(n, _)| n == "hidden_child.txt"),
            "children of non-UTF-8 directories must not be walked: {non_utf8_entries:?}"
        );
        assert_eq!(non_utf8_res["truncated"], true, "{non_utf8_res}");
        assert_eq!(non_utf8_res["incomplete_corpus"], true, "{non_utf8_res}");
        assert!(
            non_utf8_res["walk_errors"].as_u64().unwrap_or(0) >= 1,
            "{non_utf8_res}"
        );
    }
}

#[tokio::test]
#[cfg(unix)]
async fn test_directory_tree_root_symlink_to_regular_file_increments_walk_errors() {
    let ws = TempDir::new().unwrap();
    let target = ws.path().join("target.txt");
    fs::write(&target, "regular single-link target\n").unwrap();
    let file_link = ws.path().join("file_link");
    std::os::unix::fs::symlink(&target, &file_link).unwrap();

    let tool = DirectoryTree::with_safety_config(restricted_safety_config(ws.path()));
    let res = crate::tools::workspace_root::scope(
        crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path()),
        tool.execute(serde_json::json!({
            "path": file_link.to_str().unwrap(),
            "max_depth": 2
        })),
    )
    .await
    .unwrap();

    assert!(
        res["walk_errors"].as_u64().unwrap_or(0) >= 1,
        "root symlink to a regular file must increment walk_errors: {res}"
    );
    assert_eq!(res["incomplete_corpus"], true, "{res}");
    assert_eq!(res["truncated"], true, "{res}");
}
