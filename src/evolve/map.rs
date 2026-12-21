//! Component map: the smallest useful context tier.
//!
//! Instead of shipping every signature (the `Lite` tier, ~272K tokens), the map
//! emits one compact card per component — its module doc line and the *names* of
//! its public symbols. The model reads the map to decide what matters, then pulls
//! detail through [`expand`]. Nothing is lost: full signatures and code stay one
//! retrieval call away, so a whole tree fits a small model's window at a fraction
//! of the resident cost.

use std::path::Path;

use serde::Serialize;

use crate::evolve::ast::AstAnalyzer;
use crate::evolve::context_reduce::reduce_source;
use crate::evolve::{Graph, NodeLayer};

/// Cap on symbol names listed per component so one huge file cannot dominate the
/// map. Overflow is reported as a count, and the detail is available via expand.
const MAX_SYMBOLS_PER_COMPONENT: usize = 48;

/// One component's entry in the map: what it is and what it exposes.
#[derive(Debug, Clone, Serialize)]
pub struct ComponentCard {
    pub component: String,
    pub path: String,
    pub doc: Option<String>,
    pub fns: Vec<String>,
    pub types: Vec<String>,
    pub traits: Vec<String>,
    pub consts: Vec<String>,
    /// Public symbols beyond `MAX_SYMBOLS_PER_COMPONENT`, reported not dropped.
    pub more: usize,
    /// Full-code tokens of the component (what expanding it in full would cost).
    pub tokens: usize,
    /// Skeleton (signature-only) tokens — what loading the component at Lite
    /// detail (e.g. as part of a custom selection) would cost. Non-Rust sources
    /// have no skeleton extractor, so this falls back to the full token count
    /// (no reduction is promised for them).
    pub lite_tokens: usize,
    pub lines: usize,
}

/// The compiled map plus its cost and the compression it buys.
///
/// Name collision note: this `ContextMap` is the compiled component map for
/// the Map context tier — unrelated to `agent::context_map::ContextMap`, the
/// agent's token-budgeted L1/L2/L3 context manager.
#[derive(Debug, Clone, Serialize)]
pub struct ContextMap {
    pub cards: Vec<ComponentCard>,
    pub rendered: String,
    /// Measured tokens of `rendered` — the resident cost of the whole map.
    pub map_tokens: usize,
    /// Sum of every component's full-code tokens — the cost the map replaces.
    pub full_tokens: usize,
    pub components: usize,
    /// True when one or more `NodeLayer::Code` nodes could not be read from disk
    /// and were omitted from the compiled map.
    #[serde(default)]
    pub had_unreadable_nodes: bool,
    #[serde(default)]
    pub walk_errors: usize,
    #[serde(default)]
    pub skipped_symlinks: usize,
    #[serde(default)]
    pub skipped_private_dirs: usize,
    #[serde(default)]
    pub truncated: bool,
    pub complete: bool,
    #[serde(default)]
    pub partial: bool,
}

fn path_traverses_symlink_under_root(root: &Path, rel: &Path) -> bool {
    let mut current = root.to_path_buf();
    for comp in rel.components() {
        let std::path::Component::Normal(seg) = comp else {
            return false;
        };
        current.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&current) {
            if meta.file_type().is_symlink() {
                return true;
            }
        } else {
            break;
        }
    }
    false
}

/// Validate that a node path is a safe repository-relative source path and read
/// it through the hardened broad-discovery reader.
fn read_safe_node_source(root: &Path, rel: &str) -> Option<String> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute()
        || !rel_path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        || !crate::evolve::graph::repository_relative_path_supported(rel_path)
    {
        return None;
    }
    if path_traverses_symlink_under_root(root, rel_path) {
        return None;
    }
    crate::evolve::graph::read_broad_discovery_utf8(&root.join(rel_path)).ok()
}

/// Build the component map from the graph, reading each component's source.
pub fn build_map(graph: &Graph, root: &Path) -> ContextMap {
    let graph_omissions = crate::evolve::graph::graph_scan_omissions(graph);
    let (_, disk_walk_errors, disk_skipped_symlinks, disk_skipped_private_dirs) =
        super::structure::collect_rust_sources_with_walk_stats(root, true, false);

    let mut walk_errors = graph_omissions
        .walk_errors
        .saturating_add(graph_omissions.unreadable_files)
        .saturating_add(graph_omissions.invalid_utf8_files)
        .saturating_add(usize::from(graph_omissions.git_probe_failed))
        .max(disk_walk_errors);
    let mut skipped_symlinks = graph_omissions
        .unsafe_or_hardlink_skipped
        .max(disk_skipped_symlinks);
    let mut skipped_private_dirs = graph_omissions
        .pruned_private_dirs
        .saturating_add(usize::from(graph_omissions.private_root_refused))
        .max(disk_skipped_private_dirs);

    let mut cards = Vec::new();
    let mut full_tokens = 0usize;
    let mut had_unreadable_nodes = false;
    let mut node_walk_errors = 0usize;
    let mut node_symlinks = 0usize;
    let mut node_private_dirs = 0usize;
    for node in graph.nodes.iter().filter(|n| n.layer == NodeLayer::Code) {
        let Some(rel) = node.path.as_deref() else {
            had_unreadable_nodes = true;
            node_walk_errors = node_walk_errors.saturating_add(1);
            continue;
        };
        let rel_path = Path::new(rel);
        if crate::safety::source_context::path_contains_private_discovery_state(rel_path) {
            had_unreadable_nodes = true;
            node_private_dirs = node_private_dirs.saturating_add(1);
            continue;
        }
        if !rel_path.is_absolute() && path_traverses_symlink_under_root(root, rel_path) {
            had_unreadable_nodes = true;
            node_symlinks = node_symlinks.saturating_add(1);
            continue;
        }
        let Some(src) = read_safe_node_source(root, rel) else {
            had_unreadable_nodes = true;
            node_walk_errors = node_walk_errors.saturating_add(1);
            continue;
        };
        full_tokens += node.tokens;
        cards.push(build_card(&node.id, rel, &src, node.tokens, node.lines));
    }
    walk_errors = walk_errors.max(node_walk_errors);
    skipped_symlinks = skipped_symlinks.max(node_symlinks);
    skipped_private_dirs = skipped_private_dirs.max(node_private_dirs);
    let truncated = had_unreadable_nodes
        || graph_omissions.nested_git_repositories_omitted > 0
        || graph_omissions.gitignore_bypassed_for_ignored_root;
    let complete =
        walk_errors == 0 && skipped_symlinks == 0 && skipped_private_dirs == 0 && !truncated;
    cards.sort_by(|a, b| a.component.cmp(&b.component));
    let rendered = render(&cards, full_tokens);
    let map_tokens = crate::token_count::estimate_content_tokens(&rendered);
    ContextMap {
        components: cards.len(),
        full_tokens,
        map_tokens,
        rendered,
        cards,
        had_unreadable_nodes,
        walk_errors,
        skipped_symlinks,
        skipped_private_dirs,
        truncated,
        complete,
        partial: !complete,
    }
}

/// Assemble the assistant's workspace orientation: the architectural taxonomy
/// (always), plus the full component map when `include_map` is set. This is
/// background for navigation — it is not citeable evidence, so the model can see
/// the whole tree's structure while still grounding claims in the deep evidence
/// of the selected files.
pub fn orientation(graph: &Graph, root: &Path, include_map: bool) -> String {
    let mut out = crate::evolve::clusters::taxonomy_outline(graph);
    if include_map {
        out.push_str("\n\n");
        out.push_str(&build_map(graph, root).rendered);
    }
    out
}

/// Build map cards for only the top-level components named in `want` (e.g.
/// `{"agent", "tools"}`) — used to assemble a focused context for a component
/// pair without reading the whole tree.
pub fn component_cards(
    graph: &Graph,
    root: &Path,
    want: &std::collections::BTreeSet<String>,
) -> Vec<ComponentCard> {
    let mut cards = Vec::new();
    for node in graph.nodes.iter().filter(|n| n.layer == NodeLayer::Code) {
        let component = crate::evolve::clusters::component_of(&node.id);
        if !want.contains(&component) {
            continue;
        }
        let Some(rel) = node.path.as_deref() else {
            continue;
        };
        let Some(src) = read_safe_node_source(root, rel) else {
            continue;
        };
        cards.push(build_card(&node.id, rel, &src, node.tokens, node.lines));
    }
    cards.sort_by(|a, b| a.component.cmp(&b.component));
    cards
}

/// Render a single card to the same text shape used in the full map body.
pub fn render_card(card: &ComponentCard) -> String {
    let mut out = format!(
        "### {}  ({} · {} tok)\n",
        card.component, card.path, card.tokens
    );
    if let Some(doc) = &card.doc {
        out.push_str(doc);
        out.push('\n');
    }
    push_symbols(&mut out, "fns", &card.fns);
    push_symbols(&mut out, "types", &card.types);
    push_symbols(&mut out, "traits", &card.traits);
    push_symbols(&mut out, "consts", &card.consts);
    if card.more > 0 {
        out.push_str(&format!("(+{} more public symbols)\n", card.more));
    }
    out
}

/// Expand one component to real detail for the model. With `symbol`, returns
/// just that symbol's source span as numbered evidence lines (`N | line`,
/// the same style as grounded evidence excerpts); `full` returns the whole
/// source with comments stripped; otherwise just the interface signatures.
pub fn expand(
    graph: &Graph,
    root: &Path,
    component: &str,
    symbol: Option<&str>,
    full: bool,
) -> Option<String> {
    // Expand is ON-DEMAND retrieval: any graph node with a path is eligible —
    // Code nodes (product logic) and Auxiliary nodes (tooling, docs). Tooling
    // modules are excluded from bulk tiers but must stay expandable
    // (Bulk-vs-OnDemand separation; review round 11 #1).
    let node = graph.nodes.iter().find(|n| n.id == component)?;
    if matches!(
        node.layer,
        NodeLayer::Concept | NodeLayer::Preset | NodeLayer::Symbol
    ) {
        return None;
    }
    let rel = node.path.as_deref()?;
    let src = read_safe_node_source(root, rel)?;
    if let Some(symbol) = symbol {
        let (start, end) = crate::evolve::skeleton::extract_symbol_source(&src, symbol)?;
        let excerpt = src
            .lines()
            .enumerate()
            .skip(start - 1)
            .take(end - start + 1)
            .map(|(i, line)| format!("{:>6} | {}", i + 1, line))
            .collect::<Vec<_>>()
            .join("\n");
        return Some(excerpt);
    }
    if full {
        return Some(reduce_source(&src));
    }
    let ast = AstAnalyzer::new().parse_source(&src).ok()?;
    // Fidelity split (intentional — do not "deduplicate"): expand renders
    // signatures through the tree-sitter-based `summary::compile_summary`
    // (accurate, slower), while `skeleton::FileSkeleton::render` stays a fast
    // approximate line-scanner for the L2/Lite tier. The two renderers serve
    // different cost/accuracy points.
    Some(crate::evolve::summary::compile_summary(&ast, &src))
}

fn build_card(id: &str, path: &str, src: &str, tokens: usize, lines: usize) -> ComponentCard {
    let doc = module_doc(src);
    let (mut fns, mut types, mut traits, mut consts) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for line in src.lines() {
        let Some((kind, name)) = public_symbol(line.trim()) else {
            continue;
        };
        match kind {
            SymKind::Fn => fns.push(name),
            SymKind::Type => types.push(name),
            SymKind::Trait => traits.push(name),
            SymKind::Const => consts.push(name),
        }
    }
    // Trim to the per-component cap, keeping the counted overflow honest.
    let total = fns.len() + types.len() + traits.len() + consts.len();
    let mut budget = MAX_SYMBOLS_PER_COMPONENT;
    for bucket in [&mut fns, &mut types, &mut traits, &mut consts] {
        if bucket.len() > budget {
            bucket.truncate(budget);
        }
        budget = budget.saturating_sub(bucket.len());
    }
    let kept = fns.len() + types.len() + traits.len() + consts.len();
    let lite_tokens = if path.ends_with(".rs") {
        crate::evolve::skeleton::extract_rust_skeleton(Path::new(path), src).token_count
    } else {
        tokens
    };
    ComponentCard {
        component: id.to_string(),
        path: path.to_string(),
        doc,
        fns,
        types,
        traits,
        consts,
        more: total.saturating_sub(kept),
        tokens,
        lite_tokens,
        lines,
    }
}

/// First non-empty line of the leading `//!` module doc — the component's own
/// one-line description of itself, if it has one. Leading blank lines, shebangs,
/// and inner attributes (`#![...]`) are skipped; real code ends the search.
fn module_doc(src: &str) -> Option<String> {
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("#!") {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("//!") else {
            // Reached something that is not module doc — stop looking.
            return None;
        };
        let text = rest.trim();
        if !text.is_empty() {
            return Some(text.to_string());
        }
    }
    None
}

enum SymKind {
    Fn,
    Type,
    Trait,
    Const,
}

/// Parse a public item declaration line into (kind, name). Only `pub ` items
/// count — `pub(crate)`/private are internal and excluded from the API map.
fn public_symbol(line: &str) -> Option<(SymKind, String)> {
    let rest = line.strip_prefix("pub ")?;
    // Skip item modifiers that can precede the keyword. `const` is deliberately
    // excluded here: it is both a modifier (`const fn`) and an item keyword
    // (`const NAME`), so it is unwrapped separately just below.
    let mut rest = rest.trim_start();
    for modifier in ["async ", "unsafe ", "extern ", "default "] {
        while let Some(stripped) = rest.strip_prefix(modifier) {
            rest = stripped.trim_start();
        }
    }
    // `extern "C" fn` leaves a dangling string literal.
    if rest.starts_with('"') {
        if let Some(idx) = rest[1..].find('"') {
            rest = rest[idx + 2..].trim_start();
        }
    }
    // A `const fn` is a function; unwrap the modifier so it isn't read as a const item.
    if let Some(stripped) = rest.strip_prefix("const fn ") {
        rest = stripped;
        return {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some((SymKind::Fn, name))
        };
    }
    let (kind, after) = if let Some(a) = rest.strip_prefix("fn ") {
        (SymKind::Fn, a)
    } else if let Some(a) = rest.strip_prefix("struct ") {
        (SymKind::Type, a)
    } else if let Some(a) = rest.strip_prefix("enum ") {
        (SymKind::Type, a)
    } else if let Some(a) = rest.strip_prefix("union ") {
        (SymKind::Type, a)
    } else if let Some(a) = rest.strip_prefix("type ") {
        (SymKind::Type, a)
    } else if let Some(a) = rest.strip_prefix("trait ") {
        (SymKind::Trait, a)
    } else if let Some(a) = rest.strip_prefix("const ") {
        (SymKind::Const, a)
    } else {
        let a = rest.strip_prefix("static ")?;
        (SymKind::Const, a)
    };
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some((kind, name))
}

fn render(cards: &[ComponentCard], full_tokens: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# Component map — {} components, ~{} tokens of source behind this map.\n",
        cards.len(),
        full_tokens
    ));
    out.push_str(
        "# Each card lists a component and its public symbols. To read detail, call\n\
         # expand(component) for interface signatures, expand(component, full) for code,\n\
         # or expand(component, symbol) for one symbol's source span.\n\n",
    );
    for card in cards {
        out.push_str(&render_card(card));
        out.push('\n');
    }
    out.trim_end().to_string()
}

fn push_symbols(out: &mut String, label: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    out.push_str(label);
    out.push_str(": ");
    out.push_str(&names.join(", "));
    out.push('\n');
}

#[cfg(test)]
#[path = "../../tests/unit/evolve/map_test.rs"]
mod map_test;
