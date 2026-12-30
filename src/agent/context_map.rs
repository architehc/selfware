//! Hierarchical context map for token-aware codebase ingestion.
//!
//! Manages a three-level view of the codebase (tiers from the shared
//! `crate::evolve::ContextMode` vocabulary):
//! - **L1**: Project tree (directory names, file names, sizes) — `ContextMode::Map`, always loaded
//! - **L2**: File skeletons (function/struct/trait signatures, no bodies) — `ContextMode::Lite`, on demand
//! - **L3**: Full file content — `ContextMode::Full`, on demand, auto-downgradable
//!
//! Each entry tracks its token cost so the agent can make budget-aware decisions
//! about what to load, upgrade, or evict.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tracing::{debug, info};

use crate::evolve::ContextMode;
use crate::token_count::estimate_content_tokens;
use crate::tools::codemap::{
    update_context_map_tokens, update_files_in_context, update_total_budget,
};

// ─── Skeleton Types ─────────────────────────────────────────────────────────

// Skeleton extraction lives in `evolve::skeleton` (shared with the evolve
// composer); re-exported here so existing agent call sites keep working.
pub use crate::evolve::skeleton::{extract_rust_skeleton, FileSkeleton, SkeletonItem};

// ─── Token Cost Tracking ────────────────────────────────────────────────────

/// Token costs for a file at each context level.
#[derive(Debug, Clone, Default)]
pub struct LevelCosts {
    pub l1: usize,
    pub l2: usize,
    pub l3: usize,
}

/// Result of a pre-load budget check.
#[derive(Debug, Clone)]
pub struct LoadEstimate {
    pub fits: bool,
    pub estimated_tokens: usize,
    pub used_fallback: bool,
    pub usage_pct: f32,
    pub current_total: usize,
    pub budget: usize,
}

// ─── Context Modality ───────────────────────────────────────────────────────

/// Task-driven context loading strategy.
#[derive(Debug, Clone)]
pub enum ContextModality {
    /// Connecting/integrating code across files.
    Merge {
        source_files: Vec<PathBuf>,
        target_files: Vec<PathBuf>,
    },
    /// Exploring/reviewing the codebase.
    Review,
    /// Writing new code or modifying specific files.
    Implement {
        target: PathBuf,
        related: Vec<PathBuf>,
    },
    /// Tracing execution paths for debugging.
    Debug {
        entry_point: PathBuf,
        call_chain: Vec<PathBuf>,
    },
    /// Decomposing a monolith into smaller components.
    Refactor {
        source: PathBuf,
        targets: Vec<PathBuf>,
        orchestrator: Option<PathBuf>,
    },
    /// Brand-new feature with minimal coupling.
    Greenfield { integration_points: Vec<PathBuf> },
}

impl ContextModality {
    /// Infer modality from task description keywords.
    pub fn from_task(task: &str) -> Self {
        let lower = task.to_lowercase();
        if lower.contains("merge")
            || lower.contains("connect")
            || lower.contains("wire")
            || lower.contains("thread")
            || lower.contains("integrate")
        {
            ContextModality::Merge {
                source_files: vec![],
                target_files: vec![],
            }
        } else if lower.contains("refactor")
            || lower.contains("extract")
            || lower.contains("decompose")
            || lower.contains("split")
            || lower.contains("break up")
        {
            ContextModality::Refactor {
                source: PathBuf::new(),
                targets: vec![],
                orchestrator: None,
            }
        } else if lower.contains("review")
            || lower.contains("read all")
            || lower.contains("explore")
            || lower.contains("understand")
            || lower.contains("audit")
        {
            ContextModality::Review
        } else if lower.contains("debug")
            || lower.contains("why does")
            || lower.contains("trace")
            || lower.contains("investigate")
            || lower.contains("bug")
        {
            ContextModality::Debug {
                entry_point: PathBuf::new(),
                call_chain: vec![],
            }
        } else if lower.contains("new feature")
            || lower.contains("new module")
            || lower.contains("create")
            || lower.contains("brand new")
            || lower.contains("greenfield")
        {
            ContextModality::Greenfield {
                integration_points: vec![],
            }
        } else {
            // Default: implement/modify
            ContextModality::Implement {
                target: PathBuf::new(),
                related: vec![],
            }
        }
    }

    /// Returns which files should be at L3, L2, or L1 for this modality.
    pub fn loading_plan(&self) -> LoadingPlan {
        match self {
            ContextModality::Merge {
                source_files,
                target_files,
            } => LoadingPlan {
                l3_files: source_files
                    .iter()
                    .chain(target_files.iter())
                    .cloned()
                    .collect(),
                l2_files: vec![], // callers discovered dynamically
                description: "Merge: both sides at L3, callers at L2".into(),
            },
            ContextModality::Review => LoadingPlan {
                l3_files: vec![], // one at a time, rotating
                l2_files: vec![], // all files at L2
                description: "Review: all files at L2, promote to L3 on demand".into(),
            },
            ContextModality::Implement { target, related } => LoadingPlan {
                l3_files: vec![target.clone()],
                l2_files: related.clone(),
                description: "Implement: target at L3, dependencies at L2".into(),
            },
            ContextModality::Debug {
                entry_point,
                call_chain,
            } => LoadingPlan {
                l3_files: std::iter::once(entry_point.clone())
                    .chain(call_chain.iter().cloned())
                    .collect(),
                l2_files: vec![],
                description: "Debug: call chain at L3".into(),
            },
            ContextModality::Refactor {
                source,
                targets,
                orchestrator,
            } => {
                let mut l3 = vec![source.clone()];
                l3.extend(targets.iter().cloned());
                if let Some(orch) = orchestrator {
                    l3.push(orch.clone());
                }
                LoadingPlan {
                    l3_files: l3,
                    l2_files: vec![],
                    description: "Refactor: source + targets + orchestrator at L3".into(),
                }
            }
            ContextModality::Greenfield { integration_points } => LoadingPlan {
                l3_files: vec![],
                l2_files: integration_points.clone(),
                description: "Greenfield: integration points at L2, rest minimal".into(),
            },
        }
    }

    /// Canonical modality tag name (`Merge`, `Refactor`, `Review`, `Debug`, `Greenfield`, `Implement`).
    pub const fn name(&self) -> &'static str {
        match self {
            ContextModality::Merge { .. } => "Merge",
            ContextModality::Refactor { .. } => "Refactor",
            ContextModality::Review => "Review",
            ContextModality::Debug { .. } => "Debug",
            ContextModality::Greenfield { .. } => "Greenfield",
            ContextModality::Implement { .. } => "Implement",
        }
    }

    /// Modality-specific `(content_ratio, compression_ratio, thinking_ratio)` split summing to `1.0`.
    pub const fn allocation_ratios(&self) -> (f32, f32, f32) {
        match self {
            ContextModality::Merge { .. } => (0.55, 0.30, 0.15),
            ContextModality::Refactor { .. } => (0.50, 0.35, 0.15),
            ContextModality::Review => (0.65, 0.20, 0.15),
            ContextModality::Debug { .. } => (0.50, 0.20, 0.30),
            ContextModality::Greenfield { .. } => (0.40, 0.30, 0.30),
            ContextModality::Implement { .. } => (0.60, 0.25, 0.15),
        }
    }
}

/// Plan for which files to load at which level.
#[derive(Debug, Clone)]
pub struct LoadingPlan {
    pub l3_files: Vec<PathBuf>,
    pub l2_files: Vec<PathBuf>,
    pub description: String,
}

// ─── File Entry ─────────────────────────────────────────────────────────────

/// A single file's representation in the context map.
#[derive(Debug, Clone)]
struct FileEntry {
    path: PathBuf,
    level: ContextMode,
    /// Token cost at the currently loaded level.
    current_tokens: usize,
    /// Known costs at each level (0 if not yet computed).
    costs: LevelCosts,
    /// When this entry was last accessed (for LRU eviction).
    last_accessed: Instant,
    /// Skeleton (populated when level is Lite or Full).
    skeleton: Option<FileSkeleton>,
    /// Full content (populated when level is Full).
    full_content: Option<String>,
    /// File size in bytes (for L1 display).
    file_size: u64,
}

// ─── Context Map ────────────────────────────────────────────────────────────

/// Hierarchical context manager that tracks what's loaded and at what cost.
///
/// Name collision note: this is the AGENT's token-budgeted L1/L2/L3 context
/// manager — unrelated to `evolve::map::ContextMap`, which is the compiled
/// component map (cards + rendered text) for the Map context tier.
pub struct ContextMap {
    entries: HashMap<PathBuf, FileEntry>,
    /// Total tokens currently used across all entries.
    total_tokens: usize,
    /// Content budget (75% of token_budget by default).
    budget: usize,
    /// Compression headroom (20% of token_budget).
    compression_headroom: usize,
    /// Thinking reserve (5% of token_budget).
    thinking_reserve: usize,
    /// Current modality (inferred from task).
    modality: Option<ContextModality>,
    /// Project root for resolving paths.
    project_root: PathBuf,
}

impl ContextMap {
    pub fn new(
        token_budget: usize,
        content_ratio: f32,
        compression_ratio: f32,
        thinking_ratio: f32,
    ) -> Self {
        let budget = (token_budget as f32 * content_ratio) as usize;
        let compression_headroom = (token_budget as f32 * compression_ratio) as usize;
        let thinking_reserve = (token_budget as f32 * thinking_ratio) as usize;

        info!(
            "ContextMap initialized: budget={} (content={}%, compress={}%, think={}%)",
            token_budget,
            (content_ratio * 100.0) as u32,
            (compression_ratio * 100.0) as u32,
            (thinking_ratio * 100.0) as u32,
        );

        update_total_budget(token_budget);
        update_context_map_tokens(0);
        update_files_in_context(0);

        Self {
            entries: HashMap::new(),
            total_tokens: 0,
            budget,
            compression_headroom,
            thinking_reserve,
            modality: None,
            project_root: super::current_project_root(),
        }
    }

    /// Publish the context-map portion of the shared `ContextBudget` so tools
    /// like `context_budget` see a single, combined view of memory + map usage.
    fn sync_budget(&self) {
        update_context_map_tokens(self.total_tokens);
        update_files_in_context(self.entries.len());
    }

    /// Update the token budgets in place when the session's model/context window
    /// changes, preserving already-loaded file entries.
    pub fn update_budget(
        &mut self,
        token_budget: usize,
        content_ratio: f32,
        compression_ratio: f32,
        thinking_ratio: f32,
    ) {
        self.budget = (token_budget as f32 * content_ratio) as usize;
        self.compression_headroom = (token_budget as f32 * compression_ratio) as usize;
        self.thinking_reserve = (token_budget as f32 * thinking_ratio) as usize;
        update_total_budget(token_budget);
        self.sync_budget();
    }

    /// Clear all registered file entries while preserving token budget and modality.
    pub fn clear_entries(&mut self) {
        self.entries.clear();
        self.total_tokens = 0;
        self.sync_budget();
    }

    // ── Budget queries ──────────────────────────────────────────────────

    /// Content budget (the 75% zone).
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Current total tokens used.
    pub fn total_tokens(&self) -> usize {
        self.total_tokens
    }

    /// How much budget remains for new content.
    pub fn remaining(&self) -> usize {
        self.budget.saturating_sub(self.total_tokens)
    }

    /// Current tokens charged to `path` in `total_tokens` (0 if untracked).
    pub fn entry_tokens(&self, path: &Path) -> usize {
        self.entries
            .get(path)
            .map(|e| e.current_tokens)
            .unwrap_or(0)
    }

    /// True when replacing `path` with an entry costing `new_tokens` keeps
    /// `total_tokens <= budget`.
    pub fn fits_replacement(&self, path: &Path, new_tokens: usize) -> bool {
        let existing = self.entry_tokens(path);
        self.total_tokens
            .saturating_sub(existing)
            .saturating_add(new_tokens)
            <= self.budget
    }

    /// Usage as a fraction of budget (0.0–1.0).
    pub fn usage_fraction(&self) -> f32 {
        if self.budget == 0 {
            return 1.0;
        }
        self.total_tokens as f32 / self.budget as f32
    }

    /// Whether compression should trigger (at content budget boundary).
    pub fn should_compress(&self) -> bool {
        self.total_tokens > self.budget
    }

    /// The compression headroom zone in tokens.
    pub fn compression_headroom(&self) -> usize {
        self.compression_headroom
    }

    /// The thinking reserve zone in tokens.
    pub fn thinking_reserve(&self) -> usize {
        self.thinking_reserve
    }

    // ── Modality ────────────────────────────────────────────────────────

    /// Set the context modality from a task description.
    pub fn set_modality_from_task(&mut self, task: &str) {
        let modality = ContextModality::from_task(task);
        info!("Context modality: {:?}", modality);
        self.modality = Some(modality);
    }

    /// Allocate `(content_budget, compression_headroom, thinking_reserve)` from `token_budget`
    /// using the task's inferred [`ContextModality::allocation_ratios`].
    pub fn allocate_budget(&mut self, task: &str, token_budget: usize) -> (usize, usize, usize) {
        let modality = ContextModality::from_task(task);
        let (c, comp, th) = modality.allocation_ratios();
        self.modality = Some(modality);
        self.budget = (token_budget as f32 * c).round() as usize;
        self.compression_headroom = (token_budget as f32 * comp).round() as usize;
        self.thinking_reserve = (token_budget as f32 * th).round() as usize;
        update_total_budget(token_budget);
        self.sync_budget();
        (
            self.budget,
            self.compression_headroom,
            self.thinking_reserve,
        )
    }

    /// Get the current modality.
    pub fn modality(&self) -> Option<&ContextModality> {
        self.modality.as_ref()
    }

    /// Get loading plan for current modality.
    pub fn loading_plan(&self) -> Option<LoadingPlan> {
        self.modality.as_ref().map(|m| m.loading_plan())
    }

    // ── Pre-load estimation ─────────────────────────────────────────────

    /// Check if loading a file at the given level fits in budget.
    pub async fn can_load(&self, path: &Path, level: ContextMode) -> LoadEstimate {
        let (estimated, used_fallback) = self.estimate_level_tokens(path, level).await;
        // Subtract current cost if already loaded (upgrade scenario).
        // When the target file could not be read and measured, keep the fallback
        // byte-size heuristic out of measured totals and never report `fits = true`.
        let current_cost = self
            .entries
            .get(path)
            .map(|e| e.current_tokens)
            .unwrap_or(0);
        let net_cost = if used_fallback {
            0
        } else {
            estimated.saturating_sub(current_cost)
        };
        let new_total = self.total_tokens + net_cost;
        let fits = !used_fallback && new_total <= self.budget;
        let usage_pct = new_total as f32 / self.budget.max(1) as f32;

        LoadEstimate {
            fits,
            estimated_tokens: estimated,
            used_fallback,
            usage_pct,
            current_total: self.total_tokens,
            budget: self.budget,
        }
    }

    /// Format a single row in the L1 project tree.
    fn format_tree_row(
        path: &Path,
        level: &ContextMode,
        file_size: u64,
        current_tokens: usize,
    ) -> String {
        let level_marker = match level {
            ContextMode::Lite => "◆",
            ContextMode::Full => "█",
            // Map (tree-only) and any non-agent tier.
            _ => "·",
        };
        let size_str = if file_size > 1024 {
            format!("{}K", file_size / 1024)
        } else {
            format!("{}B", file_size)
        };
        format!(
            "  {} {} ({}, ~{}tok)",
            level_marker,
            crate::safety::source_context::quote_untrusted_label(&path.to_string_lossy()),
            size_str,
            current_tokens
        )
    }

    /// Measure calibrated content tokens along with `used_heuristic_fallback`
    /// (`AGENTS.md` Rule 4).
    fn measure_content_tokens_checked(text: &str) -> (usize, bool) {
        let fit = crate::token_count::measure_message_tokens_for_fit(
            &crate::api::types::Message::user(text),
        );
        (fit.tokens.saturating_sub(4), fit.used_heuristic_fallback)
    }

    /// Measure the token cost of a file's rendered L1 (`ContextMode::Map`) tree row,
    /// returning `(tokens, used_heuristic_fallback)`.
    fn measure_tree_row_tokens_checked(path: &Path, file_size: u64) -> (usize, bool) {
        let (init_tok, h1) = Self::measure_content_tokens_checked(&Self::format_tree_row(
            path,
            &ContextMode::Map,
            file_size,
            0,
        ));
        let initial = init_tok.max(1);
        let (final_tok, h2) = Self::measure_content_tokens_checked(&Self::format_tree_row(
            path,
            &ContextMode::Map,
            file_size,
            initial,
        ));
        (final_tok.max(1), h1 || h2)
    }

    /// Measure the token cost of a file's rendered L1 (`ContextMode::Map`) tree row.
    pub fn measure_tree_row_tokens(path: &Path, file_size: u64) -> usize {
        Self::measure_tree_row_tokens_checked(path, file_size).0
    }

    /// Estimate token cost for a file at a given level without loading it.
    /// Returns `(estimated_tokens, used_fallback)` where `used_fallback` is true
    /// whenever the target file could not be read on disk OR token counting fell
    /// back to `TokenizerState::Heuristic` (`chars/N`).
    async fn estimate_level_tokens(&self, path: &Path, level: ContextMode) -> (usize, bool) {
        let (_, heuristic_active) = Self::measure_content_tokens_checked("probe");
        // Only short-circuit before disk read when the requested representation is
        // currently resident in memory. Non-resident cached `costs.l2`/`costs.l3`
        // on downgraded/evicted entries can go stale if the disk file changed.
        if let Some(entry) = self.entries.get(path) {
            match level {
                ContextMode::Lite
                    if entry.level == ContextMode::Lite
                        && entry.skeleton.is_some()
                        && entry.costs.l2 > 0 =>
                {
                    return (entry.costs.l2, heuristic_active);
                }
                ContextMode::Full
                    if entry.level == ContextMode::Full
                        && entry.full_content.is_some()
                        && entry.costs.l3 > 0 =>
                {
                    return (entry.costs.l3, heuristic_active);
                }
                _ => {}
            }
        }

        // Measure from disk when the file exists (`AGENTS.md` Rule 4), marking
        // `used_fallback = true` when the path is not readable on disk or when
        // token measurement used `chars/N` heuristic fallback so callers never
        // treat a heuristic as a measured fit.
        let full_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.project_root.join(path)
        };

        if let Ok(content) =
            crate::tools::file::read_to_string_capped_async(&full_path, 4 * 1024 * 1024).await
        {
            let (tokens, used_heuristic) = match level {
                ContextMode::Map => {
                    Self::measure_tree_row_tokens_checked(path, content.len() as u64)
                }
                ContextMode::Lite if path.extension().and_then(|e| e.to_str()) == Some("rs") => {
                    let skel = extract_rust_skeleton(path, &content);
                    let rendered = skel.render();
                    let (tok, heur) = Self::measure_content_tokens_checked(&rendered);
                    (skel.token_count.max(tok).max(1), heur)
                }
                _ => {
                    let (tok, heur) = Self::measure_content_tokens_checked(&content);
                    (tok.max(1), heur)
                }
            };
            return (tokens, used_heuristic);
        }

        // Pure in-memory entries (no filesystem object at `full_path`) may reuse
        // previously measured in-memory load costs; any existing on-disk path that
        // failed safe reading above must NOT reuse stale cached costs.
        if tokio::fs::symlink_metadata(&full_path).await.is_err() {
            if let Some(entry) = self.entries.get(path) {
                match level {
                    ContextMode::Map if entry.costs.l2 > 0 || entry.costs.l3 > 0 => {
                        return (entry.costs.l1, heuristic_active);
                    }
                    ContextMode::Lite if entry.costs.l2 > 0 => {
                        return (entry.costs.l2, heuristic_active);
                    }
                    ContextMode::Full if entry.costs.l3 > 0 => {
                        return (entry.costs.l3, heuristic_active);
                    }
                    _ => {}
                }
            }
        }

        let file_size = match tokio::fs::metadata(&full_path).await {
            Ok(m) => m.len(),
            Err(_) => self.entries.get(path).map(|e| e.file_size).unwrap_or(0),
        };

        let fallback = match level {
            ContextMode::Map => 10, // labeled single-line heuristic fallback when unreadable
            ContextMode::Lite => {
                // Signatures are ~5-15% of full file for code
                (file_size as usize / 3 / 10).max(20) // chars/3 for tokens, /10 for skeleton ratio
            }
            ContextMode::Full => {
                // Code: ~chars/3 tokens
                (file_size as usize / 3).max(1)
            }
            // Compact/FullExtended/Preset never occur as agent runtime levels;
            // estimate them like full content.
            _ => (file_size as usize / 3).max(1),
        };
        (fallback, true)
    }

    // ── Load / upgrade / downgrade ──────────────────────────────────────

    /// Register a file at L1 (tree level), charging its measured rendered row cost.
    pub fn register_tree_entry(&mut self, path: PathBuf, file_size: u64) {
        let l1_cost = Self::measure_tree_row_tokens(&path, file_size);
        if let Some(existing) = self.entries.get_mut(&path) {
            if existing.level == ContextMode::Map {
                self.total_tokens = self
                    .total_tokens
                    .saturating_sub(existing.current_tokens)
                    .saturating_add(l1_cost);
                existing.current_tokens = l1_cost;
            }
            existing.costs.l1 = l1_cost;
            existing.file_size = file_size;
            self.sync_budget();
            return; // already registered at some level
        }

        self.entries.insert(
            path.clone(),
            FileEntry {
                path,
                level: ContextMode::Map,
                current_tokens: l1_cost,
                costs: LevelCosts {
                    l1: l1_cost,
                    ..Default::default()
                },
                last_accessed: Instant::now(),
                skeleton: None,
                full_content: None,
                file_size,
            },
        );
        self.total_tokens += l1_cost;
        self.sync_budget();
    }

    /// Load or upgrade a file to L2 (skeleton).
    pub fn load_skeleton(&mut self, path: &Path, skeleton: FileSkeleton) {
        let token_cost = skeleton.token_count;
        let path_buf = path.to_path_buf();
        let default_l1 = Self::measure_tree_row_tokens(path, 0);

        // Get or create the entry first.
        let entry = self.entries.entry(path_buf).or_insert_with(|| FileEntry {
            path: path.to_path_buf(),
            level: ContextMode::Map,
            current_tokens: 0,
            costs: LevelCosts {
                l1: default_l1,
                ..Default::default()
            },
            last_accessed: Instant::now(),
            skeleton: None,
            full_content: None,
            file_size: 0,
        });

        // Update token accounting.
        self.total_tokens = self
            .total_tokens
            .saturating_sub(entry.current_tokens)
            .saturating_add(token_cost);
        entry.level = ContextMode::Lite;
        entry.current_tokens = token_cost;
        entry.costs.l2 = token_cost;
        entry.last_accessed = Instant::now();
        // Drop full content if downgrading from L3.
        entry.full_content = None;

        // Store skeleton.
        entry.skeleton = Some(skeleton);

        debug!(
            "Loaded skeleton for {}: {} tokens (total: {}/{})",
            path.display(),
            token_cost,
            self.total_tokens,
            self.budget
        );
        self.sync_budget();
    }

    /// Load or upgrade a file to L3 (full content).
    pub fn load_full(&mut self, path: &Path, content: String) {
        let token_cost = estimate_content_tokens(&content);
        let content_size = content.len() as u64;
        let measured_l1 = Self::measure_tree_row_tokens(path, content_size);
        let entry = self
            .entries
            .entry(path.to_path_buf())
            .or_insert_with(|| FileEntry {
                path: path.to_path_buf(),
                level: ContextMode::Map,
                current_tokens: 0,
                costs: LevelCosts {
                    l1: measured_l1,
                    ..Default::default()
                },
                last_accessed: Instant::now(),
                skeleton: None,
                full_content: None,
                file_size: content_size,
            });

        self.total_tokens = self
            .total_tokens
            .saturating_sub(entry.current_tokens)
            .saturating_add(token_cost);
        entry.level = ContextMode::Full;
        entry.current_tokens = token_cost;
        entry.costs.l3 = token_cost;
        if entry.file_size == 0 {
            entry.file_size = content_size;
            entry.costs.l1 = measured_l1;
        }
        entry.full_content = Some(content);
        entry.last_accessed = Instant::now();

        debug!(
            "Loaded full content for {}: {} tokens (total: {}/{})",
            path.display(),
            token_cost,
            self.total_tokens,
            self.budget
        );
        self.sync_budget();
    }

    /// Re-key every entry with `rebase` after the agent's workspace root
    /// moved from `old_root` to `new_root` (a worktree entered or left): an
    /// entry recorded as `src/a.rs` under the old root must not stand for
    /// the new root's `src/a.rs`. `rebase` is one-to-one on files, so no two
    /// entries merge; the project root follows the switch when it was the
    /// old root.
    pub(crate) fn rebase_paths(
        &mut self,
        old_root: &Path,
        new_root: &Path,
        rebase: &dyn Fn(&str) -> String,
    ) {
        let mut total_tokens = self.total_tokens;
        self.entries = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|(path, mut entry)| {
                let key = PathBuf::from(rebase(&path.to_string_lossy()));
                let new_l1 = Self::measure_tree_row_tokens(&key, entry.file_size);
                if entry.level == ContextMode::Map {
                    total_tokens = total_tokens
                        .saturating_sub(entry.current_tokens)
                        .saturating_add(new_l1);
                    entry.current_tokens = new_l1;
                }
                entry.costs.l1 = new_l1;
                entry.path = key.clone();
                (key, entry)
            })
            .collect();
        self.total_tokens = total_tokens;
        if self.project_root == old_root {
            self.project_root = new_root.to_path_buf();
        }
        self.sync_budget();
    }

    /// Downgrade a file from L3 to L2 (skeleton), freeing tokens.
    /// Returns how many tokens were freed, or 0 if no skeleton available.
    pub fn downgrade_to_skeleton(&mut self, path: &Path) -> usize {
        let entry = match self.entries.get_mut(path) {
            Some(e) if e.level == ContextMode::Full => e,
            _ => return 0,
        };

        let old_cost = entry.current_tokens;
        let skeleton_cost = entry.costs.l2;
        if skeleton_cost == 0 || entry.skeleton.is_none() || skeleton_cost > old_cost {
            // No skeleton available, or skeleton costs more than full content —
            // never raise `total_tokens` on a downgrade.
            return 0;
        }

        entry.level = ContextMode::Lite;
        entry.current_tokens = skeleton_cost;
        entry.full_content = None;
        let freed = old_cost - skeleton_cost;
        self.total_tokens = self
            .total_tokens
            .saturating_sub(old_cost)
            .saturating_add(skeleton_cost);

        debug!(
            "Downgraded {} from L3→L2: freed {} tokens (total: {}/{})",
            path.display(),
            freed,
            self.total_tokens,
            self.budget
        );
        self.sync_budget();

        freed
    }

    /// Evict a file entirely (back to L1/tree).
    /// Refuses cost-increasing eviction (`tree_cost > current_tokens`) so
    /// eviction never raises `total_tokens`; allows `tree_cost == current_tokens`
    /// (`freed == 0`) so equal-cost L2/L3 entries still transition to `Map`.
    pub fn evict_to_tree(&mut self, path: &Path) -> usize {
        let entry = match self.entries.get_mut(path) {
            Some(e) if e.level != ContextMode::Map => e,
            _ => return 0,
        };

        let old_cost = entry.current_tokens;
        let tree_cost = if entry.costs.l1 > 0 {
            entry.costs.l1
        } else {
            Self::measure_tree_row_tokens(&entry.path, entry.file_size)
        };
        if tree_cost > old_cost {
            return 0;
        }
        entry.costs.l1 = tree_cost;
        entry.level = ContextMode::Map;
        entry.current_tokens = tree_cost;
        entry.skeleton = None;
        entry.full_content = None;
        let freed = old_cost - tree_cost;
        self.total_tokens = self
            .total_tokens
            .saturating_sub(old_cost)
            .saturating_add(tree_cost);
        self.sync_budget();
        freed
    }

    /// Free enough tokens to fit `needed` by downgrading L3→L2 then L2→L1,
    /// starting with the least recently accessed files.
    ///
    /// Contract: `needed` is the TOTAL free room required afterwards — i.e.
    /// compression stops once `self.remaining() >= needed` (or nothing more
    /// can be freed). Callers must pass the full estimated cost of what they
    /// want to load, NOT `estimate - remaining` (that double-subtracts the
    /// existing headroom and stops ~`remaining()` tokens short).
    /// Returns total tokens freed.
    pub fn compress_to_fit(&mut self, needed: usize) -> usize {
        self.compress_to_fit_excluding(needed, &[])
    }

    /// Compress older entries as needed so replacing `path` with `new_tokens`
    /// keeps `total_tokens <= budget`. Returns `true` iff the replacement fits.
    pub fn ensure_room_for(&mut self, path: &Path, new_tokens: usize) -> bool {
        self.ensure_room_for_excluding(path, new_tokens, &[])
    }

    /// Like [`Self::ensure_room_for`], additionally keeping `pinned` entries
    /// out of eviction candidates. If evicting every non-excluded entry still
    /// cannot make the replacement fit within `budget`, returns `false` with
    /// the map completely unchanged.
    pub(crate) fn ensure_room_for_excluding(
        &mut self,
        path: &Path,
        new_tokens: usize,
        pinned: &[PathBuf],
    ) -> bool {
        let existing = self.entry_tokens(path);
        let projected = self
            .total_tokens
            .saturating_sub(existing)
            .saturating_add(new_tokens);
        if projected <= self.budget {
            return true;
        }
        let required_freed = projected - self.budget;
        let mut excluded = Vec::with_capacity(pinned.len() + 1);
        excluded.push(path.to_path_buf());
        for p in pinned {
            if !excluded.iter().any(|e| e == p) {
                excluded.push(p.clone());
            }
        }
        if self.reclaimable_tokens_excluding(&excluded) < required_freed {
            return false;
        }
        self.free_tokens_excluding(required_freed, &excluded);
        self.fits_replacement(path, new_tokens)
    }

    fn entry_tree_cost(entry: &FileEntry) -> usize {
        if entry.costs.l1 > 0 {
            entry.costs.l1
        } else {
            Self::measure_tree_row_tokens(&entry.path, entry.file_size)
        }
    }

    /// Exact tokens freed if `entry` is downgraded L3→L2 (`0` when not Full,
    /// missing a skeleton, or when skeleton cost is not smaller than current).
    fn entry_downgrade_savings(entry: &FileEntry) -> usize {
        if entry.level == ContextMode::Full
            && entry.costs.l2 > 0
            && entry.skeleton.is_some()
            && entry.costs.l2 < entry.current_tokens
        {
            entry.current_tokens - entry.costs.l2
        } else {
            0
        }
    }

    /// Exact maximum tokens reclaimable from `entry` across all compression
    /// passes (L3→L2 when beneficial, then →L1 when beneficial).
    fn entry_reclaimable_tokens(entry: &FileEntry) -> usize {
        if !matches!(entry.level, ContextMode::Full | ContextMode::Lite) {
            return 0;
        }
        let after_downgrade = entry.current_tokens - Self::entry_downgrade_savings(entry);
        let tree_cost = Self::entry_tree_cost(entry);
        let min_cost = tree_cost.min(after_downgrade);
        entry.current_tokens - min_cost
    }

    fn reclaimable_tokens_excluding(&self, excluded: &[PathBuf]) -> usize {
        self.entries
            .values()
            .filter(|e| {
                matches!(e.level, ContextMode::Full | ContextMode::Lite)
                    && !excluded.iter().any(|p| p == &e.path)
            })
            .map(Self::entry_reclaimable_tokens)
            .sum()
    }

    fn compress_to_fit_excluding(&mut self, needed: usize, excluded: &[PathBuf]) -> usize {
        if self.remaining() >= needed {
            return 0;
        }

        let over_budget = self.total_tokens.saturating_sub(self.budget);
        let deficit = over_budget.saturating_add(needed.saturating_sub(self.remaining()));
        self.free_tokens_excluding(deficit, excluded)
    }

    fn free_tokens_excluding(&mut self, deficit: usize, excluded: &[PathBuf]) -> usize {
        if deficit == 0 {
            return 0;
        }

        let mut freed = 0usize;

        // Collect paths sorted by last_accessed (oldest first), tie-breaking by path.
        let mut candidates: Vec<(PathBuf, Instant, ContextMode)> = self
            .entries
            .values()
            .filter(|e| {
                matches!(e.level, ContextMode::Full | ContextMode::Lite)
                    && !excluded.iter().any(|p| p == &e.path)
            })
            .map(|e| (e.path.clone(), e.last_accessed, e.level.clone()))
            .collect();
        candidates.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        // Pass 1: downgrade L3 → L2 when skeleton is strictly smaller than current tokens.
        for (path, _, level) in &candidates {
            if freed >= deficit {
                break;
            }
            if *level == ContextMode::Full
                && self
                    .entries
                    .get(path)
                    .is_some_and(|e| Self::entry_downgrade_savings(e) > 0)
            {
                freed += self.downgrade_to_skeleton(path);
            }
        }

        // Pass 1b: Full entries without a beneficial skeleton can't be downgraded
        // (load_full never populates skeletons, so directly-read files hit this).
        // Evict them straight to L1 (tree) whenever tree cost does not exceed current cost.
        if freed < deficit {
            for (path, _, level) in &candidates {
                if freed >= deficit {
                    break;
                }
                if *level == ContextMode::Full
                    && self.entries.get(path).is_some_and(|e| {
                        e.level == ContextMode::Full && Self::entry_tree_cost(e) <= e.current_tokens
                    })
                {
                    freed += self.evict_to_tree(path);
                }
            }
        }

        // Pass 2: evict snapshot-time L2 → L1.
        if freed < deficit {
            for (path, _, level) in &candidates {
                if freed >= deficit {
                    break;
                }
                if *level == ContextMode::Lite
                    && self.entries.get(path).is_some_and(|e| {
                        e.level == ContextMode::Lite && Self::entry_tree_cost(e) <= e.current_tokens
                    })
                {
                    freed += self.evict_to_tree(path);
                }
            }
        }

        // Pass 2b: if still short, evict Pass-1-downgraded L2 entries → L1.
        if freed < deficit {
            for (path, _, level) in &candidates {
                if freed >= deficit {
                    break;
                }
                if *level == ContextMode::Full
                    && self.entries.get(path).is_some_and(|e| {
                        e.level == ContextMode::Lite && Self::entry_tree_cost(e) <= e.current_tokens
                    })
                {
                    freed += self.evict_to_tree(path);
                }
            }
        }

        if freed > 0 {
            info!(
                "Compressed context: freed {} tokens (deficit {}, total now: {}/{})",
                freed, deficit, self.total_tokens, self.budget
            );
        }

        self.sync_budget();
        freed
    }

    // ── L1 Tree rendering ───────────────────────────────────────────────

    /// Render the L1 project tree as a compact string bounded by the map's token budget.
    pub fn render_tree(&self) -> String {
        self.render_tree_within(self.budget.max(512))
    }

    /// Render the L1 project tree within `max_tokens` measured tokens (dropping the
    /// old hardcoded 200-line ceiling so large windows receive the full fitting tree).
    pub fn render_tree_within(&self, max_tokens: usize) -> String {
        if max_tokens == 0 {
            return String::new();
        }

        let mut sorted: Vec<_> = self.entries.values().collect();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));

        let total_files = sorted.len();
        let header = format!(
            "# Project tree ({} files, {}/{} tokens used)\n",
            total_files, self.total_tokens, self.budget,
        );
        let legend = "Legend: · = tree only, ◆ = skeleton loaded, █ = full content loaded";

        // Show loaded/skeleton files first (more relevant), then primary source
        // trees before docs/assets/benchmark artifacts so large repos don't hide
        // `src/` behind alphabetically earlier asset directories.
        sorted.sort_by_key(|e| match e.level {
            ContextMode::Full => (0u8, 0u8),
            ContextMode::Lite => (1u8, 0u8),
            // Map and any non-agent tier sort last (tree-only), sub-ordered by source tier.
            _ => (2u8, Self::tree_path_priority(&e.path)),
        });

        let assemble = |rows: &[String], include_legend: bool| -> String {
            let mut lines: Vec<String> = Vec::with_capacity(rows.len() + 4);
            lines.push(header.clone());
            lines.extend(rows.iter().cloned());
            let omitted = total_files.saturating_sub(rows.len());
            if omitted > 0 {
                lines.push(format!(
                    "\n  ... and {} more files (use directory_tree for full listing)",
                    omitted
                ));
            }
            if include_legend {
                lines.push(String::new());
                lines.push(legend.to_string());
            }
            lines.join("\n")
        };

        // Each formatted row costs at least 1 token, so at most `max_tokens` rows can fit.
        let max_rows_possible = total_files.min(max_tokens);
        let all_rows: Vec<String> = sorted[..max_rows_possible]
            .iter()
            .map(|entry| {
                Self::format_tree_row(
                    &entry.path,
                    &entry.level,
                    entry.file_size,
                    entry.current_tokens,
                )
            })
            .collect();

        if max_rows_possible == total_files {
            let full = assemble(&all_rows, true);
            if estimate_content_tokens(&full) <= max_tokens {
                return full;
            }
        }

        let zero_with_legend = assemble(&[], true);
        if estimate_content_tokens(&zero_with_legend) <= max_tokens {
            let hi = all_rows.len().min(total_files.saturating_sub(1));
            let mut lo = 0usize;
            let mut best = 0usize;
            let mut upper = hi;
            while lo <= upper {
                let mid = lo + (upper - lo) / 2;
                if estimate_content_tokens(&assemble(&all_rows[..mid], true)) <= max_tokens {
                    best = mid;
                    lo = mid + 1;
                } else if mid == 0 {
                    break;
                } else {
                    upper = mid - 1;
                }
            }
            while best > 0
                && estimate_content_tokens(&assemble(&all_rows[..best], true)) > max_tokens
            {
                best -= 1;
            }
            while best < hi
                && estimate_content_tokens(&assemble(&all_rows[..best + 1], true)) <= max_tokens
            {
                best += 1;
            }
            return assemble(&all_rows[..best], true);
        }

        // 0 rows fit alongside header + omission line + legend: step down through
        // measured header + omission / minimal omission candidates without ever
        // emitting an unmeasured row or footer over `max_tokens`.
        let without_legend = assemble(&[], false);
        if estimate_content_tokens(&without_legend) <= max_tokens {
            return without_legend;
        }

        let compact_fallbacks = if total_files > 0 {
            vec![
                format!(
                    "# Project tree ({} files)\n  ... and {} more files",
                    total_files, total_files
                ),
                format!("... and {} more files", total_files),
            ]
        } else {
            vec![
                "# Project tree (0 files)".to_string(),
                "# Project tree".to_string(),
            ]
        };
        for candidate in compact_fallbacks {
            if estimate_content_tokens(&candidate) <= max_tokens {
                return candidate;
            }
        }

        String::new()
    }

    // ── Context boundary marker ─────────────────────────────────────────

    /// Build the RoPE-aware context boundary marker.
    pub fn render_boundary(&self) -> String {
        let l1_count = self
            .entries
            .values()
            .filter(|e| e.level == ContextMode::Map)
            .count();
        let l2_count = self
            .entries
            .values()
            .filter(|e| e.level == ContextMode::Lite)
            .count();
        let l3_count = self
            .entries
            .values()
            .filter(|e| e.level == ContextMode::Full)
            .count();
        let l3_files: Vec<String> = self
            .entries
            .values()
            .filter(|e| e.level == ContextMode::Full)
            .map(|e| {
                crate::safety::source_context::quote_untrusted_label(&e.path.to_string_lossy())
            })
            .collect();

        let focus = if l3_files.is_empty() {
            "none".to_string()
        } else {
            l3_files.join(", ")
        };

        format!(
            "<context_boundary>\n\
             Context: {} files at L1 (tree), {} at L2 (skeleton), {} at L3 (full)\n\
             Token usage: {}/{} ({:.0}%)\n\
             Active focus: {}\n\
             Everything above is reference material. Continue the task below.\n\
             </context_boundary>",
            l1_count,
            l2_count,
            l3_count,
            self.total_tokens,
            self.budget,
            self.usage_fraction() * 100.0,
            focus,
        )
    }

    // ── Queries ─────────────────────────────────────────────────────────

    /// Get the current level of a file.
    pub fn level_of(&self, path: &Path) -> Option<ContextMode> {
        self.entries.get(path).map(|e| e.level.clone())
    }

    /// Get all files at a given level.
    pub fn files_at_level(&self, level: ContextMode) -> Vec<&Path> {
        self.entries
            .values()
            .filter(|e| e.level == level)
            .map(|e| e.path.as_path())
            .collect()
    }

    /// Get the full content of a file (if loaded at L3).
    pub fn full_content(&self, path: &Path) -> Option<&str> {
        self.entries
            .get(path)
            .and_then(|e| e.full_content.as_deref())
    }

    /// Get the skeleton of a file (if loaded at L2+).
    pub fn skeleton(&self, path: &Path) -> Option<&FileSkeleton> {
        self.entries.get(path).and_then(|e| e.skeleton.as_ref())
    }

    /// Mark a file as accessed (updates LRU timestamp).
    pub fn touch(&mut self, path: &Path) {
        if let Some(entry) = self.entries.get_mut(path) {
            entry.last_accessed = Instant::now();
        }
    }

    /// Number of tracked files.
    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    // ── Intelligent Context Management ────────────────────────────────────

    /// Optimize the context by auto-downgrading stale files.
    /// Files not accessed within `staleness_secs` get downgraded one level.
    /// Returns total tokens freed.
    pub fn auto_optimize(&mut self, staleness_secs: u64) -> usize {
        let cutoff = Instant::now() - std::time::Duration::from_secs(staleness_secs);
        let mut stale_l3: Vec<PathBuf> = Vec::new();
        let mut stale_l2: Vec<PathBuf> = Vec::new();

        for entry in self.entries.values() {
            if entry.last_accessed < cutoff {
                match entry.level {
                    ContextMode::Full => stale_l3.push(entry.path.clone()),
                    ContextMode::Lite => stale_l2.push(entry.path.clone()),
                    _ => {}
                }
            }
        }

        let mut freed = 0usize;
        for path in &stale_l3 {
            freed += self.downgrade_to_skeleton(path);
        }
        for path in &stale_l2 {
            freed += self.evict_to_tree(path);
        }

        if freed > 0 {
            info!(
                "Auto-optimized: freed {} tokens ({} L3→L2, {} L2→L1)",
                freed,
                stale_l3.len(),
                stale_l2.len()
            );
        }
        self.sync_budget();
        freed
    }

    /// Add a web search result or external reference to the context.
    /// These are tracked as virtual files at L3 with the given content.
    pub fn add_external_context(&mut self, key: &str, content: String, source: &str) {
        let virtual_path = PathBuf::from(format!("<external>/{}", key));
        let framed = format!(
            "// Source: {}\n{}",
            crate::safety::source_context::quote_untrusted_label(source),
            content
        );
        let token_cost = estimate_content_tokens(&framed);

        // Auto-compress if needed; skip inserting when the measured entry still
        // exceeds the remaining budget so `total_tokens` never crosses `budget`.
        if !self.ensure_room_for(&virtual_path, token_cost) {
            debug!(
                "Skipping external context '{}' from {}: {} tokens exceeds budget ({}/{})",
                key, source, token_cost, self.total_tokens, self.budget
            );
            return;
        }

        let content_size = framed.len() as u64;
        let measured_l1 = Self::measure_tree_row_tokens(&virtual_path, content_size);
        let entry = self
            .entries
            .entry(virtual_path.clone())
            .or_insert_with(|| FileEntry {
                path: virtual_path,
                level: ContextMode::Map,
                current_tokens: 0,
                costs: LevelCosts {
                    l1: measured_l1,
                    ..Default::default()
                },
                last_accessed: Instant::now(),
                skeleton: None,
                full_content: None,
                file_size: content_size,
            });

        self.total_tokens = self
            .total_tokens
            .saturating_sub(entry.current_tokens)
            .saturating_add(token_cost);
        entry.level = ContextMode::Full;
        entry.current_tokens = token_cost;
        entry.costs.l3 = token_cost;
        entry.file_size = content_size;
        entry.costs.l1 = measured_l1;
        entry.full_content = Some(framed);
        entry.last_accessed = Instant::now();

        debug!(
            "Added external context '{}' from {}: {} tokens",
            key, source, token_cost
        );
        self.sync_budget();
    }

    /// Sub-priority for L1 tree entries so primary source code (`src/`, `crates/`,
    /// `lib/`, root manifests) is rendered before docs/assets/benchmark dumps.
    fn tree_path_priority(path: &Path) -> u8 {
        let mut components = path.components();
        let Some(first) = components.next().and_then(|c| c.as_os_str().to_str()) else {
            return 3;
        };
        if components.next().is_none() {
            // Root-level files (Cargo.toml, package.json, main.rs, etc.)
            return 0;
        }
        match first {
            "src" | "crates" | "lib" | "packages" | "app" | "cmd" | "pkg" | "internal" => 0,
            "tests" | "benches" | "examples" | "scripts" | "system_tests" | "experiments" => 1,
            "bench_results" | "expansion_recommendation" | "design" | "docs" | "editors" => 3,
            _ => 2,
        }
    }

    /// Get the most relevant files for a query using weighted keyword + stem/symbol matching.
    /// Returns paths sorted by relevance score (highest first).
    /// For deeper semantic search, use BM25/vector search externally
    /// and pass results through `add_external_context` or `load_full`.
    pub fn find_relevant_files(&self, query: &str) -> Vec<(PathBuf, f32)> {
        const STOP_WORDS: &[&str] = &[
            "the", "and", "for", "with", "from", "into", "that", "this", "are", "was", "not",
            "only", "use", "add", "fix",
        ];
        let query_lower = query.to_lowercase();
        let raw_terms: Vec<&str> = query_lower
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '.' && c != '-')
            .filter(|s| !s.is_empty())
            .collect();
        let filtered_terms: Vec<&str> = raw_terms
            .iter()
            .copied()
            .filter(|s| s.len() > 2 && !STOP_WORDS.contains(s))
            .collect();
        let query_terms = if filtered_terms.is_empty() {
            raw_terms
        } else {
            filtered_terms
        };

        let mut scored: Vec<(PathBuf, f32)> = self
            .entries
            .values()
            .filter_map(|entry| {
                let path_str = entry.path.to_string_lossy().to_lowercase();
                let file_name = entry
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let file_stem = entry
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let mut score = 0.0f32;

                // Score by path and exact stem/filename match.
                for term in &query_terms {
                    if path_str.contains(term) {
                        score += 1.0;
                    }
                    if *term == file_name || *term == file_stem {
                        score += 1.5;
                    }
                }

                // Score by skeleton content match (if available).
                if let Some(ref skeleton) = entry.skeleton {
                    let rendered = skeleton.render().to_lowercase();
                    for term in &query_terms {
                        if rendered.contains(term) {
                            score += 0.5;
                        }
                    }
                }

                // Score by full content match (if available).
                if let Some(ref content) = entry.full_content {
                    let content_lower = content.to_lowercase();
                    for term in &query_terms {
                        if content_lower.contains(term) {
                            score += 0.3;
                        }
                    }
                }

                if score > 0.0 {
                    Some((entry.path.clone(), score))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        scored
    }

    /// Promote the most relevant files to L3 based on a query,
    /// automatically managing budget by downgrading less relevant files.
    /// Returns which files were promoted.
    pub async fn focus_on_query(&mut self, query: &str, max_promote: usize) -> Vec<PathBuf> {
        let relevant = self.find_relevant_files(query);
        let mut promoted = Vec::new();
        let mut reserved_current = 0usize;
        let mut reserved_est = 0usize;

        for (path, _score) in relevant.into_iter().take(max_promote) {
            let current_level = self.level_of(&path);
            if current_level == Some(ContextMode::Full) {
                self.touch(&path);
                promoted.push(path);
                continue;
            }

            // Estimate cost and ensure headroom. Never compress resident entries
            // or promote an unreadable file from an unmeasured fallback heuristic,
            // and never evict `path`, already-promoted paths, or resident entries
            // when the candidate cannot fit even after full compression.
            let estimate = self.can_load(&path, ContextMode::Full).await;
            if estimate.used_fallback {
                continue;
            }
            let effective_tokens = estimate
                .estimated_tokens
                .saturating_add(reserved_est)
                .saturating_sub(reserved_current);
            if !self.fits_replacement(&path, effective_tokens)
                && !self.ensure_room_for_excluding(&path, effective_tokens, &promoted)
            {
                continue;
            }

            // We can't load the actual content here (no filesystem access in ContextMap),
            // but we mark it as needing promotion. The caller should load the content.
            reserved_current = reserved_current.saturating_add(self.entry_tokens(&path));
            reserved_est = reserved_est.saturating_add(estimate.estimated_tokens);
            promoted.push(path);
        }

        promoted
    }

    /// Meta-analysis: suggest what context should be loaded and what's irrelevant
    /// for the current task. Returns a `ContextRecommendation` with:
    /// - files that should be promoted (loaded at higher detail)
    /// - files that are irrelevant and should be evicted
    /// - estimated token savings
    pub async fn recommend_context(&self, task: &str) -> ContextRecommendation {
        let modality = ContextModality::from_task(task);
        let plan = modality.loading_plan();

        let mut promote = Vec::new();
        let mut evict = Vec::new();
        let mut keep = Vec::new();

        // Task keyword extraction for relevance scoring.
        let task_lower = task.to_lowercase();
        let task_terms: Vec<&str> = task_lower
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')
            .filter(|s| s.len() > 2)
            .collect();

        for entry in self.entries.values() {
            let path_str = entry.path.to_string_lossy().to_lowercase();
            let file_name = entry
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let file_stem = entry
                .path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            // Score relevance based on path match + skeleton match.
            let mut relevance = 0.0f32;
            for term in &task_terms {
                if path_str.contains(term) {
                    relevance += 2.0;
                }
                // Naming a file (with or without its extension) is an
                // explicit request for that context, so it must clear the
                // full-detail threshold without relying on a loaded skeleton.
                if *term == file_name || *term == file_stem {
                    relevance += 1.0;
                }
            }
            if let Some(ref skeleton) = entry.skeleton {
                let rendered = skeleton.render().to_lowercase();
                for term in &task_terms {
                    if rendered.contains(term) {
                        relevance += 1.0;
                    }
                }
            }

            // Check if the file is in the loading plan. Empty plan paths
            // (modalities like Implement/Debug/Refactor ship l3_files with an
            // empty PathBuf) would make contains("") match EVERY entry — skip
            // them or every suggestion fabricates a plan match.
            let plan_matches = |files: &[PathBuf]| {
                files.iter().any(|f| {
                    let f_str = f.to_string_lossy().to_lowercase();
                    !f_str.is_empty()
                        && !path_str.is_empty()
                        && (path_str.contains(&f_str) || f_str.contains(&path_str))
                })
            };
            let in_l3_plan = plan_matches(&plan.l3_files);
            let in_l2_plan = plan_matches(&plan.l2_files);

            if in_l3_plan || relevance >= 3.0 {
                if entry.level != ContextMode::Full {
                    let (est, used_fallback) = self
                        .estimate_level_tokens(&entry.path, ContextMode::Full)
                        .await;
                    let measured_est = if used_fallback { 0 } else { est };
                    promote.push(ContextSuggestion {
                        path: entry.path.clone(),
                        current_level: entry.level.clone(),
                        suggested_level: ContextMode::Full,
                        relevance,
                        reason: if in_l3_plan {
                            "In loading plan for task modality".into()
                        } else {
                            format!("High relevance score ({:.1})", relevance)
                        },
                        estimated_tokens: measured_est,
                    });
                } else {
                    keep.push(entry.path.clone());
                }
            } else if in_l2_plan || relevance >= 1.0 {
                if entry.level == ContextMode::Full {
                    // Could downgrade to save tokens
                    evict.push(ContextSuggestion {
                        path: entry.path.clone(),
                        current_level: entry.level.clone(),
                        suggested_level: ContextMode::Lite,
                        relevance,
                        reason: "Moderate relevance — skeleton sufficient".into(),
                        estimated_tokens: entry.costs.l2,
                    });
                } else {
                    keep.push(entry.path.clone());
                }
            } else if entry.level != ContextMode::Map && relevance < 0.5 {
                evict.push(ContextSuggestion {
                    path: entry.path.clone(),
                    current_level: entry.level.clone(),
                    suggested_level: ContextMode::Map,
                    relevance,
                    reason: "Low relevance for current task".into(),
                    estimated_tokens: entry.costs.l1,
                });
            }
        }

        // Sort promotions by relevance (highest first), evictions by savings.
        promote.sort_by(|a, b| {
            b.relevance
                .partial_cmp(&a.relevance)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        evict.sort_by(|a, b| {
            let savings_a = self
                .entries
                .get(&a.path)
                .map(|e| e.current_tokens.saturating_sub(a.estimated_tokens))
                .unwrap_or(0);
            let savings_b = self
                .entries
                .get(&b.path)
                .map(|e| e.current_tokens.saturating_sub(b.estimated_tokens))
                .unwrap_or(0);
            savings_b.cmp(&savings_a)
        });

        let potential_savings: usize = evict
            .iter()
            .map(|s| {
                self.entries
                    .get(&s.path)
                    .map(|e| e.current_tokens.saturating_sub(s.estimated_tokens))
                    .unwrap_or(0)
            })
            .sum();

        ContextRecommendation {
            promote,
            evict,
            keep,
            potential_token_savings: potential_savings,
            modality_description: plan.description,
        }
    }

    /// Summary stats for logging/display.
    pub fn stats(&self) -> ContextMapStats {
        let mut stats = ContextMapStats::default();
        for entry in self.entries.values() {
            match entry.level {
                ContextMode::Map => {
                    stats.l1_count += 1;
                    stats.l1_tokens += entry.current_tokens;
                }
                ContextMode::Lite => {
                    stats.l2_count += 1;
                    stats.l2_tokens += entry.current_tokens;
                }
                ContextMode::Full => {
                    stats.l3_count += 1;
                    stats.l3_tokens += entry.current_tokens;
                }
                // Compact/FullExtended/Preset never occur as agent runtime levels.
                _ => {}
            }
        }
        stats.total_tokens = self.total_tokens;
        stats.budget = self.budget;
        stats
    }
}

#[derive(Debug, Default)]
pub struct ContextMapStats {
    pub l1_count: usize,
    pub l1_tokens: usize,
    pub l2_count: usize,
    pub l2_tokens: usize,
    pub l3_count: usize,
    pub l3_tokens: usize,
    pub total_tokens: usize,
    pub budget: usize,
}

// ─── Context Recommendation Types ───────────────────────────────────────────

/// A suggestion to change a file's context level.
#[derive(Debug, Clone)]
pub struct ContextSuggestion {
    pub path: PathBuf,
    pub current_level: ContextMode,
    pub suggested_level: ContextMode,
    pub relevance: f32,
    pub reason: String,
    pub estimated_tokens: usize,
}

/// Result of `recommend_context()` — a complete plan for context optimization.
#[derive(Debug, Clone)]
pub struct ContextRecommendation {
    /// Files to promote to higher detail levels.
    pub promote: Vec<ContextSuggestion>,
    /// Files to evict or downgrade (irrelevant for current task).
    pub evict: Vec<ContextSuggestion>,
    /// Files already at the right level.
    pub keep: Vec<PathBuf>,
    /// Estimated tokens that could be freed by applying evictions.
    pub potential_token_savings: usize,
    /// Description of the detected modality.
    pub modality_description: String,
}

impl ContextRecommendation {
    /// Render as a human-readable summary.
    pub fn render(&self) -> String {
        let mut out = format!(
            "Context recommendation ({})\n\
             Potential savings: {} tokens\n",
            self.modality_description, self.potential_token_savings
        );

        if !self.promote.is_empty() {
            out.push_str("\nPromote to full detail:\n");
            for s in &self.promote {
                out.push_str(&format!(
                    "  ↑ {} ({:?}→{:?}, ~{} tok) — {}\n",
                    crate::safety::source_context::quote_untrusted_label(&s.path.to_string_lossy()),
                    s.current_level,
                    s.suggested_level,
                    s.estimated_tokens,
                    s.reason
                ));
            }
        }

        if !self.evict.is_empty() {
            out.push_str("\nEvict or downgrade:\n");
            for s in &self.evict {
                out.push_str(&format!(
                    "  ↓ {} ({:?}→{:?}) — {}\n",
                    crate::safety::source_context::quote_untrusted_label(&s.path.to_string_lossy()),
                    s.current_level,
                    s.suggested_level,
                    s.reason
                ));
            }
        }

        out
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "../../tests/unit/agent/context_map/context_map_test.rs"]
mod tests;
