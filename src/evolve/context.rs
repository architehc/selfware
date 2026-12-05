//! ContextComposer: manages which graph components are in the active context.
//!
//! Explicit loading tiers (smallest → largest), all over production code nodes:
//! - `Map`: a component index — doc line + public symbol names per component,
//!   with detail pulled on demand via `evolve::map::expand` (retrieval, not resident).
//! - `Lite`: interface signatures only — the smallest whole-code tier.
//! - `Compact`: full code with comments stripped — for smaller models.
//! - `Full`: full production code.
//! - `FullExtended`: production code plus test/example nodes.
//! - `Custom`: a hand-picked component selection, loaded at Lite/skeleton detail.
//! - `Preset(name)`: a single named preset loaded.
//!
//! Cost estimates for Lite/Compact are MEASURED projections (skeleton /
//! comment-stripped source, the same machinery `envelope` ships and
//! `TierMeasurer` measures); the fractional heuristics survive only as
//! per-node fallbacks for nodes whose source cannot be read.

use super::context_reduce::reduce_source;
use super::skeleton::extract_rust_skeleton;
use super::{Graph, Node, NodeLayer};
use crate::token_count::estimate_content_tokens;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Rough tokens-per-line factor used when a node has NO measured token count
/// at all (scan produced `tokens == 0`). Per-node fallback only — every node
/// with a measured count consults it never.
const TOKENS_PER_LINE: usize = 10;

/// Which tier projection a node's measured cost comes from. Lite and Custom
/// share the skeleton projection; Compact uses comment-stripped source.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProjectionClass {
    Lite,
    Compact,
    Verbatim,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextMode {
    Map,
    Lite,
    Compact,
    Full,
    FullExtended,
    Custom,
    Preset(String),
}

impl ContextMode {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Lite => "lite",
            Self::Compact => "compact",
            Self::Full => "full",
            Self::FullExtended => "full_extended",
            Self::Custom => "custom",
            Self::Preset(_) => "preset",
        }
    }
}

/// Node count and token size of one selectable context mode (for the picker).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextModeSize {
    pub mode: String,
    pub nodes: usize,
    pub tokens: usize,
    /// True when one or more nodes in this mode fell back to a fractional
    /// heuristic (`SIGNATURE_FRACTION` / `COMMENT_STRIPPED_FRACTION`) because
    /// its source file could not be read.
    #[serde(default)]
    pub used_fallback: bool,
}

/// Aggregate cost of one node layer in the active context selection.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextLayerSummary {
    pub layer: NodeLayer,
    pub nodes: usize,
    pub tokens: usize,
    pub files: usize,
    /// True when one or more nodes in this layer fell back to a fractional
    /// heuristic because its source file could not be read.
    #[serde(default)]
    pub used_fallback: bool,
}

/// Aggregate cost for one source category in the active context.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextSourceSummary {
    pub nodes: usize,
    pub tokens: usize,
    pub files: usize,
    /// True when one or more nodes in this bucket fell back to a fractional
    /// heuristic because its source file could not be read.
    #[serde(default)]
    pub used_fallback: bool,
}

/// Serializable snapshot of the composer's current selection and cost.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextSummary {
    pub mode: ContextMode,
    pub included: Vec<String>,
    pub estimated_tokens: usize,
    /// True when one or more included nodes fell back to a fractional
    /// heuristic (`SIGNATURE_FRACTION` / `COMMENT_STRIPPED_FRACTION`) because
    /// its source file could not be read.
    #[serde(default)]
    pub used_fallback: bool,
    pub production: ContextSourceSummary,
    pub tests: ContextSourceSummary,
    pub examples: ContextSourceSummary,
    pub file_partition_complete: bool,
    pub production_files_with_inline_tests: usize,
    pub inline_test_ranges: usize,
    pub inline_test_lines: usize,
    pub layers: Vec<ContextLayerSummary>,
}

pub struct ContextComposer {
    graph: Graph,
    mode: ContextMode,
    included: Vec<String>,
    /// Project root the measured tier projections read sources from (skeleton /
    /// comment-strip). Defaults to the process current directory — the evolve
    /// server runs from the project root (same convention as
    /// `envelope::build_envelope`).
    root: PathBuf,
    /// Measured per-node `(tokens, used_fallback)` projections, cached per
    /// (projection class, node id) for the composer's lifetime (one graph
    /// revision) so repeated estimates do not re-read sources — mirrors
    /// `TierMeasurer`.
    projection_cache: Mutex<HashMap<(ProjectionClass, String), (usize, bool)>>,
}

impl ContextComposer {
    pub fn new(graph: Graph) -> Self {
        Self {
            graph,
            mode: ContextMode::Lite,
            included: Vec::new(),
            root: std::env::current_dir().unwrap_or_default(),
            projection_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Construct with an explicit project root, so measured projections read
    /// sources from a known location. The server runs from the project root
    /// (and `new` picks up the cwd); tests point this at a fixture dir.
    pub fn with_root(graph: Graph, root: impl Into<PathBuf>) -> Self {
        Self {
            graph,
            mode: ContextMode::Lite,
            included: Vec::new(),
            root: root.into(),
            projection_cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_mode(&mut self, mode: ContextMode) {
        self.included = self.included_for(&mode);
        self.mode = mode;
    }

    /// Apply a hand-picked component selection as the active context.
    /// Unknown ids are dropped, duplicates collapsed; the mode becomes
    /// `Custom` (even when empty).
    pub fn set_custom(&mut self, ids: Vec<String>) {
        let known: std::collections::HashSet<&str> =
            self.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        let mut seen = std::collections::HashSet::new();
        self.included = ids
            .into_iter()
            .filter(|id| known.contains(id.as_str()) && seen.insert(id.clone()))
            .collect();
        self.mode = ContextMode::Custom;
    }

    /// The node ids a given mode would include, without changing active state.
    fn included_for(&self, mode: &ContextMode) -> Vec<String> {
        match mode {
            ContextMode::Map | ContextMode::Lite | ContextMode::Compact | ContextMode::Full => self
                .graph
                .nodes
                .iter()
                .filter(|node| node.layer == NodeLayer::Code)
                .map(|n| n.id.clone())
                .collect(),
            ContextMode::FullExtended => self
                .graph
                .nodes
                .iter()
                .filter(|node| matches!(node.layer, NodeLayer::Code | NodeLayer::Test))
                .map(|node| node.id.clone())
                .collect(),
            ContextMode::Preset(name) => vec![name.clone()],
            // Custom: the composer's current hand-picked list is the source of
            // truth — there is no rule to recompute it from.
            ContextMode::Custom => self.included.clone(),
        }
    }

    /// Node count and estimated token size of each selectable mode, computed
    /// without mutating the active selection — used to show the cost of each
    /// option in the context picker.
    pub fn mode_sizes(&self) -> Vec<ContextModeSize> {
        [
            ContextMode::Lite,
            ContextMode::Compact,
            ContextMode::Full,
            ContextMode::FullExtended,
        ]
        .into_iter()
        .map(|mode| {
            let included = self.included_for(&mode);
            let mut tokens = 0usize;
            let mut used_fallback = false;
            for node in self
                .graph
                .nodes
                .iter()
                .filter(|node| included.contains(&node.id))
            {
                let (node_tokens, fallback) = self.projected_tokens_with_fallback(node, &mode);
                tokens += node_tokens;
                used_fallback |= fallback;
            }
            ContextModeSize {
                mode: mode.name().to_string(),
                nodes: included.len(),
                tokens,
                used_fallback,
            }
        })
        .collect()
    }

    pub fn mode_name(&self) -> &'static str {
        self.mode.name()
    }

    pub fn mode(&self) -> &ContextMode {
        &self.mode
    }

    /// Estimated token cost of the currently included nodes.
    ///
    /// Measured per-node projections when sources are readable (skeleton for
    /// Lite/Custom `.rs`, comment-stripped for Compact — the same projections
    /// the envelope renders); per-node fallbacks only when a source cannot be
    /// read (included content never estimates to zero).
    pub fn estimate_tokens(&self) -> usize {
        self.estimate_tokens_with_fallback().0
    }

    /// Estimated token cost plus whether any included node used a fractional
    /// fallback because its source file could not be read.
    pub fn estimate_tokens_with_fallback(&self) -> (usize, bool) {
        if matches!(self.mode, ContextMode::Map) {
            let map = super::map::build_map(&self.graph, &self.root);
            return (map.map_tokens, map.had_unreadable_nodes);
        }
        let mut total = 0usize;
        let mut used_fallback = false;
        for node in self
            .graph
            .nodes
            .iter()
            .filter(|n| self.included.contains(&n.id))
        {
            let (tokens, fallback) = self.projected_tokens_with_fallback(node, &self.mode);
            total += tokens;
            used_fallback |= fallback;
        }
        (total, used_fallback)
    }

    pub fn included_nodes(&self) -> Vec<String> {
        self.included.clone()
    }

    /// Token and file totals for each layer represented in the active context.
    pub fn layer_summaries(&self) -> Vec<ContextLayerSummary> {
        [
            NodeLayer::Code,
            NodeLayer::Auxiliary,
            NodeLayer::Test,
            NodeLayer::Concept,
            NodeLayer::Preset,
        ]
        .into_iter()
        .filter_map(|layer| {
            let nodes: Vec<_> = self
                .graph
                .nodes
                .iter()
                .filter(|node| node.layer == layer && self.included.contains(&node.id))
                .collect();
            (!nodes.is_empty()).then(|| {
                let (tokens, used_fallback) =
                    if matches!(self.mode, ContextMode::Map) && layer == NodeLayer::Code {
                        let map = super::map::build_map(&self.graph, &self.root);
                        (map.map_tokens, map.had_unreadable_nodes)
                    } else {
                        let mut total = 0usize;
                        let mut fallback = false;
                        for node in &nodes {
                            let (node_tokens, node_fallback) =
                                self.projected_tokens_with_fallback(node, &self.mode);
                            total += node_tokens;
                            fallback |= node_fallback;
                        }
                        (total, fallback)
                    };
                ContextLayerSummary {
                    layer,
                    nodes: nodes.len(),
                    tokens,
                    files: nodes.iter().map(|node| node.files).sum(),
                    used_fallback,
                }
            })
        })
        .collect()
    }

    pub fn summary(&self) -> ContextSummary {
        let mut production = ContextSourceSummary::default();
        let mut tests = ContextSourceSummary::default();
        let mut examples = ContextSourceSummary::default();
        let mut production_files_with_inline_tests = 0usize;
        let mut inline_test_ranges = 0usize;
        let mut inline_test_lines = 0usize;

        for node in self
            .graph
            .nodes
            .iter()
            .filter(|node| self.included.contains(&node.id))
        {
            let bucket = if node.layer == NodeLayer::Code {
                &mut production
            } else if node.layer == NodeLayer::Test && node.id.starts_with("example::") {
                &mut examples
            } else if node.layer == NodeLayer::Test {
                &mut tests
            } else {
                continue;
            };
            let (node_tokens, node_fallback) =
                self.projected_tokens_with_fallback(node, &self.mode);
            bucket.nodes += 1;
            bucket.tokens += node_tokens;
            bucket.files += node.files;
            bucket.used_fallback |= node_fallback;
            if node.layer == NodeLayer::Code && node.inline_test_ranges > 0 {
                production_files_with_inline_tests += 1;
                inline_test_ranges += node.inline_test_ranges;
                inline_test_lines += node.inline_test_lines;
            }
        }

        let (estimated_tokens, used_fallback) = self.estimate_tokens_with_fallback();
        if matches!(self.mode, ContextMode::Map) {
            production.tokens = estimated_tokens;
            production.used_fallback = used_fallback;
        }

        ContextSummary {
            mode: self.mode.clone(),
            included: self.included.clone(),
            estimated_tokens,
            used_fallback,
            production,
            tests,
            examples,
            file_partition_complete: production_files_with_inline_tests == 0,
            production_files_with_inline_tests,
            inline_test_ranges,
            inline_test_lines,
            layers: self.layer_summaries(),
        }
    }

    /// Per-node projected token count for `mode`, matching what the envelope
    /// ships (`envelope.rs`) so the composer's cost view converges with the
    /// shipped bytes instead of a blind fraction:
    ///
    /// - Lite/Custom `.rs` nodes: the measured skeleton (`extract_rust_skeleton`),
    ///   the exact projection the envelope renders.
    /// - Compact: the measured comment-stripped source
    ///   (`estimate_content_tokens(reduce_source(...))`).
    /// - non-`.rs` Lite/Custom nodes ship verbatim, so their measured
    ///   scan-time count is used directly.
    ///
    /// The fractional constants (`SIGNATURE_FRACTION`,
    /// `COMMENT_STRIPPED_FRACTION`) are now per-node fallbacks only,
    /// consulted when a node's source file cannot be read — the same
    /// fallback-only role they play in `context_fit::TierMeasurer`.
    fn projected_tokens_with_fallback(&self, node: &Node, mode: &ContextMode) -> (usize, bool) {
        let (total, zero_tokens_fallback) =
            estimate_node_tokens_with_fallback(node.tokens, node.lines);
        let code_tokens = total.saturating_sub(node.inline_test_tokens);
        match mode {
            // Map: a compiled component-index artifact, not a per-node projection.
            // Its real resident cost is measured by `evolve::map` in
            // `estimate_tokens` / `summary`; per node it contributes 0.
            ContextMode::Map => (0, false),
            // Lite: interface signatures only — the smallest useful tier.
            // Custom selections also load at skeleton detail, so they cost the
            // same. Exception: non-.rs sources have no skeleton and ship verbatim
            // in both modes (see envelope.rs), so they cost their full content
            // here too — measured from disk when readable, falling back to
            // scan-time `code_tokens` with `used_fallback = true` when unreadable
            // or when `node.tokens == 0`.
            ContextMode::Lite | ContextMode::Custom => {
                if node
                    .path
                    .as_deref()
                    .is_some_and(|path| path.ends_with(".rs"))
                {
                    self.measured_or_fallback(
                        node,
                        ProjectionClass::Lite,
                        |path, src| extract_rust_skeleton(path, src).token_count,
                        (code_tokens as f64 * SIGNATURE_FRACTION).round() as usize,
                    )
                } else {
                    self.measured_or_fallback(
                        node,
                        ProjectionClass::Verbatim,
                        |_, src| estimate_content_tokens(src),
                        code_tokens,
                    )
                }
            }
            // Compact: full code with comments stripped, for smaller models.
            ContextMode::Compact => self.measured_or_fallback(
                node,
                ProjectionClass::Compact,
                |_, src| estimate_content_tokens(&reduce_source(src)),
                (code_tokens as f64 * COMMENT_STRIPPED_FRACTION).round() as usize,
            ),
            ContextMode::Full => (code_tokens, zero_tokens_fallback),
            _ => (total, zero_tokens_fallback),
        }
    }

    /// The measured projection for `node`, read from disk under `self.root`
    /// and cached per (projection class, node id) so repeat estimates do not
    /// re-read sources (mirrors `TierMeasurer`'s per-mode cache). The
    /// per-node `fallback` is consulted only when the source cannot be read.
    fn measured_or_fallback(
        &self,
        node: &Node,
        class: ProjectionClass,
        project: impl FnOnce(&Path, &str) -> usize,
        fallback: usize,
    ) -> (usize, bool) {
        let key = (class, node.id.clone());
        if let Some(cached) = self.cache_lock().get(&key).copied() {
            return cached;
        }
        let value = match node.path.as_deref() {
            Some(rel)
                if !Path::new(rel).is_absolute()
                    && Path::new(rel)
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))) =>
            {
                match super::graph::read_broad_discovery_utf8(&self.root.join(rel)) {
                    Ok(src) => (project(Path::new(rel), &src), false),
                    Err(_) => (fallback, true),
                }
            }
            _ => (fallback, true),
        };
        self.cache_lock().insert(key, value);
        value
    }

    /// Lock the measurement cache, tolerating a panicked prior holder: the
    /// cache is disposable, so a poisoned lock must never wedge estimates.
    fn cache_lock(&self) -> MutexGuard<'_, HashMap<(ProjectionClass, String), (usize, bool)>> {
        self.projection_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn estimate_node_tokens_with_fallback(tokens: usize, lines: usize) -> (usize, bool) {
    if tokens > 0 {
        (tokens, false)
    } else {
        // Per-node fallback for nodes the scan could not measure: a
        // lines-times-factor estimate, floor 1 so included content never
        // estimates to zero, with `used_fallback = true` so `fits_context_window`
        // never treats the heuristic as a measured total.
        ((lines * TOKENS_PER_LINE).max(1), true)
    }
}

/// Per-node fallback: fraction of a file's implementation tokens that its
/// public-signature skeleton occupies (measured tree-wide at ~18%). Used ONLY
/// when a `.rs` node's source cannot be read for the measured skeleton —
/// never as a live projection (see [`ContextComposer::projected_tokens_with_fallback`]).
const SIGNATURE_FRACTION: f64 = 0.18;
/// Per-node fallback: fraction remaining after stripping comments (measured
/// at ~82%). Used ONLY when a node's source cannot be read for the measured
/// comment-stripped projection — never as a live projection.
const COMMENT_STRIPPED_FRACTION: f64 = 0.82;

#[cfg(test)]
#[path = "../../tests/unit/evolve/context_custom_test.rs"]
mod context_custom_test;
