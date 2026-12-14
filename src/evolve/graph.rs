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
    pub private_root_refused: bool,
    pub git_probe_failed: bool,
    pub gitignore_bypassed_for_ignored_root: bool,
    pub truncated: bool,
}

pub(crate) const SCAN_OMISSIONS_STRUCTURE_ID: &str = "structure::scan_omissions";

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
    let mut paths = Vec::new();
    let mut walk_non_utf8 = 0usize;
    let walker = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            !entry.file_type().is_dir()
                || (retain_repository_entry(entry)
                    && visibility
                        .as_ref()
                        .is_none_or(|visible| visible.retains(entry, project_root)))
        });
    for entry in walker {
        let Ok(entry) = entry else {
            omissions.walk_errors = omissions.walk_errors.saturating_add(1);
            continue;
        };
        if entry.depth() == 0 || entry.file_type().is_dir() {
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
        if let Some(ref visible) = visibility {
            if !visible.files.contains(&rel_slash) {
                continue;
            }
        }
        if entry.file_type().is_symlink() {
            let is_dir_or_dangling = std::fs::metadata(entry.path())
                .map(|m| m.is_dir())
                .unwrap_or(true);
            if !is_excluded_repository_directory(entry.file_name())
                && (repository_relative_path_supported(relative)
                    || entry.path().extension().is_none()
                    || is_dir_or_dangling
                    || entry.file_name() == "Cargo.toml")
            {
                omissions.unsafe_or_hardlink_skipped =
                    omissions.unsafe_or_hardlink_skipped.saturating_add(1);
            }
            continue;
        }
        if !repository_relative_path_supported(relative) {
            continue;
        }
        if !entry.file_type().is_file() {
            omissions.unsafe_or_hardlink_skipped =
                omissions.unsafe_or_hardlink_skipped.saturating_add(1);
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
            private_root_refused,
            git_probe_failed: false,
            gitignore_bypassed_for_ignored_root: false,
            truncated: true,
        });
    }
    let (visibility, git_probe_failed, gitignore_bypassed_for_ignored_root) =
        GitVisibleRepository::for_root(project_root);
    let mut paths = Vec::new();
    let mut walk_errors = 0usize;
    let mut skipped_symlinks = 0usize;
    let mut symlink_paths = Vec::new();
    let mut non_utf8_seen = visibility
        .as_ref()
        .is_some_and(|visible| visible.invalid_utf8_paths > 0);
    let walker = walkdir::WalkDir::new(project_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            (keep_rejected_file_candidates
                && (entry.file_type().is_file() || entry.file_type().is_symlink())
                || retain_repository_entry(entry))
                && visibility.as_ref().is_none_or(|visible| {
                    (keep_rejected_file_candidates
                        && (entry.file_type().is_file() || entry.file_type().is_symlink())
                        && entry.path().strip_prefix(project_root).is_ok_and(|rel| {
                            crate::analysis::repo_inventory::strict_slash_path(rel).is_err()
                        }))
                        || visible.retains(entry, project_root)
                })
        });
    for entry in walker {
        let Ok(entry) = entry else {
            walk_errors = walk_errors.saturating_add(1);
            continue;
        };
        if entry.depth() == 0 || entry.file_type().is_dir() {
            continue;
        }
        if entry
            .path()
            .strip_prefix(project_root)
            .is_ok_and(|rel| crate::analysis::repo_inventory::strict_slash_path(rel).is_err())
            && !crate::safety::source_context::path_contains_private_discovery_state(entry.path())
        {
            non_utf8_seen = true;
        }
        let file_name = entry.file_name().to_str().unwrap_or_default();
        if entry.file_type().is_symlink() || !entry.file_type().is_file() {
            if !is_excluded_repository_directory(entry.file_name())
                && !is_private_repository_file(entry.path(), file_name)
                && !crate::safety::source_context::path_contains_private_discovery_state(
                    entry.path(),
                )
            {
                skipped_symlinks = skipped_symlinks.saturating_add(1);
                symlink_paths.push(entry.into_path());
            }
            continue;
        }
        if is_private_repository_file(entry.path(), file_name) {
            continue;
        }
        paths.push(entry.into_path());
    }
    paths.sort();
    symlink_paths.sort();
    let truncated = walk_errors > 0
        || skipped_symlinks > 0
        || git_probe_failed
        || gitignore_bypassed_for_ignored_root
        || non_utf8_seen;
    Ok(RepositoryCensusWalk {
        paths,
        walk_errors,
        skipped_symlinks,
        symlink_paths,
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
            .any(|component| is_excluded_repository_directory(component))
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

/// Files and ancestor directories that Git considers visible (tracked or
/// untracked-and-not-ignored). Keeping the ancestor set lets WalkDir reject an
/// ignored tree before descent instead of walking it and filtering its files
/// afterward. Outside a Git work tree callers fall back to the normal
/// repository exclusion policy.
struct GitVisibleRepository {
    files: HashSet<String>,
    directories: HashSet<String>,
    invalid_utf8_paths: usize,
}

fn root_is_explicit_gitignored_subdir(root: &Path) -> bool {
    use crate::safety::git_exec::{GitScope, SanitizedGitExt};

    if std::fs::symlink_metadata(root.join(".git")).is_ok() {
        return false;
    }
    if let Some(worktree_root) = root
        .ancestors()
        .skip(1)
        .find(|ancestor| std::fs::symlink_metadata(ancestor.join(".git")).is_ok())
    {
        match crate::analysis::repo_inventory::probe_git_visible_files(worktree_root) {
            crate::analysis::repo_inventory::GitVisibleProbe::Visible {
                files,
                invalid_utf8_paths,
            } if files.is_empty() && invalid_utf8_paths.is_empty() => {
                return false;
            }
            crate::analysis::repo_inventory::GitVisibleProbe::GitCommandFailed(_) => {
                return false;
            }
            _ => {}
        }
    }
    std::process::Command::new("git")
        .sanitized_git(root, GitScope::Internal)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args(["check-ignore", "--no-index", "-q", "."])
        .current_dir(root)
        .status()
        .is_ok_and(|s| s.success())
}

impl GitVisibleRepository {
    fn for_root(root: &Path) -> (Option<Self>, bool, bool) {
        let (files, invalid_utf8_paths) =
            match crate::analysis::repo_inventory::probe_git_visible_files(root) {
                crate::analysis::repo_inventory::GitVisibleProbe::Visible {
                    files,
                    invalid_utf8_paths,
                } => (files, invalid_utf8_paths.len()),
                crate::analysis::repo_inventory::GitVisibleProbe::NotAGitRepository => {
                    return (None, false, false)
                }
                crate::analysis::repo_inventory::GitVisibleProbe::GitCommandFailed(reason) => {
                    tracing::warn!(
                        root = %root.display(),
                        reason = %reason,
                        "git ls-files failed; falling back to repository exclusion policy without .gitignore filtering"
                    );
                    return (None, true, false);
                }
            };
        if files.is_empty() && invalid_utf8_paths == 0 && root_is_explicit_gitignored_subdir(root) {
            return (None, false, true);
        }
        let mut directories = HashSet::new();
        for file in &files {
            let mut ancestor = String::new();
            let components = file.split('/').collect::<Vec<_>>();
            for component in components.iter().take(components.len().saturating_sub(1)) {
                if component.is_empty() {
                    continue;
                }
                if !ancestor.is_empty() {
                    ancestor.push('/');
                }
                ancestor.push_str(component);
                directories.insert(ancestor.clone());
            }
        }
        (
            Some(Self {
                files,
                directories,
                invalid_utf8_paths,
            }),
            false,
            false,
        )
    }

    fn retains(&self, entry: &walkdir::DirEntry, root: &Path) -> bool {
        if entry.depth() == 0 {
            return true;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            return false;
        };
        let Ok(relative) = crate::analysis::repo_inventory::strict_slash_path(relative) else {
            return false;
        };
        if entry.file_type().is_dir() {
            self.directories.contains(&relative)
        } else {
            self.files.contains(&relative)
        }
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
}
