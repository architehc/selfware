use super::*;

#[test]
fn test_is_micro_model() {
    // Positive: known micro sizes
    assert!(is_micro_model("qwen3.5-0.8b"));
    assert!(is_micro_model("Qwen3.5-1.5B-Instruct"));
    assert!(is_micro_model("Llama-3.2-1B"));
    assert!(is_micro_model("phi-2b"));
    assert!(is_micro_model("gemma-3b"));
    assert!(is_micro_model("tiny-llama"));
    assert!(is_micro_model("SmolLM-small"));
    assert!(is_micro_model("model-4b-instruct"));

    // Negative: larger models must NOT match
    assert!(!is_micro_model("qwen3.5-32b"));
    assert!(!is_micro_model("qwen3.5-27b"));
    assert!(!is_micro_model("Llama-3.2-13b"));
    assert!(!is_micro_model("Llama-3.1-12b"));
    assert!(!is_micro_model("Qwen-23b"));
    assert!(!is_micro_model("gpt-4"));
    assert!(!is_micro_model("claude-opus"));
}

#[test]
fn test_build_micro_system_prompt() {
    let prompt = build_micro_system_prompt(5);
    assert!(prompt.contains("Generate 3")); // Clamped to 3
    assert!(prompt.contains("JSON array"));
    assert!(prompt.contains("/no_think"));
}

#[test]
fn test_validate_micro_hypothesis_too_many_edits() {
    let hyp_too_many = Hypothesis {
        id: "hyp-1".to_string(),
        description: "too many edits".to_string(),
        patch: r#"[
            {"file": "src/a.rs", "search": "a", "replace": "b"},
            {"file": "src/b.rs", "search": "c", "replace": "d"},
            {"file": "src/c.rs", "search": "e", "replace": "f"}
        ]"#
        .to_string(),
        target_files: vec![PathBuf::from("src/a.rs")],
        property_test: None,
    };
    assert!(validate_micro_hypothesis(&hyp_too_many).is_err());

    let hyp_protected_diff = Hypothesis {
        id: "hyp-2".to_string(),
        description: "protected unified diff".to_string(),
        patch: "--- a/src/safety/killswitch.rs\n+++ b/src/safety/killswitch.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n"
            .to_string(),
        target_files: vec![],
        property_test: None,
    };
    assert!(validate_micro_hypothesis(&hyp_protected_diff).is_err());
}

#[test]
fn test_select_micro_targets_detailed_tracks_omitted_targets() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "pub fn a() -> usize { 1 }\n").unwrap();
    let big = "pub fn big_item(v: usize) -> usize { v.wrapping_add(123456) }\n".repeat(120);
    std::fs::write(dir.path().join("src/big.rs"), &big).unwrap();

    let targets = vec![PathBuf::from("src/a.rs"), PathBuf::from("src/big.rs")];
    let tight = select_micro_targets_detailed(&targets, dir.path(), 80);
    assert_eq!(tight.targets.len(), 1);
    assert_eq!(tight.targets[0].0, PathBuf::from("src/a.rs"));
    assert_eq!(tight.omitted_targets, vec![PathBuf::from("src/big.rs")]);

    let full = select_micro_targets_detailed(&targets, dir.path(), 10_000);
    assert_eq!(full.targets.len(), 2);
    assert!(full.omitted_targets.is_empty());
}

#[test]
fn test_select_and_validate_micro_pack_with_four_files_above_3000_tokens() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    let body = "pub fn compute_step(x: usize) -> usize { x.wrapping_mul(31).wrapping_add(7) }\n"
        .repeat(55);
    let mut targets = Vec::new();
    for idx in 0..4 {
        let rel = PathBuf::from(format!("src/mod_{idx}.rs"));
        std::fs::write(dir.path().join(&rel), &body).unwrap();
        targets.push(rel);
    }

    let selection = select_micro_targets_detailed(&targets, dir.path(), 20_000);
    assert_eq!(selection.targets.len(), 4, "{selection:?}");
    assert!(selection.omitted_targets.is_empty(), "{selection:?}");
    assert!(
        selection.total_tokens > 3_000 && selection.total_tokens <= 20_000,
        "expected total_tokens in (3000, 20000], got {}",
        selection.total_tokens
    );

    let hyp = Hypothesis {
        id: "hyp-4-files".to_string(),
        description: "single edit in a 4-file target pack".to_string(),
        patch: r#"[{"file": "src/mod_0.rs", "search": "wrapping_add(7)", "replace": "wrapping_add(9)"}]"#
            .to_string(),
        target_files: targets,
        property_test: None,
    };
    assert!(validate_micro_hypothesis(&hyp).is_ok());
}
