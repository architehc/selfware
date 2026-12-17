//! # Selfware Evolution Engine
//!
//! Recursive self-improvement through evolutionary mutation, compilation-gated
//! verification, parallel sandboxed evaluation, and SAB-driven fitness selection.
//!
//! ## Architecture
//!
//! ```text
//!                    ┌─────────────┐
//!                    │  Telemetry  │ ◄── criterion + flamegraph
//!                    └──────┬──────┘
//!                           │ gradient signal
//!                           ▼
//!   ┌──────────┐    ┌─────────────┐    ┌─────────────┐
//!   │ AST Tools│◄───│   Daemon    │───►│  Sandbox    │
//!   │ (mutate) │    │  (evolve)   │    │ (evaluate)  │
//!   └────┬─────┘    └──────┬──────┘    └──────┬──────┘
//!        │                 │                   │
//!        ▼                 ▼                   ▼
//!   ┌──────────┐    ┌─────────────┐    ┌─────────────┐
//!   │  cargo   │    │  Fitness    │    │ Tournament  │
//!   │  check   │    │  (Meta-SAB) │    │ (selection) │
//!   └──────────┘    └─────────────┘    └─────────────┘
//! ```
//!
//! ## Safety Invariants
//!
//! 1. The evolution engine CANNOT modify its own fitness function
//! 2. The evolution engine CANNOT modify the SAB benchmark suite
//! 3. The evolution engine CANNOT modify the safety module
//! 4. All mutations must pass `cargo check` before entering evaluation
//! 5. Property tests are mandatory for core module mutations

pub mod ast_tools;
pub mod daemon;
pub mod fitness;
pub mod investigate;
pub mod micro_mode;
pub mod policy;
pub mod replay;
pub mod telemetry;
pub mod tournament;
pub mod tree_log;

pub use ast_tools::{
    apply_strict_patch, cleanup_worktree, create_shadow_worktree,
    create_shadow_worktree_for_parent, create_shadow_worktree_named,
    create_shadow_worktree_named_at, get_git_head_commit, resolve_parent_base_commit,
    restore_worktree_parent_state, WorktreeError,
};
pub use daemon::{apply_edits, evolve};
pub use fitness::{SabConfig, SabResult};
pub use investigate::{
    investigate_attempt, simulate_10000_reviewer_governance, Degree5Safety, GovernanceDecision,
};
pub use micro_mode::{
    build_micro_system_prompt, is_micro_model, validate_micro_hypothesis, MICRO_MAX_CONTEXT_CHARS,
    MICRO_MAX_EDITS, MICRO_MAX_FILES,
};
pub use policy::{
    BreadthFirstPolicy, EarlyStopPlateauPolicy, LegalAction, ParetoAdaptivePolicy, PolicyDecision,
    PrefixObservation, PrefixView, RefineTop1Policy, SearchPolicy,
};
pub use replay::{ReplayError, ReplayReport, ReplaySimulator};
pub use telemetry::{AllocationHotspot, TelemetrySnapshot};
pub use tournament::{Hypothesis, HypothesisResult};
pub use tree_log::{
    compute_sha256, ActionType, AttemptNode, AttemptStatus, AttemptTree, FailureClass, TreeLogError,
};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Files and directories that must NEVER be modified by any self-improvement or evolution loop.
///
/// This is the cardinal safety invariant — judges, verifiers, test suites, and
/// safety mechanisms must be externally defined and immutable from the agent's
/// perspective. A mutation cannot edit the auditor to return Ok or the orchestrator
/// to skip verification.
///
/// Repository instruction files ("AGENTS.md") are included: an agent that is
/// improving its own codebase must not be able to rewrite the file that governs
/// how it behaves (P2 finding, 2026-09-21 review). The bare file entry matches
/// at ANY depth via `is_protected`'s `/AGENTS.md` suffix check, so nested
/// instruction files under `src/` or `docs/` are protected too.
///
/// The same holds for every other file name the prompt loaders pick up from
/// the checkout: the `CLAUDE.md` / `.claude.md` workspace guidance files
/// (`MemorySystem::discover_workspace_guidance`) and the `.selfware.md` memory
/// files (`MemorySystem::discover`). All of them are walked from the working
/// directory up to `$HOME` and injected into the system prompt of every later
/// session, so a run that can leave one behind has rewritten its own
/// instructions just as surely as by editing `AGENTS.md`.
pub use crate::evolve::PROTECTED_PATHS;

/// LLM endpoint configuration for hypothesis generation
#[derive(Clone)]
pub struct LlmConfig {
    /// API endpoint (e.g. `"https://api.example.com/v1"`)
    pub endpoint: String,
    /// Model identifier (e.g. "Qwen/Qwen3-Coder-Next-FP8")
    pub model: String,
    /// API key for authentication
    pub api_key: Option<String>,
    /// Max response tokens (default 16384)
    pub max_tokens: usize,
    /// Model context window in tokens (default 32768)
    pub context_length: usize,
    /// Sampling temperature (default 0.7)
    pub temperature: f32,
}

impl std::fmt::Debug for LlmConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print credentials — dry-run and log output include this struct.
        let redacted_endpoint = crate::config::redact_endpoint(&self.endpoint);
        f.debug_struct("LlmConfig")
            .field("endpoint", &redacted_endpoint)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("max_tokens", &self.max_tokens)
            .field("context_length", &self.context_length)
            .field("temperature", &self.temperature)
            .finish()
    }
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from("http://localhost:8080/v1"),
            model: String::from("default"),
            api_key: None,
            max_tokens: 16384,
            context_length: crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH,
            temperature: 0.7,
        }
    }
}

/// Configuration for the evolution daemon, typically loaded from selfware.toml
#[derive(Debug, Clone)]
pub struct EvolutionConfig {
    /// Number of generations to run (0 = infinite)
    pub generations: usize,
    /// Number of hypotheses generated per generation
    pub population_size: usize,
    /// Maximum concurrent Docker sandboxes
    pub parallel_eval: usize,
    /// Git tag checkpoint interval (every N generations)
    pub checkpoint_interval: usize,
    /// Fitness function weights
    pub fitness_weights: FitnessWeights,
    /// What the agent is allowed to mutate
    pub mutation_targets: MutationTargets,
    /// Safety constraints
    pub safety: SafetyConfig,
    /// LLM configuration for hypothesis generation
    pub llm: LlmConfig,
}

impl Default for EvolutionConfig {
    fn default() -> Self {
        Self {
            generations: 10,
            population_size: 4,
            parallel_eval: 2,
            checkpoint_interval: 5,
            fitness_weights: FitnessWeights::default(),
            mutation_targets: MutationTargets::default(),
            safety: SafetyConfig::default(),
            llm: LlmConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitnessWeights {
    /// Weight for SAB benchmark aggregate score (0-100)
    pub sab_score: f64,
    /// Weight for token efficiency (lower tokens = better)
    pub token_efficiency: f64,
    /// Weight for wall-clock execution time
    pub latency: f64,
    /// Weight for maintaining/improving test pass rate
    #[serde(alias = "test_coverage")]
    pub test_pass_rate: f64,
    /// Weight for preventing binary bloat
    pub binary_size: f64,
    /// Weight for visual quality (Visual-SAB scenarios).
    /// Default 0.0 — set > 0 once visual scenarios are active.
    pub visual_quality: f64,
}

impl FitnessMetrics {
    /// Whether `binary_size_mb` reflects a genuinely measured non-empty binary.
    ///
    /// A failed `std::fs::metadata` (or empty 0-byte artifact) records `0.0`,
    /// which must never receive `normalized_size = 1.0` credit or pass promotion.
    pub fn has_measured_binary_size(&self) -> bool {
        self.binary_size_mb.is_finite() && self.binary_size_mb > 0.0
    }

    /// Whether every term the weights score was actually measured.
    ///
    /// Two candidates are only comparable when this holds for both: a score
    /// computed over four terms and one computed over five are different
    /// quantities, whatever the renormalisation.
    pub fn is_complete(&self) -> bool {
        self.tokens_used.is_some() && self.has_measured_binary_size()
    }
}

impl FitnessWeights {
    /// Compute composite fitness score from raw metrics.
    ///
    /// A term that was not measured is EXCLUDED and the remaining weights are
    /// renormalised, rather than being scored as if it were zero. Scoring an
    /// unobserved token count or failed binary stat as 0 awarded full marks to
    /// a run that never measured the quantity.
    ///
    /// Exclusion keeps the number meaningful on its own, but it does NOT make
    /// an incomplete measurement comparable to a complete one — see
    /// [`FitnessMetrics::is_complete`], which promotion should gate on.
    pub fn composite(&self, metrics: &FitnessMetrics) -> f64 {
        let normalized_latency = 1.0 - (metrics.wall_clock_secs / metrics.timeout_secs).min(1.0);
        let normalized_pass_rate = metrics.test_pass_pct / 100.0;
        let normalized_visual = metrics.visual_score / 100.0;

        let mut score = self.sab_score * (metrics.sab_score / 100.0)
            + self.latency * normalized_latency
            + self.test_pass_rate * normalized_pass_rate
            + self.visual_quality * normalized_visual;
        let mut weight_total =
            self.sab_score + self.latency + self.test_pass_rate + self.visual_quality;

        if metrics.has_measured_binary_size() {
            let size_ratio = if metrics.max_binary_size_mb > 0.0 {
                (metrics.binary_size_mb / metrics.max_binary_size_mb).min(1.0)
            } else {
                0.0
            };
            let normalized_size = 1.0 - size_ratio;
            score += self.binary_size * normalized_size;
            weight_total += self.binary_size;
        }

        if let Some(tokens) = metrics.tokens_used {
            let normalized_tokens =
                1.0 - (tokens as f64 / metrics.token_budget.max(1) as f64).min(1.0);
            score += self.token_efficiency * normalized_tokens;
            weight_total += self.token_efficiency;
        }

        if weight_total > 0.0 {
            score / weight_total
        } else {
            0.0
        }
    }
}

impl Default for FitnessWeights {
    fn default() -> Self {
        Self {
            sab_score: 0.50,
            token_efficiency: 0.25,
            latency: 0.15,
            test_pass_rate: 0.05,
            binary_size: 0.05,
            // Default 0.0 — visual quality is opt-in until visual
            // scenarios exist. Weights still sum to 1.0.
            visual_quality: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitnessMetrics {
    pub sab_score: f64,
    /// `None` when token usage was not observed.
    ///
    /// This was `u64`, and an unmeasured run recorded 0 — which `composite`
    /// scores as PERFECT token efficiency (`1.0 - 0/budget`). A candidate
    /// nobody measured therefore outranked one that was measured honestly.
    pub tokens_used: Option<u64>,
    pub token_budget: u64,
    /// Duration of the phase both arms measure, so the two are comparable.
    pub wall_clock_secs: f64,
    pub timeout_secs: f64,
    /// Total evaluation cost including build and lint phases, where it was
    /// measured. Recorded separately from `wall_clock_secs` rather than folded
    /// into it: the baseline used to include four phases the candidate never
    /// timed, which made every candidate look faster.
    pub full_evaluation_secs: Option<f64>,
    /// Test pass percentage (tests passed / tests total * 100.0).
    /// Named test_pass_pct rather than test_coverage_pct to honestly reflect
    /// what is measured (test outcome ratio, not branch/line coverage).
    #[serde(alias = "test_coverage_pct")]
    pub test_pass_pct: f64,
    pub binary_size_mb: f64,
    pub max_binary_size_mb: f64,
    pub tests_passed: usize,
    pub tests_total: usize,
    /// Average visual quality score from Visual-SAB scenarios (0–100).
    pub visual_score: f64,
    /// Whether `cargo check` compilation verification actually ran and passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_verified: Option<bool>,
    /// Whether the test suite actually ran (`tests_total > 0 && tests_passed == tests_total`) and passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_verified: Option<bool>,
    /// Whether `cargo clippy -- -D warnings` actually ran and passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clippy_verified: Option<bool>,
    /// Whether `rustfmt` verification actually ran and passed on mutated `.rs` targets.
    /// `None` when `rustfmt` was skipped or unrecorded (e.g. baseline or non-`.rs` / deletion-only patch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rustfmt_verified: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct MutationTargets {
    /// Config keys the agent can modify (e.g., temperature, token_budget)
    pub config_keys: Vec<String>,
    /// Source files containing prompt construction logic
    pub prompt_logic: Vec<PathBuf>,
    /// Source files containing tool implementations
    pub tool_code: Vec<PathBuf>,
    /// Source files containing cognitive architecture
    pub cognitive: Vec<PathBuf>,
}

impl MutationTargets {
    /// Normalize a repository-relative path to clean `Normal` segments.
    /// Rejects empty paths, absolute paths, and any `..` traversal.
    pub fn normalize_repo_rel(path: &std::path::Path) -> Option<PathBuf> {
        use std::path::Component;
        if path.is_absolute() {
            return None;
        }
        let mut out = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::Normal(seg) => out.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        (!out.as_os_str().is_empty()).then_some(out)
    }

    /// Deduplicated normalized allowlist of all configured source target files
    /// (`prompt_logic` + `tool_code` + `cognitive`).
    pub fn normalized_allowed_paths(&self) -> Vec<PathBuf> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for p in self
            .prompt_logic
            .iter()
            .chain(self.tool_code.iter())
            .chain(self.cognitive.iter())
        {
            if let Some(norm) = Self::normalize_repo_rel(p) {
                if seen.insert(norm.clone()) {
                    out.push(norm);
                }
            }
        }
        out
    }

    /// Returns `true` iff `candidate` normalizes to one of the configured
    /// `prompt_logic`, `tool_code`, or `cognitive` paths and is not protected.
    pub fn allows_path(&self, candidate: &std::path::Path) -> bool {
        if is_protected(candidate) {
            return false;
        }
        let Some(norm_candidate) = Self::normalize_repo_rel(candidate) else {
            return false;
        };
        if is_protected(&norm_candidate) {
            return false;
        }
        self.prompt_logic
            .iter()
            .chain(self.tool_code.iter())
            .chain(self.cognitive.iter())
            .filter_map(|p| Self::normalize_repo_rel(p))
            .any(|allowed| allowed == norm_candidate)
    }
}

#[derive(Debug, Clone)]
pub struct SafetyConfig {
    /// Files that cannot be modified under any circumstances
    pub protected_files: Vec<String>,
    /// Minimum number of passing tests (prevents test deletion)
    pub min_test_count: usize,
    /// Maximum binary size in MB (prevents bloat)
    pub max_binary_size_mb: f64,
    /// If true, any test failure triggers immediate rollback
    pub rollback_on_any_test_failure: bool,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            protected_files: PROTECTED_PATHS.iter().map(|s| s.to_string()).collect(),
            min_test_count: 5000,
            max_binary_size_mb: 50.0,
            rollback_on_any_test_failure: true,
        }
    }
}

/// Rating for a generation's outcome, using the garden aesthetic
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GenerationRating {
    /// Score >= baseline + improvement_threshold
    Bloom,
    /// Score >= baseline (no regression, marginal improvement)
    Grow,
    /// Score < baseline but within tolerance
    Wilt,
    /// Score significantly below baseline or compilation failure
    Frost,
}

impl std::fmt::Display for GenerationRating {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bloom => write!(f, "BLOOM 🌸"),
            Self::Grow => write!(f, "GROW 🌿"),
            Self::Wilt => write!(f, "WILT 🥀"),
            Self::Frost => write!(f, "FROST ❄️"),
        }
    }
}

/// Check if a path is protected from evolution mutations
///
/// Uses proper path prefix matching with canonicalization to prevent bypasses
/// via symlinks, relative paths, or substring tricks.
///
/// This is the SHARED protected-path policy for every self-modification entry
/// point: the evolution daemon's hypothesis / apply gates and the `selfware
/// improve` command all call this function, so a path added to
/// [`PROTECTED_PATHS`] (e.g. a repository instruction file like `AGENTS.md`)
/// is refused by every gate at once. Existing call sites must never be
/// weakened around it.
pub fn is_protected(path: &std::path::Path) -> bool {
    crate::evolve::is_protected_path(path)
}

#[cfg(test)]
#[path = "../../tests/unit/evolution/mod_test.rs"]
mod tests;

#[cfg(test)]
mod binary_size_measurement_tests {
    use super::*;

    #[test]
    fn unmeasured_binary_size_is_incomplete_and_gets_no_perfect_size_credit() {
        let weights = FitnessWeights::default();
        let unmeasured = FitnessMetrics {
            sab_score: 60.0,
            tokens_used: Some(250_000),
            token_budget: 500_000,
            wall_clock_secs: 1800.0,
            full_evaluation_secs: None,
            timeout_secs: 3600.0,
            test_pass_pct: 60.0,
            binary_size_mb: 0.0,
            max_binary_size_mb: 50.0,
            tests_passed: 60,
            tests_total: 100,
            visual_score: 0.0,
            compile_verified: None,
            test_verified: None,
            clippy_verified: None,
            rustfmt_verified: None,
        };
        assert!(!unmeasured.has_measured_binary_size());
        assert!(!unmeasured.is_complete());

        let tiny_measured = FitnessMetrics {
            binary_size_mb: 0.5,
            ..unmeasured.clone()
        };
        assert!(tiny_measured.has_measured_binary_size());
        assert!(tiny_measured.is_complete());
        // Previously `binary_size_mb: 0.0` scored `normalized_size = 1.0` and beat every
        // real positive binary; with exclusion, a real tiny binary (normalized_size = 0.99,
        // above the 0.5625 non-size average) strictly outranks the unmeasured 0.0 stat.
        assert!(weights.composite(&tiny_measured) > weights.composite(&unmeasured));
    }
}
