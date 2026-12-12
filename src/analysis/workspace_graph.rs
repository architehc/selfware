//! Workspace-level code graph construction and rendering.
//!
//! Builds a navigable graph from Rust source files using the existing project
//! intelligence index, then adds lightweight dependency edges for imports and
//! type references.

use crate::analysis::code_graph::{
    CodeGraph, EdgeType, GraphEdge, GraphNode, GraphRenderer, NodeType, OutputFormat,
};
use crate::cognitive::intelligence::{ProjectIntelligence, Symbol, SymbolKind};
use crate::cognitive::knowledge_graph::SemanticLinker;
use anyhow::{Context, Result};
use regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static IDENTIFIER_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[A-Za-z_][A-Za-z0-9_]*\b").expect("valid identifier regex"));

#[derive(Debug, Clone)]
pub struct WorkspaceGraphOptions {
    pub root: PathBuf,
    pub focus: Option<String>,
    pub neighborhood_depth: usize,
    pub max_nodes: usize,
    pub include_imports: bool,
    pub include_type_dependencies: bool,
}

impl WorkspaceGraphOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            focus: None,
            neighborhood_depth: 2,
            max_nodes: 48,
            include_imports: true,
            include_type_dependencies: true,
        }
    }
}

impl Default for WorkspaceGraphOptions {
    fn default() -> Self {
        Self::new(".")
    }
}

#[derive(Debug, Clone)]
pub struct WorkspaceGraphSummary {
    pub node_count: usize,
    pub edge_count: usize,
    pub file_count: usize,
    pub function_count: usize,
    pub type_count: usize,
    pub import_edges: usize,
    pub dependency_edges: usize,
    pub contains_edges: usize,
    pub cycle_count: usize,
    pub cycles_partial: bool,
    pub focus_matched: bool,
    pub truncated: bool,
    pub omitted_nodes: usize,
}

#[derive(Debug, Clone)]
struct IndexedSymbol {
    symbol: Symbol,
    node_id: String,
}

pub fn build_workspace_graph(options: &WorkspaceGraphOptions) -> Result<CodeGraph> {
    let full_graph = build_full_graph(options)?;

    match options
        .focus
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(focus) => Ok(filter_graph(
            &full_graph,
            focus,
            options.neighborhood_depth,
            options.max_nodes,
        )),
        None => Ok(full_graph),
    }
}

pub fn render_workspace_graph(
    options: &WorkspaceGraphOptions,
    format: OutputFormat,
) -> Result<String> {
    let graph = build_workspace_graph(options)?;
    let renderer = GraphRenderer::new().with_direction("LR").cluster();
    let rendered = renderer.render(&graph, format);
    if let (false, Some(focus)) = (
        graph.focus_matched,
        options
            .focus
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let safe_focus = focus.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
        let trunc_note = graph.truncated.then(|| {
            format!(
                "partial workspace graph (truncated=true): omitted {} incomplete or unindexed items",
                graph.omitted_nodes
            )
        });
        return Ok(match format {
            OutputFormat::Ascii => {
                match &trunc_note {
                    Some(note) => {
                        format!("Focus: {safe_focus} (no matching nodes found)\nNote: {note}\n{rendered}")
                    }
                    None => format!("Focus: {safe_focus} (no matching nodes found)\n{rendered}"),
                }
            }
            OutputFormat::Dot => match &trunc_note {
                Some(note) => format!(
                    "// Focus: {safe_focus} (no matching nodes found)\n// Note: {note}\n{rendered}"
                ),
                None => format!("// Focus: {safe_focus} (no matching nodes found)\n{rendered}"),
            },
            OutputFormat::Mermaid => match &trunc_note {
                Some(note) => format!(
                    "%% Focus: {safe_focus} (no matching nodes found)\n%% Note: {note}\n{rendered}"
                ),
                None => format!("%% Focus: {safe_focus} (no matching nodes found)\n{rendered}"),
            },
            OutputFormat::PlantUml => match &trunc_note {
                Some(note) => format!(
                    "' Focus: {safe_focus} (no matching nodes found)\n' Note: {note}\n{rendered}"
                ),
                None => format!("' Focus: {safe_focus} (no matching nodes found)\n{rendered}"),
            },
            OutputFormat::Json => {
                if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&rendered) {
                    if let Some(obj) = value.as_object_mut() {
                        obj.insert(
                            "focus".to_string(),
                            serde_json::Value::String(focus.to_string()),
                        );
                        obj.insert("focus_matched".to_string(), serde_json::Value::Bool(false));
                        if let Some(note) = trunc_note {
                            obj.insert("truncated".to_string(), serde_json::Value::Bool(true));
                            obj.insert(
                                "omitted_nodes".to_string(),
                                serde_json::json!(graph.omitted_nodes),
                            );
                            obj.insert("note".to_string(), serde_json::Value::String(note));
                        }
                    }
                    serde_json::to_string_pretty(&value).unwrap_or(rendered)
                } else {
                    rendered
                }
            }
        });
    }
    let (cycles, cycles_partial) = graph.find_cycles_with_completeness();
    if graph.truncated || cycles_partial {
        let focus_opt = options
            .focus
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let cycle_suffix = if cycles_partial {
            format!(
                "; cycles: {} (cycles_partial=true)",
                crate::analysis::code_graph::format_cycle_count(cycles.len(), true)
            )
        } else {
            String::new()
        };
        let note = if graph.truncated {
            if focus_opt.is_some() {
                format!(
                    "partial focused subgraph: showing {} nodes, omitted {} reachable nodes (max_nodes={}, depth={}){}",
                    graph.node_count(),
                    graph.omitted_nodes,
                    options.max_nodes,
                    options.neighborhood_depth,
                    cycle_suffix,
                )
            } else {
                format!(
                    "partial workspace graph: showing {} nodes, omitted {} incomplete or unindexed items{}",
                    graph.node_count(),
                    graph.omitted_nodes,
                    cycle_suffix,
                )
            }
        } else {
            format!(
                "cycle enumeration capped: cycles={} (cycles_partial=true)",
                crate::analysis::code_graph::format_cycle_count(cycles.len(), true)
            )
        };
        return Ok(match format {
            OutputFormat::Ascii => format!("Note: {note}\n{rendered}"),
            OutputFormat::Dot => format!("// Note: {note}\n{rendered}"),
            OutputFormat::Mermaid => format!("%% Note: {note}\n{rendered}"),
            OutputFormat::PlantUml => format!("' Note: {note}\n{rendered}"),
            OutputFormat::Json => {
                if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&rendered) {
                    if let Some(obj) = value.as_object_mut() {
                        if let Some(focus) = focus_opt {
                            obj.insert(
                                "focus".to_string(),
                                serde_json::Value::String(focus.to_string()),
                            );
                            obj.insert("focus_matched".to_string(), serde_json::Value::Bool(true));
                        }
                        obj.insert(
                            "truncated".to_string(),
                            serde_json::Value::Bool(graph.truncated),
                        );
                        obj.insert(
                            "omitted_nodes".to_string(),
                            serde_json::json!(graph.omitted_nodes),
                        );
                        obj.insert(
                            "cycles_partial".to_string(),
                            serde_json::Value::Bool(cycles_partial),
                        );
                        obj.insert("note".to_string(), serde_json::Value::String(note));
                    }
                    serde_json::to_string_pretty(&value).unwrap_or(rendered)
                } else {
                    rendered
                }
            }
        });
    }
    Ok(rendered)
}

pub fn summarize_graph(graph: &CodeGraph) -> WorkspaceGraphSummary {
    let mut file_count = 0;
    let mut function_count = 0;
    let mut type_count = 0;
    let mut import_edges = 0;
    let mut dependency_edges = 0;
    let mut contains_edges = 0;

    for node in graph.nodes.values() {
        match node.node_type {
            NodeType::File => file_count += 1,
            NodeType::Function => function_count += 1,
            NodeType::Struct | NodeType::Enum | NodeType::Trait | NodeType::TypeAlias => {
                type_count += 1
            }
            _ => {}
        }
    }

    for edge in &graph.edges {
        match edge.edge_type {
            EdgeType::Imports => import_edges += 1,
            EdgeType::TypeDependency => dependency_edges += 1,
            EdgeType::Contains => contains_edges += 1,
            _ => {}
        }
    }

    let (cycles, cycles_partial) = graph.find_cycles_with_completeness();

    WorkspaceGraphSummary {
        node_count: graph.node_count(),
        edge_count: graph.edge_count(),
        file_count,
        function_count,
        type_count,
        import_edges,
        dependency_edges,
        contains_edges,
        cycle_count: cycles.len(),
        cycles_partial,
        focus_matched: graph.focus_matched,
        truncated: graph.truncated,
        omitted_nodes: graph.omitted_nodes,
    }
}

fn build_full_graph(options: &WorkspaceGraphOptions) -> Result<CodeGraph> {
    let root = canonicalize_root(&options.root)?;
    let root_str = root.to_str();
    let workspace_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "workspace".to_string());

    let mut intelligence = ProjectIntelligence::new(root.clone());
    intelligence.refresh()?;
    let completeness = intelligence.completeness();

    let rust_files = {
        let files = intelligence
            .files()
            .read()
            .map_err(|_| anyhow::anyhow!("failed to acquire file index"))?;
        files
            .by_language("Rust")
            .into_iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>()
    };

    let mut graph = CodeGraph::new(&workspace_name);
    // `completeness.is_incomplete()` / `omitted_count()` include non-Rust source
    // files (`unsupported_symbol_files`) alongside walk, skipped-file, and
    // partial-Rust-symbol omissions so polyglot and non-Rust trees never report
    // exact complete node or file counts.
    if completeness.is_incomplete() {
        graph.truncated = true;
        graph.omitted_nodes = completeness.omitted_count();
    }
    if root_str.is_none() {
        graph.truncated = true;
        graph.omitted_nodes = graph.omitted_nodes.saturating_add(1);
    }
    let mut pkg_node = GraphNode::new(&format!("pkg::{workspace_name}"), NodeType::Package)
        .with_qualified_name(&workspace_name);
    if let Some(valid_root) = root_str {
        pkg_node = pkg_node.in_file(valid_root);
    }
    let package_id = graph.add_node(pkg_node);

    let mut file_nodes = HashMap::<PathBuf, String>::new();
    let mut indexed_symbols = Vec::<IndexedSymbol>::new();
    let mut symbols_by_name = HashMap::<String, Vec<String>>::new();
    let mut symbol_file_by_id = HashMap::<String, PathBuf>::new();
    let mut edge_keys = HashSet::<(String, String, EdgeType)>::new();

    {
        let symbols = intelligence
            .symbols()
            .read()
            .map_err(|_| anyhow::anyhow!("failed to acquire symbol index"))?;

        for file in &rust_files {
            let Some(relative) = strict_relative_utf8(file, &root) else {
                graph.truncated = true;
                graph.omitted_nodes = graph.omitted_nodes.saturating_add(1);
                continue;
            };
            let file_name = format!("file::{relative}");
            let file_id = graph.add_node(
                GraphNode::new(&file_name, NodeType::File)
                    .with_qualified_name(&relative)
                    .in_file(&relative),
            );
            graph.add_edge(GraphEdge::new(&package_id, &file_id, EdgeType::Contains));
            edge_keys.insert((package_id.clone(), file_id.clone(), EdgeType::Contains));
            file_nodes.insert(file.clone(), file_id.clone());

            if let Some(file_symbols) = symbols.in_file(file) {
                for symbol in file_symbols {
                    let Some(sym_rel) = strict_relative_utf8(&symbol.file, &root) else {
                        graph.truncated = true;
                        graph.omitted_nodes = graph.omitted_nodes.saturating_add(1);
                        continue;
                    };
                    let unique_name = format!("symbol::{sym_rel}::{}:{}", symbol.name, symbol.line);
                    let qualified = format!("{sym_rel}::{}", symbol.name);
                    let mut node =
                        GraphNode::new(&unique_name, symbol_kind_to_node_type(&symbol.kind))
                            .with_qualified_name(&qualified)
                            .in_file(&relative)
                            .at_line(symbol.line as u32)
                            .with_meta("symbol_name", &symbol.name)
                            .with_meta("symbol_kind", &format!("{:?}", symbol.kind))
                            .with_meta("signature", &symbol.signature);

                    if let Some(doc) = &symbol.doc {
                        node = node.with_doc(doc);
                    }

                    node = node.with_visibility(&format!("{:?}", symbol.visibility));

                    let node_id = graph.add_node(node);
                    graph.add_edge(GraphEdge::new(&file_id, &node_id, EdgeType::Contains));
                    edge_keys.insert((file_id.clone(), node_id.clone(), EdgeType::Contains));

                    indexed_symbols.push(IndexedSymbol {
                        symbol: symbol.clone(),
                        node_id: node_id.clone(),
                    });
                    symbol_file_by_id.insert(node_id.clone(), symbol.file.clone());
                    symbols_by_name
                        .entry(symbol.name.clone())
                        .or_default()
                        .push(node_id);
                }
            }
        }
    }

    if options.include_imports || options.include_type_dependencies {
        let linker = SemanticLinker::new();

        for file in &rust_files {
            if !file_nodes.contains_key(file) {
                continue;
            }
            let content = crate::evolve::graph::read_broad_discovery_utf8(file)
                .with_context(|| format!("failed to read Rust source '{}'", file.display()))?;

            if options.include_imports {
                if let Some(source_id) = file_nodes.get(file) {
                    add_import_edges(
                        &mut graph,
                        &mut edge_keys,
                        file,
                        &root,
                        &workspace_name,
                        source_id,
                        linker.extract_imports(&content, "rust"),
                        &file_nodes,
                        &symbols_by_name,
                        &symbol_file_by_id,
                    );
                }
            }
        }
    }

    if options.include_type_dependencies {
        add_type_dependency_edges(
            &mut graph,
            &mut edge_keys,
            &indexed_symbols,
            &symbols_by_name,
            &symbol_file_by_id,
        );
    }

    Ok(graph)
}

fn canonicalize_root(root: &Path) -> Result<PathBuf> {
    let root = if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root.to_path_buf()
    };
    std::fs::canonicalize(&root)
        .with_context(|| format!("failed to resolve workspace root '{}'", root.display()))
}

fn strict_relative_utf8(path: &Path, root: &Path) -> Option<String> {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_str()
        .map(str::to_string)
}

fn symbol_kind_to_node_type(kind: &SymbolKind) -> NodeType {
    match kind {
        SymbolKind::Function => NodeType::Function,
        SymbolKind::Struct => NodeType::Struct,
        SymbolKind::Enum => NodeType::Enum,
        SymbolKind::Trait => NodeType::Trait,
        SymbolKind::Impl => NodeType::Impl,
        SymbolKind::Const | SymbolKind::Static => NodeType::Const,
        SymbolKind::Type => NodeType::TypeAlias,
        SymbolKind::Macro => NodeType::Macro,
        SymbolKind::Module => NodeType::Module,
    }
}

fn resolve_module_file(
    base_dir: &Path,
    segments: &[&str],
    file_nodes: &HashMap<PathBuf, String>,
) -> Option<PathBuf> {
    if segments.is_empty() {
        let mod_rs = base_dir.join("mod.rs");
        if file_nodes.contains_key(&mod_rs) {
            return Some(mod_rs);
        }
        let lib_rs = base_dir.join("lib.rs");
        if file_nodes.contains_key(&lib_rs) {
            return Some(lib_rs);
        }
        return None;
    }

    let mut joined = base_dir.to_path_buf();
    for seg in segments {
        joined.push(seg);
    }
    let rs_candidate = joined.with_extension("rs");
    if file_nodes.contains_key(&rs_candidate) {
        return Some(rs_candidate);
    }
    let mod_candidate = joined.join("mod.rs");
    if file_nodes.contains_key(&mod_candidate) {
        return Some(mod_candidate);
    }
    None
}

fn source_module_dir(source_file: &Path) -> PathBuf {
    let file_name = source_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if matches!(file_name, "lib.rs" | "main.rs" | "mod.rs") {
        source_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    } else {
        // For `src/foo.rs`, `self::bar` lives under `src/foo/bar.rs`, while
        // `super::baz` lives in `src/baz.rs` (`source_file.parent()`).
        source_file.with_extension("")
    }
}

#[allow(clippy::too_many_arguments)]
fn add_import_edges(
    graph: &mut CodeGraph,
    edge_keys: &mut HashSet<(String, String, EdgeType)>,
    source_file: &Path,
    root: &Path,
    workspace_name: &str,
    source_id: &str,
    imports: Vec<String>,
    file_nodes: &HashMap<PathBuf, String>,
    symbols_by_name: &HashMap<String, Vec<String>>,
    symbol_file_by_id: &HashMap<String, PathBuf>,
) {
    let src_root = root.join("src");
    let crate_ident = workspace_name.replace('-', "_");

    for import in imports {
        let raw_segments: Vec<&str> = import.split("::").filter(|s| !s.is_empty()).collect();
        if raw_segments.is_empty() {
            continue;
        }

        let first = raw_segments[0];
        if matches!(first, "std" | "core" | "alloc") {
            continue;
        }

        // Determine base directory and remaining path segments for module resolution.
        let (base_dir, rel_segments, is_workspace_scoped): (PathBuf, &[&str], bool) = match first {
            "crate" => (src_root.clone(), &raw_segments[1..], true),
            "self" => (source_module_dir(source_file), &raw_segments[1..], true),
            "super" => {
                let mut dir = source_module_dir(source_file);
                let mut idx = 0usize;
                while idx < raw_segments.len() && raw_segments[idx] == "super" {
                    if let Some(parent) = dir.parent() {
                        if parent.starts_with(root) {
                            dir = parent.to_path_buf();
                        }
                    }
                    idx += 1;
                }
                (dir, &raw_segments[idx..], true)
            }
            other if other == crate_ident => (src_root.clone(), &raw_segments[1..], true),
            other => {
                let top_exists = resolve_module_file(&src_root, &[other], file_nodes).is_some();
                (src_root.clone(), &raw_segments[..], top_exists)
            }
        };

        let mut resolved_targets: Vec<String> = Vec::new();

        // 1. Entire import path resolves directly to a workspace module file (`use crate::model;`).
        if let Some(target_file) = resolve_module_file(&base_dir, rel_segments, file_nodes) {
            if target_file != source_file {
                if let Some(file_id) = file_nodes.get(&target_file) {
                    resolved_targets.push(file_id.clone());
                }
            }
        } else if rel_segments.len() >= 2 {
            // 2. Module prefix resolves to a workspace file (`use crate::model::Widget;`).
            let mod_prefix = &rel_segments[..rel_segments.len() - 1];
            let short_name = rel_segments[rel_segments.len() - 1];
            if let Some(target_file) = resolve_module_file(&base_dir, mod_prefix, file_nodes) {
                if target_file != source_file {
                    let in_file: Vec<String> = symbols_by_name
                        .get(short_name)
                        .into_iter()
                        .flatten()
                        .filter(|id| symbol_file_by_id.get(*id) == Some(&target_file))
                        .cloned()
                        .collect();
                    if let [only_symbol] = in_file.as_slice() {
                        resolved_targets.push(only_symbol.clone());
                    } else if in_file.is_empty() {
                        if let Some(file_id) = file_nodes.get(&target_file) {
                            resolved_targets.push(file_id.clone());
                        }
                    }
                }
            } else if is_workspace_scoped {
                // Unresolved intermediate module inside workspace scope (e.g. inline mod / re-export):
                // only attach if the short name is globally unique across the workspace.
                if let Some([only_target]) = symbols_by_name.get(short_name).map(Vec::as_slice) {
                    if symbol_file_by_id.get(only_target).map(PathBuf::as_path) != Some(source_file)
                    {
                        resolved_targets.push(only_target.clone());
                    }
                }
            }
        } else if is_workspace_scoped && rel_segments.len() == 1 {
            let short_name = rel_segments[0];
            if let Some([only_target]) = symbols_by_name.get(short_name).map(Vec::as_slice) {
                if symbol_file_by_id.get(only_target).map(PathBuf::as_path) != Some(source_file) {
                    resolved_targets.push(only_target.clone());
                }
            }
        }

        for target_id in resolved_targets {
            let key = (source_id.to_string(), target_id.clone(), EdgeType::Imports);
            if edge_keys.insert(key) {
                graph.add_edge(
                    GraphEdge::new(source_id, &target_id, EdgeType::Imports).with_label(&import),
                );
            }
        }
    }
}

fn add_type_dependency_edges(
    graph: &mut CodeGraph,
    edge_keys: &mut HashSet<(String, String, EdgeType)>,
    indexed_symbols: &[IndexedSymbol],
    symbols_by_name: &HashMap<String, Vec<String>>,
    symbol_file_by_id: &HashMap<String, PathBuf>,
) {
    for entry in indexed_symbols {
        let tokens = IDENTIFIER_REGEX
            .find_iter(&entry.symbol.signature)
            .map(|m| m.as_str())
            .collect::<HashSet<_>>();

        for token in tokens {
            if token == entry.symbol.name {
                continue;
            }

            let Some(targets) = symbols_by_name.get(token) else {
                continue;
            };

            for target_id in targets {
                if target_id == &entry.node_id {
                    continue;
                }

                // Prefer dependencies that resolve within the same file to reduce noise.
                let same_file = symbol_file_by_id
                    .get(target_id)
                    .map(|path| path == &entry.symbol.file)
                    .unwrap_or(false);
                if !same_file && targets.len() > 1 {
                    continue;
                }

                let key = (
                    entry.node_id.clone(),
                    target_id.clone(),
                    EdgeType::TypeDependency,
                );
                if edge_keys.insert(key) {
                    graph.add_edge(GraphEdge::new(
                        &entry.node_id,
                        target_id,
                        EdgeType::TypeDependency,
                    ));
                }
            }
        }
    }
}

fn filter_graph(graph: &CodeGraph, focus: &str, depth: usize, max_nodes: usize) -> CodeGraph {
    let focus = focus.to_lowercase();
    let mut queue = VecDeque::<(String, usize)>::new();
    let mut visited = HashSet::<String>::new();

    let mut matches = graph
        .nodes
        .iter()
        .filter(|(_, node)| node_matches_focus(node, &focus))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();

    if matches.is_empty() {
        let mut empty = graph.subgraph(&[]);
        empty.focus_matched = false;
        empty.truncated = graph.truncated;
        empty.omitted_nodes = graph.omitted_nodes;
        return empty;
    }

    matches.sort();

    // Compute the complete connected neighborhood reachable from `matches`
    // (ignoring `depth` and `max_nodes`) so we can report exact `omitted_nodes`.
    let mut reachable_all = HashSet::<String>::new();
    let mut full_queue = VecDeque::<String>::new();
    for id in &matches {
        if reachable_all.insert(id.clone()) {
            full_queue.push_back(id.clone());
        }
    }
    while let Some(node_id) = full_queue.pop_front() {
        for edge in graph.outgoing_edges(&node_id) {
            if reachable_all.insert(edge.target.clone()) {
                full_queue.push_back(edge.target.clone());
            }
        }
        for edge in graph.incoming_edges(&node_id) {
            if reachable_all.insert(edge.source.clone()) {
                full_queue.push_back(edge.source.clone());
            }
        }
    }

    for id in matches {
        if visited.len() >= max_nodes {
            break;
        }
        if visited.insert(id.clone()) {
            queue.push_back((id, 0));
        }
    }

    while let Some((node_id, current_depth)) = queue.pop_front() {
        if visited.len() >= max_nodes {
            break;
        }
        if current_depth >= depth {
            continue;
        }

        for edge in graph.outgoing_edges(&node_id) {
            if visited.len() >= max_nodes {
                break;
            }

            if visited.insert(edge.target.clone()) {
                queue.push_back((edge.target.clone(), current_depth + 1));
            }
        }

        for edge in graph.incoming_edges(&node_id) {
            if visited.len() >= max_nodes {
                break;
            }

            if visited.insert(edge.source.clone()) {
                queue.push_back((edge.source.clone(), current_depth + 1));
            }
        }
    }

    let mut node_ids = visited.into_iter().collect::<Vec<_>>();
    node_ids.sort();
    node_ids.truncate(max_nodes);
    let mut sub = graph.subgraph(&node_ids);
    let omitted_nodes = reachable_all
        .len()
        .saturating_sub(sub.node_count())
        .saturating_add(graph.omitted_nodes);
    sub.omitted_nodes = omitted_nodes;
    sub.truncated = graph.truncated || omitted_nodes > 0;
    sub
}

fn node_matches_focus(node: &GraphNode, focus: &str) -> bool {
    let file_path = node.file_path.as_deref().unwrap_or_default().to_lowercase();
    node.name.to_lowercase().contains(focus)
        || node.qualified_name.to_lowercase().contains(focus)
        || file_path.contains(focus)
        || node
            .metadata
            .get("symbol_name")
            .map(|value| value.to_lowercase().contains(focus))
            .unwrap_or(false)
}

#[cfg(test)]
#[path = "../../tests/unit/analysis/workspace_graph/workspace_graph_test.rs"]
mod tests;
