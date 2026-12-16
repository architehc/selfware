//! Per-request accounting survives retries, cancellation and failed responses.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::types::{CompletionTokensDetails, PromptTokensDetails, Usage};

/// The slowest timed LLM call of a run, with enough detail for a run summary
/// to name it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlowestCall {
    pub elapsed_ms: u64,
    pub model: String,
    /// Which client path served the call: `chat`, `chat_stream`,
    /// `chat_with_profile`, or `completion`.
    pub path: String,
}

/// Cumulative per-call wall-time stats for a run, measured (not estimated).
///
/// The 2026-09-22 long-task e2e finding: ~99% of wall time was model latency
/// (one call burned 7 minutes and returned zero content tokens) and nothing
/// recorded per-call time. Every top-level LLM call folds its wall time in
/// here — success, typed error, or abort — so a run summary can show that
/// latency dominated instead of only reporting token totals.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallLatencyStats {
    /// Number of LLM calls that reached a terminal state and were timed.
    pub call_count: u64,
    /// Total wall time across timed calls.
    pub total_ms: u64,
    /// Slowest single timed call (`slowest.elapsed_ms` carries the detail).
    pub max_ms: u64,
    pub slowest: Option<SlowestCall>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AttemptOutcome {
    InFlight,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageCoverage {
    pub prompt: bool,
    pub completion: bool,
    pub total: bool,
}

impl UsageCoverage {
    pub fn all() -> Self {
        Self {
            prompt: true,
            completion: true,
            total: true,
        }
    }
    pub fn is_complete(self) -> bool {
        self.prompt && self.completion && self.total
    }
    pub fn any(self) -> bool {
        self.prompt || self.completion || self.total
    }
    pub fn from_json(value: &serde_json::Value) -> Self {
        let prompt = value
            .get("prompt_tokens")
            .and_then(serde_json::Value::as_u64);
        let completion = value
            .get("completion_tokens")
            .and_then(serde_json::Value::as_u64);
        let total = value
            .get("total_tokens")
            .and_then(serde_json::Value::as_u64);
        let any_nonzero =
            prompt.unwrap_or(0) > 0 || completion.unwrap_or(0) > 0 || total.unwrap_or(0) > 0;
        if !any_nonzero {
            return Self::default();
        }
        Self {
            prompt: prompt.is_some(),
            completion: completion.is_some(),
            total: total.is_some(),
        }
    }
    pub fn union(self, other: Self) -> Self {
        Self {
            prompt: self.prompt || other.prompt,
            completion: self.completion || other.completion,
            total: self.total || other.total,
        }
    }
    pub(crate) fn intersect(self, other: Self) -> Self {
        Self {
            prompt: self.prompt && other.prompt,
            completion: self.completion && other.completion,
            total: self.total && other.total,
        }
    }
}

/// Missing usage means the provider did not report it, never a zero-cost claim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageAttempt {
    pub model: String,
    pub outcome: AttemptOutcome,
    pub http_status: Option<u16>,
    pub usage: Option<Usage>,
    /// Which token fields the provider actually supplied (an all-zero `0/0/0`
    /// snapshot is not complete provider coverage, while a zero component beside
    /// non-zero usage stays valid).
    pub reported_fields: UsageCoverage,
    /// Measured token-count fallback, kept separate from provider claims.
    pub estimated_usage: Option<Usage>,
    /// Exact raw usage reported by the provider before any budget derivations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_usage: Option<Usage>,
    /// Chronological list of exact raw usage snapshots received from the provider for this attempt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_snapshots: Vec<Usage>,
    /// Expected minimum prompt token floor for this attempt, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_prompt_floor: Option<usize>,
    /// Result of `Usage::verifies_prompt_floor` against `expected_prompt_floor`
    /// when non-zero provider prompt usage was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_floor_verified: Option<bool>,
}

#[derive(Debug, Default)]
struct State {
    generation: u64,
    unattributed_usage: bool,
    attempts: Vec<UsageAttempt>,
    total: Usage,
    pending: Usage,
    call_stats: CallLatencyStats,
    call_shapes: Vec<CallShape>,
}

/// One completed model call's measured shape: prompt size, completion
/// size and wall time. The wrap-up forecast (`agent::call_forecast`)
/// predicts the next call and the final answer from these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallShape {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub elapsed_ms: u64,
}

impl State {
    fn fold_call_elapsed(&mut self, model: &str, path: &str, elapsed_ms: u64) {
        let stats = &mut self.call_stats;
        stats.call_count = stats.call_count.saturating_add(1);
        stats.total_ms = stats.total_ms.saturating_add(elapsed_ms);
        if elapsed_ms > stats.max_ms {
            stats.max_ms = elapsed_ms;
        }
        if stats
            .slowest
            .as_ref()
            .is_none_or(|s| elapsed_ms > s.elapsed_ms)
        {
            stats.slowest = Some(SlowestCall {
                elapsed_ms,
                model: model.to_string(),
                path: path.to_string(),
            });
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UsageLedger(Arc<Mutex<State>>);

impl UsageLedger {
    pub fn begin(&self, model: &str) -> AttemptGuard {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let index = state.attempts.len();
        state.attempts.push(UsageAttempt {
            model: model.to_string(),
            outcome: AttemptOutcome::InFlight,
            http_status: None,
            usage: None,
            reported_fields: UsageCoverage::default(),
            estimated_usage: None,
            raw_usage: None,
            raw_snapshots: Vec::new(),
            expected_prompt_floor: None,
            prompt_floor_verified: None,
        });
        AttemptGuard {
            ledger: self.clone(),
            index,
            generation: state.generation,
        }
    }

    pub fn total(&self) -> Usage {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total
            .clone()
    }

    pub fn pending(&self) -> Usage {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .clone()
    }

    pub fn take_pending(&self) -> Usage {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).pending)
    }

    pub fn attempts(&self) -> Vec<UsageAttempt> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attempts
            .clone()
    }

    /// Seed a resumed run, or include an agent's measured fallback estimates.
    /// This does not create provider-reported usage or a second pending delta.
    pub fn ensure_budget_floor(&self, tokens: usize, cost: f64) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if tokens > state.total.total_tokens || cost > state.total.cost.unwrap_or(0.0) + 1e-12 {
            state.unattributed_usage = true;
        }
        state.total.total_tokens = state.total.total_tokens.max(tokens);
        if cost > state.total.cost.unwrap_or(0.0) {
            state.total.cost = Some(cost);
        }
    }

    pub fn mark_restored(&self) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unattributed_usage = true;
    }

    pub fn cost_status(&self) -> (bool, usize) {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let unmetered = state
            .attempts
            .iter()
            .filter(|attempt| {
                attempt
                    .usage
                    .as_ref()
                    .and_then(|usage| usage.cost)
                    .is_none()
            })
            .count();
        (!state.unattributed_usage && unmetered == 0, unmetered)
    }

    pub fn reset(&self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let generation = state.generation.wrapping_add(1);
        *state = State {
            generation,
            ..State::default()
        };
    }

    /// Fold one top-level LLM call's wall time into the run's latency stats.
    pub(crate) fn record_call_elapsed(&self, model: &str, path: &str, elapsed: Duration) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fold_call_elapsed(model, path, elapsed.as_millis() as u64);
    }

    /// Snapshot of the run's per-call wall-time stats (count / total / max /
    /// slowest-call detail), for the end-of-run summary.
    /// Record one completed call's shape (see [`CallShape`]).
    pub(crate) fn record_call_shape(&self, shape: CallShape) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .call_shapes
            .push(shape);
    }

    /// Prepend call shapes an earlier segment of this run measured (resume).
    pub(crate) fn restore_call_shapes(&self, shapes: &[CallShape]) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let current = std::mem::take(&mut state.call_shapes);
        state.call_shapes = shapes.iter().copied().chain(current).collect();
    }

    /// Every completed call's shape this run, oldest first.
    pub fn call_shapes(&self) -> Vec<CallShape> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .call_shapes
            .clone()
    }

    pub fn call_latency_stats(&self) -> CallLatencyStats {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .call_stats
            .clone()
    }

    /// A guard that records one top-level call's wall time on drop — success,
    /// typed error, and cancellation all burned the time and must all count.
    pub(crate) fn timing_guard(
        &self,
        model: &str,
        path: &'static str,
        started: Instant,
    ) -> CallTimingGuard {
        CallTimingGuard {
            ledger: self.clone(),
            model: model.to_string(),
            path,
            started,
        }
    }
}

/// RAII timer for one top-level LLM call; records into the ledger on drop so
/// no exit path (Ok, typed error, early return) skips the measurement.
#[derive(Debug)]
pub(crate) struct CallTimingGuard {
    ledger: UsageLedger,
    model: String,
    path: &'static str,
    started: Instant,
}

impl CallTimingGuard {
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
}

impl Drop for CallTimingGuard {
    fn drop(&mut self) {
        self.ledger
            .record_call_elapsed(&self.model, self.path, self.started.elapsed());
    }
}

/// Dropping a request future keeps its latest usage and marks it failed.
#[derive(Debug)]
pub(crate) struct AttemptGuard {
    ledger: UsageLedger,
    index: usize,
    generation: u64,
}

/// A stable reference to one request, so concurrent calls cannot be mixed
/// into another operation's response usage.
#[derive(Debug, Clone)]
pub(crate) struct UsageReceipt {
    ledger: UsageLedger,
    index: usize,
    generation: u64,
}

impl UsageReceipt {
    fn attempt(&self) -> Option<UsageAttempt> {
        let state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return None;
        }
        state.attempts.get(self.index).cloned()
    }
    pub fn usage(&self) -> Option<Usage> {
        let state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return None;
        }
        state.attempts.get(self.index)?.usage.clone()
    }
}

pub(crate) fn accounted_receipts(receipts: &[UsageReceipt]) -> Usage {
    let mut total = Usage {
        cost: Some(0.0),
        ..Usage::default()
    };
    for receipt in receipts {
        let attempt = receipt.attempt();
        let mut usage = attempt
            .as_ref()
            .and_then(|attempt| attempt.usage.clone())
            .unwrap_or_default();
        if let Some(estimated) = attempt.and_then(|attempt| attempt.estimated_usage) {
            // Estimates never assert a price; preserve only the reported cost.
            let cost = usage.cost;
            add_usage(&mut usage, &estimated);
            usage.cost = cost;
        }
        add_response_usage(&mut total, &usage);
    }
    total
}

pub(crate) fn receipt_coverage(receipts: &[UsageReceipt]) -> UsageCoverage {
    receipts
        .iter()
        .fold(UsageCoverage::all(), |coverage, receipt| {
            coverage.intersect(
                receipt
                    .attempt()
                    .map(|attempt| attempt.reported_fields)
                    .unwrap_or_default(),
            )
        })
}

/// A response can claim a total cost only if every contributing request
/// reported one. Known partial charges remain in the run ledger for caps.
pub(crate) fn aggregate_receipts(receipts: &[UsageReceipt]) -> Usage {
    let mut total = Usage {
        cost: Some(0.0),
        ..Usage::default()
    };
    for receipt in receipts {
        add_response_usage(&mut total, &receipt.usage().unwrap_or_default());
    }
    total
}

pub(crate) fn add_response_usage(total: &mut Usage, additional: &Usage) {
    let complete_cost = total.cost.zip(additional.cost).map(|(a, b)| a + b);
    add_usage(total, additional);
    total.cost = complete_cost;
}

impl AttemptGuard {
    pub fn receipt(&self) -> UsageReceipt {
        UsageReceipt {
            ledger: self.ledger.clone(),
            index: self.index,
            generation: self.generation,
        }
    }
    pub fn status(&self, status: u16) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        if let Some(attempt) = state.attempts.get_mut(self.index) {
            attempt.http_status = Some(status);
        }
    }

    /// Attach an expected minimum prompt token floor to verify against provider
    /// `prompt_tokens` reports on this attempt.
    pub fn set_expected_prompt_floor(&self, floor: Option<usize>) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        if let Some(attempt) = state.attempts.get_mut(self.index) {
            attempt.expected_prompt_floor = floor;
        }
    }

    pub fn reported_fields(&self) -> UsageCoverage {
        let state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return UsageCoverage::default();
        }
        state
            .attempts
            .get(self.index)
            .map(|a| a.reported_fields)
            .unwrap_or_default()
    }

    /// Record raw provider usage for this attempt, assuming full coverage.
    #[cfg(test)]
    pub fn record(&self, usage: &Usage) {
        self.record_with_coverage(usage, UsageCoverage::all());
    }

    /// Record raw provider usage for this attempt, preserving the exact raw report
    /// in `attempt.raw_usage` and `attempt.raw_snapshots` without max-merging,
    /// while deriving full budget charges from available token counts
    /// (prompt + completion) in `attempt.usage` and the ledger.
    pub fn record_with_coverage(&self, usage: &Usage, coverage: UsageCoverage) {
        let effective_coverage = if usage.is_complete_for_budget() {
            coverage
        } else {
            UsageCoverage::default()
        };

        // Validate raw per-attempt provider report before normalization or aggregation (Rule 3).
        // Only warn when total_tokens is reported (non-zero); omitted totals deserialize to 0 routinely.
        if usage.total_tokens != 0 && !usage.is_reconciled() {
            tracing::warn!(
                "Provider reported unreconciled raw token usage on attempt: prompt={} + completion={} != total={}",
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.total_tokens
            );
        }

        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        let Some(attempt) = state.attempts.get_mut(self.index) else {
            return;
        };

        // Preserve raw provider claims separately from derived budget charges.
        // Store exact reports in attempt.raw_usage and attempt.raw_snapshots without .max() merging.
        // Cap raw_snapshots at 64 to prevent unbounded memory growth if a provider emits per-chunk usage.
        const MAX_RAW_SNAPSHOTS: usize = 64;
        if attempt.raw_snapshots.len() < MAX_RAW_SNAPSHOTS {
            attempt.raw_snapshots.push(usage.clone());
        } else if let Some(last) = attempt.raw_snapshots.last_mut() {
            *last = usage.clone();
        }
        attempt.raw_usage = Some(usage.clone());
        if effective_coverage.prompt {
            if let Some(floor) = attempt.expected_prompt_floor {
                let snapshot_effective = usage.effective_prompt_tokens_for_floor();
                let ok = usage.verifies_prompt_floor(floor);
                attempt.prompt_floor_verified = Some(ok);
                if !ok {
                    if snapshot_effective > 0 {
                        tracing::warn!(
                            model = %attempt.model,
                            reported_prompt_tokens = usage.prompt_tokens,
                            effective_prompt_tokens = snapshot_effective,
                            expected_prompt_floor = floor,
                            "Provider reported prompt_tokens below expected prompt floor on attempt"
                        );
                    } else {
                        tracing::warn!(
                            model = %attempt.model,
                            reported_prompt_tokens = usage.prompt_tokens,
                            effective_prompt_tokens = 0,
                            expected_prompt_floor = floor,
                            "Provider reported 0 prompt_tokens on attempt with armed prompt floor"
                        );
                    }
                }
            }
        } else if !usage.is_complete_for_budget() {
            if let Some(floor) = attempt.expected_prompt_floor {
                let ok = effective_coverage.prompt && usage.verifies_prompt_floor(floor);
                attempt.prompt_floor_verified = Some(ok);
                if !ok {
                    tracing::warn!(
                        model = %attempt.model,
                        expected_prompt_floor = floor,
                        "Provider reported 0/0/0 usage on attempt with armed prompt floor"
                    );
                }
            }
        }

        let valid_cost = usage.cost.filter(|c| c.is_finite() && *c >= 0.0);
        if attempt.usage.is_none()
            && !usage.is_complete_for_budget()
            && valid_cost.is_none()
            && usage.reasoning_tokens.is_none()
            && usage.estimated_reasoning_tokens.is_none()
            && usage.completion_tokens_details.is_none()
            && usage.prompt_tokens_details.is_none()
        {
            return;
        }

        let prior = attempt.usage.clone().unwrap_or_default();
        // SSE usage is cumulative for this request; repeated snapshots must
        // not bill twice, and an incomplete later snapshot must not erase it.
        let current_prompt = prior.prompt_tokens.max(usage.prompt_tokens);
        let current_completion = prior.completion_tokens.max(usage.completion_tokens);
        let available_total = current_prompt.saturating_add(current_completion);
        let current_total = prior
            .total_tokens
            .max(usage.total_tokens)
            .max(available_total);

        let current_reasoning = match (prior.reasoning_tokens, usage.reasoning_tokens) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };

        let current_completion_details = super::types::merge_completion_details_max(
            prior.completion_tokens_details.as_ref(),
            usage.completion_tokens_details.as_ref(),
        );

        let current_prompt_details = super::types::merge_prompt_details_max(
            prior.prompt_tokens_details.as_ref(),
            usage.prompt_tokens_details.as_ref(),
        );

        let current_estimated_reasoning = match (
            prior.estimated_reasoning_tokens,
            usage.estimated_reasoning_tokens,
        ) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };

        let current = Usage {
            prompt_tokens: current_prompt,
            completion_tokens: current_completion,
            total_tokens: current_total,
            cost: match (
                prior.cost,
                usage.cost.filter(|c| c.is_finite() && *c >= 0.0),
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            reasoning_tokens: current_reasoning,
            estimated_reasoning_tokens: current_estimated_reasoning,
            completion_tokens_details: current_completion_details.clone(),
            prompt_tokens_details: current_prompt_details.clone(),
        };

        let delta_reasoning = match (current.reasoning_tokens, prior.reasoning_tokens) {
            (Some(curr), Some(prev)) => {
                let diff = curr.saturating_sub(prev);
                if diff > 0 {
                    Some(diff)
                } else {
                    None
                }
            }
            (Some(curr), None) => Some(curr),
            (None, _) => None,
        };

        let delta_completion_details = match (
            &current.completion_tokens_details,
            &prior.completion_tokens_details,
        ) {
            (Some(curr), Some(prev)) => {
                let r = match (curr.reasoning_tokens, prev.reasoning_tokens) {
                    (Some(c), Some(p)) if c > p => Some(c - p),
                    (Some(c), None) => Some(c),
                    _ => None,
                };
                let a = match (
                    curr.accepted_prediction_tokens,
                    prev.accepted_prediction_tokens,
                ) {
                    (Some(c), Some(p)) if c > p => Some(c - p),
                    (Some(c), None) => Some(c),
                    _ => None,
                };
                let rej = match (
                    curr.rejected_prediction_tokens,
                    prev.rejected_prediction_tokens,
                ) {
                    (Some(c), Some(p)) if c > p => Some(c - p),
                    (Some(c), None) => Some(c),
                    _ => None,
                };
                if r.is_some() || a.is_some() || rej.is_some() {
                    Some(CompletionTokensDetails {
                        reasoning_tokens: r,
                        accepted_prediction_tokens: a,
                        rejected_prediction_tokens: rej,
                    })
                } else {
                    None
                }
            }
            (Some(curr), None) => Some(curr.clone()),
            (None, _) => None,
        };

        let delta_prompt_details =
            match (&current.prompt_tokens_details, &prior.prompt_tokens_details) {
                (Some(curr), Some(prev)) => {
                    let c = match (curr.cached_tokens, prev.cached_tokens) {
                        (Some(curr_c), Some(prev_c)) if curr_c > prev_c => Some(curr_c - prev_c),
                        (Some(curr_c), None) => Some(curr_c),
                        _ => None,
                    };
                    if c.is_some() {
                        Some(PromptTokensDetails { cached_tokens: c })
                    } else {
                        None
                    }
                }
                (Some(curr), None) => Some(curr.clone()),
                (None, _) => None,
            };

        let delta_estimated_reasoning = match (
            current.estimated_reasoning_tokens,
            prior.estimated_reasoning_tokens,
        ) {
            (Some(c), Some(p)) => Some(c.saturating_sub(p)),
            (Some(c), None) => Some(c),
            (None, _) => None,
        };

        let delta = Usage {
            prompt_tokens: current.prompt_tokens.saturating_sub(prior.prompt_tokens),
            completion_tokens: current
                .completion_tokens
                .saturating_sub(prior.completion_tokens),
            total_tokens: current.total_tokens.saturating_sub(prior.total_tokens),
            cost: current.cost.map(|c| c - prior.cost.unwrap_or(0.0)),
            reasoning_tokens: delta_reasoning,
            estimated_reasoning_tokens: delta_estimated_reasoning,
            completion_tokens_details: delta_completion_details,
            prompt_tokens_details: delta_prompt_details,
        };
        attempt.usage = Some(current);
        attempt.reported_fields = attempt.reported_fields.union(effective_coverage);
        add_usage(&mut state.total, &delta);
        add_usage(&mut state.pending, &delta);
    }

    pub fn record_json(&self, body: &str) -> Option<Usage> {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
            if let Some(usage_val) = value.get("usage") {
                if let Ok(usage) = serde_json::from_value::<Usage>(usage_val.clone()) {
                    let coverage = UsageCoverage::from_json(usage_val);
                    self.record_with_coverage(&usage, coverage);
                    return Some(usage);
                }
            }
        }
        None
    }

    /// Charge measured fallback only after a response was received, and only
    /// for missing provider fields. This does not turn missing usage into zero.
    /// If the provider omitted total_tokens or reported a total smaller than
    /// the component sum, the difference is charged to protect budget enforcement.
    pub fn record_fallback(&self, prompt_tokens: usize, completion_tokens: usize) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        let Some(attempt) = state.attempts.get_mut(self.index) else {
            return;
        };
        let prior_had_nonzero_prompt = attempt
            .usage
            .as_ref()
            .is_some_and(|u| u.effective_prompt_tokens_for_floor() > 0);
        if !attempt.reported_fields.prompt && !prior_had_nonzero_prompt {
            if let Some(floor) = attempt.expected_prompt_floor.filter(|&f| f > 0) {
                attempt.prompt_floor_verified = Some(false);
                tracing::warn!(
                    model = %attempt.model,
                    expected_prompt_floor = floor,
                    "Provider omitted non-zero prompt_tokens on attempt with armed prompt floor"
                );
            }
        }
        if attempt.estimated_usage.is_some() {
            return;
        }
        let fields = attempt.reported_fields;
        let reported = attempt.usage.clone().unwrap_or_default();
        let prompt = if fields.prompt { 0 } else { prompt_tokens };
        let completion = if fields.completion {
            0
        } else {
            completion_tokens
        };
        let effective_prompt = if fields.prompt {
            reported.prompt_tokens
        } else {
            prompt_tokens
        };
        let effective_completion = if fields.completion {
            reported.completion_tokens
        } else {
            completion_tokens
        };
        let available_total = effective_prompt.saturating_add(effective_completion);
        let missing_total = if fields.total && reported.total_tokens >= available_total {
            0
        } else {
            available_total.saturating_sub(reported.total_tokens)
        };
        if prompt == 0 && completion == 0 && missing_total == 0 {
            return;
        }
        let estimated = Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: missing_total,
            cost: None,
            ..Default::default()
        };
        attempt.estimated_usage = Some(estimated.clone());
        add_usage(&mut state.total, &estimated);
        add_usage(&mut state.pending, &estimated);
    }

    pub fn complete(&self) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        if let Some(attempt) = state.attempts.get_mut(self.index) {
            if attempt.outcome == AttemptOutcome::InFlight {
                attempt.outcome = AttemptOutcome::Completed;
            }
        }
    }

    pub fn fail(&self) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        if let Some(attempt) = state.attempts.get_mut(self.index) {
            attempt.outcome = AttemptOutcome::Failed;
        }
    }

    /// Fold the whole call's wall time into the run's latency stats, with the
    /// model attribution taken from this attempt. Used by the streaming path,
    /// where total time is known only when the stream task ends.
    pub(crate) fn record_call_elapsed(&self, path: &str, elapsed: Duration) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        let Some(attempt) = state.attempts.get(self.index) else {
            return;
        };
        let model = attempt.model.clone();
        state.fold_call_elapsed(&model, path, elapsed.as_millis() as u64);
    }
}

impl Drop for AttemptGuard {
    fn drop(&mut self) {
        let mut state = self.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != self.generation {
            return;
        }
        if let Some(attempt) = state.attempts.get_mut(self.index) {
            if attempt.outcome == AttemptOutcome::InFlight {
                attempt.outcome = AttemptOutcome::Failed;
            }
        }
    }
}

/// Sum known charges for hard-budget accounting; this is not a complete-cost
/// assertion for a multi-attempt response (use `add_response_usage` there).
pub(crate) fn add_usage(total: &mut Usage, additional: &Usage) {
    total.prompt_tokens = total.prompt_tokens.saturating_add(additional.prompt_tokens);
    total.completion_tokens = total
        .completion_tokens
        .saturating_add(additional.completion_tokens);
    total.total_tokens = total.total_tokens.saturating_add(additional.total_tokens);
    total.cost = match (total.cost, additional.cost) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    };
    total.reasoning_tokens = match (total.reasoning_tokens, additional.reasoning_tokens) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    };
    total.estimated_reasoning_tokens = match (
        total.estimated_reasoning_tokens,
        additional.estimated_reasoning_tokens,
    ) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    };
    if let Some(add_details) = &additional.completion_tokens_details {
        let details = total
            .completion_tokens_details
            .get_or_insert_with(Default::default);
        if let Some(r) = add_details.reasoning_tokens {
            details.reasoning_tokens =
                Some(details.reasoning_tokens.unwrap_or(0).saturating_add(r));
        }
        if let Some(a) = add_details.accepted_prediction_tokens {
            details.accepted_prediction_tokens = Some(
                details
                    .accepted_prediction_tokens
                    .unwrap_or(0)
                    .saturating_add(a),
            );
        }
        if let Some(rej) = add_details.rejected_prediction_tokens {
            details.rejected_prediction_tokens = Some(
                details
                    .rejected_prediction_tokens
                    .unwrap_or(0)
                    .saturating_add(rej),
            );
        }
    }
    if let Some(add_prompt) = &additional.prompt_tokens_details {
        let details = total
            .prompt_tokens_details
            .get_or_insert_with(Default::default);
        if let Some(c) = add_prompt.cached_tokens {
            details.cached_tokens = Some(details.cached_tokens.unwrap_or(0).saturating_add(c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_stream_snapshots_charge_only_deltas_and_survive_abort() {
        let ledger = UsageLedger::default();
        {
            let attempt = ledger.begin("m");
            let usage = Usage {
                prompt_tokens: 5,
                completion_tokens: 10,
                total_tokens: 15,
                cost: Some(0.1),
                ..Default::default()
            };
            attempt.record(&usage);
            assert_eq!(ledger.take_pending().total_tokens, 15);
            attempt.record(&usage);
            assert_eq!(ledger.take_pending().total_tokens, 0);
            attempt.record(&Usage {
                completion_tokens: 20,
                total_tokens: 25,
                ..usage
            });
        }
        assert_eq!(ledger.total().total_tokens, 25);
        assert_eq!(ledger.take_pending().total_tokens, 10);
        assert_eq!(ledger.attempts()[0].outcome, AttemptOutcome::Failed);
        assert_eq!(ledger.attempts()[0].usage.as_ref().unwrap().cost, Some(0.1));
    }

    #[test]
    fn task_reset_does_not_let_an_old_stream_charge_the_next_task() {
        let ledger = UsageLedger::default();
        let old = ledger.begin("old");
        ledger.reset();
        let new = ledger.begin("new");
        old.record(&Usage {
            total_tokens: 99,
            ..Usage::default()
        });
        drop(old);
        assert_eq!(ledger.total().total_tokens, 0);
        assert_eq!(ledger.attempts()[0].outcome, AttemptOutcome::InFlight);
        assert!(ledger.attempts()[0].usage.is_none());
        new.complete();
    }

    #[test]
    fn unknown_failed_usage_stays_unknown() {
        let ledger = UsageLedger::default();
        drop(ledger.begin("m"));
        let attempts = ledger.attempts();
        assert_eq!(attempts[0].outcome, AttemptOutcome::Failed);
        assert!(attempts[0].usage.is_none());
    }

    #[test]
    fn missing_and_zero_and_inconsistent_totals_derive_budget_charges() {
        let ledger = UsageLedger::default();

        // 1. Zero/missing total in ordinary response: prompt 100, completion 20, total 0.
        {
            let attempt = ledger.begin("m");
            let raw = Usage {
                prompt_tokens: 100,
                completion_tokens: 20,
                total_tokens: 0,
                ..Default::default()
            };
            attempt.record(&raw);
            let attempts = ledger.attempts();
            assert_eq!(attempts[0].raw_usage.as_ref().unwrap().total_tokens, 0);
            assert_eq!(attempts[0].usage.as_ref().unwrap().total_tokens, 120);
            assert_eq!(ledger.total().total_tokens, 120);
            assert_eq!(ledger.take_pending().total_tokens, 120);

            // Fallback does not double-count
            attempt.record_fallback(100, 20);
            assert_eq!(ledger.total().total_tokens, 120);
            assert!(attempts[0].estimated_usage.is_none());
            attempt.complete();
        }

        // 2. Inconsistent total (underreported total 50 < 100 + 20):
        {
            let attempt = ledger.begin("m");
            let raw = Usage {
                prompt_tokens: 100,
                completion_tokens: 20,
                total_tokens: 50,
                ..Default::default()
            };
            attempt.record(&raw);
            let attempts = ledger.attempts();
            assert_eq!(attempts[1].raw_usage.as_ref().unwrap().total_tokens, 50);
            assert_eq!(attempts[1].usage.as_ref().unwrap().total_tokens, 120);
            assert_eq!(ledger.total().total_tokens, 240); // 120 + 120
            assert_eq!(ledger.take_pending().total_tokens, 120);
            attempt.complete();
        }

        // 3. Streaming multi-chunk with zero total progressing to final total:
        {
            let attempt = ledger.begin("m");
            // Chunk 1: prompt 100, completion 10, total 0
            attempt.record(&Usage {
                prompt_tokens: 100,
                completion_tokens: 10,
                total_tokens: 0,
                ..Default::default()
            });
            assert_eq!(ledger.take_pending().total_tokens, 110);
            assert_eq!(ledger.total().total_tokens, 350); // 240 + 110

            // Chunk 2: prompt 100, completion 25, total 0
            attempt.record(&Usage {
                prompt_tokens: 100,
                completion_tokens: 25,
                total_tokens: 0,
                ..Default::default()
            });
            assert_eq!(ledger.take_pending().total_tokens, 15);
            assert_eq!(ledger.total().total_tokens, 365); // 240 + 125

            // Chunk 3: prompt 100, completion 30, total 135 (extra tokens reported)
            attempt.record(&Usage {
                prompt_tokens: 100,
                completion_tokens: 30,
                total_tokens: 135,
                ..Default::default()
            });
            assert_eq!(ledger.take_pending().total_tokens, 10);
            assert_eq!(ledger.total().total_tokens, 375); // 240 + 135

            let attempts = ledger.attempts();
            assert_eq!(attempts[2].raw_usage.as_ref().unwrap().total_tokens, 135);
            assert_eq!(attempts[2].usage.as_ref().unwrap().total_tokens, 135);
            attempt.complete();
        }
    }

    #[test]
    fn record_json_omitted_total_retains_raw_and_charges_derived() {
        let ledger = UsageLedger::default();
        let attempt = ledger.begin("m");
        let body = r#"{"usage": {"prompt_tokens": 80, "completion_tokens": 15}}"#;
        let recorded = attempt.record_json(body);
        assert!(recorded.is_some());

        let attempts = ledger.attempts();
        assert!(!attempts[0].reported_fields.total);
        assert!(attempts[0].reported_fields.prompt);
        assert!(attempts[0].reported_fields.completion);

        assert_eq!(attempts[0].raw_usage.as_ref().unwrap().total_tokens, 0);
        assert_eq!(attempts[0].usage.as_ref().unwrap().total_tokens, 95);
        assert_eq!(ledger.total().total_tokens, 95);

        // record_fallback should recognize the missing total is already charged and not double bill
        attempt.record_fallback(80, 15);
        assert!(attempts[0].estimated_usage.is_none());
        assert_eq!(ledger.total().total_tokens, 95);
    }

    #[test]
    fn reasoning_and_cache_details_telemetry_propagation_retries_and_aborts() {
        let ledger = UsageLedger::default();

        // Attempt 1: streaming snapshots then aborted
        {
            let attempt = ledger.begin("m");
            let chunk1 = Usage {
                prompt_tokens: 50,
                completion_tokens: 10,
                total_tokens: 60,
                reasoning_tokens: Some(10),
                completion_tokens_details: Some(CompletionTokensDetails {
                    reasoning_tokens: Some(10),
                    accepted_prediction_tokens: Some(5),
                    rejected_prediction_tokens: Some(1),
                }),
                prompt_tokens_details: Some(PromptTokensDetails {
                    cached_tokens: Some(30),
                }),
                ..Default::default()
            };
            attempt.record(&chunk1);

            let pending = ledger.take_pending();
            assert_eq!(pending.reasoning_tokens, Some(10));
            assert_eq!(
                pending
                    .completion_tokens_details
                    .as_ref()
                    .unwrap()
                    .accepted_prediction_tokens,
                Some(5)
            );
            assert_eq!(
                pending
                    .prompt_tokens_details
                    .as_ref()
                    .unwrap()
                    .cached_tokens,
                Some(30)
            );

            // Chunk 2: reasoning and accepted increase
            let chunk2 = Usage {
                prompt_tokens: 50,
                completion_tokens: 20,
                total_tokens: 70,
                reasoning_tokens: Some(18),
                completion_tokens_details: Some(CompletionTokensDetails {
                    reasoning_tokens: Some(18),
                    accepted_prediction_tokens: Some(8),
                    rejected_prediction_tokens: Some(1),
                }),
                prompt_tokens_details: Some(PromptTokensDetails {
                    cached_tokens: Some(30),
                }),
                ..Default::default()
            };
            attempt.record(&chunk2);

            let pending2 = ledger.take_pending();
            assert_eq!(pending2.reasoning_tokens, Some(8)); // 18 - 10
            assert_eq!(
                pending2
                    .completion_tokens_details
                    .as_ref()
                    .unwrap()
                    .accepted_prediction_tokens,
                Some(3) // 8 - 5
            );
            // prompt cached did not increase, so not in delta
            assert!(pending2.prompt_tokens_details.is_none());

            // Attempt dropped without complete() -> aborts
            drop(attempt);
        }

        let total_after_abort = ledger.total();
        assert_eq!(total_after_abort.total_tokens, 70);
        assert_eq!(total_after_abort.reasoning_tokens, Some(18));
        assert_eq!(
            total_after_abort
                .completion_tokens_details
                .as_ref()
                .unwrap()
                .reasoning_tokens,
            Some(18)
        );
        assert_eq!(
            total_after_abort
                .completion_tokens_details
                .as_ref()
                .unwrap()
                .accepted_prediction_tokens,
            Some(8)
        );
        assert_eq!(
            total_after_abort
                .prompt_tokens_details
                .as_ref()
                .unwrap()
                .cached_tokens,
            Some(30)
        );
        assert_eq!(ledger.attempts()[0].outcome, AttemptOutcome::Failed);

        // Attempt 2 (retry)
        {
            let attempt2 = ledger.begin("m");
            let retry_usage = Usage {
                prompt_tokens: 40,
                completion_tokens: 15,
                total_tokens: 55,
                reasoning_tokens: Some(5),
                completion_tokens_details: Some(CompletionTokensDetails {
                    reasoning_tokens: Some(5),
                    accepted_prediction_tokens: Some(2),
                    rejected_prediction_tokens: None,
                }),
                prompt_tokens_details: Some(PromptTokensDetails {
                    cached_tokens: Some(20),
                }),
                ..Default::default()
            };
            attempt2.record(&retry_usage);
            attempt2.complete();
        }

        let final_total = ledger.total();
        assert_eq!(final_total.total_tokens, 125); // 70 + 55
        assert_eq!(final_total.reasoning_tokens, Some(23)); // 18 + 5
        assert_eq!(
            final_total
                .completion_tokens_details
                .as_ref()
                .unwrap()
                .accepted_prediction_tokens,
            Some(10) // 8 + 2
        );
        assert_eq!(
            final_total
                .prompt_tokens_details
                .as_ref()
                .unwrap()
                .cached_tokens,
            Some(50) // 30 + 20
        );

        // Verify individual attempts
        let attempts = ledger.attempts();
        assert_eq!(attempts.len(), 2);
        assert_eq!(
            attempts[0].usage.as_ref().unwrap().reasoning_tokens,
            Some(18)
        );
        assert_eq!(
            attempts[1].usage.as_ref().unwrap().reasoning_tokens,
            Some(5)
        );
    }

    #[test]
    fn test_decreasing_corrected_provider_reports_preserves_exact_snapshots_and_monotonic_budget() {
        let ledger = UsageLedger::default();
        let attempt = ledger.begin("m");

        // First snapshot: (100, 20, 120)
        let s1 = Usage {
            prompt_tokens: 100,
            completion_tokens: 20,
            total_tokens: 120,
            ..Default::default()
        };
        attempt.record(&s1);

        let attempts = ledger.attempts();
        assert_eq!(attempts[0].raw_snapshots.len(), 1);
        assert_eq!(attempts[0].raw_snapshots[0].prompt_tokens, 100);
        assert_eq!(attempts[0].raw_snapshots[0].completion_tokens, 20);
        assert_eq!(attempts[0].raw_snapshots[0].total_tokens, 120);
        assert_eq!(attempts[0].raw_usage.as_ref().unwrap().total_tokens, 120);
        assert_eq!(attempts[0].usage.as_ref().unwrap().total_tokens, 120);
        assert_eq!(ledger.total().total_tokens, 120);

        // Corrected/decreasing snapshot: (90, 25, 115)
        // Prompt tokens decreased (100 -> 90) and total decreased (120 -> 115).
        let s2 = Usage {
            prompt_tokens: 90,
            completion_tokens: 25,
            total_tokens: 115,
            ..Default::default()
        };
        attempt.record(&s2);

        let attempts = ledger.attempts();
        assert_eq!(attempts[0].raw_snapshots.len(), 2);
        // Snapshot 1 is preserved exactly
        assert_eq!(attempts[0].raw_snapshots[0].prompt_tokens, 100);
        assert_eq!(attempts[0].raw_snapshots[0].completion_tokens, 20);
        assert_eq!(attempts[0].raw_snapshots[0].total_tokens, 120);

        // Snapshot 2 is preserved exactly (not max-merged into 100, 25, 120)
        assert_eq!(attempts[0].raw_snapshots[1].prompt_tokens, 90);
        assert_eq!(attempts[0].raw_snapshots[1].completion_tokens, 25);
        assert_eq!(attempts[0].raw_snapshots[1].total_tokens, 115);

        // attempt.raw_usage reflects the exact latest report
        let raw = attempts[0].raw_usage.as_ref().unwrap();
        assert_eq!(raw.prompt_tokens, 90);
        assert_eq!(raw.completion_tokens, 25);
        assert_eq!(raw.total_tokens, 115);

        // attempt.usage retains monotonic derived budget charges (max(100, 90) = 100, max(20, 25) = 25, total = 125)
        let budget = attempts[0].usage.as_ref().unwrap();
        assert_eq!(budget.prompt_tokens, 100);
        assert_eq!(budget.completion_tokens, 25);
        assert_eq!(budget.total_tokens, 125);
        assert_eq!(ledger.total().total_tokens, 125);

        attempt.complete();
    }

    #[test]
    fn explicit_all_zero_usage_keeps_coverage_incomplete_and_charges_fallback() {
        let zero_json = serde_json::json!({
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "total_tokens": 0
        });
        assert_eq!(
            UsageCoverage::from_json(&zero_json),
            UsageCoverage::default()
        );

        let zero_completion_json = serde_json::json!({
            "prompt_tokens": 42,
            "completion_tokens": 0,
            "total_tokens": 42
        });
        assert_eq!(
            UsageCoverage::from_json(&zero_completion_json),
            UsageCoverage::all()
        );

        let ledger = UsageLedger::default();
        let attempt = ledger.begin("m");
        attempt.set_expected_prompt_floor(Some(2_000));
        let recorded = attempt
            .record_json(r#"{"usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}}"#);
        assert!(recorded.is_some());
        assert_eq!(attempt.reported_fields(), UsageCoverage::default());

        attempt.record_fallback(3_500, 120);
        attempt.complete();

        let snap = &ledger.attempts()[0];
        assert_eq!(snap.reported_fields, UsageCoverage::default());
        assert!(snap.usage.is_none());
        assert_eq!(snap.raw_usage.as_ref().unwrap().total_tokens, 0);
        assert_eq!(snap.prompt_floor_verified, Some(false));
        let est = snap.estimated_usage.as_ref().expect("fallback estimate");
        assert_eq!(est.prompt_tokens, 3_500);
        assert_eq!(est.completion_tokens, 120);
        assert_eq!(est.total_tokens, 3_620);
        assert_eq!(ledger.total().total_tokens, 3_620);
    }

    #[test]
    fn trailing_zero_or_all_zero_snapshot_clears_sticky_prompt_floor_verified() {
        let ledger = UsageLedger::default();

        // 1. Above-floor snapshot followed by explicit zero prompt_tokens (0/5/5).
        let attempt1 = ledger.begin("m");
        attempt1.set_expected_prompt_floor(Some(2_000));
        attempt1.record_with_coverage(
            &Usage {
                prompt_tokens: 3_000,
                completion_tokens: 1,
                total_tokens: 3_001,
                ..Default::default()
            },
            UsageCoverage::all(),
        );
        assert_eq!(ledger.attempts()[0].prompt_floor_verified, Some(true));

        attempt1.record_with_coverage(
            &Usage {
                prompt_tokens: 0,
                completion_tokens: 5,
                total_tokens: 5,
                ..Default::default()
            },
            UsageCoverage::all(),
        );
        attempt1.complete();

        let snap1 = &ledger.attempts()[0];
        assert_eq!(snap1.prompt_floor_verified, Some(false));
        assert_eq!(snap1.raw_usage.as_ref().unwrap().prompt_tokens, 0);
        assert_eq!(snap1.usage.as_ref().unwrap().prompt_tokens, 3_000);

        // 2. Above-floor snapshot followed by incomplete 0/0/0 snapshot.
        let attempt2 = ledger.begin("m");
        attempt2.set_expected_prompt_floor(Some(2_000));
        attempt2.record_json(
            r#"{"usage":{"prompt_tokens":3000,"completion_tokens":1,"total_tokens":3001}}"#,
        );
        assert_eq!(ledger.attempts()[1].prompt_floor_verified, Some(true));

        attempt2
            .record_json(r#"{"usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}}"#);
        attempt2.complete();

        let snap2 = &ledger.attempts()[1];
        assert_eq!(snap2.prompt_floor_verified, Some(false));
        assert_eq!(snap2.raw_usage.as_ref().unwrap().total_tokens, 0);
        assert_eq!(snap2.usage.as_ref().unwrap().prompt_tokens, 3_000);

        // 3. Completion-only delta omitting prompt_tokens does not overwrite verified prompt floor.
        let attempt3 = ledger.begin("m");
        attempt3.set_expected_prompt_floor(Some(2_000));
        attempt3.record_json(r#"{"usage":{"prompt_tokens":3000}}"#);
        assert_eq!(ledger.attempts()[2].prompt_floor_verified, Some(true));
        attempt3.record_json(r#"{"usage":{"completion_tokens":12}}"#);
        attempt3.complete();
        assert_eq!(ledger.attempts()[2].prompt_floor_verified, Some(true));
    }
}
