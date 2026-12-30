//! Self-evolution context selector.
//!
//! Provides a layered graph view of the codebase, context loading modes,
//! and action execution with git branch isolation.

pub mod actions;
// Apply staging rides on shadow worktrees from `evolution::ast_tools`, so it
// exists only with the self-improvement feature; without it the module and
// its server routes are compiled out (keeps no-default-features builds green).
#[cfg(feature = "self-improvement")]
pub mod apply;
pub mod assistant;
pub mod ast;
pub mod ast_scaffold;
pub mod clusters;
pub mod compiler_repair;
pub mod context;
pub mod context_fit;
pub mod context_reduce;
pub mod context_selector;
pub mod context_trust;
pub mod dead_code;
pub mod dedup;
pub mod deletion;
pub mod diagnostics;
pub mod envelope;
pub mod expansion;
pub mod fn_dedup;
pub mod git;
pub mod graph;
pub mod graph_cache;
pub mod graph_index;
pub mod graphrag;
pub mod ide;
pub mod logical;
pub mod map;
pub mod module_graph;
// Scores arms with the evolution protected-path policy and the daemon's
// test-summary parser, so it exists only with the self-improvement feature.
#[cfg(feature = "self-improvement")]
pub mod multi_arm_runner;
pub mod ontology;
pub mod pair_suggest;
pub mod persona;
pub mod presets;
pub mod quality;
pub mod readiness;
pub mod server;
pub mod skeleton;
pub mod structure;
pub mod summary;
pub mod symbols;
pub mod xray;

#[cfg(feature = "self-improvement")]
pub use crate::evolution;
pub use actions::{Action, ActionEngine, ActionResult};
#[cfg(feature = "self-improvement")]
pub use apply::{ApplyRegistry, ApplyRun, ApplyStatus};
pub use assistant::{ActionHop, GroundedClaim, GroundedRecommendation, GroundingEvidence};
pub use ast::{AstAnalyzer, AstNode};
pub use ast_scaffold::{validate_rust_syntax, AstSyntaxError};
pub use clusters::{cluster_of, clustered, ClusteredGraph};
pub use compiler_repair::{
    DiagnosticRepairEngine, MachineApplicableFix, RepairApplication, RepairLoopOutcome, RepairStop,
    SkippedFix,
};
pub use context::{
    ContextComposer, ContextLayerSummary, ContextMode, ContextModeSize, ContextSourceSummary,
    ContextSummary,
};
pub use context_fit::{fit_tier, FitBudget, FitOutcome, RequestedMode, TierMeasurer, TIER_LADDER};
pub use context_reduce::{dedup_context, reduce_source, strip_cfg_test_blocks, strip_comments};
pub use context_selector::{select as select_context, ContextSelection, SelectedFile, TaskKind};
pub use context_trust::{
    analyze_source, scan_injection, GateDecision, InjectionFinding, SourceKind, TrustLevel,
    TrustReport,
};
pub use dead_code::{DeadCodeAnalyzer, DeadSymbol};
pub use dedup::{jaccard, DeduplicationAnalyzer, DuplicateKind, DuplicatePair};
pub use deletion::{
    preview_deletion, DeletionPreview, DeletionTarget, ImpactEdge, VerificationStep,
};
pub use diagnostics::{
    AnalysisKind, AnalysisReport, CompilerDiagnostic, DiagnosticSpan, DiagnosticsEngine,
};
pub use envelope::{build_envelope, ContextEnvelope, ProjectedDocument};
pub use fn_dedup::{DuplicateFnPair, FnDedupAnalyzer, FnLocation};
pub use git::{BranchResult, GitEngine, GitFileState, GitStatusReport};
pub use graph::GraphBuilder;
pub use graph_cache::shared_graph_index;
pub use graph_index::{GraphIndex, Metric};
pub use graphrag::{GraphRag, GroundedFact};
pub use ide::{DocumentSnapshot, FileClass, FileInfo, IdeEngine, WriteResult};
pub use logical::{build_logical_model, Capability, LogicalEdge, LogicalModel};
pub use map::{
    build_map, expand as expand_component, orientation as workspace_orientation, ComponentCard,
    ContextMap,
};
pub use module_graph::{
    from_lib_rs as parse_module_manifest, module_path, ModuleDecl, ModuleManifest, ReExport,
};
#[cfg(feature = "self-improvement")]
pub use multi_arm_runner::{
    ArmEvaluation, ArmMeasurement, BaselineSummary, MultiArmConfig, MultiArmEvolutionRunner,
    MultiArmReport, OptimizationArm,
};
pub use ontology::{validate_graph, DanglingEdge, OntologyStore, ValidationReport};
pub use pair_suggest::{
    connected_pairs, pair_context, suggest_prompt, ComponentPair, SUGGEST_SYSTEM,
};
pub use persona::ComponentPersona;
pub use presets::{preset, presets, render_prompt as render_preset_prompt, Preset};
pub use quality::{cyclomatic_complexity, dead_code_ratio, QualityAnalyzer};
pub use readiness::{
    DeterministicRecommendation, GateEvidence, GateState, ReadinessEngine, ReadinessGate,
    ReadinessReport, RecommendationHop,
};
pub use server::EvolveServer;
pub use skeleton::{extract_rust_skeleton, FileSkeleton, SkeletonItem};
pub use structure::{ClassEntry, FileStructure, Method, StructureAnalyzer};
pub use summary::{compile_structural_summary, StructuralSummary, SummaryEvidence};
pub use symbols::{extract_pub_symbols, SymbolDecl};
pub use xray::{ConceptIndex, ConceptRef, ConceptXray, DefinitionSite, RelatedConcept};

use anyhow::Result;

/// Build the evolve graph from `src/`, persist it via the ontology store,
/// and serve it over HTTP.
pub async fn run_self_evolve(port: u16) -> Result<()> {
    run_self_evolve_with_config(port, &crate::config::Config::default()).await
}

/// Run self-evolve with the already resolved CLI configuration so grounded
/// reviews use the same endpoint, model, limits, and protected credential.
pub async fn run_self_evolve_with_config(port: u16, config: &crate::config::Config) -> Result<()> {
    let project_root = std::fs::canonicalize(".")?;
    let builder = GraphBuilder::new(project_root.join("src"));
    let graph = builder.scan_src()?;
    let server = EvolveServer::with_config(graph, &project_root, config)?;
    server.save_graph()?;
    server.start(port).await
}

/// A layered graph of code components and concept clusters.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Node {
    pub id: String,
    pub layer: NodeLayer,
    pub path: Option<String>,
    pub tokens: usize,
    pub lines: usize,
    pub files: usize,
    pub coverage: Option<f64>,
    #[serde(rename = "dead_code_annotation_ratio", alias = "dead_code_ratio")]
    pub dead_code_ratio: Option<f64>,
    pub warning_count: Option<usize>,
    pub complexity: Option<f64>,
    #[serde(default)]
    pub inline_test_ranges: usize,
    #[serde(default)]
    pub inline_test_lines: usize,
    #[serde(default)]
    pub inline_test_tokens: usize,
    /// Fine-grained content class for perspectives and honest token accounting:
    /// `rust_source`, `python_source`, `javascript_source`, `typescript_source`,
    /// `go_source`, `test`, `data`, `config`, `script`, `markup`, `vendored`,
    /// `generated`, or `other`. Defaults to `rust_source` for older graphs.
    #[serde(default = "default_classification")]
    pub classification: String,
    /// Symbol-level fields — present only on symbol nodes (schema v2).
    /// `Option` + serde defaults keep older YAMLs (file-level only) loading
    /// unchanged; no schema bump is needed because deserialization fills
    /// `None` when the fields are absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_kind: Option<String>,
    /// Id of the parent file node for symbol nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// 1-based inclusive (start, end) source lines for symbol nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_range: Option<(usize, usize)>,
}

fn default_classification() -> String {
    "rust_source".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum NodeLayer {
    Code,
    Test,
    Structure,
    Concept,
    Preset,
    /// Non-source repository files (data, config, scripts, vendored, generated).
    /// Excluded from code token tiers so counts reflect real source.
    Auxiliary,
    /// Function/type-level nodes inside a Rust source file (schema v2).
    /// Kept out of file-layer rollups (hotspots, clusters, context tiers) so
    /// file-level queries are unchanged unless a caller asks for symbols.
    Symbol,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub edge_type: EdgeType,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum EdgeType {
    Contains,
    DependsOn,
    Influences,
    Feedback,
    ContextIncluded,
    DuplicateOf,
    SimilarTo,
}

impl Node {
    pub fn code(id: &str, path: &str) -> Self {
        Self {
            id: id.to_string(),
            layer: NodeLayer::Code,
            path: Some(path.to_string()),
            tokens: 0,
            lines: 0,
            files: 0,
            coverage: None,
            dead_code_ratio: None,
            warning_count: None,
            complexity: None,
            inline_test_ranges: 0,
            inline_test_lines: 0,
            inline_test_tokens: 0,
            classification: default_classification(),
            symbol_kind: None,
            parent_id: None,
            line_range: None,
        }
    }

    pub fn test(id: &str, path: &str) -> Self {
        let mut node = Self::code(id, path);
        node.layer = NodeLayer::Test;
        node.classification = "test".to_string();
        node
    }

    /// A non-source repository file (data, config, script, vendored, generated).
    pub fn auxiliary(id: &str, path: &str, classification: &str) -> Self {
        let mut node = Self::code(id, path);
        node.layer = NodeLayer::Auxiliary;
        node.classification = classification.to_string();
        node
    }

    pub fn structure(id: &str) -> Self {
        let mut node = Self::code(id, "");
        node.layer = NodeLayer::Structure;
        node.path = None;
        node.classification = "structure".to_string();
        node
    }

    /// A symbol-level node inside a Rust source file (schema v2).
    /// `id` is `<parent_id>::<name>`; `path` mirrors the parent file so
    /// path-based lookups (expand, mirror rules) keep working.
    pub fn symbol(
        id: &str,
        parent_id: &str,
        kind: &str,
        path: &str,
        line_range: (usize, usize),
        tokens: usize,
    ) -> Self {
        let mut node = Self::code(id, path);
        node.layer = NodeLayer::Symbol;
        node.classification = "symbol".to_string();
        node.symbol_kind = Some(kind.to_string());
        node.parent_id = Some(parent_id.to_string());
        node.line_range = Some(line_range);
        node.tokens = tokens;
        node.lines = line_range.1.saturating_sub(line_range.0) + 1;
        node
    }
}

/// Files and directories that must NEVER be modified by any self-improvement or evolution loop.
pub const PROTECTED_PATHS: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    ".claude.md",
    ".selfware.md",
    "src/evolution/",
    "src/safety/",
    "src/evolve/",
    "src/agent/verification.rs",
    "src/agent/verification_scope.rs",
    "src/agent/checkpointing.rs",
    "src/agent/tool_dispatch/",
    "src/cognitive/rsi_orchestrator.rs",
    "src/cognitive/self_edit.rs",
    "src/cognitive/compilation_manager.rs",
    "src/testing/",
    "system_tests/",
    "tests/",
    "benches/",
    "formal/",
    "scripts/",
    "build.rs",
    "Cargo.toml",
    "Cargo.lock",
    "deny.toml",
    ".pre-commit-config.yaml",
    ".github/",
    "src/main.rs",
    ".selfware/",
    ".selfware/KILLSWITCH",
    ".selfware/skills/",
    ".selfware/commands/",
    ".selfware/skill-candidates/",
    ".selfware/attempts/",
    ".selfware/runs/",
    ".selfware/snapshots/",
    ".selfware/active_policy.json",
    ".selfware/active_evolution.lock",
    ".selfware/investigation_report_latest.md",
    ".admitted_ledger.json",
];

fn lexical_segments(path: &std::path::Path) -> Vec<String> {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let mut stack: Vec<String> = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if stack.last().is_some_and(|last| last != "..") {
                stack.pop();
            } else {
                stack.push("..".to_string());
            }
        } else {
            stack.push(part.to_string());
        }
    }
    stack
}

enum SymlinkResolution {
    Resolved(std::path::PathBuf),
    UnresolvableSymlink,
    None,
}

fn resolve_existing_symlink_ancestors(path: &std::path::Path) -> SymlinkResolution {
    resolve_existing_symlink_ancestors_bounded(path, 0)
}

fn resolve_existing_symlink_ancestors_bounded(
    path: &std::path::Path,
    depth: usize,
) -> SymlinkResolution {
    const MAX_SYMLINK_DEPTH: usize = 16;
    if depth >= MAX_SYMLINK_DEPTH {
        return SymlinkResolution::UnresolvableSymlink;
    }

    let mut cur = path;
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(meta) = std::fs::symlink_metadata(cur) {
            if meta.file_type().is_symlink() {
                if let Ok(mut canon) = cur.canonicalize() {
                    for seg in tail.into_iter().rev() {
                        canon.push(seg);
                    }
                    return SymlinkResolution::Resolved(canon);
                }
                // Dangling or chained symlink whose target does not exist yet:
                // resolve via `read_link` (joined onto parent if relative) and
                // re-append the remaining tail, failing closed if unreadable or
                // cyclic.
                let Ok(link_target) = std::fs::read_link(cur) else {
                    return SymlinkResolution::UnresolvableSymlink;
                };
                let mut joined = if link_target.is_absolute() {
                    link_target
                } else {
                    match cur.parent() {
                        Some(p) if !p.as_os_str().is_empty() => p.join(&link_target),
                        _ => link_target,
                    }
                };
                for seg in tail.into_iter().rev() {
                    joined.push(seg);
                }
                return match resolve_existing_symlink_ancestors_bounded(&joined, depth + 1) {
                    SymlinkResolution::Resolved(p) => SymlinkResolution::Resolved(p),
                    SymlinkResolution::UnresolvableSymlink => {
                        SymlinkResolution::UnresolvableSymlink
                    }
                    SymlinkResolution::None => SymlinkResolution::Resolved(joined),
                };
            } else if tail.is_empty() {
                if let Ok(canon) = cur.canonicalize() {
                    return SymlinkResolution::Resolved(canon);
                }
            } else {
                // Check whether any ancestor above `cur` is a symlink.
                let mut probe = cur.parent();
                let mut has_symlink_anc = false;
                while let Some(anc) = probe {
                    if anc.as_os_str().is_empty() {
                        break;
                    }
                    if std::fs::symlink_metadata(anc).is_ok_and(|m| m.file_type().is_symlink()) {
                        has_symlink_anc = true;
                        break;
                    }
                    probe = anc.parent();
                }
                if has_symlink_anc {
                    if let Ok(mut canon) = cur.canonicalize() {
                        for seg in tail.into_iter().rev() {
                            canon.push(seg);
                        }
                        return SymlinkResolution::Resolved(canon);
                    }
                    return SymlinkResolution::UnresolvableSymlink;
                }
            }
            return SymlinkResolution::None;
        }
        let Some(name) = cur.file_name() else {
            return SymlinkResolution::None;
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return SymlinkResolution::None;
        };
        cur = parent;
        if cur.as_os_str().is_empty() {
            return SymlinkResolution::None;
        }
    }
}

fn segments_match_protected(segments: &[String]) -> bool {
    if segments.is_empty() {
        return false;
    }
    PROTECTED_PATHS.iter().any(|protected| {
        let protected_norm = protected.trim_end_matches('/');
        let prot_segs: Vec<&str> = protected_norm
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if prot_segs.is_empty() || segments.len() < prot_segs.len() {
            return false;
        }
        segments.windows(prot_segs.len()).any(|window| {
            window
                .iter()
                .zip(prot_segs.iter())
                .all(|(seg, prot)| seg.eq_ignore_ascii_case(prot))
        })
    })
}

/// Shared protected-path check used by both `evolve` and `evolution` gates.
///
/// Matches component-by-component with ASCII case-insensitivity on both the
/// lexical path (catching not-yet-existing case variants such as
/// `src/Safety/new.rs` on case-insensitive volumes) and any canonicalized
/// on-disk / symlink-ancestor (including dangling symlink) resolution.
pub fn is_protected_path(path: &std::path::Path) -> bool {
    let raw = path.to_string_lossy();
    if raw.contains('"') {
        return true;
    }
    if raw.is_empty() {
        return false;
    }

    let lex = lexical_segments(path);
    if segments_match_protected(&lex) {
        return true;
    }

    let normalized = crate::safety::checker::normalize_path(path);
    if normalized != path && segments_match_protected(&lexical_segments(&normalized)) {
        return true;
    }

    match resolve_existing_symlink_ancestors(path) {
        SymlinkResolution::Resolved(resolved_anc) => {
            if segments_match_protected(&lexical_segments(&resolved_anc)) {
                return true;
            }
        }
        SymlinkResolution::UnresolvableSymlink => return true,
        SymlinkResolution::None => {}
    }

    false
}

#[cfg(test)]
mod protected_path_tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_to_protected_path_is_caught() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();

        // 1. Direct dangling symlink to non-existent `src/safety/new.rs` (relative target).
        let dangling_file = src_dir.join("innocent.rs");
        std::os::unix::fs::symlink("safety/new.rs", &dangling_file).unwrap();
        assert!(
            is_protected_path(&dangling_file),
            "dangling symlink pointing to src/safety/new.rs must be treated as protected"
        );

        // 2. Dangling symlink directory pointing to non-existent `src/safety`, queried with child `new.rs`.
        let dangling_dir = src_dir.join("alias_dir");
        std::os::unix::fs::symlink("safety", &dangling_dir).unwrap();
        assert!(
            is_protected_path(&dangling_dir.join("new.rs")),
            "child under dangling symlink dir pointing to src/safety must be treated as protected"
        );

        // 3. Cyclic symlink loop fails closed as protected.
        let loop_a = src_dir.join("loop_a");
        let loop_b = src_dir.join("loop_b");
        std::os::unix::fs::symlink(&loop_b, &loop_a).unwrap();
        std::os::unix::fs::symlink(&loop_a, &loop_b).unwrap();
        assert!(
            is_protected_path(&loop_a),
            "cyclic symlink must fail closed as protected"
        );

        // 4. Positive control: non-protected regular path remains unprotected.
        assert!(!is_protected_path(&src_dir.join("normal_module.rs")));
    }
}
