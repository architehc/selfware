//! Auto-fitting the context tier to the model's window.
//!
//! `RequestedMode` is what config and the HTTP API ask for (`auto` or a pinned
//! tier). `fit_tier` resolves `auto` to the richest concrete tier whose
//! *measured* token size fits the usable budget. Reduced tiers are measured by
//! really projecting the sources (strip comments / skeleton / component map),
//! never by fixed fractions — the fractions remain only as per-node fallbacks
//! when a file cannot be read.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;

use super::context_reduce::reduce_source;
use super::map::build_map;
use super::skeleton::extract_rust_skeleton;
use super::{ContextMode, Graph, NodeLayer};

/// What the operator asked for: automatic fitting or a pinned tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestedMode {
    Auto,
    Fixed(ContextMode),
}

impl RequestedMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "map" => Ok(Self::Fixed(ContextMode::Map)),
            "lite" => Ok(Self::Fixed(ContextMode::Lite)),
            "compact" | "skeleton" => Ok(Self::Fixed(ContextMode::Compact)),
            "full" => Ok(Self::Fixed(ContextMode::Full)),
            "full_extended" => Ok(Self::Fixed(ContextMode::FullExtended)),
            other => Err(format!(
                "unknown context mode '{other}' \
                 (expected auto|map|lite|compact|full|full_extended)"
            )),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(mode) => mode.name(),
        }
    }
}

/// Token budget for one composed context, derived from the model window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitBudget {
    pub context_length: usize,
    pub output_reserve: usize,
    pub fit_ratio: f64,
}

impl FitBudget {
    /// `output_reserve` follows the server's existing convention
    /// (`evolve/server.rs:117`): `max_tokens.min(context_length / 4)`.
    pub fn new(context_length: usize, max_tokens: usize, fit_ratio: f64) -> Self {
        Self {
            context_length,
            output_reserve: max_tokens.min(context_length / 4),
            fit_ratio,
        }
    }

    /// Construct a [`FitBudget`] from measured prompt framing overhead rather
    /// than the legacy `0.70` ratio and `context_length / 4` output cap:
    /// - When `explicit_fit_ratio` is `Some(ratio)` (user explicitly configured
    ///   `context_fit_ratio`), delegates to [`Self::new`].
    /// - When `explicit_fit_ratio` is `None`, reserves
    ///   `max_tokens.min(context_length / 2) + overhead_tokens` with `fit_ratio = 1.0`
    ///   so [`Self::usable`] yields
    ///   `context_length.saturating_sub(max_tokens.min(context_length / 2)).saturating_sub(overhead_tokens)`.
    pub fn from_measured_overhead(
        context_length: usize,
        max_tokens: usize,
        overhead_tokens: usize,
        explicit_fit_ratio: Option<f64>,
    ) -> Self {
        if let Some(ratio) = explicit_fit_ratio {
            Self::new(context_length, max_tokens, ratio)
        } else {
            let effective_output = max_tokens.min(context_length / 2);
            let output_reserve = effective_output
                .saturating_add(overhead_tokens)
                .min(context_length);
            Self {
                context_length,
                output_reserve,
                fit_ratio: 1.0,
            }
        }
    }

    /// Tokens the composed context may occupy.
    pub fn usable(&self) -> usize {
        (self.context_length.saturating_sub(self.output_reserve) as f64 * self.fit_ratio) as usize
    }
}

/// The tier ladder, richest first.
pub const TIER_LADDER: [ContextMode; 5] = [
    ContextMode::FullExtended,
    ContextMode::Full,
    ContextMode::Compact,
    ContextMode::Lite,
    ContextMode::Map,
];

/// Result of fitting the tier ladder to a budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitOutcome {
    pub mode: ContextMode,
    pub measured_tokens: usize,
    pub budget_tokens: usize,
    /// True when one or more unreadable nodes fell back to a fractional
    /// heuristic (`SIGNATURE_FRACTION` / `COMMENT_STRIPPED_FRACTION`) instead
    /// of a measured source projection.
    pub used_fallback: bool,
    /// True only when the selected tier's measured size fits the budget without
    /// relying on a fractional fallback (`!used_fallback && measured_tokens <= budget_tokens`).
    /// False when even the smallest tier (Map) exceeds the budget or when an
    /// unreadable source forced a heuristic fallback — the caller must surface
    /// that as a warning, never silently truncate or render an unverified green.
    pub fits: bool,
}

impl FitOutcome {
    /// Returns `Some(measured_tokens)` only when no fractional fallback was used.
    pub fn exact_measured_tokens(&self) -> Option<usize> {
        (!self.used_fallback).then_some(self.measured_tokens)
    }
}

/// Per-node fallback fractions (measured tree-wide) used only when a node's
/// source file cannot be read.
const SIGNATURE_FRACTION: f64 = 0.18;
const COMMENT_STRIPPED_FRACTION: f64 = 0.82;

/// Measures the real token cost of each concrete tier for one graph snapshot.
///
/// Full/FullExtended come from scan-time token counts (no I/O). Compact, Lite
/// and Map read and project sources on first request and cache the result for
/// the lifetime of the measurer (one graph revision).
pub struct TierMeasurer<'a> {
    graph: &'a Graph,
    root: &'a Path,
    cache: RefCell<HashMap<&'static str, (usize, bool)>>,
    io_reads: Cell<usize>,
}

impl<'a> TierMeasurer<'a> {
    pub fn new(graph: &'a Graph, root: &'a Path) -> Self {
        Self {
            graph,
            root,
            cache: RefCell::new(HashMap::new()),
            io_reads: Cell::new(0),
        }
    }

    /// Number of source files actually read (observability for tests/logs).
    pub fn io_reads(&self) -> usize {
        self.io_reads.get()
    }

    pub fn measure(&self, mode: &ContextMode) -> usize {
        self.measure_with_fallback(mode).0
    }

    /// Measure `mode` and report `(tokens, used_fallback)`, where `used_fallback`
    /// is true iff an unreadable node fell back to `SIGNATURE_FRACTION` or
    /// `COMMENT_STRIPPED_FRACTION`.
    pub fn measure_with_fallback(&self, mode: &ContextMode) -> (usize, bool) {
        match mode {
            ContextMode::FullExtended => self.measured_full_extended(),
            ContextMode::Full => self.measured_full(),
            ContextMode::Compact => self.cached("compact", Self::measure_compact),
            ContextMode::Lite => self.cached("lite", Self::measure_lite),
            ContextMode::Custom => self.cached("custom", Self::measure_custom),
            ContextMode::Map => self.cached("map", Self::measure_map),
            ContextMode::Preset(_) => self.measured_full(),
        }
    }

    fn cached(&self, key: &'static str, f: fn(&Self) -> (usize, bool)) -> (usize, bool) {
        if let Some(hit) = self.cache.borrow().get(key) {
            return *hit;
        }
        let value = f(self);
        self.cache.borrow_mut().insert(key, value);
        value
    }

    fn measured_full_extended(&self) -> (usize, bool) {
        let mut total = 0usize;
        let mut used_fallback = false;
        for n in self
            .graph
            .nodes
            .iter()
            .filter(|n| matches!(n.layer, NodeLayer::Code | NodeLayer::Test))
        {
            if n.tokens == 0 {
                used_fallback = true;
            }
            total += n.tokens;
        }
        (total, used_fallback)
    }

    fn measured_full(&self) -> (usize, bool) {
        let mut total = 0usize;
        let mut used_fallback = false;
        for n in self
            .graph
            .nodes
            .iter()
            .filter(|n| n.layer == NodeLayer::Code)
        {
            if n.tokens == 0 {
                used_fallback = true;
            }
            total += n.tokens.saturating_sub(n.inline_test_tokens);
        }
        (total, used_fallback)
    }

    fn read_node_source(&self, node: &super::Node) -> Option<(String, String)> {
        let rel = node.path.as_deref()?;
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || !rel_path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
        let src = super::graph::read_broad_discovery_utf8(&self.root.join(rel_path)).ok()?;
        self.io_reads.set(self.io_reads.get() + 1);
        Some((rel.to_string(), src))
    }

    fn measure_compact(&self) -> (usize, bool) {
        let mut total = 0usize;
        let mut used_fallback = false;
        for node in self
            .graph
            .nodes
            .iter()
            .filter(|n| n.layer == NodeLayer::Code)
        {
            let code_tokens = node.tokens.saturating_sub(node.inline_test_tokens);
            total += match self.read_node_source(node) {
                Some((_, src)) => crate::token_count::estimate_content_tokens(&reduce_source(&src)),
                None => {
                    used_fallback = true;
                    (code_tokens as f64 * COMMENT_STRIPPED_FRACTION).round() as usize
                }
            };
        }
        (total, used_fallback)
    }

    fn measure_lite(&self) -> (usize, bool) {
        let mut total = 0usize;
        let mut used_fallback = false;
        for node in self
            .graph
            .nodes
            .iter()
            .filter(|n| n.layer == NodeLayer::Code)
        {
            let code_tokens = node.tokens.saturating_sub(node.inline_test_tokens);
            let is_rust = node
                .path
                .as_deref()
                .is_some_and(|path| path.ends_with(".rs"));
            // Non-.rs Code nodes ship VERBATIM in Lite (the envelope's
            // verbatim arm — only Rust has a skeleton), so their measured
            // cost is the full content. The 0.18 signature fraction
            // understated them and let auto-fit pick a Lite tier whose
            // shipped bytes then overflowed the budget.
            if !is_rust {
                match self.read_node_source(node) {
                    Some((_, src)) => {
                        total += crate::token_count::estimate_content_tokens(&src);
                    }
                    None => {
                        used_fallback = true;
                        total += code_tokens;
                    }
                }
                continue;
            }
            total += match self.read_node_source(node) {
                Some((rel, src)) => extract_rust_skeleton(Path::new(&rel), &src).token_count,
                None => {
                    used_fallback = true;
                    (code_tokens as f64 * SIGNATURE_FRACTION).round() as usize
                }
            };
        }
        (total, used_fallback)
    }

    fn measure_custom(&self) -> (usize, bool) {
        let mut aux_tokens = 0usize;
        let mut aux_fallback = false;
        for n in self
            .graph
            .nodes
            .iter()
            .filter(|n| n.layer == NodeLayer::Auxiliary)
        {
            match self.read_node_source(n) {
                Some((_, src)) => {
                    aux_tokens += crate::token_count::estimate_content_tokens(&src);
                }
                None => {
                    aux_fallback = true;
                }
            }
        }
        let (lite_tokens, lite_fallback) = self.cached("lite", Self::measure_lite);
        (lite_tokens + aux_tokens, lite_fallback || aux_fallback)
    }

    fn measure_map(&self) -> (usize, bool) {
        let map = build_map(self.graph, self.root);
        (map.map_tokens, map.had_unreadable_nodes)
    }
}

/// Resolve `auto`: the richest tier whose measured size fits `budget.usable()`.
///
/// A tier whose size depends on a fractional heuristic fallback (`used_fallback`)
/// is never reported as `fits: true` (honest status, AGENTS.md §3/§4).
pub fn fit_tier(measurer: &TierMeasurer, budget: &FitBudget) -> FitOutcome {
    let usable = budget.usable();
    for mode in TIER_LADDER {
        let (measured, used_fallback) = measurer.measure_with_fallback(&mode);
        if measured <= usable {
            return FitOutcome {
                mode,
                measured_tokens: measured,
                budget_tokens: usable,
                used_fallback,
                fits: !used_fallback && measured <= usable,
            };
        }
    }
    let (map_tokens, map_fallback) = measurer.measure_with_fallback(&ContextMode::Map);
    FitOutcome {
        mode: ContextMode::Map,
        measured_tokens: map_tokens,
        budget_tokens: usable,
        used_fallback: map_fallback,
        fits: false,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/evolve/context_fit_test.rs"]
mod context_fit_test;
