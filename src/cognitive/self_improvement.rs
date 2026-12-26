//! Self-Improvement Engine
//!
//! Meta-programming capabilities for agent self-improvement:
//! - Prompt optimization from effectiveness feedback
//! - Tool selection learning from outcomes
//! - Error pattern avoidance through learning
//! - Usage pattern analysis

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::memory::{
    canonical_workspace_digest, normalize_agent_role, normalize_model_id, MemoryPartitionMetadata,
    TrustScope,
};

/// Typed negative evidence for a rejected tool call (`P1.5`).
///
/// Stored strictly as audit/diagnostic evidence inside the originating model's
/// partition and NEVER serialized into prompts, prompt patterns, or another
/// model's suggested next action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedAttemptRecord {
    pub tool_name: String,
    /// SHA-256 hex digest of the rejected tool-call arguments so duplicate bad
    /// calls can be recognized without replaying raw rejected arguments into prompts.
    pub arguments_digest: String,
    /// Bounded diagnostic preview (retained strictly as negative evidence; never
    /// emitted as a behavioral instruction or prompt suggestion).
    #[serde(default)]
    pub rejected_preview: String,
    pub rejection_reason: String,
    pub step: usize,
    pub timestamp: u64,
    pub partition: MemoryPartitionMetadata,
}

/// Alias emphasizing that rejected tool calls are negative evidence, never
/// reusable behavioral instructions (`P1.5`).
pub type NegativeEvidence = RejectedAttemptRecord;

impl RejectedAttemptRecord {
    pub fn new(
        tool_name: impl Into<String>,
        raw_arguments: &str,
        rejection_reason: impl Into<String>,
        step: usize,
        partition: MemoryPartitionMetadata,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(raw_arguments.as_bytes());
        let arguments_digest = hex::encode(hasher.finalize());
        let rejected_preview: String = raw_arguments.chars().take(160).collect();
        Self {
            tool_name: tool_name.into(),
            arguments_digest,
            rejected_preview,
            rejection_reason: rejection_reason.into(),
            step,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            partition,
        }
    }
}

/// Complete successful recovery trajectory preserved inside the originating
/// model/workspace/role partition (`P1.5`), e.g.:
/// `failed_broad_edit -> targeted_file_edit -> verifying_file_read -> EDIT_OK`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySequenceRecord {
    /// Abstract category of the initial rejected attempt (e.g. `"failed_broad_edit"`),
    /// never containing raw rejected tool-call arguments.
    pub failed_attempt_shape: String,
    /// Targeted recovery action that succeeded (e.g. `"targeted_file_edit(return 1 -> return 2)"`).
    pub targeted_recovery_action: String,
    /// Fresh verification read/check step (e.g. `"verifying_file_read"`).
    pub verification_step: String,
    /// Terminal confirmation token/verdict (e.g. `"EDIT_OK"`).
    pub terminal_confirmation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
    pub timestamp: u64,
    pub partition: MemoryPartitionMetadata,
}

impl RecoverySequenceRecord {
    pub fn new(
        failed_attempt_shape: impl Into<String>,
        targeted_recovery_action: impl Into<String>,
        verification_step: impl Into<String>,
        terminal_confirmation: impl Into<String>,
        target_path: Option<String>,
        partition: MemoryPartitionMetadata,
    ) -> Self {
        Self {
            failed_attempt_shape: failed_attempt_shape.into(),
            targeted_recovery_action: targeted_recovery_action.into(),
            verification_step: verification_step.into(),
            terminal_confirmation: terminal_confirmation.into(),
            target_path,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            partition,
        }
    }

    /// Format as positive same-model recovery guidance without leaking any raw
    /// rejected payload.
    pub fn format_positive_guidance(&self) -> String {
        match self.target_path.as_deref() {
            Some(path) if !path.is_empty() => format!(
                "{} on `{}` -> {} -> {} -> {}",
                self.failed_attempt_shape,
                path,
                self.targeted_recovery_action,
                self.verification_step,
                self.terminal_confirmation
            ),
            _ => format!(
                "{} -> {} -> {} -> {}",
                self.failed_attempt_shape,
                self.targeted_recovery_action,
                self.verification_step,
                self.terminal_confirmation
            ),
        }
    }
}

// Decision: keep std::sync::RwLock (recovering poisoned guards via into_inner).
// All public methods are synchronous; only move to tokio::sync::RwLock if
// async methods are added later and guards must be held across await points.

/// Global limit for record vectors to prevent unbounded memory growth in long-running sessions.
const MAX_ENTRIES: usize = 10_000;
/// Per-tool cap on tracked error patterns; on overflow only the most-seen
/// half is kept, so long-running sessions can't grow the map without bound.
const MAX_COMMON_ERRORS_PER_TOOL: usize = 256;
/// Bayesian prior weight for a tool's first observation in a context: the
/// first score is shrunk toward a neutral 0.5 so one lucky success cannot
/// outrank a long-proven EMA track record.
const FIRST_OBSERVATION_PRIOR_WEIGHT: f32 = 3.0;

/// Outcome of a task or action
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Outcome {
    /// Task completed successfully
    Success,
    /// Task partially completed
    Partial,
    /// Task failed
    Failure,
    /// Task was abandoned
    Abandoned,
}

impl Outcome {
    /// Score for learning (0-1)
    pub fn score(&self) -> f32 {
        match self {
            Self::Success => 1.0,
            Self::Partial => 0.5,
            Self::Failure => 0.0,
            Self::Abandoned => 0.0,
        }
    }

    /// Is this a positive outcome?
    pub fn is_positive(&self) -> bool {
        matches!(self, Self::Success | Self::Partial)
    }
}

/// Record of a prompt's effectiveness
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptRecord {
    /// Original prompt text
    pub prompt: String,
    /// Task type it was used for
    pub task_type: String,
    /// Outcome
    pub outcome: Outcome,
    /// Response quality score (0-1)
    pub quality_score: f32,
    /// Token count used
    pub tokens_used: usize,
    /// Response time (ms)
    pub response_time_ms: u64,
    /// Timestamp
    pub timestamp: u64,
    /// Optional partition provenance (`P1.5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<MemoryPartitionMetadata>,
}

impl PromptRecord {
    pub fn new(prompt: String, task_type: String, outcome: Outcome) -> Self {
        Self {
            prompt,
            task_type,
            outcome,
            quality_score: outcome.score(),
            tokens_used: 0,
            response_time_ms: 0,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            partition: None,
        }
    }

    pub fn with_partition(mut self, partition: Option<MemoryPartitionMetadata>) -> Self {
        self.partition = partition;
        self
    }

    pub fn with_quality(mut self, score: f32) -> Self {
        self.quality_score = score.clamp(0.0, 1.0);
        self
    }

    pub fn with_tokens(mut self, tokens: usize) -> Self {
        self.tokens_used = tokens;
        self
    }

    pub fn with_response_time(mut self, time_ms: u64) -> Self {
        self.response_time_ms = time_ms;
        self
    }
}

/// Prompt pattern for optimization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptPattern {
    /// Pattern identifier
    pub id: String,
    /// Template with placeholders
    pub template: String,
    /// Task types this pattern works well for
    pub effective_for: Vec<String>,
    /// Average quality score
    pub avg_quality: f32,
    /// Usage count
    pub usage_count: usize,
    /// Observed success rate (`successful_uses / usage_count`) — 0.0 when
    /// nothing has been observed. Never set from predicted scores.
    pub success_rate: f32,
    /// Exact count of positive outcomes. Tracked as a counter (not derived
    /// from success_rate * usage_count) so no rounding drift accumulates.
    /// Defaults to 0 for legacy snapshots, which re-derive from zero.
    #[serde(default)]
    pub successful_uses: usize,
}

impl PromptPattern {
    pub fn new(id: &str, template: &str) -> Self {
        Self {
            id: id.to_string(),
            template: template.to_string(),
            effective_for: Vec::new(),
            avg_quality: 0.0,
            usage_count: 0,
            success_rate: 0.0,
            successful_uses: 0,
        }
    }

    /// Update pattern stats with new outcome
    pub fn update(&mut self, outcome: Outcome, quality: f32) {
        let old_total = self.usage_count as f32 * self.avg_quality;
        self.usage_count += 1;
        self.avg_quality = (old_total + quality) / self.usage_count as f32;

        if outcome.is_positive() {
            self.successful_uses += 1;
        }
        self.success_rate = self.successful_uses as f32 / self.usage_count as f32;
    }
}

/// Optimizer for prompts
pub struct PromptOptimizer {
    /// Recorded prompt outcomes
    records: Vec<PromptRecord>,
    /// Known effective patterns
    patterns: HashMap<String, PromptPattern>,
    /// Task type statistics
    task_stats: HashMap<String, TaskPromptStats>,
    /// Maximum records to keep
    max_records: usize,
}

/// Stats for prompts by task type
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskPromptStats {
    pub total_attempts: usize,
    pub successful: usize,
    pub avg_quality: f32,
    pub avg_tokens: f32,
    pub best_patterns: Vec<String>,
}

/// A scored prompt variant in an A/B tournament.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptVariantScore {
    pub variant_id: String,
    pub strategy: String,
    pub prompt: String,
    pub predicted_quality: f32,
}

/// Result of an automated prompt evolution tournament.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptTournamentResult {
    pub task_type: String,
    pub winner_prompt: String,
    pub winner_strategy: String,
    pub winner_score: f32,
    pub variants: Vec<PromptVariantScore>,
}

impl PromptTournamentResult {
    /// Whether the winning prompt is a pure EXTENSION of `baseline`: it must
    /// start with the full baseline text (and so be at least as long).
    ///
    /// The system prompt carries tool schemas, safety rules and workspace
    /// info; a winner that drops or rewrites any of it would silently erase
    /// those from the agent's context. Callers applying a tournament winner
    /// to a live prompt must reject anything for which this returns false.
    pub fn extends_baseline(&self, baseline: &str) -> bool {
        self.winner_prompt.len() >= baseline.len() && self.winner_prompt.starts_with(baseline)
    }

    /// Pattern ID registered in [`PromptOptimizer`] for this tournament winner.
    pub fn winner_pattern_id(&self) -> String {
        let variant_id = self
            .variants
            .first()
            .map(|v| v.variant_id.as_str())
            .unwrap_or("baseline");
        format!("evo-{}-{variant_id}", self.task_type)
    }
}

impl PromptOptimizer {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            patterns: HashMap::new(),
            task_stats: HashMap::new(),
            max_records: MAX_ENTRIES,
        }
    }

    /// Record a prompt outcome
    pub fn record(&mut self, record: PromptRecord) {
        // Update task stats
        let stats = self.task_stats.entry(record.task_type.clone()).or_default();
        let old_total_quality = stats.avg_quality * stats.total_attempts as f32;
        let old_total_tokens = stats.avg_tokens * stats.total_attempts as f32;
        stats.total_attempts += 1;
        if record.outcome.is_positive() {
            stats.successful += 1;
        }
        stats.avg_quality =
            (old_total_quality + record.quality_score) / stats.total_attempts as f32;
        stats.avg_tokens =
            (old_total_tokens + record.tokens_used as f32) / stats.total_attempts as f32;

        // Trim task_stats if it grows too large
        if self.task_stats.len() > MAX_ENTRIES / 10 {
            let mut entries: Vec<_> = self
                .task_stats
                .iter()
                .map(|(k, v)| (k.clone(), v.total_attempts))
                .collect();
            entries.sort_by_key(|(_, count)| *count);
            for (key, _) in entries.iter().take(entries.len() / 2) {
                self.task_stats.remove(key);
            }
        }

        // Store record
        self.records.push(record);

        // Trim if needed — remove oldest entries
        if self.records.len() > self.max_records {
            self.records.drain(0..self.max_records / 2);
        }
    }

    /// Register a prompt pattern
    pub fn register_pattern(&mut self, pattern: PromptPattern) {
        self.patterns.insert(pattern.id.clone(), pattern);
    }

    /// Record an observed execution outcome for a registered prompt pattern.
    pub fn record_pattern_outcome(
        &mut self,
        pattern_id: &str,
        outcome: Outcome,
        quality: f32,
    ) -> bool {
        if let Some(pattern) = self.patterns.get_mut(pattern_id) {
            pattern.update(outcome, quality);
            true
        } else {
            false
        }
    }

    /// Get best patterns for a task type
    pub fn best_patterns_for(&self, task_type: &str) -> Vec<&PromptPattern> {
        let mut patterns: Vec<_> = self
            .patterns
            .values()
            .filter(|p| {
                p.effective_for.contains(&task_type.to_string()) || p.effective_for.is_empty()
            })
            .filter(|p| p.usage_count >= 5) // Minimum usage for reliability
            .collect();

        patterns.sort_by(|a, b| {
            b.avg_quality
                .partial_cmp(&a.avg_quality)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        patterns.into_iter().take(5).collect()
    }

    /// Suggest prompt improvements based on patterns
    pub fn suggest_improvements(&self, prompt: &str, task_type: &str) -> Vec<PromptSuggestion> {
        let mut suggestions = Vec::new();

        // Check for common issues
        if prompt.len() < 20 {
            suggestions.push(PromptSuggestion {
                suggestion_type: SuggestionType::AddContext,
                description: "Prompt may be too short. Consider adding more context.".to_string(),
                example: None,
            });
        }

        if !prompt.contains("please") && !prompt.contains("should") && !prompt.contains("must") {
            suggestions.push(PromptSuggestion {
                suggestion_type: SuggestionType::ClarifyIntent,
                description: "Consider using clearer directive words.".to_string(),
                example: Some("Please implement...".to_string()),
            });
        }

        // Suggest best patterns for this task type
        let best_patterns = self.best_patterns_for(task_type);
        for pattern in best_patterns.iter().take(2) {
            suggestions.push(PromptSuggestion {
                suggestion_type: SuggestionType::UsePattern,
                // The rate is the pattern's GLOBAL record across task types —
                // say so, and name the observation count it rests on.
                description: format!(
                    "Pattern '{}' succeeded {:.0}% across {} recorded uses",
                    pattern.id,
                    pattern.success_rate * 100.0,
                    pattern.usage_count
                ),
                example: Some(pattern.template.clone()),
            });
        }

        suggestions
    }

    /// Rank mutated prompt variants by structural priors plus recorded history
    /// and return the top candidate. NOTE: nothing is executed — the scores
    /// are priors, not observations. This is deliberately NOT called an A/B
    /// test: a real A/B tournament needs executed outcomes.
    pub fn evolve_prompt(
        &mut self,
        task_type: &str,
        baseline_prompt: &str,
    ) -> PromptTournamentResult {
        let variants = self.generate_prompt_variants(task_type, baseline_prompt);
        let mut scored: Vec<PromptVariantScore> = variants
            .into_iter()
            .map(|(id, strategy, prompt)| PromptVariantScore {
                variant_id: id,
                strategy,
                predicted_quality: self.estimate_prompt_quality(task_type, &prompt),
                prompt,
            })
            .collect();

        scored.sort_by(|a, b| {
            b.predicted_quality
                .partial_cmp(&a.predicted_quality)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let winner = scored.first().cloned().unwrap_or(PromptVariantScore {
            variant_id: "baseline".to_string(),
            strategy: "baseline".to_string(),
            prompt: baseline_prompt.to_string(),
            predicted_quality: self.estimate_prompt_quality(task_type, baseline_prompt),
        });

        // Register the winner as an UNVERIFIED candidate — zero usage, zero
        // observed quality/success. Nothing was executed, so no evidence may
        // be fabricated: the candidate only becomes recommendable after real
        // outcomes accumulate via PromptPattern::update (best_patterns_for
        // requires usage_count >= 5).
        //
        // Only the EXTENSION beyond the baseline is stored as the template:
        // the baseline (a full system prompt with per-session dynamic
        // sections) is re-supplied at variant-generation time, so storing it
        // would re-append a stale copy of the whole prompt to future ones.
        let pattern_id = format!("evo-{}-{}", task_type, winner.variant_id);
        let template = winner
            .prompt
            .strip_prefix(baseline_prompt)
            .map(str::trim)
            .unwrap_or(&winner.prompt);
        let mut pattern = PromptPattern::new(&pattern_id, template);
        pattern.effective_for.push(task_type.to_string());
        self.register_pattern(pattern);

        PromptTournamentResult {
            task_type: task_type.to_string(),
            winner_prompt: winner.prompt,
            winner_strategy: winner.strategy,
            winner_score: winner.predicted_quality,
            variants: scored,
        }
    }

    fn generate_prompt_variants(
        &self,
        task_type: &str,
        baseline_prompt: &str,
    ) -> Vec<(String, String, String)> {
        let mut variants = vec![
            (
                "baseline".to_string(),
                "baseline".to_string(),
                baseline_prompt.to_string(),
            ),
            (
                "verify_first".to_string(),
                "add_verification_clause".to_string(),
                format!(
                    "{}\n\nBefore finalizing, explicitly verify assumptions and list validation checks.",
                    baseline_prompt
                ),
            ),
            (
                "structured_output".to_string(),
                "force_structure".to_string(),
                format!(
                    "{}\n\nRespond in sections: Plan, Changes, Verification, Risks.",
                    baseline_prompt
                ),
            ),
            (
                "concise_steps".to_string(),
                "concise_step_plan".to_string(),
                format!(
                    "{}\n\nKeep each step concise and actionable; avoid redundant narration.",
                    baseline_prompt
                ),
            ),
        ];

        for (idx, pattern) in self.best_patterns_for(task_type).iter().take(2).enumerate() {
            let rendered = Self::render_pattern_template(&pattern.template);
            let rendered = rendered.trim();
            if rendered.is_empty() {
                continue;
            }
            // Pattern variants EXTEND the baseline like every heuristic
            // variant does. A bare template as a variant would, if it won,
            // replace the entire system prompt (tool schemas, safety rules,
            // workspace info) with a one-line instruction.
            let prompt = if rendered.starts_with(baseline_prompt) {
                rendered.to_string()
            } else {
                format!("{}\n\n{}", baseline_prompt, rendered)
            };
            variants.push((
                format!("pattern_{}", idx + 1),
                format!("pattern_{}", pattern.id),
                prompt,
            ));
        }

        // Deduplicate by normalized text while keeping order.
        let mut seen = std::collections::HashSet::new();
        variants
            .into_iter()
            .filter(|(_, _, prompt)| seen.insert(Self::normalize_prompt(prompt)))
            .collect()
    }

    fn render_pattern_template(template: &str) -> String {
        template
            .replace("{action}", "complete the requested task")
            .replace("{target}", "codebase")
    }

    fn estimate_prompt_quality(&self, task_type: &str, prompt: &str) -> f32 {
        let norm = Self::normalize_prompt(prompt);
        let matching: Vec<&PromptRecord> = self
            .records
            .iter()
            .filter(|r| r.task_type == task_type && Self::normalize_prompt(&r.prompt) == norm)
            .collect();

        let historical = if matching.is_empty() {
            self.task_stats
                .get(task_type)
                .map(|s| s.avg_quality)
                .unwrap_or(0.5)
        } else {
            matching.iter().map(|r| r.quality_score).sum::<f32>() / matching.len() as f32
        };

        // Structural priors for unseen prompts.
        let mut score = historical;
        let lower = prompt.to_lowercase();
        if lower.contains("verify") || lower.contains("validation") {
            score += 0.05;
        }
        if lower.contains("step") || lower.contains("plan") {
            score += 0.03;
        }
        if (200..=1800).contains(&prompt.len()) {
            score += 0.02;
        }

        score.clamp(0.0, 1.0)
    }

    fn normalize_prompt(prompt: &str) -> String {
        prompt
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    /// Get overall statistics
    pub fn get_stats(&self) -> PromptOptimizerStats {
        let total_records = self.records.len();
        let successful = self
            .records
            .iter()
            .filter(|r| r.outcome.is_positive())
            .count();
        let avg_quality = if total_records > 0 {
            self.records.iter().map(|r| r.quality_score).sum::<f32>() / total_records as f32
        } else {
            0.0
        };

        PromptOptimizerStats {
            total_records,
            successful_records: successful,
            pattern_count: self.patterns.len(),
            task_types_tracked: self.task_stats.len(),
            avg_quality,
        }
    }
}

impl PromptOptimizer {
    fn to_snapshot(&self) -> PromptOptimizerSnapshot {
        PromptOptimizerSnapshot {
            records: self.records.clone(),
            patterns: self.patterns.clone(),
            task_stats: self.task_stats.clone(),
        }
    }

    fn from_snapshot(snapshot: PromptOptimizerSnapshot) -> Self {
        Self {
            records: snapshot.records,
            patterns: snapshot.patterns,
            task_stats: snapshot.task_stats,
            max_records: MAX_ENTRIES,
        }
    }
}

impl Default for PromptOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

/// Prompt improvement suggestion
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSuggestion {
    pub suggestion_type: SuggestionType,
    pub description: String,
    pub example: Option<String>,
}

/// Type of prompt suggestion
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SuggestionType {
    AddContext,
    ClarifyIntent,
    UsePattern,
    SimplifyPrompt,
    AddExamples,
}

/// Serializable snapshot of PromptOptimizer state
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PromptOptimizerSnapshot {
    records: Vec<PromptRecord>,
    patterns: HashMap<String, PromptPattern>,
    task_stats: HashMap<String, TaskPromptStats>,
}

/// Stats for prompt optimizer
#[derive(Debug, Clone)]
pub struct PromptOptimizerStats {
    pub total_records: usize,
    pub successful_records: usize,
    pub pattern_count: usize,
    pub task_types_tracked: usize,
    pub avg_quality: f32,
}

/// Record of a tool usage
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUsageRecord {
    /// Tool name
    pub tool: String,
    /// Task context
    pub task_context: String,
    /// Outcome
    pub outcome: Outcome,
    /// Execution time (ms)
    pub execution_time_ms: u64,
    /// Error message (if any)
    pub error: Option<String>,
    /// Timestamp
    pub timestamp: u64,
    /// Optional partition provenance (`P1.5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<MemoryPartitionMetadata>,
}

impl ToolUsageRecord {
    pub fn new(tool: String, task_context: String, outcome: Outcome) -> Self {
        Self {
            tool,
            task_context,
            outcome,
            execution_time_ms: 0,
            error: None,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            partition: None,
        }
    }

    pub fn with_partition(mut self, partition: Option<MemoryPartitionMetadata>) -> Self {
        self.partition = partition;
        self
    }

    pub fn with_execution_time(mut self, time_ms: u64) -> Self {
        self.execution_time_ms = time_ms;
        self
    }

    pub fn with_error(mut self, error: String) -> Self {
        self.error = Some(error);
        self
    }
}

/// Stats for a tool
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolStats {
    pub usage_count: usize,
    pub success_count: usize,
    pub failure_count: usize,
    pub avg_execution_time_ms: f64,
    pub effective_contexts: Vec<String>,
    pub common_errors: HashMap<String, usize>,
}

impl ToolStats {
    pub fn success_rate(&self) -> f32 {
        if self.usage_count == 0 {
            0.0
        } else {
            self.success_count as f32 / self.usage_count as f32
        }
    }
}

/// Learner for tool selection
pub struct ToolSelectionLearner {
    /// Tool usage records
    records: Vec<ToolUsageRecord>,
    /// Stats per tool
    tool_stats: HashMap<String, ToolStats>,
    /// Context -> tool effectiveness mapping
    context_tools: HashMap<String, Vec<(String, f32)>>,
    /// Maximum records
    max_records: usize,
}

impl ToolSelectionLearner {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            tool_stats: HashMap::new(),
            context_tools: HashMap::new(),
            max_records: MAX_ENTRIES,
        }
    }

    /// Record a tool usage
    pub fn record(&mut self, record: ToolUsageRecord) {
        // Update tool stats
        let stats = self.tool_stats.entry(record.tool.clone()).or_default();
        let old_total_time = stats.avg_execution_time_ms * stats.usage_count as f64;
        stats.usage_count += 1;
        stats.avg_execution_time_ms =
            (old_total_time + record.execution_time_ms as f64) / stats.usage_count as f64;

        if record.outcome.is_positive() {
            stats.success_count += 1;
            // Track effective context
            if !stats.effective_contexts.contains(&record.task_context) {
                stats.effective_contexts.push(record.task_context.clone());
                if stats.effective_contexts.len() > 20 {
                    stats.effective_contexts.remove(0);
                }
            }
        } else {
            stats.failure_count += 1;
            // Track error patterns (bounded: on overflow keep the most-seen).
            if let Some(error) = &record.error {
                let error_key = Self::normalize_error(error);
                *stats.common_errors.entry(error_key).or_insert(0) += 1;
                if stats.common_errors.len() > MAX_COMMON_ERRORS_PER_TOOL {
                    let mut entries: Vec<_> = stats.common_errors.drain().collect();
                    entries.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
                    entries.truncate(MAX_COMMON_ERRORS_PER_TOOL / 2);
                    stats.common_errors = entries.into_iter().collect();
                }
            }
        }

        // Update context -> tool mapping
        let context_key = Self::normalize_context(&record.task_context);
        let tool_scores = self.context_tools.entry(context_key).or_default();
        if let Some((_, score)) = tool_scores.iter_mut().find(|(t, _)| t == &record.tool) {
            // Update existing score with exponential moving average
            *score = 0.8 * *score + 0.2 * record.outcome.score();
        } else {
            let shrunk = (0.5 * FIRST_OBSERVATION_PRIOR_WEIGHT + record.outcome.score())
                / (FIRST_OBSERVATION_PRIOR_WEIGHT + 1.0);
            tool_scores.push((record.tool.clone(), shrunk));
        }

        // Trim context_tools if it grows too large
        if self.context_tools.len() > MAX_ENTRIES / 10 {
            let mut entries: Vec<_> = self.context_tools.keys().cloned().collect();
            entries.truncate(entries.len() / 2);
            for key in entries {
                self.context_tools.remove(&key);
            }
        }

        // Store record
        self.records.push(record);

        // Trim if needed — remove oldest entries
        if self.records.len() > self.max_records {
            self.records.drain(0..self.max_records / 2);
        }
    }

    /// Normalize error message for pattern matching
    fn normalize_error(error: &str) -> String {
        // Extract first line and remove specific values
        error
            .lines()
            .next()
            .unwrap_or(error)
            .chars()
            .take(100)
            .collect::<String>()
            .replace(char::is_numeric, "#")
    }

    /// Normalize context for matching
    fn normalize_context(context: &str) -> String {
        context
            .to_lowercase()
            .split_whitespace()
            .take(5)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Get best tools for a context
    pub fn best_tools_for(&self, context: &str) -> Vec<(String, f32)> {
        let context_key = Self::normalize_context(context);

        if let Some(tools) = self.context_tools.get(&context_key) {
            let mut tools = tools.clone();
            tools.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            return tools.into_iter().take(5).collect();
        }

        // Fallback: return tools by overall success rate
        let mut tool_rates: Vec<_> = self
            .tool_stats
            .iter()
            .map(|(tool, stats)| (tool.clone(), stats.success_rate()))
            .collect();
        tool_rates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        tool_rates.into_iter().take(5).collect()
    }

    /// Get stats for a tool
    pub fn get_tool_stats(&self, tool: &str) -> Option<&ToolStats> {
        self.tool_stats.get(tool)
    }

    /// Get common errors for a tool
    pub fn common_errors_for(&self, tool: &str) -> Vec<(String, usize)> {
        if let Some(stats) = self.tool_stats.get(tool) {
            let mut errors: Vec<_> = stats
                .common_errors
                .iter()
                .map(|(e, c)| (e.clone(), *c))
                .collect();
            errors.sort_by_key(|x| std::cmp::Reverse(x.1));
            errors.into_iter().take(5).collect()
        } else {
            Vec::new()
        }
    }

    /// Get overall statistics
    pub fn get_stats(&self) -> ToolLearnerStats {
        let total_records = self.records.len();
        let successful = self
            .records
            .iter()
            .filter(|r| r.outcome.is_positive())
            .count();
        let unique_tools = self.tool_stats.len();

        ToolLearnerStats {
            total_records,
            successful_records: successful,
            unique_tools,
            contexts_tracked: self.context_tools.len(),
        }
    }
}

/// Serializable snapshot of ToolSelectionLearner state
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ToolLearnerSnapshot {
    records: Vec<ToolUsageRecord>,
    tool_stats: HashMap<String, ToolStats>,
    context_tools: HashMap<String, Vec<(String, f32)>>,
}

impl ToolSelectionLearner {
    fn to_snapshot(&self) -> ToolLearnerSnapshot {
        ToolLearnerSnapshot {
            records: self.records.clone(),
            tool_stats: self.tool_stats.clone(),
            context_tools: self.context_tools.clone(),
        }
    }

    fn from_snapshot(snapshot: ToolLearnerSnapshot) -> Self {
        Self {
            records: snapshot.records,
            tool_stats: snapshot.tool_stats,
            context_tools: snapshot.context_tools,
            max_records: MAX_ENTRIES,
        }
    }
}

impl Default for ToolSelectionLearner {
    fn default() -> Self {
        Self::new()
    }
}

/// Stats for tool selection learner
#[derive(Debug, Clone)]
pub struct ToolLearnerStats {
    pub total_records: usize,
    pub successful_records: usize,
    pub unique_tools: usize,
    pub contexts_tracked: usize,
}

/// Record of an error occurrence
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorRecord {
    /// Error message
    pub message: String,
    /// Error type/category
    pub error_type: String,
    /// Context when error occurred
    pub context: String,
    /// Action that caused error
    pub action: String,
    /// Was error recovered from?
    pub recovered: bool,
    /// Recovery action taken (if any)
    pub recovery_action: Option<String>,
    /// Timestamp
    pub timestamp: u64,
    /// Optional partition provenance (`P1.5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<MemoryPartitionMetadata>,
}

impl ErrorRecord {
    pub fn new(message: String, error_type: String, context: String, action: String) -> Self {
        Self {
            message,
            error_type,
            context,
            action,
            recovered: false,
            recovery_action: None,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            partition: None,
        }
    }

    pub fn with_partition(mut self, partition: Option<MemoryPartitionMetadata>) -> Self {
        self.partition = partition;
        self
    }

    pub fn with_recovery(mut self, action: String) -> Self {
        self.recovered = true;
        self.recovery_action = Some(action);
        self
    }
}

/// Pattern of errors to avoid
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorPattern {
    /// Pattern identifier
    pub id: String,
    /// Error type
    pub error_type: String,
    /// Common contexts where this error occurs
    pub contexts: Vec<String>,
    /// Actions that trigger this error
    pub triggering_actions: Vec<String>,
    /// Known recovery strategies
    pub recovery_strategies: Vec<String>,
    /// Occurrence count
    pub count: usize,
    /// Prevention suggestions
    pub prevention: Vec<String>,
}

impl ErrorPattern {
    pub fn new(id: &str, error_type: &str) -> Self {
        Self {
            id: id.to_string(),
            error_type: error_type.to_string(),
            contexts: Vec::new(),
            triggering_actions: Vec::new(),
            recovery_strategies: Vec::new(),
            count: 0,
            prevention: Vec::new(),
        }
    }

    /// Update pattern with new error occurrence
    pub fn update(&mut self, record: &ErrorRecord) {
        self.count += 1;

        // Track context
        if !self.contexts.contains(&record.context) {
            self.contexts.push(record.context.clone());
            if self.contexts.len() > 10 {
                self.contexts.remove(0);
            }
        }

        // Track triggering action
        if !self.triggering_actions.contains(&record.action) {
            self.triggering_actions.push(record.action.clone());
            if self.triggering_actions.len() > 10 {
                self.triggering_actions.remove(0);
            }
        }

        // Track recovery strategy
        if let Some(recovery) = &record.recovery_action {
            if !self.recovery_strategies.contains(recovery) {
                self.recovery_strategies.push(recovery.clone());
            }
        }
    }

    /// Add prevention suggestion
    pub fn add_prevention(&mut self, suggestion: String) {
        if !self.prevention.contains(&suggestion) {
            self.prevention.push(suggestion);
        }
    }
}

/// Learner for error pattern avoidance
pub struct ErrorPatternLearner {
    /// Error records
    records: Vec<ErrorRecord>,
    /// Detected patterns
    patterns: HashMap<String, ErrorPattern>,
    /// Error type counts
    type_counts: HashMap<String, usize>,
    /// Maximum records
    max_records: usize,
}

impl ErrorPatternLearner {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            patterns: HashMap::new(),
            type_counts: HashMap::new(),
            max_records: MAX_ENTRIES,
        }
    }

    /// Record an error
    pub fn record(&mut self, record: ErrorRecord) {
        // Update type counts
        *self
            .type_counts
            .entry(record.error_type.clone())
            .or_insert(0) += 1;

        // Find or create pattern
        let pattern_id = Self::compute_pattern_id(&record);
        let pattern = self
            .patterns
            .entry(pattern_id.clone())
            .or_insert_with(|| ErrorPattern::new(&pattern_id, &record.error_type));
        pattern.update(&record);

        // Trim patterns if they grow too large
        if self.patterns.len() > MAX_ENTRIES / 10 {
            let mut entries: Vec<_> = self
                .patterns
                .iter()
                .map(|(k, v)| (k.clone(), v.count))
                .collect();
            entries.sort_by_key(|(_, count)| *count);
            for (key, _) in entries.iter().take(entries.len() / 2) {
                self.patterns.remove(key);
            }
        }

        // Store record
        self.records.push(record);

        // Trim if needed — remove oldest entries
        if self.records.len() > self.max_records {
            self.records.drain(0..self.max_records / 2);
        }
    }

    /// Compute pattern ID from error record
    fn compute_pattern_id(record: &ErrorRecord) -> String {
        // Create a hash-like ID from error type and message prefix
        let msg_prefix: String = record
            .message
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .take(30)
            .collect();
        format!("{}:{}", record.error_type, msg_prefix.trim())
    }

    /// Get pattern by ID
    pub fn get_pattern(&self, pattern_id: &str) -> Option<&ErrorPattern> {
        self.patterns.get(pattern_id)
    }

    /// Check if action might trigger known error
    pub fn might_trigger_error(&self, action: &str, context: &str) -> Vec<ErrorWarning> {
        let mut warnings = Vec::new();

        for pattern in self.patterns.values() {
            let action_match = pattern
                .triggering_actions
                .iter()
                .any(|a| action.contains(a) || a.contains(action));
            let context_match = pattern
                .contexts
                .iter()
                .any(|c| context.contains(c) || c.contains(context));

            if action_match || context_match {
                warnings.push(ErrorWarning {
                    pattern_id: pattern.id.clone(),
                    error_type: pattern.error_type.clone(),
                    likelihood: if action_match && context_match {
                        0.8
                    } else {
                        0.4
                    },
                    prevention: pattern.prevention.clone(),
                    recovery: pattern.recovery_strategies.clone(),
                });
            }
        }

        warnings.sort_by(|a, b| {
            b.likelihood
                .partial_cmp(&a.likelihood)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        warnings
    }

    /// Get statistics
    pub fn get_stats(&self) -> ErrorLearnerStats {
        let total_errors = self.records.len();
        let recovered = self.records.iter().filter(|r| r.recovered).count();
        let pattern_count = self.patterns.len();

        ErrorLearnerStats {
            total_errors,
            recovered_count: recovered,
            pattern_count,
            top_error_types: self
                .type_counts
                .iter()
                .map(|(t, c)| (t.clone(), *c))
                .collect(),
        }
    }
}

/// Serializable snapshot of ErrorPatternLearner state
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ErrorLearnerSnapshot {
    records: Vec<ErrorRecord>,
    patterns: HashMap<String, ErrorPattern>,
    type_counts: HashMap<String, usize>,
}

impl ErrorPatternLearner {
    fn to_snapshot(&self) -> ErrorLearnerSnapshot {
        ErrorLearnerSnapshot {
            records: self.records.clone(),
            patterns: self.patterns.clone(),
            type_counts: self.type_counts.clone(),
        }
    }

    fn from_snapshot(snapshot: ErrorLearnerSnapshot) -> Self {
        let mut learner = Self {
            records: snapshot.records,
            patterns: snapshot.patterns,
            type_counts: snapshot.type_counts,
            max_records: MAX_ENTRIES,
        };
        let purged = learner.purge_legacy_status_records();
        if purged > 0 {
            tracing::info!(
                "Dropped {} persisted task-status record(s) that were stored as errors",
                purged
            );
        }
        learner
    }

    /// Remove the terminal STATUS texts an older build stored as
    /// `task_execution` errors (see [`is_legacy_status_error_message`]),
    /// together with the patterns and type counts they created. Returns how
    /// many records were dropped.
    ///
    /// Filtering on load rather than rewriting the file keeps this a
    /// read-side correction: the next save writes the cleaned state. A
    /// pattern is keyed by error type + message prefix, so a pattern whose
    /// key is a status shape only ever counted status records and is removed
    /// whole; its count may include records already trimmed from `records`,
    /// so the type count is reduced by the larger of the two tallies.
    fn purge_legacy_status_records(&mut self) -> usize {
        let is_status = |r: &ErrorRecord| {
            r.action == TASK_EXECUTION_ACTION && is_legacy_status_error_message(&r.message)
        };
        let dropped: Vec<ErrorRecord> = self
            .records
            .iter()
            .filter(|r| is_status(r))
            .cloned()
            .collect();
        self.records.retain(|r| !is_status(r));

        let mut per_type: HashMap<String, usize> = HashMap::new();
        for record in &dropped {
            *per_type.entry(record.error_type.clone()).or_insert(0) += 1;
        }
        let status_patterns: Vec<String> = self
            .patterns
            .iter()
            .filter(|(id, p)| {
                p.triggering_actions
                    .iter()
                    .all(|a| a == TASK_EXECUTION_ACTION)
                    && id
                        .split_once(':')
                        .is_some_and(|(_, prefix)| is_legacy_status_pattern_prefix(prefix))
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut pattern_counts: HashMap<String, usize> = HashMap::new();
        for id in status_patterns {
            if let Some(pattern) = self.patterns.remove(&id) {
                *pattern_counts.entry(pattern.error_type).or_insert(0) += pattern.count;
            }
        }
        for (error_type, pattern_count) in pattern_counts {
            let n = per_type.entry(error_type).or_insert(0);
            *n = (*n).max(pattern_count);
        }
        for (error_type, n) in per_type {
            if let Some(count) = self.type_counts.get_mut(&error_type) {
                *count = count.saturating_sub(n);
                if *count == 0 {
                    self.type_counts.remove(&error_type);
                }
            }
        }
        dropped.len()
    }
}

/// The `action` the agent's task-outcome recorder files its errors under.
pub(crate) const TASK_EXECUTION_ACTION: &str = "task_execution";

/// True for a terminal STATUS text that an older build passed to
/// `record_error` as if it were an error (statistical audit 2026-09-25: 8 of
/// 14 persisted error records). The shapes are the natural-completion
/// statuses `[green] [<TAG>]` and `no file changes [<TAG>]`, and the three
/// external-stop statuses of the loop's cancellation check. The agent no
/// longer records any of these as errors; this recognises the ones already
/// on disk.
pub(crate) fn is_legacy_status_error_message(message: &str) -> bool {
    let tagged = |prefix: &str| {
        message
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('['))
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|tag| {
                !tag.is_empty()
                    && tag
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            })
    };
    tagged("[green] ")
        || tagged("no file changes ")
        || matches!(
            message,
            "Task interrupted by user" | "Task terminated by SIGTERM" | "Task cancelled by timeout"
        )
}

/// The message-prefix half of a pattern id built from a legacy status text
/// (`compute_pattern_id` keeps only alphanumerics and whitespace).
fn is_legacy_status_pattern_prefix(prefix: &str) -> bool {
    let tag_only = |rest: &str| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    prefix.strip_prefix("green ").is_some_and(tag_only)
        || prefix
            .strip_prefix("no file changes ")
            .is_some_and(tag_only)
        || matches!(
            prefix,
            "Task interrupted by user" | "Task terminated by SIGTERM" | "Task cancelled by timeout"
        )
}

impl Default for ErrorPatternLearner {
    fn default() -> Self {
        Self::new()
    }
}

/// Warning about potential error
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorWarning {
    pub pattern_id: String,
    pub error_type: String,
    pub likelihood: f32,
    pub prevention: Vec<String>,
    pub recovery: Vec<String>,
}

/// Stats for error pattern learner
#[derive(Debug, Clone)]
pub struct ErrorLearnerStats {
    pub total_errors: usize,
    pub recovered_count: usize,
    pub pattern_count: usize,
    pub top_error_types: Vec<(String, usize)>,
}

/// Usage session record
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSession {
    /// Session ID
    pub id: String,
    /// Start timestamp
    pub start_time: u64,
    /// End timestamp (if ended)
    pub end_time: Option<u64>,
    /// Tasks attempted
    pub tasks_attempted: usize,
    /// Tasks completed
    pub tasks_completed: usize,
    /// Tools used
    pub tools_used: Vec<String>,
    /// Errors encountered
    pub errors: usize,
    /// User satisfaction (if rated)
    pub satisfaction: Option<f32>,
}

impl UsageSession {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            start_time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            end_time: None,
            tasks_attempted: 0,
            tasks_completed: 0,
            tools_used: Vec::new(),
            errors: 0,
            satisfaction: None,
        }
    }

    /// End the session
    pub fn end(&mut self) {
        self.end_time = Some(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
    }

    /// Duration in seconds
    pub fn duration_secs(&self) -> u64 {
        let end = self.end_time.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        });
        end.saturating_sub(self.start_time)
    }

    /// Completion rate
    pub fn completion_rate(&self) -> f32 {
        if self.tasks_attempted == 0 {
            0.0
        } else {
            self.tasks_completed as f32 / self.tasks_attempted as f32
        }
    }
}

/// Analyzer for usage patterns
pub struct UsageAnalyzer {
    /// Session records
    sessions: Vec<UsageSession>,
    /// Current session
    current_session: Option<UsageSession>,
    /// Daily stats
    daily_stats: HashMap<String, DailyStats>,
    /// Tool usage frequency
    tool_frequency: HashMap<String, usize>,
}

/// Daily usage statistics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DailyStats {
    pub sessions: usize,
    pub tasks_attempted: usize,
    pub tasks_completed: usize,
    pub errors: usize,
    pub avg_satisfaction: f32,
    pub total_duration_secs: u64,
}

impl UsageAnalyzer {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            current_session: None,
            daily_stats: HashMap::new(),
            tool_frequency: HashMap::new(),
        }
    }

    /// Start a new session
    pub fn start_session(&mut self, session_id: &str) {
        if let Some(mut old_session) = self.current_session.take() {
            old_session.end();
            self.record_session(old_session);
        }
        self.current_session = Some(UsageSession::new(session_id));
    }

    /// Record task attempt
    pub fn record_task_attempt(&mut self, completed: bool) {
        if let Some(ref mut session) = self.current_session {
            session.tasks_attempted += 1;
            if completed {
                session.tasks_completed += 1;
            }
        }
    }

    /// Record tool usage
    pub fn record_tool_usage(&mut self, tool: &str) {
        *self.tool_frequency.entry(tool.to_string()).or_insert(0) += 1;
        if let Some(ref mut session) = self.current_session {
            if !session.tools_used.contains(&tool.to_string()) {
                session.tools_used.push(tool.to_string());
            }
        }
    }

    /// Record error
    pub fn record_error(&mut self) {
        if let Some(ref mut session) = self.current_session {
            session.errors += 1;
        }
    }

    /// End current session
    pub fn end_session(&mut self, satisfaction: Option<f32>) {
        if let Some(mut session) = self.current_session.take() {
            session.satisfaction = satisfaction;
            session.end();
            self.record_session(session);
        }
    }

    /// Record a completed session
    fn record_session(&mut self, session: UsageSession) {
        // Update daily stats
        let date = Self::timestamp_to_date(session.start_time);
        let daily = self.daily_stats.entry(date).or_default();
        daily.sessions += 1;
        daily.tasks_attempted += session.tasks_attempted;
        daily.tasks_completed += session.tasks_completed;
        daily.errors += session.errors;
        daily.total_duration_secs += session.duration_secs();
        if let Some(sat) = session.satisfaction {
            let old_total = daily.avg_satisfaction * (daily.sessions - 1) as f32;
            daily.avg_satisfaction = (old_total + sat) / daily.sessions as f32;
        }

        // Store session
        self.sessions.push(session);

        // Trim old sessions (keep last 1000)
        if self.sessions.len() > 1000 {
            self.sessions.drain(0..500);
        }
    }

    /// Convert timestamp to date string
    fn timestamp_to_date(timestamp: u64) -> String {
        let days = timestamp / 86400;
        format!("day_{}", days)
    }

    /// Get most used tools
    pub fn most_used_tools(&self, limit: usize) -> Vec<(String, usize)> {
        let mut tools: Vec<_> = self
            .tool_frequency
            .iter()
            .map(|(t, c)| (t.clone(), *c))
            .collect();
        tools.sort_by_key(|x| std::cmp::Reverse(x.1));
        tools.into_iter().take(limit).collect()
    }

    /// Get statistics
    pub fn get_stats(&self) -> UsageStats {
        let total_sessions = self.sessions.len();
        let total_tasks: usize = self.sessions.iter().map(|s| s.tasks_attempted).sum();
        let completed_tasks: usize = self.sessions.iter().map(|s| s.tasks_completed).sum();
        let total_errors: usize = self.sessions.iter().map(|s| s.errors).sum();

        let avg_satisfaction = {
            let rated: Vec<_> = self
                .sessions
                .iter()
                .filter_map(|s| s.satisfaction)
                .collect();
            if rated.is_empty() {
                0.0
            } else {
                rated.iter().sum::<f32>() / rated.len() as f32
            }
        };

        UsageStats {
            total_sessions,
            total_tasks,
            completed_tasks,
            total_errors,
            avg_satisfaction,
            unique_tools: self.tool_frequency.len(),
        }
    }
}

/// Serializable snapshot of UsageAnalyzer state
#[derive(Debug, Clone, Serialize, Deserialize)]
struct UsageAnalyzerSnapshot {
    sessions: Vec<UsageSession>,
    current_session: Option<UsageSession>,
    daily_stats: HashMap<String, DailyStats>,
    tool_frequency: HashMap<String, usize>,
}

impl UsageAnalyzer {
    fn to_snapshot(&self) -> UsageAnalyzerSnapshot {
        UsageAnalyzerSnapshot {
            sessions: self.sessions.clone(),
            current_session: self.current_session.clone(),
            daily_stats: self.daily_stats.clone(),
            tool_frequency: self.tool_frequency.clone(),
        }
    }

    fn from_snapshot(snapshot: UsageAnalyzerSnapshot) -> Self {
        Self {
            sessions: snapshot.sessions,
            current_session: snapshot.current_session,
            daily_stats: snapshot.daily_stats,
            tool_frequency: snapshot.tool_frequency,
        }
    }
}

impl Default for UsageAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

/// Usage statistics
#[derive(Debug, Clone)]
pub struct UsageStats {
    pub total_sessions: usize,
    pub total_tasks: usize,
    pub completed_tasks: usize,
    pub total_errors: usize,
    pub avg_satisfaction: f32,
    pub unique_tools: usize,
}

/// Main self-improvement engine
pub struct SelfImprovementEngine {
    /// Prompt optimizer
    prompt_optimizer: RwLock<PromptOptimizer>,
    /// Tool selection learner
    tool_learner: RwLock<ToolSelectionLearner>,
    /// Error pattern learner
    error_learner: RwLock<ErrorPatternLearner>,
    /// Usage analyzer
    usage_analyzer: RwLock<UsageAnalyzer>,
    /// Typed negative evidence for rejected tool attempts (`P1.5` — never prompt instructions).
    negative_evidence: RwLock<Vec<RejectedAttemptRecord>>,
    /// Complete positive recovery trajectories preserved per partition (`P1.5`).
    recovery_sequences: RwLock<Vec<RecoverySequenceRecord>>,
    /// Active `(workspace_digest, role, model_id, trust_scope)` partition (`P1.5`).
    active_partition: RwLock<Option<MemoryPartitionMetadata>>,
    /// Explicit cross-model memory sharing opt-in (default `false`, `P1.5`).
    explicit_cross_model_share: AtomicBool,
    /// Enable learning
    learning_enabled: bool,
}

impl SelfImprovementEngine {
    pub fn new() -> Self {
        Self {
            prompt_optimizer: RwLock::new(PromptOptimizer::new()),
            tool_learner: RwLock::new(ToolSelectionLearner::new()),
            error_learner: RwLock::new(ErrorPatternLearner::new()),
            usage_analyzer: RwLock::new(UsageAnalyzer::new()),
            negative_evidence: RwLock::new(Vec::new()),
            recovery_sequences: RwLock::new(Vec::new()),
            active_partition: RwLock::new(None),
            explicit_cross_model_share: AtomicBool::new(false),
            learning_enabled: true,
        }
    }

    /// Bind this engine to an active `(workspace_digest, role, model_id, trust_scope)` partition.
    pub fn set_active_partition(&self, partition: Option<MemoryPartitionMetadata>) {
        *self
            .active_partition
            .write()
            .unwrap_or_else(|e| e.into_inner()) = partition;
    }

    /// Inspect the active memory partition (`P1.5`).
    pub fn active_partition(&self) -> Option<MemoryPartitionMetadata> {
        self.active_partition
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Enable or disable cross-model sharing (default `false`, `P1.5`).
    pub fn set_explicit_cross_model_share(&self, allow: bool) {
        self.explicit_cross_model_share
            .store(allow, Ordering::Release);
        if let Some(ref mut part) = *self
            .active_partition
            .write()
            .unwrap_or_else(|e| e.into_inner())
        {
            part.cross_model_shared = allow;
        }
    }

    /// Whether cross-model memory sharing is enabled (`false` by default, `P1.5`).
    pub fn explicit_cross_model_share(&self) -> bool {
        self.explicit_cross_model_share.load(Ordering::Acquire)
    }

    /// Record a rejected tool attempt strictly as typed [`NegativeEvidence`].
    ///
    /// Negative evidence is NEVER added to `PromptOptimizer` patterns or
    /// serialized into another model's suggested action (`P1.5`).
    pub fn record_negative_evidence(&self, record: RejectedAttemptRecord) {
        if !self.learning_enabled {
            return;
        }
        let mut neg = self
            .negative_evidence
            .write()
            .unwrap_or_else(|e| e.into_inner());
        neg.push(record);
        if neg.len() > MAX_ENTRIES {
            neg.drain(0..MAX_ENTRIES / 2);
        }
    }

    /// Convenience helper to record a rejected tool call under `partition` as [`NegativeEvidence`].
    pub fn record_rejected_tool_call(
        &self,
        tool_name: &str,
        raw_arguments: &str,
        rejection_reason: &str,
        step: usize,
        partition: MemoryPartitionMetadata,
    ) {
        self.record_negative_evidence(RejectedAttemptRecord::new(
            tool_name,
            raw_arguments,
            rejection_reason,
            step,
            partition,
        ));
    }

    /// Record a complete successful recovery sequence (`failed_broad_edit -> targeted_file_edit -> verifying_file_read -> EDIT_OK`)
    /// inside the originating model's partition (`P1.5`).
    pub fn record_recovery_sequence(&self, sequence: RecoverySequenceRecord) {
        if !self.learning_enabled {
            return;
        }
        let mut seqs = self
            .recovery_sequences
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if !seqs.contains(&sequence) {
            seqs.push(sequence);
        }
        if seqs.len() > MAX_ENTRIES {
            seqs.drain(0..MAX_ENTRIES / 2);
        }
    }

    /// Inspect typed [`NegativeEvidence`] visible to the active partition.
    ///
    /// Negative evidence is ALWAYS model-private even if `explicit_cross_model_share`
    /// is enabled: one model's rejected tool call is never shared with another model.
    pub fn negative_evidence_for_active_partition(&self) -> Vec<RejectedAttemptRecord> {
        let active = self.active_partition();
        let neg = self
            .negative_evidence
            .read()
            .unwrap_or_else(|e| e.into_inner());
        match active {
            Some(viewer) => neg
                .iter()
                .filter(|r| {
                    r.partition.workspace_digest == viewer.workspace_digest
                        && r.partition.role == viewer.role
                        && r.partition.model_id == viewer.model_id
                        && r.partition.trust_scope.can_flow_into(viewer.trust_scope)
                })
                .cloned()
                .collect(),
            None => neg.clone(),
        }
    }

    /// Inspect verified recovery sequences visible to the active partition (`P1.5`).
    pub fn recovery_sequences_for_active_partition(&self) -> Vec<RecoverySequenceRecord> {
        let active = self.active_partition();
        let share = self.explicit_cross_model_share();
        let seqs = self
            .recovery_sequences
            .read()
            .unwrap_or_else(|e| e.into_inner());
        match active {
            Some(viewer) => seqs
                .iter()
                .filter(|r| r.partition.allows_access_from(&viewer, share))
                .cloned()
                .collect(),
            None => seqs.clone(),
        }
    }

    /// Format positive recovery trajectories for the active partition's prompt.
    /// Never includes [`NegativeEvidence`] or foreign-model rejected calls (`P1.5`).
    pub fn format_recovery_guidance_for_prompt(&self) -> Option<String> {
        let seqs = self.recovery_sequences_for_active_partition();
        if seqs.is_empty() {
            return None;
        }
        let lines: Vec<String> = seqs
            .iter()
            .rev()
            .take(3)
            .map(|s| format!("- {}", s.format_positive_guidance()))
            .collect();
        Some(format!(
            "Verified recovery patterns from your own partition:\n{}",
            lines.join("\n")
        ))
    }

    /// Purge all records, stats, patterns, negative evidence, and recovery sequences
    /// that do not belong to `viewer` (respecting `explicit_cross_model_share`, and
    /// keeping `NegativeEvidence` strictly same-model). Rebuilds derived optimizer,
    /// tool, and error aggregates from surviving records (`P1.5`).
    pub fn isolate_in_place_for_partition(
        &self,
        viewer: &MemoryPartitionMetadata,
        explicit_cross_model_share: bool,
    ) {
        self.set_explicit_cross_model_share(explicit_cross_model_share);
        self.set_active_partition(Some(
            viewer
                .clone()
                .with_cross_model_shared(explicit_cross_model_share),
        ));

        let record_allowed = |part: &Option<MemoryPartitionMetadata>| -> bool {
            match part {
                Some(src) => src.allows_access_from(viewer, explicit_cross_model_share),
                // Unpartitioned legacy global records lack provenance and must not
                // leak across isolated model/workspace/role partitions by default.
                None => false,
            }
        };

        {
            let mut opt = self
                .prompt_optimizer
                .write()
                .unwrap_or_else(|e| e.into_inner());
            let surviving: Vec<PromptRecord> = opt
                .records
                .drain(..)
                .filter(|r| record_allowed(&r.partition))
                .collect();
            *opt = PromptOptimizer::new();
            for rec in surviving {
                opt.record(rec);
            }
        }

        {
            let mut tl = self.tool_learner.write().unwrap_or_else(|e| e.into_inner());
            let surviving: Vec<ToolUsageRecord> = tl
                .records
                .drain(..)
                .filter(|r| record_allowed(&r.partition))
                .collect();
            *tl = ToolSelectionLearner::new();
            for rec in surviving {
                tl.record(rec);
            }
        }

        {
            let mut el = self
                .error_learner
                .write()
                .unwrap_or_else(|e| e.into_inner());
            let surviving: Vec<ErrorRecord> = el
                .records
                .drain(..)
                .filter(|r| record_allowed(&r.partition))
                .collect();
            *el = ErrorPatternLearner::new();
            for rec in surviving {
                el.record(rec);
            }
        }

        {
            let mut neg = self
                .negative_evidence
                .write()
                .unwrap_or_else(|e| e.into_inner());
            neg.retain(|r| {
                r.partition.workspace_digest == viewer.workspace_digest
                    && r.partition.role == viewer.role
                    && r.partition.model_id == viewer.model_id
                    && r.partition.trust_scope.can_flow_into(viewer.trust_scope)
            });
        }

        {
            let mut seqs = self
                .recovery_sequences
                .write()
                .unwrap_or_else(|e| e.into_inner());
            seqs.retain(|r| {
                r.partition
                    .allows_access_from(viewer, explicit_cross_model_share)
            });
        }
    }

    /// Enable/disable learning
    pub fn set_learning_enabled(&mut self, enabled: bool) {
        self.learning_enabled = enabled;
    }

    /// Record a prompt outcome. `tokens_used` is the task's measured LLM
    /// token total (input + output); it used to be left at 0, so every
    /// `TaskPromptStats::avg_tokens` read 0.
    pub fn record_prompt(
        &self,
        prompt: &str,
        task_type: &str,
        outcome: Outcome,
        quality: f32,
        tokens_used: usize,
    ) {
        if !self.learning_enabled {
            return;
        }
        let partition = self.active_partition();
        let mut optimizer = self
            .prompt_optimizer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        optimizer.record(
            PromptRecord::new(prompt.to_string(), task_type.to_string(), outcome)
                .with_quality(quality)
                .with_tokens(tokens_used)
                .with_partition(partition),
        );
    }

    /// Record a tool usage
    pub fn record_tool(
        &self,
        tool: &str,
        context: &str,
        outcome: Outcome,
        time_ms: u64,
        error: Option<String>,
    ) {
        if !self.learning_enabled {
            return;
        }
        let partition = self.active_partition();
        {
            let mut learner = self.tool_learner.write().unwrap_or_else(|e| e.into_inner());
            let mut record = ToolUsageRecord::new(tool.to_string(), context.to_string(), outcome)
                .with_execution_time(time_ms)
                .with_partition(partition.clone());
            if let Some(ref err) = error {
                record = record.with_error(err.clone());
            }
            learner.record(record);
        }
        if !outcome.is_positive() {
            if let (Some(part), Some(err_reason)) = (partition, error.as_deref()) {
                self.record_negative_evidence(RejectedAttemptRecord::new(
                    tool, context, err_reason, 0, part,
                ));
            }
        }

        // Also record in usage analyzer
        let mut analyzer = self
            .usage_analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        analyzer.record_tool_usage(tool);
    }

    /// Record an error
    pub fn record_error(
        &self,
        message: &str,
        error_type: &str,
        context: &str,
        action: &str,
        recovery: Option<String>,
    ) {
        if !self.learning_enabled {
            return;
        }
        let partition = self.active_partition();
        {
            let mut learner = self
                .error_learner
                .write()
                .unwrap_or_else(|e| e.into_inner());
            let mut record = ErrorRecord::new(
                message.to_string(),
                error_type.to_string(),
                context.to_string(),
                action.to_string(),
            )
            .with_partition(partition);
            if let Some(rec) = recovery {
                record = record.with_recovery(rec);
            }
            learner.record(record);
        }

        // Also record in usage analyzer
        let mut analyzer = self
            .usage_analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        analyzer.record_error();
    }

    /// Get best tools for a context
    pub fn best_tools_for(&self, context: &str) -> Vec<(String, f32)> {
        let active = self.active_partition();
        let share = self.explicit_cross_model_share();
        let learner = self.tool_learner.read().unwrap_or_else(|e| e.into_inner());
        if let Some(viewer) = active {
            let mut filtered = ToolSelectionLearner::new();
            for rec in &learner.records {
                if rec
                    .partition
                    .as_ref()
                    .is_some_and(|src| src.allows_access_from(&viewer, share))
                {
                    filtered.record(rec.clone());
                }
            }
            return filtered.best_tools_for(context);
        }
        learner.best_tools_for(context)
    }

    /// Check for potential errors
    pub fn check_for_errors(&self, action: &str, context: &str) -> Vec<ErrorWarning> {
        let active = self.active_partition();
        let share = self.explicit_cross_model_share();
        let learner = self.error_learner.read().unwrap_or_else(|e| e.into_inner());
        if let Some(viewer) = active {
            let mut filtered = ErrorPatternLearner::new();
            for rec in &learner.records {
                if rec
                    .partition
                    .as_ref()
                    .is_some_and(|src| src.allows_access_from(&viewer, share))
                {
                    filtered.record(rec.clone());
                }
            }
            return filtered.might_trigger_error(action, context);
        }
        learner.might_trigger_error(action, context)
    }

    /// Get prompt suggestions
    pub fn suggest_prompt_improvements(
        &self,
        prompt: &str,
        task_type: &str,
    ) -> Vec<PromptSuggestion> {
        let optimizer = self
            .prompt_optimizer
            .read()
            .unwrap_or_else(|e| e.into_inner());
        optimizer.suggest_improvements(prompt, task_type)
    }

    /// Rank mutated prompt variants by structural priors plus recorded history
    /// and return the top candidate (prior-ranked, not an executed A/B run).
    pub fn evolve_prompt(&self, prompt: &str, task_type: &str) -> Option<PromptTournamentResult> {
        if !self.learning_enabled {
            return None;
        }
        let mut optimizer = self
            .prompt_optimizer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        Some(optimizer.evolve_prompt(task_type, prompt))
    }

    /// Start a usage session
    pub fn start_session(&self, session_id: &str) {
        let mut analyzer = self
            .usage_analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        analyzer.start_session(session_id);
    }

    /// Record task attempt
    pub fn record_task(&self, completed: bool) {
        let mut analyzer = self
            .usage_analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        analyzer.record_task_attempt(completed);
    }

    /// End session
    pub fn end_session(&self, satisfaction: Option<f32>) {
        let mut analyzer = self
            .usage_analyzer
            .write()
            .unwrap_or_else(|e| e.into_inner());
        analyzer.end_session(satisfaction);
    }

    /// Get comprehensive stats
    pub fn get_stats(&self) -> ImprovementStats {
        let prompt_stats = Some(
            self.prompt_optimizer
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_stats(),
        );
        let tool_stats = Some(
            self.tool_learner
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_stats(),
        );
        let error_stats = Some(
            self.error_learner
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_stats(),
        );
        let usage_stats = Some(
            self.usage_analyzer
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_stats(),
        );

        ImprovementStats {
            prompt_stats,
            tool_stats,
            error_stats,
            usage_stats,
            learning_enabled: self.learning_enabled,
        }
    }
}

/// Serializable snapshot of the entire engine state
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EngineSnapshot {
    prompt_optimizer: PromptOptimizerSnapshot,
    tool_learner: ToolLearnerSnapshot,
    error_learner: ErrorLearnerSnapshot,
    usage_analyzer: UsageAnalyzerSnapshot,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    negative_evidence: Vec<RejectedAttemptRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recovery_sequences: Vec<RecoverySequenceRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    partition: Option<MemoryPartitionMetadata>,
    #[serde(default)]
    explicit_cross_model_share: bool,
    learning_enabled: bool,
}

impl SelfImprovementEngine {
    /// Save engine state to a JSON file
    pub fn save(&self, path: &Path) -> Result<()> {
        let snapshot = EngineSnapshot {
            prompt_optimizer: self
                .prompt_optimizer
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .to_snapshot(),
            tool_learner: self
                .tool_learner
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .to_snapshot(),
            error_learner: self
                .error_learner
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .to_snapshot(),
            usage_analyzer: self
                .usage_analyzer
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .to_snapshot(),
            negative_evidence: self
                .negative_evidence
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            recovery_sequences: self
                .recovery_sequences
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            partition: self.active_partition(),
            explicit_cross_model_share: self.explicit_cross_model_share(),
            learning_enabled: self.learning_enabled,
        };

        let content = serde_json::to_string_pretty(&snapshot)?;
        write_private_atomic(path, content.as_bytes())?;
        Ok(())
    }

    /// Load engine state from a JSON file, refusing symlinked or non-directory
    /// ancestors as well as symlinked or non-regular target files.
    pub fn load(path: &Path) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        check_engine_parent_dir(parent)?;

        let content = crate::session::checkpoint::read_regular_checkpoint_file(
            path,
            "self-improvement engine",
        )?;

        // Migrate legacy files written before at-rest hardening: tighten to
        // owner-only on load so an existing world-readable learning file
        // (mode 664) becomes 0600. Best-effort; ignore errors (e.g. not owner).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            if !is_macos_system_root_symlink(parent) {
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }

        let snapshot: EngineSnapshot = serde_json::from_str(&content)?;

        Ok(Self {
            prompt_optimizer: RwLock::new(PromptOptimizer::from_snapshot(
                snapshot.prompt_optimizer,
            )),
            tool_learner: RwLock::new(ToolSelectionLearner::from_snapshot(snapshot.tool_learner)),
            error_learner: RwLock::new(ErrorPatternLearner::from_snapshot(snapshot.error_learner)),
            usage_analyzer: RwLock::new(UsageAnalyzer::from_snapshot(snapshot.usage_analyzer)),
            negative_evidence: RwLock::new(snapshot.negative_evidence),
            recovery_sequences: RwLock::new(snapshot.recovery_sequences),
            active_partition: RwLock::new(snapshot.partition),
            explicit_cross_model_share: AtomicBool::new(snapshot.explicit_cross_model_share),
            learning_enabled: snapshot.learning_enabled,
        })
    }

    /// Load persisted engine state when `path` is present, returning `Ok(None)`
    /// only when `path` (or its directory) does not yet exist and every
    /// existing ancestor up to `/` is a real directory. Fails closed (`Err`) on
    /// any symlinked or non-directory ancestor, dangling/live leaf symlink,
    /// non-regular file, stat error, or corrupt JSON.
    pub fn load_optional(path: &Path) -> Result<Option<Self>> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !check_engine_parent_dir(parent)? {
            return Ok(None);
        }
        match std::fs::symlink_metadata(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    anyhow::bail!(
                        "refusing self-improvement engine that is a symlink or non-regular file: {:?}",
                        path
                    );
                }
                Self::load(path).map(Some)
            }
        }
    }
}

impl Default for SelfImprovementEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Walk every ancestor of `parent` up to root `/` with `symlink_metadata`,
/// continuing past existing directories, skipping only `NotFound` components,
/// and refusing any symlink or non-directory ancestor. Returns `Ok(true)` when
/// `parent` itself already exists as a real directory.
pub(crate) fn check_engine_parent_dir(parent: &Path) -> Result<bool> {
    if !parent.is_absolute() {
        for anc in parent.ancestors() {
            if anc.as_os_str().is_empty() || anc.as_os_str() == "." {
                continue;
            }
            match std::fs::symlink_metadata(anc) {
                Ok(am) => {
                    if am.file_type().is_symlink() || !am.is_dir() {
                        anyhow::bail!(
                            "refusing self-improvement directory or ancestor that is a symlink or non-directory: {:?}",
                            anc
                        );
                    }
                }
                Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
                Err(ae) => return Err(ae.into()),
            }
        }
    }

    let full_parent = if parent.is_absolute() {
        parent.to_path_buf()
    } else {
        std::env::current_dir()?.join(parent)
    };

    let mut parent_exists = false;
    for (idx, anc) in full_parent.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                parent_exists = true;
            }
            continue;
        }
        match std::fs::symlink_metadata(anc) {
            Ok(am) => {
                if am.file_type().is_symlink() || !am.is_dir() {
                    anyhow::bail!(
                        "refusing self-improvement directory or ancestor that is a symlink or non-directory: {:?}",
                        anc
                    );
                }
                if idx == 0 {
                    parent_exists = true;
                }
            }
            Err(ae) if ae.kind() == std::io::ErrorKind::NotFound => continue,
            Err(ae) => return Err(ae.into()),
        }
    }
    Ok(parent_exists)
}

/// Write `bytes` to `path` atomically and with owner-only (0600) permissions.
///
/// The learning store holds raw task prompts, so it must not be readable by
/// other local users. We walk every ancestor of `path` with `symlink_metadata`
/// before and after directory creation, write to a temp file in the same
/// directory, chmod it to 0600 (Unix) before it is visible under the real name,
/// then rename over the target. The parent directory is created 0700 on Unix.
fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_exists = check_engine_parent_dir(parent)?;
    if !parent_exists {
        std::fs::create_dir_all(parent)?;
        if !check_engine_parent_dir(parent)? {
            anyhow::bail!(
                "self-improvement directory missing after creation: {:?}",
                parent
            );
        }
    }
    #[cfg(unix)]
    if !is_macos_system_root_symlink(parent) {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(parent)?;
        // Best-effort: tighten the dir to owner-only. Ignore errors on
        // pre-existing system temp roots (e.g. /tmp or sandboxed TMPDIR).
        let _ = dir.set_permissions(std::fs::Permissions::from_mode(0o700));
    }

    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            anyhow::bail!(
                "refusing self-improvement target that is a symlink or non-regular file: {:?}",
                path
            );
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }

    crate::session::checkpoint::write_bytes_atomically(path, bytes, 0o600)?;
    Ok(())
}

/// Comprehensive stats for self-improvement
#[derive(Debug, Clone)]
pub struct ImprovementStats {
    pub prompt_stats: Option<PromptOptimizerStats>,
    pub tool_stats: Option<ToolLearnerStats>,
    pub error_stats: Option<ErrorLearnerStats>,
    pub usage_stats: Option<UsageStats>,
    pub learning_enabled: bool,
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/self_improvement/self_improvement_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod ancestor_symlink_tests {
    use super::*;

    #[test]
    fn self_improvement_refuses_symlinked_ancestor_for_missing_and_existing_parent() {
        let dir = tempfile::tempdir().unwrap();
        let real_target = dir.path().join("real_target");
        std::fs::create_dir_all(&real_target).unwrap();
        let home_link = dir.path().join("home_link");
        std::os::unix::fs::symlink(&real_target, &home_link).unwrap();

        let engine_path = home_link
            .join("local_share")
            .join("selfware")
            .join("improvement_engine.json");

        // 1. Parent directory does not exist inside `real_target`: both load and write
        // must fail closed without creating directories or files inside `real_target`.
        assert!(write_private_atomic(&engine_path, b"{}").is_err());
        assert!(SelfImprovementEngine::new().save(&engine_path).is_err());
        assert!(SelfImprovementEngine::load(&engine_path).is_err());
        assert!(
            SelfImprovementEngine::load_optional(&engine_path).is_err(),
            "load_optional must fail closed on symlinked ancestor rather than returning Ok(None)"
        );
        assert!(
            !real_target.join("local_share").exists(),
            "write_private_atomic must not create directories through symlinked ancestor"
        );

        // 2. Parent directory already exists as a real directory inside `real_target`:
        // neither a fresh write nor an overwrite of an existing file may proceed, and
        // load/load_optional must still refuse the symlinked ancestor above `parent`.
        let real_parent = real_target.join("local_share").join("selfware");
        std::fs::create_dir_all(&real_parent).unwrap();
        let real_engine_file = real_parent.join("improvement_engine.json");

        assert!(write_private_atomic(&engine_path, b"{}").is_err());
        assert!(SelfImprovementEngine::new().save(&engine_path).is_err());
        assert!(SelfImprovementEngine::load(&engine_path).is_err());
        assert!(SelfImprovementEngine::load_optional(&engine_path).is_err());
        assert!(
            !real_engine_file.exists(),
            "improvement_engine.json must not be created inside symlink target"
        );

        let sentinel = "{\"sentinel\":true}";
        std::fs::write(&real_engine_file, sentinel).unwrap();
        assert!(write_private_atomic(&engine_path, b"{\"overwritten\":true}").is_err());
        assert!(SelfImprovementEngine::new().save(&engine_path).is_err());
        assert!(SelfImprovementEngine::load(&engine_path).is_err());
        assert!(SelfImprovementEngine::load_optional(&engine_path).is_err());
        assert_eq!(
            std::fs::read_to_string(&real_engine_file).unwrap(),
            sentinel,
            "existing improvement_engine.json inside symlink target must not be overwritten"
        );

        // 3. Control: genuinely missing file under real non-symlink directories returns Ok(None)
        // and subsequently saves/loads cleanly.
        let clean_path = dir
            .path()
            .join("clean_home")
            .join("selfware")
            .join("improvement_engine.json");
        assert!(SelfImprovementEngine::load_optional(&clean_path)
            .unwrap()
            .is_none());
        SelfImprovementEngine::new().save(&clean_path).unwrap();
        assert!(SelfImprovementEngine::load_optional(&clean_path)
            .unwrap()
            .is_some());
    }
}
