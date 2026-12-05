use super::*;

#[test]
fn test_complexity_level_from_score() {
    assert_eq!(ComplexityLevel::from_score(5), ComplexityLevel::Low);
    assert_eq!(ComplexityLevel::from_score(10), ComplexityLevel::Low);
    assert_eq!(ComplexityLevel::from_score(15), ComplexityLevel::Medium);
    assert_eq!(ComplexityLevel::from_score(30), ComplexityLevel::High);
    assert_eq!(ComplexityLevel::from_score(50), ComplexityLevel::High);
    assert_eq!(ComplexityLevel::from_score(100), ComplexityLevel::Critical);
}

#[test]
fn test_complexity_level_suggestions() {
    assert!(ComplexityLevel::Low.suggestion().contains("No action"));
    assert!(ComplexityLevel::Medium.suggestion().contains("breaking"));
    assert!(ComplexityLevel::High.suggestion().contains("refactored"));
    assert!(ComplexityLevel::Critical.suggestion().contains("Critical"));
}

#[test]
fn test_calculate_complexity_simple() {
    let body = "let x = 5;\nlet y = 10;\nx + y"; // No return, no branches
    let complexity = CodeMetricsTool::calculate_complexity(body);
    assert_eq!(complexity, 1); // Base complexity only
}

#[test]
fn test_calculate_complexity_with_if() {
    let body = "if x > 5 {\n    return 1;\n} else {\n    return 0;\n}";
    let complexity = CodeMetricsTool::calculate_complexity(body);
    assert!(complexity >= 3); // Base + if + else
}

#[test]
fn test_calculate_complexity_with_loops() {
    let body = "for i in 0..10 {\n    while x < 5 {\n        x += 1;\n    }\n}";
    let complexity = CodeMetricsTool::calculate_complexity(body);
    assert!(complexity >= 3); // Base + for + while
}

#[test]
fn test_calculate_complexity_with_match() {
    let body = "match x {\n    1 => true,\n    2 => false,\n    _ => true,\n}";
    let complexity = CodeMetricsTool::calculate_complexity(body);
    assert!(complexity >= 2); // Base + match
}

#[test]
fn test_tool_metadata() {
    let tool = CodeMetricsTool::new();
    assert_eq!(tool.name(), "code_metrics");
    assert!(!tool.description().is_empty());

    let schema = tool.schema();
    assert!(schema.get("required").is_some());
    assert!(schema.get("properties").unwrap().get("file_path").is_some());
}

// ── file_path path policy (2026-09-21 review sweep) ──────────────────────
//
// code_metrics reads `file_path` wholesale; the path must obey the same
// workspace path policy as file_read.

#[tokio::test]
async fn test_code_metrics_file_path_policy() {
    let tool = CodeMetricsTool::new();

    // Out-of-workspace file_path is refused by the path policy before any
    // filesystem read.
    let err = tool
        .execute(serde_json::json!({"file_path": "/etc/passwd"}))
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("not allowed")
            || msg.contains("not in allowed")
            || msg.contains("outside working")
            || msg.contains("protected"),
        "out-of-workspace file_path must be refused, got: {msg}"
    );

    // A workspace path that fails to exist passes the policy and then fails
    // with the ordinary read error.
    let err2 = tool
        .execute(serde_json::json!({"file_path": "definitely-missing-file.rs"}))
        .await
        .unwrap_err();
    assert!(
        err2.to_string().contains("Failed to read file"),
        "missing workspace file should surface the read error, got: {err2}"
    );
}

/// code_metrics keeps every line of the file it reads: a file over
/// `MAX_SOURCE_READ_SIZE` is refused with the `file_read` error instead of
/// being loaded whole.
#[tokio::test]
async fn test_code_metrics_refuses_oversized_file() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.rs");
    // Sparse: takes no disk, but is larger than the per-file read bound.
    std::fs::File::create(&big)
        .unwrap()
        .set_len(MAX_SOURCE_READ_SIZE + 1)
        .unwrap();
    let tool = CodeMetricsTool::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    });
    let err = tool
        .execute(serde_json::json!({"file_path": big.to_str().unwrap()}))
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("File too large to read"),
        "oversized file must be refused, got: {err:#}"
    );
}

#[tokio::test]
async fn test_code_metrics_uses_exact_function_span_not_fixed_30_line_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spans.rs");

    // 1. Short 3-line function immediately followed by a branch-heavy neighbor:
    //    `short_fn` must NOT inherit complexity from `neighbor_fn` within 30 lines.
    // 2. Long >40-line function with branches after line 35:
    //    `long_fn` MUST include branches beyond the old 30-line cutoff.
    let mut source = String::from("pub fn short_fn(x: i32) -> i32 {\n    x + 1\n}\n\n");
    source.push_str("pub fn neighbor_fn(x: i32) -> i32 {\n");
    source.push_str("    if x > 0 {\n        return 1;\n    } else if x < 0 {\n        return -1;\n    }\n    0\n}\n\n");
    source.push_str("pub fn long_fn(mut x: i32) -> i32 {\n");
    for i in 0..35 {
        source.push_str(&format!("    x += {i};\n"));
    }
    source.push_str(
        "    if x > 100 {\n        return x;\n    } else {\n        return 0;\n    }\n}\n",
    );

    std::fs::write(&path, source).unwrap();

    let tool = CodeMetricsTool::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    });
    let out = tool
        .execute(serde_json::json!({"file_path": path.to_str().unwrap()}))
        .await
        .unwrap();

    let funcs = out["functions"].as_array().unwrap();
    let by_name = |name: &str| {
        funcs
            .iter()
            .find(|f| f["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {funcs:?}"))
    };

    assert_eq!(
        by_name("short_fn")["complexity"],
        1,
        "short_fn must not absorb neighbor_fn's branches: {out}"
    );
    assert!(
        by_name("long_fn")["complexity"].as_u64().unwrap() >= 4,
        "long_fn must count branches past line +30: {out}"
    );
}

#[tokio::test]
async fn test_code_metrics_marks_unresolved_functions_partial_and_excludes_from_summary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("partial_metrics.rs");
    let source = r#"
pub trait Handler {
    fn bodiless_decl(&self, flag: bool) -> i32;
}

pub unsafe extern "C" fn measured_branchy(x: i32) -> i32 {
    if x > 10 {
        return 2;
    } else if x > 0 {
        return 1;
    }
    0
}

pub fn unclosed_body(x: i32) -> i32 {
    if x > 0 {
        x
"#;
    std::fs::write(&path, source).unwrap();

    let tool = CodeMetricsTool::with_safety_config(SafetyConfig {
        allowed_paths: vec!["/**".to_string()],
        ..SafetyConfig::default()
    });
    let out = tool
        .execute(serde_json::json!({"file_path": path.to_str().unwrap()}))
        .await
        .unwrap();

    assert_eq!(out["partial"], true, "{out}");
    assert_eq!(out["summary"]["partial"], true, "{out}");
    assert_eq!(out["summary"]["total_functions"], 1, "{out}");
    assert_eq!(out["summary"]["unmeasured_functions"], 2, "{out}");

    let funcs = out["functions"].as_array().unwrap();
    let by_name = |name: &str| {
        funcs
            .iter()
            .find(|f| f["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {funcs:?}"))
    };

    let measured_score = by_name("measured_branchy")["complexity"].as_u64().unwrap();
    assert!(measured_score >= 4, "{out}");
    assert_eq!(by_name("measured_branchy")["partial"], false);
    assert_eq!(out["summary"]["max_complexity"], measured_score);
    assert_eq!(
        out["summary"]["avg_complexity"].as_f64().unwrap(),
        measured_score as f64,
        "avg_complexity must not be diluted by unmeasured functions: {out}"
    );

    for unmeasured in ["bodiless_decl", "unclosed_body"] {
        let entry = by_name(unmeasured);
        assert_eq!(entry["partial"], true, "{entry}");
        assert!(entry["complexity"].is_null(), "{entry}");
        assert_eq!(entry["level"], "unmeasured", "{entry}");
    }
}
