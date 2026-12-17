use super::*;

#[test]
fn test_context_map_budget_allocation() {
    let map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    assert_eq!(map.budget(), 75_000);
    assert_eq!(map.compression_headroom(), 20_000);
    assert_eq!(map.thinking_reserve(), 5_000);
    assert_eq!(map.remaining(), 75_000);
}

#[test]
fn test_register_tree_entry() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);
    assert_eq!(map.file_count(), 1);
    assert_eq!(
        map.level_of(Path::new("src/main.rs")),
        Some(ContextMode::Map)
    );
    assert!(map.total_tokens() > 0);
}

#[test]
fn test_load_skeleton_upgrades_from_tree() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);
    let before = map.total_tokens();

    let skeleton = FileSkeleton {
        path: "src/main.rs".into(),
        items: vec![SkeletonItem::Function {
            name: "main".into(),
            signature: "fn main()".into(),
            line: 1,
        }],
        token_count: 50,
    };
    map.load_skeleton(Path::new("src/main.rs"), skeleton);

    assert_eq!(
        map.level_of(Path::new("src/main.rs")),
        Some(ContextMode::Lite)
    );
    assert!(map.total_tokens() > before);
}

#[test]
fn test_load_full_and_downgrade() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);

    // First load skeleton so we can downgrade later.
    let skeleton = FileSkeleton {
        path: "src/main.rs".into(),
        items: vec![],
        token_count: 20,
    };
    map.load_skeleton(Path::new("src/main.rs"), skeleton);

    // Load full (use enough content to exceed skeleton cost of 20 tokens).
    map.load_full(
        Path::new("src/main.rs"),
        "fn main() {\n".to_string() + &"    let x = 1;\n".repeat(50) + "}",
    );
    assert_eq!(
        map.level_of(Path::new("src/main.rs")),
        Some(ContextMode::Full)
    );
    let full_tokens = map.total_tokens();

    // Downgrade.
    let freed = map.downgrade_to_skeleton(Path::new("src/main.rs"));
    assert!(freed > 0);
    assert_eq!(
        map.level_of(Path::new("src/main.rs")),
        Some(ContextMode::Lite)
    );
    assert!(map.total_tokens() < full_tokens);
}

#[test]
fn test_compress_to_fit_frees_oldest() {
    let mut map = ContextMap::new(10_000, 0.75, 0.20, 0.05);
    // Budget is 7500 tokens.

    // Load two files at L3 with enough content to be meaningful.
    map.register_tree_entry("old.rs".into(), 100);
    map.load_skeleton(
        Path::new("old.rs"),
        FileSkeleton {
            path: "old.rs".into(),
            items: vec![],
            token_count: 50,
        },
    );
    // ~1000+ tokens of content
    map.load_full(
        Path::new("old.rs"),
        "fn process() { let x = 1; }\n".repeat(100),
    );

    // Touch new.rs after old.rs so old.rs is older.
    std::thread::sleep(std::time::Duration::from_millis(10));
    map.register_tree_entry("new.rs".into(), 100);
    map.load_skeleton(
        Path::new("new.rs"),
        FileSkeleton {
            path: "new.rs".into(),
            items: vec![],
            token_count: 50,
        },
    );
    map.load_full(
        Path::new("new.rs"),
        "fn handler() { let y = 2; }\n".repeat(100),
    );

    let before = map.total_tokens();
    // Request more space than available.
    let freed = map.compress_to_fit(map.remaining() + 500);
    assert!(freed > 0, "should have freed tokens by downgrading");
    assert!(map.total_tokens() < before);
    // old.rs should be downgraded first (it was accessed earlier).
    assert_eq!(map.level_of(Path::new("old.rs")), Some(ContextMode::Lite));
}

#[tokio::test]
async fn test_can_load_estimate() {
    let mut map = ContextMap::new(1_000, 0.75, 0.20, 0.05);
    // Budget is 750 tokens.

    // Load a file at L3 that uses most of the budget.
    map.register_tree_entry("existing.rs".into(), 100);
    let big_content = "let x = 1;\n".repeat(200); // ~200 lines, ~600+ tokens
    map.load_full(Path::new("existing.rs"), big_content);

    // Now try to load another file — should not fit.
    map.register_tree_entry("new.rs".into(), 9000);
    let estimate = map.can_load(Path::new("new.rs"), ContextMode::Full).await;
    assert!(estimate.estimated_tokens > 0);
    // Budget mostly consumed + new file estimate → should not fit.
    assert!(estimate.usage_pct > 0.5, "should show significant usage");
}

#[test]
fn test_modality_detection() {
    assert!(matches!(
        ContextModality::from_task("merge the auth module with the session handler"),
        ContextModality::Merge { .. }
    ));
    assert!(matches!(
        ContextModality::from_task("review all rust files"),
        ContextModality::Review
    ));
    assert!(matches!(
        ContextModality::from_task("refactor execution.rs into smaller components"),
        ContextModality::Refactor { .. }
    ));
    assert!(matches!(
        ContextModality::from_task("debug why the no-action loop fires"),
        ContextModality::Debug { .. }
    ));
    assert!(matches!(
        ContextModality::from_task("create a brand new context_map module"),
        ContextModality::Greenfield { .. }
    ));
    // "bug" triggers Debug modality
    assert!(matches!(
        ContextModality::from_task("fix the token counting bug"),
        ContextModality::Debug { .. }
    ));
    // Pure implementation task with no modality keywords
    assert!(matches!(
        ContextModality::from_task("add a new field to AgentConfig"),
        ContextModality::Implement { .. }
    ));
}

#[test]
fn test_extract_rust_skeleton() {
    let code = r#"
use std::collections::HashMap;

pub const MAX_SIZE: usize = 100;

pub struct Config {
    name: String,
    value: usize,
}

pub enum State {
    Running,
    Stopped,
}

pub trait Handler {
    fn handle(&self);
}

impl Config {
    pub fn new(name: String) -> Self {
        Config { name, value: 0 }
    }

    pub fn value(&self) -> usize {
        self.value
    }
}

pub fn process(input: &str) -> Result<(), Error> {
    // Process the input (placeholder implementation)
    let _ = input;
    Ok(())
}

mod tests {
    use super::*;
}
"#;
    let skeleton = extract_rust_skeleton(Path::new("test.rs"), code);
    assert!(!skeleton.items.is_empty());
    assert!(skeleton.token_count > 0);

    // `const fn` / `pub const fn` are functions, not const items — the fn
    // arm must win over the const arm (regression: they used to render as
    // garbage Const entries and be invisible to symbol retrieval).
    let const_fn_code =
        "pub const fn max_value() -> usize { 100 }\nconst fn helper() -> bool { true }\n";
    let const_fn_skeleton = extract_rust_skeleton(Path::new("t.rs"), const_fn_code);
    assert!(const_fn_skeleton
        .items
        .iter()
        .any(|item| matches!(item, SkeletonItem::Function { name, .. } if name == "max_value")));
    assert!(const_fn_skeleton
        .items
        .iter()
        .any(|item| matches!(item, SkeletonItem::Function { name, .. } if name == "helper")));
    assert!(!const_fn_skeleton
        .items
        .iter()
        .any(|item| matches!(item, SkeletonItem::Const { .. })));

    // Check that we found the key items.
    let names: Vec<String> = skeleton
        .items
        .iter()
        .map(|item| match item {
            SkeletonItem::Function { name, .. } => format!("fn:{}", name),
            SkeletonItem::Struct { name, .. } => format!("struct:{}", name),
            SkeletonItem::Enum { name, .. } => format!("enum:{}", name),
            SkeletonItem::Trait { name, .. } => format!("trait:{}", name),
            SkeletonItem::Impl { target, .. } => format!("impl:{}", target),
            SkeletonItem::Module { name, .. } => format!("mod:{}", name),
            SkeletonItem::Const { name, .. } => format!("const:{}", name),
            SkeletonItem::Use { path, .. } => format!("use:{}", path),
        })
        .collect();

    assert!(names.contains(&"use:use std::collections::HashMap".to_string()));
    assert!(names.contains(&"const:MAX_SIZE".to_string()));
    assert!(names.contains(&"struct:Config".to_string()));
    assert!(names.contains(&"enum:State".to_string()));
    assert!(names.contains(&"trait:Handler".to_string()));
    assert!(names.iter().any(|n| n.starts_with("impl:")));
    assert!(names.contains(&"fn:new".to_string()));
    assert!(names.contains(&"fn:value".to_string()));
    assert!(names.contains(&"fn:process".to_string()));
    assert!(names.contains(&"mod:tests".to_string()));
}

#[test]
fn test_render_tree() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);
    map.register_tree_entry("src/lib.rs".into(), 512);

    let tree = map.render_tree();
    assert!(tree.contains("src/main.rs"));
    assert!(tree.contains("src/lib.rs"));
    assert!(tree.contains("2 files"));
}

#[test]
fn test_render_boundary() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);
    map.load_full(Path::new("src/main.rs"), "fn main() {}".into());

    let boundary = map.render_boundary();
    assert!(boundary.contains("<context_boundary>"));
    assert!(boundary.contains("1 at L3 (full)"));
    assert!(boundary.contains("src/main.rs"));
}

#[test]
fn test_loading_plan_merge() {
    let modality = ContextModality::Merge {
        source_files: vec!["a.rs".into()],
        target_files: vec!["b.rs".into()],
    };
    let plan = modality.loading_plan();
    assert_eq!(plan.l3_files.len(), 2);
}

#[test]
fn test_loading_plan_review() {
    let modality = ContextModality::Review;
    let plan = modality.loading_plan();
    // Review mode: no files pre-loaded at L3.
    assert!(plan.l3_files.is_empty());
}

// =========================================================================
// ContextMode tests
// =========================================================================

#[test]
fn test_context_mode_tier_names() {
    // The agent's L1/L2/L3 tiers map onto the shared evolve vocabulary.
    assert_eq!(ContextMode::Map.name(), "map");
    assert_eq!(ContextMode::Lite.name(), "lite");
    assert_eq!(ContextMode::Full.name(), "full");
}

#[test]
fn test_context_level_equality() {
    assert_eq!(ContextMode::Map, ContextMode::Map);
    assert_eq!(ContextMode::Lite, ContextMode::Lite);
    assert_eq!(ContextMode::Full, ContextMode::Full);
    assert_ne!(ContextMode::Map, ContextMode::Full);
}

#[test]
fn test_context_mode_preset_equality() {
    // Preset carries a name; equality is by variant + payload.
    assert_eq!(
        ContextMode::Preset("coding".to_string()),
        ContextMode::Preset("coding".to_string())
    );
    assert_ne!(
        ContextMode::Preset("coding".to_string()),
        ContextMode::Preset("review".to_string())
    );
    assert_ne!(ContextMode::Preset("full".to_string()), ContextMode::Full);
}

#[test]
fn test_context_level_clone() {
    let level = ContextMode::Lite;
    let cloned = level.clone();
    assert_eq!(level, cloned);
}

// =========================================================================
// ContextMap budget query tests
// =========================================================================

#[test]
fn test_budget_returns_content_budget() {
    let map = ContextMap::new(200_000, 0.75, 0.20, 0.05);
    assert_eq!(map.budget(), 150_000);
}

#[test]
fn test_compression_headroom_calculated() {
    let map = ContextMap::new(200_000, 0.75, 0.20, 0.05);
    assert_eq!(map.compression_headroom(), 40_000);
}

#[test]
fn test_thinking_reserve_calculated() {
    let map = ContextMap::new(200_000, 0.75, 0.20, 0.05);
    assert_eq!(map.thinking_reserve(), 10_000);
}

#[test]
fn test_remaining_equals_budget_when_empty() {
    let map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    assert_eq!(map.remaining(), map.budget());
}

#[test]
fn test_remaining_decreases_with_entries() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    let before = map.remaining();
    map.register_tree_entry("test.rs".into(), 5000);
    assert!(map.remaining() < before);
}

#[test]
fn test_file_count_empty() {
    let map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    assert_eq!(map.file_count(), 0);
}

#[test]
fn test_file_count_after_registration() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("a.rs".into(), 100);
    map.register_tree_entry("b.rs".into(), 200);
    assert_eq!(map.file_count(), 2);
}

#[test]
fn test_total_tokens_empty() {
    let map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    assert_eq!(map.total_tokens(), 0);
}

#[test]
fn test_total_tokens_increases_with_content() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("test.rs".into(), 5000);
    assert!(map.total_tokens() > 0);
}

#[test]
fn test_level_of_nonexistent() {
    let map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    assert_eq!(map.level_of(Path::new("nonexistent.rs")), None);
}

#[test]
fn test_level_of_tree_entry() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("test.rs".into(), 100);
    assert_eq!(map.level_of(Path::new("test.rs")), Some(ContextMode::Map));
}

// =========================================================================
// FileSkeleton render tests
// =========================================================================

#[test]
fn test_skeleton_render_function() {
    let skeleton = FileSkeleton {
        path: "src/lib.rs".into(),
        items: vec![SkeletonItem::Function {
            name: "process".to_string(),
            signature: "pub fn process(data: &[u8]) -> Result<()>".to_string(),
            line: 42,
        }],
        token_count: 10,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("src/lib.rs"));
    assert!(rendered.contains("L42:"));
    assert!(rendered.contains("pub fn process"));
}

#[test]
fn test_skeleton_render_struct() {
    let skeleton = FileSkeleton {
        path: "src/config.rs".into(),
        items: vec![SkeletonItem::Struct {
            name: "Config".to_string(),
            fields_summary: "name: String, value: usize".to_string(),
            line: 10,
        }],
        token_count: 8,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("struct Config"));
    assert!(rendered.contains("name: String"));
}

#[test]
fn test_skeleton_render_enum() {
    let skeleton = FileSkeleton {
        path: "src/state.rs".into(),
        items: vec![SkeletonItem::Enum {
            name: "State".to_string(),
            variants_summary: "Running, Stopped".to_string(),
            line: 5,
        }],
        token_count: 6,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("enum State"));
    assert!(rendered.contains("Running"));
}

#[test]
fn test_skeleton_render_trait() {
    let skeleton = FileSkeleton {
        path: "src/handler.rs".into(),
        items: vec![SkeletonItem::Trait {
            name: "Handler".to_string(),
            methods: vec!["fn handle(&self)".to_string()],
            line: 1,
        }],
        token_count: 5,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("trait Handler"));
    assert!(rendered.contains("fn handle"));
}

#[test]
fn test_skeleton_render_impl() {
    let skeleton = FileSkeleton {
        path: "src/lib.rs".into(),
        items: vec![SkeletonItem::Impl {
            target: "Config".to_string(),
            methods: vec!["fn new()".to_string(), "fn value(&self)".to_string()],
            line: 20,
        }],
        token_count: 7,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("impl Config"));
    assert!(rendered.contains("fn new()"));
}

#[test]
fn test_skeleton_render_module() {
    let skeleton = FileSkeleton {
        path: "src/lib.rs".into(),
        items: vec![SkeletonItem::Module {
            name: "tests".to_string(),
            line: 100,
        }],
        token_count: 3,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("mod tests"));
}

#[test]
fn test_skeleton_render_const() {
    let skeleton = FileSkeleton {
        path: "src/lib.rs".into(),
        items: vec![SkeletonItem::Const {
            name: "MAX_SIZE".to_string(),
            type_hint: "usize".to_string(),
            line: 3,
        }],
        token_count: 3,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("const MAX_SIZE: usize"));
}

#[test]
fn test_skeleton_render_use() {
    let skeleton = FileSkeleton {
        path: "src/lib.rs".into(),
        items: vec![SkeletonItem::Use {
            path: "use std::io".to_string(),
            line: 1,
        }],
        token_count: 2,
    };
    let rendered = skeleton.render();
    // `path` already carries the `use` keyword, so it renders verbatim —
    // NOT doubled into `use use`, which models mistook for a syntax error.
    assert!(rendered.contains("use std::io"));
    assert!(!rendered.contains("use use"));
}

#[test]
fn test_extract_and_render_use_no_double_keyword() {
    // End-to-end regression: extracting real source with `use`/`pub use`
    // and rendering the skeleton must never produce `use use ...`.
    let code = "use std::io;\npub use crate::foo::Bar;\n\nfn main() {}\n";
    let skeleton = extract_rust_skeleton(Path::new("src/lib.rs"), code);
    let rendered = skeleton.render();
    assert!(!rendered.contains("use use"), "rendered:\n{rendered}");
    assert!(rendered.contains("use std::io"));
    assert!(rendered.contains("pub use crate::foo::Bar"));
}

#[test]
fn test_skeleton_render_empty() {
    let skeleton = FileSkeleton {
        path: "src/empty.rs".into(),
        items: vec![],
        token_count: 0,
    };
    let rendered = skeleton.render();
    assert!(rendered.contains("src/empty.rs"));
}

// =========================================================================
// ContextModality detection extended tests
// =========================================================================

#[test]
fn test_modality_wire() {
    assert!(matches!(
        ContextModality::from_task("wire up the new handler"),
        ContextModality::Merge { .. }
    ));
}

#[test]
fn test_modality_thread() {
    assert!(matches!(
        ContextModality::from_task("thread the context through calls"),
        ContextModality::Merge { .. }
    ));
}

#[test]
fn test_modality_integrate() {
    assert!(matches!(
        ContextModality::from_task("integrate the auth module"),
        ContextModality::Merge { .. }
    ));
}

#[test]
fn test_modality_extract() {
    assert!(matches!(
        ContextModality::from_task("extract the parsing logic"),
        ContextModality::Refactor { .. }
    ));
}

#[test]
fn test_modality_decompose() {
    assert!(matches!(
        ContextModality::from_task("decompose the monolith"),
        ContextModality::Refactor { .. }
    ));
}

#[test]
fn test_modality_split() {
    assert!(matches!(
        ContextModality::from_task("split the module"),
        ContextModality::Refactor { .. }
    ));
}

#[test]
fn test_modality_break_up() {
    assert!(matches!(
        ContextModality::from_task("break up the large file"),
        ContextModality::Refactor { .. }
    ));
}

#[test]
fn test_modality_audit() {
    assert!(matches!(
        ContextModality::from_task("audit the security code"),
        ContextModality::Review
    ));
}

#[test]
fn test_modality_investigate() {
    assert!(matches!(
        ContextModality::from_task("investigate the memory leak"),
        ContextModality::Debug { .. }
    ));
}

#[test]
fn test_modality_trace() {
    assert!(matches!(
        ContextModality::from_task("trace the request path"),
        ContextModality::Debug { .. }
    ));
}

#[test]
fn test_modality_why_does() {
    assert!(matches!(
        ContextModality::from_task("why does the loop hang"),
        ContextModality::Debug { .. }
    ));
}

#[test]
fn test_modality_new_feature() {
    assert!(matches!(
        ContextModality::from_task("add a new feature for caching"),
        ContextModality::Greenfield { .. }
    ));
}

#[test]
fn test_modality_new_module() {
    assert!(matches!(
        ContextModality::from_task("create a new module for logging"),
        ContextModality::Greenfield { .. }
    ));
}

#[test]
fn test_modality_greenfield_keyword() {
    assert!(matches!(
        ContextModality::from_task("greenfield implementation"),
        ContextModality::Greenfield { .. }
    ));
}

// =========================================================================
// LoadingPlan tests
// =========================================================================

#[test]
fn test_loading_plan_implement() {
    let modality = ContextModality::Implement {
        target: "src/main.rs".into(),
        related: vec!["src/config.rs".into()],
    };
    let plan = modality.loading_plan();
    assert_eq!(plan.l3_files.len(), 1);
    assert_eq!(plan.l2_files.len(), 1);
    assert!(plan.description.contains("Implement"));
}

#[test]
fn test_loading_plan_debug() {
    let modality = ContextModality::Debug {
        entry_point: "src/main.rs".into(),
        call_chain: vec!["src/handler.rs".into(), "src/db.rs".into()],
    };
    let plan = modality.loading_plan();
    assert_eq!(plan.l3_files.len(), 3); // entry + 2 chain items
}

#[test]
fn test_loading_plan_refactor() {
    let modality = ContextModality::Refactor {
        source: "src/big.rs".into(),
        targets: vec!["src/part_a.rs".into()],
        orchestrator: Some("src/mod.rs".into()),
    };
    let plan = modality.loading_plan();
    assert_eq!(plan.l3_files.len(), 3); // source + target + orchestrator
}

#[test]
fn test_loading_plan_refactor_no_orchestrator() {
    let modality = ContextModality::Refactor {
        source: "src/big.rs".into(),
        targets: vec![],
        orchestrator: None,
    };
    let plan = modality.loading_plan();
    assert_eq!(plan.l3_files.len(), 1);
}

#[test]
fn test_loading_plan_greenfield() {
    let modality = ContextModality::Greenfield {
        integration_points: vec!["src/main.rs".into(), "src/lib.rs".into()],
    };
    let plan = modality.loading_plan();
    assert!(plan.l3_files.is_empty());
    assert_eq!(plan.l2_files.len(), 2);
}

// =========================================================================
// LevelCosts tests
// =========================================================================

#[test]
fn test_level_costs_default() {
    let costs = LevelCosts::default();
    assert_eq!(costs.l1, 0);
    assert_eq!(costs.l2, 0);
    assert_eq!(costs.l3, 0);
}

// =========================================================================
// LoadEstimate tests
// =========================================================================

#[test]
fn test_load_estimate_struct() {
    let est = LoadEstimate {
        fits: true,
        estimated_tokens: 1000,
        used_fallback: false,
        usage_pct: 0.5,
        current_total: 5000,
        budget: 10000,
    };
    assert!(est.fits);
    assert!(!est.used_fallback);
    assert_eq!(est.estimated_tokens, 1000);
}

// =========================================================================
// Edge case budget tests
// =========================================================================

#[test]
fn test_zero_budget() {
    let map = ContextMap::new(0, 0.75, 0.20, 0.05);
    assert_eq!(map.budget(), 0);
    assert_eq!(map.remaining(), 0);
}

#[test]
fn test_large_budget() {
    let map = ContextMap::new(1_000_000, 0.75, 0.20, 0.05);
    assert_eq!(map.budget(), 750_000);
    assert_eq!(map.compression_headroom(), 200_000);
}

#[test]
fn test_custom_ratios() {
    let map = ContextMap::new(100_000, 0.50, 0.30, 0.20);
    assert_eq!(map.budget(), 50_000);
    assert_eq!(map.compression_headroom(), 30_000);
    assert_eq!(map.thinking_reserve(), 20_000);
}

// =========================================================================
// compress_to_fit contract + skeleton-less eviction regressions
// =========================================================================

/// Build code-like content whose estimated token count reaches at least
/// `target` tokens (deterministic, tokenizer-based).
fn code_with_token_floor(target: usize) -> String {
    let mut s = String::new();
    while estimate_content_tokens(&s) < target {
        s.push_str("fn process_item() { let value = 1; }\n");
    }
    s
}

/// Regression (bug: skeleton-less Full entries were incompressible).
/// Files loaded directly via `load_full` have no skeleton, so pass 1
/// (downgrade) freed 0 and pass 2 only evicted snapshot-time Lite entries —
/// `compress_to_fit` returned ~0 for the dominant runtime flow.
#[test]
fn test_compress_to_fit_evicts_skeletonless_full_entries() {
    let mut map = ContextMap::new(2_000, 0.75, 0.20, 0.05);
    // Budget is 1500 tokens.

    // Two directly-loaded (no skeleton) full files, oldest first.
    map.register_tree_entry("a.rs".into(), 100);
    map.load_full(Path::new("a.rs"), code_with_token_floor(600));
    std::thread::sleep(std::time::Duration::from_millis(10));
    map.register_tree_entry("b.rs".into(), 100);
    map.load_full(Path::new("b.rs"), code_with_token_floor(600));

    // Sanity: neither entry has a skeleton to downgrade to.
    assert_eq!(map.level_of(Path::new("a.rs")), Some(ContextMode::Full));

    // Request more room than is currently free: must free ~400+ tokens.
    let needed = map.remaining() + 400;
    let freed = map.compress_to_fit(needed);

    assert!(
        freed >= 400,
        "must free skeleton-less Full entries by evicting them to tree (freed {freed})"
    );
    assert!(
        map.remaining() >= needed,
        "post-compression remaining {} must cover needed {needed}",
        map.remaining()
    );
    // Oldest file evicted all the way to L1 (tree), not just downgraded.
    assert_eq!(map.level_of(Path::new("a.rs")), Some(ContextMode::Map));
}

/// Regression (bug: double subtraction). `focus_on_query` used to pass
/// `estimated - remaining` (ADDITIONAL room) to `compress_to_fit`, whose
/// contract is TOTAL free room required — so it stopped ~`remaining()`
/// tokens short and the promoted file still did not fit.
#[tokio::test]
async fn test_focus_on_query_frees_enough_for_full_estimate() {
    let mut map = ContextMap::new(2_000, 0.75, 0.20, 0.05);
    // Budget is 1500 tokens.

    // Two resident files WITH skeletons, each downgrade frees ~400 tokens.
    for name in ["resident_a.rs", "resident_b.rs"] {
        map.register_tree_entry(name.into(), 100);
        map.load_skeleton(
            Path::new(name),
            FileSkeleton {
                path: name.into(),
                items: vec![],
                token_count: 100,
            },
        );
        map.load_full(Path::new(name), code_with_token_floor(500));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Candidate that matches the query. Pre-load then evict so costs.l3 is
    // cached and `can_load(Full)` estimates the real full cost.
    map.register_tree_entry("needle.rs".into(), 100);
    map.load_full(Path::new("needle.rs"), code_with_token_floor(1200));
    map.evict_to_tree(Path::new("needle.rs"));

    let before = map
        .can_load(Path::new("needle.rs"), ContextMode::Full)
        .await;
    assert!(
        !before.fits,
        "precondition: candidate must not fit initially"
    );
    assert!(
        map.remaining() > 0,
        "precondition: some headroom must exist (double subtraction needs R > 0)"
    );

    let promoted = map.focus_on_query("needle", 5).await;
    assert!(promoted.contains(&PathBuf::from("needle.rs")));

    let after = map
        .can_load(Path::new("needle.rs"), ContextMode::Full)
        .await;
    assert!(
        after.fits,
        "focus_on_query must free enough for the FULL estimate \
         (remaining {}, estimate {})",
        map.remaining(),
        after.estimated_tokens
    );
}

#[tokio::test]
async fn test_recommend_context_promotes_an_explicit_filename() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry(PathBuf::from("src/agent/recovery.rs"), 100);
    map.register_tree_entry(PathBuf::from("src/agent/unrelated.rs"), 100);

    let recommendation = map
        .recommend_context("fix the no-action detection in recovery.rs")
        .await;

    assert!(recommendation
        .promote
        .iter()
        .any(|suggestion| suggestion.path == Path::new("src/agent/recovery.rs")));
    assert!(!recommendation
        .promote
        .iter()
        .any(|suggestion| suggestion.path == Path::new("src/agent/unrelated.rs")));
}

#[tokio::test]
async fn test_can_load_and_focus_never_report_fit_or_compress_on_unreadable_file() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    // Register a resident file at L3 so we can observe any unwanted compression.
    map.register_tree_entry("resident.rs".into(), 100);
    map.load_full(Path::new("resident.rs"), code_with_token_floor(500));

    // Register a path that does NOT exist on disk (even with file_size == 0).
    map.register_tree_entry("missing_unreadable_target.rs".into(), 0);
    let tokens_before = map.total_tokens();
    let full_est = map
        .can_load(Path::new("missing_unreadable_target.rs"), ContextMode::Full)
        .await;
    assert!(
        full_est.used_fallback,
        "unreadable file must flag used_fallback"
    );
    assert!(
        !full_est.fits,
        "unreadable file must NEVER report LoadEstimate.fits = true even under ample budget"
    );
    assert_eq!(
        (full_est.usage_pct * full_est.budget as f32).round() as usize,
        tokens_before,
        "fallback heuristic must not be added to measured totals"
    );

    let lite_est = map
        .can_load(Path::new("missing_unreadable_target.rs"), ContextMode::Lite)
        .await;
    assert!(lite_est.used_fallback);
    assert!(!lite_est.fits);

    let map_est = map
        .can_load(Path::new("missing_unreadable_target.rs"), ContextMode::Map)
        .await;
    assert!(
        map_est.used_fallback,
        "ContextMode::Map on missing/unreadable file must flag used_fallback"
    );
    assert!(
        !map_est.fits,
        "ContextMode::Map on missing/unreadable file must force fits = false"
    );

    let unreg_map_est = map
        .can_load(
            Path::new("unregistered_missing_target.rs"),
            ContextMode::Map,
        )
        .await;
    assert!(unreg_map_est.used_fallback);
    assert!(!unreg_map_est.fits);

    // Readable regular file on disk reports measured row cost with used_fallback = false;
    // hard-linked regular file is rejected by read_to_string_capped and sets used_fallback = true.
    let tmp = tempfile::tempdir().expect("tempdir");
    let readable_short = tmp.path().join("ok.rs");
    let mut long_dir = tmp.path().to_path_buf();
    for i in 0..10 {
        long_dir.push(format!("nested_module_segment_{i}"));
    }
    std::fs::create_dir_all(&long_dir).expect("create long_dir");
    let readable_long = long_dir.join("ok.rs");
    std::fs::write(&readable_short, "pub fn ok() {}\n").expect("write short");
    std::fs::write(&readable_long, "pub fn ok() {}\n").expect("write long");

    let short_map_est = map.can_load(&readable_short, ContextMode::Map).await;
    let long_map_est = map.can_load(&readable_long, ContextMode::Map).await;
    assert!(!short_map_est.used_fallback);
    assert!(short_map_est.fits);
    assert_eq!(
        short_map_est.estimated_tokens,
        ContextMap::measure_tree_row_tokens(&readable_short, "pub fn ok() {}\n".len() as u64)
    );
    assert!(!long_map_est.used_fallback);
    assert!(long_map_est.fits);
    assert!(
        long_map_est.estimated_tokens > short_map_est.estimated_tokens,
        "longer path row ({}) must measure strictly more tokens than shorter path row ({})",
        long_map_est.estimated_tokens,
        short_map_est.estimated_tokens
    );

    #[cfg(unix)]
    {
        let hard_link = tmp.path().join("hardlinked_ok.rs");
        std::fs::hard_link(&readable_short, &hard_link).expect("hard_link");
        let hardlink_map_est = map.can_load(&hard_link, ContextMode::Map).await;
        assert!(
            hardlink_map_est.used_fallback,
            "multiply-linked file must set used_fallback = true in ContextMode::Map"
        );
        assert!(!hardlink_map_est.fits);
    }

    // `focus_on_query` must neither promote nor compress resident files from a fallback number.
    let promoted = map.focus_on_query("missing_unreadable_target", 5).await;
    assert!(
        promoted.is_empty(),
        "unreadable file without cached measurement must not be promoted: {promoted:?}"
    );
    assert_eq!(map.total_tokens(), tokens_before);
    assert_eq!(
        map.level_of(Path::new("resident.rs")),
        Some(ContextMode::Full)
    );
}

#[test]
fn test_total_tokens_matches_stats_sum_across_unregistered_loads_and_cost_increasing_evictions() {
    // R2-49B sign-off: replaces hardcoded L1 = 10 assertion with exact measured
    // rendered-row cost (`ContextMap::measure_tree_row_tokens`) while preserving
    // all `total_tokens() == stats_sum` and cost-increasing eviction invariants.
    let assert_sum = |map: &ContextMap| {
        let s = map.stats();
        assert_eq!(
            map.total_tokens(),
            s.l1_tokens + s.l2_tokens + s.l3_tokens,
            "total_tokens ({}) diverged from L1+L2+L3 sum ({}+{}+{})",
            map.total_tokens(),
            s.l1_tokens,
            s.l2_tokens,
            s.l3_tokens
        );
    };

    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    let registered_l1 = ContextMap::measure_tree_row_tokens(Path::new("registered.rs"), 128);
    map.register_tree_entry("registered.rs".into(), 128);
    assert_eq!(map.total_tokens(), registered_l1);
    assert_sum(&map);

    // Unregistered load_skeleton must NOT steal L1 tokens from registered.rs.
    map.load_skeleton(
        Path::new("unreg_skel.rs"),
        FileSkeleton {
            path: "unreg_skel.rs".into(),
            items: vec![],
            token_count: 25,
        },
    );
    assert_eq!(map.total_tokens(), registered_l1 + 25);
    assert_sum(&map);

    // Unregistered load_full with tiny (1-token) content smaller than its measured L1 row.
    let tiny_l1 = ContextMap::measure_tree_row_tokens(Path::new("tiny.rs"), 1);
    assert!(
        estimate_content_tokens("x") < tiny_l1,
        "precondition: 1-byte body must cost fewer tokens than its rendered L1 row"
    );
    map.load_full(Path::new("tiny.rs"), "x".into());
    assert_sum(&map);

    // Unregistered add_external_context must NOT steal L1 tokens either.
    map.add_external_context("web-hit", "result snippet".into(), "search");
    assert_sum(&map);

    // Downgrade where skeleton_cost > full_cost (tiny body, larger skeleton header).
    map.load_skeleton(
        Path::new("header_heavy.rs"),
        FileSkeleton {
            path: "header_heavy.rs".into(),
            items: vec![],
            token_count: 40,
        },
    );
    map.load_full(Path::new("header_heavy.rs"), "fn a() {}".into());
    assert_sum(&map);
    let before_downgrade_total = map.total_tokens();
    let freed_downgrade = map.downgrade_to_skeleton(Path::new("header_heavy.rs"));
    assert_eq!(freed_downgrade, 0);
    assert_eq!(
        map.total_tokens(),
        before_downgrade_total,
        "cost-increasing downgrade must never raise total_tokens"
    );
    assert_sum(&map);

    // Cost-increasing eviction (tree_cost > old_cost) is refused so eviction never raises total_tokens.
    let before_evict_total = map.total_tokens();
    let freed_evict = map.evict_to_tree(Path::new("tiny.rs"));
    assert_eq!(freed_evict, 0);
    assert_eq!(
        map.total_tokens(),
        before_evict_total,
        "cost-increasing evict_to_tree must never raise total_tokens"
    );
    assert_eq!(map.level_of(Path::new("tiny.rs")), Some(ContextMode::Full));
    assert_eq!(map.stats().l1_tokens, registered_l1);
    assert_sum(&map);

    // Equal-cost eviction (tree_cost == old_cost) transitions Lite → Map with freed == 0 and unchanged total.
    let eq_l1 = ContextMap::measure_tree_row_tokens(Path::new("equal_cost.rs"), 64);
    map.register_tree_entry("equal_cost.rs".into(), 64);
    map.load_skeleton(
        Path::new("equal_cost.rs"),
        FileSkeleton {
            path: "equal_cost.rs".into(),
            items: vec![],
            token_count: eq_l1,
        },
    );
    let before_eq_evict = map.total_tokens();
    assert_eq!(map.evict_to_tree(Path::new("equal_cost.rs")), 0);
    assert_eq!(
        map.level_of(Path::new("equal_cost.rs")),
        Some(ContextMode::Map)
    );
    assert_eq!(map.total_tokens(), before_eq_evict);
    assert_eq!(map.stats().l1_tokens, registered_l1 + eq_l1);
    assert_sum(&map);

    // Evict a larger L3 file with a long path and confirm exact measured L1 row charge.
    let long_path = PathBuf::from(format!("src/{}/module.rs", "deep_component_".repeat(8)));
    let body = code_with_token_floor(120);
    let body_tokens = estimate_content_tokens(&body);
    let long_l1 = ContextMap::measure_tree_row_tokens(&long_path, body.len() as u64);
    assert!(long_l1 > tiny_l1);
    map.register_tree_entry(long_path.clone(), body.len() as u64);
    map.load_full(&long_path, body);
    assert_sum(&map);
    let freed_long = map.evict_to_tree(&long_path);
    assert_eq!(freed_long, body_tokens - long_l1);
    assert_eq!(map.stats().l1_tokens, registered_l1 + eq_l1 + long_l1);
    assert_sum(&map);
}

#[test]
fn test_render_tree_within_never_exceeds_budget_across_tiny_budgets_and_long_row_zero() {
    let mut map = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    map.register_tree_entry("src/main.rs".into(), 1024);
    map.register_tree_entry("src/lib.rs".into(), 512);
    map.register_tree_entry("src/agent/context_map.rs".into(), 4096);
    map.load_full(Path::new("src/main.rs"), "fn main() {}\n".into());

    for budget in [0usize, 1, 2, 5, 15, 30, 60, 120, 250] {
        let rendered = map.render_tree_within(budget);
        let tokens = estimate_content_tokens(&rendered);
        if budget == 0 {
            assert!(rendered.is_empty(), "budget 0 must render empty string");
        }
        assert!(
            tokens <= budget,
            "render_tree_within({budget}) returned {tokens} tokens:\n{rendered}"
        );
    }

    // Single 500+ char path that exceeds tiny/medium budgets on row 0 (`shown == 0`).
    let mut single_huge = ContextMap::new(100_000, 0.75, 0.20, 0.05);
    let huge_path = PathBuf::from(format!("src/{}/leaf.rs", "very_long_segment_".repeat(30)));
    assert!(huge_path.to_string_lossy().len() >= 500);
    single_huge.register_tree_entry(huge_path.clone(), 2048);

    for budget in [0usize, 5, 15, 30, 60, 120] {
        let rendered = single_huge.render_tree_within(budget);
        let tokens = estimate_content_tokens(&rendered);
        if budget == 0 {
            assert!(rendered.is_empty());
        }
        assert!(
            tokens <= budget,
            "single 500-char row render_tree_within({budget}) returned {tokens} tokens:\n{rendered}"
        );
        assert!(
            !rendered.contains("very_long_segment_"),
            "500-char row 0 must not be emitted when it overflows budget {budget}:\n{rendered}"
        );
    }

    let rendered_60 = single_huge.render_tree_within(60);
    assert!(
        rendered_60.contains("... and 1 more files"),
        "budget 60 should emit measured omission notice when row 0 overflows:\n{rendered_60}"
    );
    assert!(
        rendered_60.contains("Legend:"),
        "budget 60 should fit legend alongside omission notice:\n{rendered_60}"
    );
}

#[test]
fn test_compress_to_fit_transitions_equal_cost_lite_to_map_and_refuses_cost_increasing_eviction() {
    let mut cmap = ContextMap::new(100, 0.75, 0.20, 0.05);
    let pa = Path::new("src/a.rs");
    let pb = Path::new("src/b.rs");
    let l1_a = ContextMap::measure_tree_row_tokens(pa, 100);
    let l1_b = ContextMap::measure_tree_row_tokens(pb, 100);
    cmap.register_tree_entry(pa.to_path_buf(), 100);
    cmap.register_tree_entry(pb.to_path_buf(), 100);

    // `pb` is Full without a skeleton; `pa` is downgraded to an equal-cost Lite skeleton (`l2 == l1_a`).
    cmap.load_full(pb, code_with_token_floor(40));
    cmap.load_skeleton(
        pa,
        FileSkeleton {
            path: pa.to_path_buf(),
            items: vec![],
            token_count: l1_a,
        },
    );
    cmap.load_full(pa, code_with_token_floor(40));
    assert!(cmap.downgrade_to_skeleton(pa) > 0);
    assert_eq!(cmap.level_of(pa), Some(ContextMode::Lite));

    // Also include a 1-token unregistered Full entry (`1 < l1_tiny`) whose eviction would raise total_tokens.
    let tiny = Path::new("tiny_inline.rs");
    cmap.load_full(tiny, "x".into());
    let tiny_tokens = estimate_content_tokens("x");
    assert!(tiny_tokens < ContextMap::measure_tree_row_tokens(tiny, 1));

    cmap.compress_to_fit(10_000);

    assert_eq!(cmap.level_of(pa), Some(ContextMode::Map));
    assert_eq!(cmap.level_of(pb), Some(ContextMode::Map));
    assert!(cmap.skeleton(pa).is_none());
    assert_eq!(cmap.level_of(tiny), Some(ContextMode::Full));
    assert_eq!(cmap.total_tokens(), l1_a + l1_b + tiny_tokens);
}

#[tokio::test]
async fn test_estimate_and_recommend_remeasure_modified_disk_file_over_stale_nonresident_costs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("src")).expect("mkdir src");
    let disk_file = tmp.path().join("src/evolving_target.rs");
    let small_body = code_with_token_floor(40);
    std::fs::write(&disk_file, &small_body).expect("write initial");

    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(tmp.path());
    let mut map = crate::tools::workspace_root::sync_scope(root.clone(), || {
        ContextMap::new(10_000, 0.75, 0.20, 0.05)
    });
    let rel = Path::new("src/evolving_target.rs");
    map.register_tree_entry(rel.to_path_buf(), small_body.len() as u64);
    map.load_full(rel, small_body.clone());
    let stale_small_tokens = estimate_content_tokens(&small_body);
    map.evict_to_tree(rel);
    assert_eq!(map.level_of(rel), Some(ContextMode::Map));

    // Grow the file on disk after eviction so cached `costs.l3` is stale.
    let grown_body = code_with_token_floor(360);
    let grown_tokens = estimate_content_tokens(&grown_body);
    assert!(grown_tokens > stale_small_tokens + 200);
    std::fs::write(&disk_file, &grown_body).expect("write grown");

    let estimate =
        crate::tools::workspace_root::scope(root.clone(), map.can_load(rel, ContextMode::Full))
            .await;
    assert!(!estimate.used_fallback);
    assert_eq!(
        estimate.estimated_tokens, grown_tokens,
        "non-resident can_load must re-measure grown disk file instead of returning stale costs.l3 ({stale_small_tokens})"
    );

    let rec = crate::tools::workspace_root::scope(
        root,
        map.recommend_context("inspect evolving_target.rs"),
    )
    .await;
    let promoted_suggestion = rec
        .promote
        .iter()
        .find(|s| s.path == rel)
        .expect("expected promote suggestion for evolving_target.rs");
    assert_eq!(
        promoted_suggestion.estimated_tokens, grown_tokens,
        "recommend_context must report fresh disk token estimate rather than stale costs.l3"
    );
}

#[test]
fn test_can_load_rejects_heuristic_tokenizer_fallback_across_all_levels() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("current-thread runtime");
    rt.block_on(async {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join("lib.rs");
        std::fs::write(&file, "pub fn measured_only(x: usize) -> usize { x + 1 }\n")
            .expect("write lib.rs");

        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(tmp.path());
        let mut map =
            crate::tools::workspace_root::scope(root.clone(), async {
                ContextMap::new(100_000, 0.75, 0.20, 0.05)
            })
            .await;
        let rel = Path::new("lib.rs");
        map.register_tree_entry(rel.to_path_buf(), 52);

        // Under measured BPE tokenizer, `can_load` succeeds with `used_fallback = false`.
        let measured =
            crate::tools::workspace_root::scope(root.clone(), map.can_load(rel, ContextMode::Lite))
                .await;
        assert!(!measured.used_fallback && measured.fits, "{measured:?}");

        // Under `TokenizerState::Heuristic`, `can_load` threads `used_heuristic_fallback`
        // into `LoadEstimate.used_fallback` and forces `fits = false` for Map, Lite, and Full.
        let _heur = crate::token_count::IsolatedTokenizerGuard::isolate_heuristic_for_test();
        for level in [ContextMode::Map, ContextMode::Lite, ContextMode::Full] {
            let est =
                crate::tools::workspace_root::scope(root.clone(), map.can_load(rel, level.clone()))
                    .await;
            assert!(
                est.used_fallback && !est.fits,
                "level {level:?} must report used_fallback=true and fits=false under heuristic tokenizer: {est:?}"
            );
        }
    });
}
