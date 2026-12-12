use super::*;

#[test]
fn test_tokenize() {
    let text = "Hello world! How are you?";
    let tokens = tokenize(text);
    assert!(tokens.contains(&"hello".to_string()));
    assert!(tokens.contains(&"world".to_string()));
}

#[test]
fn test_extract_keywords() {
    let query = "How does the agent loop handle max iterations?";
    let keywords = extract_keywords(query);
    assert!(keywords.contains(&"agent".to_string()));
    assert!(keywords.contains(&"loop".to_string()));
    assert!(keywords.contains(&"iterations".to_string()));
    // Stop words should be removed
    assert!(!keywords.contains(&"how".to_string()));
}

#[test]
fn test_bm25_idf() {
    let engine = CodeQueryEngine {
        doc_freq: [("test".to_string(), 5)].into_iter().collect(),
        total_docs: 100,
        avg_doc_len: 100.0,
        discovered: false,
    };

    let idf = engine.idf("test");
    assert!(idf > 0.0);
}

#[cfg(unix)]
#[tokio::test]
async fn discovered_reads_skip_hard_links_and_keep_a_singly_linked_neighbor() {
    use super::super::budget::TokenBudget;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let neighbor = root.path().join("neighbor.rs");
    std::fs::write(&neighbor, "pub fn visible_neighbor() {}\n").unwrap();
    let secret = outside.path().join("secret.rs");
    std::fs::write(&secret, "pub fn hard_link_secret_symbol() {}\n").unwrap();
    let linked = root.path().join("linked.rs");
    std::fs::hard_link(&secret, &linked).unwrap();

    let files = vec![neighbor, linked.clone()];
    let mut engine = CodeQueryEngine::new();
    engine.discovered = true;
    engine.build_index(&files).await.unwrap();
    let budget = TokenBudget::new(usize::MAX);
    let results = engine
        .search("visible_neighbor hard_link_secret_symbol", &files, &budget)
        .await
        .unwrap();
    let rendered = format!("{results:?}");
    assert!(rendered.contains("visible_neighbor"), "{rendered}");
    assert!(!rendered.contains("hard_link_secret_symbol"), "{rendered}");

    // R2-6: exact-file reads also refuse multiply-linked regular files (`nlink != 1`).
    let exact = CodeQueryEngine::new();
    let exact_results = exact
        .search(
            "hard_link_secret_symbol",
            std::slice::from_ref(&linked),
            &budget,
        )
        .await
        .unwrap();
    let exact_rendered = format!("{exact_results:?}");
    assert!(
        !exact_rendered.contains("hard_link_secret_symbol"),
        "exact query read must refuse hard-linked secret: {exact_rendered}"
    );
    assert_eq!(exact_results.files_unreadable, 1);
}

#[tokio::test]
async fn find_related_symbols_with_meta_reports_total_matches_and_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("many.rs");
    let mut src = String::new();
    for i in 0..6 {
        src.push_str(&format!("pub fn target_match_{i}() {{}}\n"));
    }
    std::fs::write(&file, src).unwrap();

    let files = vec![file];
    let (kept, total, truncated) = find_related_symbols_with_meta("target_match", &files, 3)
        .await
        .unwrap();
    assert_eq!(kept.len(), 3);
    assert_eq!(total, 6);
    assert!(truncated);

    let (all_kept, all_total, not_truncated) =
        find_related_symbols_with_meta("target_match", &files, 10)
            .await
            .unwrap();
    assert_eq!(all_kept.len(), 6);
    assert_eq!(all_total, 6);
    assert!(!not_truncated);
}
