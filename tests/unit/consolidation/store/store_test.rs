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
    let store_err = store
        .store(&[r1, r2])
        .await
        .expect_err("partial embed failure in store() must fail closed");
    let store_err_msg = store_err.to_string();
    assert!(
        store_err_msg.contains("stored=2/2") && store_err_msg.contains("rec_002"),
        "expected stored count and error list in store error: {store_err_msg}"
    );
    assert!(!store.index_complete.load(Ordering::Acquire));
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
    assert!(
        tag_store.load_all().is_err(),
        "load_all must fail closed when persisted records exceed MAX_LOADED_FILES (truncated=true)"
    );
    let disk_json_count = std::fs::read_dir(tag_dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .count();
    assert_eq!(
        disk_json_count,
        LongTermStore::MAX_LOADED_FILES + 8,
        "load_all must never delete on-disk files when failing closed on truncation"
    );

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
    assert!(
        tag_store.load_all().is_err(),
        "load_all must fail closed when skipped_errors > 0"
    );
    let corrupt_report = tag_store.load_all_report().unwrap();
    assert!(corrupt_report.truncated);
    assert_eq!(corrupt_report.skipped_errors, 1);

    // 4. Small store (< MAX_LOADED_FILES) with a corrupt JSON file fails closed in `load_all`
    //    while keeping on-disk files untouched and `load_all_report` available for diagnostics.
    let small_corrupt_dir = tempfile::tempdir().unwrap();
    let small_corrupt_store = LongTermStore::new(small_corrupt_dir.path().to_path_buf());
    small_corrupt_store
        .store(&[make_record("clean_one")])
        .await
        .unwrap();
    let bad_json_path = small_corrupt_dir.path().join("empty_obj.json");
    std::fs::write(&bad_json_path, "{}").unwrap();
    assert!(
        small_corrupt_store.load_all().is_err(),
        "load_all must fail closed on non-TemporalRecord JSON even when not truncated"
    );
    assert!(
        bad_json_path.exists(),
        "failing load_all must preserve on-disk files"
    );
    let small_report = small_corrupt_store.load_all_report().unwrap();
    assert!(!small_report.truncated);
    assert_eq!(small_report.skipped_errors, 1);
    assert_eq!(small_report.records.len(), 1);
}

#[tokio::test]
async fn test_load_all_fails_closed_on_symlinks_non_directories_and_eacces() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Genuinely missing directory still returns empty Ok.
    let missing_store = LongTermStore::new(dir.path().join("does_not_exist"));
    assert!(missing_store.load_all().unwrap().is_empty());
    assert!(missing_store.query_by_tag("any").unwrap().is_empty());

    // 2. Non-directory regular file at `storage_dir` fails closed instead of returning Ok([]).
    let regular_file = dir.path().join("not_a_dir");
    std::fs::write(&regular_file, "plain file").unwrap();
    let file_store = LongTermStore::new(regular_file);
    assert!(file_store.load_all_report().is_err());
    assert!(file_store.load_all().is_err());
    assert!(file_store.query_by_tag("any").is_err());
    assert!(file_store.index_existing().await.is_err());

    // 3. Dangling symlink and directory symlink at `storage_dir` fail closed
    //    (formerly `.exists()` returned `false` on dangling symlinks -> silent `Ok([])`).
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dangling_link = dir.path().join("dangling_store_link");
        symlink(dir.path().join("nonexistent_target"), &dangling_link).unwrap();
        let dangling_store = LongTermStore::new(dangling_link);
        assert!(
            dangling_store.load_all().is_err(),
            "dangling symlink storage_dir must fail closed instead of looking empty"
        );
        assert!(dangling_store.load_all_report().is_err());
        assert!(dangling_store.query_by_tag("any").is_err());
        assert!(dangling_store.index_existing().await.is_err());

        let real_target = dir.path().join("real_target_dir");
        std::fs::create_dir_all(&real_target).unwrap();
        let dir_link = dir.path().join("dir_store_link");
        symlink(&real_target, &dir_link).unwrap();
        let dir_link_store = LongTermStore::new(dir_link);
        assert!(
            dir_link_store.load_all().is_err(),
            "symlinked storage_dir must fail closed"
        );
        assert!(dir_link_store.query_by_tag("any").is_err());

        // 4. EACCES on parent directory (when not running as root) must fail closed
        //    instead of `.exists()` silently returning `false` -> `Ok([])`.
        let locked_parent = dir.path().join("locked_parent");
        let child_dir = locked_parent.join("records");
        std::fs::create_dir_all(&child_dir).unwrap();
        let locked_store = LongTermStore::new(child_dir);
        locked_store
            .store(&[make_record("secret_rec")])
            .await
            .unwrap();

        std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o000)).unwrap();
        let can_bypass_dac = std::fs::symlink_metadata(locked_parent.join("records")).is_ok();
        let load_res = locked_store.load_all();
        let tag_res = locked_store.query_by_tag("any");
        // Always restore permissions before asserting so TempDir cleanup succeeds.
        std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o700)).unwrap();

        if !can_bypass_dac {
            assert!(
                load_res.is_err(),
                "PermissionDenied on parent dir must fail closed instead of returning empty Ok"
            );
            assert!(tag_res.is_err());
        }
    }
}

#[tokio::test]
async fn test_store_fails_closed_and_clears_index_complete_on_zero_and_partial_write_errors() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    // Seed one clean record so `index_complete` starts `true`.
    let seed = store
        .store(&[make_record_with("seed_ok", "seed record", vec![], vec![])])
        .await
        .unwrap();
    assert_eq!(seed.stored, 1);
    assert!(store.index_complete.load(Ordering::Acquire));

    // Plant a directory at `blocked_rec.json` so `resolve_record_path` / write fails
    // WITHOUT triggering `embed_failed` (verifying non-embed errors also clear `index_complete`).
    std::fs::create_dir(dir.path().join("blocked_rec.json")).unwrap();

    // 1. Zero-stored error case (`stored == 0`).
    let zero_err = store
        .store(&[make_record_with("blocked_rec", "blocked", vec![], vec![])])
        .await
        .expect_err("zero-stored error case must return Err");
    let zero_msg = zero_err.to_string();
    assert!(
        zero_msg.contains("stored=0/1") && zero_msg.contains("blocked_rec"),
        "expected stored=0/1 and record details in error: {zero_msg}"
    );
    assert!(
        !store.index_complete.load(Ordering::Acquire),
        "index_complete must be cleared to false on zero-stored failure"
    );

    // Re-establish `index_complete = true` on a clean store to test partial write failure (`stored == 1/2`).
    let dir2 = tempfile::tempdir().unwrap();
    let store2 = LongTermStore::new(dir2.path().to_path_buf());
    store2
        .store(&[make_record_with("seed_2", "seed two", vec![], vec![])])
        .await
        .unwrap();
    assert!(store2.index_complete.load(Ordering::Acquire));

    std::fs::create_dir(dir2.path().join("bad_second.json")).unwrap();
    let partial_err = store2
        .store(&[
            make_record_with("good_first", "persisted cleanly", vec![], vec![]),
            make_record_with("bad_second", "blocked by dir", vec![], vec![]),
        ])
        .await
        .expect_err("partial write failure must return Err");
    let partial_msg = partial_err.to_string();
    assert!(
        partial_msg.contains("stored=1/2") && partial_msg.contains("bad_second"),
        "expected stored=1/2 and error details: {partial_msg}"
    );
    assert!(
        !store2.index_complete.load(Ordering::Acquire),
        "index_complete must not stay true after a partial write failure"
    );
}

#[tokio::test]
async fn test_store_fails_closed_on_corrupt_or_unreadable_primary_without_writing_secondary() {
    let dir = tempfile::tempdir().unwrap();
    let store = LongTermStore::new(dir.path().to_path_buf());

    // 1. Corrupt regular primary `{safe_id}.json` must fail `store()` immediately:
    //    never fall through to a disambiguated secondary path and never overwrite/delete primary.
    let primary_path = dir.path().join("corrupt_id.json");
    let secondary_path = dir
        .path()
        .join(format!("{}.json", disambiguated_record_stem("corrupt_id")));
    std::fs::write(&primary_path, "{not valid TemporalRecord json").unwrap();

    let err = store
        .store(&[make_record_with(
            "corrupt_id",
            "fresh content",
            vec![],
            vec![],
        )])
        .await
        .expect_err("corrupt primary record file must fail store() instead of writing secondary");
    assert!(
        err.to_string().contains("corrupt_id"),
        "expected record id in error: {err}"
    );
    assert!(
        !secondary_path.exists(),
        "corrupt primary must never write disambiguated secondary {}",
        secondary_path.display()
    );
    assert_eq!(
        std::fs::read_to_string(&primary_path).unwrap(),
        "{not valid TemporalRecord json",
        "corrupt primary must remain untouched on disk"
    );

    // 2. Unreadable regular primary (chmod 0o000, when not running as root) also fails closed
    //    without writing a disambiguated secondary file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } != 0 {
            let locked_primary = dir.path().join("locked_id.json");
            let locked_secondary = dir
                .path()
                .join(format!("{}.json", disambiguated_record_stem("locked_id")));
            std::fs::write(&locked_primary, "{\"id\":\"locked_id\"}").unwrap();
            std::fs::set_permissions(&locked_primary, std::fs::Permissions::from_mode(0o000))
                .unwrap();
            let res = store
                .store(&[make_record_with("locked_id", "fresh", vec![], vec![])])
                .await;
            std::fs::set_permissions(&locked_primary, std::fs::Permissions::from_mode(0o600))
                .unwrap();
            assert!(
                res.is_err(),
                "unreadable primary record must fail store() instead of falling through"
            );
            assert!(
                !locked_secondary.exists(),
                "unreadable primary must never create disambiguated secondary"
            );
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_consolidation_store_refuses_symlinked_ancestor_above_selfware() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let real_target = dir.path().join("real_target");
    std::fs::create_dir_all(&real_target).unwrap();
    let home_link = dir.path().join("home_link");
    symlink(&real_target, &home_link).unwrap();

    // 1. Neither `.selfware` nor `consolidation` exists yet under `real_target`.
    let missing_leaf = home_link.join(".selfware").join("consolidation");
    let store = LongTermStore::new(missing_leaf);
    assert!(
        store.load_all().is_err(),
        "missing leaf under symlinked ancestor must fail load_all instead of returning Ok([])"
    );
    assert!(store.load_all_report().is_err());
    assert!(store.query_by_tag("any").is_err());
    assert!(store.index_existing().await.is_err());
    assert!(
        store.store(&[make_record("rec_1")]).await.is_err(),
        "store() must refuse create_dir_all through symlinked ancestor"
    );
    assert!(
        !real_target.join(".selfware").exists(),
        "store() must not create directories inside real_target through home_link"
    );

    // 2. Even when `real_target/.selfware` already exists as a real directory (so the nearest
    //    existing ancestor is real while `home_link` above it is a symlink), both load and store
    //    must still fail closed without creating `consolidation`.
    std::fs::create_dir_all(real_target.join(".selfware")).unwrap();
    assert!(store.load_all().is_err());
    assert!(store.load_all_report().is_err());
    assert!(store.query_by_tag("any").is_err());
    assert!(store.index_existing().await.is_err());
    assert!(store.store(&[make_record("rec_2")]).await.is_err());
    assert!(
        !real_target.join(".selfware").join("consolidation").exists(),
        "consolidation leaf must never be created inside real_target"
    );
}
