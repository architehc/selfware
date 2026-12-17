use super::*;
use crate::analysis::vector_store::MockEmbeddingProvider;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tempfile::tempdir;

#[test]
fn test_rag_config_default() {
    let config = RagConfig::default();
    assert_eq!(config.max_context_tokens, 8000);
    assert_eq!(config.top_k, 10);
    assert!(config.include_extensions.contains(&"rs".to_string()));
}

#[test]
fn test_rag_config_rust() {
    let config = RagConfig::rust();
    assert!(config.include_extensions.contains(&"rs".to_string()));
    assert!(config.exclude_patterns.contains(&"target/".to_string()));
}

#[test]
fn test_rag_config_python() {
    let config = RagConfig::python();
    assert!(config.include_extensions.contains(&"py".to_string()));
    assert!(config
        .exclude_patterns
        .contains(&"__pycache__/".to_string()));
}

#[test]
fn test_rag_config_typescript() {
    let config = RagConfig::typescript();
    assert!(config.include_extensions.contains(&"ts".to_string()));
    assert!(config
        .exclude_patterns
        .contains(&"node_modules/".to_string()));
}

#[test]
fn test_file_watcher_creation() {
    let watcher = FileWatcher::new("/tmp", RagConfig::default());
    assert_eq!(watcher.tracked_count(), 0);
}

#[test]
fn test_file_watcher_is_excluded() {
    let config = RagConfig {
        exclude_patterns: vec!["target/".into(), "*.min.js".into()],
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp", config);

    assert!(watcher.is_excluded(Path::new("/project/target/debug/main")));
    assert!(!watcher.is_excluded(Path::new("/project/src/main.rs")));
}

#[test]
fn private_tool_state_directories_are_always_excluded() {
    let config = RagConfig {
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp/project", config);

    for directory in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
        assert!(
            watcher.is_excluded(&Path::new("/tmp/project").join(directory).join("state.rs")),
            "{directory} must be excluded independently of caller patterns"
        );
    }
    assert!(!watcher.is_excluded(Path::new("/tmp/project/.codex-not-state/source.rs")));
}

#[test]
fn test_file_watcher_is_included() {
    let config = RagConfig {
        include_extensions: vec!["rs".into(), "py".into()],
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp", config);

    assert!(watcher.is_included(Path::new("main.rs")));
    assert!(watcher.is_included(Path::new("script.py")));
    assert!(!watcher.is_included(Path::new("data.csv")));
}

#[test]
fn test_file_watcher_scan() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("test.rs"), "fn main() {}").unwrap();

    let config = RagConfig::rust();
    let mut watcher = FileWatcher::new(dir.path(), config);

    let changes = watcher.scan_changes().unwrap();
    assert_eq!(changes.len(), 1);
    assert!(matches!(changes[0], FileChange::Added(_)));
    assert!(!changes.incomplete);
    assert_eq!(changes.omitted_files, 0);

    // Second scan should show no changes
    let changes2 = watcher.scan_changes().unwrap();
    assert!(changes2.is_empty());
    assert!(!changes2.incomplete);
    assert_eq!(changes2.omitted_files, 0);
}

#[test]
fn test_file_watcher_detect_modification() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("test.rs");
    std::fs::write(&file, "fn main() {}").unwrap();

    let config = RagConfig::rust();
    let mut watcher = FileWatcher::new(dir.path(), config);

    watcher.scan_changes().unwrap(); // Initial scan

    // Modify file
    std::thread::sleep(std::time::Duration::from_millis(100));
    std::fs::write(&file, "fn main() { println!(\"hello\"); }").unwrap();

    let changes = watcher.scan_changes().unwrap();
    // May or may not detect depending on filesystem time resolution
    // Just verify it doesn't crash
    assert!(changes.len() <= 1);
    assert!(!changes.incomplete);
    assert_eq!(changes.omitted_files, 0);
}

#[test]
fn file_watcher_detects_mtime_rollback() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("test.rs");
    std::fs::write(&file, "fn main() {}").unwrap();

    let mut watcher = FileWatcher::new(dir.path(), RagConfig::rust());
    watcher.scan_changes().unwrap();

    let earlier = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(earlier)
        .unwrap();

    let changes = watcher.scan_changes().unwrap();
    assert!(matches!(changes.as_slice(), [FileChange::Modified(path)] if path == &file));
    assert!(!changes.incomplete);
    assert_eq!(changes.omitted_files, 0);
}

#[test]
fn test_file_watcher_detect_deletion() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("test.rs");
    std::fs::write(&file, "fn main() {}").unwrap();

    let config = RagConfig::rust();
    let mut watcher = FileWatcher::new(dir.path(), config);

    watcher.scan_changes().unwrap(); // Initial scan

    // Delete file
    std::fs::remove_file(&file).unwrap();

    let changes = watcher.scan_changes().unwrap();
    assert_eq!(changes.len(), 1);
    assert!(matches!(changes[0], FileChange::Deleted(_)));
    assert!(!changes.incomplete);
    assert_eq!(changes.omitted_files, 0);
}

#[tokio::test]
async fn test_rag_engine_creation() {
    let dir = tempdir().unwrap();
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::default();

    let engine = RagEngine::new(dir.path(), provider, config);

    assert!(engine.indexed_files.is_empty());
    assert_eq!(engine.stats().total_files, 0);
}

#[tokio::test]
async fn test_rag_engine_build_index() {
    let dir = tempdir().unwrap();
    std::fs::write(
        dir.path().join("main.rs"),
        "fn main() { println!(\"hello\"); }",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("lib.rs"),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }",
    )
    .unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    let stats = engine.build_index().await.unwrap();

    assert_eq!(stats.total_files, 2);
    assert!(stats.total_chunks > 0);
}

#[tokio::test]
async fn full_and_incremental_scans_prune_private_tool_state() {
    let dir = tempdir().unwrap();
    let visible = dir.path().join("visible.rs");
    std::fs::write(&visible, "fn visible() {}").unwrap();
    for state_dir in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
        let path = dir.path().join(state_dir);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("private.rs"), "fn private_state() {}").unwrap();
    }

    // `/scan` supplies its own pattern list, so the invariant cannot depend
    // on a particular RagConfig constructor retaining the private directories.
    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(dir.path(), provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 1);
    assert_eq!(
        engine.indexed_files.keys().collect::<Vec<_>>(),
        vec![&visible]
    );

    let mut watcher = FileWatcher::new(dir.path(), config);
    let report = watcher.scan_changes().unwrap();
    assert_eq!(report.len(), 1);
    assert!(matches!(&report[0], FileChange::Added(path) if path == &visible));
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 5, "{report:?}");
}

#[tokio::test]
async fn explicitly_selected_private_named_root_is_not_broadly_scanned() {
    let parent = tempdir().unwrap();
    let root = parent.path().join(".claude");
    std::fs::create_dir(&root).unwrap();
    let visible = root.join("visible.rs");
    std::fs::write(&visible, "fn visible() {}").unwrap();
    std::fs::create_dir(root.join(".codex")).unwrap();
    std::fs::write(root.join(".codex/private.rs"), "fn private_state() {}").unwrap();

    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(&root, provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 0);
    assert!(engine.indexed_files.is_empty());

    let mut watcher = FileWatcher::new(&root, config);
    let report = watcher.scan_changes().unwrap();
    assert!(report.is_empty(), "{report:?}");
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 1, "{report:?}");
}

#[tokio::test]
async fn root_nested_below_private_state_is_not_broadly_scanned() {
    let parent = tempdir().unwrap();
    let root = parent.path().join(".claude/worktrees/project");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("visible.rs"), "fn visible() {}").unwrap();

    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(&root, provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 0);
    assert!(engine.indexed_files.is_empty());
    let report = FileWatcher::new(&root, config).scan_changes().unwrap();
    assert!(report.is_empty(), "{report:?}");
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 1, "{report:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn public_alias_to_private_state_is_not_broadly_scanned() {
    use std::os::unix::fs::symlink;

    let parent = tempdir().unwrap();
    let private_root = parent.path().join(".agents/worktrees/project");
    std::fs::create_dir_all(&private_root).unwrap();
    std::fs::write(private_root.join("private.rs"), "fn private_state() {}").unwrap();
    let alias = parent.path().join("public-project-alias");
    symlink(&private_root, &alias).unwrap();

    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(&alias, provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 0);
    assert!(engine.indexed_files.is_empty());
    let report = FileWatcher::new(&alias, config).scan_changes().unwrap();
    assert!(report.is_empty(), "{report:?}");
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 1, "{report:?}");
}

#[tokio::test]
async fn load_scrubs_each_stale_path_class_and_update_reindexes_current_files() {
    let mut cases = vec!["private", "deleted", "excluded", "outside"];
    #[cfg(unix)]
    cases.push("symlink");
    #[cfg(any(unix, windows))]
    cases.push("hardlink");

    for case in cases {
        let parent = tempdir().unwrap();
        let root = parent.path().join("project");
        let storage = parent.path().join("cache");
        std::fs::create_dir(&root).unwrap();
        let visible = root.join("visible.rs");
        std::fs::write(&visible, "fn persisted_version() {}").unwrap();

        let outside = tempdir().unwrap();
        let stale = match case {
            "private" => {
                let path = root.join(".codex/state/private.rs");
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "fn private_cache_sentinel() {}").unwrap();
                path
            }
            "deleted" => {
                let path = root.join("deleted.rs");
                std::fs::write(&path, "fn deleted_cache_sentinel() {}").unwrap();
                path
            }
            "excluded" => {
                let path = root.join("excluded.rs");
                std::fs::write(&path, "fn excluded_cache_sentinel() {}").unwrap();
                path
            }
            "outside" => {
                let path = outside.path().join("outside.rs");
                std::fs::write(&path, "fn outside_cache_sentinel() {}").unwrap();
                path
            }
            #[cfg(unix)]
            "symlink" => {
                let path = root.join("linked.rs");
                std::fs::write(&path, "fn symlink_cache_sentinel() {}").unwrap();
                path
            }
            #[cfg(any(unix, windows))]
            "hardlink" => {
                let path = root.join("hardlinked.rs");
                std::fs::write(&path, "fn hardlink_cache_sentinel() {}").unwrap();
                path
            }
            _ => unreachable!(),
        };

        let config = RagConfig {
            include_extensions: vec!["rs".into()],
            exclude_patterns: if case == "excluded" {
                vec!["excluded.rs".into()]
            } else {
                Vec::new()
            },
            min_score: -1.0,
            ..Default::default()
        };
        let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

        // Write the shape of a pre-fix cache by indexing paths directly,
        // bypassing the current traversal gate.
        let mut legacy =
            RagEngine::new(&root, provider.clone(), config.clone()).with_storage(&storage);
        legacy
            .store
            .collection(&legacy.collection_name, CollectionScope::Project);
        legacy
            .store
            .index_file(&legacy.collection_name, &visible)
            .await
            .unwrap();
        if case == "private" {
            assert!(
                legacy
                    .store
                    .index_file(&legacy.collection_name, &stale)
                    .await
                    .is_err(),
                "direct index_file must now refuse private discovery state"
            );
            legacy
                .store
                .index_raw_content_for_test(
                    &legacy.collection_name,
                    &stale,
                    "fn private_cache_sentinel() {}",
                )
                .await
                .unwrap();
            legacy.save().unwrap();
        } else {
            legacy
                .store
                .index_file(&legacy.collection_name, &stale)
                .await
                .unwrap();
            legacy.save().unwrap();
        }

        if case == "deleted" {
            std::fs::remove_file(&stale).unwrap();
        }
        #[cfg(unix)]
        if case == "symlink" {
            let target = outside.path().join("symlink-target.rs");
            std::fs::write(&target, "fn external_symlink_target() {}").unwrap();
            std::fs::remove_file(&stale).unwrap();
            std::os::unix::fs::symlink(&target, &stale).unwrap();
        }
        #[cfg(any(unix, windows))]
        if case == "hardlink" {
            std::fs::hard_link(&stale, outside.path().join("hardlink-alias.rs")).unwrap();
        }
        std::fs::write(&visible, "fn current_version() {}").unwrap();

        let mut loaded = RagEngine::new(&root, provider, config).with_storage(&storage);
        loaded.load().unwrap();
        assert!(
            loaded.stats().incomplete,
            "stripping stale chunks for edited visible.rs must mark loaded stats incomplete ({case}): {:?}",
            loaded.stats()
        );
        assert!(
            loaded.stats().omitted_files >= 1,
            "stripping stale chunks must count in omitted_files ({case}): {:?}",
            loaded.stats()
        );

        let before_update = loaded
            .store
            .get_collection(&loaded.collection_name)
            .unwrap()
            .chunks();
        assert!(
            before_update.is_empty(),
            "stale content for the still-allowed file survived load ({case})"
        );

        // Exercise the public search boundary before any current-disk update.
        let context = loaded.retrieve("cache sentinel").await.unwrap();
        assert!(
            context.sources.is_empty(),
            "stale persisted source reached retrieval before refresh ({case})"
        );

        let report = loaded.update_index().await.unwrap();
        assert!(
            report
                .changes
                .iter()
                .any(|change| matches!(change, FileChange::Added(path) if path == &visible)),
            "load must leave current files pending for reindex ({case})"
        );
        let after_update = loaded
            .store
            .get_collection(&loaded.collection_name)
            .unwrap()
            .chunks();
        assert_eq!(after_update.len(), 1);
        assert!(after_update[0].content.contains("current_version"));
        assert!(!after_update[0].content.contains("persisted_version"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn full_and_incremental_scans_skip_file_and_directory_symlinks() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let visible = dir.path().join("visible.rs");
    let outside_file = outside.path().join("outside.rs");
    std::fs::write(&visible, "fn visible() {}").unwrap();
    std::fs::write(&outside_file, "fn outside() {}").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("linked-directory")).unwrap();
    std::os::unix::fs::symlink(&outside_file, dir.path().join("linked-file.rs")).unwrap();

    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(dir.path(), provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 1);
    assert_eq!(
        engine.indexed_files.keys().collect::<Vec<_>>(),
        vec![&visible]
    );

    let mut watcher = FileWatcher::new(dir.path(), config);
    let report = watcher.scan_changes().unwrap();
    assert_eq!(report.len(), 1);
    assert!(matches!(&report[0], FileChange::Added(path) if path == &visible));
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 2, "{report:?}");
}

#[cfg(any(unix, windows))]
#[tokio::test]
async fn full_and_incremental_scans_skip_multiply_linked_files() {
    let parent = tempdir().unwrap();
    let root = parent.path().join("project");
    let outside = parent.path().join("outside");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&outside).unwrap();

    let private_dir = root.join(".codex");
    std::fs::create_dir(&private_dir).unwrap();
    let private = private_dir.join("private.rs");
    std::fs::write(&private, "fn private_state() {}").unwrap();
    std::fs::hard_link(&private, root.join("public-looking.rs")).unwrap();

    let external = outside.join("external.rs");
    std::fs::write(&external, "fn external_state() {}").unwrap();
    std::fs::hard_link(&external, root.join("external-looking.rs")).unwrap();

    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: Vec::new(),
        ..Default::default()
    };
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut engine = RagEngine::new(&root, provider, config.clone());

    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 0);
    assert!(engine.indexed_files.is_empty());
    let report = FileWatcher::new(&root, config).scan_changes().unwrap();
    assert!(report.is_empty(), "{report:?}");
    assert!(report.incomplete, "{report:?}");
    assert!(report.omitted_files >= 3, "{report:?}");
}

#[tokio::test]
async fn test_rag_engine_retrieve() {
    let dir = tempdir().unwrap();
    std::fs::write(
        dir.path().join("math.rs"),
        r#"
pub fn calculate_sum(a: i32, b: i32) -> i32 {
    a + b
}

pub fn calculate_product(a: i32, b: i32) -> i32 {
    a * b
}
"#,
    )
    .unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig {
        min_score: 0.0, // Lower threshold for mock provider
        ..RagConfig::rust()
    };

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let context = engine.retrieve("sum addition").await.unwrap();

    // Mock provider may not find semantic matches, just verify it runs
    // retrieval_time_ms is u64, checking it exists validates the operation succeeded
    let _ = context.retrieval_time_ms;
    assert_eq!(context.query, "sum addition");
}

#[tokio::test]
async fn test_rag_engine_update_index() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("main.rs"), "fn main() {}").unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    // Add new file
    std::fs::write(dir.path().join("lib.rs"), "pub fn test() {}").unwrap();

    let report = engine.update_index().await.unwrap();
    assert!(!report.changes.is_empty());
    assert!(!report.incomplete);
    assert_eq!(report.omitted_files, 0);
}

#[tokio::test]
async fn failed_incremental_embedding_preserves_and_retries_last_good_file() {
    use axum::{extract::State, routing::post, Json, Router};

    async fn embeddings(
        State(fail): State<Arc<AtomicBool>>,
        Json(body): Json<serde_json::Value>,
    ) -> Json<serde_json::Value> {
        if fail.load(Ordering::SeqCst) {
            return Json(serde_json::json!({"data": []}));
        }
        let count = body["input"].as_array().map_or(1, Vec::len);
        Json(serde_json::json!({
            "data": (0..count)
                .map(|index| serde_json::json!({"index": index, "embedding": [0.1, 0.2]}))
                .collect::<Vec<_>>()
        }))
    }

    let fail = Arc::new(AtomicBool::new(false));
    let app = Router::new()
        .route("/embeddings", post(embeddings))
        .with_state(fail.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempdir().unwrap();
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn old_version() {}").unwrap();
    let provider = Arc::new(EmbeddingBackend::Http(
        crate::analysis::vector_store::HttpEmbeddingProvider::new(
            format!("http://{address}"),
            "test-model",
            0,
        ),
    ));
    let mut engine = RagEngine::new(dir.path(), provider, RagConfig::rust());
    engine.build_index().await.unwrap();
    let before = engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks()
        .iter()
        .map(|chunk| (chunk.id.clone(), chunk.content.clone()))
        .collect::<Vec<_>>();
    std::thread::sleep(std::time::Duration::from_millis(5));
    std::fs::write(&file, "fn new_version() {}").unwrap();
    fail.store(true, Ordering::SeqCst);
    assert!(engine.update_index().await.is_err());
    let after_failure = engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks()
        .iter()
        .map(|chunk| (chunk.id.clone(), chunk.content.clone()))
        .collect::<Vec<_>>();
    assert_eq!(after_failure, before);
    assert!(engine
        .watcher
        .pending_changes()
        .unwrap()
        .iter()
        .any(|change| matches!(change, FileChange::Modified(path) if path == &file)));

    fail.store(false, Ordering::SeqCst);
    let recovered = engine.update_index().await.unwrap();
    assert!(!recovered.changes.is_empty());
    assert!(!recovered.incomplete);
    assert!(engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks()
        .iter()
        .any(|chunk| chunk.content.contains("new_version")));
}

#[tokio::test]
async fn failed_full_rebuild_preserves_last_good_index_metadata_and_stats() {
    let dir = tempdir().unwrap();
    let preserved = dir.path().join("preserved.rs");
    std::fs::write(
        &preserved,
        "pub fn old_version() -> usize { let values = [1usize; 64]; values.iter().sum() }\n"
            .repeat(4),
    )
    .unwrap();
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::failing_on(
        2,
        "FAIL_FULL_REBUILD",
    )));
    let mut engine = RagEngine::new(dir.path(), provider, RagConfig::rust());
    engine.build_index().await.unwrap();

    let before_chunks = engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks()
        .iter()
        .map(|chunk| (chunk.id.clone(), chunk.content.clone()))
        .collect::<Vec<_>>();
    let before_stats = serde_json::to_value(engine.stats()).unwrap();
    let before_indexed_files = serde_json::to_value(&engine.indexed_files).unwrap();
    let before_watcher = engine.watcher.tracked_files.clone();

    std::fs::write(
        &preserved,
        "pub fn new_version() -> usize { let values = [2usize; 64]; values.iter().sum() }\n"
            .repeat(4),
    )
    .unwrap();
    let failing = dir.path().join("failing.rs");
    std::fs::write(
        &failing,
        "pub fn cannot_embed() -> &'static str { \"FAIL_FULL_REBUILD\" }\n".repeat(4),
    )
    .unwrap();

    let error = engine.build_index().await.unwrap_err();
    assert!(
        format!("{error:#}").contains("previous index retained"),
        "failure must state that the live index was preserved: {error:#}"
    );
    let after_chunks = engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks()
        .iter()
        .map(|chunk| (chunk.id.clone(), chunk.content.clone()))
        .collect::<Vec<_>>();
    assert_eq!(after_chunks, before_chunks);
    assert_eq!(serde_json::to_value(engine.stats()).unwrap(), before_stats);
    assert_eq!(
        serde_json::to_value(&engine.indexed_files).unwrap(),
        before_indexed_files
    );
    assert_eq!(engine.watcher.tracked_files, before_watcher);
    assert_eq!(
        engine.store.list_collections(),
        vec![engine.collection_name.as_str()]
    );

    // A later clean rebuild can still publish normally; no failed staging
    // collection remains in the live store or its persistence snapshot.
    std::fs::write(
        &failing,
        "pub fn now_embeds() -> usize { let values = [3usize; 64]; values.iter().sum() }\n"
            .repeat(4),
    )
    .unwrap();
    let stats = engine.build_index().await.unwrap();
    assert_eq!(stats.total_files, 2);
    let published = engine
        .store
        .get_collection(&engine.collection_name)
        .unwrap()
        .chunks();
    assert!(published
        .iter()
        .any(|chunk| chunk.content.contains("new_version")));
    assert!(!published
        .iter()
        .any(|chunk| chunk.content.contains("old_version")));
    assert_eq!(
        engine.store.list_collections(),
        vec![engine.collection_name.as_str()]
    );
}

#[test]
fn test_content_similarity() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::default();
    let engine = RagEngine::new("/tmp", provider, config);

    let sim = engine.content_similarity("hello world test", "hello world test");
    assert!((sim - 1.0).abs() < 0.01);

    let sim = engine.content_similarity("hello world", "goodbye moon");
    assert!(sim < 0.5);
}

#[test]
fn watcher_acknowledges_the_version_observed_before_indexing() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("race.rs");
    std::fs::write(&file, "fn before() {}").unwrap();
    let observed = file_modified_nanos(&file).expect("initial modification time");
    let mut watcher = FileWatcher::new(dir.path(), RagConfig::rust());

    // Model a successful index of the version whose timestamp was captured
    // before the asynchronous embedding call.
    watcher.acknowledge_observed(&FileChange::Added(file.clone()), Some(observed));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        std::fs::write(
            &file,
            format!("fn after_{:?}() {{}}", std::time::Instant::now()),
        )
        .unwrap();
        if file_modified_nanos(&file) != Some(observed) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "filesystem did not expose a newer modification time"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    assert!(watcher
        .pending_changes()
        .unwrap()
        .iter()
        .any(|change| matches!(change, FileChange::Modified(path) if path == &file)));
}

#[test]
fn test_context_builder() {
    let builder = ContextBuilder::new()
        .with_system("You are a helpful assistant")
        .with_instruction("Be concise")
        .with_query("What does this code do?");

    let prompt = builder.build();

    assert!(prompt.contains("You are a helpful assistant"));
    assert!(prompt.contains("Be concise"));
    assert!(prompt.contains("What does this code do?"));
}

#[test]
fn test_context_builder_with_context() {
    let context = RetrievedContext {
        context: "fn main() {}".to_string(),
        sources: vec![],
        token_count: 10,
        query: "test".to_string(),
        retrieval_time_ms: 5,
        omitted_chunks: 0,
        incomplete: false,
        omitted_files: 0,
    };

    let builder = ContextBuilder::new()
        .with_context(context)
        .with_query("Explain this");

    let prompt = builder.build();
    assert!(prompt.contains("fn main()"));
}

#[test]
fn test_context_builder_token_count() {
    let builder = ContextBuilder::new()
        .with_system("System prompt here")
        .with_instruction("Do something")
        .with_query("Question?");

    let count = builder.token_count();
    assert!(count > 0);
}

#[test]
fn test_rag_stats_default() {
    let stats = RagStats::default();
    assert_eq!(stats.total_files, 0);
    assert_eq!(stats.total_chunks, 0);
    assert!(stats.last_full_index.is_none());
}

#[test]
fn test_indexed_file() {
    let file = IndexedFile {
        path: PathBuf::from("test.rs"),
        modified_at: 12345,
        chunk_count: 5,
        size: 1024,
        language: "rs".to_string(),
    };

    assert_eq!(file.chunk_count, 5);
    assert_eq!(file.language, "rs");
}

#[test]
fn test_context_source() {
    let source = ContextSource {
        file: PathBuf::from("main.rs"),
        start_line: 1,
        end_line: 10,
        chunk_type: ChunkType::Function,
        symbol: Some("main".to_string()),
        score: 0.9,
    };

    assert_eq!(source.symbol, Some("main".to_string()));
    assert!(source.score > 0.8);
}

#[test]
fn test_file_change_variants() {
    let added = FileChange::Added(PathBuf::from("new.rs"));
    let modified = FileChange::Modified(PathBuf::from("changed.rs"));
    let deleted = FileChange::Deleted(PathBuf::from("removed.rs"));

    assert!(matches!(added, FileChange::Added(_)));
    assert!(matches!(modified, FileChange::Modified(_)));
    assert!(matches!(deleted, FileChange::Deleted(_)));
}

#[tokio::test]
async fn test_rag_engine_indexed_files() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "fn a() {}").unwrap();
    std::fs::write(dir.path().join("b.rs"), "fn b() {}").unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let files = engine.indexed_files();
    assert_eq!(files.len(), 2);
}

#[tokio::test]
async fn test_rag_engine_search_with_filter() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("main.rs"), "fn main() {}").unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let filter = SearchFilter::new().with_chunk_type(ChunkType::Function);
    let results = engine.search_with_filter("main", filter).await.unwrap();

    // Results depend on chunking, just verify no crash
    let _ = results.len();
}

#[tokio::test]
async fn test_rag_engine_context_for_files() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("target.rs");
    std::fs::write(&file_path, "fn target_function() {}").unwrap();
    std::fs::write(dir.path().join("other.rs"), "fn other() {}").unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let context = engine
        .context_for_files(&[file_path], "function")
        .await
        .unwrap();

    assert!(
        context.sources.is_empty()
            || context
                .sources
                .iter()
                .any(|s| s.file.to_string_lossy().contains("target"))
    );
}

// Additional tests for comprehensive coverage

#[test]
fn test_rag_config_serialization() {
    let config = RagConfig::default();
    let json = serde_json::to_string(&config).unwrap();
    let deserialized: RagConfig = serde_json::from_str(&json).unwrap();

    assert_eq!(config.max_context_tokens, deserialized.max_context_tokens);
    assert_eq!(config.top_k, deserialized.top_k);
}

#[test]
fn test_rag_config_clone() {
    let config = RagConfig::rust();
    let cloned = config.clone();

    assert_eq!(config.include_extensions, cloned.include_extensions);
    assert_eq!(config.exclude_patterns, cloned.exclude_patterns);
}

#[test]
fn test_indexed_file_serialization() {
    let file = IndexedFile {
        path: PathBuf::from("test.rs"),
        modified_at: 12345,
        chunk_count: 5,
        size: 1024,
        language: "rs".to_string(),
    };

    let json = serde_json::to_string(&file).unwrap();
    let deserialized: IndexedFile = serde_json::from_str(&json).unwrap();

    assert_eq!(file.path, deserialized.path);
    assert_eq!(file.modified_at, deserialized.modified_at);
}

#[test]
fn test_indexed_file_clone() {
    let file = IndexedFile {
        path: PathBuf::from("lib.rs"),
        modified_at: 99999,
        chunk_count: 10,
        size: 2048,
        language: "rs".to_string(),
    };

    let cloned = file.clone();
    assert_eq!(file.path, cloned.path);
    assert_eq!(file.size, cloned.size);
}

#[test]
fn test_rag_stats_serialization() {
    let mut files_by_lang = HashMap::new();
    files_by_lang.insert("rs".to_string(), 10);
    files_by_lang.insert("py".to_string(), 5);

    let stats = RagStats {
        total_files: 15,
        total_chunks: 100,
        total_tokens: 5000,
        last_full_index: Some(12345),
        last_update: Some(12346),
        build_time_ms: 500,
        files_by_language: files_by_lang,
        incomplete: true,
        omitted_files: 2,
    };

    let json = serde_json::to_string(&stats).unwrap();
    let deserialized: RagStats = serde_json::from_str(&json).unwrap();

    assert_eq!(stats.total_files, deserialized.total_files);
    assert_eq!(stats.build_time_ms, deserialized.build_time_ms);
    assert_eq!(stats.incomplete, deserialized.incomplete);
    assert_eq!(stats.omitted_files, deserialized.omitted_files);
}

#[test]
fn test_rag_stats_clone() {
    let stats = RagStats {
        total_files: 10,
        total_chunks: 50,
        ..Default::default()
    };

    let cloned = stats.clone();
    assert_eq!(stats.total_files, cloned.total_files);
}

#[test]
fn test_file_change_clone() {
    let change = FileChange::Added(PathBuf::from("new.rs"));
    let cloned = change.clone();

    match cloned {
        FileChange::Added(path) => assert_eq!(path, PathBuf::from("new.rs")),
        _ => panic!("Wrong variant"),
    }
}

#[test]
fn test_file_change_debug() {
    let changes = vec![
        FileChange::Added(PathBuf::from("a.rs")),
        FileChange::Modified(PathBuf::from("b.rs")),
        FileChange::Deleted(PathBuf::from("c.rs")),
    ];

    for change in changes {
        let debug_str = format!("{:?}", change);
        assert!(!debug_str.is_empty());
    }
}

#[test]
fn test_retrieved_context_clone() {
    let context = RetrievedContext {
        context: "fn main() {}".to_string(),
        sources: vec![ContextSource {
            file: PathBuf::from("main.rs"),
            start_line: 1,
            end_line: 10,
            chunk_type: ChunkType::Function,
            symbol: Some("main".to_string()),
            score: 0.95,
        }],
        token_count: 100,
        query: "test query".to_string(),
        retrieval_time_ms: 50,
        omitted_chunks: 0,
        incomplete: false,
        omitted_files: 0,
    };

    let cloned = context.clone();
    assert_eq!(context.context, cloned.context);
    assert_eq!(context.sources.len(), cloned.sources.len());
}

#[test]
fn test_context_source_clone() {
    let source = ContextSource {
        file: PathBuf::from("lib.rs"),
        start_line: 10,
        end_line: 20,
        chunk_type: ChunkType::Struct,
        symbol: Some("MyStruct".to_string()),
        score: 0.85,
    };

    let cloned = source.clone();
    assert_eq!(source.file, cloned.file);
    assert_eq!(source.symbol, cloned.symbol);
}

#[test]
fn test_context_source_debug() {
    let source = ContextSource {
        file: PathBuf::from("test.rs"),
        start_line: 1,
        end_line: 5,
        chunk_type: ChunkType::Import,
        symbol: None,
        score: 0.5,
    };

    let debug_str = format!("{:?}", source);
    assert!(debug_str.contains("test.rs"));
}

#[test]
fn test_file_watcher_excluded_extension_pattern() {
    let config = RagConfig {
        exclude_patterns: vec!["*.map".into(), "*.pyc".into()],
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp", config);

    // Extension patterns match on the file extension only
    assert!(watcher.is_excluded(Path::new("/project/app.map")));
    assert!(watcher.is_excluded(Path::new("/project/module.pyc")));
    assert!(!watcher.is_excluded(Path::new("/project/main.js")));
}

#[test]
fn test_file_watcher_excluded_directory_pattern() {
    let config = RagConfig {
        exclude_patterns: vec!["node_modules/".into(), "vendor/".into()],
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp", config);

    assert!(watcher.is_excluded(Path::new("/project/node_modules/package/index.js")));
    assert!(watcher.is_excluded(Path::new("/project/vendor/lib/file.php")));
    assert!(!watcher.is_excluded(Path::new("/project/src/main.rs")));
}

#[test]
fn test_file_watcher_no_extension() {
    let config = RagConfig {
        include_extensions: vec!["rs".into()],
        ..Default::default()
    };
    let watcher = FileWatcher::new("/tmp", config);

    assert!(!watcher.is_included(Path::new("Makefile")));
    assert!(!watcher.is_included(Path::new("LICENSE")));
}

#[test]
fn test_context_builder_empty() {
    let builder = ContextBuilder::new();
    let prompt = builder.build();
    assert!(prompt.is_empty() || prompt.contains("User request"));
}

#[test]
fn test_context_builder_system_only() {
    let builder = ContextBuilder::new().with_system("You are a code assistant");
    let prompt = builder.build();
    assert!(prompt.contains("You are a code assistant"));
}

#[test]
fn test_context_builder_all_fields() {
    let context = RetrievedContext {
        context: "pub struct Test {}".to_string(),
        sources: vec![],
        token_count: 5,
        query: "struct".to_string(),
        retrieval_time_ms: 10,
        omitted_chunks: 0,
        incomplete: false,
        omitted_files: 0,
    };

    let builder = ContextBuilder::new()
        .with_system("System")
        .with_instruction("Explain the code")
        .with_context(context)
        .with_query("What is Test?");

    // Get token count before build() which consumes the builder
    let count = builder.token_count();
    let prompt = builder.build();

    assert!(prompt.contains("System"));
    assert!(prompt.contains("Explain the code"));
    assert!(prompt.contains("pub struct Test"));
    assert!(prompt.contains("What is Test?"));
    assert!(count > 0);
}

#[tokio::test]
async fn test_rag_engine_stats() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("test.rs"), "fn test() {}").unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let config = RagConfig::rust();

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let stats = engine.stats();
    assert_eq!(stats.total_files, 1);
    // build_time_ms is u64 - it existing indicates success
    let _ = stats.build_time_ms;
}

#[test]
fn test_rag_config_all_defaults() {
    let config = RagConfig::default();

    assert_eq!(config.min_score, 0.3);
    assert_eq!(config.dedup_threshold, 0.95);
    assert_eq!(config.max_chunk_tokens, 500);
    assert!(config.include_metadata);
    assert!(config.include_line_numbers);
}

#[test]
fn test_retrieved_context_debug() {
    let context = RetrievedContext {
        context: "code".to_string(),
        sources: vec![],
        token_count: 10,
        query: "query".to_string(),
        retrieval_time_ms: 5,
        omitted_chunks: 0,
        incomplete: false,
        omitted_files: 0,
    };

    let debug_str = format!("{:?}", context);
    assert!(debug_str.contains("query"));
}

#[tokio::test]
async fn test_retrieve_within_assembles_whole_chunks_and_counts_omitted() {
    let dir = tempdir().unwrap();
    for i in 0..5 {
        let body: String = (0..18)
            .map(|l| {
                format!("pub fn alpha_handler_{i}_{l}(input: usize) -> usize {{ input + {l} }}\n")
            })
            .collect();
        std::fs::write(dir.path().join(format!("mod_{i}.rs")), body).unwrap();
    }

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut config = RagConfig::rust();
    config.min_score = -1.0;
    config.top_k = 10;

    let mut engine = RagEngine::new(dir.path(), provider, config);
    engine.build_index().await.unwrap();

    let generous = engine
        .retrieve_within("alpha_handler", 50_000)
        .await
        .unwrap();
    assert!(
        generous.sources.len() >= 2,
        "expected multiple retrieved chunks, got {}",
        generous.sources.len()
    );
    assert_eq!(generous.omitted_chunks, 0);

    // Budget tight enough to fit at least one whole chunk while omitting the rest.
    let tight_budget = generous.token_count / 2;
    let tight = engine
        .retrieve_within("alpha_handler", tight_budget)
        .await
        .unwrap();
    assert!(
        tight.token_count <= tight_budget,
        "measured tokens {} exceeded budget {}",
        tight.token_count,
        tight_budget
    );
    assert!(
        tight.omitted_chunks > 0,
        "expected omitted_chunks > 0 under tight budget"
    );
    assert_eq!(
        tight.sources.len() + tight.omitted_chunks,
        generous.sources.len()
    );

    let zero = engine.retrieve_within("alpha_handler", 0).await.unwrap();
    assert!(zero.context.is_empty());
    assert_eq!(zero.token_count, 0);
    assert_eq!(zero.omitted_chunks, generous.sources.len());
}

#[tokio::test]
async fn build_index_marks_omissions_incomplete_keeps_active_git_clean_and_aborts_on_walk_error() {
    // 1. Clean repo (`src/lib.rs` + `.git/` + `target/`) stays complete with `omitted_files == 0`.
    let clean = tempdir().unwrap();
    std::fs::create_dir_all(clean.path().join("src")).unwrap();
    std::fs::write(clean.path().join("src/lib.rs"), "pub fn clean_entry() {}\n").unwrap();
    std::fs::create_dir_all(clean.path().join(".git")).unwrap();
    std::fs::write(clean.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(clean.path().join("target")).unwrap();
    std::fs::write(
        clean.path().join("target/gen.rs"),
        "pub fn gen_entry() {}\n",
    )
    .unwrap();

    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let mut clean_engine = RagEngine::new(clean.path(), provider.clone(), RagConfig::rust());
    let clean_stats = clean_engine.build_index().await.unwrap();
    assert_eq!(clean_stats.total_files, 1);
    assert!(!clean_stats.incomplete, "{clean_stats:?}");
    assert_eq!(clean_stats.omitted_files, 0, "{clean_stats:?}");

    // 2. Pruned child private discovery dir (`.claude/notes.rs`) sets `incomplete = true`.
    let priv_dir = tempdir().unwrap();
    std::fs::create_dir_all(priv_dir.path().join("src")).unwrap();
    std::fs::write(priv_dir.path().join("src/lib.rs"), "pub fn visible() {}\n").unwrap();
    std::fs::create_dir_all(priv_dir.path().join(".claude")).unwrap();
    std::fs::write(
        priv_dir.path().join(".claude/notes.rs"),
        "pub fn note() {}\n",
    )
    .unwrap();

    let mut priv_engine = RagEngine::new(priv_dir.path(), provider.clone(), RagConfig::rust());
    let priv_stats = priv_engine.build_index().await.unwrap();
    assert_eq!(priv_stats.total_files, 1);
    assert!(priv_stats.incomplete, "{priv_stats:?}");
    assert_eq!(priv_stats.omitted_files, 1, "{priv_stats:?}");

    // 3. Symlinks, hard links, and WalkDir permission errors.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let outside = tempdir().unwrap();
        let ext_rs = outside.path().join("ext.rs");
        std::fs::write(&ext_rs, "pub fn ext_fn() {}\n").unwrap();

        let mixed = tempdir().unwrap();
        std::fs::write(mixed.path().join("ok.rs"), "pub fn ok_fn() {}\n").unwrap();
        symlink(&ext_rs, mixed.path().join("sym.rs")).unwrap();
        std::fs::hard_link(&ext_rs, mixed.path().join("hard.rs")).unwrap();

        let mut mixed_engine = RagEngine::new(mixed.path(), provider.clone(), RagConfig::rust());
        let mixed_stats = mixed_engine.build_index().await.unwrap();
        assert_eq!(mixed_stats.total_files, 1);
        assert!(mixed_stats.incomplete, "{mixed_stats:?}");
        assert_eq!(mixed_stats.omitted_files, 2, "{mixed_stats:?}");

        // WalkDir error aborts rebuild and retains previous live index & stats.
        let locked_ws = tempdir().unwrap();
        std::fs::create_dir_all(locked_ws.path().join("src")).unwrap();
        std::fs::write(locked_ws.path().join("src/lib.rs"), "pub fn base() {}\n").unwrap();
        let mut err_engine = RagEngine::new(locked_ws.path(), provider, RagConfig::rust());
        let before = err_engine.build_index().await.unwrap();
        assert_eq!(before.total_files, 1);
        assert!(!before.incomplete);

        let unreadable_sub = locked_ws.path().join("src/locked_sub");
        std::fs::create_dir_all(&unreadable_sub).unwrap();
        std::fs::write(unreadable_sub.join("secret.rs"), "pub fn locked() {}\n").unwrap();
        std::fs::set_permissions(&unreadable_sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let is_locked = std::fs::read_dir(&unreadable_sub).is_err();

        let rebuild_res = err_engine.build_index().await;
        std::fs::set_permissions(&unreadable_sub, std::fs::Permissions::from_mode(0o755)).unwrap();

        if is_locked {
            let err = rebuild_res.unwrap_err();
            assert!(
                format!("{err:#}").contains("previous index retained"),
                "{err:#}"
            );
            assert_eq!(err_engine.stats().total_files, 1);
            assert!(!err_engine.stats().incomplete);
        }
    }
}

#[tokio::test]
async fn update_index_propagates_omissions_and_aborts_on_walk_error_without_deleting_chunks() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

    // 1. Adding `.claude/secret.rs` (and on Unix a symlink) after a clean `build_index`
    // marks `stats().incomplete == true` and updates `omitted_files` even with zero file changes.
    let ws = tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(ws.path().join("src/lib.rs"), "pub fn public_api() {}\n").unwrap();

    let mut engine = RagEngine::new(ws.path(), provider.clone(), RagConfig::rust());
    let initial = engine.build_index().await.unwrap();
    assert!(!initial.incomplete, "{initial:?}");
    assert_eq!(initial.omitted_files, 0, "{initial:?}");

    std::fs::create_dir_all(ws.path().join(".claude")).unwrap();
    std::fs::write(
        ws.path().join(".claude/secret.rs"),
        "pub fn secret_note() {}\n",
    )
    .unwrap();
    let report = engine.update_index().await.unwrap();
    assert!(report.changes.is_empty(), "{report:?}");
    assert!(report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 1, "{report:?}");
    assert!(engine.stats().incomplete, "{:?}", engine.stats());
    assert_eq!(engine.stats().omitted_files, 1, "{:?}", engine.stats());

    #[cfg(unix)]
    {
        let outside = tempdir().unwrap();
        let ext = outside.path().join("ext.rs");
        std::fs::write(&ext, "pub fn ext_api() {}\n").unwrap();
        std::os::unix::fs::symlink(&ext, ws.path().join("src/sym.rs")).unwrap();

        let sym_report = engine.update_index().await.unwrap();
        assert!(sym_report.changes.is_empty(), "{sym_report:?}");
        assert!(sym_report.incomplete, "{sym_report:?}");
        assert_eq!(sym_report.omitted_files, 2, "{sym_report:?}");
        assert!(engine.stats().incomplete, "{:?}", engine.stats());
        assert_eq!(engine.stats().omitted_files, 2, "{:?}", engine.stats());

        std::fs::remove_file(ws.path().join("src/sym.rs")).unwrap();
    }

    std::fs::remove_dir_all(ws.path().join(".claude")).unwrap();
    let cleared_report = engine.update_index().await.unwrap();
    assert!(cleared_report.changes.is_empty(), "{cleared_report:?}");
    assert!(!cleared_report.incomplete, "{cleared_report:?}");
    assert_eq!(cleared_report.omitted_files, 0, "{cleared_report:?}");
    assert!(!engine.stats().incomplete, "{:?}", engine.stats());
    assert_eq!(engine.stats().omitted_files, 0, "{:?}", engine.stats());

    // 2. `chmod 000` subdirectory during `update_index` returns `Err` and preserves
    // previously indexed chunks (including chunks inside the locked subdirectory).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let locked_ws = tempdir().unwrap();
        let sub = locked_ws.path().join("src/sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(locked_ws.path().join("src/lib.rs"), "pub fn root_fn() {}\n").unwrap();
        let sub_file = sub.join("nested.rs");
        std::fs::write(&sub_file, "pub fn nested_preserved_fn() {}\n").unwrap();

        let mut locked_engine = RagEngine::new(locked_ws.path(), provider, RagConfig::rust());
        let built = locked_engine.build_index().await.unwrap();
        assert_eq!(built.total_files, 2);
        assert!(!built.incomplete);
        let chunks_before: Vec<(String, String)> = locked_engine
            .store
            .get_collection(&locked_engine.collection_name)
            .unwrap()
            .chunks()
            .iter()
            .map(|c| (c.id.clone(), c.content.clone()))
            .collect();
        let tracked_before = locked_engine.watcher.tracked_files.clone();

        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let is_locked = std::fs::read_dir(&sub).is_err();
        let update_res = locked_engine.update_index().await;
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();

        if is_locked {
            let err = update_res.unwrap_err();
            assert!(
                format!("{err:#}").contains("previous index retained"),
                "{err:#}"
            );
            let chunks_after: Vec<(String, String)> = locked_engine
                .store
                .get_collection(&locked_engine.collection_name)
                .unwrap()
                .chunks()
                .iter()
                .map(|c| (c.id.clone(), c.content.clone()))
                .collect();
            assert_eq!(
                chunks_after, chunks_before,
                "walk error in update_index must not delete chunks from an unreadable subdir"
            );
            assert_eq!(locked_engine.watcher.tracked_files, tracked_before);
            assert_eq!(locked_engine.stats().total_files, 2);
            assert!(!locked_engine.stats().incomplete);
        }
    }
}

#[tokio::test]
async fn load_propagates_omissions_and_fails_closed_on_walk_or_read_errors() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let parent = tempdir().unwrap();
    let root = parent.path().join("project");
    let storage = parent.path().join("cache");
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    let lib_rs = root.join("src/lib.rs");
    let sub_rs = root.join("src/sub/mod.rs");
    std::fs::write(&lib_rs, "pub fn persisted_lib() {}\n").unwrap();
    std::fs::write(&sub_rs, "pub fn persisted_sub() {}\n").unwrap();

    let mut builder =
        RagEngine::new(&root, provider.clone(), RagConfig::rust()).with_storage(&storage);
    let built = builder.build_index().await.unwrap();
    assert_eq!(built.total_files, 2);
    assert!(!built.incomplete);
    builder.save().unwrap();

    // 1. `load` on a workspace containing `.claude/secret.rs` retains current persisted chunks
    // and reports `stats().incomplete == true` and `omitted_files == 1` alongside loaded counts.
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/secret.rs"), "pub fn hidden() {}\n").unwrap();

    let mut loaded_with_private =
        RagEngine::new(&root, provider.clone(), RagConfig::rust()).with_storage(&storage);
    loaded_with_private.load().unwrap();
    assert!(
        loaded_with_private.stats().incomplete,
        "{:?}",
        loaded_with_private.stats()
    );
    assert_eq!(loaded_with_private.stats().omitted_files, 1);
    assert_eq!(loaded_with_private.stats().total_files, 2);
    assert_eq!(loaded_with_private.stats().total_chunks, built.total_chunks);
    assert_eq!(loaded_with_private.indexed_files().len(), 2);

    // 2. `chmod 000` subdirectory or unreadable allowed file during `load` returns `Err`
    // without purging persisted chunks or mutating an existing live store.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let sub_dir = root.join("src/sub");
        std::fs::set_permissions(&sub_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let dir_locked = std::fs::read_dir(&sub_dir).is_err();

        let before_chunks: Vec<String> = loaded_with_private
            .store
            .get_collection(&loaded_with_private.collection_name)
            .unwrap()
            .chunks()
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let reload_res = loaded_with_private.load();
        std::fs::set_permissions(&sub_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        if dir_locked {
            let err = reload_res.unwrap_err();
            assert!(
                format!("{err:#}").contains("persisted index retained"),
                "{err:#}"
            );
            let after_chunks: Vec<String> = loaded_with_private
                .store
                .get_collection(&loaded_with_private.collection_name)
                .unwrap()
                .chunks()
                .iter()
                .map(|c| c.id.clone())
                .collect();
            assert_eq!(after_chunks, before_chunks);
        }

        // Unreadable existing allowed file (`file_chunks_match_current` I/O error) must fail closed.
        std::fs::set_permissions(&lib_rs, std::fs::Permissions::from_mode(0o000)).unwrap();
        let file_locked = std::fs::read_to_string(&lib_rs).is_err();
        let mut fresh_loader =
            RagEngine::new(&root, provider.clone(), RagConfig::rust()).with_storage(&storage);
        let file_err_res = fresh_loader.load();
        std::fs::set_permissions(&lib_rs, std::fs::Permissions::from_mode(0o644)).unwrap();

        if file_locked {
            assert!(
                file_err_res.is_err(),
                "unreadable allowed file during load must return Err instead of silently dropping chunks"
            );
        }

        // Once permissions are restored, persisted cache is still intact on disk and loads cleanly.
        std::fs::remove_dir_all(root.join(".claude")).unwrap();
        let mut clean_loader =
            RagEngine::new(&root, provider, RagConfig::rust()).with_storage(&storage);
        clean_loader.load().unwrap();
        assert!(!clean_loader.stats().incomplete);
        assert_eq!(clean_loader.stats().omitted_files, 0);
        assert_eq!(clean_loader.stats().total_files, 2);
        assert_eq!(clean_loader.stats().total_chunks, built.total_chunks);
    }
}

#[tokio::test]
async fn scan_changes_reports_dot_directory_omissions_and_fails_on_walk_error() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

    // 1. Clean workspace (`src/lib.rs` + `.git/HEAD` + `target/gen.rs` + non-dot `pyvenv.cfg`)
    // reports `incomplete == false, omitted_files == 0`.
    let clean = tempdir().unwrap();
    std::fs::create_dir_all(clean.path().join("src")).unwrap();
    std::fs::write(clean.path().join("src/lib.rs"), "pub fn clean_ok() {}\n").unwrap();
    std::fs::create_dir_all(clean.path().join(".git")).unwrap();
    std::fs::write(clean.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(clean.path().join("target")).unwrap();
    std::fs::write(clean.path().join("target/gen.rs"), "pub fn gen_ok() {}\n").unwrap();
    std::fs::create_dir_all(clean.path().join("plain_venv")).unwrap();
    std::fs::write(
        clean.path().join("plain_venv/pyvenv.cfg"),
        "home = /usr/bin\n",
    )
    .unwrap();
    std::fs::write(clean.path().join("plain_venv/dep.rs"), "pub fn dep() {}\n").unwrap();

    let mut clean_watcher = FileWatcher::new(clean.path(), RagConfig::rust());
    let clean_report = clean_watcher.scan_changes().unwrap();
    assert_eq!(clean_report.len(), 1);
    assert!(!clean_report.incomplete, "{clean_report:?}");
    assert_eq!(clean_report.omitted_files, 0, "{clean_report:?}");

    // 2. Both excluded dot-dirs (`.worktrees`, `.venv`) and non-excluded dot-dirs (`src/.hidden`)
    // prune descent and increment `omitted_files` across `build_index` and `scan_changes`.
    for dot_rel in [".worktrees", ".venv", "src/.hidden"] {
        let dot_ws = tempdir().unwrap();
        std::fs::create_dir_all(dot_ws.path().join("src")).unwrap();
        let vis = dot_ws.path().join("src/lib.rs");
        std::fs::write(&vis, "pub fn vis_fn() {}\n").unwrap();
        std::fs::create_dir_all(dot_ws.path().join(dot_rel)).unwrap();
        std::fs::write(
            dot_ws.path().join(dot_rel).join("hidden.rs"),
            "pub fn hid_fn() {}\n",
        )
        .unwrap();

        let mut eng = RagEngine::new(dot_ws.path(), provider.clone(), RagConfig::rust());
        let stats = eng.build_index().await.unwrap();
        assert_eq!(stats.total_files, 1, "{dot_rel}: {stats:?}");
        assert!(stats.incomplete, "{dot_rel}: {stats:?}");
        assert_eq!(stats.omitted_files, 1, "{dot_rel}: {stats:?}");

        let mut watcher = FileWatcher::new(dot_ws.path(), RagConfig::rust());
        let rep = watcher.scan_changes().unwrap();
        assert_eq!(rep.len(), 1, "{dot_rel}: {rep:?}");
        assert!(matches!(&rep[0], FileChange::Added(p) if p == &vis));
        assert!(rep.incomplete, "{dot_rel}: {rep:?}");
        assert_eq!(rep.omitted_files, 1, "{dot_rel}: {rep:?}");
    }

    // 3. `chmod 000` unreadable directory causes `scan_changes()` to return `Err` instead of `Ok([])`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let err_ws = tempdir().unwrap();
        let sub = err_ws.path().join("src/locked");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(err_ws.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(sub.join("inside.rs"), "pub fn locked() {}\n").unwrap();

        let mut watcher = FileWatcher::new(err_ws.path(), RagConfig::rust());
        let first = watcher.scan_changes().unwrap();
        assert_eq!(first.len(), 2);

        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let is_locked = std::fs::read_dir(&sub).is_err();
        let err_res = watcher.scan_changes();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();

        if is_locked {
            assert!(
                err_res.is_err(),
                "scan_changes must fail closed with Err on walk error instead of returning empty changes"
            );
            assert_eq!(watcher.tracked_count(), 2);
        }
    }
}

#[tokio::test]
async fn load_marks_stats_incomplete_when_edited_file_chunks_are_stripped_until_reindexed() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));
    let parent = tempdir().unwrap();
    let root = parent.path().join("project");
    let storage = parent.path().join("cache");
    std::fs::create_dir_all(root.join("src")).unwrap();

    let lib_rs = root.join("src/lib.rs");
    let keep_rs = root.join("src/keep.rs");
    std::fs::write(&lib_rs, "pub fn initial_lib_symbol() {}\n").unwrap();
    std::fs::write(&keep_rs, "pub fn unchanged_keep_symbol() {}\n").unwrap();

    let mut builder =
        RagEngine::new(&root, provider.clone(), RagConfig::rust()).with_storage(&storage);
    let built = builder.build_index().await.unwrap();
    assert_eq!(built.total_files, 2);
    assert!(!built.incomplete);
    assert_eq!(built.omitted_files, 0);
    builder.save().unwrap();

    // Edit `src/lib.rs` after saving the cache without updating the persisted store.
    std::fs::write(&lib_rs, "pub fn edited_on_disk_lib_symbol() {}\n").unwrap();

    let mut loaded =
        RagEngine::new(&root, provider.clone(), RagConfig::rust()).with_storage(&storage);
    loaded.load().unwrap();

    // Stale `src/lib.rs` chunks were stripped without indexing the edited disk bytes, so
    // `stats()` must report `incomplete == true` and `omitted_files == 1` (`total_files == 1`).
    assert_eq!(loaded.stats().total_files, 1, "{:?}", loaded.stats());
    assert!(loaded.stats().incomplete, "{:?}", loaded.stats());
    assert_eq!(loaded.stats().omitted_files, 1, "{:?}", loaded.stats());

    // Once `update_index()` re-indexes the edited file on the clean tree, completeness returns to clean.
    let report = loaded.update_index().await.unwrap();
    assert!(report
        .changes
        .iter()
        .any(|c| matches!(c, FileChange::Added(p) if p == &lib_rs)));
    assert!(!report.incomplete, "{report:?}");
    assert_eq!(report.omitted_files, 0, "{report:?}");
    assert_eq!(loaded.stats().total_files, 2, "{:?}", loaded.stats());
    assert!(!loaded.stats().incomplete, "{:?}", loaded.stats());
    assert_eq!(loaded.stats().omitted_files, 0, "{:?}", loaded.stats());
}

#[tokio::test]
async fn update_index_returns_incomplete_report_when_no_visible_edits_exist_beside_pruned_dirs() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

    for pruned_rel in [".claude", "src/.hidden"] {
        let ws = tempdir().unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(ws.path().join("src/lib.rs"), "pub fn stable_api() {}\n").unwrap();
        std::fs::create_dir_all(ws.path().join(pruned_rel)).unwrap();
        std::fs::write(
            ws.path().join(pruned_rel).join("hidden.rs"),
            "pub fn omitted_symbol() {}\n",
        )
        .unwrap();

        let mut engine = RagEngine::new(ws.path(), provider.clone(), RagConfig::rust());
        let built = engine.build_index().await.unwrap();
        assert!(built.incomplete, "{pruned_rel}: {built:?}");
        assert!(built.omitted_files > 0, "{pruned_rel}: {built:?}");

        // Incremental `update_index()` with zero new visible edits must still surface
        // `report.incomplete && report.omitted_files > 0` on the returned `ScanChangesReport`.
        let report = engine.update_index().await.unwrap();
        assert!(report.changes.is_empty(), "{pruned_rel}: {report:?}");
        assert!(report.incomplete, "{pruned_rel}: {report:?}");
        assert!(report.omitted_files > 0, "{pruned_rel}: {report:?}");
    }
}

#[tokio::test]
async fn depth_one_gitfile_and_git_symlink_mark_build_index_and_empty_update_index_incomplete() {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

    // 1. Depth-1 `.git` regular file (gitfile) counts in `omitted_files` for both `build_index`
    // and `update_index` (including when `changes.is_empty()` and the gitfile is the only new omission).
    let ws = tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(
        ws.path().join("src/lib.rs"),
        "pub fn rag_gitfile_sym() {}\n",
    )
    .unwrap();

    let mut engine = RagEngine::new(ws.path(), provider.clone(), RagConfig::rust());
    let clean_built = engine.build_index().await.unwrap();
    assert_eq!(clean_built.total_files, 1);
    assert!(!clean_built.incomplete, "{clean_built:?}");
    assert_eq!(clean_built.omitted_files, 0, "{clean_built:?}");

    // Add depth-1 `.git` gitfile as the ONLY change after `build_index`.
    std::fs::write(ws.path().join(".git"), "gitdir: /tmp/external_worktree\n").unwrap();
    let inc_report = engine.update_index().await.unwrap();
    assert!(inc_report.changes.is_empty(), "{inc_report:?}");
    assert!(inc_report.incomplete, "{inc_report:?}");
    assert_eq!(inc_report.omitted_files, 1, "{inc_report:?}");
    assert!(engine.stats().incomplete, "{:?}", engine.stats());
    assert_eq!(engine.stats().omitted_files, 1, "{:?}", engine.stats());

    let rebuilt = engine.build_index().await.unwrap();
    assert_eq!(rebuilt.total_files, 1);
    assert!(rebuilt.incomplete, "{rebuilt:?}");
    assert_eq!(rebuilt.omitted_files, 1, "{rebuilt:?}");

    // 2. Depth-1 `.git` symlink marks both `build_index` and empty-changes `update_index` incomplete.
    #[cfg(unix)]
    {
        let sym_ws = tempdir().unwrap();
        let ext_git = tempdir().unwrap();
        std::fs::write(ext_git.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(sym_ws.path().join("src")).unwrap();
        std::fs::write(
            sym_ws.path().join("src/lib.rs"),
            "pub fn rag_gitsym_sym() {}\n",
        )
        .unwrap();

        let mut sym_engine = RagEngine::new(sym_ws.path(), provider, RagConfig::rust());
        let sym_clean = sym_engine.build_index().await.unwrap();
        assert!(!sym_clean.incomplete);
        assert_eq!(sym_clean.omitted_files, 0);

        std::os::unix::fs::symlink(ext_git.path(), sym_ws.path().join(".git")).unwrap();
        let sym_update = sym_engine.update_index().await.unwrap();
        assert!(sym_update.changes.is_empty(), "{sym_update:?}");
        assert!(sym_update.incomplete, "{sym_update:?}");
        assert_eq!(sym_update.omitted_files, 1, "{sym_update:?}");
        assert!(sym_engine.stats().incomplete);
        assert_eq!(sym_engine.stats().omitted_files, 1);

        let sym_rebuilt = sym_engine.build_index().await.unwrap();
        assert!(sym_rebuilt.incomplete, "{sym_rebuilt:?}");
        assert_eq!(sym_rebuilt.omitted_files, 1, "{sym_rebuilt:?}");
    }
}

#[tokio::test]
async fn excluded_hardlinks_dir_pattern_regular_files_and_retrieved_context_incompleteness_propagate_to_assistant_hint(
) {
    let provider = Arc::new(EmbeddingBackend::Mock(MockEmbeddingProvider::default()));

    // 1. Trailing-slash directory patterns (`generated.rs/`, `.git/`, `target/`) must NOT
    // match a regular file leaf of the same name.
    let dir_pat_ws = tempdir().unwrap();
    std::fs::create_dir_all(dir_pat_ws.path().join("src")).unwrap();
    std::fs::write(
        dir_pat_ws.path().join("src/generated.rs"),
        "pub fn regular_file_not_dir() {}\n",
    )
    .unwrap();
    let dir_pat_cfg = RagConfig {
        include_extensions: vec!["rs".into()],
        exclude_patterns: vec!["generated.rs/".into(), ".git/".into(), "target/".into()],
        min_score: -1.0,
        ..RagConfig::default()
    };
    let watcher_check = FileWatcher::new(dir_pat_ws.path(), dir_pat_cfg.clone());
    assert!(
        !watcher_check.is_excluded(&dir_pat_ws.path().join("src/generated.rs")),
        "trailing-slash directory exclude must not match a regular file leaf"
    );

    let mut clean_engine = RagEngine::new(dir_pat_ws.path(), provider.clone(), dir_pat_cfg);
    let clean_stats = clean_engine.build_index().await.unwrap();
    assert_eq!(clean_stats.total_files, 1);
    assert!(!clean_stats.incomplete);
    assert_eq!(clean_stats.omitted_files, 0);

    let clean_ctx = clean_engine.retrieve("regular_file_not_dir").await.unwrap();
    assert!(!clean_ctx.incomplete);
    assert_eq!(clean_ctx.omitted_files, 0);
    let clean_hint =
        crate::agent::Agent::format_rag_turn_hint_with(&clean_ctx, 4_000, |raw| raw.to_string())
            .expect("non-empty clean RAG hint");
    assert!(clean_hint.contains("regular_file_not_dir"), "{clean_hint}");
    assert!(
        !clean_hint.contains("RAG index incomplete"),
        "clean index must not emit incomplete caveat: {clean_hint}"
    );

    // 2. Depth-1 `.git` gitfile (even with `.git/` in `exclude_patterns`) marks `RetrievedContext`
    // incomplete across `retrieve`, `retrieve_within`, and `context_for_files`, and surfaces on
    // the assistant RAG hint.
    let gf_ws = tempdir().unwrap();
    std::fs::create_dir_all(gf_ws.path().join("src")).unwrap();
    let gf_lib = gf_ws.path().join("src/lib.rs");
    std::fs::write(&gf_lib, "pub fn gitfile_rag_symbol() {}\n").unwrap();
    std::fs::write(gf_ws.path().join(".git"), "gitdir: /tmp/external_wt\n").unwrap();

    let mut gf_cfg = RagConfig::rust();
    gf_cfg.min_score = -1.0;
    let mut gf_engine = RagEngine::new(gf_ws.path(), provider.clone(), gf_cfg);
    let gf_stats = gf_engine.build_index().await.unwrap();
    assert!(gf_stats.incomplete);
    assert_eq!(gf_stats.omitted_files, 1);

    let gf_ret = gf_engine.retrieve("gitfile_rag_symbol").await.unwrap();
    assert!(gf_ret.incomplete);
    assert_eq!(gf_ret.omitted_files, 1);

    let gf_within = gf_engine
        .retrieve_within("gitfile_rag_symbol", 4_000)
        .await
        .unwrap();
    assert!(gf_within.incomplete);
    assert_eq!(gf_within.omitted_files, 1);

    let gf_for_files = gf_engine
        .context_for_files(&[gf_lib], "gitfile_rag_symbol")
        .await
        .unwrap();
    assert!(gf_for_files.incomplete);
    assert_eq!(gf_for_files.omitted_files, 1);

    let gf_hint =
        crate::agent::Agent::format_rag_turn_hint_with(&gf_within, 4_000, |raw| raw.to_string())
            .expect("incomplete RAG hint with chunks");
    assert!(gf_hint.contains("gitfile_rag_symbol"), "{gf_hint}");
    assert!(
        gf_hint.contains("RAG index incomplete: 1 file(s)/director(ies) omitted"),
        "assistant hint must surface omitted_files caveat: {gf_hint}"
    );

    // Empty chunk match on an incomplete index must ALSO emit the incomplete-index caveat
    // when budget allows, whereas empty chunk match on a complete index returns None.
    let empty_clean = RetrievedContext {
        context: String::new(),
        sources: Vec::new(),
        token_count: 0,
        query: "missing".to_string(),
        retrieval_time_ms: 1,
        omitted_chunks: 0,
        incomplete: false,
        omitted_files: 0,
    };
    assert!(
        crate::agent::Agent::format_rag_turn_hint_with(&empty_clean, 4_000, |s| s.to_string())
            .is_none()
    );
    let empty_incomplete = RetrievedContext {
        incomplete: true,
        omitted_files: 3,
        omitted_chunks: 2,
        ..empty_clean
    };
    let empty_inc_hint =
        crate::agent::Agent::format_rag_turn_hint_with(&empty_incomplete, 4_000, |s| s.to_string())
            .expect("incomplete empty RAG retrieval must still surface caveat");
    assert!(
        empty_inc_hint.contains("RAG index incomplete: 3 file(s)/director(ies) omitted"),
        "{empty_inc_hint}"
    );
    assert!(
        empty_inc_hint.contains("2 retrieved chunk(s) omitted"),
        "{empty_inc_hint}"
    );

    // 3. Excluded hard-linked files (extension exclude `*.min.js`, exact exclude `excluded.rs`,
    // and leaf name matching directory exclude `target/`) and depth-1 `.git` symlinks MUST set
    // `incomplete == true` and `omitted_files > 0` (while a normal single-link excluded file stays 0).
    #[cfg(unix)]
    {
        let outside = tempdir().unwrap();
        let ext_js = outside.path().join("ext.min.js");
        let ext_rs = outside.path().join("ext.rs");
        let ext_target = outside.path().join("ext_target");
        std::fs::write(&ext_js, "console.log('secret');\n").unwrap();
        std::fs::write(&ext_rs, "pub fn secret_rs() {}\n").unwrap();
        std::fs::write(&ext_target, "hardlinked target leaf\n").unwrap();

        // Single-link excluded `bundle.min.js` stays clean (`omitted_files == 0`).
        let single_exc_ws = tempdir().unwrap();
        std::fs::write(single_exc_ws.path().join("lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(
            single_exc_ws.path().join("bundle.min.js"),
            "console.log(1);\n",
        )
        .unwrap();
        let mut single_exc_engine = RagEngine::new(
            single_exc_ws.path(),
            provider.clone(),
            RagConfig {
                min_score: -1.0,
                ..RagConfig::default()
            },
        );
        let single_exc_stats = single_exc_engine.build_index().await.unwrap();
        assert!(!single_exc_stats.incomplete, "{single_exc_stats:?}");
        assert_eq!(single_exc_stats.omitted_files, 0, "{single_exc_stats:?}");

        // Hard-linked excluded files increment `omitted_files` and set `RetrievedContext.incomplete`.
        let hl_exc_ws = tempdir().unwrap();
        std::fs::write(
            hl_exc_ws.path().join("lib.rs"),
            "pub fn visible_hl_symbol() {}\n",
        )
        .unwrap();
        std::fs::hard_link(&ext_js, hl_exc_ws.path().join("bundle.min.js")).unwrap();
        std::fs::hard_link(&ext_rs, hl_exc_ws.path().join("excluded.rs")).unwrap();
        std::fs::hard_link(&ext_target, hl_exc_ws.path().join("target")).unwrap();

        let mut hl_cfg = RagConfig::default();
        hl_cfg.exclude_patterns.push("excluded.rs".into());
        hl_cfg.min_score = -1.0;

        let mut hl_engine = RagEngine::new(hl_exc_ws.path(), provider.clone(), hl_cfg);
        let hl_stats = hl_engine.build_index().await.unwrap();
        assert_eq!(hl_stats.total_files, 1, "{hl_stats:?}");
        assert!(hl_stats.incomplete, "{hl_stats:?}");
        assert_eq!(hl_stats.omitted_files, 3, "{hl_stats:?}");

        let hl_ctx = hl_engine.retrieve("visible_hl_symbol").await.unwrap();
        assert!(hl_ctx.incomplete, "{hl_ctx:?}");
        assert_eq!(hl_ctx.omitted_files, 3, "{hl_ctx:?}");
        let hl_hint =
            crate::agent::Agent::format_rag_turn_hint_with(&hl_ctx, 4_000, |s| s.to_string())
                .unwrap();
        assert!(
            hl_hint.contains("RAG index incomplete: 3 file(s)/director(ies) omitted"),
            "{hl_hint}"
        );

        // Depth-1 `.git` symlink also propagates `incomplete == true` onto `RetrievedContext`.
        let gitsym_ws = tempdir().unwrap();
        let ext_git_dir = tempdir().unwrap();
        std::fs::write(ext_git_dir.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            gitsym_ws.path().join("lib.rs"),
            "pub fn gitsym_retrieved_symbol() {}\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(ext_git_dir.path(), gitsym_ws.path().join(".git")).unwrap();

        let mut gitsym_cfg = RagConfig::rust();
        gitsym_cfg.min_score = -1.0;
        let mut gitsym_engine = RagEngine::new(gitsym_ws.path(), provider, gitsym_cfg);
        gitsym_engine.build_index().await.unwrap();
        let gitsym_ctx = gitsym_engine
            .retrieve("gitsym_retrieved_symbol")
            .await
            .unwrap();
        assert!(gitsym_ctx.incomplete, "{gitsym_ctx:?}");
        assert_eq!(gitsym_ctx.omitted_files, 1, "{gitsym_ctx:?}");
    }
}
