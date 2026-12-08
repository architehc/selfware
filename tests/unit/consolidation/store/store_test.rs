use super::*;
use crate::consolidation::temporal::{CompactedContent, RecordImportance};
use std::collections::HashMap;

fn make_record(id: &str) -> TemporalRecord {
    let now = chrono::Utc::now();
    TemporalRecord {
        id: id.into(),
        created_at: now,
        source_timestamps: vec![now],
        sequence_order: 1,
        causal_parents: vec![],
        causal_children: vec![],
        decay_score: 1.0,
        access_count: 0,
        last_accessed: now,
        content: CompactedContent {
            summary: "Test summary".into(),
            key_facts: vec![],
            entities: vec![],
            actions: vec![],
            outcomes: vec![],
            insights: vec![],
        },
        multimodal_refs: vec![],
        source_ids: vec!["src-1".into()],
        tags: vec!["test".into()],
        importance: RecordImportance::Normal,
        session_id: None,
        metadata: HashMap::new(),
    }
}

/// Helper: create a record with a custom summary and optional causal links.
fn make_record_with(
    id: &str,
    summary: &str,
    parents: Vec<&str>,
    children: Vec<&str>,
) -> TemporalRecord {
    let mut r = make_record(id);
    r.content.summary = summary.into();
    r.causal_parents = parents.into_iter().map(String::from).collect();
    r.causal_children = children.into_iter().map(String::from).collect();
    r
}

#[test]
fn test_store_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    let records = vec![make_record("r1"), make_record("r2")];

    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt.block_on(store.store(&records)).unwrap();
    assert_eq!(result.stored, 2);
    assert!(result.errors.is_empty());

    let loaded = store.load_all().unwrap();
    assert_eq!(loaded.len(), 2);
}

#[test]
fn test_query_by_tag() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    let mut r1 = make_record("r1");
    r1.tags = vec!["important".into()];
    let mut r2 = make_record("r2");
    r2.tags = vec!["trivial".into()];

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(store.store(&[r1, r2])).unwrap();

    let results = store.query_by_tag("important").unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, "r1");
}

#[test]
fn test_load_empty_dir() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());
    let loaded = store.load_all().unwrap();
    assert!(loaded.is_empty());
}

// =========================================================================
// Hybrid retrieval tests (semantic vector search + causal graph expansion)
// =========================================================================

#[tokio::test]
async fn test_hybrid_retrieve_semantic_and_causal() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    // r1: best semantic match for "tokio async runtime scheduling"
    // r2: causal child of r1 (shares one token: "tokio")
    // r3: unrelated content (database)
    let r1 = make_record_with(
        "r1",
        "Rust async runtime tokio task scheduling",
        vec![],
        vec!["r2"],
    );
    let r2 = make_record_with(
        "r2",
        "Tokio task spawn and await futures",
        vec!["r1"],
        vec![],
    );
    let r3 = make_record_with(
        "r3",
        "Database connection pooling with SQLx",
        vec![],
        vec![],
    );

    store.store(&[r1, r2, r3]).await.unwrap();

    // Query that semantically matches r1 best.
    let results = store
        .retrieve("tokio async runtime scheduling", 2)
        .await
        .unwrap();

    // Should return at least 2 results (r1 semantic + r2 causal neighbor).
    assert!(
        results.len() >= 2,
        "Expected at least 2 results, got {}",
        results.len()
    );

    let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();

    // r1 should be the first result (best semantic match).
    assert_eq!(
        ids[0], "r1",
        "r1 should be the top semantic hit, got order: {:?}",
        ids
    );

    // r2 (causal child of r1) should be included via graph expansion.
    assert!(
        ids.contains(&"r2"),
        "r2 (causal neighbor of r1) should be in results: {:?}",
        ids
    );

    // r3 (unrelated) should NOT be in the results.
    assert!(
        !ids.contains(&"r3"),
        "r3 (unrelated) should not be in results: {:?}",
        ids
    );
}

#[tokio::test]
async fn test_hybrid_retrieve_causal_parent_expansion() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    // r2 is the semantic hit; r1 is its causal parent.
    let r1 = make_record_with(
        "r1",
        "Setting up the Rust project with cargo init",
        vec![],
        vec!["r2"],
    );
    let r2 = make_record_with(
        "r2",
        "Cargo build dependencies and features configuration",
        vec!["r1"],
        vec![],
    );
    let r3 = make_record_with(
        "r3",
        "Database connection pooling with SQLx",
        vec![],
        vec![],
    );

    store.store(&[r1, r2, r3]).await.unwrap();

    // Query matches r2 (cargo build dependencies).
    let results = store.retrieve("cargo build dependencies", 1).await.unwrap();

    let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();

    // r2 should be the semantic hit.
    assert!(ids.contains(&"r2"), "r2 should be in results: {:?}", ids);

    // r1 (causal parent of r2) should be included via graph expansion.
    assert!(
        ids.contains(&"r1"),
        "r1 (causal parent of r2) should be in results: {:?}",
        ids
    );
}

#[tokio::test]
async fn test_retrieve_empty_index_returns_empty() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    let results = store.retrieve("anything", 5).await.unwrap();
    assert!(results.is_empty());
}

#[tokio::test]
async fn test_retrieve_k_zero_returns_empty() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    store.store(&[make_record("r1")]).await.unwrap();

    let results = store.retrieve("test", 0).await.unwrap();
    assert!(results.is_empty());
}

#[tokio::test]
async fn test_index_existing_after_reload() {
    let dir = tempfile::tempdir().unwrap();

    // Store records with one LongTermStore instance.
    {
        let store = LongTermStore::new(dir.path().to_path_buf());
        let r1 = make_record_with(
            "r1",
            "Rust async runtime tokio task scheduling",
            vec![],
            vec!["r2"],
        );
        let r2 = make_record_with(
            "r2",
            "Tokio task spawn and await futures",
            vec!["r1"],
            vec![],
        );
        store.store(&[r1, r2]).await.unwrap();
    }

    // Create a new LongTermStore (simulating restart) and index existing.
    let store = LongTermStore::new(dir.path().to_path_buf());
    let count = store.index_existing().await.unwrap();
    assert_eq!(count, 2, "Should index 2 existing records");

    // Retrieval should work after indexing.
    let results = store.retrieve("tokio async runtime", 2).await.unwrap();
    assert!(
        !results.is_empty(),
        "Retrieval should return results after index_existing"
    );

    let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    assert!(
        ids.contains(&"r1"),
        "r1 should be retrieved after index_existing: {:?}",
        ids
    );
    // r2 is a causal neighbor of r1 and should be included.
    assert!(
        ids.contains(&"r2"),
        "r2 (causal neighbor) should be retrieved: {:?}",
        ids
    );
}

#[tokio::test]
async fn test_index_existing_empty_dir() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());
    let count = store.index_existing().await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn test_retrieve_auto_indexes_on_empty() {
    // retrieve() on an empty in-memory index should auto-populate from disk.
    let dir = tempfile::tempdir().unwrap();

    // Store with one instance.
    {
        let store = LongTermStore::new(dir.path().to_path_buf());
        let r1 = make_record_with("r1", "Rust async runtime tokio", vec![], vec![]);
        store.store(&[r1]).await.unwrap();
    }

    // New instance — don't call index_existing, just retrieve directly.
    let store = LongTermStore::new(dir.path().to_path_buf());
    let results = store.retrieve("rust async", 1).await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, "r1");
}

#[tokio::test]
async fn test_store_indexes_for_retrieval() {
    // After store(), retrieve() should work without a separate index call.
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    let r1 = make_record_with("r1", "Rust async runtime tokio", vec![], vec![]);
    let r2 = make_record_with("r2", "Database SQLx pooling", vec![], vec![]);

    store.store(&[r1, r2]).await.unwrap();

    let results = store.retrieve("async tokio runtime", 1).await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, "r1");
}

#[tokio::test]
async fn test_with_embedder_custom_provider() {
    use crate::analysis::vector_store::MockEmbeddingProvider;

    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::with_embedder(
        dir.path().to_path_buf(),
        Arc::new(MockEmbeddingProvider::new(128)),
    );

    let r1 = make_record_with("r1", "test content one", vec![], vec!["r2"]);
    let r2 = make_record_with("r2", "test content two", vec!["r1"], vec![]);

    store.store(&[r1, r2]).await.unwrap();

    // With mock embedder, semantic ranking is hash-based, but causal
    // expansion should still work. With k=2, both records are semantic
    // hits, so both should be returned.
    let results = store.retrieve("test", 2).await.unwrap();
    assert_eq!(results.len(), 2);

    let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    assert!(ids.contains(&"r1"));
    assert!(ids.contains(&"r2"));
}

#[tokio::test]
async fn test_remove_records_sanitizes_id_matching_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    let r1 = make_record("dream:session/1");
    let r2 = make_record("dream:session/2");
    store.store(&[r1, r2]).await.unwrap();
    assert_eq!(store.load_all().unwrap().len(), 2);

    store.remove_records(&["dream:session/1".to_string()]);
    let remaining = store.load_all().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "dream:session/2");
}

#[tokio::test]
async fn test_colliding_sanitized_ids_do_not_overwrite_and_index_existing_indexes_all_or_errors() {
    struct FailingEmbedder;
    #[async_trait::async_trait]
    impl EmbeddingProvider for FailingEmbedder {
        async fn embed(&self, _text: &str) -> anyhow::Result<Vec<f32>> {
            anyhow::bail!("simulated embedder outage")
        }
        async fn embed_batch(&self, _texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            anyhow::bail!("simulated embedder outage")
        }
        fn dimension(&self) -> usize {
            8
        }
    }

    let dir = tempfile::tempdir().unwrap();

    // 1. Distinct IDs ("a/b" and "a_b") that share `sanitize_record_id == "a_b"` must BOTH survive
    //    on disk without overwriting one another, and `remove_records(&["a_b"])` must keep `"a/b"`.
    {
        let store = LongTermStore::new(dir.path().to_path_buf());
        let r_slash = make_record_with("a/b", "first record slash", vec![], vec![]);
        let r_under = make_record_with("a_b", "second record underscore", vec![], vec![]);
        let res = store.store(&[r_slash, r_under]).await.unwrap();
        assert_eq!(res.stored, 2);
        assert!(res.errors.is_empty(), "{:?}", res.errors);
    }

    let reloaded = LongTermStore::new(dir.path().to_path_buf());
    let loaded = reloaded.load_all().unwrap();
    assert_eq!(loaded.len(), 2);
    let ids: HashSet<String> = loaded.into_iter().map(|r| r.id).collect();
    assert!(ids.contains("a/b") && ids.contains("a_b"));

    // Removing "a_b" must NOT delete "a/b" at `a_b.json`.
    reloaded.remove_records(&["a_b".to_string()]);
    let after_rm = reloaded.load_all().unwrap();
    assert_eq!(after_rm.len(), 1);
    assert_eq!(after_rm[0].id, "a/b");

    // 2. Store > 256 records (270 records) and verify `index_existing` indexes ALL 271 records.
    let mut batch = Vec::new();
    for idx in 0..270 {
        let mut r = make_record_with(
            &format!("bulk_{idx:03}"),
            if idx == 0 {
                "oldest needle xylophone_sentinel"
            } else {
                "filler memory content"
            },
            vec![],
            vec![],
        );
        r.sequence_order = idx;
        batch.push(r);
    }
    reloaded.store(&batch).await.unwrap();

    let fresh = LongTermStore::new(dir.path().to_path_buf());
    let indexed = fresh.index_existing().await.unwrap();
    assert_eq!(
        indexed, 271,
        "index_existing must index all persisted records (>256)"
    );
    let hits = fresh.retrieve("xylophone_sentinel", 1).await.unwrap();
    assert_eq!(hits[0].id, "bulk_000");

    // 3. Embedder failure during `index_existing` / `retrieve` surfaces `Err` instead of silent `Ok`.
    let failing = LongTermStore::with_embedder(dir.path().to_path_buf(), Arc::new(FailingEmbedder));
    assert!(failing.index_existing().await.is_err());
    assert!(failing.retrieve("xylophone_sentinel", 1).await.is_err());
}

#[tokio::test]
async fn test_partial_embed_failures_never_leave_trusted_partial_index_and_query_by_tag_is_strict()
{
    use std::sync::atomic::{AtomicBool, Ordering};

    struct SelectiveEmbedder {
        fail_target: AtomicBool,
    }

    #[async_trait::async_trait]
    impl EmbeddingProvider for SelectiveEmbedder {
        async fn embed(&self, text: &str) -> anyhow::Result<Vec<f32>> {
            if self.fail_target.load(Ordering::Acquire) && text.contains("poison_embed_record") {
                anyhow::bail!("simulated mid-batch embedder failure");
            }
            if text.contains("poison_embed_record") {
                Ok(vec![0.0, 1.0, 0.0, 0.0])
            } else {
                Ok(vec![1.0, 0.0, 0.0, 0.0])
            }
        }

        async fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            let mut out = Vec::with_capacity(texts.len());
            for t in texts {
                out.push(self.embed(t).await?);
            }
            Ok(out)
        }

        fn dimension(&self) -> usize {
            4
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let embedder = Arc::new(SelectiveEmbedder {
        fail_target: AtomicBool::new(true),
    });

    // 1. Mixed embed failure in `store`: first record embeds, second record fails to embed.
    //    `retrieve` must NOT return a silent partial subset omitting the second record.
    let store = LongTermStore::with_embedder(
        dir.path().to_path_buf(),
        Arc::clone(&embedder) as Arc<dyn EmbeddingProvider>,
    );
    let r1 = make_record_with("rec_001", "first clean record", vec![], vec![]);
    let r2 = make_record_with("rec_002", "second poison_embed_record", vec![], vec![]);
    let store_res = store.store(&[r1, r2]).await.unwrap();
    assert_eq!(store_res.stored, 2);
    assert_eq!(store_res.errors.len(), 1);
    assert!(
        store.retrieve("poison_embed_record", 2).await.is_err(),
        "retrieve after partial store embed failure must fail rather than omit rec_002"
    );

    // 2. Fresh store calling `index_existing` where record 1 embeds and record 2 fails:
    //    no partial map is published, and a second `retrieve` call also fails closed.
    let reloaded = LongTermStore::with_embedder(
        dir.path().to_path_buf(),
        Arc::clone(&embedder) as Arc<dyn EmbeddingProvider>,
    );
    assert!(reloaded.index_existing().await.is_err());
    assert!(
        reloaded.retrieve("first clean record", 2).await.is_err(),
        "second retrieve after failed index_existing must not trust a partial map"
    );

    // Once the embedder recovers, `retrieve` rebuilds the complete index and surfaces both.
    embedder.fail_target.store(false, Ordering::Release);
    let hits = reloaded.retrieve("poison_embed_record", 2).await.unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id, "rec_002");

    // 3. `query_by_tag` is unbounded (> MAX_LOADED_FILES = 512) and fails closed on corrupt JSON,
    //    while `load_all_report` surfaces `truncated` and `skipped_errors`.
    let tag_dir = tempfile::tempdir().unwrap();
    let tag_store = LongTermStore::new(tag_dir.path().to_path_buf());
    let mut many = Vec::new();
    for idx in 0..(LongTermStore::MAX_LOADED_FILES + 8) {
        let mut rec = make_record(&format!("tagged_{idx:04}"));
        rec.sequence_order = idx as u64;
        rec.tags = vec!["needle_tag".into()];
        many.push(rec);
    }
    tag_store.store(&many).await.unwrap();

    let report = tag_store.load_all_report().unwrap();
    assert!(report.truncated);
    assert_eq!(report.records.len(), LongTermStore::MAX_LOADED_FILES);
    assert_eq!(report.skipped_errors, 0);

    let all_tagged = tag_store.query_by_tag("needle_tag").unwrap();
    assert_eq!(
        all_tagged.len(),
        LongTermStore::MAX_LOADED_FILES + 8,
        "query_by_tag must not drop records past MAX_LOADED_FILES"
    );

    std::fs::write(tag_dir.path().join("zzz_corrupt.json"), "{invalid json").unwrap();
    assert!(
        tag_store.query_by_tag("needle_tag").is_err(),
        "query_by_tag must fail closed when a persisted JSON record is corrupt"
    );
    let corrupt_report = tag_store.load_all_report().unwrap();
    assert!(corrupt_report.truncated);
    assert_eq!(corrupt_report.skipped_errors, 1);
}
