//! Periodic "still waiting on the model" status for slow LLM calls.
//!
//! A single model call against a loaded endpoint can take minutes (one
//! measured call took ~287 s): the request queues and prefills with no tokens
//! yet, or the model streams a long reasoning block the user may not see. Without
//! a heartbeat the session looks hung. `LlmWaitTicker` fires every
//! `LLM_WAIT_TICK` while a call is in flight and produces a
//! [`ProgressEvent::LlmWaiting`] naming the elapsed time, the phase the call is
//! in, and how many completion tokens have arrived so far.
//!
//! It is deliberately cheap: one timer deadline per call, no background task,
//! no locking. Callers `select!` on `LlmWaitTicker::next_due` alongside the
//! chunk receiver (see `recv_or_tick`) and render the event themselves.

use super::progress::ProgressEvent;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Cadence of the waiting heartbeat.
pub(crate) const LLM_WAIT_TICK: Duration = Duration::from_secs(15);

/// Default user-visible cancel shortcut hint during bounded prefill waits (`P1.7`).
pub const DEFAULT_PREFILL_CANCEL_HINT: &str = "Ctrl-C / Esc to cancel";

/// Elapsed threshold after which periodic visible prefill progress updates include
/// explicit cancel shortcuts (`P1.7`).
pub const PREFILL_VISIBLE_HINT_THRESHOLD: Duration = Duration::from_secs(2);

/// Elapsed threshold after which long prefill waits surface selectable faster
/// model/runtime alternatives (`P1.7`).
pub const PREFILL_ALTERNATIVES_THRESHOLD: Duration = Duration::from_secs(10);

/// Maximum cancel polling interval (`25ms << 2s` hard ack ceiling, `P1.7`).
pub const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Structured per-turn / run-end LLM timing telemetry separating warm KV-prefix
/// reuse, cold prefill evaluation, time-to-first-token, and decode throughput (`P1.4`).
///
/// Never reports `total_prompt_tokens / warm_ms` as cold prefill throughput.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LlmTimingBreakdown {
    pub warm_prefix_reused_tokens: usize,
    pub cold_prefill_evaluated_tokens: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_prefill_tok_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode_tok_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_cache_eviction_reason: Option<String>,
}

impl LlmTimingBreakdown {
    /// Compute separated prefill / warm-prefix / decode metrics (`P1.4`).
    ///
    /// - `cold_prefill_tok_s` divides ONLY `cold_prefill_evaluated_tokens` (never
    ///   `total_prompt_tokens`) by `ttft_ms`, and is `None` when `cold_prefill_evaluated_tokens == 0`
    ///   (100% warm prefix hit) or `ttft_ms == 0`.
    /// - `decode_tok_s` divides `completion_tokens` strictly by `decode_elapsed_ms`
    ///   (after first token), never by `whole_call_ms`.
    pub fn compute(
        total_prompt_tokens: usize,
        cached_prompt_tokens: usize,
        completion_tokens: usize,
        ttft_ms: Option<u64>,
        decode_elapsed_ms: u64,
        prefix_cache_eviction_reason: Option<String>,
    ) -> Self {
        let warm_prefix_reused_tokens = cached_prompt_tokens.min(total_prompt_tokens);
        let cold_prefill_evaluated_tokens =
            total_prompt_tokens.saturating_sub(warm_prefix_reused_tokens);
        let cold_prefill_tok_s = match ttft_ms {
            Some(ms) if ms > 0 && cold_prefill_evaluated_tokens > 0 => {
                let secs = (ms as f64) / 1000.0;
                let rate = (cold_prefill_evaluated_tokens as f64) / secs;
                rate.is_finite().then_some((rate * 10.0).round() / 10.0)
            }
            _ => None,
        };
        let decode_tok_s = if completion_tokens > 0 && decode_elapsed_ms > 0 {
            let secs = (decode_elapsed_ms as f64) / 1000.0;
            let rate = (completion_tokens as f64) / secs;
            rate.is_finite().then_some((rate * 10.0).round() / 10.0)
        } else {
            None
        };
        Self {
            warm_prefix_reused_tokens,
            cold_prefill_evaluated_tokens,
            cold_prefill_tok_s,
            ttft_ms,
            decode_tok_s,
            prefix_cache_eviction_reason,
        }
    }
}

/// Structured prefill and first-token timing telemetry (`P1.7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefillProgressSnapshot {
    pub elapsed_ms: u64,
    pub prefill_phase: String,
    pub estimated_prompt_tokens: usize,
    pub prefix_cache_reused_tokens: usize,
    pub first_token_latency_ms: Option<u64>,
    pub decode_elapsed_ms: u64,
    pub cancel_hint: String,
    pub selectable_alternatives: Vec<String>,
}

/// Recommend selectable faster model/runtime alternatives once prefill exceeds
/// [`PREFILL_ALTERNATIVES_THRESHOLD`] (`P1.7`).
pub fn selectable_faster_alternatives(current_model: &str, elapsed: Duration) -> Vec<String> {
    if elapsed < PREFILL_ALTERNATIVES_THRESHOLD {
        return Vec::new();
    }
    let family = crate::memory::normalize_model_id(current_model);
    let mut alts = Vec::with_capacity(4);
    if family != "functiongemma" {
        alts.push("/model functiongemma (270M fast tool router)".to_string());
    }
    if !family.starts_with("lfm3") {
        alts.push("/model lfm3 (1.7B fast local coder)".to_string());
    }
    if family != "bonsai" {
        alts.push("/model bonsai (27B ternary local tier)".to_string());
    }
    if family != "inkling" {
        alts.push("/model inkling (looped MoE local tier)".to_string());
    }
    alts.push("/model <external-runtime> (faster remote/vLLM endpoint)".to_string());
    alts
}

impl PrefillProgressSnapshot {
    /// Construct a snapshot during active prefill before the first token arrives.
    pub fn new_prefill(
        elapsed: Duration,
        estimated_prompt_tokens: usize,
        prefix_cache_reused_tokens: usize,
        current_model: &str,
    ) -> Self {
        let clamped_reused = prefix_cache_reused_tokens.min(estimated_prompt_tokens);
        Self {
            elapsed_ms: elapsed.as_millis() as u64,
            prefill_phase: LlmWaitPhase::Prefill.as_str().to_string(),
            estimated_prompt_tokens,
            prefix_cache_reused_tokens: clamped_reused,
            first_token_latency_ms: None,
            decode_elapsed_ms: 0,
            cancel_hint: DEFAULT_PREFILL_CANCEL_HINT.to_string(),
            selectable_alternatives: selectable_faster_alternatives(current_model, elapsed),
        }
    }

    /// Construct a snapshot directly in the active decode/reasoning phase after TTFT.
    pub fn new_decode(
        total_elapsed: Duration,
        first_token_latency: Duration,
        estimated_prompt_tokens: usize,
        prefix_cache_reused_tokens: usize,
        phase: LlmWaitPhase,
    ) -> Self {
        let mut snap = Self::new_prefill(
            total_elapsed,
            estimated_prompt_tokens,
            prefix_cache_reused_tokens,
            "",
        );
        snap.update_decode(
            total_elapsed,
            Some(first_token_latency),
            prefix_cache_reused_tokens,
            phase,
        );
        snap
    }

    /// Advance the snapshot once first token or decode progress has been observed.
    pub fn update_decode(
        &mut self,
        total_elapsed: Duration,
        first_token_latency: Option<Duration>,
        prefix_cache_reused_tokens: usize,
        phase: LlmWaitPhase,
    ) {
        let total_ms = total_elapsed.as_millis() as u64;
        self.elapsed_ms = total_ms;
        self.prefill_phase = phase.label();
        if self.estimated_prompt_tokens > 0 {
            self.prefix_cache_reused_tokens =
                prefix_cache_reused_tokens.min(self.estimated_prompt_tokens);
        } else {
            self.prefix_cache_reused_tokens = prefix_cache_reused_tokens;
        }
        if let Some(ttft) = first_token_latency {
            let ttft_ms = ttft.as_millis() as u64;
            self.first_token_latency_ms = Some(ttft_ms);
            self.decode_elapsed_ms = total_ms.saturating_sub(ttft_ms);
            // Once tokens are actively decoding, prefill stall alternatives no longer apply.
            self.selectable_alternatives.clear();
        }
    }

    /// Render a concise, user-visible prefill status line showing elapsed time,
    /// prompt vs. prefix-cache token breakdown, cancel shortcut, and faster
    /// selectable `/model` alternatives when prefill exceeds threshold (`P1.7`).
    pub fn format_visible_status(&self, include_elapsed: bool) -> String {
        let mut parts = Vec::with_capacity(6);
        let is_prefill = self.prefill_phase == LlmWaitPhase::Prefill.as_str();
        let phase_title = if is_prefill {
            "Prefill"
        } else if self.prefill_phase == LlmWaitPhase::Reasoning.as_str() {
            "Reasoning"
        } else {
            "Decode"
        };
        parts.push(phase_title.to_string());
        if self.estimated_prompt_tokens > 0 {
            let prompt_compact = crate::output::live::compact_count(self.estimated_prompt_tokens);
            let cached_compact =
                crate::output::live::compact_count(self.prefix_cache_reused_tokens);
            let uncached = self
                .estimated_prompt_tokens
                .saturating_sub(self.prefix_cache_reused_tokens);
            let uncached_compact = crate::output::live::compact_count(uncached);
            parts.push(format!(
                "~{prompt_compact} prompt ({cached_compact} warm prefix-cached, ~{uncached_compact} cold prefill)"
            ));
        }
        if let Some(ttft_ms) = self.first_token_latency_ms {
            parts.push(format!(
                "TTFT {}ms · decode {}ms",
                ttft_ms, self.decode_elapsed_ms
            ));
        }
        if include_elapsed {
            parts.push(format!("{}s", self.elapsed_ms / 1000));
        }
        if !self.cancel_hint.is_empty() {
            parts.push(self.cancel_hint.clone());
        }
        if !self.selectable_alternatives.is_empty() {
            parts.push(format!(
                "faster: {}",
                self.selectable_alternatives.join(" | ")
            ));
        }
        parts.join(" · ")
    }
}

/// Where a model call is when the heartbeat fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmWaitPhase {
    /// Request sent, nothing streamed back yet (server queue + prompt prefill).
    Prefill,
    /// Only reasoning output has arrived so far (or a reasoning block is open).
    Reasoning,
    /// Answer content / tool calls are streaming.
    Streaming,
    /// Non-streaming request: the response arrives all at once, so the phase
    /// cannot be observed — reported honestly instead of guessed.
    AwaitingResponse,
    /// A bounded auxiliary call (`ApiClient::side_chat`) named by its
    /// purpose (`context_summary`, `requirements_audit`, …). Its stream is
    /// collected inside the client, so prefill/reasoning/streaming are not
    /// told apart; the event names WHICH side call is in flight instead.
    SideCall(&'static str),
}

impl LlmWaitPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            LlmWaitPhase::Prefill => "prefill",
            LlmWaitPhase::Reasoning => "reasoning",
            LlmWaitPhase::Streaming => "streaming",
            LlmWaitPhase::AwaitingResponse => "awaiting_response",
            LlmWaitPhase::SideCall(_) => "side_call",
        }
    }

    /// The `phase` string an [`ProgressEvent::LlmWaiting`] carries:
    /// [`Self::as_str`], or `side_call:<purpose>` for a side call.
    pub fn label(self) -> String {
        match self {
            LlmWaitPhase::SideCall(purpose) => format!("side_call:{purpose}"),
            other => other.as_str().to_string(),
        }
    }

    /// Classify a streaming call from what it has produced so far.
    pub fn classify(
        content_so_far: &str,
        reasoning_so_far: &str,
        tool_calls_so_far: usize,
        inside_reasoning_block: bool,
    ) -> Self {
        let has_content = !content_so_far.trim().is_empty() || tool_calls_so_far > 0;
        if inside_reasoning_block {
            LlmWaitPhase::Reasoning
        } else if has_content {
            LlmWaitPhase::Streaming
        } else if !reasoning_so_far.is_empty() {
            LlmWaitPhase::Reasoning
        } else {
            LlmWaitPhase::Prefill
        }
    }
}

/// How `tokens_so_far` was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmWaitTokenSource {
    /// Provider-reported completion usage (mid-stream usage chunk).
    Usage,
    /// Counted from the streamed text via `token_count::estimate_content_tokens`.
    Estimate,
    /// Nothing observable yet (non-streaming call).
    None,
}

impl LlmWaitTokenSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LlmWaitTokenSource::Usage => "usage",
            LlmWaitTokenSource::Estimate => "estimate",
            LlmWaitTokenSource::None => "none",
        }
    }
}

/// Count completion tokens seen so far: provider-reported usage when the
/// stream has sent one, otherwise the shared estimator over streamed text.
#[cfg(test)]
pub(crate) fn tokens_so_far(
    reported_completion: Option<u32>,
    content: &str,
    reasoning: &str,
) -> (usize, LlmWaitTokenSource) {
    tokens_so_far_with_tools(reported_completion, content, reasoning, "")
}

/// Count completion tokens seen so far including native tool-call deltas
/// streamed outside `content`.
pub(crate) fn tokens_so_far_with_tools(
    reported_completion: Option<u32>,
    content: &str,
    reasoning: &str,
    tool_text: &str,
) -> (usize, LlmWaitTokenSource) {
    if let Some(n) = reported_completion {
        return (n as usize, LlmWaitTokenSource::Usage);
    }
    if content.is_empty() && reasoning.is_empty() && tool_text.is_empty() {
        return (0, LlmWaitTokenSource::Estimate);
    }
    let n = crate::token_count::estimate_content_tokens(content)
        + crate::token_count::estimate_content_tokens(reasoning)
        + crate::token_count::estimate_content_tokens(tool_text);
    (n, LlmWaitTokenSource::Estimate)
}

/// Await `fut` (a non-streaming model call), invoking `on_tick` with an
/// `awaiting_response` heartbeat every [`LLM_WAIT_TICK`] until it resolves.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn await_with_ticks<F, T>(
    fut: F,
    mut ticker: LlmWaitTicker,
    on_tick: impl FnMut(ProgressEvent),
) -> T
where
    F: std::future::Future<Output = T>,
{
    await_with_phase_ticks(fut, &mut ticker, LlmWaitPhase::AwaitingResponse, on_tick).await
}

/// [`await_with_ticks`] with an explicit `phase` and a borrowed ticker, so
/// one heartbeat cadence (and one elapsed clock) can span several awaited
/// attempts — a side call's retry keeps counting from the first request.
pub(crate) async fn await_with_phase_ticks<F, T>(
    fut: F,
    ticker: &mut LlmWaitTicker,
    phase: LlmWaitPhase,
    mut on_tick: impl FnMut(ProgressEvent),
) -> T
where
    F: std::future::Future<Output = T>,
{
    tokio::pin!(fut);
    loop {
        tokio::select! {
            biased;
            out = &mut fut => return out,
            _ = tokio::time::sleep_until(ticker.next_due()) => {
                on_tick(ticker.fire(phase, 0, LlmWaitTokenSource::None));
            }
        }
    }
}

/// Heartbeat state for one in-flight model call.
#[derive(Debug)]
pub(crate) struct LlmWaitTicker {
    started: Instant,
    interval: Duration,
    next_due: Instant,
}

impl LlmWaitTicker {
    pub(crate) fn start() -> Self {
        Self::with_interval(Instant::now(), LLM_WAIT_TICK)
    }

    pub(crate) fn with_interval(started: Instant, interval: Duration) -> Self {
        let interval = interval.max(Duration::from_millis(1));
        Self {
            started,
            interval,
            next_due: started + interval,
        }
    }

    /// When the next heartbeat is due.
    pub(crate) fn next_due(&self) -> Instant {
        self.next_due
    }

    /// Build the heartbeat event and schedule the next one. Missed ticks
    /// (e.g. a long synchronous stretch) are skipped, not replayed, so the
    /// cadence never bursts.
    pub(crate) fn fire(
        &mut self,
        phase: LlmWaitPhase,
        tokens_so_far: usize,
        source: LlmWaitTokenSource,
    ) -> ProgressEvent {
        let now = Instant::now();
        while self.next_due <= now {
            self.next_due += self.interval;
        }
        ProgressEvent::LlmWaiting {
            elapsed_secs: now.saturating_duration_since(self.started).as_secs(),
            phase: phase.label(),
            tokens_so_far,
            tokens_source: source.as_str().to_string(),
        }
    }
}

/// Human spinner text for a heartbeat: `"<base> — prefill 45s"` (or without
/// the seconds when the spinner renders its own elapsed time).
pub(crate) fn spinner_status(
    base: &str,
    event: &ProgressEvent,
    include_elapsed: bool,
) -> Option<String> {
    spinner_status_with_rate(base, event, include_elapsed, None)
}

/// Like [`spinner_status`], with optional live streaming speed (`tok/s`)
/// appended when tokens are actively arriving.
pub(crate) fn spinner_status_with_rate(
    base: &str,
    event: &ProgressEvent,
    include_elapsed: bool,
    tok_per_sec: Option<f64>,
) -> Option<String> {
    match event {
        ProgressEvent::LlmWaiting {
            elapsed_secs,
            phase,
            tokens_so_far,
            tokens_source,
            ..
        } => {
            let mut text = format!("{} — {}", base, phase);
            if include_elapsed {
                text.push_str(&format!(" {}s", elapsed_secs));
            }
            if *tokens_so_far > 0 {
                // An estimated count is marked as such (Rule 4): only a
                // provider-reported usage figure is shown bare.
                let approx = if tokens_source == "usage" { "" } else { "~" };
                text.push_str(&format!(", {}{} tokens", approx, tokens_so_far));
                if let Some(tps) = tok_per_sec.filter(|v| v.is_finite() && *v >= 0.1) {
                    text.push_str(&format!(" ({tps:.1} tok/s)"));
                }
            }
            Some(text)
        }
        _ => None,
    }
}

/// Spinner text refreshed between heartbeats while a streaming call is still
/// silent to the user (prefill or a reasoning block). Built only from what
/// was observed — the phase `classify` derived from the stream and the token
/// count from `tokens_so_far` — never from invented activity copy:
///
/// - prefill: `"Waiting for the model"`
/// - reasoning: `"Model reasoning · ~1.2K tokens"`
/// - streaming: `"Model responding · 340 tokens"`
///
/// Estimated counts carry a `~`; provider-reported usage is shown bare.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn live_spinner_status(
    phase: LlmWaitPhase,
    tokens_so_far: usize,
    source: LlmWaitTokenSource,
) -> String {
    live_spinner_status_detailed(phase, tokens_so_far, source, None, None, None)
}

/// Rich live spinner status that surfaces streaming token reception in real time:
/// phase (or active tool-call name), token count, live `tok/s` streaming speed,
/// and optional reasoning snippet.
pub(crate) fn live_spinner_status_detailed(
    phase: LlmWaitPhase,
    tokens_so_far: usize,
    source: LlmWaitTokenSource,
    tok_per_sec: Option<f64>,
    active_tool: Option<&str>,
    reasoning_snippet: Option<&str>,
) -> String {
    let head = if let Some(tool) = active_tool {
        if tool.is_empty() {
            "Streaming tool call".to_string()
        } else {
            format!("Streaming tool call ({tool})")
        }
    } else {
        match phase {
            LlmWaitPhase::Prefill | LlmWaitPhase::AwaitingResponse => {
                crate::ui::loading_phrases::WAITING_LABEL.to_string()
            }
            LlmWaitPhase::Reasoning => "Model reasoning".to_string(),
            LlmWaitPhase::Streaming => "Model responding".to_string(),
            LlmWaitPhase::SideCall(purpose) => format!(
                "{} ({})",
                crate::ui::loading_phrases::WAITING_LABEL,
                purpose
            ),
        }
    };
    if tokens_so_far == 0 || source == LlmWaitTokenSource::None {
        return head;
    }
    let approx = if source == LlmWaitTokenSource::Usage {
        ""
    } else {
        "~"
    };
    let mut out = format!(
        "{head} · {approx}{} tokens",
        crate::ui::task_display::format_tokens(tokens_so_far as u64)
    );
    if let Some(tps) = tok_per_sec.filter(|v| v.is_finite() && *v >= 0.1) {
        out.push_str(&format!(" · {tps:.1} tok/s"));
    }
    if phase == LlmWaitPhase::Reasoning {
        if let Some(snippet) =
            reasoning_snippet.and_then(crate::output::live::extract_reasoning_tail)
        {
            out.push_str(&format!(" — {snippet}"));
        }
    }
    out
}

/// Spinner text from the moment a streaming request is sent until the first
/// byte of the response arrives (server queue + prompt prefill), built only
/// from what is known: the prompt size and the elapsed time.
///
/// `"Sending prompt · ~140k tokens · 12s"`. The prompt size is an estimate
/// before the response reports usage, so it carries a `~` unless `source`
/// is provider-reported [`LlmWaitTokenSource::Usage`]; a zero or
/// [`LlmWaitTokenSource::None`] size is left out. `elapsed_secs` is `None`
/// when the spinner renders its own elapsed time (the terminal spinner).
pub(crate) fn prefill_spinner_status(
    prompt_tokens: usize,
    source: LlmWaitTokenSource,
    elapsed_secs: Option<u64>,
) -> String {
    let mut text = String::from("Sending prompt");
    if prompt_tokens > 0 && source != LlmWaitTokenSource::None {
        let approx = if source == LlmWaitTokenSource::Usage {
            ""
        } else {
            "~"
        };
        text.push_str(&format!(
            " · {approx}{} tokens",
            crate::output::live::compact_count(prompt_tokens)
        ));
    }
    if let Some(secs) = elapsed_secs {
        text.push_str(&format!(" · {secs}s"));
    }
    text
}

/// One step of a heartbeat-aware receive loop.
#[derive(Debug)]
pub(crate) enum RecvOrTick<T> {
    /// A chunk arrived, or `None` when the channel closed.
    Item(Option<T>),
    /// No chunk arrived before the heartbeat deadline; the caller should
    /// [`LlmWaitTicker::fire`] and loop.
    Tick,
}

/// Wait for the next chunk OR the next heartbeat deadline, whichever comes
/// first. An overdue heartbeat is reported BEFORE the next chunk is taken, so
/// a fast continuous stream (e.g. a minutes-long reasoning block) still gets
/// its heartbeat instead of starving the timer branch. Cancel-safe:
/// `mpsc::Receiver::recv` loses nothing when the tick branch wins.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn recv_or_tick<T>(
    rx: &mut mpsc::Receiver<T>,
    ticker: &LlmWaitTicker,
) -> RecvOrTick<T> {
    if Instant::now() >= ticker.next_due() {
        return RecvOrTick::Tick;
    }
    tokio::select! {
        biased;
        item = rx.recv() => RecvOrTick::Item(item),
        _ = tokio::time::sleep_until(ticker.next_due()) => RecvOrTick::Tick,
    }
}

/// Cancel-bounded variant of [`await_with_phase_ticks`] that polls `is_cancelled`
/// every [`CANCEL_POLL_INTERVAL`] (`25ms << 2s` hard ack ceiling) and immediately
/// drops `fut` returning `None` when cancelled (`P1.7`).
pub(crate) async fn await_with_phase_ticks_cancellable<F, T, C>(
    fut: F,
    ticker: &mut LlmWaitTicker,
    phase: LlmWaitPhase,
    is_cancelled: C,
    mut on_tick: impl FnMut(ProgressEvent),
) -> Option<T>
where
    F: std::future::Future<Output = T>,
    C: Fn() -> bool,
{
    if is_cancelled() {
        return None;
    }
    tokio::pin!(fut);
    loop {
        if is_cancelled() {
            return None;
        }
        tokio::select! {
            biased;
            out = &mut fut => return Some(out),
            _ = tokio::time::sleep_until(ticker.next_due()) => {
                if is_cancelled() {
                    return None;
                }
                on_tick(ticker.fire(phase, 0, LlmWaitTokenSource::None));
            }
            _ = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {
                if is_cancelled() {
                    return None;
                }
            }
        }
    }
}

/// Cancel-bounded variant of [`recv_or_tick`] that returns `None` within
/// [`CANCEL_POLL_INTERVAL`] (`25ms << 2s`) when `is_cancelled()` becomes true.
pub(crate) async fn recv_or_tick_cancellable<T, C>(
    rx: &mut mpsc::Receiver<T>,
    ticker: &LlmWaitTicker,
    is_cancelled: C,
) -> Option<RecvOrTick<T>>
where
    C: Fn() -> bool,
{
    if is_cancelled() {
        return None;
    }
    if Instant::now() >= ticker.next_due() {
        return Some(RecvOrTick::Tick);
    }
    loop {
        if is_cancelled() {
            return None;
        }
        tokio::select! {
            biased;
            item = rx.recv() => return Some(RecvOrTick::Item(item)),
            _ = tokio::time::sleep_until(ticker.next_due()) => return Some(RecvOrTick::Tick),
            _ = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {
                if is_cancelled() {
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/llm_wait/llm_wait_test.rs"]
mod tests;

#[cfg(test)]
mod p1_7_prefill_and_cancel_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn prefill_progress_snapshot_surfaces_token_breakdown_cancel_hint_and_alternatives_past_threshold(
    ) {
        // Below 10s threshold: token breakdown + cancel shortcut present, alternatives empty.
        let early = PrefillProgressSnapshot::new_prefill(
            Duration::from_secs(4),
            128_000,
            32_000,
            "lfm3-omni",
        );
        assert_eq!(early.elapsed_ms, 4_000);
        assert_eq!(early.prefill_phase, "prefill");
        assert_eq!(early.estimated_prompt_tokens, 128_000);
        assert_eq!(early.prefix_cache_reused_tokens, 32_000);
        assert_eq!(early.first_token_latency_ms, None);
        assert_eq!(early.decode_elapsed_ms, 0);
        assert!(early.cancel_hint.contains("Ctrl-C"));
        assert!(early.selectable_alternatives.is_empty());
        let early_status = early.format_visible_status(true);
        assert!(early_status.contains("Prefill"));
        assert!(early_status.contains("prefix-cached"));
        assert!(early_status.contains("4s"));
        assert!(early_status.contains("Ctrl-C / Esc to cancel"));

        // At/above 10s threshold: selectable faster `/model` alternatives appear!
        let slow = PrefillProgressSnapshot::new_prefill(
            Duration::from_secs(12),
            128_000,
            32_000,
            "lfm3-omni",
        );
        assert!(!slow.selectable_alternatives.is_empty());
        assert!(slow
            .selectable_alternatives
            .iter()
            .any(|a| a.contains("/model inkling")));
        let slow_status = slow.format_visible_status(true);
        assert!(slow_status.contains("faster:"));
        assert!(slow_status.contains("/model inkling"));

        // Once first token arrives, TTFT and decode_elapsed_ms are recorded and
        // stall alternatives clear cleanly.
        let mut decoding = slow;
        decoding.update_decode(
            Duration::from_millis(14_500),
            Some(Duration::from_millis(12_100)),
            32_000,
            LlmWaitPhase::Streaming,
        );
        assert_eq!(decoding.first_token_latency_ms, Some(12_100));
        assert_eq!(decoding.decode_elapsed_ms, 2_400);
        assert_eq!(decoding.prefill_phase, "streaming");
        assert!(decoding.selectable_alternatives.is_empty());
    }

    #[tokio::test]
    async fn await_with_phase_ticks_cancellable_acknowledges_cancel_well_under_2s() {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel_flag);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            cancel_clone.store(true, Ordering::Release);
        });

        let started = std::time::Instant::now();
        let mut ticker = LlmWaitTicker::start();
        let res = await_with_phase_ticks_cancellable(
            std::future::pending::<u32>(),
            &mut ticker,
            LlmWaitPhase::Prefill,
            || cancel_flag.load(Ordering::Acquire),
            |_ev| {},
        )
        .await;
        assert!(res.is_none(), "cancelled wait must return None");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel acknowledgement must be <= 2s, took {:?}",
            started.elapsed()
        );
    }
}
