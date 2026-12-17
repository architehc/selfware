//! Deterministic file-level graph for production code, tests, and examples.
//!
//! Two-graph model: this is the CANONICAL repository graph — structurally
//! validated, consumed by the evolve composer and the web UI. New graph
//! features go here. `analysis::code_graph` is a separate, CLI/visualization
//! graph that powers `selfware graph` output formats (DOT/Mermaid/ASCII); do
//! not merge or cross-wire the two.

use anyhow::Result;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::ast::cfg_attributes_require_test;
use super::dedup::{DeduplicationAnalyzer, DuplicateKind};
use super::quality::QualityAnalyzer;
use super::{AstAnalyzer, Edge, EdgeType, Graph, Node};

pub struct GraphBuilder {
    src_root: PathBuf,
    /// Include symbol-level nodes (schema v2) in the build.
    symbols: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepositoryFileClass {
    Production,
    Test,
    Example,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositorySourceFile {
    pub path: PathBuf,
    pub classification: RepositoryFileClass,
}

/// Completeness omissions observed while building the evolve repository source
/// inventory or graph index.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GraphScanOmissions {
    #[serde(default)]
    pub walk_errors: usize,
    #[serde(default)]
    pub unsafe_or_hardlink_skipped: usize,
    #[serde(default)]
    pub unreadable_files: usize,
    #[serde(default)]
    pub invalid_utf8_files: usize,
    #[serde(default)]
    pub nested_git_repositories_omitted: usize,
    #[serde(default)]
    pub pruned_private_dirs: usize,
    #[serde(default)]
    pub private_root_refused: bool,
    #[serde(default)]
    pub git_probe_failed: bool,
    #[serde(default)]
    pub gitignore_bypassed_for_ignored_root: bool,
}

impl GraphScanOmissions {
    pub fn has_omissions(&self) -> bool {
        self.walk_errors > 0
            || self.unsafe_or_hardlink_skipped > 0
            || self.unreadable_files > 0
            || self.invalid_utf8_files > 0
            || self.nested_git_repositories_omitted > 0
            || self.pruned_private_dirs > 0
            || self.private_root_refused
            || self.git_probe_failed
            || self.gitignore_bypassed_for_ignored_root
    }

    pub fn merge(&mut self, other: &Self) {
        self.walk_errors = self.walk_errors.saturating_add(other.walk_errors);
        self.unsafe_or_hardlink_skipped = self
            .unsafe_or_hardlink_skipped
            .saturating_add(other.unsafe_or_hardlink_skipped);
        self.unreadable_files = self.unreadable_files.saturating_add(other.unreadable_files);
        self.invalid_utf8_files = self
            .invalid_utf8_files
            .saturating_add(other.invalid_utf8_files);
        self.nested_git_repositories_omitted = self
            .nested_git_repositories_omitted
            .saturating_add(other.nested_git_repositories_omitted);
        self.pruned_private_dirs = self
            .pruned_private_dirs
            .saturating_add(other.pruned_private_dirs);
        self.private_root_refused |= other.private_root_refused;
        self.git_probe_failed |= other.git_probe_failed;
        self.gitignore_bypassed_for_ignored_root |= other.gitignore_bypassed_for_ignored_root;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RepositorySourceInventory {
    pub files: Vec<RepositorySourceFile>,
    pub omissions: GraphScanOmissions,
}

/// Result of an inventory-oriented repository file walk, including omission and truncation flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositoryCensusWalk {
    pub paths: Vec<PathBuf>,
    pub walk_errors: usize,
    pub skipped_symlinks: usize,
    pub symlink_paths: Vec<PathBuf>,
    pub unsafe_private_paths: Vec<PathBuf>,
    pub pruned_private_dirs: Vec<String>,
    pub omitted_nested_git_roots: Vec<String>,
    pub private_root_refused: bool,
    pub git_probe_failed: bool,
    pub gitignore_bypassed_for_ignored_root: bool,
    pub truncated: bool,
}

pub(crate) const SCAN_OMISSIONS_STRUCTURE_ID: &str = "structure::scan_omissions";

/// Canonical `codegraph.json` schema version exported by `selfware graph --format json`
/// and [`Graph::to_codegraph_export`].
pub const CODEGRAPH_SCHEMA_VERSION: u32 = 2;

/// Summary metrics embedded in a [`CodeGraphJsonExport`].
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeGraphSummaryStats {
    pub node_count: usize,
    pub edge_count: usize,
    pub file_count: usize,
    pub function_count: usize,
    pub type_count: usize,
    pub import_edges: usize,
    pub dependency_edges: usize,
    pub contains_edges: usize,
    pub total_tokens: usize,
}

/// Canonical node record in `codegraph.json` (schema v2), aligned across
/// `selfware graph --format json`, VS Code, JetBrains, Neovim, Sublime, and Zed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeGraphExportNode {
    pub id: String,
    pub label: String,
    pub name: String,
    pub kind: String,
    /// Measured token count via [`crate::token_count::estimate_content_tokens`].
    pub tokens: usize,
    pub lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_number: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_range: Option<(usize, usize)>,
    #[serde(default)]
    pub children: Vec<String>,
    #[serde(default)]
    pub deps: Vec<String>,
}

/// Canonical edge record in `codegraph.json` (schema v2).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeGraphExportEdge {
    pub source: String,
    pub target: String,
    pub kind: String,
    pub weight: u32,
}

/// Canonical `codegraph.json` document (schema v2) with explicit completeness
/// and truncation honesty flags (`AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeGraphJsonExport {
    pub schema_version: u32,
    pub root: String,
    pub name: String,
    pub incomplete: bool,
    pub truncated: bool,
    pub omitted_nodes: usize,
    pub cycles_partial: bool,
    pub cycle_count: usize,
    pub cycles_display: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    pub focus_matched: bool,
    pub scan_omissions: GraphScanOmissions,
    pub summary: CodeGraphSummaryStats,
    pub nodes: Vec<CodeGraphExportNode>,
    pub edges: Vec<CodeGraphExportEdge>,
}

fn measure_item_span_lines_and_tokens(
    lines: &[&str],
    one_based_start: usize,
) -> ((usize, usize), usize) {
    if lines.is_empty() || one_based_start == 0 || one_based_start > lines.len() {
        return ((one_based_start, one_based_start), 0);
    }
    let start_idx = one_based_start - 1;
    let mut brace_depth: isize = 0;
    let mut saw_open_brace = false;
    let mut end_idx = start_idx;
    let max_scan = lines.len().min(start_idx.saturating_add(2000));

    for (idx, line) in lines.iter().enumerate().take(max_scan).skip(start_idx) {
        end_idx = idx;
        let code_part = line.split("//").next().unwrap_or(line);
        for ch in code_part.chars() {
            match ch {
                '{' => {
                    saw_open_brace = true;
                    brace_depth += 1;
                }
                '}' => {
                    brace_depth -= 1;
                }
                ';' if !saw_open_brace => {
                    let span = lines[start_idx..=end_idx].join("\n");
                    let tokens = crate::token_count::estimate_content_tokens(&span);
                    return ((start_idx + 1, end_idx + 1), tokens);
                }
                _ => {}
            }
        }
        if saw_open_brace && brace_depth <= 0 {
            break;
        }
    }

    let span = lines[start_idx..=end_idx].join("\n");
    let tokens = crate::token_count::estimate_content_tokens(&span);
    ((start_idx + 1, end_idx + 1), tokens)
}

/// Export a CLI [`crate::analysis::code_graph::CodeGraph`] + [`crate::analysis::workspace_graph::WorkspaceGraphSummary`]
/// into the canonical `codegraph.json` v2 schema with measured token counts and honesty flags.
pub fn export_workspace_codegraph_json(
    root: &Path,
    graph: &crate::analysis::code_graph::CodeGraph,
    summary: &crate::analysis::workspace_graph::WorkspaceGraphSummary,
    focus: Option<&str>,
) -> Result<CodeGraphJsonExport> {
    use crate::analysis::code_graph::{EdgeType as CgEdgeType, NodeType as CgNodeType};

    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root_display = path_string(root);
    let scan_omissions = repository_source_inventory_with_omissions(&canonical_root)
        .map(|inv| inv.omissions)
        .unwrap_or_default();

    let mut file_cache: HashMap<String, Option<String>> = HashMap::new();
    let normalize_rel_path = |raw: &str| -> String {
        let p = Path::new(raw);
        if let Ok(stripped) = p.strip_prefix(&canonical_root) {
            return path_string(stripped);
        }
        if let Ok(stripped) = p.strip_prefix(root) {
            return path_string(stripped);
        }
        path_string(p)
    };

    let mut children_map: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut deps_map: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut edges: Vec<CodeGraphExportEdge> = Vec::with_capacity(graph.edges.len());

    for edge in &graph.edges {
        let kind = match edge.edge_type {
            CgEdgeType::Contains => {
                children_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "contains"
            }
            CgEdgeType::Imports => {
                deps_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "imports"
            }
            CgEdgeType::Calls => {
                deps_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "calls"
            }
            CgEdgeType::Implements => {
                deps_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "implements"
            }
            CgEdgeType::Extends => {
                deps_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "extends"
            }
            CgEdgeType::TypeDependency | CgEdgeType::Uses | CgEdgeType::References => {
                deps_map
                    .entry(edge.source.clone())
                    .or_default()
                    .insert(edge.target.clone());
                "depends"
            }
        };
        let weight = if edge.weight.is_finite() && edge.weight >= 1.0 {
            edge.weight.round() as u32
        } else {
            1
        };
        edges.push(CodeGraphExportEdge {
            source: edge.source.clone(),
            target: edge.target.clone(),
            kind: kind.to_string(),
            weight,
        });
    }
    edges.sort_by(|a, b| (&a.source, &a.target, &a.kind).cmp(&(&b.source, &b.target, &b.kind)));

    let mut sorted_nodes: Vec<_> = graph.nodes.values().collect();
    sorted_nodes.sort_by(|a, b| a.id.cmp(&b.id));

    let mut export_nodes = Vec::with_capacity(sorted_nodes.len());
    let mut total_file_tokens = 0usize;

    for node in sorted_nodes {
        let rel_path = node.file_path.as_deref().map(&normalize_rel_path);
        let content_opt: Option<&str> = if let Some(ref raw_fp) = node.file_path {
            if !file_cache.contains_key(raw_fp) {
                let candidate = {
                    let p = Path::new(raw_fp);
                    if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        canonical_root.join(p)
                    }
                };
                let loaded = std::fs::symlink_metadata(&candidate)
                    .ok()
                    .filter(|m| m.file_type().is_file() && !m.file_type().is_symlink())
                    .and_then(|_| std::fs::read_to_string(&candidate).ok());
                file_cache.insert(raw_fp.clone(), loaded);
            }
            file_cache.get(raw_fp).and_then(|v| v.as_deref())
        } else {
            None
        };

        let line_num = node.line_number.map(|n| n as usize);
        let (tokens, lines_count, line_range) = match (node.node_type, content_opt, line_num) {
            (CgNodeType::File | CgNodeType::Module | CgNodeType::Package, Some(content), _) => {
                let tok = crate::token_count::estimate_content_tokens(content);
                let ln = content.lines().count();
                if node.node_type == CgNodeType::File {
                    total_file_tokens = total_file_tokens.saturating_add(tok);
                }
                (tok, ln, (ln > 0).then_some((1, ln)))
            }
            (_, Some(content), Some(start_line)) if start_line > 0 => {
                let all_lines: Vec<&str> = content.lines().collect();
                let (range, tok) = measure_item_span_lines_and_tokens(&all_lines, start_line);
                let span_lines = range.1.saturating_sub(range.0).saturating_add(1);
                (tok, span_lines, Some(range))
            }
            (_, _, Some(start_line)) if start_line > 0 => {
                let tok = crate::token_count::estimate_content_tokens(&node.qualified_name);
                (tok, 1, Some((start_line, start_line)))
            }
            _ => (0, 0, None),
        };

        let children = children_map
            .remove(&node.id)
            .map(|s| s.into_iter().collect())
            .unwrap_or_default();
        let deps = deps_map
            .remove(&node.id)
            .map(|s| s.into_iter().collect())
            .unwrap_or_default();

        export_nodes.push(CodeGraphExportNode {
            id: node.id.clone(),
            label: node.label(),
            name: node.name.clone(),
            kind: node.node_type.as_str().to_string(),
            tokens,
            lines: lines_count,
            path: rel_path.clone(),
            file: rel_path,
            line_number: line_num,
            line_range,
            children,
            deps,
        });
    }

    if total_file_tokens == 0 {
        total_file_tokens = export_nodes.iter().map(|n| n.tokens).sum();
    }

    let clean_focus = focus
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let is_truncated = summary.truncated || summary.omitted_nodes > 0;
    let focus_unmatched = clean_focus.is_some() && !summary.focus_matched;
    let incomplete =
        is_truncated || summary.cycles_partial || scan_omissions.has_omissions() || focus_unmatched;
    let cycles_display = if summary.cycles_partial {
        format!(">={} (partial, cycle cap reached)", summary.cycle_count)
    } else if is_truncated {
        format!(">={} (partial, graph truncated)", summary.cycle_count)
    } else {
        summary.cycle_count.to_string()
    };

    Ok(CodeGraphJsonExport {
        schema_version: CODEGRAPH_SCHEMA_VERSION,
        root: root_display,
        name: graph.name.clone(),
        incomplete,
        truncated: is_truncated,
        omitted_nodes: summary.omitted_nodes,
        cycles_partial: summary.cycles_partial,
        cycle_count: summary.cycle_count,
        cycles_display,
        focus: clean_focus,
        focus_matched: summary.focus_matched,
        scan_omissions,
        summary: CodeGraphSummaryStats {
            node_count: export_nodes.len(),
            edge_count: edges.len(),
            file_count: summary.file_count,
            function_count: summary.function_count,
            type_count: summary.type_count,
            import_edges: summary.import_edges,
            dependency_edges: summary.dependency_edges,
            contains_edges: summary.contains_edges,
            total_tokens: total_file_tokens,
        },
        nodes: export_nodes,
        edges,
    })
}

impl Graph {
    /// Export the canonical evolve [`Graph`] to the documented `codegraph.json` v2 schema.
    pub fn to_codegraph_export(&self, project_root: &Path) -> CodeGraphJsonExport {
        let scan_omissions = graph_scan_omissions(self);
        let mut children_map: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut deps_map: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut edges = Vec::with_capacity(self.edges.len());
        let mut contains_edges = 0usize;
        let mut dependency_edges = 0usize;

        for edge in &self.edges {
            if edge.to == SCAN_OMISSIONS_STRUCTURE_ID || edge.from == SCAN_OMISSIONS_STRUCTURE_ID {
                continue;
            }
            let kind = match edge.edge_type {
                EdgeType::Contains => {
                    contains_edges += 1;
                    children_map
                        .entry(edge.from.clone())
                        .or_default()
                        .insert(edge.to.clone());
                    "contains"
                }
                EdgeType::DependsOn => {
                    dependency_edges += 1;
                    deps_map
                        .entry(edge.from.clone())
                        .or_default()
                        .insert(edge.to.clone());
                    "depends"
                }
                EdgeType::Influences => "influences",
                EdgeType::Feedback => "feedback",
                EdgeType::ContextIncluded => "context_included",
                EdgeType::DuplicateOf => "duplicate_of",
                EdgeType::SimilarTo => "similar_to",
            };
            edges.push(CodeGraphExportEdge {
                source: edge.from.clone(),
                target: edge.to.clone(),
                kind: kind.to_string(),
                weight: 1,
            });
        }
        edges.sort_by(|a, b| (&a.source, &a.target, &a.kind).cmp(&(&b.source, &b.target, &b.kind)));

        let mut nodes = Vec::new();
        let mut file_count = 0usize;
        let mut function_count = 0usize;
        let mut type_count = 0usize;
        let mut total_tokens = 0usize;

        for node in &self.nodes {
            if node.id == SCAN_OMISSIONS_STRUCTURE_ID {
                continue;
            }
            let kind = match node.layer {
                super::NodeLayer::Code => {
                    file_count += 1;
                    total_tokens = total_tokens.saturating_add(node.tokens);
                    "file".to_string()
                }
                super::NodeLayer::Test => {
                    file_count += 1;
                    total_tokens = total_tokens.saturating_add(node.tokens);
                    "test".to_string()
                }
                super::NodeLayer::Auxiliary => {
                    file_count += 1;
                    total_tokens = total_tokens.saturating_add(node.tokens);
                    "file".to_string()
                }
                super::NodeLayer::Symbol => {
                    let sym = node.symbol_kind.as_deref().unwrap_or("symbol");
                    let mapped = match sym {
                        "fn" | "function" => {
                            function_count += 1;
                            "function"
                        }
                        "struct" => {
                            type_count += 1;
                            "struct"
                        }
                        "enum" => {
                            type_count += 1;
                            "enum"
                        }
                        "trait" => {
                            type_count += 1;
                            "trait"
                        }
                        "type" => {
                            type_count += 1;
                            "type"
                        }
                        "const" | "static" => "const",
                        "macro" => "macro",
                        other => other,
                    };
                    mapped.to_string()
                }
                super::NodeLayer::Structure => "module".to_string(),
                super::NodeLayer::Concept => "concept".to_string(),
                super::NodeLayer::Preset => "preset".to_string(),
            };
            let short_name = node.id.rsplit("::").next().unwrap_or(&node.id).to_string();
            let line_range = node
                .line_range
                .or_else(|| (node.lines > 0 && node.path.is_some()).then_some((1, node.lines)));
            let line_number = line_range.map(|(s, _)| s);
            let children = children_map
                .remove(&node.id)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default();
            let deps = deps_map
                .remove(&node.id)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default();

            nodes.push(CodeGraphExportNode {
                id: node.id.clone(),
                label: node.id.clone(),
                name: short_name,
                kind,
                tokens: node.tokens,
                lines: node.lines,
                path: node.path.clone(),
                file: node.path.clone(),
                line_number,
                line_range,
                children,
                deps,
            });
        }
        nodes.sort_by(|a, b| a.id.cmp(&b.id));

        let name = project_root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace")
            .to_string();
        let incomplete = scan_omissions.has_omissions();

        CodeGraphJsonExport {
            schema_version: CODEGRAPH_SCHEMA_VERSION,
            root: path_string(project_root),
            name,
            incomplete,
            truncated: false,
            omitted_nodes: 0,
            cycles_partial: false,
            cycle_count: 0,
            cycles_display: "0".to_string(),
            focus: None,
            focus_matched: true,
            scan_omissions,
            summary: CodeGraphSummaryStats {
                node_count: nodes.len(),
                edge_count: edges.len(),
                file_count,
                function_count,
                type_count,
                import_edges: 0,
                dependency_edges,
                contains_edges,
                total_tokens,
            },
            nodes,
            edges,
        }
    }

    /// Render the canonical `codegraph.json` v2 export as pretty-printed JSON.
    pub fn to_codegraph_json_pretty(&self, project_root: &Path) -> Result<String> {
        Ok(serde_json::to_string_pretty(
            &self.to_codegraph_export(project_root),
        )?)
    }
}

/// Extract persisted [`GraphScanOmissions`] from a built or loaded [`Graph`].
pub(crate) fn graph_scan_omissions(graph: &Graph) -> GraphScanOmissions {
    graph
        .nodes
        .iter()
        .find(|node| {
            node.id == SCAN_OMISSIONS_STRUCTURE_ID && node.layer == super::NodeLayer::Structure
        })
        .and_then(|node| node.symbol_kind.as_deref())
        .and_then(|raw| serde_json::from_str::<GraphScanOmissions>(raw).ok())
        .unwrap_or_default()
}

impl GraphBuilder {
    pub fn new(src_root: impl AsRef<Path>) -> Self {
        Self {
            src_root: src_root.as_ref().to_path_buf(),
            symbols: true,
        }
    }

    /// Include symbol-level nodes (schema v2: top-level `pub` items of
    /// Code-layer Rust files) in the build. Default ON — the agent's graph
    /// tools answer symbol-level queries from these nodes; the self-evolve
    /// server can disable them when a leaner graph matters more than
    /// symbol queries.
    pub fn with_symbols(mut self, symbols: bool) -> Self {
        self.symbols = symbols;
        self
    }

    /// Build one node per supported source file. IDs are derived from
    /// repository-relative paths and remain stable across scan order and
    /// machine paths.
    pub fn scan_src(&self) -> Result<Graph> {
        let project_root =
            if crate::safety::source_context::path_contains_private_discovery_state(&self.src_root)
                || (self.src_root.exists()
                    && crate::safety::source_context::discovery_root_is_private(&self.src_root))
            {
                self.src_root.as_path()
            } else {
                self.src_root
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
            };
        let analyzer = QualityAnalyzer::static_only();
        let partitioner = AstAnalyzer::new();
        let mut nodes = Vec::new();

        let source_inventory = repository_source_inventory_with_omissions(project_root)?;
        let scan_omissions = source_inventory.omissions;
        let inventory = source_inventory.files;
        let source_files = inventory
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>();
        let test_partition = discover_test_sources(project_root, &source_files)?;
        let mut content_by_rel: HashMap<String, String> = HashMap::with_capacity(inventory.len());
        let worker_count = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .clamp(1, 8)
            .min(inventory.len().max(1));
        let chunk_size = inventory.len().div_ceil(worker_count).max(1);
        let test_files = &test_partition.files;

        let mut symbols_by_rel: HashMap<String, Vec<super::symbols::SymbolDecl>> =
            HashMap::with_capacity(if self.symbols { inventory.len() } else { 0 });
        let mut imports_by_rel: HashMap<String, Vec<Vec<String>>> =
            HashMap::with_capacity(inventory.len());
        let extract_symbols = self.symbols;

        type ScannedRustEntry = (
            String,
            String,
            Vec<super::symbols::SymbolDecl>,
            Vec<Vec<String>>,
        );
        type ScannedFileEntry = (Node, Option<ScannedRustEntry>);
        let chunk_results: Vec<Result<Vec<ScannedFileEntry>>> = std::thread::scope(|scope| {
            let handles: Vec<_> = inventory
                .chunks(chunk_size)
                .map(|chunk| {
                    let analyzer = &analyzer;
                    let partitioner = &partitioner;
                    scope.spawn(move || -> Result<Vec<ScannedFileEntry>> {
                        let mut out = Vec::with_capacity(chunk.len());
                        for entry in chunk {
                            let path = &entry.path;
                            let relative = path.strip_prefix(project_root).unwrap_or(path);
                            let rel_str = path_string(relative);
                            let classification = if test_files.contains(path) {
                                RepositoryFileClass::Test
                            } else {
                                entry.classification
                            };
                            let source_set = match classification {
                                RepositoryFileClass::Test => SourceSet::Test,
                                RepositoryFileClass::Example => SourceSet::Example,
                                RepositoryFileClass::Production if relative.starts_with("src") => {
                                    SourceSet::Code
                                }
                                RepositoryFileClass::Production => SourceSet::Tooling,
                            };
                            let id = file_node_id(relative, source_set);
                            let file_class = classify_file(relative);
                            let is_tooling_module = is_tooling_module_path(relative);
                            let is_code = matches!(source_set, SourceSet::Code)
                                && is_production_source_class(file_class)
                                && !is_tooling_module;
                            let mut node = match source_set {
                                SourceSet::Test | SourceSet::Example => {
                                    let mut n = Node::test(&id, &rel_str);
                                    n.classification = file_class.to_string();
                                    n
                                }
                                SourceSet::Code if is_code => {
                                    let mut n = Node::code(&id, &rel_str);
                                    n.classification = file_class.to_string();
                                    n
                                }
                                SourceSet::Code | SourceSet::Tooling => {
                                    Node::auxiliary(&id, &rel_str, file_class)
                                }
                            };
                            let content = read_broad_discovery_utf8(path)?;
                            populate_metrics_with_content(&mut node, path, &content, partitioner)?;
                            let rust_entry = if is_rust_source(path) {
                                analyzer.analyze_node_with_content(&mut node, &content);
                                let decls =
                                    if extract_symbols && node.layer == super::NodeLayer::Code {
                                        super::symbols::extract_pub_symbols(&content)
                                    } else {
                                        Vec::new()
                                    };
                                let imported =
                                    imported_modules_from_content(&content, &node.id, partitioner);
                                Some((rel_str, content, decls, imported))
                            } else {
                                None
                            };
                            out.push((node, rust_entry));
                        }
                        Ok(out)
                    })
                })
                .collect();

            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("graph scan worker panicked")))
                })
                .collect()
        });

        for chunk_res in chunk_results {
            for (node, rust_entry) in chunk_res? {
                if let Some((rel_str, content, decls, imported)) = rust_entry {
                    if !decls.is_empty() {
                        symbols_by_rel.insert(rel_str.clone(), decls);
                    }
                    imports_by_rel.insert(rel_str.clone(), imported);
                    content_by_rel.insert(rel_str, content);
                }
                nodes.push(node);
            }
        }
        let mut hierarchy_edges = add_repository_hierarchy(&mut nodes, project_root);
        if scan_omissions.has_omissions() {
            if !nodes.iter().any(|node| node.id == REPOSITORY_STRUCTURE_ID) {
                nodes.push(Node::structure(REPOSITORY_STRUCTURE_ID));
            }
            let mut omissions_node = Node::structure(SCAN_OMISSIONS_STRUCTURE_ID);
            omissions_node.symbol_kind = Some(serde_json::to_string(&scan_omissions)?);
            nodes.push(omissions_node);
            hierarchy_edges.push(Edge {
                from: REPOSITORY_STRUCTURE_ID.to_string(),
                to: SCAN_OMISSIONS_STRUCTURE_ID.to_string(),
                edge_type: EdgeType::Contains,
            });
        }
        nodes.sort_by(|left, right| left.id.cmp(&right.id));

        let node_ids: HashSet<String> = nodes.iter().map(|node| node.id.clone()).collect();
        // No import prefix longer than the longest node id can resolve.
        let longest_id = node_ids.iter().map(String::len).max().unwrap_or(0);

        // Symbol nodes (schema v2): top-level `pub` items of Code-layer Rust
        // files. `file_symbols` keeps (parent id, rel path, decls) for the
        // edge pass below. Symbol ids that would collide with an existing
        // node id (a file `a/b.rs` named like a symbol in module `a::b`)
        // are SKIPPED — a false negative, never a wrong edge.
        let mut file_symbols: Vec<(String, String, Vec<super::symbols::SymbolDecl>)> = Vec::new();
        if self.symbols {
            for node in &nodes {
                if node.layer != super::NodeLayer::Code {
                    continue;
                }
                let Some(rel) = node.path.as_deref() else {
                    continue;
                };
                if let Some(decls) = symbols_by_rel.remove(rel) {
                    file_symbols.push((node.id.clone(), rel.to_string(), decls));
                }
            }
        }

        let mut edges = hierarchy_edges;
        edges.extend(containment_edges(&node_ids));
        let path_to_id: HashMap<PathBuf, String> = nodes
            .iter()
            .filter_map(|node| {
                node.path
                    .as_deref()
                    .map(|path| (PathBuf::from(path), node.id.clone()))
            })
            .collect();
        for (test_path, owner_path) in test_partition.owners {
            let (Some(test_id), Some(owner_id)) =
                (path_to_id.get(&test_path), path_to_id.get(&owner_path))
            else {
                continue;
            };
            if test_id != owner_id {
                edges.push(Edge {
                    from: owner_id.clone(),
                    to: test_id.clone(),
                    edge_type: EdgeType::Contains,
                });
            }
        }

        // Import leftovers for cross-file symbol resolution (filled by the
        // import loop below, consumed by the symbol edge pass).
        let mut import_symbols: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for node in &nodes {
            let Some(path) = node.path.as_deref() else {
                continue;
            };
            let Some(imported_list) = imports_by_rel.remove(path) else {
                continue;
            };
            for imported in imported_list {
                if let Some(target) = resolve_import(&imported, &node_ids, longest_id) {
                    if target != node.id {
                        edges.push(Edge {
                            from: node.id.clone(),
                            to: target.clone(),
                            edge_type: EdgeType::DependsOn,
                        });
                    }
                    // The trimmed-off tail of a use path is a symbol name
                    // imported from that file (`use crate::a::b::Foo` →
                    // `Foo` from `crate::a::b`) — the confident half of
                    // cross-file symbol resolution.
                    let prefix_len = target.split("::").count();
                    if imported.len() == prefix_len + 1 {
                        import_symbols
                            .entry(node.id.clone())
                            .or_default()
                            .push((target, imported[prefix_len].clone()));
                    }
                }
            }
        }

        // Symbol nodes + edges. Conservative resolution (false negatives
        // fine, false positives not): intra-file identifier mentions always
        // link; cross-file mentions link only when the name is unambiguous
        // crate-wide (exactly one file defines it) or the source file
        // imports that name from the defining file.
        if self.symbols && !file_symbols.is_empty() {
            let mut symbol_nodes: Vec<Node> = Vec::new();
            for (parent_id, rel, decls) in &file_symbols {
                for decl in decls {
                    let id = format!("{parent_id}::{}", decl.name);
                    if node_ids.contains(&id) {
                        tracing::debug!("symbol id collision with file node, skipped: {id}");
                        continue;
                    }
                    edges.push(Edge {
                        from: parent_id.clone(),
                        to: id.clone(),
                        edge_type: EdgeType::Contains,
                    });
                    symbol_nodes.push(Node::symbol(
                        &id,
                        parent_id,
                        decl.kind,
                        rel,
                        decl.line_range,
                        decl.tokens,
                    ));
                }
            }

            // name → symbol node indices, and file id → symbol indices.
            let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
            let mut parent_of: Vec<&str> = Vec::with_capacity(symbol_nodes.len());
            for (index, node) in symbol_nodes.iter().enumerate() {
                let name = node.id.rsplit("::").next().unwrap_or(&node.id);
                by_name.entry(name).or_default().push(index);
                parent_of.push(node.parent_id.as_deref().unwrap_or(""));
            }

            // Body identifiers per symbol, from the parent file's content.
            let unambiguous_names: HashSet<&str> = by_name
                .iter()
                .filter_map(|(&name, indices)| {
                    let first_parent = indices.first().map(|&i| parent_of[i])?;
                    indices
                        .iter()
                        .all(|&i| parent_of[i] == first_parent)
                        .then_some(name)
                })
                .collect();
            let mut lines_cache: HashMap<&str, Vec<&str>> = HashMap::new();
            for (index, node) in symbol_nodes.iter().enumerate() {
                let Some(rel) = node.path.as_deref() else {
                    continue;
                };
                let Some((start, end)) = node.line_range else {
                    continue;
                };
                let lines = lines_cache.entry(rel).or_insert_with(|| {
                    content_by_rel
                        .get(rel)
                        .map(|c| c.lines().collect())
                        .unwrap_or_default()
                });
                let first_idx = start.saturating_sub(1).min(lines.len());
                let last_idx = end.min(lines.len()).max(first_idx);
                let body = lines[first_idx..last_idx].join("\n");
                for ident in super::symbols::identifiers(&body) {
                    let Some(candidates) = by_name.get(ident.as_str()) else {
                        continue;
                    };
                    let is_unambiguous = unambiguous_names.contains(ident.as_str());
                    for &target_index in candidates {
                        if target_index == index {
                            continue;
                        }
                        let target_parent = parent_of[target_index];
                        let source_parent = parent_of[index];
                        let linked = target_parent == source_parent
                            || is_unambiguous
                            || import_symbols.get(source_parent).is_some_and(|imports| {
                                imports.iter().any(|(file_id, name)| {
                                    file_id == target_parent && name == &ident
                                })
                            });
                        if linked {
                            edges.push(Edge {
                                from: node.id.clone(),
                                to: symbol_nodes[target_index].id.clone(),
                                edge_type: EdgeType::DependsOn,
                            });
                        }
                    }
                }
            }
            nodes.extend(symbol_nodes);
            nodes.sort_by(|left, right| left.id.cmp(&right.id));
        }

        let mut graph = Graph { nodes, edges };
        let dedup = DeduplicationAnalyzer::new();
        match dedup.find_duplicates_in(&graph, project_root) {
            Ok(duplicates) => {
                for pair in duplicates {
                    graph.edges.push(Edge {
                        from: pair.first,
                        to: pair.second,
                        edge_type: match pair.kind {
                            DuplicateKind::Exact => EdgeType::DuplicateOf,
                            DuplicateKind::Near => EdgeType::SimilarTo,
                        },
                    });
                }
            }
            Err(error) => eprintln!("dedup analysis skipped: {error}"),
        }
        graph.edges.sort_by(|left, right| {
            left.from
                .cmp(&right.from)
                .then_with(|| left.to.cmp(&right.to))
                .then_with(|| {
                    edge_type_order(&left.edge_type).cmp(&edge_type_order(&right.edge_type))
                })
        });
        graph.edges.dedup_by(|left, right| {
            left.from == right.from && left.to == right.to && left.edge_type == right.edge_type
        });
        Ok(graph)
    }
}

fn classify_root_access(project_root: &Path) -> (bool, usize) {
    if crate::safety::source_context::path_contains_private_discovery_state(project_root) {
        return (true, 0);
    }
    match std::fs::canonicalize(project_root) {
        Ok(resolved)
            if crate::safety::source_context::path_contains_private_discovery_state(&resolved) =>
        {
            (true, 0)
        }
        Ok(_) => (false, 0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (false, 0),
        // `discovery_root_is_private` fails closed on non-NotFound canonicalize
        // errors (permission denied / symlink loop); refuse descent and count the
        // root walk error honestly.
        Err(_) => (false, 1),
    }
}

fn is_exempt_active_root_gitdir(
    depth: usize,
    has_git_visibility: bool,
    file_type: std::fs::FileType,
    dir_name: &std::ffi::OsStr,
) -> bool {
    depth == 1
        && has_git_visibility
        && file_type.is_dir()
        && dir_name == std::ffi::OsStr::new(".git")
}

/// Return whether a directory or entry name begins with `'.'` (including
/// non-UTF-8 byte sequences on Unix).
pub(crate) fn is_dot_directory_name(name: &std::ffi::OsStr) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        name.as_bytes().starts_with(b".")
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().starts_with('.')
    }
}

pub(crate) fn repository_source_inventory_with_omissions(
    project_root: &Path,
) -> Result<RepositorySourceInventory> {
    if !project_root.exists() {
        return Ok(RepositorySourceInventory::default());
    }
    let root_metadata = std::fs::symlink_metadata(project_root)?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        anyhow::bail!("repository root must be a real directory");
    }

    let mut omissions = GraphScanOmissions::default();
    let (private_root, root_walk_errors) = classify_root_access(project_root);
    if private_root || root_walk_errors > 0 {
        omissions.private_root_refused = private_root;
        omissions.walk_errors = root_walk_errors;
        return Ok(RepositorySourceInventory {
            files: Vec::new(),
            omissions,
        });
    }

    let (visibility, git_probe_failed, ignored_root_bypassed) =
        GitVisibleRepository::for_root(project_root);
    omissions.git_probe_failed = git_probe_failed;
    omissions.gitignore_bypassed_for_ignored_root = ignored_root_bypassed;
    let pruned_private = std::cell::RefCell::new(BTreeSet::new());
    let omitted_nested = std::cell::RefCell::new(
        visibility
            .as_ref()
            .map(|v| v.omitted_nested_roots.clone())
            .unwrap_or_default(),
    );
    let mut paths = Vec::new();
    let mut walk_non_utf8 = 0usize;
    let walker = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if !entry.file_type().is_dir() {
                return true;
            }
            if entry.depth() > 0
                && (crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
                    || is_dot_directory_name(entry.file_name()))
            {
                let is_active_root_gitdir = is_exempt_active_root_gitdir(
                    entry.depth(),
                    visibility.is_some(),
                    entry.file_type(),
                    entry.file_name(),
                );
                if !is_active_root_gitdir {
                    if let Ok(rel) = entry.path().strip_prefix(project_root) {
                        match crate::analysis::repo_inventory::strict_slash_path(rel) {
                            Ok(slashed) => {
                                pruned_private.borrow_mut().insert(slashed);
                            }
                            Err(escaped) => {
                                pruned_private.borrow_mut().insert(escaped);
                            }
                        }
                    }
                }
                return false;
            }
            if !retain_repository_entry(entry) {
                return false;
            }
            if entry.depth() > 0 {
                let rel_res = entry
                    .path()
                    .strip_prefix(project_root)
                    .ok()
                    .map(crate::analysis::repo_inventory::strict_slash_path);
                let listed_nested = match (&visibility, &rel_res) {
                    (Some(visible), Some(Ok(rel))) => visible.omitted_nested_roots.contains(rel),
                    _ => false,
                };
                if listed_nested || std::fs::symlink_metadata(entry.path().join(".git")).is_ok() {
                    let key = match rel_res {
                        Some(Ok(rel)) | Some(Err(rel)) => rel,
                        None => entry.path().display().to_string(),
                    };
                    omitted_nested.borrow_mut().insert(key);
                    return false;
                }
            }
            true
        });
    for entry in walker {
        let Ok(entry) = entry else {
            omissions.walk_errors = omissions.walk_errors.saturating_add(1);
            continue;
        };
        if entry.depth() == 0 || entry.file_type().is_dir() {
            continue;
        }
        if entry.file_type().is_symlink() {
            omissions.unsafe_or_hardlink_skipped =
                omissions.unsafe_or_hardlink_skipped.saturating_add(1);
            continue;
        }
        let relative = entry.path().strip_prefix(project_root)?;
        let Ok(rel_slash) = crate::analysis::repo_inventory::strict_slash_path(relative) else {
            if !crate::safety::source_context::path_contains_private_discovery_state(entry.path()) {
                omissions.invalid_utf8_files = omissions.invalid_utf8_files.saturating_add(1);
                walk_non_utf8 = walk_non_utf8.saturating_add(1);
            }
            continue;
        };
        if !entry.file_type().is_file() {
            omissions.unsafe_or_hardlink_skipped =
                omissions.unsafe_or_hardlink_skipped.saturating_add(1);
            continue;
        }
        if let Some(ref visible) = visibility {
            if !visible.files.contains(&rel_slash) {
                if let Some(nested_root) = visible.is_under_omitted_nested_root(&rel_slash) {
                    omitted_nested.borrow_mut().insert(nested_root.to_string());
                } else if !crate::safety::source_context::broad_discovery_file_is_safe(entry.path())
                {
                    omissions.unsafe_or_hardlink_skipped =
                        omissions.unsafe_or_hardlink_skipped.saturating_add(1);
                }
                continue;
            }
        }
        if !repository_relative_path_supported(relative) {
            if !crate::safety::source_context::broad_discovery_file_is_safe(entry.path()) {
                omissions.unsafe_or_hardlink_skipped =
                    omissions.unsafe_or_hardlink_skipped.saturating_add(1);
            }
            continue;
        }
        match check_broad_discovery_utf8_source(entry.path()) {
            SourceFileCheck::ValidUtf8 => paths.push(entry.into_path()),
            SourceFileCheck::UnsafeOrHardlink => {
                omissions.unsafe_or_hardlink_skipped =
                    omissions.unsafe_or_hardlink_skipped.saturating_add(1);
            }
            SourceFileCheck::Unreadable => {
                omissions.unreadable_files = omissions.unreadable_files.saturating_add(1);
            }
            SourceFileCheck::InvalidUtf8 => {
                omissions.invalid_utf8_files = omissions.invalid_utf8_files.saturating_add(1);
            }
        }
    }
    if walk_non_utf8 == 0 {
        if let Some(ref visible) = visibility {
            omissions.invalid_utf8_files = omissions
                .invalid_utf8_files
                .saturating_add(visible.invalid_utf8_paths);
        }
    }
    let pruned_private_count = pruned_private.into_inner().len();
    if pruned_private_count > 0 {
        omissions.pruned_private_dirs = omissions
            .pruned_private_dirs
            .saturating_add(pruned_private_count);
    }
    let nested_omitted = omitted_nested.into_inner().len();
    if nested_omitted > 0 {
        omissions.nested_git_repositories_omitted = omissions
            .nested_git_repositories_omitted
            .saturating_add(nested_omitted);
        omissions.walk_errors = omissions.walk_errors.saturating_add(nested_omitted);
    }
    paths.sort();

    let classes = classify_repository_paths(project_root, &paths)?;
    let files = paths
        .into_iter()
        .zip(classes)
        .map(|(path, classification)| RepositorySourceFile {
            path,
            classification,
        })
        .collect();
    Ok(RepositorySourceInventory { files, omissions })
}

/// Production / test / example classification of repository files, the
/// same partition the graph uses: Rust files reached only through
/// `#[cfg(test)]` modules, structurally-test paths (`tests/`, `*_test.go`,
/// `test_*.py`, …) and `examples/` trees. One class per input path, in order.
pub(crate) fn classify_repository_paths(
    project_root: &Path,
    paths: &[PathBuf],
) -> Result<Vec<RepositoryFileClass>> {
    let test_partition = discover_test_sources(project_root, paths)?;
    Ok(paths
        .iter()
        .map(|path| {
            let relative = path.strip_prefix(project_root).unwrap_or(path);
            if test_partition.files.contains(path) || structurally_test_path(relative) {
                RepositoryFileClass::Test
            } else if structurally_example_path(relative) {
                RepositoryFileClass::Example
            } else {
                RepositoryFileClass::Production
            }
        })
        .collect())
}

/// Every regular, non-symlink file under `project_root` that survives the
/// graph's discovery pruning (build output, dependency and cache
/// directories, nested Python environments, VCS internals) and its privacy
/// filter (`selfware.toml`, `.env*`, credential files) — WITHOUT the graph's
/// source-format allowlist, so docs and data count too. Sorted. Binary
/// detection is the caller's concern (nothing here opens a file).
#[cfg(test)]
pub(crate) fn repository_file_walk(project_root: &Path) -> Result<Vec<PathBuf>> {
    Ok(repository_file_walk_impl(project_root, false)?.paths)
}

/// Inventory-oriented repository walk that keeps unsafe or unreadable file
/// candidates so the caller can report incomplete coverage without consuming
/// their bytes. Directory pruning and private-file exclusions remain the same
/// as the ordinary repository walk.
pub fn repository_file_census_walk(project_root: &Path) -> Result<RepositoryCensusWalk> {
    repository_file_walk_impl(project_root, true)
}

fn repository_file_walk_impl(
    project_root: &Path,
    keep_rejected_file_candidates: bool,
) -> Result<RepositoryCensusWalk> {
    let root_metadata = std::fs::symlink_metadata(project_root)?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        anyhow::bail!("repository root must be a real directory");
    }
    let (private_root_refused, root_walk_errors) = classify_root_access(project_root);
    if private_root_refused || root_walk_errors > 0 {
        return Ok(RepositoryCensusWalk {
            paths: Vec::new(),
            walk_errors: root_walk_errors,
            skipped_symlinks: 0,
            symlink_paths: Vec::new(),
            unsafe_private_paths: Vec::new(),
            pruned_private_dirs: Vec::new(),
            omitted_nested_git_roots: Vec::new(),
            private_root_refused,
            git_probe_failed: false,
            gitignore_bypassed_for_ignored_root: false,
            truncated: true,
        });
    }
    let (visibility, git_probe_failed, gitignore_bypassed_for_ignored_root) =
        GitVisibleRepository::for_root(project_root);
    let pruned_private = std::cell::RefCell::new(BTreeSet::new());
    let omitted_nested = std::cell::RefCell::new(
        visibility
            .as_ref()
            .map(|v| v.omitted_nested_roots.clone())
            .unwrap_or_default(),
    );
    let mut paths = Vec::new();
    let mut walk_errors = 0usize;
    let mut skipped_symlinks = 0usize;
    let mut symlink_paths = Vec::new();
    let mut unsafe_private_paths = Vec::new();
    let mut non_utf8_seen = visibility
        .as_ref()
        .is_some_and(|visible| visible.invalid_utf8_paths > 0);
    let mut unsafe_ignored_seen = false;
    let walker = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() > 0 && entry.file_type().is_dir() {
                if crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
                    || is_dot_directory_name(entry.file_name())
                {
                    let is_active_root_gitdir = is_exempt_active_root_gitdir(
                        entry.depth(),
                        visibility.is_some(),
                        entry.file_type(),
                        entry.file_name(),
                    );
                    if !is_active_root_gitdir {
                        if let Ok(rel) = entry.path().strip_prefix(project_root) {
                            match crate::analysis::repo_inventory::strict_slash_path(rel) {
                                Ok(slashed) => {
                                    pruned_private.borrow_mut().insert(slashed);
                                }
                                Err(escaped) => {
                                    pruned_private.borrow_mut().insert(escaped);
                                }
                            }
                        }
                    }
                    return false;
                }
                if !retain_repository_entry(entry) {
                    return false;
                }
                let rel_res = entry
                    .path()
                    .strip_prefix(project_root)
                    .ok()
                    .map(crate::analysis::repo_inventory::strict_slash_path);
                let listed_nested = match (&visibility, &rel_res) {
                    (Some(visible), Some(Ok(rel))) => visible.omitted_nested_roots.contains(rel),
                    _ => false,
                };
                if listed_nested || std::fs::symlink_metadata(entry.path().join(".git")).is_ok() {
                    let key = match rel_res {
                        Some(Ok(rel)) | Some(Err(rel)) => rel,
                        None => entry.path().display().to_string(),
                    };
                    omitted_nested.borrow_mut().insert(key);
                    return false;
                }
                return true;
            }
            if entry.depth() > 0 && !entry.file_type().is_dir() {
                return true;
            }
            retain_repository_entry(entry)
        });
    for entry in walker {
        let Ok(entry) = entry else {
            walk_errors = walk_errors.saturating_add(1);
            continue;
        };
        if entry.depth() == 0 || entry.file_type().is_dir() {
            continue;
        }
        let rel_slash_res = entry
            .path()
            .strip_prefix(project_root)
            .ok()
            .map(crate::analysis::repo_inventory::strict_slash_path);
        if matches!(rel_slash_res, Some(Err(_)))
            && !crate::safety::source_context::path_contains_private_discovery_state(entry.path())
        {
            non_utf8_seen = true;
        }
        let file_name = entry.file_name().to_str().unwrap_or_default();
        if entry.file_type().is_symlink() || !entry.file_type().is_file() {
            let is_non_dot_excluded_build = is_excluded_repository_directory(entry.file_name())
                && !is_dot_directory_name(entry.file_name());
            if !is_non_dot_excluded_build {
                skipped_symlinks = skipped_symlinks.saturating_add(1);
                symlink_paths.push(entry.into_path());
            }
            continue;
        }
        let is_unsafe_file =
            !crate::safety::source_context::broad_discovery_file_is_safe(entry.path());
        if is_unsafe_file {
            unsafe_ignored_seen = true;
        }
        if is_private_repository_file(entry.path(), file_name)
            || crate::safety::source_context::is_private_discovery_dir_name(entry.file_name())
        {
            if is_unsafe_file && keep_rejected_file_candidates {
                unsafe_private_paths.push(entry.into_path());
            }
            continue;
        }
        if let Some(ref visible) = visibility {
            let is_git_visible = match &rel_slash_res {
                Some(Ok(slashed)) => visible.files.contains(slashed),
                Some(Err(_)) => keep_rejected_file_candidates,
                None => false,
            };
            if !is_git_visible {
                if let Some(Ok(ref slashed)) = rel_slash_res {
                    if let Some(nested_root) = visible.is_under_omitted_nested_root(slashed) {
                        omitted_nested.borrow_mut().insert(nested_root.to_string());
                    }
                }
                if !(keep_rejected_file_candidates && is_unsafe_file) {
                    continue;
                }
            }
        }
        if !keep_rejected_file_candidates && is_unsafe_file {
            continue;
        }
        paths.push(entry.into_path());
    }
    paths.sort();
    symlink_paths.sort();
    unsafe_private_paths.sort();
    let pruned_private_dirs: Vec<String> = pruned_private.into_inner().into_iter().collect();
    let omitted_nested_git_roots: Vec<String> = omitted_nested.into_inner().into_iter().collect();
    let truncated = walk_errors > 0
        || skipped_symlinks > 0
        || !pruned_private_dirs.is_empty()
        || !omitted_nested_git_roots.is_empty()
        || git_probe_failed
        || gitignore_bypassed_for_ignored_root
        || non_utf8_seen
        || unsafe_ignored_seen;
    Ok(RepositoryCensusWalk {
        paths,
        walk_errors,
        skipped_symlinks,
        symlink_paths,
        unsafe_private_paths,
        pruned_private_dirs,
        omitted_nested_git_roots,
        private_root_refused: false,
        git_probe_failed,
        gitignore_bypassed_for_ignored_root,
        truncated,
    })
}

/// The `use` paths of a Rust source file, flattened (`use a::{b, c::d}` →
/// `[a, b]`, `[a, c, d]`; a glob keeps its prefix). Top-level `use` items
/// only, each parsed with `syn` on its own — never the whole file, whose
/// nesting depth is untrusted (`AstAnalyzer::top_level_items`); a file that
/// does not parse falls back to the line scan the graph uses. The same
/// extraction as the graph's `DependsOn` edges.
pub(crate) fn rust_use_paths(content: &str) -> Vec<Vec<String>> {
    let parser = AstAnalyzer::new();
    rust_use_paths_with_parser(content, &parser)
}

fn rust_use_paths_with_parser(content: &str, parser: &AstAnalyzer) -> Vec<Vec<String>> {
    let Ok(uses) = parser.top_level_items::<syn::ItemUse>(content, "use_declaration") else {
        return fallback_imports(content);
    };
    if uses.is_empty() {
        return fallback_imports(content);
    }
    let mut imports = Vec::new();
    for item_use in uses {
        flatten_use_tree(&item_use.tree, Vec::new(), &mut imports);
    }
    imports
}

/// Whether a `src/`-relative path belongs to one of selfware's tooling
/// modules (presentation, operations, scaffolding — DEBLOAT_STATE.md) rather
/// than product logic. `relative` is repository-relative (`src/ui/x.rs`).
pub(crate) fn is_tooling_module_path(relative: &Path) -> bool {
    let module = relative
        .components()
        .nth(1)
        .and_then(|c| c.as_os_str().to_str())
        .map(|m| m.strip_suffix(".rs").unwrap_or(m));
    matches!(
        module,
        Some("bench_harness")
            | Some("vlm_bench")
            | Some("swl")
            | Some("ui")
            | Some("computer")
            | Some("testing")
            | Some("observability")
            | Some("devops")
            | Some("doctor")
            | Some("llm_doctor")
            | Some("bin")
            | Some("resource")
            | Some("input")
            | Some("output")
            | Some("supervision")
            | Some("self_healing")
            | Some("mcp")
            | Some("lsp")
            | Some("consolidation")
            | Some("templates")
            | Some("interview")
    )
}

/// Validate a repository-relative document name without opening it. Existing
/// files are additionally checked for regular-file, UTF-8, and symlink safety
/// by the IDE snapshot path.
pub(crate) fn repository_relative_path_supported(path: &Path) -> bool {
    let components = path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(value) => Some(value),
            _ => None,
        })
        .collect::<Vec<_>>();
    if components.is_empty()
        || components
            .iter()
            .take(components.len().saturating_sub(1))
            .any(|component| {
                is_excluded_repository_directory(component) || is_dot_directory_name(component)
            })
    {
        return false;
    }

    let file_name = components
        .last()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if is_private_repository_file(path, file_name) {
        return false;
    }
    is_graph_source(path)
}

/// Prune generated, dependency, private tool-state, and Python-environment
/// directories before descent. Generated/dependency directories remain valid
/// explicit roots, but private agent/VCS state is never a broad-discovery root;
/// callers that need one exact private file must use an explicit checked read.
pub(crate) fn retain_repository_entry(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 {
        return !crate::safety::source_context::discovery_root_is_private(entry.path());
    }
    if entry.file_type().is_file()
        && !crate::safety::source_context::broad_discovery_file_is_safe(entry.path())
    {
        return false;
    }
    !entry.file_type().is_dir()
        || (!is_excluded_repository_directory(entry.file_name())
            && !is_dot_directory_name(entry.file_name())
            && !entry.path().join("pyvenv.cfg").is_file())
}

/// One no-follow descriptor: reopening the path can observe a hard-link swap.
pub(crate) fn read_broad_discovery_utf8(path: &Path) -> std::io::Result<String> {
    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "private discovery state",
        ));
    }
    let mut file = crate::safety::source_context::open_broad_discovery_regular(path)?;
    let mut buf = String::new();
    std::io::Read::read_to_string(&mut file, &mut buf)?;
    Ok(buf)
}

/// Files that Git considers visible (tracked or untracked-and-not-ignored),
/// alongside any omitted nested repositories/gitlinks. Outside a Git work tree
/// callers fall back to the normal repository exclusion policy.
struct GitVisibleRepository {
    files: HashSet<String>,
    invalid_utf8_paths: usize,
    omitted_nested_roots: BTreeSet<String>,
}

fn extract_check_ignore_pattern(rule_meta: &str) -> Option<&str> {
    let bytes = rule_meta.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b':' {
            let rest = &rule_meta[idx + 1..];
            let digit_len = rest.bytes().take_while(|c| c.is_ascii_digit()).count();
            if digit_len > 0 && rest.as_bytes().get(digit_len) == Some(&b':') {
                return Some(&rest[digit_len + 1..]);
            }
        }
    }
    None
}

fn is_blanket_wildcard_gitignore_pattern(pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.starts_with('!') {
        return true;
    }
    let core = trimmed.trim_matches('/');
    core.is_empty() || core.chars().all(|ch| matches!(ch, '*' | '?' | '/'))
}

fn resolve_enclosing_git_worktree_root(canon_root: &Path) -> Option<PathBuf> {
    use crate::safety::git_exec::{GitScope, SanitizedGitExt};

    if let Some(ancestor) = canon_root
        .ancestors()
        .skip(1)
        .find(|ancestor| std::fs::symlink_metadata(ancestor.join(".git")).is_ok())
    {
        return Some(ancestor.to_path_buf());
    }
    let output = std::process::Command::new("git")
        .sanitized_git(canon_root, GitScope::Internal)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(canon_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let toplevel = String::from_utf8(output.stdout).ok()?;
    let canon_top = Path::new(toplevel.trim()).canonicalize().ok()?;
    (canon_top != canon_root && canon_root.starts_with(&canon_top)).then_some(canon_top)
}

fn root_is_explicit_gitignored_subdir(root: &Path) -> bool {
    use crate::safety::git_exec::{GitScope, SanitizedGitExt};

    if std::fs::symlink_metadata(root.join(".git")).is_ok() {
        return false;
    }
    let Ok(canon_root) = root.canonicalize() else {
        return false;
    };
    if std::fs::symlink_metadata(canon_root.join(".git")).is_ok() {
        return false;
    }
    let Some(worktree_root) = resolve_enclosing_git_worktree_root(&canon_root) else {
        return false;
    };
    match crate::analysis::repo_inventory::probe_git_visible_files_detailed(&worktree_root) {
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible {
            files,
            invalid_utf8_paths,
            omitted_nested_roots,
        } if files.is_empty()
            && invalid_utf8_paths.is_empty()
            && omitted_nested_roots.is_empty() =>
        {
            return false;
        }
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::NotAGitRepository
        | crate::analysis::repo_inventory::GitVisibleDetailedProbe::GitCommandFailed(_) => {
            return false;
        }
        crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible { .. } => {}
    }

    let Ok(rel) = canon_root.strip_prefix(&worktree_root) else {
        return false;
    };
    let Ok(rel_slash) = crate::analysis::repo_inventory::strict_slash_path(rel) else {
        return false;
    };
    if rel_slash.is_empty() {
        return false;
    }
    let target_arg = format!("{rel_slash}/");
    let probe_alpha_dir = "selfware_gitignore_probe_9f3a7c1e_dir/";
    let probe_under_dir = "__selfware_gitignore_probe_9f3a7c1e_dir__/";
    let probe_root_file = "selfware_gitignore_probe_9f3a7c1e_file";
    let parent_sibling_probe = rel_slash
        .rsplit_once('/')
        .map(|(parent, _)| format!("{parent}/selfware_gitignore_probe_9f3a7c1e_dir/"));

    let mut cmd = std::process::Command::new("git");
    cmd.sanitized_git(&worktree_root, GitScope::Internal)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args([
            "-c",
            "core.quotepath=off",
            "check-ignore",
            "-v",
            "--no-index",
            target_arg.as_str(),
            probe_alpha_dir,
            probe_under_dir,
            probe_root_file,
        ]);
    if let Some(ref sib) = parent_sibling_probe {
        cmd.arg(sib.as_str());
    }
    let Ok(output) = cmd.current_dir(&worktree_root).output() else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return false;
    };

    let mut matched_target_with_specific_rule = false;
    for line in stdout.lines().filter(|line| !line.is_empty()) {
        let Some((rule_meta, matched_path)) = line.split_once('\t') else {
            return false;
        };
        if matched_path != target_arg {
            return false;
        }
        let Some(pattern) = extract_check_ignore_pattern(rule_meta) else {
            return false;
        };
        if is_blanket_wildcard_gitignore_pattern(pattern) {
            return false;
        }
        matched_target_with_specific_rule = true;
    }
    matched_target_with_specific_rule
}

impl GitVisibleRepository {
    fn for_root(root: &Path) -> (Option<Self>, bool, bool) {
        let (files, invalid_utf8_paths, omitted_nested_roots) =
            match crate::analysis::repo_inventory::probe_git_visible_files_detailed(root) {
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible {
                    files,
                    invalid_utf8_paths,
                    omitted_nested_roots,
                } => (
                    files,
                    invalid_utf8_paths.len(),
                    omitted_nested_roots.into_iter().collect::<BTreeSet<_>>(),
                ),
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::NotAGitRepository => {
                    return (None, false, false)
                }
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::GitCommandFailed(
                    reason,
                ) => {
                    tracing::warn!(
                        root = %root.display(),
                        reason = %reason,
                        "git ls-files failed; falling back to repository exclusion policy without .gitignore filtering"
                    );
                    return (None, true, false);
                }
            };
        if files.is_empty()
            && invalid_utf8_paths == 0
            && omitted_nested_roots.is_empty()
            && root_is_explicit_gitignored_subdir(root)
        {
            return (None, false, true);
        }
        (
            Some(Self {
                files,
                invalid_utf8_paths,
                omitted_nested_roots,
            }),
            false,
            false,
        )
    }

    fn is_under_omitted_nested_root(&self, rel_slash: &str) -> Option<&str> {
        self.omitted_nested_roots
            .iter()
            .find(|prefix| {
                rel_slash == prefix.as_str()
                    || rel_slash
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .map(String::as_str)
    }
}

pub(crate) fn is_excluded_repository_directory(name: &std::ffi::OsStr) -> bool {
    if crate::safety::source_context::is_private_discovery_dir_name(name) {
        return true;
    }
    let name = name.to_str().unwrap_or_default();
    // Cargo-style build output under any name (`target`, `sw_auto_target`,
    // `.fingerprint`): measured 2026-08-29, the evolve graph's single largest
    // node was a 70K-token aws-lc-sys fingerprint JSON — pure noise.
    if name.ends_with("_target") || name == ".fingerprint" {
        return true;
    }
    matches!(
        name,
        ".worktrees"
            // NOTE: `scratchpad` is deliberately NOT excluded here — the
            // sw_auto self-evolution workspace lives there and the graph
            // must model it (test: keeps_real_source_dirs). The duplicate
            // noise the 780k review flagged is a PACK-RENDER concern, not
            // an inventory one; agent file-discovery does filter it
            // (tools::introspect).
            | "target"
            | "node_modules"
            | "vendor"
            | "dist"
            | "build"
            | "out"
            | "coverage"
            | "artifacts"
            | "__pycache__"
            | ".next"
            | ".nuxt"
            | ".svelte-kit"
            | ".turbo"
            | ".cache"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".venv"
            | "venv"
            | ".ssh"
            | ".aws"
            | ".gnupg"
    )
}

fn is_private_repository_file(path: &Path, file_name: &str) -> bool {
    if file_name == "codegraph.json"
        || file_name == "selfware.toml"
        || file_name == ".env"
        || file_name.starts_with(".env.")
        || matches!(
            file_name,
            ".npmrc" | ".pypirc" | ".netrc" | ".authinfo" | "package-lock.json" | "composer.lock"
        )
    {
        return true;
    }

    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "toml" | "yaml" | "yml" | "json" | "jsonc"
    ) && matches!(
        stem.as_str(),
        "secret" | "secrets" | "credential" | "credentials" | "auth" | "tokens"
    )
}

enum SourceFileCheck {
    ValidUtf8,
    UnsafeOrHardlink,
    Unreadable,
    InvalidUtf8,
}

fn is_broad_discovery_safety_refusal(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    if err.raw_os_error() == Some(libc::ELOOP) {
        return true;
    }
    err.kind() == std::io::ErrorKind::PermissionDenied && err.raw_os_error().is_none()
}

fn check_broad_discovery_utf8_source(path: &Path) -> SourceFileCheck {
    use std::io::Read;

    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        return SourceFileCheck::UnsafeOrHardlink;
    }
    let mut file = match crate::safety::source_context::open_broad_discovery_regular(path) {
        Ok(file) => file,
        Err(err) if is_broad_discovery_safety_refusal(&err) => {
            return SourceFileCheck::UnsafeOrHardlink;
        }
        Err(_) => return SourceFileCheck::Unreadable,
    };
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        SourceFileCheck::Unreadable
    } else if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        SourceFileCheck::InvalidUtf8
    } else {
        SourceFileCheck::ValidUtf8
    }
}

fn structurally_test_path(relative: &Path) -> bool {
    let components = relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(value) => value.to_str(),
            _ => None,
        })
        .collect::<Vec<_>>();
    components.first().is_some_and(|component| {
        matches!(*component, "tests" | "system_tests" | "benches" | "fuzz")
    }) || components
        .iter()
        .take(components.len().saturating_sub(1))
        .any(|component| matches!(*component, "test" | "tests" | "__tests__"))
        || extracted_test_name(relative)
}

fn structurally_example_path(relative: &Path) -> bool {
    relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::Normal(value) if value == "examples"
        )
    })
}

struct TestSourcePartition {
    files: HashSet<PathBuf>,
    owners: HashMap<PathBuf, PathBuf>,
}

/// Largest Rust source the test partition reads and parses. The repository
/// inventory's size rule (`MAX_TEXT_BYTES`) is this value, so a file the
/// inventory reports as "over N MB" and never opens is never opened here
/// either: the read and the `syn` tree both grow with the file (about 130
/// bytes of memory per byte of source), and every `.rs` file in the
/// checkout went through this loop with no limit at all.
pub(crate) const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

fn discover_test_sources(src_root: &Path, source_files: &[PathBuf]) -> Result<TestSourcePartition> {
    let source_set: HashSet<PathBuf> = source_files.iter().cloned().collect();
    let mut test_only: HashSet<PathBuf> = source_files
        .iter()
        .filter(|path| extracted_test_name(path))
        .cloned()
        .collect();
    let mut module_edges: Vec<(PathBuf, PathBuf, bool)> = Vec::new();
    let parser = AstAnalyzer::new();

    for source in source_files {
        if !is_rust_source(source) {
            continue;
        }
        // An unreadable, non-UTF-8, or oversized source contributes no module
        // edges; it must not fail the whole partition — the repository
        // inventory names such files instead (review 2026-09-27, F3).
        let Ok(content) = crate::safety::source_context::open_broad_discovery_regular(source)
            .and_then(|mut file| {
                use std::io::Read;

                if !file.metadata().is_ok_and(|m| m.len() <= MAX_SOURCE_BYTES) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "source exceeds MAX_SOURCE_BYTES",
                    ));
                }
                let mut content = String::new();
                file.read_to_string(&mut content)?;
                Ok(content)
            })
        else {
            continue;
        };
        // Only the top-level `mod name;` items reach `syn`, one at a time:
        // `syn::parse_file` on the whole file recurses once per nesting
        // level, and one deeply nested file in the repository aborted the
        // whole review with a stack overflow (`AstAnalyzer::top_level_items`).
        let Ok(modules) = parser.top_level_items::<syn::ItemMod>(&content, "mod_item") else {
            continue;
        };
        collect_external_modules(source, &modules, &source_set, &mut module_edges);
    }

    for (_, target, requires_test) in &module_edges {
        if *requires_test {
            test_only.insert(target.clone());
        }
    }

    let mut changed = true;
    while changed {
        changed = false;
        for (parent, target, _) in &module_edges {
            if test_only.contains(parent) && test_only.insert(target.clone()) {
                changed = true;
            }
        }
    }

    test_only.retain(|path| path.starts_with(src_root) && source_set.contains(path));
    let owners = module_edges
        .into_iter()
        .filter(|(_, target, _)| test_only.contains(target))
        .map(|(owner, target, _)| (target, owner))
        .collect();
    Ok(TestSourcePartition {
        files: test_only,
        owners,
    })
}

fn extracted_test_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    name.ends_with("_test.rs")
        || name.ends_with("_tests.rs")
        || name.contains(".test.")
        || name.contains(".spec.")
        || (extension == "py" && (name.starts_with("test_") || name.ends_with("_test.py")))
        || (extension == "go" && name.ends_with("_test.go"))
        || (extension == "rb" && name.ends_with("_spec.rb"))
}

fn collect_external_modules(
    source: &Path,
    modules: &[syn::ItemMod],
    source_files: &HashSet<PathBuf>,
    output: &mut Vec<(PathBuf, PathBuf, bool)>,
) {
    for module in modules {
        if module.content.is_some() {
            continue;
        }

        let requires_test = cfg_attributes_require_test(&module.attrs);
        for target in external_module_candidates(source, module) {
            if source_files.contains(&target) {
                output.push((source.to_path_buf(), target, requires_test));
            }
        }
    }
}

fn external_module_candidates(source: &Path, module: &syn::ItemMod) -> Vec<PathBuf> {
    let source_dir = source.parent().unwrap_or_else(|| Path::new(""));
    if let Some(path) = module.attrs.iter().find_map(path_attribute) {
        return vec![source_dir.join(path)];
    }

    let file_name = source.file_name().and_then(|name| name.to_str());
    let module_dir = if matches!(file_name, Some("lib.rs" | "main.rs" | "mod.rs")) {
        source_dir.to_path_buf()
    } else {
        source_dir.join(source.file_stem().unwrap_or_default())
    };
    let name = module.ident.to_string();
    vec![
        module_dir.join(format!("{name}.rs")),
        module_dir.join(name).join("mod.rs"),
    ]
}

fn path_attribute(attribute: &syn::Attribute) -> Option<PathBuf> {
    if !attribute.path().is_ident("path") {
        return None;
    }
    let syn::Meta::NameValue(value) = &attribute.meta else {
        return None;
    };
    let syn::Expr::Lit(expression) = &value.value else {
        return None;
    };
    let syn::Lit::Str(path) = &expression.lit else {
        return None;
    };
    Some(PathBuf::from(path.value()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceSet {
    Code,
    Test,
    Example,
    Tooling,
}

fn file_node_id(relative: &Path, source_set: SourceSet) -> String {
    let mut parts = relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    if let Some(last) = parts.last_mut() {
        if last.ends_with(".rs") {
            *last = last.strip_suffix(".rs").unwrap_or(last).to_string();
        }
    }

    match source_set {
        SourceSet::Code => {
            if parts.first().is_some_and(|part| part == "src") {
                parts.remove(0);
            }
            if parts.first().is_some_and(|part| part == "bin") {
                parts.remove(0);
                return format!("bin::{}", normalized_module_parts(parts).join("::"));
            }
            if parts.as_slice() == ["lib"] {
                return "crate".to_string();
            }
            format!("crate::{}", normalized_module_parts(parts).join("::"))
        }
        SourceSet::Test => {
            if parts
                .first()
                .is_some_and(|part| matches!(part.as_str(), "tests" | "src"))
            {
                parts.remove(0);
            }
            format!("test::{}", normalized_module_parts(parts).join("::"))
        }
        SourceSet::Example => {
            if parts.first().is_some_and(|part| part == "examples") {
                parts.remove(0);
            }
            format!("example::{}", normalized_module_parts(parts).join("::"))
        }
        SourceSet::Tooling => {
            format!("tool::{}", normalized_module_parts(parts).join("::"))
        }
    }
}

fn normalized_module_parts(mut parts: Vec<String>) -> Vec<String> {
    if parts.last().is_some_and(|part| part == "mod") {
        parts.pop();
    }
    if parts.is_empty() {
        parts.push("root".to_string());
    }
    parts
}

const REPOSITORY_STRUCTURE_ID: &str = "structure::repository";

fn add_repository_hierarchy(nodes: &mut Vec<Node>, project_root: &Path) -> Vec<Edge> {
    let files = nodes
        .iter()
        .filter_map(|node| {
            let path = Path::new(node.path.as_deref()?);
            let relative = path
                .strip_prefix(project_root)
                .unwrap_or(path)
                .to_path_buf();
            Some((node.id.clone(), relative))
        })
        .collect::<Vec<_>>();
    if files.is_empty() {
        return Vec::new();
    }

    let mut directories = BTreeSet::new();
    for (_, relative) in &files {
        let Some(parent) = relative.parent() else {
            continue;
        };
        let mut current = PathBuf::new();
        for component in parent.components() {
            if let std::path::Component::Normal(component) = component {
                current.push(component);
                directories.insert(current.clone());
            }
        }
    }

    nodes.push(Node::structure(REPOSITORY_STRUCTURE_ID));
    nodes.extend(
        directories
            .iter()
            .map(|directory| Node::structure(&directory_structure_id(directory))),
    );

    let mut edges = Vec::new();
    for directory in &directories {
        let parent = directory
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(directory_structure_id)
            .unwrap_or_else(|| REPOSITORY_STRUCTURE_ID.to_string());
        edges.push(Edge {
            from: parent,
            to: directory_structure_id(directory),
            edge_type: EdgeType::Contains,
        });
    }
    for (node_id, relative) in files {
        let parent = relative
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(directory_structure_id)
            .unwrap_or_else(|| REPOSITORY_STRUCTURE_ID.to_string());
        edges.push(Edge {
            from: parent,
            to: node_id,
            edge_type: EdgeType::Contains,
        });
    }
    edges
}

fn directory_structure_id(path: &Path) -> String {
    let suffix = path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(component) => {
                Some(component.to_string_lossy().replace("::", "%3A%3A"))
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("::");
    format!("structure::directory::{suffix}")
}

fn containment_edges(node_ids: &HashSet<String>) -> Vec<Edge> {
    let mut edges = Vec::new();
    for id in node_ids {
        let parent = parent_node_id(id, node_ids);
        if let Some(parent) = parent {
            edges.push(Edge {
                from: parent,
                to: id.clone(),
                edge_type: EdgeType::Contains,
            });
        }
    }
    edges
}

fn parent_node_id(id: &str, node_ids: &HashSet<String>) -> Option<String> {
    let mut parts = id.split("::").collect::<Vec<_>>();
    while parts.len() > 1 {
        parts.pop();
        let candidate = parts.join("::");
        if node_ids.contains(&candidate) {
            return Some(candidate);
        }
        if let Some(stripped) = candidate.strip_prefix("test::") {
            let crate_candidate = format!("crate::{}", stripped);
            if node_ids.contains(&crate_candidate) {
                return Some(crate_candidate);
            }
        }
    }
    (id.starts_with("crate::") && id != "crate" && node_ids.contains("crate"))
        .then(|| "crate".to_string())
}

fn imported_modules_from_content(
    content: &str,
    current_id: &str,
    parser: &AstAnalyzer,
) -> Vec<Vec<String>> {
    rust_use_paths_with_parser(content, parser)
        .into_iter()
        .filter_map(|parts| normalize_import(parts, current_id))
        .collect()
}

fn flatten_use_tree(tree: &syn::UseTree, prefix: Vec<String>, output: &mut Vec<Vec<String>>) {
    match tree {
        syn::UseTree::Path(path) => {
            let mut next = prefix;
            next.push(path.ident.to_string());
            flatten_use_tree(&path.tree, next, output);
        }
        syn::UseTree::Name(name) => {
            let mut complete = prefix;
            complete.push(name.ident.to_string());
            output.push(complete);
        }
        syn::UseTree::Rename(rename) => {
            let mut complete = prefix;
            complete.push(rename.ident.to_string());
            output.push(complete);
        }
        syn::UseTree::Glob(_) => output.push(prefix),
        syn::UseTree::Group(group) => {
            for item in &group.items {
                flatten_use_tree(item, prefix.clone(), output);
            }
        }
    }
}

fn normalize_import(mut parts: Vec<String>, current_id: &str) -> Option<Vec<String>> {
    let first = parts.first()?.as_str();
    match first {
        "crate" | "selfware" => {
            parts.remove(0);
            let mut normalized = vec!["crate".to_string()];
            normalized.extend(parts);
            Some(normalized)
        }
        "self" => {
            parts.remove(0);
            let mut normalized = current_id
                .split("::")
                .map(str::to_string)
                .collect::<Vec<_>>();
            normalized.extend(parts);
            Some(normalized)
        }
        "super" => {
            let mut normalized = current_id
                .split("::")
                .map(str::to_string)
                .collect::<Vec<_>>();
            while parts.first().is_some_and(|part| part == "super") {
                parts.remove(0);
                normalized.pop();
            }
            normalized.extend(parts);
            Some(normalized)
        }
        _ => None,
    }
}

fn fallback_imports(content: &str) -> Vec<Vec<String>> {
    content
        .lines()
        .filter_map(|line| {
            let import = line
                .trim_start()
                .strip_prefix("use ")
                .or_else(|| line.trim_start().strip_prefix("pub use "))?;
            let path = import.split([';', '{']).next()?.trim();
            Some(path.split("::").map(str::to_string).collect())
        })
        .collect()
}

/// The longest prefix of a use path that is a node id. Built left to
/// right and cut off at `longest_id` (the longest id in `node_ids`): the
/// path comes from an untrusted source line that may be megabytes long,
/// and re-joining the remaining path per segment was quadratic in it.
fn resolve_import(
    parts: &[String],
    node_ids: &HashSet<String>,
    longest_id: usize,
) -> Option<String> {
    let mut prefix = String::new();
    let mut longest_match = None;
    for (n, part) in parts.iter().enumerate() {
        if n > 0 {
            prefix.push_str("::");
        }
        prefix.push_str(part);
        if prefix.len() > longest_id {
            break;
        }
        if node_ids.contains(&prefix) {
            longest_match = Some(prefix.clone());
        }
    }
    longest_match
}

fn populate_metrics_with_content(
    node: &mut Node,
    path: &Path,
    content: &str,
    partitioner: &AstAnalyzer,
) -> Result<()> {
    node.lines = content.lines().count();
    // Real tokenizer (HF model-matched → tiktoken cl100k_base), cached per
    // content hash, instead of the bytes/4 heuristic — precise context sizes.
    node.tokens = crate::token_count::estimate_content_tokens(content);
    node.files = 1;
    let ranges = if is_rust_source(path) {
        partitioner.cfg_test_body_ranges(content)?
    } else {
        Vec::new()
    };
    node.inline_test_ranges = ranges.len();
    node.inline_test_lines = ranges
        .iter()
        .map(|(start, end)| end.saturating_sub(*start) + 1)
        .sum();
    node.inline_test_tokens = ranges
        .iter()
        .map(|(start, end)| {
            let text: String = content
                .split_inclusive('\n')
                .enumerate()
                .filter(|(index, _)| {
                    let line = index + 1;
                    line >= *start && line <= *end
                })
                .map(|(_, line)| line)
                .collect();
            crate::token_count::estimate_content_tokens(&text)
        })
        .sum();
    Ok(())
}

fn is_rust_source(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "rs")
}

/// Implementation-source classes admitted to the Code layer (and therefore to
/// the code token tiers). Data, config, markup, shell scripts, and vendored
/// files stay Auxiliary even under `src`.
fn is_production_source_class(file_class: &str) -> bool {
    matches!(
        file_class,
        "rust_source" | "python_source" | "javascript_source" | "typescript_source" | "go_source"
    )
}

/// Fine-grained content classification for a repository file, used both to keep
/// non-source content out of the code token tiers and to drive graph
/// perspectives.
fn classify_file(relative: &Path) -> &'static str {
    let p = relative.to_string_lossy().replace('\\', "/");
    if p.contains("vendor/")
        || p.contains("node_modules/")
        || p.starts_with("vscode-selfware")
        || p.starts_with("zed-extension")
    {
        return "vendored";
    }
    let ext = relative
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust_source",
        "py" | "pyw" => "python_source",
        "js" | "mjs" | "cjs" | "jsx" => "javascript_source",
        "ts" | "tsx" => "typescript_source",
        "go" => "go_source",
        "json" | "jsonl" | "ndjson" | "csv" | "tsv" | "parquet" => "data",
        "toml" | "yaml" | "yml" | "lock" | "cfg" | "ini" | "conf" | "editorconfig" => "config",
        "sh" | "bash" | "zsh" | "ps1" | "rb" | "pl" => "script",
        "html" | "htm" | "css" | "scss" | "sass" | "md" | "markdown" | "txt" | "svg" | "rst" => {
            "markup"
        }
        _ => {
            if p.contains("results/") || p.contains("fixtures/") || p.contains("snapshots/") {
                "data"
            } else {
                "other"
            }
        }
    }
}

fn is_graph_source(path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "Makefile"
                    | "Dockerfile"
                    | "Jenkinsfile"
                    | "Procfile"
                    | ".gitignore"
                    | ".dockerignore"
                    | ".prettierrc"
            )
        })
    {
        return true;
    }
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "rs" | "js"
                    | "jsx"
                    | "mjs"
                    | "cjs"
                    | "ts"
                    | "tsx"
                    | "html"
                    | "css"
                    | "scss"
                    | "less"
                    | "vue"
                    | "svelte"
                    | "py"
                    | "pyw"
                    | "go"
                    | "java"
                    | "kt"
                    | "kts"
                    | "c"
                    | "h"
                    | "cc"
                    | "cpp"
                    | "cxx"
                    | "hpp"
                    | "hh"
                    | "cs"
                    | "rb"
                    | "php"
                    | "swift"
                    | "sh"
                    | "bash"
                    | "zsh"
                    | "sql"
                    | "proto"
                    | "graphql"
                    | "gql"
                    | "lua"
                    | "swl"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "json"
                    | "jsonc"
                    | "xml"
            )
        })
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn edge_type_order(edge_type: &EdgeType) -> u8 {
    match edge_type {
        EdgeType::Contains => 0,
        EdgeType::DependsOn => 1,
        EdgeType::Influences => 2,
        EdgeType::Feedback => 3,
        EdgeType::ContextIncluded => 4,
        EdgeType::DuplicateOf => 5,
        EdgeType::SimilarTo => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_repository_paths, is_excluded_repository_directory, repository_file_walk,
        rust_use_paths, RepositoryFileClass,
    };
    use std::ffi::OsStr;

    /// Valid Rust whose nesting overflowed a 2 MiB stack through
    /// `syn::parse_file`; the expression and the `use` path each recurse
    /// once per level in `syn`.
    fn deeply_nested_source() -> String {
        format!(
            "use a::b;\npub fn answer() -> i32 {{ {}42{} }}\nuse {};\n#[cfg(test)]\nmod tests;\n",
            "(".repeat(20_000),
            ")".repeat(20_000),
            vec!["c"; 20_000].join("::")
        )
    }

    #[test]
    fn deeply_nested_file_keeps_its_other_use_paths() {
        assert_eq!(
            rust_use_paths(&deeply_nested_source()),
            vec![vec!["a".to_string(), "b".to_string()]]
        );
    }

    #[test]
    fn deeply_nested_file_keeps_its_external_test_module() {
        let project = tempfile::tempdir().unwrap();
        let src = project.path().join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("lib.rs"), deeply_nested_source()).unwrap();
        std::fs::write(src.join("tests.rs"), "#[test]\nfn smoke() {}\n").unwrap();
        let paths = vec![src.join("lib.rs"), src.join("tests.rs")];
        assert_eq!(
            classify_repository_paths(project.path(), &paths).unwrap(),
            vec![RepositoryFileClass::Production, RepositoryFileClass::Test]
        );
    }

    #[test]
    fn excludes_cargo_style_build_dirs_under_any_name() {
        // 2026-08-29: the evolve graph's largest node was a 70K-token
        // aws-lc-sys fingerprint JSON under `scratchpad/sw_auto_target`.
        for dir in ["target", "sw_auto_target", "my_target", ".fingerprint"] {
            assert!(
                is_excluded_repository_directory(OsStr::new(dir)),
                "{dir} must be excluded"
            );
        }
    }

    #[test]
    fn excludes_private_ai_tool_state_directories() {
        for dir in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
            assert!(
                is_excluded_repository_directory(OsStr::new(dir)),
                "{dir} must be excluded"
            );
        }
        assert!(
            is_excluded_repository_directory(OsStr::new(".CLAUDE")),
            "case-insensitive filesystems must not bypass private-state pruning"
        );
    }

    #[test]
    fn keeps_real_source_dirs() {
        for dir in ["src", "scratchpad", "tests", "targetted", "target_utils"] {
            assert!(
                !is_excluded_repository_directory(OsStr::new(dir)),
                "{dir} must stay indexed"
            );
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn shared_repository_walk_omits_multiply_linked_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("project");
        std::fs::create_dir_all(root.join("src")).expect("create source directory");
        let visible = root.join("src/visible.rs");
        std::fs::write(&visible, "pub fn visible() {}\n").expect("write visible source");

        let private_dir = root.join(".codex");
        std::fs::create_dir(&private_dir).expect("create private directory");
        let private = private_dir.join("private.rs");
        std::fs::write(&private, "pub fn private_state() {}\n").expect("write private source");
        let public_alias = root.join("src/public-looking.rs");
        std::fs::hard_link(&private, &public_alias).expect("create hard link");

        let paths = repository_file_walk(&root).expect("walk repository");
        assert!(paths.contains(&visible), "{paths:?}");
        assert!(!paths.contains(&private), "{paths:?}");
        assert!(!paths.contains(&public_alias), "{paths:?}");
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn broad_read_skips_private_and_multiply_linked_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let original = temp.path().join("original.rs");
        std::fs::write(&original, "pub fn visible() {}\n").expect("write source");
        assert!(super::read_broad_discovery_utf8(&original).is_ok());

        let alias = temp.path().join("alias.rs");
        std::fs::hard_link(&original, &alias).expect("create hard link");
        assert!(super::read_broad_discovery_utf8(&original).is_err());
        assert!(super::read_broad_discovery_utf8(&alias).is_err());

        let private = temp.path().join(".git/config");
        std::fs::create_dir_all(private.parent().unwrap()).expect("create .git");
        std::fs::write(&private, "secret").expect("write private file");
        assert!(super::read_broad_discovery_utf8(&private).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn census_and_source_inventory_count_walk_errors_private_roots_and_file_omissions() {
        use std::os::unix::fs::PermissionsExt;

        let outer = tempfile::tempdir().unwrap();
        let private_root = outer.path().join(".qwen/project");
        std::fs::create_dir_all(private_root.join("src")).unwrap();
        std::fs::write(private_root.join("src/lib.rs"), "pub fn secret() {}\n").unwrap();

        let private_census = super::repository_file_census_walk(&private_root).unwrap();
        assert!(private_census.paths.is_empty());
        assert!(private_census.private_root_refused);
        assert_eq!(private_census.walk_errors, 0);

        let private_inv = super::repository_source_inventory_with_omissions(&private_root).unwrap();
        assert!(private_inv.files.is_empty());
        assert!(private_inv.omissions.private_root_refused);

        let proj = tempfile::tempdir().unwrap();
        let root = proj.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/ok.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(root.join("src/bad_utf8.rs"), [b'/', b'/', 0xFF, b'\n']).unwrap();

        let outside = tempfile::tempdir().unwrap();
        let out_rs = outside.path().join("out.rs");
        std::fs::write(&out_rs, "pub fn out() {}\n").unwrap();
        std::fs::hard_link(&out_rs, root.join("src/hardlinked.rs")).unwrap();

        let locked_dir = root.join("src/locked_dir");
        std::fs::create_dir_all(&locked_dir).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let dir_locked = std::fs::read_dir(&locked_dir).is_err();

        let census = super::repository_file_census_walk(root).unwrap();
        let src_inv = super::repository_source_inventory_with_omissions(root).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!census.private_root_refused);
        if dir_locked {
            assert!(census.walk_errors >= 1);
            assert!(src_inv.omissions.walk_errors >= 1);
        }
        assert_eq!(src_inv.omissions.unsafe_or_hardlink_skipped, 1);
        assert_eq!(src_inv.omissions.invalid_utf8_files, 1);
    }

    #[test]
    fn git_command_failure_marks_scan_omissions_while_non_git_root_stays_clean() {
        let plain = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(plain.path().join("src")).unwrap();
        std::fs::write(plain.path().join("src/lib.rs"), "pub fn clean() {}\n").unwrap();

        let plain_inv = super::repository_source_inventory_with_omissions(plain.path()).unwrap();
        assert!(!plain_inv.omissions.git_probe_failed);
        assert!(!plain_inv.omissions.has_omissions());
        let plain_graph = super::GraphBuilder::new(plain.path().join("src"))
            .scan_src()
            .unwrap();
        assert!(!super::graph_scan_omissions(&plain_graph).has_omissions());

        let corrupt = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(corrupt.path().join("src")).unwrap();
        std::fs::write(corrupt.path().join("src/lib.rs"), "pub fn dirty() {}\n").unwrap();
        std::fs::write(
            corrupt.path().join(".git"),
            "gitdir: /nonexistent/corrupt_gitdir_path\n",
        )
        .unwrap();

        if matches!(
            crate::analysis::repo_inventory::probe_git_visible_files(corrupt.path()),
            crate::analysis::repo_inventory::GitVisibleProbe::GitCommandFailed(_)
        ) {
            let corrupt_inv =
                super::repository_source_inventory_with_omissions(corrupt.path()).unwrap();
            assert!(corrupt_inv.omissions.git_probe_failed);
            assert!(corrupt_inv.omissions.has_omissions());
            let corrupt_graph = super::GraphBuilder::new(corrupt.path().join("src"))
                .scan_src()
                .unwrap();
            let persisted = super::graph_scan_omissions(&corrupt_graph);
            assert!(persisted.git_probe_failed);
            assert!(persisted.has_omissions());
        }
    }

    #[test]
    fn all_gitignored_work_tree_returns_zero_sources_without_omissions() {
        let repo = tempfile::tempdir().unwrap();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        std::fs::write(repo.path().join(".gitignore"), "*\n").unwrap();
        std::fs::create_dir_all(repo.path().join("src")).unwrap();
        std::fs::write(
            repo.path().join("src/ignored.rs"),
            "pub fn gitignored_leak() {}\n",
        )
        .unwrap();

        let inv = super::repository_source_inventory_with_omissions(repo.path()).unwrap();
        assert!(
            inv.files.is_empty(),
            "all-gitignored work tree must not publish ignored .rs files: {:?}",
            inv.files
        );
        assert!(!inv.omissions.git_probe_failed);
        assert!(!inv.omissions.has_omissions());

        let census = super::repository_file_census_walk(repo.path()).unwrap();
        assert!(census.paths.is_empty(), "{census:?}");

        let graph = super::GraphBuilder::new(repo.path().join("src"))
            .scan_src()
            .unwrap();
        assert!(
            graph.nodes.iter().all(|n| n.path.is_none()),
            "graph must contain zero file/symbol nodes on an all-gitignored repo: {:?}",
            graph.nodes
        );
        assert!(!super::graph_scan_omissions(&graph).has_omissions());

        // Subdirectory roots (`repo/src`) inside an all-gitignored worktree must ALSO
        // refuse the explicit-gitignored-subdir bypass and return 0 files without omissions.
        let subdir_root = repo.path().join("src");
        let subdir_inv = super::repository_source_inventory_with_omissions(&subdir_root).unwrap();
        assert!(subdir_inv.files.is_empty(), "{subdir_inv:?}");
        assert!(!subdir_inv.omissions.gitignore_bypassed_for_ignored_root);
        assert!(!subdir_inv.omissions.has_omissions());

        let subdir_census = super::repository_file_census_walk(&subdir_root).unwrap();
        assert!(subdir_census.paths.is_empty(), "{subdir_census:?}");
        assert!(!subdir_census.gitignore_bypassed_for_ignored_root);
        assert!(!subdir_census.truncated);

        let subdir_ide = crate::evolve::ide::IdeEngine::new(&subdir_root);
        let subdir_listing = subdir_ide.list_files_with_omissions().unwrap();
        assert!(subdir_listing.files.is_empty(), "{subdir_listing:?}");
        assert!(!subdir_listing.truncated);
        assert!(!subdir_listing.omissions.gitignore_bypassed_for_ignored_root);
    }

    #[test]
    fn wildcard_gitignored_repo_with_tracked_root_file_does_not_bypass_on_subdir_scan() {
        let repo = tempfile::tempdir().unwrap();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        std::fs::write(repo.path().join(".gitignore"), "*\n").unwrap();
        std::fs::write(repo.path().join("README.md"), "# Tracked root file\n").unwrap();
        std::fs::create_dir_all(repo.path().join("src")).unwrap();
        std::fs::write(
            repo.path().join("src/ignored.rs"),
            "pub fn wildcard_ignored_leak() {}\n",
        )
        .unwrap();

        let add_ok = std::process::Command::new("git")
            .args(["add", "-f", ".gitignore", "README.md"])
            .current_dir(repo.path())
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(add_ok, "git add -f must succeed");

        let subdir_root = repo.path().join("src");
        let repo_inv = crate::analysis::repo_inventory::RepoInventory::scan(&subdir_root).unwrap();
        assert!(repo_inv.files.is_empty(), "{repo_inv:?}");

        let subdir_inv = super::repository_source_inventory_with_omissions(&subdir_root).unwrap();
        assert!(
            subdir_inv.files.is_empty(),
            "wildcard `*` .gitignore with tracked root files must keep subdir scan empty: {subdir_inv:?}"
        );
        assert!(!subdir_inv.omissions.gitignore_bypassed_for_ignored_root);
        assert!(!subdir_inv.omissions.has_omissions());

        let subdir_census = super::repository_file_census_walk(&subdir_root).unwrap();
        assert!(subdir_census.paths.is_empty(), "{subdir_census:?}");
        assert!(!subdir_census.gitignore_bypassed_for_ignored_root);
        assert!(!subdir_census.truncated);

        std::fs::create_dir_all(subdir_root.join("src")).unwrap();
        std::fs::write(
            subdir_root.join("src/nested_ignored.rs"),
            "pub fn nested_ignored() {}\n",
        )
        .unwrap();
        let graph = super::GraphBuilder::new(subdir_root.join("src"))
            .scan_src()
            .unwrap();
        assert!(
            graph.nodes.iter().all(|n| n.path.is_none()),
            "GraphBuilder on subdir must match RepoInventory::scan and omit ignored files: {:?}",
            graph.nodes
        );
        assert!(!super::graph_scan_omissions(&graph).gitignore_bypassed_for_ignored_root);

        let subdir_ide = crate::evolve::ide::IdeEngine::new(&subdir_root);
        let subdir_listing = subdir_ide.list_files_with_omissions().unwrap();
        assert!(subdir_listing.files.is_empty(), "{subdir_listing:?}");
        assert!(!subdir_listing.truncated);
        assert!(!subdir_listing.omissions.gitignore_bypassed_for_ignored_root);
    }

    #[tokio::test]
    async fn pruned_child_private_dirs_mark_source_inventory_graph_tools_and_ide_truncated() {
        use crate::tools::Tool;

        // 1. Clean git repo (`src/lib.rs` + `.git/` + `target/`) has zero omissions.
        let clean = tempfile::tempdir().unwrap();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(clean.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if git_ok {
            std::fs::create_dir_all(clean.path().join("src")).unwrap();
            std::fs::write(clean.path().join("src/lib.rs"), "pub fn clean_fn() {}\n").unwrap();
            std::fs::create_dir_all(clean.path().join("target")).unwrap();
            std::fs::write(clean.path().join("target/gen.rs"), "pub fn gen_fn() {}\n").unwrap();

            let clean_inv =
                super::repository_source_inventory_with_omissions(clean.path()).unwrap();
            assert_eq!(clean_inv.omissions.pruned_private_dirs, 0);
            assert!(!clean_inv.omissions.has_omissions(), "{clean_inv:?}");

            let clean_ide = crate::evolve::ide::IdeEngine::for_project(clean.path());
            let clean_listing = clean_ide.list_files_with_omissions().unwrap();
            assert!(!clean_listing.truncated, "{clean_listing:?}");
        }

        // 2. Project with `src/lib.rs` + `.claude/notes.rs` records `pruned_private_dirs` across
        // source inventory, persisted graph, IDE listing, and graph tool honesty envelope.
        let proj = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(proj.path().join("src")).unwrap();
        std::fs::write(proj.path().join("src/lib.rs"), "pub fn public_entry() {}\n").unwrap();
        std::fs::create_dir_all(proj.path().join(".claude")).unwrap();
        std::fs::write(proj.path().join(".claude/notes.rs"), "pub fn note() {}\n").unwrap();

        let inv = super::repository_source_inventory_with_omissions(proj.path()).unwrap();
        assert_eq!(inv.files.len(), 1);
        assert_eq!(inv.omissions.pruned_private_dirs, 1);
        assert!(inv.omissions.has_omissions(), "{inv:?}");

        let ide = crate::evolve::ide::IdeEngine::for_project(proj.path());
        let listing = ide.list_files_with_omissions().unwrap();
        assert!(listing.truncated, "{listing:?}");
        assert_eq!(listing.omissions.pruned_private_dirs, 1);
        assert!(listing.files.iter().all(|f| !f.path.contains(".claude")));

        let graph = super::GraphBuilder::new(proj.path().join("src"))
            .scan_src()
            .unwrap();
        let persisted = super::graph_scan_omissions(&graph);
        assert_eq!(persisted.pruned_private_dirs, 1);
        assert!(persisted.has_omissions());

        crate::evolve::OntologyStore::new(proj.path().join(".selfware/evolve-graph.yaml"))
            .save(&graph)
            .unwrap();
        let summary = crate::tools::graph::GraphSummaryTool::new(proj.path().to_path_buf())
            .execute(serde_json::json!({"budget": 10000}))
            .await
            .unwrap();
        assert_eq!(summary["truncated"], true, "{summary}");
        assert_eq!(summary["dropped"]["pruned_private_dirs"], 1, "{summary}");
    }

    #[test]
    fn depth_one_case_variant_dot_git_is_recorded_in_pruned_private_while_exact_git_is_exempt() {
        use std::ffi::OsStr;

        let outer = tempfile::tempdir().unwrap();
        let dir_ft = std::fs::symlink_metadata(outer.path()).unwrap().file_type();
        let probe_file_dir = tempfile::tempdir().unwrap();
        let probe_file = probe_file_dir.path().join("probe");
        std::fs::write(&probe_file, "x\n").unwrap();
        let file_ft = std::fs::symlink_metadata(&probe_file).unwrap().file_type();

        // 1. Direct predicate coverage across all platforms and filesystem case modes.
        assert!(super::is_exempt_active_root_gitdir(
            1,
            true,
            dir_ft,
            OsStr::new(".git")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            1,
            true,
            file_ft,
            OsStr::new(".git")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            1,
            true,
            dir_ft,
            OsStr::new(".GIT")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            1,
            true,
            dir_ft,
            OsStr::new(".Git")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            1,
            false,
            dir_ft,
            OsStr::new(".git")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            2,
            true,
            dir_ft,
            OsStr::new(".git")
        ));
        assert!(!super::is_exempt_active_root_gitdir(
            1,
            true,
            dir_ft,
            OsStr::new(".claude")
        ));
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(outer.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        let _ = std::process::Command::new("git")
            .args(["config", "core.ignorecase", "false"])
            .current_dir(outer.path())
            .output();

        // 2. Exact lowercase `.git` at depth 1 of the active git worktree remains exempt.
        std::fs::create_dir_all(outer.path().join("src")).unwrap();
        std::fs::write(outer.path().join("src/lib.rs"), "pub fn root_ok() {}\n").unwrap();
        let clean_census = super::repository_file_census_walk(outer.path()).unwrap();
        assert!(
            clean_census.pruned_private_dirs.is_empty(),
            "{clean_census:?}"
        );
        assert!(!clean_census.truncated, "{clean_census:?}");
        let clean_inv = super::repository_source_inventory_with_omissions(outer.path()).unwrap();
        assert_eq!(clean_inv.omissions.pruned_private_dirs, 0);
        assert!(!clean_inv.omissions.has_omissions(), "{clean_inv:?}");

        // 3. Depth-1 `.GIT` inside a git-visible scanned root (`outer/sub`, where `.git` does not
        // collide even on case-insensitive macOS APFS once `core.ignorecase=false`) must NOT be
        // exempted: it is pruned, recorded in `pruned_private_dirs`, and marks walks truncated.
        let sub = outer.path().join("sub");
        std::fs::create_dir_all(sub.join("src")).unwrap();
        std::fs::write(sub.join("src/lib.rs"), "pub fn sub_ok() {}\n").unwrap();
        std::fs::create_dir_all(sub.join(".GIT")).unwrap();
        std::fs::write(
            sub.join(".GIT/hidden.rs"),
            "pub fn hidden_in_upper_git() {}\n",
        )
        .unwrap();

        let sub_census = super::repository_file_census_walk(&sub).unwrap();
        assert!(
            sub_census
                .paths
                .iter()
                .all(|p| !p.to_string_lossy().contains(".GIT")),
            "must not descend into .GIT: {sub_census:?}"
        );
        assert_eq!(
            sub_census.pruned_private_dirs,
            vec![".GIT".to_string()],
            "{sub_census:?}"
        );
        assert!(sub_census.truncated, "{sub_census:?}");

        let sub_inv = super::repository_source_inventory_with_omissions(&sub).unwrap();
        assert_eq!(sub_inv.files.len(), 1);
        assert_eq!(sub_inv.omissions.pruned_private_dirs, 1, "{sub_inv:?}");
        assert!(sub_inv.omissions.has_omissions(), "{sub_inv:?}");

        let sub_repo_inv = crate::analysis::repo_inventory::RepoInventory::scan(&sub).unwrap();
        assert!(sub_repo_inv.truncated(), "{sub_repo_inv:?}");
        // Remove `sub/.GIT` after Step 3 so Step 4 isolates root `.GIT` + `.git` coexistence on
        // case-sensitive filesystems without counting `sub/.GIT` twice.
        std::fs::remove_dir_all(sub.join(".GIT")).unwrap();

        // 4. On case-sensitive filesystems where `.git` and `.GIT` can coexist at the repo root,
        // verify sibling depth-1 `.GIT` is pruned and recorded while `.git` remains exempt.
        if !outer.path().join(".GIT").exists() {
            std::fs::create_dir_all(outer.path().join(".GIT")).unwrap();
            std::fs::write(
                outer.path().join(".GIT/root_hidden.rs"),
                "pub fn root_hidden() {}\n",
            )
            .unwrap();

            let root_census = super::repository_file_census_walk(outer.path()).unwrap();
            assert_eq!(
                root_census.pruned_private_dirs,
                vec![".GIT".to_string()],
                "{root_census:?}"
            );
            assert!(root_census.truncated, "{root_census:?}");

            let root_inv = super::repository_source_inventory_with_omissions(outer.path()).unwrap();
            assert_eq!(root_inv.omissions.pruned_private_dirs, 1, "{root_inv:?}");
            assert!(root_inv.omissions.has_omissions(), "{root_inv:?}");

            let root_repo_inv =
                crate::analysis::repo_inventory::RepoInventory::scan(outer.path()).unwrap();
            assert!(root_repo_inv.truncated(), "{root_repo_inv:?}");
        }
    }

    #[tokio::test]
    async fn gitignored_private_dirs_nested_repos_gitfiles_dot_dirs_and_non_source_symlinks_mark_omissions(
    ) {
        use crate::analysis::repo_inventory::{RepoInventory, ReviewScope};
        use crate::tools::Tool;

        // 1. Gitignored `.claude/` inside an initialized git repo is counted in `pruned_private`
        // across source inventory, census, RepoInventory, ReviewPlan, and GraphSummaryTool.
        let repo_priv = tempfile::tempdir().unwrap();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo_priv.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        std::fs::write(repo_priv.path().join(".gitignore"), ".claude/\n").unwrap();
        std::fs::create_dir_all(repo_priv.path().join("src")).unwrap();
        std::fs::write(repo_priv.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::create_dir_all(repo_priv.path().join(".claude")).unwrap();
        std::fs::write(
            repo_priv.path().join(".claude/secret.rs"),
            "pub fn claude_ignored() {}\n",
        )
        .unwrap();

        let census_priv = super::repository_file_census_walk(repo_priv.path()).unwrap();
        assert_eq!(
            census_priv.pruned_private_dirs,
            vec![".claude".to_string()],
            "{census_priv:?}"
        );
        assert!(census_priv.truncated, "{census_priv:?}");

        let inv_priv = super::repository_source_inventory_with_omissions(repo_priv.path()).unwrap();
        assert_eq!(inv_priv.omissions.pruned_private_dirs, 1, "{inv_priv:?}");
        assert!(inv_priv.omissions.has_omissions(), "{inv_priv:?}");

        let repo_inv_priv = RepoInventory::scan(repo_priv.path()).unwrap();
        assert!(repo_inv_priv.truncated(), "{repo_inv_priv:?}");
        assert!(repo_inv_priv
            .refused_files()
            .iter()
            .any(|r| r == ".claude (private discovery directory pruned)"));
        let plan_priv = repo_inv_priv.review_plan(ReviewScope::whole_repository());
        assert!(plan_priv.discovery_incomplete(), "{plan_priv:?}");

        let graph_priv = super::GraphBuilder::new(repo_priv.path().join("src"))
            .scan_src()
            .unwrap();
        let tmp_graph_dir = tempfile::tempdir().unwrap();
        let graph_store_root = tmp_graph_dir.path();
        std::fs::create_dir_all(graph_store_root.join("src")).unwrap();
        std::fs::write(graph_store_root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        crate::evolve::OntologyStore::new(graph_store_root.join(".selfware/evolve-graph.yaml"))
            .save(&graph_priv)
            .unwrap();
        let summary = crate::tools::graph::GraphSummaryTool::new(graph_store_root.to_path_buf())
            .execute(serde_json::json!({"budget": 10000}))
            .await
            .unwrap();
        assert_eq!(summary["truncated"], true, "{summary}");
        assert_eq!(summary["dropped"]["pruned_private_dirs"], 1, "{summary}");

        // 2. Gitignored nested git repo (`ignored_nested/.git/`) AND nested `.git` gitfile
        // (`gitfile_nested/.git`) are both recorded in `omitted_nested_roots` / `nested_git_repositories_omitted`.
        let repo_nested = tempfile::tempdir().unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo_nested.path())
            .status()
            .unwrap()
            .success());
        std::fs::write(
            repo_nested.path().join(".gitignore"),
            "ignored_nested/\ngitfile_nested/\n",
        )
        .unwrap();
        std::fs::create_dir_all(repo_nested.path().join("src")).unwrap();
        std::fs::write(
            repo_nested.path().join("src/lib.rs"),
            "pub fn main_ok() {}\n",
        )
        .unwrap();

        let ignored_nested = repo_nested.path().join("ignored_nested");
        std::fs::create_dir_all(&ignored_nested).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&ignored_nested)
            .status()
            .unwrap()
            .success());
        std::fs::write(ignored_nested.join("sub.rs"), "pub fn sub_a() {}\n").unwrap();

        let gitfile_nested = repo_nested.path().join("gitfile_nested");
        std::fs::create_dir_all(&gitfile_nested).unwrap();
        std::fs::write(gitfile_nested.join(".git"), "gitdir: ../.git/modules/gf\n").unwrap();
        std::fs::write(gitfile_nested.join("sub.rs"), "pub fn sub_b() {}\n").unwrap();

        let census_nested = super::repository_file_census_walk(repo_nested.path()).unwrap();
        assert!(census_nested.truncated, "{census_nested:?}");
        assert_eq!(
            census_nested.omitted_nested_git_roots,
            vec!["gitfile_nested".to_string(), "ignored_nested".to_string()],
            "{census_nested:?}"
        );

        let inv_nested =
            super::repository_source_inventory_with_omissions(repo_nested.path()).unwrap();
        assert_eq!(
            inv_nested.omissions.nested_git_repositories_omitted, 2,
            "{inv_nested:?}"
        );
        assert!(inv_nested.omissions.has_omissions());

        let repo_inv_nested = RepoInventory::scan(repo_nested.path()).unwrap();
        assert!(repo_inv_nested.truncated());
        for expected in [
            "gitfile_nested (nested git repository / gitlink omitted)",
            "ignored_nested (nested git repository / gitlink omitted)",
        ] {
            assert!(
                repo_inv_nested
                    .refused_files()
                    .iter()
                    .any(|item| item == expected),
                "missing {expected} in {:?}",
                repo_inv_nested.refused_files()
            );
        }

        // 3. Dot-directories (`.venv`, `.worktrees`, `src/.hidden`) prune descent and record omissions,
        // while `target/`, `node_modules/`, and non-dot `pyvenv.cfg` stay clean.
        let clean_build = tempfile::tempdir().unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(clean_build.path())
            .status()
            .unwrap()
            .success());
        std::fs::create_dir_all(clean_build.path().join("src")).unwrap();
        std::fs::write(clean_build.path().join("src/lib.rs"), "pub fn clean() {}\n").unwrap();
        std::fs::create_dir_all(clean_build.path().join("target")).unwrap();
        std::fs::write(clean_build.path().join("target/gen.rs"), "pub fn g() {}\n").unwrap();
        std::fs::create_dir_all(clean_build.path().join("node_modules/pkg")).unwrap();
        std::fs::write(
            clean_build.path().join("node_modules/pkg/index.js"),
            "export const x = 1;\n",
        )
        .unwrap();
        std::fs::create_dir_all(clean_build.path().join("plain_venv")).unwrap();
        std::fs::write(
            clean_build.path().join("plain_venv/pyvenv.cfg"),
            "home = /usr/bin\n",
        )
        .unwrap();
        std::fs::write(
            clean_build.path().join("plain_venv/mod.py"),
            "def f(): pass\n",
        )
        .unwrap();

        let clean_inv =
            super::repository_source_inventory_with_omissions(clean_build.path()).unwrap();
        assert!(!clean_inv.omissions.has_omissions(), "{clean_inv:?}");
        let clean_census = super::repository_file_census_walk(clean_build.path()).unwrap();
        assert!(!clean_census.truncated, "{clean_census:?}");

        for dot_rel in [".venv", ".worktrees", "src/.hidden"] {
            let dot_repo = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dot_repo.path().join("src")).unwrap();
            std::fs::write(dot_repo.path().join("src/lib.rs"), "pub fn vis() {}\n").unwrap();
            std::fs::create_dir_all(dot_repo.path().join(dot_rel)).unwrap();
            std::fs::write(
                dot_repo.path().join(dot_rel).join("hidden.rs"),
                "pub fn hid() {}\n",
            )
            .unwrap();

            let d_inv = super::repository_source_inventory_with_omissions(dot_repo.path()).unwrap();
            assert_eq!(d_inv.files.len(), 1, "{dot_rel}: {d_inv:?}");
            assert_eq!(
                d_inv.omissions.pruned_private_dirs, 1,
                "{dot_rel}: {d_inv:?}"
            );
            assert!(d_inv.omissions.has_omissions(), "{dot_rel}: {d_inv:?}");

            let d_census = super::repository_file_census_walk(dot_repo.path()).unwrap();
            assert!(d_census.truncated, "{dot_rel}: {d_census:?}");
            assert_eq!(
                d_census.pruned_private_dirs,
                vec![dot_rel.to_string()],
                "{dot_rel}: {d_census:?}"
            );
        }

        // 4. Live non-source symlink (`notes.xyz`) increments `unsafe_or_hardlink_skipped`.
        #[cfg(unix)]
        {
            let sym_repo = tempfile::tempdir().unwrap();
            assert!(std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(sym_repo.path())
                .status()
                .unwrap()
                .success());
            std::fs::create_dir_all(sym_repo.path().join("src")).unwrap();
            std::fs::write(sym_repo.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
            let outside = tempfile::tempdir().unwrap();
            let ext_blob = outside.path().join("blob.xyz");
            std::fs::write(&ext_blob, "non-source payload\n").unwrap();
            std::os::unix::fs::symlink(&ext_blob, sym_repo.path().join("notes.xyz")).unwrap();

            let sym_inv =
                super::repository_source_inventory_with_omissions(sym_repo.path()).unwrap();
            assert_eq!(
                sym_inv.omissions.unsafe_or_hardlink_skipped, 1,
                "{sym_inv:?}"
            );
            assert!(sym_inv.omissions.has_omissions(), "{sym_inv:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_named_hardlinks_mark_census_and_source_inventory_incomplete_while_single_link_private_files_stay_clean(
    ) {
        // 1. Single-link private files (`.env`, `secrets.json`, `selfware.toml`) stay excluded
        // without setting `truncated` or `unsafe_or_hardlink_skipped`.
        let clean = tempfile::tempdir().unwrap();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(clean.path())
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        std::fs::write(
            clean.path().join(".gitignore"),
            ".env\nsecrets.json\nselfware.toml\n",
        )
        .unwrap();
        std::fs::create_dir_all(clean.path().join("src")).unwrap();
        std::fs::write(clean.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(clean.path().join(".env"), "API_KEY=plain\n").unwrap();
        std::fs::write(clean.path().join("secrets.json"), "{\"k\":\"v\"}\n").unwrap();
        std::fs::write(clean.path().join("selfware.toml"), "endpoint = \"x\"\n").unwrap();

        let clean_census = super::repository_file_census_walk(clean.path()).unwrap();
        assert!(!clean_census.truncated, "{clean_census:?}");
        assert!(clean_census.unsafe_private_paths.is_empty());
        let clean_inv = super::repository_source_inventory_with_omissions(clean.path()).unwrap();
        assert!(!clean_inv.omissions.has_omissions(), "{clean_inv:?}");
        assert_eq!(clean_inv.omissions.unsafe_or_hardlink_skipped, 0);

        // 2. Gitignored AND git-visible hard-linked private files (`.env`, `secrets.json`,
        // `selfware.toml`) set `census.truncated = true` and increment `unsafe_or_hardlink_skipped`.
        let repo = tempfile::tempdir().unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success());
        std::fs::write(repo.path().join(".gitignore"), ".env\nsecrets.json\n").unwrap();
        std::fs::create_dir_all(repo.path().join("src")).unwrap();
        std::fs::write(repo.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();

        let outside = tempfile::tempdir().unwrap();
        let ext_env = outside.path().join("ext.env");
        let ext_sec = outside.path().join("ext_secrets.json");
        let ext_toml = outside.path().join("ext_selfware.toml");
        std::fs::write(&ext_env, "SECRET=1\n").unwrap();
        std::fs::write(&ext_sec, "{\"secret\":1}\n").unwrap();
        std::fs::write(&ext_toml, "api_key = \"secret\"\n").unwrap();

        std::fs::hard_link(&ext_env, repo.path().join(".env")).unwrap();
        std::fs::hard_link(&ext_sec, repo.path().join("secrets.json")).unwrap();
        std::fs::hard_link(&ext_toml, repo.path().join("selfware.toml")).unwrap();

        let census = super::repository_file_census_walk(repo.path()).unwrap();
        assert!(census.truncated, "{census:?}");
        assert_eq!(census.unsafe_private_paths.len(), 3, "{census:?}");
        assert!(census.paths.iter().all(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            !matches!(name, ".env" | "secrets.json" | "selfware.toml")
        }));

        let inv = super::repository_source_inventory_with_omissions(repo.path()).unwrap();
        assert_eq!(inv.omissions.unsafe_or_hardlink_skipped, 3, "{inv:?}");
        assert!(inv.omissions.has_omissions(), "{inv:?}");
    }

    #[test]
    fn depth_one_gitfile_and_git_symlink_mark_omissions_and_census_truncated_even_when_git_visible()
    {
        use crate::analysis::repo_inventory::RepoInventory;

        // 1. Depth-1 `.git` regular file (valid `--separate-git-dir` worktree gitfile where
        // `git ls-files` succeeds and `visibility.is_some() == true`) must NOT be silently exempted.
        let sep_store = tempfile::tempdir().unwrap();
        let wt_gitfile = tempfile::tempdir().unwrap();
        let git_sep_ok = std::process::Command::new("git")
            .args([
                "init",
                "-q",
                "--separate-git-dir",
                sep_store.path().join("gitdir").to_str().unwrap(),
            ])
            .current_dir(wt_gitfile.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_sep_ok {
            return;
        }
        std::fs::create_dir_all(wt_gitfile.path().join("src")).unwrap();
        std::fs::write(wt_gitfile.path().join("src/lib.rs"), "pub fn wt_ok() {}\n").unwrap();
        assert!(
            std::fs::symlink_metadata(wt_gitfile.path().join(".git"))
                .unwrap()
                .file_type()
                .is_file(),
            "expected depth-1 .git gitfile"
        );

        let gf_inv = super::repository_source_inventory_with_omissions(wt_gitfile.path()).unwrap();
        assert_eq!(gf_inv.files.len(), 1, "{gf_inv:?}");
        assert_eq!(gf_inv.omissions.unsafe_or_hardlink_skipped, 1, "{gf_inv:?}");
        assert!(gf_inv.omissions.has_omissions(), "{gf_inv:?}");

        let gf_census = super::repository_file_census_walk(wt_gitfile.path()).unwrap();
        assert!(gf_census.truncated, "{gf_census:?}");
        assert_eq!(
            gf_census.unsafe_private_paths,
            vec![wt_gitfile.path().join(".git")],
            "{gf_census:?}"
        );
        assert!(
            gf_census
                .paths
                .iter()
                .all(|p| p.file_name() != Some(std::ffi::OsStr::new(".git"))),
            "depth-1 .git gitfile must not enter census.paths: {gf_census:?}"
        );

        let gf_repo_inv = RepoInventory::scan(wt_gitfile.path()).unwrap();
        assert!(gf_repo_inv.truncated(), "{gf_repo_inv:?}");
        assert_eq!(gf_repo_inv.totals.files, 1, "{gf_repo_inv:?}");

        // 2. Depth-1 `.git` symlink pointing to an active gitdir must count in
        // `unsafe_or_hardlink_skipped` / `skipped_symlinks` and mark census + RepoInventory truncated.
        #[cfg(unix)]
        {
            let wt_symlink = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(wt_symlink.path().join("src")).unwrap();
            std::fs::write(
                wt_symlink.path().join("src/lib.rs"),
                "pub fn sym_wt_ok() {}\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(
                sep_store.path().join("gitdir"),
                wt_symlink.path().join(".git"),
            )
            .unwrap();

            let sym_inv =
                super::repository_source_inventory_with_omissions(wt_symlink.path()).unwrap();
            assert_eq!(sym_inv.files.len(), 1, "{sym_inv:?}");
            assert_eq!(
                sym_inv.omissions.unsafe_or_hardlink_skipped, 1,
                "{sym_inv:?}"
            );
            assert!(sym_inv.omissions.has_omissions(), "{sym_inv:?}");

            let sym_census = super::repository_file_census_walk(wt_symlink.path()).unwrap();
            assert!(sym_census.truncated, "{sym_census:?}");
            assert_eq!(sym_census.skipped_symlinks, 1, "{sym_census:?}");
            assert_eq!(
                sym_census.symlink_paths,
                vec![wt_symlink.path().join(".git")],
                "{sym_census:?}"
            );

            let sym_repo_inv = RepoInventory::scan(wt_symlink.path()).unwrap();
            assert!(sym_repo_inv.truncated(), "{sym_repo_inv:?}");
            assert_eq!(sym_repo_inv.skipped_symlinks(), 1, "{sym_repo_inv:?}");
        }
    }

    #[test]
    fn codegraph_json_export_emits_schema_v2_measured_tokens_and_honesty_flags() {
        let ws = tempfile::tempdir().unwrap();
        let src_dir = ws.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(
            src_dir.join("lib.rs"),
            "pub mod helper;\npub fn run_demo(x: i32) -> i32 { helper::double_val(x) }\n",
        )
        .unwrap();
        std::fs::write(
            src_dir.join("helper.rs"),
            "pub struct Factor { pub k: i32 }\npub fn double_val(v: i32) -> i32 {\n    v * 2\n}\n",
        )
        .unwrap();

        // 1. Canonical evolve::Graph -> CodeGraphJsonExport
        let evolve_graph = super::GraphBuilder::new(&src_dir).scan_src().unwrap();
        let evolve_export = evolve_graph.to_codegraph_export(ws.path());
        assert_eq!(
            evolve_export.schema_version,
            super::CODEGRAPH_SCHEMA_VERSION
        );
        assert!(!evolve_export.incomplete);
        assert!(!evolve_export.truncated);
        assert!(evolve_export.nodes.iter().any(|n| {
            n.file.as_deref() == Some("src/helper.rs")
                && n.path.as_deref() == Some("src/helper.rs")
                && n.tokens > 0
                && !n.children.is_empty()
        }));
        assert!(evolve_export
            .edges
            .iter()
            .any(|e| e.kind == "contains" || e.kind == "depends"));

        // 2. CLI WorkspaceGraph -> export_workspace_codegraph_json (with truncation honesty)
        let mut opts = crate::analysis::workspace_graph::WorkspaceGraphOptions::new(ws.path());
        opts.focus = Some("double_val".to_string());
        opts.max_nodes = 2;
        let cli_graph = crate::analysis::workspace_graph::build_workspace_graph(&opts).unwrap();
        let cli_summary = crate::analysis::workspace_graph::summarize_graph(&cli_graph);
        let cli_export = super::export_workspace_codegraph_json(
            ws.path(),
            &cli_graph,
            &cli_summary,
            opts.focus.as_deref(),
        )
        .unwrap();
        assert_eq!(cli_export.schema_version, 2);
        assert_eq!(cli_export.focus.as_deref(), Some("double_val"));
        assert!(cli_export.focus_matched);
        assert_eq!(
            cli_export.truncated,
            cli_summary.truncated || cli_summary.omitted_nodes > 0
        );
        assert_eq!(
            cli_export.incomplete,
            cli_export.truncated || cli_export.cycles_partial
        );
        assert!(cli_export
            .nodes
            .iter()
            .all(|n| !n.id.is_empty() && !n.kind.is_empty()));
        assert!(cli_export.nodes.iter().any(|n| n.tokens > 0));
    }
}
