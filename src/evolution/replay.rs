//! Deterministic Offline Replay Simulator
//!
//! Evaluates search policies cheaply and deterministically against recorded attempt
//! trees without invoking compilers, test suites, sandboxes, or LLMs.
//!
//! Based on the Dream-RSI historical replay paradigm (arXiv:2609.14858):
//! - The simulator presents the search policy with revealed prefix observations only.
//! - The policy selects candidate batches from legal root and frontier actions.
//! - Replay measures terminal quality, work (probes / tokens / latency), and parallelism.
//! - Policies are ranked by objective: J(π) = V_terminal(π) - β * Cost(π).

use super::policy::{LegalAction, PolicyDecision, PrefixObservation, PrefixView, SearchPolicy};
use super::tree_log::{AttemptStatus, AttemptTree};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Errors that can occur during offline replay simulation.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ReplayError {
    #[error("Batch size {size} exceeds maximum parallelism {max}")]
    BatchExceedsParallelism { size: usize, max: usize },
    #[error("Policy selected illegal action: {0}")]
    IllegalAction(String),
    #[error("Policy returned duplicate action in batch: {0}")]
    DuplicateActionInBatch(String),
    #[error("Policy returned conflicting actions on the same branch in a single batch: {0}")]
    DuplicateBranchInBatch(String),
    #[error("Replay exceeded maximum round cap of {0}")]
    PolicyLoopExceeded(usize),
    #[error("Validation set is empty or unreachable (no legal starting actions): {0}")]
    ValidationSetEmptyOrUnreachable(String),
    #[error("Evaluation set is empty: {0}")]
    EvaluationEmpty(String),
}

/// Factory producing boxed search policies for replay simulation.
pub type SearchPolicyFactory = Box<dyn Fn() -> Box<dyn SearchPolicy>>;

/// Comprehensive outcome report from an offline replay evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayReport {
    /// Name of the evaluated policy.
    pub policy_name: String,
    /// Exploration trade-off knob (beta) used during replay.
    pub beta: f64,
    /// Starting baseline score.
    pub baseline_score: f64,
    /// Highest composite score attained across revealed nodes.
    pub terminal_score: f64,
    /// Improvement delta (terminal - baseline).
    pub score_improvement: f64,
    /// Total probes (evaluations) spent by the policy.
    pub total_probes: usize,
    /// Total decision rounds taken by the policy.
    pub decision_rounds: usize,
    /// Effective sequential rounds: sum of ceil(batch_size / parallelism).
    pub effective_sequential_rounds: usize,
    /// Parallel penalty: mean sequential rounds per probe. Lower is better.
    pub parallel_penalty: f64,
    /// Simulated total wall-clock time in ms.
    pub total_wall_time_ms: u64,
    /// Total tokens consumed across probed attempts.
    pub total_tokens: u64,
    /// True iff at least one revealed node reported `tokens_used: Some(_)`.
    #[serde(default)]
    pub tokens_measured: bool,
    /// True iff at least one revealed candidate `Evaluated` node (not merely the
    /// shared `Baseline` / `att-baseline` node) had `composite_score: Some(_)`.
    #[serde(default)]
    pub terminal_score_measured: bool,
    /// Objective function value: J(π) = V_terminal - β * (probes / total_nodes).
    pub objective_value: f64,
    /// Pareto reward: improvement - λ * parallel_penalty.
    pub pareto_reward: f64,
    /// Reason given for terminating exploration.
    pub stop_reason: String,
    /// Ordered list of node IDs revealed during the replay.
    pub revealed_node_ids: Vec<String>,
}

/// Comprehensive outcome report from an offline replay evaluation across multiple attempt trees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiTreeEvaluation {
    /// Policy name.
    pub policy_name: String,
    /// Exploration trade-off knob (beta).
    pub beta: f64,
    /// Number of trees evaluated.
    pub tree_count: usize,
    /// Average terminal score across trees.
    pub mean_terminal_score: f64,
    /// Average score improvement over baseline.
    pub mean_improvement: f64,
    /// Average probe count per tree.
    pub mean_probes: f64,
    /// Average objective value J(π) across trees.
    pub mean_objective_value: f64,
    /// Average Pareto reward across trees.
    pub mean_pareto_reward: f64,
    /// Cumulative tokens consumed across all trees.
    pub cumulative_tokens: u64,
    /// True iff at least one revealed node across the evaluated trees had `tokens_used: Some(_)`.
    #[serde(default)]
    pub tokens_measured: bool,
    /// True iff every evaluated tree had a measured terminal composite score.
    #[serde(default)]
    pub terminal_score_measured: bool,
    /// Cumulative simulated wall time in ms across all trees.
    pub cumulative_wall_time_ms: u64,
    /// Per-tree replay reports.
    pub per_tree_reports: Vec<ReplayReport>,
}

/// Outcome report comparing candidate policies on held-out validation data vs discovery cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyValidationSummary {
    /// Name of the search policy.
    pub policy_name: String,
    /// Cumulative probes expended during discovery.
    pub discovery_probes: usize,
    /// Cumulative tokens expended during discovery.
    pub discovery_tokens: u64,
    /// True iff at least one revealed node in discovery had `tokens_used: Some(_)`.
    #[serde(default)]
    pub discovery_tokens_measured: bool,
    /// Discovery objective value J.
    pub discovery_objective: f64,
    /// Held-out validation mean terminal score.
    pub validation_terminal_score: f64,
    /// Held-out validation objective value J.
    pub validation_objective: f64,
    /// True iff every validation tree produced a measured terminal composite score.
    #[serde(default)]
    pub validation_score_measured: bool,
    /// Whether this policy outperformed the incumbent baseline on held-out validation.
    pub beats_incumbent: bool,
}

/// Alias for [`PolicyValidationSummary`] policy evaluation summaries.
pub type PolicyEvaluation = PolicyValidationSummary;

/// Measures the ranking concordance of search policies across multiple attempt trees.
///
/// Uses Kendall's coefficient of concordance (W) to determine whether the relative
/// ranking of policies is mathematically consistent across diverse attempt trees
/// (W in [0, 1]). W >= 0.70 indicates high concordance; W < 0.70 indicates
/// tree-dependent volatility where policy promotion should be held.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankingStability {
    /// Kendall's W coefficient of concordance [0.0, 1.0].
    pub kendall_w: f64,
    /// Whether Kendall's W meets or exceeds the stability threshold (0.70).
    pub is_stable: bool,
    /// Number of attempt trees evaluated.
    pub tree_count: usize,
    /// Number of search policies compared.
    pub policy_count: usize,
    /// Per-tree rankings: for each tree index, a list of (policy_name, rank, objective_value).
    pub per_tree_rankings: Vec<Vec<(String, usize, f64)>>,
}

fn default_beta() -> f64 {
    0.2
}

/// Outcome of candidate evaluation across discovery and validation trees,
/// including cross-tree ranking stability analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayValidationOutcome {
    /// Candidate summaries ranked descending by validation objective.
    pub summaries: Vec<PolicyValidationSummary>,
    /// Ranking stability across discovery trees, if >= 2 discovery trees.
    pub discovery_stability: Option<RankingStability>,
    /// Ranking stability across validation trees, if >= 2 validation trees.
    pub validation_stability: Option<RankingStability>,
    /// Exploration/exploitation trade-off factor beta used during evaluation.
    #[serde(default = "default_beta")]
    pub beta: f64,
}

/// Computes the canonical SHA-256 evidence hash binding a promoted policy to its replay evaluation outcome
/// and the provenance of its inputs (attempt-tree file digests and replay report digest).
pub fn compute_policy_evidence_hash(
    winner_name: &str,
    validation_objective: f64,
    incumbent_objective: f64,
    kendall_w: f64,
    beta: f64,
    tree_digests: &[String],
    report_digest: &str,
) -> String {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(winner_name.trim().as_bytes());
    hasher.update(
        format!(
            ":{:.6}:{:.6}:{:.6}:{:.6}",
            validation_objective, incumbent_objective, kendall_w, beta
        )
        .as_bytes(),
    );
    for digest in tree_digests {
        hasher.update(b":tree:");
        hasher.update(digest.as_bytes());
    }
    if !report_digest.is_empty() {
        hasher.update(b":report:");
        hasher.update(report_digest.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// Explicit promotion readiness decision incorporating required evidence,
/// ranking stability across validation trees, and objective improvement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PromotionReadiness {
    /// Candidate has demonstrated verified improvement, satisfies required evidence,
    /// and exhibits ranking stability across validation trees (Kendall's W >= 0.70).
    Ready {
        winner_name: String,
        validation_objective: f64,
        incumbent_objective: f64,
        kendall_w: f64,
        #[serde(default = "default_beta")]
        beta: f64,
    },
    /// Candidate has higher mean objective than incumbent, but ranking across validation
    /// trees is volatile (Kendall's W < 0.70). Promotion is strictly blocked.
    BlockedByInstability {
        winner_name: String,
        validation_objective: f64,
        incumbent_objective: f64,
        kendall_w: f64,
    },
    /// Incumbent policy remains optimal; top candidate did not beat incumbent baseline.
    RetainIncumbent {
        incumbent_objective: f64,
        best_candidate_name: Option<String>,
        best_candidate_objective: Option<f64>,
    },
    /// Insufficient evidence to decide (e.g. fewer than 2 validation trees to assess stability).
    InsufficientEvidence { reason: String },
}

impl ReplayValidationOutcome {
    /// Computes a canonical SHA-256 digest over all replay evaluation outcome metrics,
    /// ensuring cryptographic provenance for policy promotion.
    pub fn report_digest(&self) -> String {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        for s in &self.summaries {
            hasher.update(
                format!(
                    "{}:{}:{}:{:.6}:{:.6}:{};",
                    s.policy_name,
                    s.discovery_probes,
                    s.discovery_tokens,
                    s.validation_terminal_score,
                    s.validation_objective,
                    s.beats_incumbent
                )
                .as_bytes(),
            );
        }
        if let Some(ref d) = self.discovery_stability {
            hasher.update(
                format!("disc:{:.6}:{}:{};", d.kendall_w, d.tree_count, d.is_stable).as_bytes(),
            );
        }
        if let Some(ref v) = self.validation_stability {
            hasher.update(
                format!("val:{:.6}:{}:{};", v.kendall_w, v.tree_count, v.is_stable).as_bytes(),
            );
        }
        hasher.update(format!("beta:{:.6}", self.beta).as_bytes());
        format!("{:x}", hasher.finalize())
    }

    /// Explicitly determines whether the top candidate policy qualifies for promotion.
    pub fn promotion_readiness(&self) -> PromotionReadiness {
        if !self.summaries.is_empty() && self.summaries.iter().all(|s| !s.validation_score_measured)
        {
            return PromotionReadiness::InsufficientEvidence {
                reason: "validation attempt trees lack measured composite scores on revealed Evaluated candidate nodes"
                    .to_string(),
            };
        }

        let incumbent_summary = self
            .summaries
            .iter()
            .find(|s| s.policy_name.contains("Incumbent"));
        let incumbent_obj = incumbent_summary
            .map(|s| s.validation_objective)
            .unwrap_or(0.0);

        let top_candidate = self
            .summaries
            .iter()
            .find(|s| !s.policy_name.contains("Incumbent"));

        let top = match top_candidate {
            Some(t) => t,
            None => {
                if incumbent_summary.is_some_and(|s| !s.validation_score_measured) {
                    return PromotionReadiness::InsufficientEvidence {
                        reason: "incumbent validation score is unmeasured".to_string(),
                    };
                }
                return PromotionReadiness::RetainIncumbent {
                    incumbent_objective: incumbent_obj,
                    best_candidate_name: None,
                    best_candidate_objective: None,
                };
            }
        };

        if !top.validation_score_measured
            || incumbent_summary.is_some_and(|s| !s.validation_score_measured)
        {
            return PromotionReadiness::InsufficientEvidence {
                reason: "validation attempt trees lack measured composite scores on revealed Evaluated candidate nodes"
                    .to_string(),
            };
        }

        if !top.beats_incumbent || top.validation_objective <= incumbent_obj {
            return PromotionReadiness::RetainIncumbent {
                incumbent_objective: incumbent_obj,
                best_candidate_name: Some(top.policy_name.clone()),
                best_candidate_objective: Some(top.validation_objective),
            };
        }

        // Top candidate beats incumbent. Check ranking stability evidence.
        match &self.validation_stability {
            Some(stability) => {
                if stability.is_stable {
                    PromotionReadiness::Ready {
                        winner_name: top.policy_name.clone(),
                        validation_objective: top.validation_objective,
                        incumbent_objective: incumbent_obj,
                        kendall_w: stability.kendall_w,
                        beta: self.beta,
                    }
                } else {
                    PromotionReadiness::BlockedByInstability {
                        winner_name: top.policy_name.clone(),
                        validation_objective: top.validation_objective,
                        incumbent_objective: incumbent_obj,
                        kendall_w: stability.kendall_w,
                    }
                }
            }
            None => PromotionReadiness::InsufficientEvidence {
                reason: "ranking stability evaluation requires at least 2 validation trees"
                    .to_string(),
            },
        }
    }
}

/// Deterministic replay simulator executing search policies over an `AttemptTree`.
#[derive(Debug, Clone)]
pub struct ReplaySimulator {
    pub tree: AttemptTree,
    pub baseline_score: f64,
    /// Explicit caller-supplied baseline score (`Some(0.0)` is an explicit zero baseline;
    /// `None` means unspecified and falls back to the tree's `Baseline` node if measured).
    pub explicit_baseline_score: Option<f64>,
    pub max_parallelism: usize,
    pub max_rounds: usize,
    pub lambda: f64,
}

impl ReplaySimulator {
    /// Create a new replay simulator for an attempt tree and legacy `f64` baseline score
    /// (`baseline_score <= 0.0` is treated as the legacy "unspecified" sentinel; use
    /// [`Self::with_explicit_baseline`] to distinguish an explicit `Some(0.0)` measurement
    /// from `None`).
    pub fn new(tree: AttemptTree, baseline_score: f64) -> Self {
        Self {
            tree,
            baseline_score,
            explicit_baseline_score: (baseline_score > 0.0).then_some(baseline_score),
            max_parallelism: 4,
            max_rounds: 1000,
            lambda: 0.1,
        }
    }

    /// Create a new replay simulator distinguishing an explicit caller-supplied baseline
    /// (`Some(score)`, including `Some(0.0)`) from an unspecified baseline (`None`).
    pub fn with_explicit_baseline(tree: AttemptTree, baseline_score: Option<f64>) -> Self {
        Self {
            tree,
            baseline_score: baseline_score.unwrap_or(0.0),
            explicit_baseline_score: baseline_score,
            max_parallelism: 4,
            max_rounds: 1000,
            lambda: 0.1,
        }
    }

    /// Set maximum parallel worker capacity (W).
    pub fn with_max_parallelism(mut self, parallelism: usize) -> Self {
        self.max_parallelism = parallelism.max(1);
        self
    }

    /// Set safety cap on maximum decision rounds.
    pub fn with_max_rounds(mut self, max_rounds: usize) -> Self {
        self.max_rounds = max_rounds;
        self
    }

    /// Set lambda weight for parallel penalty in Pareto reward calculation.
    pub fn with_lambda(mut self, lambda: f64) -> Self {
        self.lambda = lambda;
        self
    }

    /// Run offline replay for a search policy under a specific beta knob.
    pub fn evaluate_policy(
        &self,
        policy: &mut dyn SearchPolicy,
        beta: f64,
    ) -> Result<ReplayReport, ReplayError> {
        if let Err(e) = self.tree.validate_ancestry() {
            return Err(ReplayError::ValidationSetEmptyOrUnreachable(format!(
                "tree has invalid ancestry: {e}"
            )));
        }

        // Pre-discover baseline node if present; treated as already known at round 0.
        // Distinguish an explicit caller baseline (`Option<f64>`) from "unspecified" (`None`).
        let tree_baseline_score = self
            .tree
            .nodes()
            .iter()
            .find(|n| n.status == AttemptStatus::Baseline || n.id == "att-baseline")
            .filter(|n| matches!(n.status, AttemptStatus::Evaluated | AttemptStatus::Baseline))
            .and_then(|n| n.composite_score);
        let resolved_baseline_score = self.explicit_baseline_score.or(tree_baseline_score);
        let effective_baseline_score = resolved_baseline_score.unwrap_or(0.0);

        let mut revealed_ids: HashSet<String> = HashSet::new();
        let mut baseline_order: Vec<String> = Vec::new();
        for node in self.tree.nodes() {
            if node.status == AttemptStatus::Baseline || node.id == "att-baseline" {
                revealed_ids.insert(node.id.clone());
                baseline_order.push(node.id.clone());
            }
        }

        let mut revealed_order: Vec<String> = Vec::new();
        let mut decision_rounds = 0;
        let mut effective_sequential_rounds = 0;
        let mut total_wall_time_ms: u64 = 0;
        let mut total_tokens: u64 = 0;
        let mut tokens_measured = false;
        let mut stop_reason = String::from("Exhausted legal actions");

        while decision_rounds < self.max_rounds {
            // Determine legal actions strictly from revealed prefix
            let legal_actions = self.compute_legal_actions(&revealed_ids);
            if legal_actions.is_empty() {
                if decision_rounds == 0 {
                    return Err(ReplayError::ValidationSetEmptyOrUnreachable(
                        "tree has zero reachable root nodes (all attempts depend on unrevealed parents)"
                            .into(),
                    ));
                }
                stop_reason = "No legal actions remaining in tree".into();
                break;
            }

            // Construct prefix view with revealed observations (including baseline)
            let all_revealed: Vec<String> = baseline_order
                .iter()
                .chain(revealed_order.iter())
                .cloned()
                .collect();
            let prefix_obs =
                self.build_prefix_observations(&all_revealed, effective_baseline_score);
            let prefix =
                PrefixView::new(prefix_obs, effective_baseline_score, self.max_parallelism);

            // Policy decides next action batch
            let decision = policy.decide(&prefix, &legal_actions, beta);

            match decision {
                PolicyDecision::Stop { reason } => {
                    stop_reason = reason;
                    break;
                }
                PolicyDecision::SelectBatch(batch) => {
                    if batch.is_empty() {
                        stop_reason = "Policy returned empty batch".into();
                        break;
                    }

                    if batch.len() > self.max_parallelism {
                        return Err(ReplayError::BatchExceedsParallelism {
                            size: batch.len(),
                            max: self.max_parallelism,
                        });
                    }

                    // Validate batch validity and independence
                    let legal_set: HashSet<&str> =
                        legal_actions.iter().map(|a| a.node_id()).collect();
                    let mut batch_nodes = HashSet::new();
                    let mut batch_branches = HashSet::new();

                    for action in &batch {
                        let nid = action.node_id();
                        let bid = action.branch_id();

                        if !legal_set.contains(nid) {
                            return Err(ReplayError::IllegalAction(nid.to_string()));
                        }
                        if !batch_nodes.insert(nid) {
                            return Err(ReplayError::DuplicateActionInBatch(nid.to_string()));
                        }
                        if !batch_branches.insert(bid) {
                            return Err(ReplayError::DuplicateBranchInBatch(bid.to_string()));
                        }
                    }

                    // Reveal batch
                    let mut batch_max_wall_ms: u64 = 0;
                    for action in &batch {
                        let nid = action.node_id();
                        revealed_ids.insert(nid.to_string());
                        revealed_order.push(nid.to_string());

                        if let Some(node) = self.tree.get(nid) {
                            batch_max_wall_ms = batch_max_wall_ms.max(node.wall_time_ms);
                            if let Some(tok) = node.tokens_used {
                                total_tokens += tok;
                                tokens_measured = true;
                            }
                        }
                    }

                    total_wall_time_ms += batch_max_wall_ms;
                    decision_rounds += 1;
                    let seq_rounds = batch.len().div_ceil(self.max_parallelism);
                    effective_sequential_rounds += seq_rounds;
                }
            }
        }

        if decision_rounds >= self.max_rounds {
            return Err(ReplayError::PolicyLoopExceeded(self.max_rounds));
        }

        // Calculate outcomes: only revealed candidate `Evaluated` nodes (never the
        // shared `Baseline` / `att-baseline` root alone) constitute a measured
        // candidate terminal score.
        let total_probes = revealed_order.len();
        let measured_candidate_scores: Vec<f64> = revealed_order
            .iter()
            .filter_map(|id| self.tree.get(id))
            .filter(|n| n.status == AttemptStatus::Evaluated && n.id != "att-baseline")
            .filter_map(|n| n.composite_score)
            .collect();
        let terminal_score_measured = !measured_candidate_scores.is_empty();
        let terminal_score = match (terminal_score_measured, resolved_baseline_score) {
            (true, Some(base)) => measured_candidate_scores.into_iter().fold(base, f64::max),
            (true, None) => measured_candidate_scores
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max),
            (false, _) => 0.0,
        };

        let score_improvement = if terminal_score_measured {
            terminal_score - resolved_baseline_score.unwrap_or(terminal_score)
        } else {
            0.0
        };
        let parallel_penalty = if total_probes > 0 {
            effective_sequential_rounds as f64 / total_probes as f64
        } else {
            1.0
        };

        let normalized_probe_cost = total_probes as f64 / self.tree.len().max(1) as f64;
        let objective_value = terminal_score - beta * normalized_probe_cost;
        let pareto_reward = score_improvement - self.lambda * parallel_penalty;

        Ok(ReplayReport {
            policy_name: policy.name().to_string(),
            beta,
            baseline_score: effective_baseline_score,
            terminal_score,
            score_improvement,
            total_probes,
            decision_rounds,
            effective_sequential_rounds,
            parallel_penalty,
            total_wall_time_ms,
            total_tokens,
            tokens_measured,
            terminal_score_measured,
            objective_value,
            pareto_reward,
            stop_reason,
            revealed_node_ids: revealed_order,
        })
    }

    /// Sweep beta parameter over a set of values for a policy constructor.
    pub fn sweep_beta<F>(
        &self,
        make_policy: F,
        betas: &[f64],
    ) -> Result<Vec<ReplayReport>, ReplayError>
    where
        F: Fn() -> Box<dyn SearchPolicy>,
    {
        let mut reports = Vec::new();
        for &beta in betas {
            let mut policy = make_policy();
            let report = self.evaluate_policy(policy.as_mut(), beta)?;
            reports.push(report);
        }
        Ok(reports)
    }

    /// Compare multiple search policies side-by-side under the same attempt tree and beta.
    /// Results are returned ranked by objective value (highest first).
    pub fn compare_policies(
        &self,
        policies: &mut [Box<dyn SearchPolicy>],
        beta: f64,
    ) -> Result<Vec<ReplayReport>, ReplayError> {
        let mut reports = Vec::new();
        for policy in policies.iter_mut() {
            let report = self.evaluate_policy(policy.as_mut(), beta)?;
            reports.push(report);
        }

        // Sort by objective value descending
        reports.sort_by(|a, b| {
            b.objective_value
                .partial_cmp(&a.objective_value)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Ok(reports)
    }

    /// Evaluates a policy across multiple attempt trees using a policy factory closure.
    pub fn evaluate_policy_across_trees<F>(
        trees: &[AttemptTree],
        baseline_score: f64,
        max_parallelism: usize,
        make_policy: &F,
        beta: f64,
    ) -> Result<MultiTreeEvaluation, ReplayError>
    where
        F: Fn() -> Box<dyn SearchPolicy>,
    {
        Self::evaluate_policy_across_trees_with_baseline(
            trees,
            (baseline_score > 0.0).then_some(baseline_score),
            max_parallelism,
            make_policy,
            beta,
        )
    }

    /// Evaluates a policy across multiple attempt trees with an explicit optional baseline
    /// (`Some(0.0)` is an explicit zero baseline; `None` means unspecified).
    pub fn evaluate_policy_across_trees_with_baseline<F>(
        trees: &[AttemptTree],
        explicit_baseline_score: Option<f64>,
        max_parallelism: usize,
        make_policy: &F,
        beta: f64,
    ) -> Result<MultiTreeEvaluation, ReplayError>
    where
        F: Fn() -> Box<dyn SearchPolicy>,
    {
        if trees.is_empty() {
            return Err(ReplayError::ValidationSetEmptyOrUnreachable(
                "attempt tree set is empty".to_string(),
            ));
        }
        let mut reports = Vec::new();
        let mut cumulative_tokens = 0;
        let mut tokens_measured = false;
        let mut cumulative_wall_time_ms = 0;
        let mut policy_name = String::new();

        for tree in trees {
            let sim =
                ReplaySimulator::with_explicit_baseline(tree.clone(), explicit_baseline_score)
                    .with_max_parallelism(max_parallelism);
            let mut policy = make_policy();
            policy_name = policy.name().to_string();
            let report = sim.evaluate_policy(policy.as_mut(), beta)?;
            cumulative_tokens += report.total_tokens;
            tokens_measured |= report.tokens_measured;
            cumulative_wall_time_ms += report.total_wall_time_ms;
            reports.push(report);
        }

        let terminal_score_measured =
            !reports.is_empty() && reports.iter().all(|r| r.terminal_score_measured);
        let n = reports.len().max(1) as f64;
        let mean_terminal_score = reports.iter().map(|r| r.terminal_score).sum::<f64>() / n;
        let mean_improvement = reports.iter().map(|r| r.score_improvement).sum::<f64>() / n;
        let mean_probes = reports.iter().map(|r| r.total_probes as f64).sum::<f64>() / n;
        let mean_objective_value = reports.iter().map(|r| r.objective_value).sum::<f64>() / n;
        let mean_pareto_reward = reports.iter().map(|r| r.pareto_reward).sum::<f64>() / n;

        Ok(MultiTreeEvaluation {
            policy_name,
            beta,
            tree_count: reports.len(),
            mean_terminal_score,
            mean_improvement,
            mean_probes,
            mean_objective_value,
            mean_pareto_reward,
            cumulative_tokens,
            tokens_measured,
            terminal_score_measured,
            cumulative_wall_time_ms,
            per_tree_reports: reports,
        })
    }

    /// Evaluates candidate policies against discovery trees and held-out validation trees,
    /// measuring discovery costs vs validation quality, cross-tree ranking stability, and judging candidates against the incumbent.
    pub fn evaluate_candidates_full(
        discovery_trees: &[AttemptTree],
        validation_trees: &[AttemptTree],
        baseline_score: f64,
        max_parallelism: usize,
        candidate_factories: &[(&'static str, SearchPolicyFactory)],
        beta: f64,
    ) -> Result<ReplayValidationOutcome, ReplayError> {
        Self::evaluate_candidates_full_with_baseline(
            discovery_trees,
            validation_trees,
            (baseline_score > 0.0).then_some(baseline_score),
            max_parallelism,
            candidate_factories,
            beta,
        )
    }

    /// Evaluates candidate policies with an explicit optional caller baseline (`Some(0.0)`
    /// is treated as an explicit measured zero baseline; `None` means unspecified).
    pub fn evaluate_candidates_full_with_baseline(
        discovery_trees: &[AttemptTree],
        validation_trees: &[AttemptTree],
        explicit_baseline_score: Option<f64>,
        max_parallelism: usize,
        candidate_factories: &[(&'static str, SearchPolicyFactory)],
        beta: f64,
    ) -> Result<ReplayValidationOutcome, ReplayError> {
        let mut summaries = Vec::new();
        let mut incumbent_validation_obj = 0.0;
        let mut incumbent_score_measured = false;
        let mut found_incumbent = false;
        let mut disc_evals = Vec::new();
        let mut val_evals = Vec::new();

        // First pass: evaluate on discovery and validation
        for (label, make_policy) in candidate_factories {
            let disc_eval = Self::evaluate_policy_across_trees_with_baseline(
                discovery_trees,
                explicit_baseline_score,
                max_parallelism,
                make_policy,
                beta,
            )?;
            let val_eval = Self::evaluate_policy_across_trees_with_baseline(
                validation_trees,
                explicit_baseline_score,
                max_parallelism,
                make_policy,
                beta,
            )?;

            if disc_eval.tree_count != discovery_trees.len()
                || val_eval.tree_count != validation_trees.len()
            {
                return Err(ReplayError::ValidationSetEmptyOrUnreachable(format!(
                    "evaluated tree count ({}/{}) did not match requested ({}/{})",
                    disc_eval.tree_count,
                    val_eval.tree_count,
                    discovery_trees.len(),
                    validation_trees.len()
                )));
            }

            let is_incumbent =
                label.contains("Incumbent") || disc_eval.policy_name.contains("Incumbent");
            if is_incumbent {
                incumbent_validation_obj = val_eval.mean_objective_value;
                incumbent_score_measured = val_eval.terminal_score_measured;
                found_incumbent = true;
            }

            let disc_probes: usize = disc_eval
                .per_tree_reports
                .iter()
                .map(|r| r.total_probes)
                .sum();

            summaries.push(PolicyValidationSummary {
                policy_name: disc_eval.policy_name.clone(),
                discovery_probes: disc_probes,
                discovery_tokens: disc_eval.cumulative_tokens,
                discovery_tokens_measured: disc_eval.tokens_measured,
                discovery_objective: disc_eval.mean_objective_value,
                validation_terminal_score: val_eval.mean_terminal_score,
                validation_objective: val_eval.mean_objective_value,
                validation_score_measured: val_eval.terminal_score_measured,
                beats_incumbent: false,
            });

            disc_evals.push(disc_eval);
            val_evals.push(val_eval);
        }

        // Second pass: mark beats_incumbent only when both arms have measured validation scores
        // and not every policy's terminal score merely clamped to the shared baseline
        // (probe-cost differences alone on non-improving trees cannot beat the incumbent).
        let every_terminal_equals_shared_baseline = !val_evals.is_empty()
            && val_evals.iter().all(|e| {
                e.per_tree_reports.iter().all(|r| {
                    !r.terminal_score_measured
                        || (r.score_improvement <= 1e-12
                            && (r.terminal_score - r.baseline_score).abs() <= 1e-12)
                })
            })
            && summaries.windows(2).all(|w| {
                (w[0].validation_terminal_score - w[1].validation_terminal_score).abs() <= 1e-12
            });

        if found_incumbent && incumbent_score_measured && !every_terminal_equals_shared_baseline {
            for summary in &mut summaries {
                if !summary.policy_name.contains("Incumbent")
                    && summary.validation_score_measured
                    && summary.validation_objective > incumbent_validation_obj
                {
                    summary.beats_incumbent = true;
                }
            }
        }

        // Sort by validation objective descending
        summaries.sort_by(|a, b| {
            b.validation_objective
                .partial_cmp(&a.validation_objective)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let discovery_stability = if discovery_trees.len() > 1 && candidate_factories.len() > 1 {
            match Self::compute_ranking_stability(&disc_evals) {
                Ok(stab) => Some(stab),
                Err(err) => {
                    tracing::warn!("Failed to compute discovery ranking stability: {err}");
                    None
                }
            }
        } else {
            None
        };

        let validation_stability = if validation_trees.len() > 1
            && candidate_factories.len() > 1
            && val_evals
                .iter()
                .all(|e| e.tree_count == validation_trees.len())
        {
            match Self::compute_ranking_stability(&val_evals) {
                Ok(stab) => Some(stab),
                Err(err) => {
                    tracing::warn!("Failed to compute validation ranking stability: {err}");
                    None
                }
            }
        } else {
            None
        };

        Ok(ReplayValidationOutcome {
            summaries,
            discovery_stability,
            validation_stability,
            beta,
        })
    }

    /// Evaluates candidate policies against discovery trees and held-out validation trees,
    /// returning only the ranked summaries for backwards compatibility.
    pub fn evaluate_candidates_with_validation(
        discovery_trees: &[AttemptTree],
        validation_trees: &[AttemptTree],
        baseline_score: f64,
        max_parallelism: usize,
        candidate_factories: &[(&'static str, SearchPolicyFactory)],
        beta: f64,
    ) -> Result<Vec<PolicyValidationSummary>, ReplayError> {
        Self::evaluate_candidates_full(
            discovery_trees,
            validation_trees,
            baseline_score,
            max_parallelism,
            candidate_factories,
            beta,
        )
        .map(|outcome| outcome.summaries)
    }

    /// Computes Kendall's W coefficient of concordance across multiple attempt trees for a set of policies.
    pub fn compute_ranking_stability(
        evaluations: &[MultiTreeEvaluation],
    ) -> Result<RankingStability, ReplayError> {
        let policy_count = evaluations.len();
        if policy_count == 0 {
            return Err(ReplayError::EvaluationEmpty(
                "no policy evaluations provided".into(),
            ));
        }

        let tree_count = evaluations[0].tree_count;
        if tree_count == 0 {
            return Err(ReplayError::EvaluationEmpty("tree count is zero".into()));
        }

        for eval in evaluations {
            if eval.tree_count != tree_count || eval.per_tree_reports.len() != tree_count {
                return Err(ReplayError::EvaluationEmpty(
                    "mismatched tree counts across evaluations".into(),
                ));
            }
        }

        if tree_count < 2 || policy_count < 2 {
            let mut per_tree_rankings = Vec::with_capacity(tree_count);
            for t in 0..tree_count {
                let mut tree_ranks = Vec::with_capacity(policy_count);
                for (p_idx, eval) in evaluations.iter().enumerate() {
                    tree_ranks.push((
                        eval.policy_name.clone(),
                        p_idx + 1,
                        eval.per_tree_reports[t].objective_value,
                    ));
                }
                per_tree_rankings.push(tree_ranks);
            }
            // Rule 3: Honest status over optimistic success.
            // With fewer than 2 trees or 2 policies, concordance has zero degrees
            // of freedom; claiming W = 1.0 and is_stable: true is a false green badge.
            return Ok(RankingStability {
                kendall_w: 0.0,
                is_stable: false,
                tree_count,
                policy_count,
                per_tree_rankings,
            });
        }

        let m = policy_count as f64;
        let n = tree_count as f64;

        let mut per_tree_rankings: Vec<Vec<(String, usize, f64)>> = Vec::with_capacity(tree_count);
        let mut rank_sums = vec![0.0; policy_count];

        let mut total_tie_correction = 0.0;

        for t in 0..tree_count {
            let mut scored_policies: Vec<(usize, String, f64)> = evaluations
                .iter()
                .enumerate()
                .map(|(idx, eval)| {
                    (
                        idx,
                        eval.policy_name.clone(),
                        eval.per_tree_reports[t].objective_value,
                    )
                })
                .collect();

            // Sort by score descending. For presentation order, use policy name as secondary,
            // but assign IDENTICAL fractional mid-ranks to tied policies so ties do not manufacture
            // artificial variance or stability.
            scored_policies.sort_by(|a, b| {
                b.2.partial_cmp(&a.2)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });

            let mut tree_ranking = Vec::with_capacity(policy_count);
            let mut tree_tie_correction = 0.0;
            let mut i = 0;

            while i < policy_count {
                let mut j = i + 1;
                while j < policy_count && (scored_policies[j].2 - scored_policies[i].2).abs() < 1e-9
                {
                    j += 1;
                }
                let tie_size = (j - i) as f64;
                if tie_size > 1.0 {
                    tree_tie_correction += tie_size.powi(3) - tie_size;
                }

                // Fractional mid-rank: arithmetic mean of positions [i + 1, ..., j]
                let mid_rank = (i + 1 + j) as f64 / 2.0;

                for &(p_idx, ref name, score) in &scored_policies[i..j] {
                    rank_sums[p_idx] += mid_rank;
                    tree_ranking.push((name.clone(), mid_rank.round() as usize, score));
                }
                i = j;
            }

            total_tie_correction += tree_tie_correction;
            per_tree_rankings.push(tree_ranking);
        }

        let r_bar = n * (m + 1.0) / 2.0;
        let s: f64 = rank_sums.iter().map(|r| (r - r_bar).powi(2)).sum();
        let max_s = ((n.powi(2) * (m.powi(3) - m)) - (n * total_tie_correction)) / 12.0;

        let kendall_w = if max_s > 1e-9 {
            (s / max_s).clamp(0.0, 1.0)
        } else {
            // When all policies have identical scores on every tree, there is zero
            // evidence of ranking preference (distinguishable variance = 0). W is 0.0.
            0.0
        };

        let is_stable = kendall_w >= 0.70;

        Ok(RankingStability {
            kendall_w,
            is_stable,
            tree_count,
            policy_count,
            per_tree_rankings,
        })
    }

    /// Helper to find legal roots and legal frontiers given the set of revealed node IDs.
    fn compute_legal_actions(&self, revealed_ids: &HashSet<String>) -> Vec<LegalAction> {
        let mut legal = Vec::new();

        for node in self.tree.nodes() {
            if revealed_ids.contains(&node.id) {
                continue;
            }
            if node.branch_id == "control" {
                // Control anchors are shadow environment verification tests, not exploration actions
                continue;
            }

            match &node.parent_id {
                None => {
                    // Unrevealed root is legal
                    legal.push(LegalAction::OpenRoot {
                        branch_id: node.branch_id.clone(),
                        node_id: node.id.clone(),
                    });
                }
                Some(pid) => {
                    // Refinement is legal only if parent has already been revealed
                    if revealed_ids.contains(pid) {
                        let is_root = node.is_open_root_action();

                        if is_root {
                            legal.push(LegalAction::OpenRoot {
                                branch_id: node.branch_id.clone(),
                                node_id: node.id.clone(),
                            });
                        } else {
                            legal.push(LegalAction::RefineFrontier {
                                branch_id: node.branch_id.clone(),
                                parent_id: pid.clone(),
                                node_id: node.id.clone(),
                            });
                        }
                    }
                }
            }
        }

        legal
    }

    /// Helper to construct PrefixObservation sequence in chronological reveal order.
    fn build_prefix_observations(
        &self,
        revealed_order: &[String],
        baseline_score: f64,
    ) -> Vec<PrefixObservation> {
        let mut observations = Vec::new();

        for id in revealed_order {
            if let Some(node) = self.tree.get(id) {
                let eligible_score = matches!(
                    node.status,
                    AttemptStatus::Evaluated | AttemptStatus::Baseline
                )
                .then_some(node.composite_score)
                .flatten();
                let parent_score = node
                    .parent_id
                    .as_ref()
                    .and_then(|pid| self.tree.get(pid))
                    .filter(|p| {
                        matches!(p.status, AttemptStatus::Evaluated | AttemptStatus::Baseline)
                    })
                    .and_then(|p| p.composite_score);

                let delta_vs_parent = match (eligible_score, parent_score) {
                    (Some(curr), Some(par)) => Some(curr - par),
                    _ => None,
                };

                let delta_vs_baseline = eligible_score.map(|s| s - baseline_score);

                // Depth within the branch, via the shared guarded walker: a cyclic
                // parent chain must terminate rather than spin.
                let depth = crate::evolution::tree_log::guarded_ancestry_depth(&node.id, |pid| {
                    self.tree.get(pid).and_then(|p| p.parent_id.clone())
                });

                observations.push(PrefixObservation {
                    id: node.id.clone(),
                    branch_id: node.branch_id.clone(),
                    attempt_depth: depth,
                    parent_id: node.parent_id.clone(),
                    score: eligible_score,
                    status: node.status,
                    failure_class: node.failure_class,
                    failure_reason: node.failure_reason.clone(),
                    delta_vs_baseline,
                    delta_vs_parent,
                    tokens_used: node.tokens_used,
                    wall_time_ms: node.wall_time_ms,
                });
            }
        }

        observations
    }
}

#[cfg(test)]
#[path = "../../tests/unit/evolution/replay/replay_test.rs"]
mod tests;

#[cfg(test)]
mod terminal_score_and_validation_set_tests {
    use super::*;
    use crate::evolution::policy::{BreadthFirstPolicy, FixedPopulationPolicy, RefineTop1Policy};
    use crate::evolution::tree_log::{
        compute_sha256, ActionType, AttemptNode, AttemptStatus, AttemptTree, FailureClass,
    };

    fn make_attempt(
        id: &str,
        parent_id: Option<&str>,
        branch_id: &str,
        status: AttemptStatus,
        composite_score: Option<f64>,
    ) -> AttemptNode {
        AttemptNode {
            id: id.to_string(),
            parent_id: parent_id.map(str::to_string),
            generation: usize::from(parent_id.is_some()),
            branch_id: branch_id.to_string(),
            hypothesis_id: format!("hyp-{id}"),
            description: format!("attempt {id}"),
            diff_sha256: compute_sha256(id.as_bytes()),
            patch: None,
            sab_report_path: None,
            metrics: None,
            composite_score,
            tokens_used: Some(250),
            wall_time_ms: 100,
            status,
            failure_class: (status == AttemptStatus::InternalError)
                .then_some(FailureClass::EnvironmentError),
            failure_reason: None,
            output_tail: None,
            binary_sha256: None,
            base_commit: None,
            committed_commit: None,
            action_type: parent_id.map(|_| ActionType::OpenRoot),
            git_tree_id: None,
            created_at: "2026-12-15T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn replay_excludes_internal_error_scores_and_fails_closed_on_invalid_validation_tree() {
        let mut tree = AttemptTree::new();
        tree.add_node(make_attempt(
            "att-baseline",
            None,
            "baseline",
            AttemptStatus::Baseline,
            Some(0.70),
        ))
        .unwrap();
        tree.add_node(make_attempt(
            "att-tree-capture-err",
            Some("att-baseline"),
            "branch-err",
            AttemptStatus::InternalError,
            Some(0.99),
        ))
        .unwrap();
        tree.add_node(make_attempt(
            "att-valid-eval",
            Some("att-baseline"),
            "branch-ok",
            AttemptStatus::Evaluated,
            Some(0.78),
        ))
        .unwrap();

        let sim = ReplaySimulator::new(tree.clone(), 0.0).with_max_parallelism(2);
        let mut policy = BreadthFirstPolicy::new(2);
        let report = sim.evaluate_policy(&mut policy, 0.05).unwrap();
        assert!(report
            .revealed_node_ids
            .contains(&"att-tree-capture-err".to_string()));
        assert!((report.terminal_score - 0.78).abs() < 1e-9);
        assert!((report.score_improvement - 0.08).abs() < 1e-9);

        // Subset of validation trees having 0 reachable actions (empty tree) must fail closed, never skip!
        let empty_tree = AttemptTree::new();
        let factories: Vec<(&'static str, SearchPolicyFactory)> = vec![
            (
                "FixedPopulation (Incumbent)",
                Box::new(|| Box::new(FixedPopulationPolicy::new(2))),
            ),
            (
                "RefineTop1Policy",
                Box::new(|| Box::new(RefineTop1Policy::new(2))),
            ),
        ];
        let res = ReplaySimulator::evaluate_candidates_full(
            std::slice::from_ref(&tree),
            &[tree.clone(), tree.clone(), empty_tree],
            0.0,
            2,
            &factories,
            0.05,
        );
        assert!(matches!(
            res,
            Err(ReplayError::ValidationSetEmptyOrUnreachable(_))
        ));
    }

    #[test]
    fn replay_refuses_ready_on_all_failed_unmeasured_trees_and_distinguishes_explicit_zero_baseline(
    ) {
        // Build two validation trees where every attempt failed before fitness measurement
        // (`composite_score: None`, `tokens_used: None`) and policies take different probe counts
        // so probe-cost differences alone would otherwise separate objectives and reach W = 1.0!
        let build_all_failed_tree = |suffix: &str| {
            let mut tree = AttemptTree::new();
            let mut r1 = make_attempt(
                &format!("root-1-{suffix}"),
                None,
                "branch-a",
                AttemptStatus::CompileFailed,
                None,
            );
            r1.tokens_used = None;
            let mut r1_child = make_attempt(
                &format!("child-1-{suffix}"),
                Some(&format!("root-1-{suffix}")),
                "branch-a",
                AttemptStatus::CompileFailed,
                None,
            );
            r1_child.action_type = Some(ActionType::RefineFrontier);
            r1_child.tokens_used = None;
            let mut r2 = make_attempt(
                &format!("root-2-{suffix}"),
                None,
                "branch-b",
                AttemptStatus::TestFailed,
                None,
            );
            r2.tokens_used = None;
            tree.add_node(r1).unwrap();
            tree.add_node(r1_child).unwrap();
            tree.add_node(r2).unwrap();
            tree
        };

        let disc1 = build_all_failed_tree("d1");
        let val1 = build_all_failed_tree("v1");
        let val2 = build_all_failed_tree("v2");

        let factories: Vec<(&'static str, SearchPolicyFactory)> = vec![
            (
                "FixedPopulation (Incumbent)",
                Box::new(|| Box::new(FixedPopulationPolicy::new(3))),
            ),
            (
                "ParetoAdaptivePolicy",
                Box::new(|| Box::new(crate::evolution::policy::ParetoAdaptivePolicy::new())),
            ),
            (
                "RefineTop1Policy",
                Box::new(|| Box::new(RefineTop1Policy::new(1))),
            ),
        ];

        // 1. Unspecified baseline (`None` or legacy `0.0` sentinel): no node has `composite_score`,
        //    so `terminal_score_measured` and `discovery_tokens_measured` must be `false`,
        //    `beats_incumbent` must be `false`, and `promotion_readiness()` MUST return
        //    `PromotionReadiness::InsufficientEvidence` (NEVER `Ready`)!
        let unmeasured_outcome = ReplaySimulator::evaluate_candidates_full_with_baseline(
            std::slice::from_ref(&disc1),
            &[val1.clone(), val2.clone()],
            None,
            2,
            &factories,
            0.2,
        )
        .expect("replay succeeds cleanly on all-failed tree");

        for s in &unmeasured_outcome.summaries {
            assert!(
                !s.discovery_tokens_measured,
                "missing tokens_used on every revealed node must leave discovery_tokens_measured=false: {s:?}"
            );
            assert!(
                !s.validation_score_measured,
                "missing composite_score on every node must leave validation_score_measured=false: {s:?}"
            );
            assert!(
                !s.beats_incumbent,
                "unmeasured zero score must never claim beats_incumbent: {s:?}"
            );
        }
        assert!(
            matches!(
                unmeasured_outcome.promotion_readiness(),
                PromotionReadiness::InsufficientEvidence { .. }
            ),
            "all-unmeasured validation trees must return InsufficientEvidence, never Ready: {:?}",
            unmeasured_outcome.promotion_readiness()
        );

        // Legacy `0.0` sentinel via `evaluate_candidates_full` must also return `InsufficientEvidence`.
        let legacy_sentinel_outcome = ReplaySimulator::evaluate_candidates_full(
            std::slice::from_ref(&disc1),
            &[val1.clone(), val2.clone()],
            0.0,
            2,
            &factories,
            0.2,
        )
        .unwrap();
        assert!(matches!(
            legacy_sentinel_outcome.promotion_readiness(),
            PromotionReadiness::InsufficientEvidence { .. }
        ));

        // 2. Explicit caller-supplied baselines (`Some(0.0)` and `Some(0.5)`) on trees with zero
        //    measured `Baseline`/`Evaluated` node composites must STILL keep
        //    `terminal_score_measured = false`, `validation_score_measured = false`,
        //    `beats_incumbent = false`, and `PromotionReadiness::InsufficientEvidence`.
        for explicit_base in [Some(0.0), Some(0.5)] {
            let sim_unmeasured =
                ReplaySimulator::with_explicit_baseline(val1.clone(), explicit_base);
            let mut pol = FixedPopulationPolicy::new(2);
            let rep = sim_unmeasured.evaluate_policy(&mut pol, 0.2).unwrap();
            assert!(
                !rep.terminal_score_measured,
                "unmeasured tree with explicit baseline {explicit_base:?} must keep terminal_score_measured=false"
            );
            assert_eq!(rep.terminal_score, 0.0);
            assert_eq!(rep.score_improvement, 0.0);
            assert!(!rep.tokens_measured);

            let explicit_outcome = ReplaySimulator::evaluate_candidates_full_with_baseline(
                std::slice::from_ref(&disc1),
                &[val1.clone(), val2.clone()],
                explicit_base,
                2,
                &factories,
                0.2,
            )
            .unwrap();
            for s in &explicit_outcome.summaries {
                assert!(
                    !s.validation_score_measured,
                    "unmeasured validation tree with {explicit_base:?} must keep validation_score_measured=false: {s:?}"
                );
                assert!(
                    !s.beats_incumbent,
                    "unmeasured validation tree with {explicit_base:?} must keep beats_incumbent=false: {s:?}"
                );
            }
            assert!(
                matches!(
                    explicit_outcome.promotion_readiness(),
                    PromotionReadiness::InsufficientEvidence { .. }
                ),
                "unmeasured validation trees with {explicit_base:?} must return InsufficientEvidence: {:?}",
                explicit_outcome.promotion_readiness()
            );
        }

        // Also check `evaluate_candidates_full` with `baseline_score = 0.5` on unmeasured trees.
        let positive_baseline_unmeasured = ReplaySimulator::evaluate_candidates_full(
            std::slice::from_ref(&disc1),
            &[val1.clone(), val2.clone()],
            0.5,
            2,
            &factories,
            0.2,
        )
        .unwrap();
        assert!(matches!(
            positive_baseline_unmeasured.promotion_readiness(),
            PromotionReadiness::InsufficientEvidence { .. }
        ));

        // 3. When a revealed `Evaluated` node DOES have a measured `composite_score`,
        //    explicit `Some(0.0)` IS distinguished from unspecified `None` as the
        //    subtraction origin for `score_improvement`.
        let mut measured_tree = AttemptTree::new();
        measured_tree
            .add_node(make_attempt(
                "eval-root",
                None,
                "branch-a",
                AttemptStatus::Evaluated,
                Some(0.40),
            ))
            .unwrap();
        let rep_explicit_zero =
            ReplaySimulator::with_explicit_baseline(measured_tree.clone(), Some(0.0))
                .evaluate_policy(&mut FixedPopulationPolicy::new(1), 0.2)
                .unwrap();
        let rep_unspecified = ReplaySimulator::with_explicit_baseline(measured_tree, None)
            .evaluate_policy(&mut FixedPopulationPolicy::new(1), 0.2)
            .unwrap();
        assert!(rep_explicit_zero.terminal_score_measured);
        assert!((rep_explicit_zero.score_improvement - 0.40).abs() < 1e-9);
        assert!(rep_unspecified.terminal_score_measured);
        assert_eq!(rep_unspecified.score_improvement, 0.0);
    }
}
