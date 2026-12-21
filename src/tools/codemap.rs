//! Code map tools for context-aware action planning.
//!
//! Provides three agent tools:
//! - `CodeMapTool` — generates the code map for a focused area, backed by the
//!   cached evolve graph (measured per-node tokens, real `DependsOn` edges)
//!   with a live measured fallback for files the graph misses or predates
//! - `ContextBudgetTool` — reports current context token budget usage
//! - `ContextActionTool` — estimates token/time cost of an action before executing

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::Tool;

// ---------------------------------------------------------------------------
// Global shared context budget tracker
// ---------------------------------------------------------------------------
//
// ContextMap and AgentMemory both track token usage independently. To avoid
// duplicate accounting and give tools like `context_budget` a single source of
// truth, the two subsystems publish their running totals into the atomic
// counters below. `read_budget` returns the combined view.

static MEMORY_USED_TOKENS: AtomicUsize = AtomicUsize::new(0);
static CONTEXT_MAP_USED_TOKENS: AtomicUsize = AtomicUsize::new(0);
static TOTAL_BUDGET: AtomicUsize = AtomicUsize::new(1_000_000); // 1M default
static FILES_IN_CONTEXT: AtomicUsize = AtomicUsize::new(0);

/// Publish the current conversation-memory token total.
pub fn update_memory_tokens(tokens: usize) {
    MEMORY_USED_TOKENS.store(tokens, Ordering::Relaxed);
}

/// Publish the current context-map (loaded files) token total.
pub fn update_context_map_tokens(tokens: usize) {
    CONTEXT_MAP_USED_TOKENS.store(tokens, Ordering::Relaxed);
}

/// Set the overall context token budget.
pub fn update_total_budget(budget: usize) {
    TOTAL_BUDGET.store(budget, Ordering::Relaxed);
}

/// Set the number of files currently loaded in context.
pub fn update_files_in_context(files: usize) {
    FILES_IN_CONTEXT.store(files, Ordering::Relaxed);
}

/// Update all budget counters at once (convenience for tests and diagnostics).
pub fn update_budget(used: usize, total: usize, files: usize) {
    CONTEXT_MAP_USED_TOKENS.store(used, Ordering::Relaxed);
    MEMORY_USED_TOKENS.store(0, Ordering::Relaxed);
    TOTAL_BUDGET.store(total, Ordering::Relaxed);
    FILES_IN_CONTEXT.store(files, Ordering::Relaxed);
}

/// Read the current combined budget snapshot.
fn read_budget() -> (usize, usize, usize) {
    (
        MEMORY_USED_TOKENS.load(Ordering::Relaxed)
            + CONTEXT_MAP_USED_TOKENS.load(Ordering::Relaxed),
        TOTAL_BUDGET.load(Ordering::Relaxed),
        FILES_IN_CONTEXT.load(Ordering::Relaxed),
    )
}

// ---------------------------------------------------------------------------
// Action cost model
// ---------------------------------------------------------------------------

/// Actions that can be performed on code, each with a characteristic token cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextAction {
    /// Signatures only — ~6% of file tokens
    Inspect,
    /// Full file read — 100% of file tokens
    ReadFull,
    /// Skeleton view — ~10% of file tokens
    ReadSkeleton,
    /// Edit cycle (read + edit + verify) — 150%
    Alter,
    /// Scaffold + implement + test — 200%
    BuildNew,
    /// cargo check output — ~30%
    Verify,
    /// cargo test output — ~40%
    Test,
    /// git diff + commit — ~20%
    Ship,
    /// git diff output — ~15%
    GitDiff,
}

impl ContextAction {
    /// Cost multiplier relative to full file token count.
    pub fn cost_multiplier(&self) -> f64 {
        match self {
            Self::Inspect => 0.06,
            Self::ReadFull => 1.0,
            Self::ReadSkeleton => 0.10,
            Self::Alter => 1.50,
            Self::BuildNew => 2.00,
            Self::Verify => 0.30,
            Self::Test => 0.40,
            Self::Ship => 0.20,
            Self::GitDiff => 0.15,
        }
    }

    /// Whether this action triggers a cargo subprocess.
    pub fn is_cargo_op(&self) -> bool {
        matches!(self, Self::Verify | Self::Test)
    }

    /// Parse from a string (case-insensitive).
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "inspect" => Some(Self::Inspect),
            "read" | "read_full" | "readfull" => Some(Self::ReadFull),
            "skeleton" | "read_skeleton" | "readskeleton" => Some(Self::ReadSkeleton),
            "alter" | "edit" => Some(Self::Alter),
            "build" | "build_new" | "buildnew" => Some(Self::BuildNew),
            "verify" | "check" => Some(Self::Verify),
            "test" => Some(Self::Test),
            "ship" | "commit" => Some(Self::Ship),
            "git_diff" | "gitdiff" | "diff" | "git" => Some(Self::GitDiff),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Fusion levels
// ---------------------------------------------------------------------------

/// How many components are involved in the operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FusionLevel {
    /// Single file operation
    Binary,
    /// File + its direct dependencies
    Trinary,
    /// File + deps + dependents (diamond pattern)
    Quaternary,
}

impl FusionLevel {
    /// Multiplier applied on top of the action cost.
    pub fn multiplier(&self) -> f64 {
        match self {
            Self::Binary => 1.0,
            Self::Trinary => 2.5,
            Self::Quaternary => 4.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Cost estimation
// ---------------------------------------------------------------------------

/// Default tokens-per-second processing rate for time estimates.
const DEFAULT_TOKENS_PER_SECOND: f64 = 3000.0;
/// I/O overhead per file in milliseconds.
const IO_OVERHEAD_MS: u64 = 500;
/// Cargo subprocess overhead in milliseconds.
const CARGO_OVERHEAD_MS: u64 = 2000;

/// Estimated cost of performing an action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionCostEstimate {
    pub estimated_tokens: usize,
    pub estimated_time_ms: u64,
    pub fits_in_budget: bool,
    pub recommended_depth: u8,
}

/// Stated fallback when a file cannot be read (nonexistent / unreadable) —
/// an explicit constant, not a byte-fraction estimate.
const UNREADABLE_FILE_FALLBACK_TOKENS: usize = 500;

/// Measured token cost of a file's content (AGENTS.md rule 4: token
/// accounting goes through `estimate_content_tokens`, never byte-fraction
/// heuristics). Falls back to [`UNREADABLE_FILE_FALLBACK_TOKENS`] when the
/// file cannot be read.
fn measure_file_tokens(path: &Path) -> usize {
    match crate::tools::file::read_to_string_capped(path, crate::tools::file::MAX_SOURCE_READ_SIZE)
    {
        Ok(content) => crate::token_count::estimate_content_tokens(&content),
        Err(_) => UNREADABLE_FILE_FALLBACK_TOKENS,
    }
}

/// Token base for a `context_action` estimate: the evolve graph's measured
/// node tokens when the cached graph covers the file and is not older than
/// it, else a live measured read. Returns (tokens, source) so the response
/// can say which path served the number (AGENTS.md rule 3).
fn file_token_base(root: &Path, target: &Path) -> (usize, &'static str) {
    if let Ok(index) = crate::evolve::graph_cache::shared_graph_index(root) {
        let graph_mtime = std::fs::metadata(crate::evolve::graph_cache::graph_path(root))
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let fresh = target
            .metadata()
            .and_then(|m| m.modified())
            .map(|mtime| mtime <= graph_mtime)
            .unwrap_or(false);
        if fresh {
            if let Ok(rel) = target.strip_prefix(root) {
                if let Some(rel) = rel.to_str() {
                    if let Some(node) = index
                        .graph
                        .nodes
                        .iter()
                        .find(|node| node.path.as_deref() == Some(rel))
                    {
                        return (node.tokens, "graph");
                    }
                }
            }
        }
    }
    (measure_file_tokens(target), "live")
}

/// Estimate the cost of an action on a target path.
pub fn estimate_action_cost(
    action: ContextAction,
    target: &Path,
    fusion: FusionLevel,
) -> ActionCostEstimate {
    estimate_action_cost_with_base(action, fusion, measure_file_tokens(target))
}

/// Cost math shared by the live-measure path and the graph-backed path.
fn estimate_action_cost_with_base(
    action: ContextAction,
    fusion: FusionLevel,
    base_tokens: usize,
) -> ActionCostEstimate {
    let token_cost =
        (base_tokens as f64 * action.cost_multiplier() * fusion.multiplier()).ceil() as usize;

    let file_count = match fusion {
        FusionLevel::Binary => 1u64,
        FusionLevel::Trinary => 3,
        FusionLevel::Quaternary => 6,
    };

    let time_ms = {
        let processing = (token_cost as f64 / DEFAULT_TOKENS_PER_SECOND * 1000.0).ceil() as u64;
        let io = file_count * IO_OVERHEAD_MS;
        let cargo = if action.is_cargo_op() {
            CARGO_OVERHEAD_MS
        } else {
            0
        };
        processing + io + cargo
    };

    let (used, total, _) = read_budget();
    let remaining = total.saturating_sub(used);

    // Recommend depth based on how much budget is available
    let recommended_depth = if token_cost * 3 < remaining {
        3
    } else if token_cost * 2 < remaining {
        2
    } else {
        1
    };

    ActionCostEstimate {
        estimated_tokens: token_cost,
        estimated_time_ms: time_ms,
        fits_in_budget: token_cost <= remaining,
        recommended_depth,
    }
}

// ---------------------------------------------------------------------------
// Code graph node (lightweight)
// ---------------------------------------------------------------------------

fn is_false(value: &bool) -> bool {
    !*value
}

/// A node in the code map graph.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeMapNode {
    pub path: String,
    pub kind: String, // "module", "file", "function", "struct", "enum", "trait"
    pub token_estimate: usize,
    pub children: Vec<String>,
    pub dependencies: Vec<String>,
    /// True when this file was served from a LIVE measured read (tokens and
    /// deps from current disk content) because the evolve graph was missing
    /// it or predates it — a stale graph number is never served as fresh
    /// (AGENTS.md rule 3). Absent (false) when the graph served the node.
    #[serde(default, skip_serializing_if = "is_false")]
    pub live: bool,
}

/// The evolve-graph overlay for the map walk: measured per-node tokens and
/// real `DependsOn` edges, looked up by repo-relative path. Built once per
/// `build_code_map` call; `None` when no graph exists (every file then
/// takes the live path).
struct GraphOverlay<'g> {
    index: &'g crate::evolve::GraphIndex,
    graph_mtime: std::time::SystemTime,
    by_path: HashMap<&'g str, &'g crate::evolve::Node>,
}

impl<'g> GraphOverlay<'g> {
    fn load(index: &'g crate::evolve::GraphIndex, root: &Path) -> Self {
        let graph_mtime = std::fs::metadata(crate::evolve::graph_cache::graph_path(root))
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let by_path = index
            .graph
            .nodes
            .iter()
            // File-level lookups only: symbol nodes carry their containing
            // file's path, and a last-write-wins collect lets one overwrite
            // the file node — serving a single symbol's tokens/deps as the
            // whole file's (external review of 6e231e2e, finding #6).
            // NodeLayer::Symbol is excluded from file-layer queries by design.
            .filter(|node| node.layer != crate::evolve::NodeLayer::Symbol)
            .filter_map(|node| node.path.as_deref().map(|path| (path, node)))
            .collect();
        Self {
            index,
            graph_mtime,
            by_path,
        }
    }

    /// Token cost + dependencies for one file: the graph's measured values
    /// when the graph covers the file and is not older than it; otherwise a
    /// live measured read whose held content also feeds the dependency scan
    /// (the fallback is per-file — no full re-walk, no second cache).
    fn tokens_and_deps(&self, path: &Path, rel: &str) -> (usize, Vec<String>, bool, bool) {
        let fresh = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .map(|mtime| mtime <= self.graph_mtime)
            .unwrap_or(false);
        if fresh {
            if let Some(node) = self.by_path.get(rel) {
                let deps = self
                    .index
                    .dependencies(&node.id)
                    .iter()
                    .map(|target| target.strip_prefix("crate::").unwrap_or(target).to_string())
                    .collect();
                return (node.tokens, deps, false, false);
            }
        }
        let content = read_safe_source_file(path);
        let unreadable = content.is_none();
        let tokens = content
            .as_deref()
            .map(crate::token_count::estimate_content_tokens)
            .unwrap_or(0);
        let deps = content.as_deref().map(extract_use_deps).unwrap_or_default();
        (tokens, deps, true, unreadable)
    }
}

/// Read a Rust source file through the `O_NOFOLLOW` + regular-file + `nlink == 1`
/// broad-discovery descriptor gate so neither symlinks nor hard links can smuggle
/// out-of-root or private-tree content into the code map.
fn read_safe_source_file(path: &Path) -> Option<String> {
    let file = crate::safety::source_context::open_broad_discovery_regular(path).ok()?;
    crate::tools::file::read_handle_to_string_capped(file, crate::tools::file::MAX_SOURCE_READ_SIZE)
        .ok()
}

fn is_regular_file_without_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
        .unwrap_or(false)
}

fn is_directory_without_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        .unwrap_or(false)
}

/// Resolve `focus` as a normal-component subpath under `src_root`, rejecting
/// absolute paths, `..` traversal, and any symlinked intermediate directory.
fn resolve_focus_subpath(src_root: &Path, focus: &str) -> Option<PathBuf> {
    use std::path::Component;
    let normalized = focus.replace("::", "/");
    let rel = Path::new(&normalized);
    let mut current = src_root.to_path_buf();
    let mut saw_normal = false;
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                if current.exists() && !is_directory_without_symlink(&current) {
                    return None;
                }
                current.push(seg);
                saw_normal = true;
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    saw_normal.then_some(current)
}

fn path_exists_or_inaccessible(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

#[derive(Default)]
struct CodeMapBuildResult {
    nodes: HashMap<String, CodeMapNode>,
    focus_found: bool,
    focus_omitted: bool,
    truncated: bool,
    outside_src_omitted: bool,
    unreadable_files: usize,
    non_utf8_paths: usize,
    walk_errors: usize,
}

/// Strip a single optional leading `src/` or `src::` prefix from a trimmed focus string.
fn strip_focus_src_prefix(focus: &str) -> &str {
    let trimmed = focus.trim();
    trimmed
        .strip_prefix("src/")
        .or_else(|| trimmed.strip_prefix("src::"))
        .unwrap_or(trimmed)
        .trim()
}

/// Normalize a raw focus string once (trim + strip optional `src/` or `src::`
/// + resolve as a normal subpath under `root/src`).
#[cfg(test)]
fn normalize_focus_candidate(root: &Path, focus: &str) -> Option<PathBuf> {
    let stripped = strip_focus_src_prefix(focus);
    if stripped.is_empty() {
        return None;
    }
    resolve_focus_subpath(&root.join("src"), stripped)
}

fn validate_codemap_path(
    root: &Path,
    path: &Path,
    safety: &crate::config::SafetyConfig,
) -> Result<()> {
    crate::tools::file::validate_tool_path(&path.to_string_lossy(), safety)?;
    if let Ok(rel) = path.strip_prefix(root) {
        if !rel.as_os_str().is_empty() {
            crate::tools::file::validate_tool_path(&rel.to_string_lossy(), safety)?;
        }
    }
    Ok(())
}

/// Build a lightweight code map for a directory, optionally focused on a module path.
///
/// Directory structure comes from a listing-only walk (no file reads); token
/// costs and dependency edges come from the cached evolve graph where it is
/// fresh, with per-file live fallback otherwise.
#[cfg(test)]
fn build_code_map(root: &Path, focus: Option<&str>, depth: u8) -> HashMap<String, CodeMapNode> {
    build_code_map_with_status(root, focus, depth).nodes
}

#[cfg(test)]
fn build_code_map_with_status(root: &Path, focus: Option<&str>, depth: u8) -> CodeMapBuildResult {
    let trimmed_focus = focus.map(str::trim).filter(|f| !f.is_empty());
    let resolved_focus = match trimmed_focus {
        Some(focus_path) => {
            let stripped = strip_focus_src_prefix(focus_path);
            if stripped.is_empty() {
                None
            } else {
                let Some(candidate) = normalize_focus_candidate(root, focus_path) else {
                    let raw = root.join("src").join(stripped.replace("::", "/"));
                    let omitted = path_exists_or_inaccessible(&raw)
                        || path_exists_or_inaccessible(&raw.with_extension("rs"));
                    return CodeMapBuildResult {
                        focus_omitted: omitted,
                        truncated: omitted,
                        unreadable_files: usize::from(omitted),
                        ..CodeMapBuildResult::default()
                    };
                };
                Some(candidate)
            }
        }
        None => None,
    };
    build_code_map_for_resolved_focus(root, resolved_focus.as_deref(), depth)
}

fn build_code_map_for_resolved_focus(
    root: &Path,
    resolved_focus: Option<&Path>,
    depth: u8,
) -> CodeMapBuildResult {
    let mut nodes: HashMap<String, CodeMapNode> = HashMap::new();

    if crate::safety::source_context::discovery_root_is_private(root) {
        return CodeMapBuildResult {
            nodes,
            focus_found: false,
            focus_omitted: true,
            truncated: true,
            walk_errors: 1,
            ..CodeMapBuildResult::default()
        };
    }

    let scan_dir = if let Some(candidate) = resolved_focus {
        if crate::safety::source_context::discovery_root_is_private(candidate) {
            return CodeMapBuildResult {
                nodes,
                focus_found: false,
                focus_omitted: true,
                truncated: true,
                unreadable_files: 1,
                ..CodeMapBuildResult::default()
            };
        }
        if is_directory_without_symlink(candidate) {
            candidate.to_path_buf()
        } else {
            // Try as a file (`foo` -> `foo.rs`, or `foo.rs` -> `foo.rs`)
            let rs_file = candidate.with_extension("rs");
            if is_regular_file_without_symlink(&rs_file)
                && crate::safety::source_context::broad_discovery_file_is_safe(&rs_file)
            {
                // Single file focus — add it and return
                let Some(rel) = rs_file
                    .strip_prefix(root)
                    .unwrap_or(&rs_file)
                    .to_str()
                    .map(str::to_string)
                else {
                    return CodeMapBuildResult {
                        nodes,
                        focus_found: false,
                        focus_omitted: true,
                        truncated: true,
                        non_utf8_paths: 1,
                        ..CodeMapBuildResult::default()
                    };
                };
                let index = crate::evolve::graph_cache::shared_graph_index(root).ok();
                let overlay = index.as_ref().map(|index| GraphOverlay::load(index, root));
                let (tokens, dependencies, live, unreadable) = match &overlay {
                    Some(overlay) => overlay.tokens_and_deps(&rs_file, &rel),
                    None => {
                        let content = read_safe_source_file(&rs_file);
                        let unreadable = content.is_none();
                        (
                            content
                                .as_deref()
                                .map(crate::token_count::estimate_content_tokens)
                                .unwrap_or(0),
                            content.as_deref().map(extract_use_deps).unwrap_or_default(),
                            true,
                            unreadable,
                        )
                    }
                };
                nodes.insert(
                    rel.clone(),
                    CodeMapNode {
                        path: rel,
                        kind: "file".to_string(),
                        token_estimate: tokens,
                        children: Vec::new(),
                        dependencies,
                        live,
                    },
                );
                return CodeMapBuildResult {
                    nodes,
                    focus_found: true,
                    focus_omitted: false,
                    truncated: unreadable,
                    outside_src_omitted: false,
                    unreadable_files: usize::from(unreadable),
                    non_utf8_paths: 0,
                    walk_errors: 0,
                };
            }
            // Distinguish a focus that exists on disk (hard-linked, symlinked,
            // unreadable, or non-directory/non-regular inode) from a genuinely
            // missing focus (`NotFound`), never reporting `not found` with
            // `truncated: false` when bytes were refused.
            let exists_on_disk =
                path_exists_or_inaccessible(candidate) || path_exists_or_inaccessible(&rs_file);
            return CodeMapBuildResult {
                nodes,
                focus_found: false,
                focus_omitted: exists_on_disk,
                truncated: exists_on_disk,
                unreadable_files: usize::from(exists_on_disk),
                ..CodeMapBuildResult::default()
            };
        }
    } else {
        root.join("src")
    };

    if crate::safety::source_context::discovery_root_is_private(&scan_dir)
        || !is_directory_without_symlink(&scan_dir)
    {
        let omitted = crate::safety::source_context::discovery_root_is_private(&scan_dir)
            || path_exists_or_inaccessible(&scan_dir);
        return CodeMapBuildResult {
            nodes,
            focus_found: false,
            focus_omitted: omitted,
            truncated: omitted || resolved_focus.is_none(),
            unreadable_files: usize::from(omitted),
            ..CodeMapBuildResult::default()
        };
    }

    if scan_dir
        .strip_prefix(root)
        .unwrap_or(&scan_dir)
        .to_str()
        .is_none()
    {
        return CodeMapBuildResult {
            nodes,
            focus_found: false,
            focus_omitted: true,
            truncated: true,
            non_utf8_paths: 1,
            ..CodeMapBuildResult::default()
        };
    }

    let index = crate::evolve::graph_cache::shared_graph_index(root).ok();
    let overlay = index.as_ref().map(|index| GraphOverlay::load(index, root));
    let overlay = overlay.as_ref();
    let mut truncated = false;
    let mut unreadable_files = 0usize;
    let mut non_utf8_paths = 0usize;
    let mut walk_errors = 0usize;
    collect_rs_files(
        &scan_dir,
        root,
        depth,
        0,
        overlay,
        &mut nodes,
        &mut truncated,
        &mut unreadable_files,
        &mut non_utf8_paths,
        &mut walk_errors,
    );
    let outside_src_omitted = if resolved_focus.is_none() {
        repo_has_rs_files_outside_src(root, &mut walk_errors)
    } else {
        false
    };
    if outside_src_omitted || unreadable_files > 0 || non_utf8_paths > 0 || walk_errors > 0 {
        truncated = true;
    }
    CodeMapBuildResult {
        nodes,
        focus_found: true,
        focus_omitted: false,
        truncated,
        outside_src_omitted,
        unreadable_files,
        non_utf8_paths,
        walk_errors,
    }
}

/// Returns true when non-excluded `.rs` files exist under `root` outside `root/src`
/// (or when a non-excluded directory outside `src/` cannot be listed, incrementing
/// `walk_errors` so unfocused scans never claim completeness over an unread tree).
fn repo_has_rs_files_outside_src(root: &Path, walk_errors: &mut usize) -> bool {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                *walk_errors = walk_errors.saturating_add(1);
                return true;
            }
        };
        for entry_res in entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(_) => {
                    *walk_errors = walk_errors.saturating_add(1);
                    return true;
                }
            };
            let Ok(ft) = entry.file_type() else {
                *walk_errors = walk_errors.saturating_add(1);
                return true;
            };
            if ft.is_symlink() {
                if entry.path().extension().is_some_and(|e| e == "rs") {
                    return true;
                }
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if dir == root && name_str == "src" {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if name_str.starts_with('.')
                    || crate::evolve::graph::is_excluded_repository_directory(&name)
                    || crate::safety::source_context::discovery_root_is_private(&path)
                    || path.join("pyvenv.cfg").is_file()
                    || path.join("CACHEDIR.TAG").is_file()
                {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() && path.extension().is_some_and(|e| e == "rs") {
                return true;
            }
        }
    }
    false
}

/// Returns true if `dir` has at least one non-excluded child `.rs` file or
/// non-excluded subdirectory (or `Err` if `read_dir` fails), so empty directories
/// at `max_depth` do not trigger false-positive truncation.
fn dir_has_codemap_children(dir: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(ft) = entry.file_type() else {
            return Ok(true);
        };
        if ft.is_symlink() {
            return Ok(true);
        }
        let path = entry.path();
        if ft.is_dir() {
            if !crate::evolve::graph::is_excluded_repository_directory(&entry.file_name())
                && !path.join("pyvenv.cfg").is_file()
            {
                return Ok(true);
            }
        } else if ft.is_file() && path.extension().is_some_and(|e| e == "rs") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Recursively collect .rs files up to a given depth (directory listing
/// only — file contents are read solely by the per-file live fallback).
#[allow(clippy::too_many_arguments)]
fn collect_rs_files(
    dir: &Path,
    root: &Path,
    max_depth: u8,
    current_depth: u8,
    overlay: Option<&GraphOverlay>,
    nodes: &mut HashMap<String, CodeMapNode>,
    truncated: &mut bool,
    unreadable_files: &mut usize,
    non_utf8_paths: &mut usize,
    walk_errors: &mut usize,
) {
    if current_depth > max_depth {
        match dir_has_codemap_children(dir) {
            Ok(true) => *truncated = true,
            Ok(false) => {}
            Err(_) => {
                *walk_errors = walk_errors.saturating_add(1);
                *truncated = true;
            }
        }
        return;
    }

    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => {
            *walk_errors = walk_errors.saturating_add(1);
            *truncated = true;
            return;
        }
    };

    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(_) => {
                *walk_errors = walk_errors.saturating_add(1);
                *truncated = true;
                continue;
            }
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            *walk_errors = walk_errors.saturating_add(1);
            *truncated = true;
            continue;
        };
        // Directory symlinks must not alias a private state tree into the
        // code map, and file symlinks must not make the live fallback read a
        // target outside the selected source tree; skipping any symlink inside
        // the scanned tree marks the map truncated.
        if file_type.is_symlink() {
            *unreadable_files = unreadable_files.saturating_add(1);
            *truncated = true;
            continue;
        }
        if file_type.is_dir() {
            if crate::safety::source_context::is_private_discovery_dir_name(&entry.file_name())
                || crate::safety::source_context::path_contains_private_discovery_state(&path)
            {
                *unreadable_files = unreadable_files.saturating_add(1);
                *truncated = true;
                continue;
            }
            if crate::evolve::graph::is_excluded_repository_directory(&entry.file_name())
                || path.join("pyvenv.cfg").is_file()
            {
                continue;
            }
            let Some(rel) = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_str()
                .map(str::to_string)
            else {
                *non_utf8_paths = non_utf8_paths.saturating_add(1);
                *truncated = true;
                continue;
            };
            nodes.insert(
                rel.clone(),
                CodeMapNode {
                    path: rel.clone(),
                    kind: "module".to_string(),
                    token_estimate: 0,
                    children: Vec::new(),
                    dependencies: Vec::new(),
                    live: false,
                },
            );
            collect_rs_files(
                &path,
                root,
                max_depth,
                current_depth + 1,
                overlay,
                nodes,
                truncated,
                unreadable_files,
                non_utf8_paths,
                walk_errors,
            );
        } else if file_type.is_file() && path.extension().is_some_and(|e| e == "rs") {
            if crate::safety::source_context::path_contains_private_discovery_state(&path) {
                *unreadable_files = unreadable_files.saturating_add(1);
                *truncated = true;
                continue;
            }
            let Some(rel) = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_str()
                .map(str::to_string)
            else {
                *non_utf8_paths = non_utf8_paths.saturating_add(1);
                *truncated = true;
                continue;
            };
            let is_safe_readable =
                crate::safety::source_context::broad_discovery_file_is_safe(&path);
            #[cfg(unix)]
            let is_unreadable_single_link = !is_safe_readable
                && std::fs::symlink_metadata(&path).is_ok_and(|m| {
                    m.file_type().is_file() && std::os::unix::fs::MetadataExt::nlink(&m) == 1
                })
                && std::fs::File::open(&path)
                    .err()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
            #[cfg(not(unix))]
            let is_unreadable_single_link = false;

            if !is_safe_readable && !is_unreadable_single_link {
                *unreadable_files = unreadable_files.saturating_add(1);
                *truncated = true;
                continue;
            }
            let (tokens, dependencies, live, unreadable) = if is_unreadable_single_link {
                (0, Vec::new(), true, true)
            } else {
                match overlay {
                    Some(overlay) => overlay.tokens_and_deps(&path, &rel),
                    None => {
                        let content = read_safe_source_file(&path);
                        let unreadable = content.is_none();
                        (
                            content
                                .as_deref()
                                .map(crate::token_count::estimate_content_tokens)
                                .unwrap_or(0),
                            content.as_deref().map(extract_use_deps).unwrap_or_default(),
                            true,
                            unreadable,
                        )
                    }
                }
            };
            if unreadable {
                *unreadable_files = unreadable_files.saturating_add(1);
                *truncated = true;
            }

            // Find parent module node and add this as a child
            if let Some(parent_rel) = path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .and_then(|p| p.to_str())
            {
                if let Some(parent_node) = nodes.get_mut(parent_rel) {
                    parent_node.children.push(rel.clone());
                    parent_node.token_estimate += tokens;
                }
            }

            nodes.insert(
                rel.clone(),
                CodeMapNode {
                    path: rel,
                    kind: "file".to_string(),
                    token_estimate: tokens,
                    children: Vec::new(),
                    dependencies,
                    live,
                },
            );
        }
    }
}

/// Extract `use crate::...` dependency paths from Rust source (quick scan,
/// no full parse). Only used for files served by the live fallback — files
/// the graph covers get real `DependsOn` edges instead.
fn extract_use_deps(content: &str) -> Vec<String> {
    content
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("use crate::") {
                let end = rest.find([';', '{', ' ']).unwrap_or(rest.len());
                Some(rest[..end].to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Hard ceiling of FunctionGemma 270M's 4k coding context window (`formal/FunctionGemmaRuntimeBounds.lean`, `AGENTS.md` Rule 4).
pub const FUNCTIONGEMMA_CTX_BUDGET_TOKENS: usize = 4096;

/// Maximum token budget allowed for a single `compact_4k` repo-map retrieval payload
/// so system prompt, tool catalog, and 3-step chain fit inside 4096 tokens.
pub const FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS: usize = 2048;

/// Token-measured, query-ranked compact repository slice for FunctionGemma 270M.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactRepoSlice {
    pub slice_text: String,
    pub measured_tokens: usize,
    pub budget_tokens: usize,
    pub truncated: bool,
    pub dropped_files_count: usize,
}

fn tokenize_slice_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|tok| tok.trim().to_ascii_lowercase())
        .filter(|tok| tok.len() >= 2)
        .collect()
}

fn score_codemap_node(node: &CodeMapNode, query_terms: &[String]) -> usize {
    if query_terms.is_empty() {
        return 0;
    }
    let path_lower = node.path.to_ascii_lowercase();
    let deps_lower: Vec<String> = node
        .dependencies
        .iter()
        .map(|d| d.to_ascii_lowercase())
        .collect();
    let mut score = 0usize;
    for term in query_terms {
        if path_lower.contains(term) {
            score += 10;
        }
        if deps_lower.iter().any(|d| d.contains(term)) {
            score += 3;
        }
    }
    score
}

/// Build a compact repo-map slice strictly bounded to `<= max_tokens.min(2048)`
/// measured via [`crate::token_count::estimate_content_tokens`] (`AGENTS.md` Rule 4).
pub fn build_compact_repo_slice(root: &Path, query: &str, max_tokens: usize) -> CompactRepoSlice {
    build_compact_repo_slice_with_focus(root, None, query, max_tokens)
}

fn build_compact_repo_slice_with_focus(
    root: &Path,
    resolved_focus: Option<&Path>,
    query: &str,
    max_tokens: usize,
) -> CompactRepoSlice {
    let budget_tokens = max_tokens.clamp(1, FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS);
    let map_result = build_code_map_for_resolved_focus(root, resolved_focus, 3);
    let query_terms = tokenize_slice_query(query);

    let mut file_nodes: Vec<&CodeMapNode> = map_result
        .nodes
        .values()
        .filter(|n| n.kind == "file")
        .collect();
    file_nodes.sort_by(|a, b| {
        let sa = score_codemap_node(a, &query_terms);
        let sb = score_codemap_node(b, &query_terms);
        sb.cmp(&sa)
            .then_with(|| a.token_estimate.cmp(&b.token_estimate))
            .then_with(|| a.path.cmp(&b.path))
    });

    let header = if query.trim().is_empty() {
        format!("RepoMap(compact_4k, budget={budget_tokens}):")
    } else {
        format!(
            "RepoMap(compact_4k, query=\"{}\", budget={budget_tokens}):",
            query.trim().chars().take(64).collect::<String>()
        )
    };

    let mut lines: Vec<String> = Vec::new();
    if crate::token_count::estimate_content_tokens(&header) <= budget_tokens {
        lines.push(header);
    }

    let mut dropped_files_count = 0usize;
    let mut truncated = map_result.truncated;

    for node in file_nodes {
        let deps = if node.dependencies.is_empty() {
            String::new()
        } else {
            let preview: Vec<&str> = node
                .dependencies
                .iter()
                .take(4)
                .map(String::as_str)
                .collect();
            let suffix = if node.dependencies.len() > 4 {
                ",…"
            } else {
                ""
            };
            format!(" -> [{}{}]", preview.join(","), suffix)
        };
        let live_tag = if node.live { " [live]" } else { "" };
        let line = format!(
            "{} (~{}t){}{}",
            node.path, node.token_estimate, deps, live_tag
        );

        let mut candidate = lines.join("\n");
        if !candidate.is_empty() {
            candidate.push('\n');
        }
        candidate.push_str(&line);

        if crate::token_count::estimate_content_tokens(&candidate) <= budget_tokens {
            lines.push(line);
        } else {
            dropped_files_count += 1;
            truncated = true;
        }
    }

    if dropped_files_count > 0 {
        let footer = format!("... +{dropped_files_count} more files omitted");
        let mut with_footer = lines.join("\n");
        if !with_footer.is_empty() {
            with_footer.push('\n');
        }
        with_footer.push_str(&footer);
        if crate::token_count::estimate_content_tokens(&with_footer) <= budget_tokens {
            lines.push(footer);
        }
    }

    let mut slice_text = lines.join("\n");
    if slice_text.is_empty() {
        // Tiny budget fallback: fit within budget_tokens strictly.
        let mut fallback = "RepoMap".to_string();
        while !fallback.is_empty()
            && crate::token_count::estimate_content_tokens(&fallback) > budget_tokens
        {
            fallback.pop();
        }
        slice_text = fallback;
    }
    let measured_tokens = crate::token_count::estimate_content_tokens(&slice_text);

    CompactRepoSlice {
        slice_text,
        measured_tokens,
        budget_tokens,
        truncated,
        dropped_files_count,
    }
}

// ===========================================================================
// Tool: CodeMapTool
// ===========================================================================

/// Generates the code graph on-demand for a focused area.
#[derive(Default)]
pub struct CodeMapTool;

#[async_trait]
impl Tool for CodeMapTool {
    fn name(&self) -> &str {
        "code_map"
    }

    fn description(&self) -> &str {
        "Generate a code graph for src/ or a focused module under src/. Returns graph nodes with \
         measured token cost estimates and dependency edges. Use `focus` to narrow to a module \
         path under src/ (e.g. \"tools::codemap\"), `depth` (1-3) to control recursion, and \
         `format` (json/summary/compact_4k) to choose output shape. Rust files outside src/ mark \
         `truncated: true` on unfocused scans."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "focus": {
                    "type": "string",
                    "description": "Module path under src/ to focus on (e.g. \"tools::codemap\"). Omit to scan src/ (Rust files outside src/ mark truncated: true)."
                },
                "depth": {
                    "type": "integer",
                    "description": "Recursion depth 1-3. Default 2.",
                    "minimum": 1,
                    "maximum": 3,
                    "default": 2
                },
                "format": {
                    "type": "string",
                    "enum": ["json", "summary", "compact_4k"],
                    "description": "Output format (\"json\", \"summary\", or \"compact_4k\"). Default \"summary\".",
                    "default": "summary"
                },
                "max_tokens": {
                    "type": "integer",
                    "description": "Optional token ceiling for compact_4k slices (clamped <= 2048 inside FunctionGemma's 4096 window).",
                    "minimum": 1,
                    "maximum": 2048
                },
                "query": {
                    "type": "string",
                    "description": "Optional relevance query used to rank files in compact_4k format."
                }
            },
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_safety_config(args, None).await
    }
}

impl CodeMapTool {
    async fn execute_with_safety_config(
        &self,
        args: Value,
        safety_override: Option<&crate::config::SafetyConfig>,
    ) -> Result<Value> {
        let focus = args
            .get("focus")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(String::from);
        let depth = args
            .get("depth")
            .and_then(|v| v.as_u64())
            .unwrap_or(2)
            .min(3) as u8;
        let format = args
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("summary")
            .to_string();
        let max_tokens = args
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS);
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(String::from);

        // Normalize `focus` ONCE (trim + optional `src/` or `src::` prefix +
        // subpath resolution) and validate the exact resolved candidate paths
        // before handing that resolved focus to `build_code_map_for_resolved_focus`.
        let root = crate::tools::workspace_root::current_path();
        let resolved_focus = if let Some(focus_path) = focus.as_deref() {
            let stripped = strip_focus_src_prefix(focus_path);
            let safety = crate::tools::file::resolve_safety_config(safety_override);
            if stripped.is_empty() {
                None
            } else {
                match resolve_focus_subpath(&root.join("src"), stripped) {
                    Some(candidate) => {
                        let rs_file = candidate.with_extension("rs");
                        validate_codemap_path(&root, &candidate, &safety)?;
                        validate_codemap_path(&root, &rs_file, &safety)?;
                        if is_directory_without_symlink(&candidate) {
                            validate_codemap_path(&root, &candidate.join("_"), &safety)?;
                        }
                        Some(candidate)
                    }
                    None => {
                        let raw_candidate = root.join("src").join(stripped.replace("::", "/"));
                        crate::tools::file::validate_tool_path(
                            &raw_candidate.to_string_lossy(),
                            &safety,
                        )?;
                        anyhow::bail!(
                            "Path traversal refused: focus '{}' is not a valid subpath under src/",
                            focus_path
                        );
                    }
                }
            }
        } else {
            None
        };

        if format == "compact_4k" {
            let effective_query = query.or_else(|| focus.clone()).unwrap_or_default();
            let slice = crate::tools::workspace_root::spawn_blocking(move || {
                build_compact_repo_slice_with_focus(
                    &root,
                    resolved_focus.as_deref(),
                    &effective_query,
                    max_tokens,
                )
            })
            .await
            .map_err(|e| anyhow::anyhow!("code_map compact_4k task failed: {e}"))?;
            return Ok(json!({
                "format": "compact_4k",
                "ctx_budget_tokens": FUNCTIONGEMMA_CTX_BUDGET_TOKENS,
                "slice_text": slice.slice_text,
                "measured_tokens": slice.measured_tokens,
                "budget_tokens": slice.budget_tokens,
                "truncated": slice.truncated,
                "dropped_files_count": slice.dropped_files_count,
            }));
        }

        let map_result = crate::tools::workspace_root::spawn_blocking(move || {
            build_code_map_for_resolved_focus(&root, resolved_focus.as_deref(), depth)
        })
        .await
        .map_err(|e| anyhow::anyhow!("code_map task failed: {e}"))?;
        let nodes = map_result.nodes;

        let total_tokens: usize = nodes
            .values()
            .filter(|n| n.kind == "file")
            .map(|n| n.token_estimate)
            .sum();

        if format == "json" {
            let mut out = json!({
                "nodes": nodes,
                "total_token_estimate": total_tokens,
                "node_count": nodes.len(),
                "scope": "src/",
                "focus": focus,
                "focus_found": map_result.focus_found,
                "focus_omitted": map_result.focus_omitted,
                "truncated": map_result.truncated,
                "outside_src_omitted": map_result.outside_src_omitted,
                "unreadable_files": map_result.unreadable_files,
                "non_utf8_paths": map_result.non_utf8_paths,
                "walk_errors": map_result.walk_errors,
                "depth": depth,
            });
            if !map_result.focus_found {
                out["message"] = json!(match (focus.as_deref(), map_result.focus_omitted) {
                    (Some(f), true) => format!(
                        "Focus '{}' under src/ was omitted (refused: hard link, symlink, private path, or unreadable)",
                        f
                    ),
                    (Some(f), false) => format!("Focus '{}' was not found under src/", f),
                    (None, true) => {
                        "Default scope 'src/' was omitted (refused: private, symlink, or unreadable)"
                            .to_string()
                    }
                    (None, false) => "Default scope 'src/' was not found".to_string(),
                });
            }
            Ok(out)
        } else {
            // Summary format: compact text + structured truncation fields
            let mut lines = Vec::new();
            lines.push(format!(
                "Code Map: {} nodes, ~{} tokens",
                nodes.len(),
                total_tokens
            ));
            if let Some(f) = focus {
                if map_result.focus_found {
                    lines.push(format!("Focus: {}", f));
                } else if map_result.focus_omitted {
                    lines.push(format!(
                        "Focus: {} (omitted under src/: hard link, symlink, private path, or unreadable)",
                        f
                    ));
                } else {
                    lines.push(format!("Focus: {} (not found under src/)", f));
                }
            } else if map_result.focus_found {
                lines.push("Scope: src/".to_string());
            } else if map_result.focus_omitted {
                lines.push("Scope: src/ (omitted: private, symlink, or unreadable)".to_string());
            } else {
                lines.push("Scope: src/ (not found)".to_string());
            }
            lines.push(format!("Depth: {}", depth));
            if map_result.truncated {
                lines.push(format!(
                    "Truncated: true (subdirectories deeper than depth {} or unsafe/outside/non-UTF-8 files omitted; outside_src_omitted={}, unreadable_files={}, non_utf8_paths={}, walk_errors={})",
                    depth, map_result.outside_src_omitted, map_result.unreadable_files, map_result.non_utf8_paths, map_result.walk_errors
                ));
            }
            lines.push(String::new());

            let mut sorted_keys: Vec<_> = nodes.keys().collect();
            sorted_keys.sort();

            for key in sorted_keys {
                let node = &nodes[key];
                let prefix = if node.kind == "module" {
                    "dir "
                } else {
                    "    "
                };
                let deps = if node.dependencies.is_empty() {
                    String::new()
                } else {
                    format!(" -> [{}]", node.dependencies.join(", "))
                };
                // Honesty marker: this node's numbers came from a live read
                // because the graph was missing the file or predates it.
                let live_marker = if node.live { " [live]" } else { "" };
                lines.push(format!(
                    "{}{} (~{} tok){}{}",
                    prefix, node.path, node.token_estimate, deps, live_marker
                ));
            }

            Ok(json!({
                "summary": lines.join("\n"),
                "scope": "src/",
                "focus_found": map_result.focus_found,
                "focus_omitted": map_result.focus_omitted,
                "truncated": map_result.truncated,
                "outside_src_omitted": map_result.outside_src_omitted,
                "unreadable_files": map_result.unreadable_files,
                "non_utf8_paths": map_result.non_utf8_paths,
                "walk_errors": map_result.walk_errors,
                "node_count": nodes.len(),
                "total_token_estimate": total_tokens,
                "depth": depth,
            }))
        }
    }
}

// ===========================================================================
// Tool: ContextBudgetTool
// ===========================================================================

/// Reports the current context token budget status.
#[derive(Default)]
pub struct ContextBudgetTool;

#[async_trait]
impl Tool for ContextBudgetTool {
    fn name(&self) -> &str {
        "context_budget"
    }

    fn description(&self) -> &str {
        "Show current context token budget: how many tokens are used, total budget, \
         files loaded, and how many actions can still fit."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let (used, total, files) = read_budget();
        let remaining = total.saturating_sub(used);

        // Estimate how many "typical" actions fit: assume a medium file (~2000 tokens)
        // with an Alter action (1.5x) at Binary fusion (1.0x) = 3000 tokens
        let typical_action_cost = 3000usize;
        let actions_available = remaining.checked_div(typical_action_cost).unwrap_or(0);

        Ok(json!({
            "used_tokens": used,
            "total_budget": total,
            "remaining_tokens": remaining,
            "files_in_context": files,
            "actions_available": actions_available,
            "utilization_pct": if total > 0 {
                (used as f64 / total as f64 * 100.0).round() as u64
            } else {
                0
            },
        }))
    }
}

// ===========================================================================
// Tool: ContextActionTool
// ===========================================================================

/// Estimates the cost of an action before executing it.
#[derive(Default)]
pub struct ContextActionTool;

#[async_trait]
impl Tool for ContextActionTool {
    fn name(&self) -> &str {
        "context_action"
    }

    fn description(&self) -> &str {
        "Estimate the token and time cost of a code action before executing it. \
         Supports actions: inspect, read, skeleton, alter, build, verify, test, ship, git. \
         Returns estimated tokens, time, whether it fits in budget, and recommended depth."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "description": "Action to estimate: inspect, read, skeleton, alter, build, verify, test, ship, git",
                    "enum": ["inspect", "read", "skeleton", "alter", "build", "verify", "test", "ship", "git"]
                },
                "target": {
                    "type": "string",
                    "description": "File path or module path to act on (e.g. \"src/tools/codemap.rs\" or \"tools::codemap\")"
                },
                "fusion": {
                    "type": "string",
                    "enum": ["binary", "trinary", "quaternary"],
                    "description": "Fusion level: binary (single file), trinary (file + deps), quaternary (file + deps + dependents). Default binary.",
                    "default": "binary"
                }
            },
            "required": ["action", "target"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action_str = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required field: action"))?;

        let target_str = args
            .get("target")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required field: target"))?;

        let fusion_str = args
            .get("fusion")
            .and_then(|v| v.as_str())
            .unwrap_or("binary");

        let action = ContextAction::from_str_loose(action_str)
            .ok_or_else(|| anyhow::anyhow!("unknown action: {}", action_str))?;

        let fusion = match fusion_str {
            "trinary" => FusionLevel::Trinary,
            "quaternary" => FusionLevel::Quaternary,
            _ => FusionLevel::Binary,
        };

        // Resolve target path: if it looks like a module path, convert to file path
        let root = crate::tools::workspace_root::current_path();
        let target_path = if target_str.contains("::") {
            let file_rel = target_str.replace("::", "/");
            let candidate = root.join("src").join(&file_rel).with_extension("rs");
            if candidate.is_file() {
                candidate
            } else {
                // Try as directory mod.rs
                let mod_candidate = root.join("src").join(&file_rel).join("mod.rs");
                if mod_candidate.is_file() {
                    mod_candidate
                } else {
                    candidate
                }
            }
        } else {
            let p = PathBuf::from(target_str);
            if p.is_absolute() {
                p
            } else {
                root.join(target_str)
            }
        };

        let safety = crate::tools::file::resolve_safety_config(None);
        crate::tools::file::validate_tool_path(&target_path.to_string_lossy(), &safety)?;

        let (base_tokens, token_source) = file_token_base(&root, &target_path);
        let estimate = estimate_action_cost_with_base(action, fusion, base_tokens);

        Ok(json!({
            "action": action_str,
            "target": target_str,
            "fusion": fusion_str,
            "estimated_tokens": estimate.estimated_tokens,
            "estimated_time_ms": estimate.estimated_time_ms,
            "fits_in_budget": estimate.fits_in_budget,
            "recommended_depth": estimate.recommended_depth,
            "cost_multiplier": action.cost_multiplier(),
            "fusion_multiplier": fusion.multiplier(),
            "token_source": token_source,
        }))
    }
}

#[cfg(test)]
mod private_state_walk_tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        std::fs::write(path, content).expect("write fixture");
    }

    #[test]
    fn broad_map_and_explicit_private_focus_prune_private_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        write(&temp.path().join("src/visible.rs"), "pub fn visible() {}\n");
        for dir in [".claude", ".codex", ".agents", ".qwen", ".superpowers"] {
            write(
                &temp.path().join("src").join(dir).join("private.rs"),
                "pub fn private_state() {}\n",
            );
        }

        let broad = build_code_map(temp.path(), None, 4);
        assert!(broad.contains_key("src/visible.rs"));
        assert!(
            broad.keys().all(|path| {
                !crate::safety::source_context::path_contains_private_tool_state(Path::new(path))
            }),
            "{broad:?}"
        );

        let explicit = build_code_map(temp.path(), Some(".claude"), 2);
        assert!(explicit.is_empty(), "{explicit:?}");
    }

    #[cfg(unix)]
    #[test]
    fn map_does_not_follow_discovered_symlinks() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        write(
            &outside.path().join("outside.rs"),
            "pub fn symlink_only() {}\n",
        );
        symlink(outside.path(), root.path().join("src/linked_dir")).expect("dir symlink");
        symlink(
            outside.path().join("outside.rs"),
            root.path().join("src/linked_file.rs"),
        )
        .expect("file symlink");

        let map = build_code_map(root.path(), None, 4);
        assert!(map.is_empty(), "{map:?}");
    }

    #[cfg(unix)]
    #[test]
    fn map_omits_discovered_and_focused_hard_links() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        write(&root.path().join("src/visible.rs"), "pub fn visible() {}\n");
        let secret = outside.path().join("secret.rs");
        write(&secret, "pub fn hard_link_secret() {}\n");
        let linked = root.path().join("src/linked.rs");
        std::fs::hard_link(&secret, &linked).expect("hard link");

        let broad_status = build_code_map_with_status(root.path(), None, 4);
        let broad = broad_status.nodes;
        assert!(broad.contains_key("src/visible.rs"), "{broad:?}");
        assert!(!broad.contains_key("src/linked.rs"), "{broad:?}");
        assert!(
            broad_status.truncated,
            "skipping discovered hard-linked .rs file must set truncated=true"
        );
        assert_eq!(broad_status.unreadable_files, 1);

        // Single-file focus enforces the same broad-discovery hard-link gate
        // (`nlink == 1`) so an out-of-root hard link cannot be read via focus,
        // and reports `truncated = true` / `focus_omitted = true` rather than
        // claiming `truncated = false`.
        let exact_status = build_code_map_with_status(root.path(), Some("linked"), 4);
        assert!(
            !exact_status.nodes.contains_key("src/linked.rs"),
            "{:?}",
            exact_status.nodes
        );
        assert!(exact_status.nodes.is_empty(), "{:?}", exact_status.nodes);
        assert!(exact_status.focus_omitted);
        assert!(exact_status.truncated);
        assert_eq!(exact_status.unreadable_files, 1);
    }

    #[test]
    fn compact_4k_repo_slice_clamps_budget_and_reports_honest_truncation() {
        let temp = tempfile::tempdir().expect("tempdir");
        for i in 0..30 {
            let name = if i == 0 {
                "src/device_loop.rs".to_string()
            } else {
                format!("src/module_{i:02}.rs")
            };
            let body =
                format!("use crate::tools::codemap;\npub fn helper_{i}() -> usize {{ {i} + 1 }}\n");
            write(&temp.path().join(name), &body);
        }

        // Clamps oversized max_tokens to <= 2048 inside 4096 context window.
        let wide = build_compact_repo_slice(temp.path(), "device_loop", 9999);
        assert_eq!(wide.budget_tokens, 2048);
        assert!(wide.measured_tokens <= 2048);
        assert!(wide.slice_text.contains("src/device_loop.rs"));

        // Tight budget drops trailing files honestly and sets truncated=true.
        let tight = build_compact_repo_slice(temp.path(), "device_loop", 40);
        assert_eq!(tight.budget_tokens, 40);
        assert!(
            tight.measured_tokens <= 40,
            "measured_tokens={} exceeded budget=40:\n{}",
            tight.measured_tokens,
            tight.slice_text
        );
        assert!(tight.truncated);
        assert!(tight.dropped_files_count > 0);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/codemap/codemap_test.rs"]
mod tests;
