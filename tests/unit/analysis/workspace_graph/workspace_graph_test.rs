use super::*;
use std::fs;
use tempfile::tempdir;

fn sample_workspace() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"graph-test\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("cargo");
    fs::create_dir_all(dir.path().join("src")).expect("src dir");
    fs::write(
            dir.path().join("src/lib.rs"),
            "pub mod model;\nuse crate::model::Widget;\n\npub fn build(widget: Widget) -> Widget { widget }\n",
        )
        .expect("lib");
    fs::write(dir.path().join("src/model.rs"), "pub struct Widget;\n").expect("model");
    dir
}

#[test]
fn builds_workspace_graph_with_structure_and_imports() {
    let dir = sample_workspace();
    let graph = build_workspace_graph(&WorkspaceGraphOptions::new(dir.path())).expect("graph");
    let summary = summarize_graph(&graph);

    assert!(summary.file_count >= 2);
    assert!(summary.function_count >= 1);
    assert!(summary.type_count >= 1);
    assert!(summary.contains_edges >= 3);
    assert!(summary.import_edges >= 1);
}

#[test]
fn filters_graph_to_focus_neighborhood() {
    let dir = sample_workspace();
    let mut options = WorkspaceGraphOptions::new(dir.path());
    options.focus = Some("Widget".to_string());
    options.max_nodes = 6;
    let graph = build_workspace_graph(&options).expect("graph");

    assert!(graph.node_count() <= 6);
    assert!(graph
        .nodes
        .values()
        .any(|node| node.qualified_name.contains("Widget")));
}

#[test]
fn renders_ascii_graph() {
    let dir = sample_workspace();
    let rendered =
        render_workspace_graph(&WorkspaceGraphOptions::new(dir.path()), OutputFormat::Ascii)
            .expect("render");

    assert!(rendered.contains("Widget"));
}

#[test]
fn unmatched_focus_returns_empty_graph_instead_of_full_workspace() {
    let dir = sample_workspace();
    let mut options = WorkspaceGraphOptions::new(dir.path());
    options.focus = Some("DefinitelyNoSuchSymbol".to_string());

    let graph = build_workspace_graph(&options).expect("graph");
    assert_eq!(graph.node_count(), 0);
    assert_eq!(graph.edge_count(), 0);

    let summary = summarize_graph(&graph);
    assert!(!summary.focus_matched);
    assert_eq!(summary.node_count, 0);

    let rendered = render_workspace_graph(&options, OutputFormat::Ascii).expect("render");
    assert!(
        rendered.contains("DefinitelyNoSuchSymbol") && rendered.contains("no matching nodes found"),
        "{rendered}"
    );
    assert!(!rendered.contains("Widget"), "{rendered}");
}

#[test]
fn import_edges_resolve_module_path_and_skip_ambiguous_short_names() {
    let dir = tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"ambig-test\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("cargo");
    fs::create_dir_all(dir.path().join("src")).expect("src");
    fs::write(
        dir.path().join("src/a.rs"),
        "pub struct Error;\npub fn new() {}\n",
    )
    .expect("a");
    fs::write(
        dir.path().join("src/b.rs"),
        "pub struct Error;\npub fn new() {}\n",
    )
    .expect("b");
    fs::write(
        dir.path().join("src/lib.rs"),
        "pub mod a;\npub mod b;\nuse std::io::Error as IoError;\nuse crate::b::Error;\nuse external_crate::new;\n",
    )
    .expect("lib");

    let graph = build_workspace_graph(&WorkspaceGraphOptions::new(dir.path())).expect("graph");
    let import_targets: Vec<&GraphNode> = graph
        .edges
        .iter()
        .filter(|e| e.edge_type == EdgeType::Imports)
        .filter_map(|e| graph.nodes.get(&e.target))
        .collect();

    // Only `crate::b::Error` (resolved to `src/b.rs`) should receive an `Imports` edge;
    // `src/a.rs::Error`, `std::io::Error`, and `external_crate::new` must NOT be linked.
    assert!(
        !import_targets.is_empty(),
        "expected crate::b::Error import edge"
    );
    assert!(
        import_targets
            .iter()
            .all(|node| node.file_path.as_deref() == Some("src/b.rs")),
        "unexpected import targets: {import_targets:?}"
    );
}

#[test]
fn unmatched_focus_sanitizes_newlines_and_emits_json_metadata() {
    let dir = sample_workspace();
    let mut options = WorkspaceGraphOptions::new(dir.path());
    options.focus = Some("Missing\nEvil -> Node\rInjected".to_string());

    for (fmt, prefix) in [
        (OutputFormat::Dot, "// Focus:"),
        (OutputFormat::Mermaid, "%% Focus:"),
        (OutputFormat::PlantUml, "' Focus:"),
        (OutputFormat::Ascii, "Focus:"),
    ] {
        let rendered = render_workspace_graph(&options, fmt).expect("render");
        let first_line = rendered.lines().next().expect("header line");
        assert!(
            first_line.starts_with(prefix),
            "expected prefix {prefix:?}, got: {first_line:?}"
        );
        assert!(
            first_line.contains("Missing Evil -> Node Injected"),
            "newlines must be flattened into single comment line: {first_line:?}"
        );
        assert!(
            !rendered
                .lines()
                .skip(1)
                .any(|line| line.contains("Evil -> Node") || line.contains("Injected")),
            "focus must never inject lines into graph body for {fmt:?}:\n{rendered}"
        );
    }

    let json_text = render_workspace_graph(&options, OutputFormat::Json).expect("json render");
    let parsed: serde_json::Value =
        serde_json::from_str(&json_text).expect("JSON output must be valid JSON");
    assert_eq!(parsed["focus_matched"], serde_json::Value::Bool(false));
    assert_eq!(
        parsed["focus"],
        serde_json::Value::String("Missing\nEvil -> Node\rInjected".to_string())
    );
}

#[test]
fn workspace_named_subgraph_without_focus_keeps_focus_matched_true() {
    let outer = tempdir().expect("tempdir");
    let root = outer.path().join("demo_subgraph");
    fs::create_dir_all(&root).expect("create root");

    let graph = build_workspace_graph(&WorkspaceGraphOptions::new(&root)).expect("graph");
    assert!(graph.focus_matched);
    let summary = summarize_graph(&graph);
    assert!(
        summary.focus_matched,
        "unfiltered workspace named *_subgraph must not report focus_matched == false"
    );

    let mut empty_sub = CodeGraph::new("demo_subgraph");
    assert!(summarize_graph(&empty_sub).focus_matched);
    empty_sub.focus_matched = false;
    assert!(!summarize_graph(&empty_sub).focus_matched);
}

#[test]
fn single_segment_external_crate_import_does_not_link_unrelated_local_symbol() {
    let dir = tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"ext-crate-test\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("cargo");
    fs::create_dir_all(dir.path().join("src")).expect("src");
    fs::write(dir.path().join("src/other.rs"), "pub fn serde() {}\n").expect("other");
    fs::write(
        dir.path().join("src/lib.rs"),
        "pub mod other;\nuse serde;\n",
    )
    .expect("lib");

    let graph = build_workspace_graph(&WorkspaceGraphOptions::new(dir.path())).expect("graph");
    let import_edges: Vec<_> = graph
        .edges
        .iter()
        .filter(|e| e.edge_type == EdgeType::Imports)
        .collect();
    assert!(
        import_edges.is_empty(),
        "single-segment external crate `use serde;` must not link local symbol `serde`, got: {import_edges:?}"
    );
}

#[test]
fn focused_graph_reports_truncation_and_omitted_nodes_for_max_nodes_and_depth_caps() {
    let dir = sample_workspace();

    // 1. Cap via `max_nodes = 2`
    let mut node_capped = WorkspaceGraphOptions::new(dir.path());
    node_capped.focus = Some("Widget".to_string());
    node_capped.max_nodes = 2;
    let g_capped = build_workspace_graph(&node_capped).expect("graph");
    assert!(g_capped.focus_matched);
    assert!(g_capped.truncated);
    assert!(g_capped.omitted_nodes > 0);
    let summary_capped = summarize_graph(&g_capped);
    assert!(summary_capped.truncated);
    assert_eq!(summary_capped.omitted_nodes, g_capped.omitted_nodes);

    // 2. Cap via `neighborhood_depth = 0`
    let mut depth_capped = WorkspaceGraphOptions::new(dir.path());
    depth_capped.focus = Some("Widget".to_string());
    depth_capped.neighborhood_depth = 0;
    depth_capped.max_nodes = 100;
    let g_depth = build_workspace_graph(&depth_capped).expect("graph");
    assert!(g_depth.truncated);
    assert!(g_depth.omitted_nodes > 0);

    let ascii = render_workspace_graph(&node_capped, OutputFormat::Ascii).expect("ascii");
    assert!(
        ascii.starts_with("Note: partial focused subgraph:")
            && ascii.contains("omitted")
            && ascii.contains("max_nodes=2"),
        "{ascii}"
    );
    let mermaid = render_workspace_graph(&node_capped, OutputFormat::Mermaid).expect("mermaid");
    assert!(
        mermaid.starts_with("%% Note: partial focused subgraph:"),
        "{mermaid}"
    );
    let json_str = render_workspace_graph(&node_capped, OutputFormat::Json).expect("json");
    let json_val: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
    assert_eq!(json_val["truncated"], true);
    assert_eq!(json_val["omitted_nodes"], g_capped.omitted_nodes);
}

#[test]
fn unfocused_workspace_graph_propagates_partial_index_and_parses_nested_impls_and_unsafe_traits() {
    let dir = sample_workspace();
    fs::write(
        dir.path().join("src/extra.rs"),
        "pub unsafe trait SafeMarker {}\nimpl<T: AsRef<str>> SafeMarker for Widget {}\npub fn\nunparsed_split() {}\n",
    )
    .expect("extra");

    let opts = WorkspaceGraphOptions::new(dir.path());
    let graph = build_workspace_graph(&opts).expect("graph");
    assert!(
        graph.truncated,
        "partial symbol file must mark unfocused graph truncated"
    );
    assert!(graph.omitted_nodes >= 1);
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.metadata.get("symbol_name").map(String::as_str) == Some("SafeMarker")),
        "unsafe trait must be indexed: {:?}",
        graph.nodes
    );

    let ascii = render_workspace_graph(&opts, OutputFormat::Ascii).expect("ascii");
    assert!(
        ascii.starts_with("Note: partial workspace graph:"),
        "expected unfocused partial banner, got: {ascii}"
    );
    let json_str = render_workspace_graph(&opts, OutputFormat::Json).expect("json");
    let json_val: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
    assert_eq!(json_val["truncated"], true);
    assert!(json_val["note"]
        .as_str()
        .is_some_and(|n| n.starts_with("partial workspace graph:")));
}
