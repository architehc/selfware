use super::*;
use tempfile::TempDir;

#[test]
fn test_symbol_kind_icons() {
    assert_eq!(SymbolKind::Function.icon(), "ƒ");
    assert_eq!(SymbolKind::Struct.icon(), "◇");
    assert_eq!(SymbolKind::Enum.icon(), "◆");
    assert_eq!(SymbolKind::Trait.icon(), "▸");
    assert_eq!(SymbolKind::Impl.icon(), "▹");
    assert_eq!(SymbolKind::Const.icon(), "C");
    assert_eq!(SymbolKind::Static.icon(), "S");
    assert_eq!(SymbolKind::Type.icon(), "T");
    assert_eq!(SymbolKind::Macro.icon(), "M");
    assert_eq!(SymbolKind::Module.icon(), "◫");
}

#[test]
fn test_symbol_kind_colors() {
    assert!(SymbolKind::Function.color().contains("33"));
    assert!(SymbolKind::Struct.color().contains("36"));
}

#[test]
fn test_symbol_creation() {
    let sym = Symbol::new(
        "test_fn".to_string(),
        SymbolKind::Function,
        PathBuf::from("src/lib.rs"),
        10,
    );
    assert_eq!(sym.name, "test_fn");
    assert_eq!(sym.kind, SymbolKind::Function);
    assert_eq!(sym.line, 10);
}

#[test]
fn test_symbol_builder() {
    let sym = Symbol::new(
        "test".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    )
    .with_signature("fn test() -> Result<()>".to_string())
    .with_doc("Test function".to_string())
    .with_visibility(Visibility::Pub)
    .with_parent("TestStruct".to_string())
    .with_column(5);

    assert_eq!(sym.signature, "fn test() -> Result<()>");
    assert_eq!(sym.doc, Some("Test function".to_string()));
    assert_eq!(sym.visibility, Visibility::Pub);
    assert_eq!(sym.parent, Some("TestStruct".to_string()));
    assert_eq!(sym.column, 5);
}

#[test]
fn test_symbol_display() {
    let sym = Symbol::new(
        "my_func".to_string(),
        SymbolKind::Function,
        PathBuf::from("src/lib.rs"),
        42,
    );
    let display = sym.display();
    assert!(display.contains("ƒ"));
    assert!(display.contains("my_func"));
    assert!(display.contains("42"));
}

#[test]
fn test_visibility_parse() {
    assert_eq!(Visibility::parse("pub fn"), Visibility::Pub);
    assert_eq!(Visibility::parse("pub(crate) fn"), Visibility::PubCrate);
    assert_eq!(Visibility::parse("pub(super) fn"), Visibility::PubSuper);
    assert_eq!(Visibility::parse("fn"), Visibility::Private);
}

#[test]
fn test_visibility_is_public() {
    assert!(Visibility::Pub.is_public());
    assert!(!Visibility::Private.is_public());
    assert!(!Visibility::PubCrate.is_public());
}

#[test]
fn test_visibility_default() {
    let v: Visibility = Default::default();
    assert_eq!(v, Visibility::Private);
}

#[test]
fn test_symbol_index_add_search() {
    let mut index = SymbolIndex::new();
    index.add(Symbol::new(
        "test_function".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    ));
    index.add(Symbol::new(
        "TestStruct".to_string(),
        SymbolKind::Struct,
        PathBuf::from("test.rs"),
        10,
    ));

    assert_eq!(index.len(), 2);
    assert!(!index.is_empty());

    let results = index.search("test");
    assert_eq!(results.len(), 2);

    let results = index.search("Struct");
    assert_eq!(results.len(), 1);
}

#[test]
fn test_symbol_index_get() {
    let mut index = SymbolIndex::new();
    index.add(Symbol::new(
        "my_fn".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    ));

    assert!(index.get("my_fn").is_some());
    assert!(index.get("nonexistent").is_none());
}

#[test]
fn test_symbol_index_in_file() {
    let mut index = SymbolIndex::new();
    let path = PathBuf::from("src/lib.rs");
    index.add(Symbol::new(
        "fn1".to_string(),
        SymbolKind::Function,
        path.clone(),
        1,
    ));
    index.add(Symbol::new(
        "fn2".to_string(),
        SymbolKind::Function,
        path.clone(),
        5,
    ));

    let symbols = index.in_file(&path).unwrap();
    assert_eq!(symbols.len(), 2);
}

#[test]
fn test_symbol_index_of_kind() {
    let mut index = SymbolIndex::new();
    index.add(Symbol::new(
        "fn1".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    ));
    index.add(Symbol::new(
        "Struct1".to_string(),
        SymbolKind::Struct,
        PathBuf::from("test.rs"),
        5,
    ));

    let funcs = index.of_kind(&SymbolKind::Function).unwrap();
    assert_eq!(funcs.len(), 1);
}

#[test]
fn test_symbol_index_functions_structs() {
    let mut index = SymbolIndex::new();
    index.add(Symbol::new(
        "fn1".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    ));
    index.add(Symbol::new(
        "Struct1".to_string(),
        SymbolKind::Struct,
        PathBuf::from("test.rs"),
        5,
    ));

    assert_eq!(index.functions().len(), 1);
    assert_eq!(index.structs().len(), 1);
}

#[test]
fn test_symbol_index_remove_file() {
    let mut index = SymbolIndex::new();
    let path = PathBuf::from("test.rs");
    index.add(Symbol::new(
        "fn1".to_string(),
        SymbolKind::Function,
        path.clone(),
        1,
    ));
    index.add(Symbol::new(
        "fn2".to_string(),
        SymbolKind::Function,
        path.clone(),
        5,
    ));

    assert_eq!(index.len(), 2);
    index.remove_file(&path);
    assert_eq!(index.len(), 0);
}

#[test]
fn test_symbol_index_clear() {
    let mut index = SymbolIndex::new();
    index.add(Symbol::new(
        "fn1".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    ));
    index.clear();
    assert!(index.is_empty());
}

#[test]
fn test_dependency_creation() {
    let dep = Dependency::new("serde".to_string(), "1.0".to_string());
    assert_eq!(dep.name, "serde");
    assert_eq!(dep.version, "1.0");
    assert!(!dep.optional);
    assert!(!dep.dev);
    assert!(!dep.build);
}

#[test]
fn test_dependency_builder() {
    let dep = Dependency::new("tokio".to_string(), "1.0".to_string())
        .with_features(vec!["full".to_string()])
        .optional()
        .dev();

    assert!(dep.optional);
    assert!(dep.dev);
    assert_eq!(dep.features, vec!["full".to_string()]);
}

#[test]
fn test_dependency_build() {
    let dep = Dependency::new("proc-macro2".to_string(), "1.0".to_string()).build();
    assert!(dep.build);
}

#[test]
fn test_dependency_graph_parse() {
    let toml_content = r#"
[package]
name = "test"
version = "0.1.0"

[dependencies]
serde = "1.0"
tokio = { version = "1.35", features = ["full"] }

[dev-dependencies]
tempfile = "3.9"

[features]
default = []
full = ["tokio/full"]
"#;

    let graph = DependencyGraph::parse(toml_content).unwrap();
    assert_eq!(graph.package_name, Some("test".to_string()));
    assert_eq!(graph.package_version, Some("0.1.0".to_string()));
    assert_eq!(graph.dependencies.len(), 2);
    assert_eq!(graph.dev_dependencies.len(), 1);
    assert!(graph.features.contains_key("full"));
}

#[test]
fn test_dependency_graph_find() {
    let toml_content = r#"
[package]
name = "test"
version = "0.1.0"

[dependencies]
serde = "1.0"
"#;

    let graph = DependencyGraph::parse(toml_content).unwrap();
    assert!(graph.find("serde").is_some());
    assert!(graph.find("nonexistent").is_none());
}

#[test]
fn test_dependency_graph_count() {
    let toml_content = r#"
[package]
name = "test"
version = "0.1.0"

[dependencies]
a = "1.0"
b = "1.0"

[dev-dependencies]
c = "1.0"
"#;

    let graph = DependencyGraph::parse(toml_content).unwrap();
    assert_eq!(graph.count(), 3);
}

#[test]
fn test_git_state_new() {
    let state = GitState::new();
    assert!(state.branch.is_none());
    assert!(state.commit.is_none());
    assert!(!state.dirty);
}

#[test]
fn test_git_state_summary() {
    let mut state = GitState::new();
    state.branch = Some("main".to_string());
    state.dirty = true;
    state.modified = vec![PathBuf::from("file.rs")];
    state.ahead = 2;

    let summary = state.summary();
    assert!(summary.contains("main"));
    assert!(summary.contains("changes"));
    assert!(summary.contains("↑2"));
}

#[test]
fn test_detect_language() {
    assert_eq!(detect_language("rs"), Some("Rust".to_string()));
    assert_eq!(detect_language("py"), Some("Python".to_string()));
    assert_eq!(detect_language("js"), Some("JavaScript".to_string()));
    assert_eq!(detect_language("ts"), Some("TypeScript".to_string()));
    assert_eq!(detect_language("go"), Some("Go".to_string()));
    assert_eq!(detect_language("unknown"), None);
}

#[test]
fn test_detect_language_case_insensitive() {
    assert_eq!(detect_language("RS"), Some("Rust".to_string()));
    assert_eq!(detect_language("Py"), Some("Python".to_string()));
}

#[test]
fn test_file_entry_from_path() {
    let temp = TempDir::new().unwrap();
    let file_path = temp.path().join("test.rs");
    std::fs::write(&file_path, "fn main() {}").unwrap();

    let entry = FileEntry::from_path(file_path).unwrap();
    assert_eq!(entry.extension, Some("rs".to_string()));
    assert_eq!(entry.language, Some("Rust".to_string()));
    assert!(entry.size > 0);
}

#[test]
fn test_file_entry_count_lines() {
    let temp = TempDir::new().unwrap();
    let file_path = temp.path().join("test.rs");
    std::fs::write(&file_path, "line1\nline2\nline3").unwrap();

    let mut entry = FileEntry::from_path(file_path).unwrap();
    let count = entry.count_lines().unwrap();
    assert_eq!(count, 3);
    assert_eq!(entry.lines, Some(3));
}

#[test]
fn test_file_index_add_get() {
    let mut index = FileIndex::new();
    let entry = FileEntry {
        path: PathBuf::from("src/lib.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    };

    index.add(entry);
    assert_eq!(index.len(), 1);
    assert!(index.get(Path::new("src/lib.rs")).is_some());
}

#[test]
fn test_file_index_by_extension() {
    let mut index = FileIndex::new();
    index.add(FileEntry {
        path: PathBuf::from("a.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });
    index.add(FileEntry {
        path: PathBuf::from("b.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });

    let rust_files = index.by_extension("rs");
    assert_eq!(rust_files.len(), 2);
}

#[test]
fn test_file_index_by_language() {
    let mut index = FileIndex::new();
    index.add(FileEntry {
        path: PathBuf::from("a.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });

    let rust_files = index.by_language("Rust");
    assert_eq!(rust_files.len(), 1);
}

#[test]
fn test_file_index_remove() {
    let mut index = FileIndex::new();
    let path = PathBuf::from("test.rs");
    index.add(FileEntry {
        path: path.clone(),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });

    assert_eq!(index.len(), 1);
    index.remove(&path);
    assert_eq!(index.len(), 0);
}

#[test]
fn test_file_index_clear() {
    let mut index = FileIndex::new();
    index.add(FileEntry {
        path: PathBuf::from("test.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });

    index.clear();
    assert!(index.is_empty());
}

#[test]
fn test_file_index_language_stats() {
    let mut index = FileIndex::new();
    index.add(FileEntry {
        path: PathBuf::from("a.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    });
    index.add(FileEntry {
        path: PathBuf::from("b.py"),
        size: 100,
        modified: Utc::now(),
        extension: Some("py".to_string()),
        language: Some("Python".to_string()),
        lines: None,
    });

    let stats = index.language_stats();
    assert_eq!(stats.get("Rust"), Some(&1));
    assert_eq!(stats.get("Python"), Some(&1));
}

#[test]
fn test_pattern_category_icons() {
    assert_eq!(PatternCategory::Design.icon(), "🏗️");
    assert_eq!(PatternCategory::AntiPattern.icon(), "⚠️");
    assert_eq!(PatternCategory::Convention.icon(), "📏");
    assert_eq!(PatternCategory::Security.icon(), "🔒");
    assert_eq!(PatternCategory::Performance.icon(), "⚡");
    assert_eq!(PatternCategory::Testing.icon(), "🧪");
}

#[test]
fn test_code_pattern_creation() {
    let mut pattern = CodePattern::new(
        "unwrap_usage".to_string(),
        "Direct unwrap calls".to_string(),
        PatternCategory::AntiPattern,
    );

    pattern.add_location(PathBuf::from("test.rs"), 10, ".unwrap()".to_string());
    assert_eq!(pattern.locations.len(), 1);
}

#[test]
fn test_pattern_rule_creation() {
    let rule = PatternRule::new(
        "test_rule",
        PatternCategory::Convention,
        "Test description",
        r"fn\s+test",
    )
    .unwrap();

    assert_eq!(rule.name, "test_rule");
    assert!(rule.regex.is_match("fn test()"));
}

#[test]
fn test_pattern_detector_new() {
    let detector = PatternDetector::new();
    assert!(!detector.rules.is_empty());
}

#[test]
fn test_pattern_detector_analyze() {
    let mut detector = PatternDetector::new();
    let content = r#"
fn main() {
    let x = Some(1).unwrap();
    // TODO: fix this
}
"#;
    detector.analyze(Path::new("test.rs"), content);

    let patterns = detector.patterns();
    assert!(!patterns.is_empty());
}

#[test]
fn test_pattern_detector_by_category() {
    let mut detector = PatternDetector::new();
    let content = "let x = val.unwrap();";
    detector.analyze(Path::new("test.rs"), content);

    let anti = detector.by_category(&PatternCategory::AntiPattern);
    assert!(!anti.is_empty());
}

#[test]
fn test_pattern_detector_anti_patterns() {
    let mut detector = PatternDetector::new();
    detector.analyze(Path::new("test.rs"), ".unwrap()");

    let anti = detector.anti_patterns();
    assert!(!anti.is_empty());
}

#[test]
fn test_pattern_detector_clear() {
    let mut detector = PatternDetector::new();
    detector.analyze(Path::new("test.rs"), ".unwrap()");
    detector.clear();
    assert!(detector.patterns().is_empty());
}

#[test]
fn test_pattern_detector_add_rule() {
    let mut detector = PatternDetector::new();
    let rule = PatternRule::new(
        "custom",
        PatternCategory::Convention,
        "Custom rule",
        r"custom_pattern",
    )
    .unwrap();

    let initial_count = detector.rules.len();
    detector.add_rule(rule);
    assert_eq!(detector.rules.len(), initial_count + 1);
}

#[test]
fn test_pattern_detector_summary() {
    let mut detector = PatternDetector::new();
    detector.analyze(Path::new("test.rs"), "val.unwrap(); // TODO: fix");

    let summary = detector.summary();
    assert!(summary.contains_key(&PatternCategory::AntiPattern));
    assert!(summary.contains_key(&PatternCategory::Convention));
}

#[test]
fn test_project_intelligence_new() {
    let intel = ProjectIntelligence::new(PathBuf::from("/tmp/test"));
    assert_eq!(intel.root(), Path::new("/tmp/test"));
}

#[test]
fn test_project_intelligence_accessors() {
    let intel = ProjectIntelligence::new(PathBuf::from("/tmp/test"));
    assert!(intel
        .symbols()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
    assert!(intel
        .files()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
}

#[test]
fn test_project_intelligence_search_empty() {
    let intel = ProjectIntelligence::new(PathBuf::from("/tmp/test"));
    let results = intel.search("test");
    assert!(results.is_empty());
}

#[test]
fn test_search_result_display() {
    let sym = Symbol::new(
        "test".to_string(),
        SymbolKind::Function,
        PathBuf::from("test.rs"),
        1,
    );
    let result = SearchResult::Symbol(sym);
    assert!(result.display().contains("test"));
}

#[test]
fn test_search_result_file_display() {
    let entry = FileEntry {
        path: PathBuf::from("src/lib.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: None,
    };
    let result = SearchResult::File(entry);
    assert!(result.display().contains("lib.rs"));
}

#[test]
fn test_search_result_pattern_display() {
    let pattern = CodePattern::new(
        "test_pattern".to_string(),
        "Test".to_string(),
        PatternCategory::Testing,
    );
    let result = SearchResult::Pattern(pattern);
    assert!(result.display().contains("test_pattern"));
}

#[test]
fn test_project_intelligence_refresh_in_temp() {
    let temp = TempDir::new().unwrap();
    let cargo_path = temp.path().join("Cargo.toml");
    std::fs::write(
        &cargo_path,
        r#"
[package]
name = "test"
version = "0.1.0"

[dependencies]
serde = "1.0"
"#,
    )
    .unwrap();

    let src_dir = temp.path().join("src");
    std::fs::create_dir(&src_dir).unwrap();
    std::fs::write(src_dir.join("lib.rs"), "pub fn hello() {}").unwrap();

    let mut intel = ProjectIntelligence::new(temp.path().to_path_buf());
    intel.refresh().unwrap();

    // Check dependencies were parsed
    let deps = intel
        .dependencies()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    assert!(deps.find("serde").is_some());

    // The refresh succeeded without error, which is the main check
    // File indexing depends on walkdir behavior with temp dirs
}

#[cfg(unix)]
#[test]
fn project_intelligence_omits_discovered_hard_links() {
    let root = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let src = root.path().join("src");
    std::fs::create_dir(&src).unwrap();
    let visible = src.join("visible.rs");
    std::fs::write(&visible, "pub fn visible_symbol() {}\n").unwrap();
    let secret = outside.path().join("secret.rs");
    std::fs::write(&secret, "pub fn hard_link_secret_symbol() {}\n").unwrap();
    let linked = src.join("linked.rs");
    std::fs::hard_link(&secret, &linked).unwrap();

    let mut intel = ProjectIntelligence::new(root.path().to_path_buf());
    intel.refresh().unwrap();

    let files = intel
        .files()
        .read()
        .unwrap_or_else(|error| error.into_inner());
    assert!(files.get(&visible).is_some());
    assert!(files.get(&linked).is_none());
    drop(files);
    let symbols = intel
        .symbols()
        .read()
        .unwrap_or_else(|error| error.into_inner());
    assert!(symbols.get("visible_symbol").is_some());
    assert!(symbols.get("hard_link_secret_symbol").is_none());

    // The exact-file API remains available for a caller that names the file.
    assert!(FileEntry::from_path(linked).is_ok());
}

#[test]
fn test_project_intelligence_index_files_manually() {
    let intel = ProjectIntelligence::new(PathBuf::from("/tmp/test"));

    // Test manual file addition
    let mut files = intel.files().write().unwrap_or_else(|e| e.into_inner());
    files.add(FileEntry {
        path: PathBuf::from("test.rs"),
        size: 100,
        modified: Utc::now(),
        extension: Some("rs".to_string()),
        language: Some("Rust".to_string()),
        lines: Some(10),
    });
    assert_eq!(files.len(), 1);
}

#[test]
fn test_rust_symbol_indexing() {
    let intel = ProjectIntelligence::new(PathBuf::from("/tmp/test"));
    let mut index = SymbolIndex::new();
    let content = r#"
pub fn public_function() {}
fn private_function() {}
pub struct MyStruct {}
pub enum MyEnum {}
pub trait MyTrait {}
impl MyStruct {}
pub const MY_CONST: u32 = 1;
pub type MyType = u32;
macro_rules! my_macro { () => {} }
"#;
    intel.index_rust_symbols(&mut index, Path::new("test.rs"), content);

    assert!(!index.functions().is_empty());
    assert!(!index.structs().is_empty());
    assert!(index.get("MyEnum").is_some());
    assert!(index.get("MyTrait").is_some());
    assert!(index.get("MyStruct").is_some()); // Both struct and impl
}

#[test]
fn test_rust_symbol_indexing_qualifiers_and_search_truncation() {
    let mut index = SymbolIndex::new();
    let content = r#"
pub const fn const_fn_item() -> usize { 1 }
pub unsafe extern "C" fn ffi_fn_item() {}
default fn default_fn_item() {}
"#;
    for sym in ProjectIntelligence::extract_rust_symbols(Path::new("quals.rs"), content) {
        index.add(sym);
    }
    assert_eq!(index.functions().len(), 3);
    assert!(index.get("const_fn_item").is_some());
    assert!(index.get("ffi_fn_item").is_some());
    assert!(index.get("default_fn_item").is_some());

    let (kept, total, truncated) = index.search_with_limit("fn_item", 2);
    assert_eq!(kept.len(), 2);
    assert_eq!(total, 3);
    assert!(truncated);
}

#[test]
fn test_extract_rust_symbols_checked_handles_same_line_attributes_and_unclosed_attr() {
    let content = r#"
#[inline] pub fn hot_fn() {}
#[derive(Debug)] pub struct AttrStruct;
#[derive(Clone)] pub enum AttrEnum { One }
#[cfg(unix)] pub unsafe trait AttrTrait {}
#[cfg(unix)] impl AttrTrait for AttrStruct {}
#[allow(dead_code)] pub const ATTR_CONST: usize = 7;
#[allow(dead_code)] pub type AttrAlias = u64;
#[cfg(test)] pub mod attr_mod {}
"#;
    let (symbols, partial) =
        ProjectIntelligence::extract_rust_symbols_checked(Path::new("attrs.rs"), content);
    assert!(!partial, "expected partial=false, got symbols={symbols:?}");
    let names: Vec<(&str, SymbolKind)> = symbols
        .iter()
        .map(|s| (s.name.as_str(), s.kind.clone()))
        .collect();
    for expected in [
        ("hot_fn", SymbolKind::Function),
        ("AttrStruct", SymbolKind::Struct),
        ("AttrEnum", SymbolKind::Enum),
        ("AttrTrait", SymbolKind::Trait),
        ("AttrStruct", SymbolKind::Impl),
        ("ATTR_CONST", SymbolKind::Const),
        ("AttrAlias", SymbolKind::Type),
        ("attr_mod", SymbolKind::Module),
    ] {
        assert!(
            names.contains(&expected),
            "missing {expected:?} in {names:?}"
        );
    }

    let (_, broken_partial) = ProjectIntelligence::extract_rust_symbols_checked(
        Path::new("broken.rs"),
        "#[inline pub fn broken() {}\n",
    );
    assert!(broken_partial, "unclosed attribute must mark partial=true");
}

#[test]
fn test_search_symbols_with_limit_reports_raw_matches_and_filtered_out() {
    let temp = TempDir::new().unwrap();
    let src = temp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        src.join("trusted.rs"),
        "pub fn target_alpha() {}\npub fn target_beta() {}\n",
    )
    .unwrap();
    std::fs::write(
        src.join("untrusted.rs"),
        "pub fn target_gamma() {}\npub fn target_delta() {}\npub fn target_epsilon() {}\n",
    )
    .unwrap();

    let mut intel = ProjectIntelligence::new(temp.path().to_path_buf());
    intel.refresh().unwrap();

    let (kept, total_matches, raw_matches, filtered_out, truncated) =
        intel.search_symbols_with_limit("target_", 10, |sym| !sym.file.ends_with("untrusted.rs"));
    assert_eq!(kept.len(), 2);
    assert_eq!(total_matches, 2);
    assert_eq!(raw_matches, 5);
    assert_eq!(filtered_out, 3);
    assert!(
        truncated,
        "trust-filtered drops must keep truncated=true even when kept <= limit"
    );
}

#[cfg(unix)]
#[test]
fn project_intelligence_marks_symlink_files_symlink_dirs_and_non_utf8_incomplete() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let outside = TempDir::new().unwrap();
    std::fs::write(
        outside.path().join("ext.rs"),
        "pub fn ext_only_symbol() {}\n",
    )
    .unwrap();

    // 1. Symlink file inside workspace marks completeness incomplete.
    let sym_file_ws = TempDir::new().unwrap();
    std::fs::create_dir_all(sym_file_ws.path().join("src")).unwrap();
    std::fs::write(sym_file_ws.path().join("src/lib.rs"), "pub fn base() {}\n").unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("ext.rs"),
        sym_file_ws.path().join("src/sym.rs"),
    )
    .unwrap();
    let mut intel_file = ProjectIntelligence::new(sym_file_ws.path().to_path_buf());
    intel_file.refresh().unwrap();
    assert!(intel_file.completeness().is_incomplete());
    assert_eq!(intel_file.completeness().skipped_files, 1);

    // 2. Unfollowed symlink directory inside workspace marks completeness incomplete.
    let sym_dir_ws = TempDir::new().unwrap();
    std::fs::create_dir_all(sym_dir_ws.path().join("src")).unwrap();
    std::fs::write(sym_dir_ws.path().join("src/lib.rs"), "pub fn base() {}\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), sym_dir_ws.path().join("src/linked_dir")).unwrap();
    let mut intel_dir = ProjectIntelligence::new(sym_dir_ws.path().to_path_buf());
    intel_dir.refresh().unwrap();
    assert!(intel_dir.completeness().is_incomplete());
    assert_eq!(intel_dir.completeness().skipped_files, 1);

    // 3. Non-UTF-8 file (on filesystems that permit raw non-UTF-8 bytes) is skipped and marks incomplete.
    let non_utf8_ws = TempDir::new().unwrap();
    std::fs::create_dir_all(non_utf8_ws.path().join("src")).unwrap();
    std::fs::write(non_utf8_ws.path().join("src/lib.rs"), "pub fn base() {}\n").unwrap();
    let bad_path = non_utf8_ws
        .path()
        .join("src")
        .join(OsStr::from_bytes(b"bad_\xff.rs"));
    if std::fs::write(&bad_path, "pub fn bad() {}\n").is_ok() {
        let mut intel_bad = ProjectIntelligence::new(non_utf8_ws.path().to_path_buf());
        intel_bad.refresh().unwrap();
        assert!(intel_bad.completeness().is_incomplete());
        assert_eq!(intel_bad.completeness().skipped_files, 1);
        let files = intel_bad.files().read().unwrap();
        assert!(files.get(&bad_path).is_none());
    }
}

#[test]
fn project_intelligence_tracks_non_rust_code_files_as_incomplete_while_pure_rust_stays_complete() {
    // 1. Pure-Rust workspace with Cargo.toml, README.md, and JSON config stays complete.
    let pure_rust = TempDir::new().unwrap();
    std::fs::create_dir_all(pure_rust.path().join("src")).unwrap();
    std::fs::write(
        pure_rust.path().join("Cargo.toml"),
        "[package]\nname = \"pure\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(pure_rust.path().join("README.md"), "# Pure Rust\n").unwrap();
    std::fs::write(pure_rust.path().join("settings.json"), "{}\n").unwrap();
    std::fs::write(
        pure_rust.path().join("src/lib.rs"),
        "pub fn rust_entry() -> usize { 1 }\n",
    )
    .unwrap();

    let mut intel_rust = ProjectIntelligence::new(pure_rust.path().to_path_buf());
    intel_rust.refresh().unwrap();
    let rust_comp = intel_rust.completeness();
    assert_eq!(rust_comp.unsupported_symbol_files, 0);
    assert!(!rust_comp.is_incomplete(), "{rust_comp:?}");
    let (hits, _, _, _, rust_trunc) =
        intel_rust.search_symbols_with_limit("rust_entry", 10, |_| true);
    assert_eq!(hits.len(), 1);
    assert!(!rust_trunc);

    // 2. Python/TypeScript-only workspace marks unsupported_symbol_files and truncated search.
    let non_rust = TempDir::new().unwrap();
    std::fs::write(
        non_rust.path().join("app.py"),
        "def run_app():\n    return 1\n",
    )
    .unwrap();
    std::fs::write(
        non_rust.path().join("index.ts"),
        "export function boot(): number { return 1; }\n",
    )
    .unwrap();

    let mut intel_non_rust = ProjectIntelligence::new(non_rust.path().to_path_buf());
    intel_non_rust.refresh().unwrap();
    let non_rust_comp = intel_non_rust.completeness();
    assert_eq!(non_rust_comp.unsupported_symbol_files, 2);
    assert!(non_rust_comp.is_incomplete());
    assert_eq!(non_rust_comp.omitted_count(), 2);
    let (empty_hits, _, _, _, non_rust_trunc) =
        intel_non_rust.search_symbols_with_limit("run_app", 10, |_| true);
    assert!(empty_hits.is_empty());
    assert!(non_rust_trunc);

    // 3. Polyglot Rust + Python + Go workspace marks completeness incomplete and search truncated.
    let polyglot = TempDir::new().unwrap();
    std::fs::create_dir_all(polyglot.path().join("src")).unwrap();
    std::fs::write(
        polyglot.path().join("Cargo.toml"),
        "[package]\nname = \"poly\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        polyglot.path().join("src/lib.rs"),
        "pub fn poly_rust_fn() {}\n",
    )
    .unwrap();
    std::fs::write(
        polyglot.path().join("helper.py"),
        "def py_helper():\n    pass\n",
    )
    .unwrap();
    std::fs::write(
        polyglot.path().join("main.go"),
        "package main\nfunc main() {}\n",
    )
    .unwrap();

    let mut intel_poly = ProjectIntelligence::new(polyglot.path().to_path_buf());
    intel_poly.refresh().unwrap();
    let poly_comp = intel_poly.completeness();
    assert_eq!(poly_comp.unsupported_symbol_files, 2);
    assert!(poly_comp.is_incomplete());
    let (poly_hits, _, _, _, poly_hit_trunc) =
        intel_poly.search_symbols_with_limit("poly_rust_fn", 10, |_| true);
    assert_eq!(poly_hits.len(), 1);
    assert!(poly_hit_trunc);
}

#[test]
fn test_extract_rust_symbols_checked_semicolon_mods_and_qualified_const_type_static() {
    let content = r#"
mod sub;
pub mod pub_sub;
pub(crate) mod crate_sub;
#[cfg(test)] pub mod attr_sub;
const _: () = ();

pub struct Carrier {
    pub value: usize,
}

impl Carrier {
    default const DEFAULT_CAP: usize = 16;
    pub default const PUB_DEFAULT_CAP: usize = 32;
    default type Assoc = u64;
    pub default type PubAssoc = u32;

    pub fn compute(&self) -> usize {
        let union = [self.value];
        let base =
            const { 4 + 4 };
        union.len() + base
    }
}

default static DEFAULT_GLOBAL: usize = 1;
pub default static PUB_DEFAULT_GLOBAL: usize = 2;

unsafe extern "C" {
    unsafe static EXT_UNSAFE: i32;
    pub unsafe static mut EXT_PUB_UNSAFE_MUT: i32;
    safe static EXT_SAFE: i32;
    pub safe static EXT_PUB_SAFE: i32;
    safe fn ext_safe_fn(x: i32) -> i32;
}
"#;

    let (symbols, partial) =
        ProjectIntelligence::extract_rust_symbols_checked(Path::new("complete.rs"), content);
    assert!(
        !partial,
        "semicolon mods, qualified const/type/static, and standard struct+impl+fn must be complete; got symbols={symbols:?}"
    );

    let names: Vec<(&str, SymbolKind, Visibility)> = symbols
        .iter()
        .map(|s| (s.name.as_str(), s.kind.clone(), s.visibility.clone()))
        .collect();
    for expected in [
        ("sub", SymbolKind::Module, Visibility::Private),
        ("pub_sub", SymbolKind::Module, Visibility::Pub),
        ("crate_sub", SymbolKind::Module, Visibility::PubCrate),
        ("attr_sub", SymbolKind::Module, Visibility::Pub),
        ("_", SymbolKind::Const, Visibility::Private),
        ("Carrier", SymbolKind::Struct, Visibility::Pub),
        ("Carrier", SymbolKind::Impl, Visibility::Private),
        ("DEFAULT_CAP", SymbolKind::Const, Visibility::Private),
        ("PUB_DEFAULT_CAP", SymbolKind::Const, Visibility::Pub),
        ("Assoc", SymbolKind::Type, Visibility::Private),
        ("PubAssoc", SymbolKind::Type, Visibility::Pub),
        ("compute", SymbolKind::Function, Visibility::Pub),
        ("DEFAULT_GLOBAL", SymbolKind::Static, Visibility::Private),
        ("PUB_DEFAULT_GLOBAL", SymbolKind::Static, Visibility::Pub),
        ("EXT_UNSAFE", SymbolKind::Static, Visibility::Private),
        ("EXT_PUB_UNSAFE_MUT", SymbolKind::Static, Visibility::Pub),
        ("EXT_SAFE", SymbolKind::Static, Visibility::Private),
        ("EXT_PUB_SAFE", SymbolKind::Static, Visibility::Pub),
        ("ext_safe_fn", SymbolKind::Function, Visibility::Private),
    ] {
        assert!(
            names.contains(&expected),
            "missing {expected:?} in extracted symbols: {names:?}"
        );
    }
}

#[test]
fn test_extract_rust_symbols_checked_marks_malformed_or_unextracted_items_partial() {
    let cases = [
        ("malformed_const_no_name.rs", "pub const;\n"),
        (
            "malformed_const_digit.rs",
            "default const 123: usize = 1;\n",
        ),
        ("malformed_const_no_colon.rs", "pub const BAD_CONST = 1;\n"),
        (
            "malformed_const_split.rs",
            "pub const\nSPLIT_CONST: usize = 1;\n",
        ),
        (
            "malformed_const_vis.rs",
            "pub(crate const BAD_VIS: usize = 1;\n",
        ),
        ("malformed_static_no_name.rs", "pub static;\n"),
        ("malformed_static_mut_only.rs", "pub static mut;\n"),
        (
            "malformed_static_no_colon.rs",
            "unsafe static BAD_STATIC = 0;\n",
        ),
        (
            "malformed_static_vis.rs",
            "pub(crate static BAD_STATIC: u32 = 0;\n",
        ),
        ("malformed_type_no_name.rs", "default type = u32;\n"),
        ("malformed_type_trailing.rs", "pub type BadType 123;\n"),
        ("malformed_type_vis.rs", "pub(crate type BadVis = u32;\n"),
        ("malformed_mod_no_name.rs", "pub mod ;\n"),
        ("malformed_mod_unterminated.rs", "pub mod missing_delim\n"),
        (
            "malformed_mod_unclosed_brace.rs",
            "pub mod unclosed_mod {\n",
        ),
        (
            "unextracted_union.rs",
            "pub union RawBits { pub raw: u64 }\n",
        ),
    ];

    for (file_name, src) in cases {
        let (symbols, partial) =
            ProjectIntelligence::extract_rust_symbols_checked(Path::new(file_name), src);
        assert!(
            partial,
            "case {file_name} ({src:?}) must set partial=true, got partial=false with symbols={symbols:?}"
        );
    }

    // End-to-end workspace refresh propagates partial_symbol_files -> completeness().is_incomplete().
    let ws = TempDir::new().unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(
        ws.path().join("src/broken_item.rs"),
        "pub fn ok_fn() {}\npub const\nBROKEN_SPLIT: usize = 1;\n",
    )
    .unwrap();
    let mut intel = ProjectIntelligence::new(ws.path().to_path_buf());
    intel.refresh().unwrap();
    assert_eq!(intel.completeness().partial_symbol_files, 1);
    assert!(intel.completeness().is_incomplete());
}

#[test]
fn test_extract_rust_symbols_checked_handles_parens_closures_lifetimes_and_missing_semicolons() {
    let clean_src = "pub fn with_closure_and_static<T: 'static>(v: usize, buf: &[u8; 4]) -> &'static str where T: 'static { let _ = (buf, std::iter::once(v).map(|x| { let y = x + 1; y })); \"ok\" } pub fn second_fn() {}\n";
    let (clean_syms, clean_partial) =
        ProjectIntelligence::extract_rust_symbols_checked(Path::new("clean.rs"), clean_src);
    assert!(
        !clean_partial,
        "balanced closure inside parens and 'static bounds must not set partial: {clean_syms:?}"
    );
    assert!(clean_syms
        .iter()
        .any(|s| s.name == "with_closure_and_static"));
    assert!(clean_syms.iter().any(|s| s.name == "second_fn"));

    for bad_src in [
        "pub type MissingSemi = i32 pub fn trailing_fn() {}\n",
        "pub const MISSING_SEMI_CONST: usize = 1\npub fn next_item() {}\n",
        "pub static MISSING_SEMI_STATIC: usize = 1\npub fn next_item() {}\n",
    ] {
        let (syms, partial) =
            ProjectIntelligence::extract_rust_symbols_checked(Path::new("bad.rs"), bad_src);
        assert!(
            partial,
            "missing semicolon before trailing declaration must set partial=true on {bad_src:?}, got {syms:?}"
        );
    }
}
