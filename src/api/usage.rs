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
            total: total.is_some_and(|t| t > 0),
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

/// Pinned version of the built-in model reference pricing catalog.
pub const PRICING_TABLE_VERSION: &str = "2026-10-17.v1";

/// Explicit provenance of a model call's or session's USD pricing (`AGENTS.md` Rules 3 & 4).
///
/// Never guesses prices from `.contains(...)` model-name substrings and never infers
/// `$0.00` billing from loopback URLs (`127.0.0.1`, `localhost`, `[::1]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PricingProvenance {
    /// Complete provider-reported actual USD cost across every completed attempt.
    ProviderReported,
    /// Exact canonical normalized model-ID match in the versioned reference catalog.
    PinnedCatalog {
        version: &'static str,
        model_id: &'static str,
    },
    /// Cost was neither provider-reported nor an exact entry in the pinned catalog
    /// (including loopback endpoints without explicit provider cost receipts).
    Unpriced,
}

/// Missing usage means the provider did not report it, never a zero-cost claim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageAttempt {
    pub model: String,
    pub outcome: AttemptOutcome,
    pub http_status: Option<u16>,
    pub usage: Option<Usage>,
    /// Which token fields the provider actually supplied (an all-zero `0/0/0`
    /// snapshot or an explicit `"total_tokens": 0` is not complete provider
    /// total coverage, while a zero component beside a positive total stays valid).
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

impl UsageAttempt {
    /// True strictly when the provider explicitly reported all three token fields
    /// (`prompt_tokens`, `completion_tokens`, AND positive reconciled `total_tokens`),
    /// no tokenizer fallback estimates were substituted, and prompt-floor verification
    /// did not fail (`AGENTS.md` Rules 3 & 4).
    ///
    /// Never treats an omitted or zero `total_tokens` as complete even when
    /// `prompt_tokens` and `completion_tokens` were present and `self.usage` derived
    /// `prompt + completion` for budget enforcement.
    pub fn usage_complete(&self) -> bool {
        if !self.reported_fields.is_complete() {
            return false;
        }
        if self
            .estimated_usage
            .as_ref()
            .is_some_and(Usage::has_any_tokens)
        {
            return false;
        }
        if self.prompt_floor_verified == Some(false) {
            return false;
        }
        let Some(wire) = self.raw_usage.as_ref().or(self.usage.as_ref()) else {
            return false;
        };
        wire.prompt_tokens > 0
            && wire.total_tokens > 0
            && wire.total_tokens >= wire.prompt_tokens.saturating_add(wire.completion_tokens)
    }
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

    #[cfg(test)]
    pub fn budget_charged_tokens(&self) -> usize {
        self.total().total_tokens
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

    /// Shared completeness predicate across recorded attempts + unattributed usage flag.
    pub(crate) fn compute_usage_status_from_attempts(
        unattributed_usage: bool,
        attempts: &[UsageAttempt],
    ) -> (bool, usize) {
        let incomplete = attempts
            .iter()
            .filter(|attempt| !attempt.usage_complete())
            .count();
        (!unattributed_usage && incomplete == 0, incomplete)
    }

    /// Provider token-accounting completeness across all recorded attempts (`(usage_complete, incomplete_attempts)`).
    ///
    /// Marks accounting incomplete (`false`) whenever unattributed/restored usage was seeded or any
    /// attempt lacked an explicit, positive, reconciled provider `total_tokens` (even if
    /// `prompt_tokens` and `completion_tokens` were both reported) or relied on fallback estimates.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn usage_status(&self) -> (bool, usize) {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Self::compute_usage_status_from_attempts(state.unattributed_usage, &state.attempts)
    }

    /// Shorthand for `self.usage_status().0`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn usage_complete(&self) -> bool {
        self.usage_status().0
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

impl super::client::ApiClient {
    /// Provider token-accounting completeness across all recorded attempts for the
    /// current run segment (`(usage_complete, incomplete_attempts)`), mirroring
    /// `UsageLedger::usage_status` while honoring unattributed/restored usage floors.
    pub fn token_accounting_status(&self) -> (bool, usize) {
        let attempts = self.usage_attempts();
        let (cost_complete, unmetered) = self.cost_accounting_status();
        let accounted = self.accounted_usage();
        let (attempts_tokens, attempts_cost) =
            attempts
                .iter()
                .fold((0usize, 0.0f64), |(tok_acc, cost_acc), a| {
                    let base_tok = a.usage.as_ref().map(|u| u.total_tokens).unwrap_or(0);
                    let est_tok = a
                        .estimated_usage
                        .as_ref()
                        .map(|u| u.total_tokens)
                        .unwrap_or(0);
                    let c = a
                        .usage
                        .as_ref()
                        .and_then(|u| u.cost)
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(0.0);
                    (
                        tok_acc.saturating_add(base_tok).saturating_add(est_tok),
                        cost_acc + c,
                    )
                });
        let unattributed = (unmetered == 0 && !cost_complete)
            || accounted.total_tokens > attempts_tokens
            || accounted.cost.unwrap_or(0.0) > attempts_cost + 1e-12;
        UsageLedger::compute_usage_status_from_attempts(unattributed, &attempts)
    }

    /// Shorthand for `self.token_accounting_status().0`.
    pub fn token_accounting_complete(&self) -> bool {
        self.token_accounting_status().0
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
    pub(crate) fn has_unreported_total(&self) -> bool {
        self.attempt().is_some_and(|attempt| {
            (attempt.usage.is_some() || attempt.raw_usage.is_some())
                && !attempt.reported_fields.total
        })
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

/// Aggregate public wire `Usage` across attempts for `ChatResponse.usage` /
/// `CompletionResponse.usage`.
///
/// A response can claim a total cost only if every contributing request
/// reported one, and preserves `total_tokens == 0` whenever any usage-bearing
/// attempt did not report a positive `total_tokens` (`!reported_fields.total`).
/// Known partial charges and derived `max(reported, prompt + completion)` totals
/// remain in `UsageAttempt::usage` and the run ledger for budget caps.
pub(crate) fn aggregate_receipts(receipts: &[UsageReceipt]) -> Usage {
    let mut total = Usage {
        cost: Some(0.0),
        ..Usage::default()
    };
    let mut any_unreported_total = false;
    for receipt in receipts {
        if let Some(attempt) = receipt.attempt() {
            if (attempt.usage.is_some() || attempt.raw_usage.is_some())
                && !attempt.reported_fields.total
            {
                any_unreported_total = true;
            }
            let mut public_usage = attempt.usage.unwrap_or_default();
            if !attempt.reported_fields.total {
                public_usage.total_tokens = 0;
            } else if let Some(raw_max_total) =
                attempt.raw_snapshots.iter().map(|u| u.total_tokens).max()
            {
                public_usage.total_tokens = raw_max_total;
            }
            add_response_usage(&mut total, &public_usage);
        } else {
            add_response_usage(&mut total, &Usage::default());
        }
    }
    if any_unreported_total {
        total.total_tokens = 0;
    }
    total
}

pub(crate) fn add_response_usage(total: &mut Usage, additional: &Usage) {
    let total_missing_reported_total =
        total.total_tokens == 0 && (total.prompt_tokens > 0 || total.completion_tokens > 0);
    let additional_missing_reported_total = additional.total_tokens == 0
        && (additional.prompt_tokens > 0 || additional.completion_tokens > 0);
    let complete_cost = total.cost.zip(additional.cost).map(|(a, b)| a + b);
    add_usage(total, additional);
    if total_missing_reported_total || additional_missing_reported_total {
        total.total_tokens = 0;
    }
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
        let effective_coverage = if usage.has_any_tokens() {
            UsageCoverage {
                total: coverage.total && usage.total_tokens > 0,
                ..coverage
            }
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
        } else if !usage.has_any_tokens() {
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
            && !usage.has_any_tokens()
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

fn percent_decode_ascii_key(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        let decoded_byte =
            if bytes[idx] == b'%' && idx + 2 < bytes.len() && raw.is_char_boundary(idx + 3) {
                u8::from_str_radix(&raw[idx + 1..idx + 3], 16).ok()
            } else {
                None
            };
        if let Some(hi_lo) = decoded_byte {
            out.push(hi_lo);
            idx += 3;
            continue;
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn normalize_secret_key_name(raw_name: &str) -> String {
    let decoded = percent_decode_ascii_key(raw_name);
    let trimmed = decoded
        .trim()
        .trim_start_matches('-')
        .trim_matches(|c: char| matches!(c, '"' | '\''));
    trimmed
        .chars()
        .map(|c| {
            if c == '-' || c == '.' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

fn is_sensitive_param_or_flag_name(raw_name: &str) -> bool {
    crate::safety::redact::classify_sensitive_key_kind(raw_name, true).is_some()
}

fn is_sensitive_json_field_name(raw_name: &str) -> bool {
    crate::safety::redact::classify_sensitive_key_kind(raw_name, false).is_some()
}

fn is_non_secret_standard_header(raw_name: &str) -> bool {
    matches!(
        normalize_secret_key_name(raw_name).as_str(),
        "content_type"
            | "content_length"
            | "content_encoding"
            | "accept"
            | "accept_encoding"
            | "accept_language"
            | "user_agent"
            | "cache_control"
            | "connection"
            | "host"
            | "origin"
            | "referer"
    )
}

fn is_non_secret_standard_env_var(raw_name: &str) -> bool {
    matches!(
        raw_name.trim().to_ascii_uppercase().as_str(),
        "PATH"
            | "HOME"
            | "USER"
            | "SHELL"
            | "TERM"
            | "LANG"
            | "LC_ALL"
            | "RUST_LOG"
            | "RUST_BACKTRACE"
            | "CARGO_HOME"
            | "CARGO_TARGET_DIR"
            | "RUSTUP_HOME"
            | "NODE_ENV"
            | "NODE_PATH"
            | "PYTHONPATH"
            | "TMPDIR"
    )
}

fn scrub_query_like_segment(segment: &str) -> String {
    segment
        .split('&')
        .map(|pair| {
            if let Some((k, v)) = pair.split_once('=') {
                if is_sensitive_param_or_flag_name(k) && !v.is_empty() && !v.contains("[REDACTED]")
                {
                    format!("{k}=[REDACTED]")
                } else {
                    pair.to_string()
                }
            } else {
                pair.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Scrub embedded `user[:pass]@` userinfo and sensitive query/fragment parameters
/// (`?api_key=...&token=...&key=...`) from an endpoint or transport URL before logging.
pub fn scrub_endpoint_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim();
    let Some(scheme_sep) = trimmed.find("://") else {
        let (before_frag, frag_opt) = match trimmed.split_once('#') {
            Some((b, f)) => (b, Some(f)),
            None => (trimmed, None),
        };
        let (path_or_host, query_opt) = match before_frag.split_once('?') {
            Some((ap, q)) => (ap, Some(q)),
            None => (before_frag, None),
        };
        let clean_base = if let Some((_, rest)) = path_or_host.rsplit_once('@') {
            format!("[REDACTED]@{rest}")
        } else {
            path_or_host.to_string()
        };
        let mut out = clean_base;
        if let Some(q) = query_opt {
            out.push('?');
            out.push_str(&scrub_query_like_segment(q));
        }
        if let Some(f) = frag_opt {
            out.push('#');
            if f.contains('=') {
                out.push_str(&scrub_query_like_segment(f));
            } else {
                out.push_str(f);
            }
        }
        return out;
    };
    let scheme = &trimmed[..scheme_sep];
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return trimmed.to_string();
    }
    let after_scheme = &trimmed[scheme_sep + 3..];
    let (before_frag, frag_opt) = match after_scheme.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (after_scheme, None),
    };
    let (authority_and_path, query_opt) = match before_frag.split_once('?') {
        Some((ap, q)) => (ap, Some(q)),
        None => (before_frag, None),
    };
    let slash_idx = authority_and_path
        .find('/')
        .unwrap_or(authority_and_path.len());
    let authority = &authority_and_path[..slash_idx];
    let path = &authority_and_path[slash_idx..];

    let clean_authority = if let Some((_, host_port)) = authority.rsplit_once('@') {
        format!("[REDACTED]@{host_port}")
    } else {
        authority.to_string()
    };

    let mut out = format!("{scheme}://{clean_authority}{path}");
    if let Some(q) = query_opt {
        out.push('?');
        out.push_str(&scrub_query_like_segment(q));
    }
    if let Some(f) = frag_opt {
        out.push('#');
        if f.contains('=') {
            out.push_str(&scrub_query_like_segment(f));
        } else {
            out.push_str(f);
        }
    }
    out
}

fn looks_like_http_basic_credential_token(tok: &str) -> bool {
    use base64::Engine as _;

    if tok.len() < 4 || tok.contains("REDACTED") {
        return false;
    }
    for engine in [
        &base64::engine::general_purpose::STANDARD,
        &base64::engine::general_purpose::STANDARD_NO_PAD,
        &base64::engine::general_purpose::URL_SAFE,
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        if engine
            .decode(tok)
            .is_ok_and(|decoded| decoded.contains(&b':'))
        {
            return true;
        }
    }
    tok.len() >= 8
        && !tok.chars().all(|c| c.is_ascii_alphabetic())
        && tok
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '+' | '/' | '=' | '_' | '-'))
}

fn scrub_inline_secrets_for_preview(input: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;

    static PEM_PRIVATE_KEY_RE: OnceLock<Regex> = OnceLock::new();
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    static QUERY_PARAM_RE: OnceLock<Regex> = OnceLock::new();
    static ACCESS_SET_JSON_RE: OnceLock<Regex> = OnceLock::new();
    static JSON_KV_RE: OnceLock<Regex> = OnceLock::new();
    static CLI_EQ_RE: OnceLock<Regex> = OnceLock::new();
    static CLI_SPACED_RE: OnceLock<Regex> = OnceLock::new();
    static HEADER_RE: OnceLock<Regex> = OnceLock::new();
    static COOKIE_HEADER_RE: OnceLock<Regex> = OnceLock::new();
    static BEARER_RE: OnceLock<Regex> = OnceLock::new();
    static BASIC_RE: OnceLock<Regex> = OnceLock::new();
    static PREFIXED_TOKEN_RE: OnceLock<Regex> = OnceLock::new();

    let pem_re = PEM_PRIVATE_KEY_RE.get_or_init(|| {
        Regex::new(
            r#"-----BEGIN [A-Z0-9 _-]*(?:PRIVATE KEY(?: BLOCK)?|AGE-SECRET-KEY|SECRET KEY(?: BLOCK)?)[A-Z0-9 _-]*-----[\s\S]*?(?:-----END [A-Z0-9 _-]+-----|\z)"#,
        )
        .expect("pem private key regex")
    });
    let mut cur = pem_re.replace_all(input, "[REDACTED]").into_owned();

    let url_re = URL_RE.get_or_init(|| {
        Regex::new(r#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>\\)\]}]+"#).expect("url regex")
    });
    cur = url_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            scrub_endpoint_url(&caps[0])
        })
        .into_owned();

    let query_param_re = QUERY_PARAM_RE.get_or_init(|| {
        Regex::new(r#"([?&#]([A-Za-z0-9_.-]+)=)([^&#\s"'<>\\)\]}]+)"#).expect("query param regex")
    });
    cur = query_param_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if !is_sensitive_param_or_flag_name(&caps[2]) || caps[3].contains("[REDACTED]") {
                caps[0].to_string()
            } else {
                format!("{}[REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let access_set_re = ACCESS_SET_JSON_RE.get_or_init(|| {
        Regex::new(r#"("access_set"\s*:\s*\{[^{}]*?"value"\s*:\s*)"(?:\\.|[^"\\])*""#)
            .expect("access_set.value regex")
    });
    cur = access_set_re
        .replace_all(&cur, r#"$1"[REDACTED]""#)
        .into_owned();

    let json_kv_re = JSON_KV_RE.get_or_init(|| {
        Regex::new(r#"("([A-Za-z0-9_.-]+)"\s*:\s*)"(?:\\.|[^"\\])*""#).expect("json kv regex")
    });
    cur = json_kv_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if is_sensitive_json_field_name(&caps[2]) {
                format!("{}\"[REDACTED]\"", &caps[1])
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    let cli_eq_re = CLI_EQ_RE.get_or_init(|| {
        Regex::new(r#"(--?([A-Za-z0-9][A-Za-z0-9_.-]*)\s*[=:]\s*)("[^"]*"|'[^']*'|[^\s"',;)}\]]+)"#)
            .expect("cli eq regex")
    });
    cur = cli_eq_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if !is_sensitive_param_or_flag_name(&caps[2]) || caps[3].contains("[REDACTED]") {
                caps[0].to_string()
            } else {
                format!("{}[REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let cli_spaced_re = CLI_SPACED_RE.get_or_init(|| {
        Regex::new(
            r#"(--([A-Za-z0-9][A-Za-z0-9_.-]*)\s+)("[^"]*"|'[^']*'|[^\s"',;)}\]-][^\s"',;)}\]]*)"#,
        )
        .expect("cli spaced regex")
    });
    cur = cli_spaced_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if !is_sensitive_param_or_flag_name(&caps[2]) || caps[3].contains("[REDACTED]") {
                caps[0].to_string()
            } else {
                format!("{}[REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let header_re = HEADER_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b((?:Authorization|Proxy-Authorization|X-API-Key|X-Auth-Token|X-Selfware-Session)\s*[:=]\s*(?:Bearer\s+|Basic\s+|Token\s+)?)([^\s"',;}\]]+)"#,
        )
        .expect("header regex")
    });
    cur = header_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if caps[2].contains("[REDACTED]") {
                caps[0].to_string()
            } else {
                format!("{}[REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let cookie_header_re = COOKIE_HEADER_RE.get_or_init(|| {
        Regex::new(r#"(?i)\b((?:Set-Cookie|Cookie)\s*:\s*)([^\r\n"'}\]]+)"#)
            .expect("cookie header regex")
    });
    cur = cookie_header_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            if caps[2].trim() == "[REDACTED]" {
                caps[0].to_string()
            } else {
                format!("{}[REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let bearer_re = BEARER_RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(Bearer)\s+([A-Za-z0-9._~+/=-]{3,})"#).expect("bearer regex")
    });
    cur = bearer_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            let tok = &caps[2];
            if tok.contains("REDACTED")
                || matches!(
                    tok.to_ascii_lowercase().as_str(),
                    "token" | "tokens" | "auth" | "authentication" | "header" | "scheme"
                )
            {
                caps[0].to_string()
            } else {
                format!("{} [REDACTED]", &caps[1])
            }
        })
        .into_owned();

    let basic_re = BASIC_RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(Basic)\s+([A-Za-z0-9+/=_-]{4,})"#).expect("basic auth regex")
    });
    cur = basic_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            let tok = &caps[2];
            if looks_like_http_basic_credential_token(tok) {
                format!("{} [REDACTED]", &caps[1])
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    let prefixed_re = PREFIXED_TOKEN_RE.get_or_init(|| {
        Regex::new(
            r#"(?:^|[^A-Za-z0-9_])(sk-[A-Za-z0-9_-]{6,}|gh[pousr]_[A-Za-z0-9_]{6,}|github_pat_[A-Za-z0-9_]{6,}|glpat-[A-Za-z0-9_-]{6,}|hf_(?:[A-Za-z0-9]{9,}|[A-Za-z0-9]*[0-9A-Z][A-Za-z0-9_-]{5,}|[A-Za-z0-9_-]{14,})|xox[baprs]-[A-Za-z0-9-]{6,}|AKIA[A-Z0-9]{12,})"#,
        )
        .expect("prefixed token regex")
    });
    cur = prefixed_re
        .replace_all(&cur, |caps: &regex::Captures<'_>| {
            let full = &caps[0];
            let tok = &caps[1];
            let prefix_len = full.len() - tok.len();
            format!("{}[REDACTED]", &full[..prefix_len])
        })
        .into_owned();

    crate::observability::telemetry::redact_secrets(&cur)
}

fn redact_json_array_elements(arr: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut out = Vec::with_capacity(arr.len());
    let mut idx = 0usize;
    while idx < arr.len() {
        let pair_opt = arr[idx]
            .as_str()
            .zip(arr.get(idx + 1).and_then(|v| v.as_str()));
        if let Some((s, next_str)) = pair_opt {
            let trimmed = s.trim();
            if !next_str.trim_start().starts_with('-')
                && trimmed.starts_with('-')
                && !trimmed.contains('=')
                && !trimmed.contains(':')
            {
                let is_basic_user_flag = matches!(trimmed, "-u" | "-U")
                    || matches!(
                        trimmed.to_ascii_lowercase().as_str(),
                        "--user" | "--proxy-user"
                    );
                let is_header_flag = trimmed == "-H" || trimmed.eq_ignore_ascii_case("--header");
                if is_basic_user_flag {
                    out.push(serde_json::Value::String(scrub_inline_secrets_for_preview(
                        s,
                    )));
                    if next_str.contains(':') {
                        out.push(serde_json::Value::String("[REDACTED]".to_string()));
                    } else {
                        out.push(serde_json::Value::String(scrub_inline_secrets_for_preview(
                            next_str,
                        )));
                    }
                    idx += 2;
                    continue;
                }
                if is_header_flag {
                    out.push(serde_json::Value::String(scrub_inline_secrets_for_preview(
                        s,
                    )));
                    if let Some((h_name, _)) = next_str
                        .split_once(':')
                        .filter(|(h_name, _)| !is_non_secret_standard_header(h_name))
                    {
                        out.push(serde_json::Value::String(format!(
                            "{}: [REDACTED]",
                            h_name.trim()
                        )));
                        idx += 2;
                        continue;
                    }
                    out.push(serde_json::Value::String(scrub_inline_secrets_for_preview(
                        next_str,
                    )));
                    idx += 2;
                    continue;
                }
                if is_sensitive_param_or_flag_name(trimmed) {
                    out.push(serde_json::Value::String(scrub_inline_secrets_for_preview(
                        s,
                    )));
                    out.push(serde_json::Value::String("[REDACTED]".to_string()));
                    idx += 2;
                    continue;
                }
            }
        }
        out.push(redact_json_value_secrets(&arr[idx]));
        idx += 1;
    }
    out
}

/// Recursively scrub sensitive credentials, headers, env maps, `access_set.value`,
/// URL userinfo/query tokens, Bearer/Basic headers, vendor tokens (`sk-`, `ghp_`,
/// `gho_`, `github_pat_`, `hf_`, `AKIA`, `xox[baprs]-`), and PEM private keys from
/// an arbitrary [`serde_json::Value`] while preserving JSON Schema definitions (`P1.6`).
pub fn redact_json_value_secrets(value: &serde_json::Value) -> serde_json::Value {
    redact_json_value_secrets_with_scope(
        value,
        crate::safety::redact::JsonRedactionScope::RuntimeValue,
    )
}

/// Schema-scope-aware variant of [`redact_json_value_secrets`].
pub fn redact_json_value_secrets_with_scope(
    value: &serde_json::Value,
    scope: crate::safety::redact::JsonRedactionScope,
) -> serde_json::Value {
    use crate::safety::redact::{
        child_enters_json_schema_scope, is_json_schema_descriptor,
        is_json_schema_map_of_subschemas_keyword, is_json_schema_structural_unchanged_keyword,
        is_map_of_json_schemas, JsonRedactionScope,
    };
    use serde_json::{Map, Value};

    let effective_scope = match (scope, value.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(map)) if is_json_schema_descriptor(map) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    if effective_scope == JsonRedactionScope::JsonSchema {
        return match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
            Value::String(s) => Value::String(scrub_inline_secrets_for_preview(s)),
            Value::Array(arr) => Value::Array(
                arr.iter()
                    .map(|el| {
                        redact_json_value_secrets_with_scope(el, JsonRedactionScope::JsonSchema)
                    })
                    .collect(),
            ),
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    if is_json_schema_structural_unchanged_keyword(k) {
                        out.insert(k.clone(), v.clone());
                    } else if is_json_schema_map_of_subschemas_keyword(k) {
                        if let Value::Object(sub_map) = v {
                            let mut sub_out = Map::with_capacity(sub_map.len());
                            for (sub_k, sub_v) in sub_map {
                                sub_out.insert(
                                    sub_k.clone(),
                                    redact_json_value_secrets_with_scope(
                                        sub_v,
                                        JsonRedactionScope::JsonSchema,
                                    ),
                                );
                            }
                            out.insert(k.clone(), Value::Object(sub_out));
                        } else {
                            out.insert(
                                k.clone(),
                                redact_json_value_secrets_with_scope(
                                    v,
                                    JsonRedactionScope::JsonSchema,
                                ),
                            );
                        }
                    } else if k == "dependencies" {
                        if let Value::Object(dep_map) = v {
                            let mut dep_out = Map::with_capacity(dep_map.len());
                            for (dep_k, dep_v) in dep_map {
                                let scrubbed_dep = if dep_v.is_object() {
                                    redact_json_value_secrets_with_scope(
                                        dep_v,
                                        JsonRedactionScope::JsonSchema,
                                    )
                                } else {
                                    dep_v.clone()
                                };
                                dep_out.insert(dep_k.clone(), scrubbed_dep);
                            }
                            out.insert(k.clone(), Value::Object(dep_out));
                        } else {
                            out.insert(k.clone(), v.clone());
                        }
                    } else {
                        out.insert(
                            k.clone(),
                            redact_json_value_secrets_with_scope(v, JsonRedactionScope::JsonSchema),
                        );
                    }
                }
                Value::Object(out)
            }
        };
    }

    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
        Value::String(s) => Value::String(scrub_inline_secrets_for_preview(s)),
        Value::Array(arr) => Value::Array(redact_json_array_elements(arr)),
        Value::Object(map) => {
            let parent_is_access_set_fn = map
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| normalize_secret_key_name(n) == "access_set");
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if child_enters_json_schema_scope(map, k, v) {
                    out.insert(
                        k.clone(),
                        redact_json_value_secrets_with_scope(v, JsonRedactionScope::JsonSchema),
                    );
                    continue;
                }
                if matches!(k.as_str(), "$defs" | "definitions") && is_map_of_json_schemas(v) {
                    if let Value::Object(defs_map) = v {
                        let mut defs_out = Map::with_capacity(defs_map.len());
                        for (dk, dv) in defs_map {
                            defs_out.insert(
                                dk.clone(),
                                redact_json_value_secrets_with_scope(
                                    dv,
                                    JsonRedactionScope::JsonSchema,
                                ),
                            );
                        }
                        out.insert(k.clone(), Value::Object(defs_out));
                        continue;
                    }
                }

                let norm = normalize_secret_key_name(k);
                if norm == "arguments" {
                    let scrubbed_args = match v {
                        Value::String(s) => {
                            let trimmed = s.trim_start();
                            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                                if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                                    let mut adjusted = parsed.clone();
                                    if parent_is_access_set_fn {
                                        if let Some(v_field) = adjusted
                                            .as_object_mut()
                                            .and_then(|m| m.get_mut("value"))
                                        {
                                            if !v_field.is_null() {
                                                *v_field = Value::String("[REDACTED]".to_string());
                                            }
                                        }
                                    }
                                    let scrubbed_parsed = redact_json_value_secrets_with_scope(
                                        &adjusted,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                    if scrubbed_parsed != parsed {
                                        Value::String(
                                            serde_json::to_string(&scrubbed_parsed).unwrap_or_else(
                                                |_| scrub_inline_secrets_for_preview(s),
                                            ),
                                        )
                                    } else {
                                        Value::String(scrub_inline_secrets_for_preview(s))
                                    }
                                } else {
                                    Value::String(scrub_inline_secrets_for_preview(s))
                                }
                            } else {
                                Value::String(scrub_inline_secrets_for_preview(s))
                            }
                        }
                        Value::Object(arg_map) if parent_is_access_set_fn => {
                            let mut adjusted = arg_map.clone();
                            if let Some(v_field) = adjusted.get_mut("value") {
                                if !v_field.is_null() {
                                    *v_field = Value::String("[REDACTED]".to_string());
                                }
                            }
                            redact_json_value_secrets_with_scope(
                                &Value::Object(adjusted),
                                JsonRedactionScope::RuntimeValue,
                            )
                        }
                        other => redact_json_value_secrets_with_scope(
                            other,
                            JsonRedactionScope::RuntimeValue,
                        ),
                    };
                    out.insert(k.clone(), scrubbed_args);
                    continue;
                }

                if norm == "access_set" {
                    let scrubbed_access = match v {
                        Value::Object(inner) => {
                            let mut inner_out = Map::with_capacity(inner.len());
                            for (ik, iv) in inner {
                                if normalize_secret_key_name(ik) == "value" && !iv.is_null() {
                                    inner_out.insert(
                                        ik.clone(),
                                        Value::String("[REDACTED]".to_string()),
                                    );
                                } else {
                                    inner_out.insert(ik.clone(), redact_json_value_secrets(iv));
                                }
                            }
                            Value::Object(inner_out)
                        }
                        Value::Array(items) => Value::Array(
                            items
                                .iter()
                                .map(|item| match item {
                                    Value::Object(inner) => {
                                        let mut inner_out = Map::with_capacity(inner.len());
                                        for (ik, iv) in inner {
                                            if normalize_secret_key_name(ik) == "value"
                                                && !iv.is_null()
                                            {
                                                inner_out.insert(
                                                    ik.clone(),
                                                    Value::String("[REDACTED]".to_string()),
                                                );
                                            } else {
                                                inner_out.insert(
                                                    ik.clone(),
                                                    redact_json_value_secrets(iv),
                                                );
                                            }
                                        }
                                        Value::Object(inner_out)
                                    }
                                    other => redact_json_value_secrets(other),
                                })
                                .collect(),
                        ),
                        other if !other.is_null() => Value::String("[REDACTED]".to_string()),
                        other => other.clone(),
                    };
                    out.insert(k.clone(), scrubbed_access);
                    continue;
                }

                if matches!(norm.as_str(), "env" | "environment") {
                    let scrubbed_env = match v {
                        Value::Object(env_map) => {
                            let mut env_out = Map::with_capacity(env_map.len());
                            for (ek, ev) in env_map {
                                if ev.is_null() {
                                    env_out.insert(ek.clone(), Value::Null);
                                } else if is_non_secret_standard_env_var(ek) {
                                    env_out.insert(ek.clone(), redact_json_value_secrets(ev));
                                } else {
                                    env_out.insert(
                                        ek.clone(),
                                        Value::String("[REDACTED]".to_string()),
                                    );
                                }
                            }
                            Value::Object(env_out)
                        }
                        Value::Array(env_arr) => Value::Array(
                            env_arr
                                .iter()
                                .map(|item| match item {
                                    Value::String(kv) => {
                                        if let Some((ek, ev)) = kv.split_once('=') {
                                            if is_non_secret_standard_env_var(ek) {
                                                Value::String(format!(
                                                    "{ek}={}",
                                                    scrub_inline_secrets_for_preview(ev)
                                                ))
                                            } else {
                                                Value::String(format!("{ek}=[REDACTED]"))
                                            }
                                        } else {
                                            Value::String(scrub_inline_secrets_for_preview(kv))
                                        }
                                    }
                                    other => redact_json_value_secrets(other),
                                })
                                .collect(),
                        ),
                        other if !other.is_null() => Value::String("[REDACTED]".to_string()),
                        other => other.clone(),
                    };
                    out.insert(k.clone(), scrubbed_env);
                    continue;
                }

                if norm == "headers" {
                    let scrubbed_headers = match v {
                        Value::Object(hdr_map) => {
                            let mut hdr_out = Map::with_capacity(hdr_map.len());
                            for (hk, hv) in hdr_map {
                                if hv.is_null() {
                                    hdr_out.insert(hk.clone(), Value::Null);
                                } else if is_non_secret_standard_header(hk) {
                                    hdr_out.insert(hk.clone(), redact_json_value_secrets(hv));
                                } else {
                                    hdr_out.insert(
                                        hk.clone(),
                                        Value::String("[REDACTED]".to_string()),
                                    );
                                }
                            }
                            Value::Object(hdr_out)
                        }
                        Value::Array(hdr_arr) => Value::Array(
                            hdr_arr
                                .iter()
                                .map(|item| match item {
                                    Value::String(line) => {
                                        if let Some((hk, hv)) = line.split_once(':') {
                                            if is_non_secret_standard_header(hk) {
                                                Value::String(format!(
                                                    "{}: {}",
                                                    hk.trim(),
                                                    scrub_inline_secrets_for_preview(hv.trim())
                                                ))
                                            } else {
                                                Value::String(format!("{}: [REDACTED]", hk.trim()))
                                            }
                                        } else {
                                            Value::String(scrub_inline_secrets_for_preview(line))
                                        }
                                    }
                                    other => redact_json_value_secrets(other),
                                })
                                .collect(),
                        ),
                        other if !other.is_null() => Value::String("[REDACTED]".to_string()),
                        other => other.clone(),
                    };
                    out.insert(k.clone(), scrubbed_headers);
                    continue;
                }

                if is_sensitive_json_field_name(k) {
                    match v {
                        Value::Null | Value::Bool(_) => {
                            out.insert(k.clone(), v.clone());
                        }
                        _ => {
                            out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                        }
                    }
                    continue;
                }

                out.insert(k.clone(), redact_json_value_secrets(v));
            }
            Value::Object(out)
        }
    }
}

/// Redact secrets, URL credentials (`user:pass@`), sensitive query parameters
/// (`?api_key=...&token=...&key=...`), CLI credential flags (`--token=...`), and
/// control characters, then truncate on a valid UTF-8 character boundary to
/// `max_chars` characters with `…[truncated]`.
pub fn redact_and_bound_preview(s: &str, max_chars: usize) -> String {
    if s.is_empty() {
        return String::new();
    }
    if max_chars == 0 {
        return "…[truncated]".to_string();
    }

    let scan_cap_chars = max_chars.saturating_add(4096).max(4096);
    let (scan_slice, pre_truncated) = match s.char_indices().nth(scan_cap_chars) {
        Some((byte_idx, _)) => (&s[..byte_idx], true),
        None => (s, false),
    };

    let redacted_raw = scrub_inline_secrets_for_preview(scan_slice);
    let sanitized = crate::observability::telemetry::sanitize_for_log(&redacted_raw);

    match sanitized.char_indices().nth(max_chars) {
        Some((mut cut_byte, _)) => {
            // Avoid slicing an inline `[REDACTED]` marker in half at the truncation boundary.
            let mut win_start = cut_byte.saturating_sub(9);
            while win_start > 0 && !sanitized.is_char_boundary(win_start) {
                win_start -= 1;
            }
            let mut win_end = (cut_byte + 9).min(sanitized.len());
            while win_end < sanitized.len() && !sanitized.is_char_boundary(win_end) {
                win_end += 1;
            }
            if let Some(rel) = sanitized[win_start..win_end].find("[REDACTED]") {
                let marker_start = win_start + rel;
                let marker_end = marker_start + "[REDACTED]".len();
                if marker_start < cut_byte && cut_byte < marker_end {
                    cut_byte = marker_end;
                }
            }
            format!("{}…[truncated]", &sanitized[..cut_byte])
        }
        None if pre_truncated => format!("{sanitized}…[truncated]"),
        None => sanitized,
    }
}

/// Redact every element of a spawned command's argument list (both `--flag=secret`
/// and split `["--token", "secret"]`, `["-H", "Authorization: Bearer ..."]`,
/// `["-u", "user:pass"]`, URLs with userinfo/query keys, and inline tokens),
/// bounding each argument preview for safe logging and error diagnostics.
pub fn redact_command_args_for_log(args: &[String]) -> Vec<String> {
    const ARG_MAX_CHARS: usize = 200;
    let mut out = Vec::with_capacity(args.len());
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = &args[idx];
        let trimmed = arg.trim();

        // Check standalone flag followed by its non-flag value in `args[idx + 1]`.
        if trimmed.starts_with('-')
            && !trimmed.contains('=')
            && !trimmed.contains(':')
            && idx + 1 < args.len()
            && !args[idx + 1].trim_start().starts_with('-')
        {
            let next = &args[idx + 1];
            let is_basic_user_flag = matches!(trimmed, "-u" | "-U")
                || matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "--user" | "--proxy-user"
                );
            let is_header_flag = trimmed == "-H" || trimmed.eq_ignore_ascii_case("--header");
            if is_basic_user_flag {
                out.push(redact_and_bound_preview(arg, ARG_MAX_CHARS));
                if next.contains(':') {
                    out.push("[REDACTED]".to_string());
                } else {
                    out.push(redact_and_bound_preview(next, ARG_MAX_CHARS));
                }
                idx += 2;
                continue;
            }
            if is_header_flag {
                out.push(redact_and_bound_preview(arg, ARG_MAX_CHARS));
                if let Some((h_name, _)) = next.split_once(':') {
                    if !is_non_secret_standard_header(h_name) {
                        out.push(format!("{}: [REDACTED]", h_name.trim()));
                        idx += 2;
                        continue;
                    }
                }
                out.push(redact_and_bound_preview(next, ARG_MAX_CHARS));
                idx += 2;
                continue;
            }
            if is_sensitive_param_or_flag_name(trimmed) {
                out.push(redact_and_bound_preview(arg, ARG_MAX_CHARS));
                out.push("[REDACTED]".to_string());
                idx += 2;
                continue;
            }
        }

        out.push(redact_and_bound_preview(arg, ARG_MAX_CHARS));
        idx += 1;
    }
    out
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

        let zero_total_json = serde_json::json!({
            "prompt_tokens": 30,
            "completion_tokens": 20,
            "total_tokens": 0
        });
        assert_eq!(
            UsageCoverage::from_json(&zero_total_json),
            UsageCoverage {
                prompt: true,
                completion: true,
                total: false,
            },
            "explicit total_tokens: 0 on wire must not claim total coverage"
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

    #[test]
    fn explicit_zero_total_with_nonzero_components_leaves_total_coverage_false() {
        let ledger = UsageLedger::default();
        let attempt = ledger.begin("m");
        let receipt = attempt.receipt();
        let recorded = attempt.record_json(
            r#"{"usage":{"prompt_tokens":30,"completion_tokens":20,"total_tokens":0}}"#,
        );
        assert!(recorded.is_some());
        attempt.complete();

        let snap = &ledger.attempts()[0];
        assert_eq!(
            snap.reported_fields,
            UsageCoverage {
                prompt: true,
                completion: true,
                total: false,
            }
        );
        assert_eq!(snap.raw_usage.as_ref().unwrap().total_tokens, 0);
        // Budget ledger still charges derived 50 toward caps while total coverage stays false.
        assert_eq!(snap.usage.as_ref().unwrap().total_tokens, 50);
        assert_eq!(ledger.budget_charged_tokens(), 50);
        // Public wire usage leaves total_tokens at 0 so Usage::is_reconciled() stays false.
        let public_usage = aggregate_receipts(&[receipt]);
        assert_eq!(public_usage.prompt_tokens, 30);
        assert_eq!(public_usage.completion_tokens, 20);
        assert_eq!(public_usage.total_tokens, 0);
        assert!(!public_usage.is_reconciled());
    }

    #[test]
    fn missing_or_unreported_total_tokens_marks_attempt_and_ledger_usage_incomplete() {
        // 1. Omitted `total_tokens` with non-zero `prompt_tokens` + `completion_tokens`
        //    must NEVER be marked `usage_complete`, even though `attempt.usage` derives
        //    `prompt + completion` for budget enforcement.
        let ledger = UsageLedger::default();
        let attempt = ledger.begin("deepseek/deepseek-v4.1-flash");
        let receipt = attempt.receipt();
        attempt
            .record_json(r#"{"usage":{"prompt_tokens":120,"completion_tokens":30}}"#)
            .expect("record partial usage without total_tokens");
        attempt.complete();

        let snap = &ledger.attempts()[0];
        assert!(snap.reported_fields.prompt);
        assert!(snap.reported_fields.completion);
        assert!(!snap.reported_fields.total);
        assert_eq!(snap.usage.as_ref().unwrap().total_tokens, 150);
        assert!(
            !snap.usage_complete(),
            "missing provider total_tokens must mark UsageAttempt::usage_complete() false"
        );
        assert_eq!(ledger.usage_status(), (false, 1));
        assert!(!ledger.usage_complete());

        let public_wire = aggregate_receipts(&[receipt]);
        assert_eq!(public_wire.prompt_tokens, 120);
        assert_eq!(public_wire.completion_tokens, 30);
        assert_eq!(
            public_wire.total_tokens, 0,
            "aggregate_receipts must never fabricate a provider-reported total_tokens from prompt + completion"
        );

        // 2. Under-reported `total_tokens < prompt_tokens + completion_tokens` is also incomplete.
        let under_ledger = UsageLedger::default();
        let under_attempt = under_ledger.begin("deepseek/deepseek-v4.1-flash");
        under_attempt
            .record_json(
                r#"{"usage":{"prompt_tokens":120,"completion_tokens":30,"total_tokens":100}}"#,
            )
            .expect("record unreconciled usage");
        under_attempt.complete();
        assert!(!under_ledger.attempts()[0].usage_complete());
        assert_eq!(under_ledger.usage_status(), (false, 1));

        // 3. Complete reconciled provider usage (`120 + 30 = 150`) is marked complete,
        //    unless unattributed/restored floor tokens are seeded.
        let complete_ledger = UsageLedger::default();
        let ok_attempt = complete_ledger.begin("deepseek/deepseek-v4.1-flash");
        ok_attempt
            .record_json(
                r#"{"usage":{"prompt_tokens":120,"completion_tokens":30,"total_tokens":150}}"#,
            )
            .expect("record complete usage");
        ok_attempt.complete();
        assert!(complete_ledger.attempts()[0].usage_complete());
        assert_eq!(complete_ledger.usage_status(), (true, 0));
        assert!(complete_ledger.usage_complete());

        complete_ledger.ensure_budget_floor(500, 0.0);
        assert!(
            !complete_ledger.usage_complete(),
            "unattributed budget floor must mark ledger token usage incomplete"
        );
    }

    #[test]
    fn redact_and_bound_preview_scrubs_secrets_urls_flags_and_bounds_on_utf8_boundaries() {
        let payload = concat!(
            "auth=Bearer tok_secret_98765 ",
            "openai=sk-proj-1234567890abcdef ",
            "gh=ghp_1234567890abcdef1234 ",
            "url=https://user:secret@host.example/v1?api_key=xyz&token=abc&model=qwen ",
            "cli=--token=secret123 --api-key supersecret456 ",
            "こんにちは🔥",
        );
        let full = redact_and_bound_preview(payload, 500);
        for leaked in [
            "tok_secret_98765",
            "1234567890abcdef",
            "user:secret",
            "secret@",
            "api_key=xyz",
            "token=abc",
            "secret123",
            "supersecret456",
        ] {
            assert!(
                !full.contains(leaked),
                "expected `{leaked}` to be redacted, got: {full}"
            );
        }
        assert!(full.contains("host.example/v1"), "{full}");
        assert!(full.contains("model=qwen"), "{full}");
        assert!(full.contains("[REDACTED]"), "{full}");
        assert!(!full.ends_with("…[truncated]"), "{full}");

        // Multi-byte UTF-8 boundary truncation must never panic and must end with `…[truncated]`.
        let utf8_long = format!("prefix {} sk-secret1234567890", "🔥こんにちは".repeat(40));
        let bounded = redact_and_bound_preview(&utf8_long, 32);
        assert!(bounded.ends_with("…[truncated]"), "{bounded}");
        assert!(!bounded.contains("secret1234567890"), "{bounded}");

        let argv = vec![
            "--token=secret123".to_string(),
            "--api-key".to_string(),
            "sk-live-secret999".to_string(),
            "https://user:secret@host/v1?api_key=xyz".to_string(),
            "-H".to_string(),
            "Authorization: Bearer topsecretbearer".to_string(),
        ];
        let scrubbed_argv = redact_command_args_for_log(&argv);
        let joined = format!("{scrubbed_argv:?}");
        for leaked in [
            "secret123",
            "secret999",
            "user:secret",
            "api_key=xyz",
            "topsecretbearer",
        ] {
            assert!(!joined.contains(leaked), "leaked `{leaked}` in {joined}");
        }
        assert!(joined.contains("[REDACTED]"), "{joined}");
    }

    #[test]
    fn redact_json_value_secrets_and_extended_patterns_cover_all_credential_shapes() {
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAA=\n-----END OPENSSH PRIVATE KEY-----";
        let val = serde_json::json!({
            "api_key": "raw_api_key_secret",
            "token": "raw_token_secret",
            "secret": "raw_secret_val",
            "password": "raw_password_val",
            "authorization": "Basic dXNlcjpzZWNyZXRwYXNz",
            "cookie": "sid=cookie_secret_123",
            "set-cookie": "session=set_cookie_secret_456; HttpOnly",
            "access_set": {
                "target": "vault",
                "value": "access_set_super_secret_789"
            },
            "env": {
                "RUST_LOG": "info",
                "CUSTOM_PROVIDER_SECRET": "env_secret_abc",
                "BRAVE_API": "env_secret_def"
            },
            "headers": {
                "Content-Type": "application/json",
                "X-Custom-Auth": "custom_hdr_secret",
                "Authorization": "Bearer bearer_hdr_secret"
            },
            "args": ["--client-secret", "split_client_secret_99", "-H", "X-Token: hdr_arg_secret"],
            "key": "Enter",
            "inline": format!(
                "url=https://admin:pass123@api.local:8443/v1?apikey=qk1&x-api-key=qk2&sig=qk3&client_secret=qk4&bearer=qk5 \
                 hf=hf_AbCdEfGhIjKlMnOpQr12345 pat=github_pat_11ABCDEF0123456789_secret \
                 gho=gho_1234567890abcdef aws=AKIAIOSFODNN7EXAMPLE \
                 slack=xoxb-1234567890-abcdef basic=Basic dXNlcjpwYXNzMTIz \
                 pem={pem}"
            )
        });

        let redacted = redact_json_value_secrets(&val);
        assert_eq!(redacted["key"], "Enter", "UI keyboard key must stay intact");
        assert_eq!(redacted["env"]["RUST_LOG"], "info");
        assert_eq!(redacted["headers"]["Content-Type"], "application/json");
        assert_eq!(redacted["access_set"]["target"], "vault");
        assert_eq!(redacted["access_set"]["value"], "[REDACTED]");

        let serialized = redacted.to_string();
        for leaked in [
            "raw_api_key_secret",
            "raw_token_secret",
            "raw_secret_val",
            "raw_password_val",
            "dXNlcjpzZWNyZXRwYXNz",
            "cookie_secret_123",
            "set_cookie_secret_456",
            "access_set_super_secret_789",
            "env_secret_abc",
            "env_secret_def",
            "custom_hdr_secret",
            "bearer_hdr_secret",
            "split_client_secret_99",
            "hdr_arg_secret",
            "admin:pass123",
            "qk1",
            "qk2",
            "qk3",
            "qk4",
            "qk5",
            "hf_AbCdEfGhIjKlMnOpQr12345",
            "github_pat_11ABCDEF0123456789_secret",
            "gho_1234567890abcdef",
            "AKIAIOSFODNN7EXAMPLE",
            "xoxb-1234567890-abcdef",
            "dXNlcjpwYXNzMTIz",
            "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAA=",
        ] {
            assert!(
                !serialized.contains(leaked),
                "expected `{leaked}` to be redacted, got: {serialized}"
            );
        }

        // Plain English "Basic validation" must not false-positive.
        let prose = redact_and_bound_preview("Basic validation passed for hf_hub", 200);
        assert_eq!(prose, "Basic validation passed for hf_hub");
    }

    #[test]
    fn adjacent_boolean_cli_flags_and_interior_quoted_pems_never_leak_secrets() {
        // 1. `["--auth", "--api-key", "evo_secret"]` (and `-u`/`-H` followed by another flag):
        //    must NOT consume `--api-key` as `--auth`'s value and skip `"evo_secret"`.
        let argv = vec![
            "--auth".to_string(),
            "--api-key".to_string(),
            "evo_secret_val_1".to_string(),
            "-u".to_string(),
            "--password".to_string(),
            "evo_secret_pw_2".to_string(),
            "-H".to_string(),
            "--token".to_string(),
            "evo_secret_tok_3".to_string(),
        ];
        let scrubbed_argv = redact_command_args_for_log(&argv);
        assert_eq!(
            scrubbed_argv,
            vec![
                "--auth",
                "--api-key",
                "[REDACTED]",
                "-u",
                "--password",
                "[REDACTED]",
                "-H",
                "--token",
                "[REDACTED]",
            ]
        );

        // 2. PEM block containing interior double quotes (e.g. `Comment: "prod"`):
        //    must match all the way through `-----END ...-----` (or `\z` when unterminated),
        //    never terminating lazily at the interior `"`.
        let quoted_pgp_pem = concat!(
            "-----BEGIN PGP PRIVATE KEY BLOCK-----\n",
            "Comment: \"prod\"\n",
            "lQdGBGZSecretPgpKeyMaterial9876543210==\n",
            "-----END PGP PRIVATE KEY BLOCK-----"
        );
        let unterm_quoted_pem = concat!(
            "-----BEGIN RSA PRIVATE KEY-----\n",
            "Proc-Type: 4,ENCRYPTED\n",
            "Comment: \"staging\"\n",
            "MIIEpAIBAAKCAQEASecretUntermKey999"
        );

        let preview = redact_and_bound_preview(&format!("before {quoted_pgp_pem} after"), 500);
        assert!(!preview.contains("prod"), "{preview}");
        assert!(!preview.contains("SecretPgpKeyMaterial"), "{preview}");
        assert!(!preview.contains("END PGP PRIVATE KEY BLOCK"), "{preview}");
        assert!(preview.contains("before [REDACTED] after"), "{preview}");

        let unterm_preview = redact_and_bound_preview(unterm_quoted_pem, 500);
        assert!(!unterm_preview.contains("staging"), "{unterm_preview}");
        assert!(
            !unterm_preview.contains("SecretUntermKey999"),
            "{unterm_preview}"
        );

        let event = serde_json::json!({
            "args": ["--auth", "--api-key", "evo_json_secret_4"],
            "note": format!("loaded key: {quoted_pgp_pem} OK"),
            "unterm": unterm_quoted_pem,
        });
        let redacted_json = redact_json_value_secrets(&event);
        assert_eq!(
            redacted_json["args"],
            serde_json::json!(["--auth", "--api-key", "[REDACTED]"])
        );
        let dumped = redacted_json.to_string();
        for secret in [
            "evo_json_secret_4",
            "SecretPgpKeyMaterial",
            "SecretUntermKey999",
            "END PGP PRIVATE KEY BLOCK",
        ] {
            assert!(!dumped.contains(secret), "leaked `{secret}` in {dumped}");
        }

        // `S-2`: `*_PASS` and `*PASSPHRASE*` across JSON fields, CLI flags, query params, and inline env!
        let s2_val = serde_json::json!({
            "db_pass": "DbPassJsonSecret1",
            "redis_pass": "RedisPassJsonSecret2",
            "smtp_pass": "SmtpPassJsonSecret3",
            "pass": "BarePassJsonSecret4",
            "ssh_passphrase": "SshPassphraseJsonSecret5",
            "pgp_passphrase": "PgpPassphraseJsonSecret6",
            "passphrase": "BarePassphraseJsonSecret7",
            "args": ["--db-pass", "CliDbPassSecret8", "--ssh-passphrase", "CliSshPassphrase9"],
            "inline": "DB_PASS=InlineDbPass10 SSH_PASSPHRASE=\"InlineSshPassphrase11\" https://api.local/v1?db_pass=QueryDbPass12&passphrase=QueryPassphrase13"
        });
        let s2_red = redact_json_value_secrets(&s2_val).to_string();
        for leak in [
            "DbPassJsonSecret1",
            "RedisPassJsonSecret2",
            "SmtpPassJsonSecret3",
            "BarePassJsonSecret4",
            "SshPassphraseJsonSecret5",
            "PgpPassphraseJsonSecret6",
            "BarePassphraseJsonSecret7",
            "CliDbPassSecret8",
            "CliSshPassphrase9",
            "InlineDbPass10",
            "InlineSshPassphrase11",
            "QueryDbPass12",
            "QueryPassphrase13",
        ] {
            assert!(
                !s2_red.contains(leak),
                "api::usage preview redactor leaked `{leak}` in: {s2_red}"
            );
        }
    }

    #[test]
    fn a_p2_19_usage_json_redactor_preserves_benign_segment_keys_and_boolean_values() {
        let doc = serde_json::json!({
            "author": "Grace Hopper",
            "tokenizer": "sentencepiece_gemma3",
            "session_id": "sess_abcdef0123456789",
            "max_tokens": 4096,
            "prompt_tokens": 1536,
            "keyboard": "en_US",
            "render_pass": true,
            "bypass": false,
            "authenticated": true,
            "auth": false,
            "cookie": true,
            "api_key": "sk_secret_live_987654321",
            "client_secret": "csec_live_123456789",
        });
        let scrubbed = redact_json_value_secrets(&doc);
        assert_eq!(scrubbed["author"], "Grace Hopper");
        assert_eq!(scrubbed["tokenizer"], "sentencepiece_gemma3");
        assert_eq!(scrubbed["session_id"], "sess_abcdef0123456789");
        assert_eq!(scrubbed["max_tokens"], 4096);
        assert_eq!(scrubbed["prompt_tokens"], 1536);
        assert_eq!(scrubbed["keyboard"], "en_US");
        assert_eq!(scrubbed["render_pass"], serde_json::Value::Bool(true));
        assert_eq!(scrubbed["bypass"], serde_json::Value::Bool(false));
        assert_eq!(scrubbed["authenticated"], serde_json::Value::Bool(true));
        assert_eq!(scrubbed["auth"], serde_json::Value::Bool(false));
        assert_eq!(scrubbed["cookie"], serde_json::Value::Bool(true));
        assert_eq!(scrubbed["api_key"], "[REDACTED]");
        assert_eq!(scrubbed["client_secret"], "[REDACTED]");

        let inline = doc.to_string();
        let preview = redact_and_bound_preview(&inline, 2000);
        assert!(preview.contains("\"author\":\"Grace Hopper\""), "{preview}");
        assert!(
            preview.contains("\"tokenizer\":\"sentencepiece_gemma3\""),
            "{preview}"
        );
        assert!(
            preview.contains("\"session_id\":\"sess_abcdef0123456789\""),
            "{preview}"
        );
        assert!(preview.contains("\"keyboard\":\"en_US\""), "{preview}");
        assert!(preview.contains("\"render_pass\":true"), "{preview}");
        assert!(!preview.contains("sk_secret_live_987654321"), "{preview}");
        assert!(!preview.contains("csec_live_123456789"), "{preview}");
    }

    #[test]
    fn p1_6_redact_json_value_secrets_preserves_openai_and_mcp_tool_schemas_byte_for_byte() {
        use crate::safety::redact::schema_types_are_replayable;
        use crate::tools::access::AccessSetTool;
        use crate::tools::http::HttpRequest;
        use crate::tools::process::ProcessStart;
        use crate::tools::shell_exec::ShellExec;
        use crate::tools::Tool;

        let access_tool = AccessSetTool::new();
        let top_api_key = concat!("sk-", "live-UsageTopApiKeySecret9988776655");
        let req = serde_json::json!({
            "model": "qwen3.5",
            "api_key": top_api_key,
            "tools": [
                {"type": "function", "function": {"name": ShellExec.name(), "description": ShellExec.description(), "parameters": ShellExec.schema()}},
                {"type": "function", "function": {"name": HttpRequest.name(), "description": HttpRequest.description(), "parameters": HttpRequest.schema()}},
                {"type": "function", "function": {"name": ProcessStart.name(), "description": ProcessStart.description(), "parameters": ProcessStart.schema()}},
                {"type": "function", "function": {"name": access_tool.name(), "description": access_tool.description(), "parameters": access_tool.schema()}}
            ],
            "messages": [
                {
                    "role": "assistant",
                    "tool_calls": [
                        {
                            "id": "c1",
                            "type": "function",
                            "function": {
                                "name": "shell_exec",
                                "arguments": "{\"command\":\"env\",\"env\":{\"AWS_SECRET_ACCESS_KEY\":\"wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\",\"CUSTOM_TENANT_VAR\":\"UsageEnvSecret123\"}}"
                            }
                        },
                        {
                            "id": "c2",
                            "type": "function",
                            "function": {
                                "name": "http_request",
                                "arguments": "{\"url\":\"https://api.local\",\"headers\":{\"Authorization\":\"Bearer UsageHeaderBearerSecret456\"}}"
                            }
                        }
                    ]
                }
            ]
        });

        let expected_tools = serde_json::to_string(&req["tools"]).unwrap();
        let scrubbed = redact_json_value_secrets(&req);

        assert_eq!(
            scrubbed["tools"][0]["function"]["parameters"]["properties"]["env"]["type"],
            "object"
        );
        assert_eq!(
            scrubbed["tools"][0]["function"]["parameters"]["properties"]["env"]
                ["additionalProperties"]["type"],
            "string"
        );
        assert_eq!(
            scrubbed["tools"][1]["function"]["parameters"]["properties"]["headers"]["type"],
            "object"
        );
        assert_eq!(
            scrubbed["tools"][1]["function"]["parameters"]["properties"]["headers"]
                ["additionalProperties"]["type"],
            "string"
        );
        assert!(schema_types_are_replayable(&scrubbed["tools"]));
        assert_eq!(
            serde_json::to_string(&scrubbed["tools"]).unwrap(),
            expected_tools
        );

        let dumped = scrubbed.to_string();
        for secret in [
            top_api_key,
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "UsageEnvSecret123",
            "UsageHeaderBearerSecret456",
        ] {
            assert!(!dumped.contains(secret), "leaked `{secret}` in {dumped}");
        }
    }
}
