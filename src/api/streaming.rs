//! Streaming response infrastructure: SSE parsing, chunk types, and tool call accumulation.

use anyhow::Result;
use futures::StreamExt;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Semaphore};
use tracing::warn;

use super::client::{CallTimeBudgetExceeded, WallClockBudgetExceeded};
use super::types::{self, ChatResponse, Choice, Message, ToolCall, Usage};
use crate::errors::ApiError;

/// Semaphore to limit concurrent streaming API tasks to prevent resource exhaustion.
static STREAM_SEMAPHORE: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(100));

/// Hard default raw response byte ceiling (64 MiB) for SSE and non-streaming
/// provider responses so a runaway or malicious server cannot flood unbounded memory.
pub const DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT: usize = 64 * 1024 * 1024;

/// Hard default raw byte ceiling (8 MiB) for a single newline-free SSE line so
/// an unterminated line cannot grow unboundedly before hitting the stream cap.
pub const DEFAULT_MAX_SSE_LINE_BYTES: usize = 8 * 1024 * 1024;

fn observe_attempt(attempt: &Option<super::usage::AttemptGuard>, chunk: &StreamChunk) {
    if let Some(attempt) = attempt {
        match chunk {
            StreamChunk::Usage(usage, coverage) => {
                let effective = if usage.has_any_tokens() {
                    super::usage::UsageCoverage {
                        total: coverage.total && usage.total_tokens > 0,
                        ..*coverage
                    }
                } else {
                    super::usage::UsageCoverage::default()
                };
                attempt.record_with_coverage(usage, effective);
            }
            StreamChunk::Done => attempt.complete(),
            StreamChunk::Error(_) => attempt.fail(),
            _ => {}
        }
    }
}

fn accumulate_stream_output_text(output: &mut String, chunk: &StreamChunk) {
    match chunk {
        StreamChunk::Content(text) | StreamChunk::Reasoning(text) => output.push_str(text),
        StreamChunk::ToolCall(tc) => {
            output.push_str(&tc.function.name);
            output.push_str(&tc.function.arguments);
        }
        _ => {}
    }
}

fn record_stream_fallback_if_incomplete(
    attempt: &Option<super::usage::AttemptGuard>,
    estimated_prompt_tokens: Option<usize>,
    accumulated_output: &str,
) {
    if let Some(attempt) = attempt {
        if !attempt.reported_fields().is_complete() {
            let prompt_est = estimated_prompt_tokens.unwrap_or(0);
            let completion_est = crate::token_count::estimate_content_tokens(accumulated_output);
            attempt.record_fallback(prompt_est, completion_est);
        }
    }
}

/// Records a streamed call's full wall time into the usage ledger when the
/// stream task ends, however it ends (terminal chunk, deadline, provider
/// error, receiver drop). A completed-looking stream and an aborted one both
/// burned the latency; the run summary must see both.
struct StreamCallTiming<'a> {
    attempt: &'a Option<super::usage::AttemptGuard>,
    started: Instant,
}

impl Drop for StreamCallTiming<'_> {
    fn drop(&mut self) {
        if let Some(attempt) = self.attempt {
            attempt.record_call_elapsed("chat_stream", self.started.elapsed());
        }
    }
}

/// Classify a stream that stopped on a timer (per-chunk stall or the
/// per-call stream deadline) into its typed outcome.
///
/// - [`WallClockBudgetExceeded`] iff the RUN deadline has passed at `now`.
///   Its `elapsed_secs` is RUN-elapsed (limit + overshoot past the deadline),
///   the same clock `ApiClient::wall_budget_stop` reports — never the
///   per-call elapsed time, which is unrelated to the run budget (a 10 s call
///   late in a 600 s run would otherwise never trip, and a 700 s call early
///   in it would trip while budget remained).
/// - [`CallTimeBudgetExceeded`] when the configured per-call cap
///   (`agent.max_call_secs`) has elapsed for THIS call.
/// - [`ApiError::Timeout`] otherwise (chunk stall / adaptive bound).
pub(crate) fn classify_stream_timeout(
    now: Instant,
    call_started: Option<Instant>,
    call_cap_secs: Option<u64>,
    run_deadline: Option<Instant>,
    wall_limit_secs: Option<u64>,
) -> anyhow::Error {
    if let (Some(deadline), Some(limit)) = (run_deadline, wall_limit_secs) {
        if now >= deadline {
            let overshoot = now.saturating_duration_since(deadline).as_secs();
            return WallClockBudgetExceeded {
                elapsed_secs: limit.saturating_add(overshoot),
                limit_secs: limit,
            }
            .into();
        }
    }
    if let (Some(started), Some(cap)) = (call_started, call_cap_secs) {
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= Duration::from_secs(cap) {
            return CallTimeBudgetExceeded {
                elapsed_secs: elapsed.as_secs(),
                limit_secs: cap,
            }
            .into();
        }
    }
    ApiError::Timeout.into()
}

/// A streaming response that yields chunks as they arrive
pub struct StreamingResponse {
    response: reqwest::Response,
    chunk_timeout: Duration,
    /// Absolute deadline for the ENTIRE body stream. Once it passes, the stream
    /// flushes buffered tool calls, yields a `Timeout` error, and ends — so a
    /// server that keeps emitting chunks just under `chunk_timeout` cannot
    /// stream forever. `None` means no wall-clock bound (per-chunk only).
    deadline: Option<Instant>,
    attempt: Option<super::usage::AttemptGuard>,
    prior_attempts: Vec<super::usage::UsageReceipt>,
    /// When the originating request was sent (headers already waited). Lets
    /// the stream task record the FULL call wall time — send → stream end —
    /// into the run's per-call latency stats when it exits.
    call_started: Option<Instant>,
    call_cap_secs: Option<u64>,
    /// The RUN-level wall deadline (latched at the run's first billable
    /// request) and the configured `agent.max_wall_secs` it was built from.
    /// Distinct from `deadline`, which is the per-call stream deadline
    /// (min of this and the per-call bound): a timeout is a wall-clock budget
    /// stop only when THIS instant has passed.
    run_deadline: Option<Instant>,
    wall_limit_secs: Option<u64>,
    /// Raw response byte ceiling, including SSE framing. Always bounded (defaults
    /// to [`DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT`]).
    response_byte_limit: usize,
    /// Maximum raw bytes buffered in a single newline-free SSE line.
    max_sse_line_bytes: usize,
    /// Optional longer timeout for the VERY FIRST SSE chunk after HTTP headers
    /// arrive (when a reverse proxy flushed headers early while the backend is
    /// still prefilling a large prompt).
    first_chunk_timeout: Option<Duration>,
    /// When set (`Some(max_tokens)` on main agent streaming calls), actively
    /// receiving token chunks extends the stream's adaptive deadline based on
    /// the live streaming speed (`tok/s`) so a healthy token stream is never
    /// cut off mid-generation.
    adaptive_token_budget: Option<usize>,
    /// Shared endpoint speed tracker updated with live streaming speed.
    speed_tracker: Option<std::sync::Arc<std::sync::Mutex<super::client::ServerSpeedTracker>>>,
    /// Armed prompt-token floor (`>= 2,048` raw BPE tokens -> `estimate / 2`)
    /// enforced by [`Self::collect`] unless explicitly opted into degraded mode.
    expected_prompt_floor: Option<usize>,
    /// Measured prompt tokens of the outgoing request body, used to record a
    /// measured fallback in the usage ledger when the stream finishes without
    /// complete provider usage (`None` or explicit `0/0/0`).
    estimated_prompt_tokens: Option<usize>,
    /// When `true`, [`Self::collect`] retains `Ok(ChatResponse)` on prompt-floor
    /// collapse so callers inspecting the ledger (`artifact-harness`) can
    /// downgrade their run status instead of aborting.
    degrade_on_prompt_floor_violation: bool,
    /// Effective `max_tokens` sent on the wire for this streamed request.
    effective_max_tokens: Option<usize>,
    /// Whether `effective_max_tokens` was clamped below the caller's request.
    max_tokens_clamped: bool,
}

impl std::fmt::Debug for StreamingResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamingResponse")
            .field("status", &self.response.status())
            .field("chunk_timeout_secs", &self.chunk_timeout.as_secs())
            .field("has_deadline", &self.deadline.is_some())
            .finish()
    }
}

impl StreamingResponse {
    pub(crate) fn new(
        response: reqwest::Response,
        chunk_timeout: Duration,
        deadline: Option<Instant>,
    ) -> Self {
        Self {
            response,
            chunk_timeout,
            deadline,
            attempt: None,
            prior_attempts: Vec::new(),
            call_started: None,
            call_cap_secs: None,
            run_deadline: None,
            wall_limit_secs: None,
            response_byte_limit: DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT,
            max_sse_line_bytes: DEFAULT_MAX_SSE_LINE_BYTES,
            first_chunk_timeout: None,
            adaptive_token_budget: None,
            speed_tracker: None,
            expected_prompt_floor: None,
            estimated_prompt_tokens: None,
            degrade_on_prompt_floor_violation: false,
            effective_max_tokens: None,
            max_tokens_clamped: false,
        }
    }

    pub(crate) fn headers(&self) -> &reqwest::header::HeaderMap {
        self.response.headers()
    }

    pub(crate) fn with_attempt(
        mut self,
        attempt: super::usage::AttemptGuard,
        prior_attempts: Vec<super::usage::UsageReceipt>,
    ) -> Self {
        self.attempt = Some(attempt);
        self.prior_attempts = prior_attempts;
        self
    }

    pub(crate) fn with_call_started(mut self, started: Instant) -> Self {
        self.call_started = Some(started);
        self
    }

    pub(crate) fn with_call_cap(mut self, cap: Option<u64>) -> Self {
        self.call_cap_secs = cap;
        self
    }

    /// Attach the run-level wall deadline and the `agent.max_wall_secs`
    /// limit it was derived from, so a stream timeout is classified as a
    /// wall-clock budget stop iff the RUN deadline has passed.
    pub(crate) fn with_run_deadline(
        mut self,
        run_deadline: Option<Instant>,
        limit_secs: Option<u64>,
    ) -> Self {
        self.run_deadline = run_deadline;
        self.wall_limit_secs = limit_secs;
        self
    }

    pub(crate) fn with_response_byte_limit(mut self, limit: usize) -> Self {
        self.response_byte_limit = limit.max(1);
        self
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_max_sse_line_bytes(mut self, limit: usize) -> Self {
        self.max_sse_line_bytes = limit.max(1);
        self
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn response_byte_limit(&self) -> usize {
        self.response_byte_limit
    }

    pub(crate) fn with_first_chunk_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.first_chunk_timeout = timeout;
        self
    }

    pub(crate) fn with_adaptive_token_budget(mut self, max_tokens: Option<usize>) -> Self {
        self.adaptive_token_budget = max_tokens;
        self
    }

    pub(crate) fn with_speed_tracker(
        mut self,
        tracker: std::sync::Arc<std::sync::Mutex<super::client::ServerSpeedTracker>>,
    ) -> Self {
        self.speed_tracker = Some(tracker);
        self
    }

    pub(crate) fn with_expected_prompt_floor(mut self, floor: Option<usize>) -> Self {
        self.expected_prompt_floor = floor;
        self
    }

    pub(crate) fn with_estimated_prompt_tokens(mut self, tokens: usize) -> Self {
        self.estimated_prompt_tokens = Some(tokens);
        self
    }

    pub(crate) fn with_degrade_on_prompt_floor_violation(mut self, degrade: bool) -> Self {
        self.degrade_on_prompt_floor_violation = degrade;
        self
    }

    pub(crate) fn with_output_budget(
        mut self,
        effective_max_tokens: Option<usize>,
        max_tokens_clamped: bool,
    ) -> Self {
        self.effective_max_tokens = effective_max_tokens;
        self.max_tokens_clamped = max_tokens_clamped;
        self
    }

    /// Process the stream and send chunks through a channel
    ///
    /// Uses a semaphore to limit concurrent streaming tasks and prevent resource exhaustion.
    pub async fn into_channel(self) -> mpsc::Receiver<Result<StreamChunk>> {
        let (tx, rx) = mpsc::channel(32);

        // Acquire the permit before spawning so the number of outstanding
        // streaming tasks is actually bounded by the semaphore rather than
        // unbounded during the spawn itself.
        let permit = match STREAM_SEMAPHORE.acquire().await {
            Ok(p) => Some(p),
            Err(e) => {
                let _ = tx
                    .send(Err(ApiError::Network(format!(
                        "Stream semaphore error: {}",
                        e
                    ))
                    .into()))
                    .await;
                return rx;
            }
        };

        // Spawn the stream processor with a permit to limit concurrent tasks
        tokio::spawn(async move {
            let _permit = permit;
            let attempt = self.attempt;
            // Records the full call wall time (request send → stream end) into
            // the usage ledger when this task exits for ANY reason: terminal
            // chunk, deadline, provider error, or receiver drop. Measurement
            // only — no effect on what the stream yields.
            let _call_timing = self.call_started.map(|started| StreamCallTiming {
                attempt: &attempt,
                started,
            });
            let prior_usage = super::usage::aggregate_receipts(&self.prior_attempts);
            let prior_missing_total = self
                .prior_attempts
                .iter()
                .any(super::usage::UsageReceipt::has_unreported_total);
            let response_url = self.response.url().as_str().to_string();
            let mut stream = self.response.bytes_stream();
            let response_byte_limit = self.response_byte_limit.max(1);
            let max_sse_line_bytes = self.max_sse_line_bytes.max(1);
            let mut sse_decoder =
                IncrementalSseDecoder::new(max_sse_line_bytes, response_byte_limit);
            let mut ready_events: Vec<String> = Vec::new();
            let mut accumulator = ToolCallAccumulator::new();
            let chunk_timeout = self.chunk_timeout;
            let first_chunk_timeout = self.first_chunk_timeout.unwrap_or(chunk_timeout);
            let mut deadline = self.deadline;
            let mut saw_terminal_event = false;
            let mut saw_first_chunk = false;
            let mut received_bytes = 0usize;
            let adaptive_token_budget = self.adaptive_token_budget;
            let speed_tracker = self.speed_tracker;

            let mut call_cap_secs = self.call_cap_secs;
            let run_deadline = self.run_deadline;
            let wall_limit_secs = self.wall_limit_secs;
            let call_started = self.call_started;
            let mut first_token_at: Option<Instant> = None;
            let mut streamed_tokens_est = 0usize;
            let mut last_speed_sample = Instant::now();
            let estimated_prompt_tokens = self.estimated_prompt_tokens;
            let mut accumulated_output = String::new();

            loop {
                // Bound each chunk wait by BOTH the per-chunk timeout and the
                // absolute deadline. Before the first chunk arrives, allow
                // `first_chunk_timeout` so a proxy that flushes headers before
                // large-prompt prefill finishes does not trip a tight stall cap.
                let active_chunk_timeout = if saw_first_chunk {
                    chunk_timeout
                } else {
                    first_chunk_timeout.max(chunk_timeout)
                };
                let effective_timeout = match deadline {
                    Some(d) => match d.checked_duration_since(Instant::now()) {
                        Some(remaining) if !remaining.is_zero() => {
                            remaining.min(active_chunk_timeout)
                        }
                        _ => {
                            // Deadline reached: end the stream with a timeout error
                            // without flushing incomplete tool calls.
                            if tx
                                .send(Err(classify_stream_timeout(
                                    Instant::now(),
                                    call_started,
                                    call_cap_secs,
                                    run_deadline,
                                    wall_limit_secs,
                                )))
                                .await
                                .is_err()
                            {
                                warn!(
                                    "Streaming receiver dropped while sending deadline timeout error"
                                );
                            }
                            return;
                        }
                    },
                    None => active_chunk_timeout,
                };
                let next = tokio::select! {
                    biased;
                    _ = tx.closed() => return,
                    _ = crate::shutdown_requested() => {
                        let _ = tx.send(Err(ApiError::ShutdownRequested("Shutdown requested during provider stream".into()).into())).await;
                        return;
                    },
                    result = tokio::time::timeout(effective_timeout, stream.next()) => result,
                };
                let chunk_opt = match next {
                    Ok(Some(result)) => Some(result),
                    Ok(None) => None, // Stream ended
                    Err(_elapsed) => {
                        if tx
                            .send(Err(classify_stream_timeout(
                                Instant::now(),
                                call_started,
                                call_cap_secs,
                                run_deadline,
                                wall_limit_secs,
                            )))
                            .await
                            .is_err()
                        {
                            warn!("Streaming receiver dropped while sending timeout error");
                        }
                        return;
                    }
                };
                let Some(chunk_result) = chunk_opt else {
                    break;
                };
                match chunk_result {
                    Ok(bytes) => {
                        received_bytes = received_bytes.saturating_add(bytes.len());
                        if received_bytes > response_byte_limit {
                            let _ = tx
                                .send(Err(ApiError::Parse(format!(
                                    "provider stream exceeded the {response_byte_limit}-byte response limit"
                                ))
                                .into()))
                                .await;
                            return;
                        }
                        ready_events.clear();
                        if let Err(err) = sse_decoder.push_bytes(&bytes, &mut ready_events) {
                            let _ = tx.send(Err(err.into())).await;
                            return;
                        }

                        // Process complete SSE events incrementally in O(N)
                        for event in ready_events.drain(..) {
                            let parsed_chunks = parse_sse_event(&event, &mut accumulator);
                            let count_tokens = adaptive_token_budget.is_some();
                            let mut event_tokens = 0usize;

                            if let Some((name, delta)) = accumulator.take_progress() {
                                saw_first_chunk = true;
                                if count_tokens {
                                    event_tokens = event_tokens.saturating_add(
                                        crate::token_count::estimate_content_tokens(&delta).max(1),
                                    );
                                }
                                if tx
                                    .send(Ok(StreamChunk::ToolCallProgress { name, delta }))
                                    .await
                                    .is_err()
                                {
                                    warn!(
                                        "Streaming receiver dropped while forwarding tool call progress"
                                    );
                                    return;
                                }
                            }

                            for mut chunk in parsed_chunks {
                                saw_first_chunk = true;
                                if count_tokens {
                                    match &chunk {
                                        StreamChunk::Content(t) | StreamChunk::Reasoning(t)
                                            if !t.is_empty() =>
                                        {
                                            event_tokens = event_tokens.saturating_add(
                                                crate::token_count::estimate_content_tokens(t)
                                                    .max(1),
                                            );
                                        }
                                        StreamChunk::ToolCall(tc) if event_tokens == 0 => {
                                            event_tokens = event_tokens.saturating_add(
                                                crate::token_count::estimate_content_tokens(
                                                    &tc.function.name,
                                                ) + crate::token_count::estimate_content_tokens(
                                                    &tc.function.arguments,
                                                )
                                                .max(1),
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                                if matches!(
                                    &chunk,
                                    StreamChunk::Done | StreamChunk::FinishReason(_)
                                ) {
                                    saw_terminal_event = true;
                                }
                                accumulate_stream_output_text(&mut accumulated_output, &chunk);
                                if matches!(&chunk, StreamChunk::Done) {
                                    record_stream_fallback_if_incomplete(
                                        &attempt,
                                        estimated_prompt_tokens,
                                        &accumulated_output,
                                    );
                                }
                                observe_attempt(&attempt, &chunk);
                                if let StreamChunk::Usage(usage, coverage) = &mut chunk {
                                    if !usage.has_any_tokens() {
                                        *coverage = super::usage::UsageCoverage::default();
                                    } else if !coverage.total || usage.total_tokens == 0 {
                                        coverage.total = false;
                                        usage.total_tokens = 0;
                                    }
                                    let chunk_has_total = coverage.total;
                                    super::usage::add_response_usage(usage, &prior_usage);
                                    if !chunk_has_total || prior_missing_total {
                                        coverage.total = false;
                                        usage.total_tokens = 0;
                                    }
                                }
                                if tx.send(Ok(chunk)).await.is_err() {
                                    warn!(
                                        "Streaming receiver dropped while forwarding parsed stream chunk"
                                    );
                                    return; // Receiver dropped
                                }
                            }

                            // Activity-aware deadline extension: when real token chunks
                            // are actively arriving, align the stream deadline with the
                            // measured streaming speed so a healthy stream is never cut
                            // off mid-generation.
                            if event_tokens > 0 {
                                saw_first_chunk = true;
                                streamed_tokens_est =
                                    streamed_tokens_est.saturating_add(event_tokens);
                                let now = Instant::now();
                                let first_tok = *first_token_at.get_or_insert(now);
                                if let Some(max_tok) = adaptive_token_budget {
                                    let est_tokens = streamed_tokens_est.max(1);
                                    // Guard against runaway infinite generation past 2x max_tokens
                                    if est_tokens <= max_tok.saturating_mul(2) {
                                        let decode_secs =
                                            now.saturating_duration_since(first_tok).as_secs_f64();
                                        let live_tps = if decode_secs >= 0.5 && est_tokens >= 4 {
                                            (est_tokens as f64 / decode_secs).clamp(1.0, 500.0)
                                        } else {
                                            15.0
                                        };
                                        if decode_secs >= 1.0
                                            && est_tokens >= 16
                                            && last_speed_sample.elapsed() >= Duration::from_secs(2)
                                        {
                                            if let Some(ref tracker) = speed_tracker {
                                                tracker
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner())
                                                    .record(live_tps);
                                            }
                                            last_speed_sample = now;
                                        }
                                        let remaining_tokens =
                                            max_tok.saturating_sub(est_tokens).max(256);
                                        let needed_secs =
                                            ((remaining_tokens as f64 / live_tps) * 2.5).ceil()
                                                as u64;
                                        let extension_secs = needed_secs
                                            .max(chunk_timeout.as_secs())
                                            .clamp(60, 7200);
                                        let mut extended =
                                            now + Duration::from_secs(extension_secs);
                                        if let Some(rd) = run_deadline {
                                            extended = extended.min(rd);
                                        }
                                        if let (Some(started), Some(cap)) =
                                            (call_started, call_cap_secs)
                                        {
                                            if cap < 1800 {
                                                // Explicit tight cap (e.g. test or side call)
                                                extended = extended
                                                    .min(started + Duration::from_secs(cap));
                                            } else {
                                                // Profile long-call cap: clamp to 7200s max and only
                                                // raise call_cap_secs when approaching the cap.
                                                let hard_cap = cap.max(7200);
                                                extended = extended
                                                    .min(started + Duration::from_secs(hard_cap));
                                                let elapsed_secs = now
                                                    .saturating_duration_since(started)
                                                    .as_secs();
                                                if elapsed_secs.saturating_add(120) >= cap {
                                                    let needed_total = extended
                                                        .saturating_duration_since(started)
                                                        .as_secs()
                                                        .min(hard_cap);
                                                    if needed_total > cap {
                                                        call_cap_secs = Some(needed_total);
                                                    }
                                                }
                                            }
                                        }
                                        if let Some(d) = deadline.as_mut() {
                                            if extended > *d {
                                                *d = extended;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let sanitized = super::client::ApiClient::sanitize_reqwest_error(
                            &e,
                            &[response_url.as_str()],
                        );
                        if tx
                            .send(Err(ApiError::Network(format!(
                                "Stream error: {}",
                                sanitized
                            ))
                            .into()))
                            .await
                            .is_err()
                        {
                            warn!("Streaming receiver dropped while sending stream error");
                        }
                        return;
                    }
                }
            }

            // Flush trailing buffer (data without final \n\n)
            let trailing_event = match sse_decoder.finish() {
                Ok(ev) => ev,
                Err(err) => {
                    let _ = tx.send(Err(err.into())).await;
                    return;
                }
            };
            if let Some(remaining) = trailing_event {
                for mut chunk in parse_sse_event(&remaining, &mut accumulator) {
                    if matches!(&chunk, StreamChunk::Done | StreamChunk::FinishReason(_)) {
                        saw_terminal_event = true;
                    }
                    accumulate_stream_output_text(&mut accumulated_output, &chunk);
                    if matches!(&chunk, StreamChunk::Done) {
                        record_stream_fallback_if_incomplete(
                            &attempt,
                            estimated_prompt_tokens,
                            &accumulated_output,
                        );
                    }
                    observe_attempt(&attempt, &chunk);
                    if let StreamChunk::Usage(usage, coverage) = &mut chunk {
                        if !usage.has_any_tokens() {
                            *coverage = super::usage::UsageCoverage::default();
                        } else if !coverage.total || usage.total_tokens == 0 {
                            coverage.total = false;
                            usage.total_tokens = 0;
                        }
                        let chunk_has_total = coverage.total;
                        super::usage::add_response_usage(usage, &prior_usage);
                        if !chunk_has_total || prior_missing_total {
                            coverage.total = false;
                            usage.total_tokens = 0;
                        }
                    }
                    if tx.send(Ok(chunk)).await.is_err() {
                        warn!("Streaming receiver dropped while sending trailing buffered chunk");
                        return;
                    }
                }
            }

            // Flush any remaining accumulated tool calls
            for call in accumulator.flush() {
                let tc_chunk = StreamChunk::ToolCall(call);
                accumulate_stream_output_text(&mut accumulated_output, &tc_chunk);
                if tx.send(Ok(tc_chunk)).await.is_err() {
                    warn!("Streaming receiver dropped while flushing final tool calls");
                    return;
                }
            }
            // Only mark the attempt Completed when an accepted terminal
            // indication ([DONE] or finish_reason) arrived before EOF,
            // matching collect()'s truncated-stream rejection.
            if saw_terminal_event {
                record_stream_fallback_if_incomplete(
                    &attempt,
                    estimated_prompt_tokens,
                    &accumulated_output,
                );
                if let Some(attempt) = &attempt {
                    attempt.complete();
                }
            }
        });

        rx
    }

    pub(crate) async fn collect_with_expected_prompt_floor_and_coverage(
        mut self,
        expected_prompt_floor: Option<usize>,
    ) -> Result<(ChatResponse, super::usage::UsageCoverage, Option<bool>)> {
        self.expected_prompt_floor = match (self.expected_prompt_floor, expected_prompt_floor) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.collect_with_coverage().await
    }

    /// Collect all chunks into a complete response, enforcing an explicit
    /// prompt-token floor when armed.
    pub async fn collect_with_expected_prompt_floor(
        self,
        expected_prompt_floor: Option<usize>,
    ) -> Result<ChatResponse> {
        Ok(self
            .collect_with_expected_prompt_floor_and_coverage(expected_prompt_floor)
            .await?
            .0)
    }

    /// Collect all chunks into a complete response
    pub async fn collect(self) -> Result<ChatResponse> {
        Ok(self.collect_with_coverage().await?.0)
    }

    pub(crate) async fn collect_with_coverage(
        mut self,
    ) -> Result<(ChatResponse, super::usage::UsageCoverage, Option<bool>)> {
        let expected_prompt_floor = self.expected_prompt_floor;
        let degrade_on_prompt_floor_violation = self.degrade_on_prompt_floor_violation;
        let effective_max_tokens = self.effective_max_tokens;
        let max_tokens_clamped = self.max_tokens_clamped;
        let prior_attempts = std::mem::take(&mut self.prior_attempts);
        let mut rx = self.into_channel().await;
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut usage = Usage::default();
        let mut cumulative_coverage = super::usage::UsageCoverage::default();
        let mut latest_raw_usage: Option<(Usage, super::usage::UsageCoverage)> = None;
        let mut latest_raw_prompt_snapshot: Option<(Usage, bool)> = None;
        let mut raw_reported_total: usize = 0;
        let mut finish_reason: Option<String> = None;
        let mut latest_execution_attribution: Option<types::RuntimeExecutionAttribution> = None;
        let mut logprobs: Option<serde_json::Value> = None;
        let mut saw_events = false;
        let mut saw_done = false;

        while let Some(chunk_result) = rx.recv().await {
            let chunk = chunk_result?;

            match chunk {
                StreamChunk::Content(text) => {
                    saw_events = true;
                    content.push_str(&text);
                }
                StreamChunk::Reasoning(text) => {
                    saw_events = true;
                    reasoning.push_str(&text);
                }
                StreamChunk::ToolCall(call) => {
                    saw_events = true;
                    tool_calls.push(call);
                }
                StreamChunk::ToolCallProgress { .. } => {
                    saw_events = true;
                }
                StreamChunk::Usage(u, raw_coverage) => {
                    saw_events = true;
                    let has_prompt_or_zero_claim = raw_coverage.prompt || !u.has_any_tokens();
                    let coverage = if u.has_any_tokens() {
                        super::usage::UsageCoverage {
                            total: raw_coverage.total && u.total_tokens > 0,
                            ..raw_coverage
                        }
                    } else {
                        super::usage::UsageCoverage::default()
                    };
                    latest_raw_usage = Some((u.clone(), coverage));
                    if has_prompt_or_zero_claim {
                        latest_raw_prompt_snapshot = Some((u.clone(), coverage.prompt));
                    }
                    if coverage.prompt && coverage.completion && coverage.total {
                        if let Err(e) = u.validate() {
                            tracing::warn!(
                                "Streaming usage chunk has inconsistent token counts: {}. Retaining reported components.",
                                e
                            );
                        }
                    }
                    if coverage.prompt {
                        usage.prompt_tokens = usage.prompt_tokens.max(u.prompt_tokens);
                        cumulative_coverage.prompt = true;
                    }
                    if coverage.completion {
                        usage.completion_tokens = usage.completion_tokens.max(u.completion_tokens);
                        cumulative_coverage.completion = true;
                    }
                    if coverage.total {
                        raw_reported_total = raw_reported_total.max(u.total_tokens);
                        cumulative_coverage.total = true;
                    }
                    if let Some(r) = u.reasoning_tokens {
                        usage.reasoning_tokens = Some(usage.reasoning_tokens.unwrap_or(0).max(r));
                    }
                    usage.completion_tokens_details =
                        crate::api::types::merge_completion_details_max(
                            usage.completion_tokens_details.as_ref(),
                            u.completion_tokens_details.as_ref(),
                        );
                    usage.prompt_tokens_details = crate::api::types::merge_prompt_details_max(
                        usage.prompt_tokens_details.as_ref(),
                        u.prompt_tokens_details.as_ref(),
                    );
                    if let Some(c) = u.cost.filter(|c| c.is_finite() && *c >= 0.0) {
                        usage.cost = Some(usage.cost.unwrap_or(0.0).max(c));
                    }
                }
                StreamChunk::Logprobs(lp) => {
                    saw_events = true;
                    if let Some(existing) = &mut logprobs {
                        merge_logprobs(existing, lp);
                    } else {
                        logprobs = Some(lp);
                    }
                }
                StreamChunk::FinishReason(reason) => {
                    saw_events = true;
                    finish_reason = Some(reason);
                }
                StreamChunk::ExecutionAttribution(attr) => {
                    saw_events = true;
                    latest_execution_attribution = Some(attr);
                }
                StreamChunk::Error(msg) => {
                    // Typed error (AGENTS.md rule 3): a provider error event
                    // mid-stream is a protocol failure, same family as the
                    // zero-events Parse error below — not an untyped anyhow.
                    return Err(ApiError::Parse(format!(
                        "Provider streamed an error mid-response: {msg}"
                    ))
                    .into());
                }
                StreamChunk::Done => {
                    saw_done = true;
                    break;
                }
            }
        }

        // A stream that produced zero parsed SSE events and no [DONE] marker
        // is not an empty completion — it is a protocol violation (e.g. a
        // proxy answering 200 with an HTML error page). Fail typed instead of
        // returning a clean-looking empty response.
        if !saw_done && !saw_events && content.is_empty() {
            return Err(ApiError::Parse(
                "stream ended with zero SSE events and no [DONE] marker \
                 (possible non-SSE error page from a proxy)"
                    .to_string(),
            )
            .into());
        }

        // A stream that produced events but never reached an accepted
        // terminal indication — the [DONE] sentinel or a provider
        // `finish_reason` on the final choice — is TRUNCATED, not complete.
        // Accepting it as `Ok` hands the caller half-written prose or a
        // partial tool call with `finish_reason=None` (2026-09-21 review,
        // P2: a mock that sent one content event and closed returned
        // `Ok(content="The incomplete answer is", finish_reason=None)` and
        // the runtime synthesized "stream_end"). Fail with the same typed
        // protocol-violation family as the zero-events case: the accumulated
        // usage survives in the attempt ledger (`UsageLedger` charges each
        // usage chunk as it arrives) and is echoed in the message below, so
        // truncated billable work is not silently dropped.
        if !saw_done && finish_reason.is_none() {
            return Err(ApiError::Parse(format!(
                "stream ended before an accepted terminal indication (no [DONE], no finish_reason): \
                 truncated after {} content chars / {} reasoning chars / {} tool call(s); \
                 usage retained (prompt={}, completion={})",
                content.len(),
                reasoning.len(),
                tool_calls.len(),
                usage.prompt_tokens,
                usage.completion_tokens,
            ))
            .into());
        }

        usage.total_tokens = if cumulative_coverage.total {
            raw_reported_total
        } else {
            0
        };

        if cumulative_coverage.prompt && cumulative_coverage.completion && cumulative_coverage.total
        {
            if let Err(e) = usage.validate() {
                tracing::warn!(
                    "Final streamed usage has inconsistent token counts: {}. Retaining reported components.",
                    e
                );
            }
        }

        let estimated_reasoning_tokens = (!reasoning.is_empty())
            .then(|| crate::token_count::estimate_content_tokens(&reasoning))
            .filter(|&est| est > 0);
        let winning_usage = {
            let mut u = usage;
            if u.reported_reasoning_tokens().is_none() {
                u.estimated_reasoning_tokens = estimated_reasoning_tokens;
            }
            u
        };

        let mut winning_prompt_floor_verified = None;
        if let Some((mut raw_prompt_usage, raw_prompt_covered)) = latest_raw_prompt_snapshot
            .or_else(|| {
                latest_raw_usage
                    .filter(|(u, cov)| cov.prompt || !u.has_any_tokens())
                    .map(|(u, cov)| (u, cov.prompt))
            })
        {
            if raw_prompt_usage.reported_reasoning_tokens().is_none() {
                raw_prompt_usage.estimated_reasoning_tokens = estimated_reasoning_tokens;
            }
            if let Some(floor) = expected_prompt_floor {
                let effective_p = if raw_prompt_covered {
                    raw_prompt_usage.effective_prompt_tokens_for_floor()
                } else {
                    0
                };
                let ok = raw_prompt_covered && raw_prompt_usage.verifies_prompt_floor(floor);
                winning_prompt_floor_verified = Some(ok);
                if !ok {
                    warn!(
                        reported_prompt_tokens = raw_prompt_usage.prompt_tokens,
                        provider_reported_prompt = raw_prompt_covered,
                        effective_prompt_tokens = effective_p,
                        expected_prompt_floor = floor,
                        "Collected stream response failed prompt-floor verification"
                    );
                    if !degrade_on_prompt_floor_violation {
                        return Err(ApiError::PromptFloorViolation {
                            effective_prompt_tokens: effective_p,
                            expected_floor: floor,
                        }
                        .into());
                    }
                }
            }
        }

        let mut final_usage = winning_usage;
        let mut final_coverage = cumulative_coverage;
        if !prior_attempts.is_empty() {
            let prior_usage = super::usage::aggregate_receipts(&prior_attempts);
            let prior_missing_total = prior_attempts
                .iter()
                .any(super::usage::UsageReceipt::has_unreported_total);
            super::usage::add_response_usage(&mut final_usage, &prior_usage);
            if !cumulative_coverage.total || prior_missing_total {
                final_usage.total_tokens = 0;
            }
            final_coverage =
                final_coverage.intersect(super::usage::receipt_coverage(&prior_attempts));
        }

        Ok((
            ChatResponse {
                id: "streamed".to_string(),
                object: "chat.completion".to_string(),
                created: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                model: "unknown".to_string(),
                choices: vec![Choice {
                    index: 0,
                    message: Message {
                        role: "assistant".to_string(),
                        content: content.into(),
                        reasoning_content: if reasoning.is_empty() {
                            None
                        } else {
                            Some(reasoning.clone())
                        },
                        tool_calls: if tool_calls.is_empty() {
                            None
                        } else {
                            Some(tool_calls)
                        },
                        tool_call_id: None,
                        name: None,
                    },
                    reasoning_content: None,
                    // Keep `None` when the stream never reported a finish reason;
                    // callers map `None` to "unknown" where a label is required.
                    finish_reason,
                    logprobs,
                }],
                usage: final_usage,
                effective_max_tokens,
                max_tokens_clamped,
                execution_attribution: latest_execution_attribution,
            },
            final_coverage,
            winning_prompt_floor_verified,
        ))
    }
}

/// Incremental `O(N)` Server-Sent Events (SSE) line & event decoder.
///
/// Scans each incoming byte slice once for `\n` (`0x0A`), stripping a trailing
/// `\r` (`0x0D`) per line so `\r\n` split across arbitrary chunk boundaries is
/// normalized without whole-buffer `.replace("\r\n", "\n")` or quadratic
/// rescanning. Multi-byte UTF-8 codepoints split across chunk boundaries are
/// reassembled inside `current_line` (since `\n` and `\r` are `< 0x80` and
/// never appear as UTF-8 continuation bytes) and decoded once per line.
#[derive(Debug)]
pub(crate) struct IncrementalSseDecoder {
    current_line: Vec<u8>,
    event_buf: String,
    max_line_bytes: usize,
    max_event_bytes: usize,
}

impl IncrementalSseDecoder {
    pub(crate) fn new(max_line_bytes: usize, max_event_bytes: usize) -> Self {
        Self {
            current_line: Vec::new(),
            event_buf: String::new(),
            max_line_bytes: max_line_bytes.max(1),
            max_event_bytes: max_event_bytes.max(1),
        }
    }

    fn emit_decoded_line(
        raw_line: &[u8],
        event_buf: &mut String,
        out_events: &mut Vec<String>,
        max_line_bytes: usize,
        max_event_bytes: usize,
    ) -> std::result::Result<(), ApiError> {
        let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if raw_line.len() > max_line_bytes {
            return Err(ApiError::Parse(format!(
                "provider SSE line exceeded the {max_line_bytes}-byte single-line limit"
            )));
        }
        if raw_line.is_empty() {
            if !event_buf.is_empty() {
                out_events.push(std::mem::take(event_buf));
            }
            return Ok(());
        }
        if raw_line.starts_with(b":") {
            // SSE comment line — ignored per specification; skipping here
            // prevents an unbounded keep-alive comment flood from growing
            // `event_buf`.
            return Ok(());
        }
        let decoded = String::from_utf8_lossy(raw_line);
        let sep_len = usize::from(!event_buf.is_empty());
        let next_len = event_buf
            .len()
            .saturating_add(sep_len)
            .saturating_add(decoded.len());
        if next_len > max_event_bytes {
            return Err(ApiError::Parse(format!(
                "provider SSE event exceeded the {max_event_bytes}-byte event limit"
            )));
        }
        if sep_len > 0 {
            event_buf.push('\n');
        }
        event_buf.push_str(&decoded);
        Ok(())
    }

    pub(crate) fn push_bytes(
        &mut self,
        bytes: &[u8],
        out_events: &mut Vec<String>,
    ) -> std::result::Result<(), ApiError> {
        let mut cursor = 0usize;
        while cursor < bytes.len() {
            let slice = &bytes[cursor..];
            if let Some(rel_nl) = slice.iter().position(|&b| b == b'\n') {
                let fragment = &slice[..rel_nl];
                cursor += rel_nl + 1;
                if self.current_line.is_empty() {
                    Self::emit_decoded_line(
                        fragment,
                        &mut self.event_buf,
                        out_events,
                        self.max_line_bytes,
                        self.max_event_bytes,
                    )?;
                } else {
                    let projected = self.current_line.len().saturating_add(fragment.len());
                    let trailing_cr = usize::from(
                        fragment
                            .last()
                            .copied()
                            .or_else(|| self.current_line.last().copied())
                            == Some(b'\r'),
                    );
                    if projected.saturating_sub(trailing_cr) > self.max_line_bytes {
                        self.current_line.clear();
                        return Err(ApiError::Parse(format!(
                            "provider SSE line exceeded the {}-byte single-line limit",
                            self.max_line_bytes
                        )));
                    }
                    self.current_line.extend_from_slice(fragment);
                    let res = Self::emit_decoded_line(
                        &self.current_line,
                        &mut self.event_buf,
                        out_events,
                        self.max_line_bytes,
                        self.max_event_bytes,
                    );
                    self.current_line.clear();
                    res?;
                }
            } else {
                let projected = self.current_line.len().saturating_add(slice.len());
                let trailing_cr = usize::from(
                    slice
                        .last()
                        .copied()
                        .or_else(|| self.current_line.last().copied())
                        == Some(b'\r'),
                );
                if projected.saturating_sub(trailing_cr) > self.max_line_bytes {
                    self.current_line.clear();
                    return Err(ApiError::Parse(format!(
                        "provider SSE line exceeded the {}-byte single-line limit",
                        self.max_line_bytes
                    )));
                }
                self.current_line.extend_from_slice(slice);
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> std::result::Result<Option<String>, ApiError> {
        if !self.current_line.is_empty() {
            let mut trailing_events = Vec::new();
            let res = Self::emit_decoded_line(
                &self.current_line,
                &mut self.event_buf,
                &mut trailing_events,
                self.max_line_bytes,
                self.max_event_bytes,
            );
            self.current_line.clear();
            res?;
        }
        let trimmed = self.event_buf.trim();
        if trimmed.is_empty() {
            self.event_buf.clear();
            Ok(None)
        } else {
            let out = trimmed.to_string();
            self.event_buf.clear();
            Ok(Some(out))
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn append_utf8_chunk(buffer: &mut String, pending: &mut Vec<u8>, bytes: &[u8]) {
    pending.extend_from_slice(bytes);

    loop {
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                buffer.push_str(valid);
                pending.clear();
                return;
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0 {
                    let valid = std::str::from_utf8(&pending[..valid_up_to])
                        .expect("valid_up_to prefix must be valid utf-8");
                    buffer.push_str(valid);
                    pending.drain(..valid_up_to);
                    continue;
                }

                if let Some(error_len) = err.error_len() {
                    buffer.push('\u{FFFD}');
                    pending.drain(..error_len);
                    continue;
                }

                return;
            }
        }
    }
}

/// A chunk received from an SSE streaming response.
#[derive(Debug, Clone)]
pub enum StreamChunk {
    /// Text content
    Content(String),
    /// Reasoning/thinking content
    Reasoning(String),
    /// A tool call
    ToolCall(ToolCall),
    /// Incremental progress while a native tool call's arguments are streaming
    ToolCallProgress { name: String, delta: String },
    /// Token usage information and its field coverage
    Usage(Usage, super::usage::UsageCoverage),
    /// Log probabilities information for choice tokens
    Logprobs(serde_json::Value),
    /// The model's reported finish reason for this turn (e.g. `"stop"`,
    /// `"length"`, `"tool_calls"`).  Emitted at most once per stream when
    /// the backend includes it on the SSE choice; consumers that don't care
    /// can safely ignore it.
    FinishReason(String),
    /// Authoritative post-turn runtime execution attribution emitted on the
    /// terminal SSE chunk (reflecting any mid-prefill or mid-decode GPU->CPU fallback).
    ExecutionAttribution(types::RuntimeExecutionAttribution),
    /// The provider sent an error event mid-stream (e.g. an OpenAI-style
    /// `{"error": {...}}` object). Carries the error message.
    Error(String),
    /// Stream is complete
    Done,
}

/// Accumulates incremental tool call deltas from SSE streaming into complete ToolCall objects.
#[derive(Default)]
pub(crate) struct ToolCallAccumulator {
    /// In-progress tool calls keyed by index
    pending: std::collections::HashMap<usize, (String, String, String, String)>, // (id, type, name, args)
    /// Most recently seen tool name across incremental deltas
    last_name: String,
    /// Unflushed argument/name delta text since the last `take_progress` call
    progress_delta: String,
}

impl ToolCallAccumulator {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn take_progress(&mut self) -> Option<(String, String)> {
        if self.progress_delta.is_empty() {
            None
        } else {
            let delta = std::mem::take(&mut self.progress_delta);
            Some((self.last_name.clone(), delta))
        }
    }

    pub(crate) fn process_delta(&mut self, delta: &serde_json::Value) -> Option<types::ToolCall> {
        let index = delta.get("index").and_then(|v| v.as_u64())? as usize;
        let id = delta
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let call_type = delta
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let func = delta.get("function");
        let name = func
            .and_then(|f| f.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let args_chunk = func
            .and_then(|f| f.get("arguments"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let entry = if let Some(entry) = self.pending.get_mut(&index) {
            entry.3.push_str(&args_chunk);
            if !id.is_empty() {
                entry.0 = id;
            }
            if !call_type.is_empty() {
                entry.1 = call_type;
            }
            if !name.is_empty() {
                entry.2.push_str(&name);
            }
            (
                entry.0.clone(),
                entry.1.clone(),
                entry.2.clone(),
                entry.3.clone(),
            )
        } else {
            self.pending.insert(
                index,
                (
                    id.clone(),
                    call_type.clone(),
                    name.clone(),
                    args_chunk.clone(),
                ),
            );
            (id, call_type, name.clone(), args_chunk.clone())
        };

        // Emit the tool call as soon as all required fields are present and the
        // accumulated arguments form a complete JSON object. This allows the
        // agent to act on tool_calls mid-stream instead of only at stream end.
        let complete = !entry.0.is_empty()
            && !entry.2.is_empty()
            && serde_json::from_str::<serde_json::Value>(&entry.3).is_ok();
        if complete {
            self.pending.remove(&index);
            Some(types::ToolCall {
                id: entry.0,
                call_type: entry.1,
                function: types::ToolFunction {
                    name: entry.2,
                    arguments: entry.3,
                },
            })
        } else {
            if !entry.2.is_empty() {
                self.last_name = entry.2;
            }
            if !name.is_empty() {
                self.progress_delta.push_str(&name);
            }
            if !args_chunk.is_empty() {
                self.progress_delta.push_str(&args_chunk);
            }
            None
        }
    }

    pub(crate) fn flush(&mut self) -> Vec<types::ToolCall> {
        let mut calls: Vec<_> = self.pending.drain().collect();
        calls.sort_by_key(|(idx, _)| *idx);
        calls
            .into_iter()
            .map(|(_, (id, call_type, name, args))| {
                let arguments = if args.trim().is_empty() {
                    "{}".to_string()
                } else {
                    args
                };
                types::ToolCall {
                    id,
                    call_type,
                    function: types::ToolFunction { name, arguments },
                }
            })
            .filter(|tc| !tc.id.is_empty() && !tc.function.name.is_empty())
            .collect()
    }
}

/// Parse a Server-Sent Events (SSE) event, returning zero or more StreamChunks.
pub(crate) fn parse_sse_event(
    event: &str,
    accumulator: &mut ToolCallAccumulator,
) -> Vec<StreamChunk> {
    let mut chunks = Vec::new();

    // Collect the event's `data:` field values first. The SSE spec says a
    // multi-line data field is the lines JOINED by `\n` — a provider may
    // legally split one JSON payload across several `data:` lines. Try the
    // joined payload first; only if it is not valid JSON fall back to
    // parsing each line independently (the historical behavior, kept so
    // servers that pack several independent JSON objects into one event
    // keep working).
    let data_lines: Vec<String> = event
        .lines()
        .filter_map(|line| {
            // Strip the `data:` prefix. The SSE spec allows an optional single
            // leading space after the colon, so accept both `data: ...` and
            // `data:...`. A comment line starts with `:` (colon first), so it
            // will not match the `data:` prefix and is correctly ignored.
            let data = line.strip_prefix("data:")?;
            // SSE only strips a single optional leading space — do NOT trim
            // all whitespace, as that would alter the payload.
            Some(data.strip_prefix(' ').unwrap_or(data).to_string())
        })
        .collect();

    let payloads: Vec<String> = if data_lines.len() > 1 {
        let joined = data_lines.join("\n");
        if serde_json::from_str::<serde_json::Value>(&joined).is_ok() {
            vec![joined]
        } else {
            data_lines
        }
    } else {
        data_lines
    };

    for data in payloads {
        if data == "[DONE]" {
            for call in accumulator.flush() {
                chunks.push(StreamChunk::ToolCall(call));
            }
            chunks.push(StreamChunk::Done);
            return chunks;
        }

        let json = match serde_json::from_str::<serde_json::Value>(&data) {
            Ok(j) => j,
            Err(e) => {
                warn!("{}", format_sse_parse_warning(&e, &data));
                continue;
            }
        };

        if let Some(err) = json.get("error") {
            // Gateways can include billable usage with their terminal error.
            // Preserve it before the error causes collection to stop.
            if let Some(attr_val) = json.get("execution_attribution") {
                if !attr_val.is_null() {
                    if let Ok(attr) = serde_json::from_value::<types::RuntimeExecutionAttribution>(
                        attr_val.clone(),
                    ) {
                        chunks.push(StreamChunk::ExecutionAttribution(attr));
                    }
                }
            }

            if let Some(usage_val) = json.get("usage") {
                let coverage = super::usage::UsageCoverage::from_json(usage_val);
                if let Ok(usage) = serde_json::from_value::<Usage>(usage_val.clone()) {
                    chunks.push(StreamChunk::Usage(usage, coverage));
                }
            }
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| err.to_string());
            // A gateway can echo the key in a mid-stream error, and this text
            // becomes the run's error. Scrub it at the source, as
            // http_status_error does for HTTP-status bodies (review, 0.9.1).
            chunks.push(StreamChunk::Error(super::usage::redact_and_bound_preview(
                &msg, 512,
            )));
            continue;
        }

        let choice = json.get("choices").and_then(|c| c.get(0));
        let delta = choice.and_then(|c| c.get("delta"));

        if let Some(content) = delta
            .and_then(|d| d.get("content"))
            .and_then(|c| c.as_str())
        {
            if !content.is_empty() {
                chunks.push(StreamChunk::Content(content.to_string()));
            }
        }

        if let Some(reasoning) = delta
            .and_then(|d| d.get("reasoning_content").or_else(|| d.get("reasoning")))
            .and_then(|c| c.as_str())
        {
            if !reasoning.is_empty() {
                chunks.push(StreamChunk::Reasoning(reasoning.to_string()));
            }
        }

        if let Some(tool_calls) = delta
            .and_then(|d| d.get("tool_calls"))
            .and_then(|tc| tc.as_array())
        {
            for tc_delta in tool_calls {
                if let Some(completed) = accumulator.process_delta(tc_delta) {
                    chunks.push(StreamChunk::ToolCall(completed));
                }
            }
        }

        if let Some(finish) = choice
            .and_then(|c| c.get("finish_reason"))
            .and_then(|f| f.as_str())
        {
            for call in accumulator.flush() {
                chunks.push(StreamChunk::ToolCall(call));
            }
            if !finish.is_empty() {
                chunks.push(StreamChunk::FinishReason(finish.to_string()));
            }
        }

        if let Some(logprobs) = choice.and_then(|c| c.get("logprobs")).cloned() {
            if !logprobs.is_null() {
                chunks.push(StreamChunk::Logprobs(logprobs));
            }
        }

        if let Some(attr_val) = json.get("execution_attribution") {
            if !attr_val.is_null() {
                if let Ok(attr) =
                    serde_json::from_value::<types::RuntimeExecutionAttribution>(attr_val.clone())
                {
                    chunks.push(StreamChunk::ExecutionAttribution(attr));
                }
            }
        }

        if let Some(usage_val) = json.get("usage") {
            // SGLang emits `"usage": null` on chunks that carry no usage
            // report (observed on every content chunk of a streamed
            // qwen38-flash-next response). A null is "no usage here", not a
            // malformed report — skip it silently instead of logging a
            // warn-per-token that drowns the log (2026-09-21 review, P2.
            // Genuinely malformed usage values still warn below).
            if usage_val.is_null() {
                continue;
            }
            let coverage = super::usage::UsageCoverage::from_json(usage_val);
            match serde_json::from_value::<Usage>(usage_val.clone()) {
                Ok(u) => chunks.push(StreamChunk::Usage(u, coverage)),
                Err(e) => warn!("{}", format_sse_usage_parse_warning(&e, usage_val)),
            }
        }
    }
    chunks
}

pub(crate) const SSE_LOG_PREVIEW_MAX_CHARS: usize = 240;

pub(crate) fn format_sse_parse_warning(err: &serde_json::Error, data: &str) -> String {
    format!(
        "Failed to parse SSE data line as JSON: {} (data: {})",
        super::usage::redact_and_bound_preview(&err.to_string(), 200),
        super::usage::redact_and_bound_preview(data, SSE_LOG_PREVIEW_MAX_CHARS)
    )
}

pub(crate) fn format_sse_usage_parse_warning(
    err: &serde_json::Error,
    usage_val: &serde_json::Value,
) -> String {
    format!(
        "Failed to parse streamed usage ({}); token counts for this stream will be underreported (raw: {})",
        super::usage::redact_and_bound_preview(&err.to_string(), 200),
        super::usage::redact_and_bound_preview(&usage_val.to_string(), SSE_LOG_PREVIEW_MAX_CHARS)
    )
}

/// Merge streaming logprobs chunk into accumulated logprobs structure.
/// OpenAI / SGLang streaming logprobs typically provide choices[0].logprobs with
/// a "content" (and optional "refusal") array containing per-token logprob records.
pub(crate) fn merge_logprobs(existing: &mut serde_json::Value, new_val: serde_json::Value) {
    match (existing, new_val) {
        (serde_json::Value::Object(target_map), serde_json::Value::Object(source_map)) => {
            for (k, v) in source_map {
                match target_map.get_mut(&k) {
                    Some(serde_json::Value::Array(target_arr)) => {
                        if let serde_json::Value::Array(source_arr) = v {
                            target_arr.extend(source_arr);
                        } else {
                            target_arr.push(v);
                        }
                    }
                    Some(existing_val) => {
                        *existing_val = v;
                    }
                    None => {
                        target_map.insert(k, v);
                    }
                }
            }
        }
        (serde_json::Value::Array(target_arr), serde_json::Value::Array(source_arr)) => {
            target_arr.extend(source_arr);
        }
        (target, src) => {
            *target = src;
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/api/streaming/streaming_test.rs"]
mod tests;

#[cfg(test)]
mod sse_redaction_tests {
    use super::*;

    #[test]
    fn malformed_sse_and_usage_warnings_redact_all_secret_classes_and_bound_length() {
        let raw_sse = format!(
            "{{\"broken\": \"sk-or-v1-1234567890abcdef\", \"gh\": \"ghp_1234567890abcdef\", \
             \"hdr\": \"Bearer secret_bearer_99\", \"url\": \"https://user:secret@host/v1?api_key=xyz\", \
             \"flag\": \"--token=secret123\", \"pad\": \"{}\"",
            "🔥".repeat(400)
        );
        let err = serde_json::from_str::<serde_json::Value>(&raw_sse).unwrap_err();
        let warn_msg = format_sse_parse_warning(&err, &raw_sse);

        for leaked in [
            "1234567890abcdef",
            "secret_bearer_99",
            "user:secret",
            "api_key=xyz",
            "secret123",
        ] {
            assert!(
                !warn_msg.contains(leaked),
                "SSE parse warning leaked `{leaked}`: {warn_msg}"
            );
        }
        assert!(warn_msg.contains("[REDACTED]"), "{warn_msg}");
        assert!(warn_msg.ends_with("…[truncated])"), "{warn_msg}");

        // Also exercise parse_sse_event directly on malformed line and mid-stream error URL/token.
        let mut acc = ToolCallAccumulator::new();
        let chunks = parse_sse_event(&format!("data: {raw_sse}"), &mut acc);
        assert!(chunks.is_empty());

        let err_event = "data: {\"error\":{\"message\":\"upstream https://user:secret@host/v1?api_key=xyz rejected Bearer my_bearer_secret and --token=secret123\"}}";
        let err_chunks = parse_sse_event(err_event, &mut acc);
        let StreamChunk::Error(scrubbed_err) = &err_chunks[0] else {
            panic!("expected StreamChunk::Error, got {err_chunks:?}");
        };
        for leaked in [
            "user:secret",
            "api_key=xyz",
            "my_bearer_secret",
            "secret123",
        ] {
            assert!(!scrubbed_err.contains(leaked), "{scrubbed_err}");
        }
        assert!(scrubbed_err.contains("[REDACTED]"), "{scrubbed_err}");

        let bad_usage = serde_json::json!({
            "prompt_tokens": "not_a_number_sk-1234567890abcdef_https://user:secret@host/v1?api_key=xyz",
            "pad": "x".repeat(400),
        });
        let u_err = serde_json::from_value::<Usage>(bad_usage.clone()).unwrap_err();
        let u_warn = format_sse_usage_parse_warning(&u_err, &bad_usage);
        assert!(!u_warn.contains("1234567890abcdef"), "{u_warn}");
        assert!(!u_warn.contains("user:secret"), "{u_warn}");
        assert!(!u_warn.contains("api_key=xyz"), "{u_warn}");
        assert!(u_warn.ends_with("…[truncated])"), "{u_warn}");
    }

    #[test]
    fn incremental_sse_decoder_handles_bytewise_split_crlf_multibyte_utf8_comments_and_multiline() {
        let stream = concat!(
            ": keep-alive comment\r\n",
            "data: {\r\n",
            "data: \"choices\":[{\"delta\":{\"content\":\"héllo 🦀\"}}]\r\n",
            "data: }\r\n",
            "\r\n",
            ": second comment\n",
            "data: [DONE]\r\n",
            "\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"tail\"}}]}"
        );

        let mut decoder = IncrementalSseDecoder::new(256, 4096);
        let mut events = Vec::new();
        // Feed 1 byte at a time to split every `\r\n`, `\r\n\r\n`, and 4-byte UTF-8 sequence.
        for &b in stream.as_bytes() {
            decoder
                .push_bytes(std::slice::from_ref(&b), &mut events)
                .expect("1-byte incremental SSE push should succeed");
        }
        assert_eq!(events.len(), 2);

        let mut acc = ToolCallAccumulator::new();
        let first_chunks = parse_sse_event(&events[0], &mut acc);
        assert!(
            matches!(&first_chunks[0], StreamChunk::Content(text) if text == "héllo 🦀"),
            "unexpected chunks: {first_chunks:?}"
        );

        let second_chunks = parse_sse_event(&events[1], &mut acc);
        assert!(matches!(&second_chunks[0], StreamChunk::Done));

        let trailing = decoder
            .finish()
            .expect("trailing finish")
            .expect("expected trailing unterminated event");
        let tail_chunks = parse_sse_event(&trailing, &mut acc);
        assert!(matches!(&tail_chunks[0], StreamChunk::Content(text) if text == "tail"));
    }

    #[test]
    fn incremental_sse_decoder_rejects_newline_free_single_line_flood_fail_closed() {
        let mut decoder = IncrementalSseDecoder::new(64, 1024);
        let mut events = Vec::new();
        decoder
            .push_bytes(&b"data: "[..], &mut events)
            .expect("prefix within line cap");
        let err = decoder
            .push_bytes(&[b'a'; 60], &mut events)
            .expect_err("66-byte newline-free line must exceed 64-byte single-line cap");
        assert!(
            matches!(
                &err,
                ApiError::Parse(msg)
                    if msg == "provider SSE line exceeded the 64-byte single-line limit"
            ),
            "unexpected error: {err:?}"
        );
    }

    #[tokio::test]
    async fn streaming_response_defaults_to_64mib_cap_and_enforces_single_line_cap() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let body = format!("data: {}", "x".repeat(200));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let response = reqwest::get(format!("http://{addr}")).await.unwrap();
        let stream = StreamingResponse::new(response, Duration::from_secs(5), None);
        assert_eq!(
            stream.response_byte_limit(),
            DEFAULT_MAIN_STREAM_RESPONSE_BYTE_LIMIT
        );
        let err = stream
            .with_max_sse_line_bytes(64)
            .collect()
            .await
            .expect_err("newline-free stream over single-line cap must fail closed");
        let parse_msg = err
            .chain()
            .find_map(|c| match c.downcast_ref::<ApiError>() {
                Some(ApiError::Parse(m)) => Some(m.as_str()),
                _ => None,
            });
        assert_eq!(
            parse_msg,
            Some("provider SSE line exceeded the 64-byte single-line limit"),
            "unexpected error: {err:?}"
        );
        server.await.unwrap();
    }
}
