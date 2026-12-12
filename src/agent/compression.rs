//! Three-Layer Context Compression System
//!
//! Provides tiered context compression to keep long sessions viable with local models:
//!
//! 1. **MicroCompact** (local, no API call): Strips old tool outputs and reasoning blocks
//! 2. **AutoCompact** (automatic trigger): Uses LLM to generate summaries at threshold
//! 3. **FullCompact** (nuclear option): Compresses entire conversation with file re-injection

use crate::api::client::SideCall;
use crate::api::types::Message;
#[cfg(test)]
use crate::api::types::MessageContent;
use crate::api::ApiClient;
use anyhow::Result;
use std::collections::VecDeque;
use tracing::{debug, info, warn};

/// Output budget for the compaction summary side calls (also the automatic
/// `ContextCompressor::compress_with_task` summary).
pub(crate) const COMPACT_SUMMARY_MAX_TOKENS: usize = 8192;

/// Compression method used
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionMethod {
    Micro,
    Auto,
    Full,
}

impl std::fmt::Display for CompressionMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompressionMethod::Micro => write!(f, "MicroCompact"),
            CompressionMethod::Auto => write!(f, "AutoCompact"),
            CompressionMethod::Full => write!(f, "FullCompact"),
        }
    }
}

/// Metrics from a compression operation
#[derive(Debug, Clone)]
pub struct CompressionMetrics {
    pub method: CompressionMethod,
    pub tokens_before: usize,
    pub tokens_after: usize,
    pub tokens_saved: usize,
    pub messages_before: usize,
    pub messages_after: usize,
    pub duration_ms: u64,
    /// LLM prompt tokens consumed by the summarizer call (0 for local Micro path).
    pub llm_input_tokens: usize,
    /// LLM completion tokens consumed by the summarizer call (0 for local Micro path).
    pub llm_output_tokens: usize,
    /// Optional explicit budget ceiling requested by the caller, if any.
    pub budget_target: Option<usize>,
    /// Whether `tokens_after` actually met `budget_target` (`None` when unconstrained).
    pub fits_budget: Option<bool>,
}

impl CompressionMetrics {
    pub fn new(
        method: CompressionMethod,
        tokens_before: usize,
        tokens_after: usize,
        messages_before: usize,
        messages_after: usize,
        duration_ms: u64,
    ) -> Self {
        let tokens_saved = tokens_before.saturating_sub(tokens_after);
        Self {
            method,
            tokens_before,
            tokens_after,
            tokens_saved,
            messages_before,
            messages_after,
            duration_ms,
            llm_input_tokens: 0,
            llm_output_tokens: 0,
            budget_target: None,
            fits_budget: None,
        }
    }

    pub fn with_budget_target(mut self, target: Option<usize>) -> Self {
        self.budget_target = target;
        self.fits_budget = target.map(|b| self.tokens_after <= b);
        self
    }

    pub fn summary(&self) -> String {
        let budget_note = match (self.budget_target, self.fits_budget) {
            (Some(target), Some(false)) => format!(" [budget {target} exceeded]"),
            _ => String::new(),
        };
        format!(
            "{}: Saved {} tokens ({} → {}){}, {} messages → {} (in {}ms)",
            self.method,
            self.tokens_saved,
            self.tokens_before,
            self.tokens_after,
            budget_note,
            self.messages_before,
            self.messages_after,
            self.duration_ms
        )
    }

    /// Set the LLM token cost from the summarizer call (builder-style).
    pub fn with_llm_tokens(mut self, input: usize, output: usize) -> Self {
        self.llm_input_tokens = input;
        self.llm_output_tokens = output;
        self
    }
}

/// Configuration for AutoCompact
#[derive(Debug, Clone)]
pub struct AutoCompactConfig {
    /// Token threshold as percentage of context window (default: 80%)
    pub token_threshold: usize,
    /// Reserve buffer in tokens (default: 13K)
    pub reserve_buffer: usize,
    /// Maximum tokens for summary (default: 20K)
    pub max_summary_tokens: usize,
    /// Max consecutive failures before circuit breaker (default: 3)
    pub max_consecutive_failures: usize,
    /// Cooldown in seconds before an open circuit breaker allows a half-open retry (default: 300s)
    pub circuit_cooldown_secs: u64,
}

impl Default for AutoCompactConfig {
    fn default() -> Self {
        Self {
            token_threshold: 80, // 80% of context window
            reserve_buffer: 13_000,
            max_summary_tokens: 20_000,
            max_consecutive_failures: 3,
            circuit_cooldown_secs: 300,
        }
    }
}

/// Manager for automatic compression with circuit breaker
pub struct AutoCompactManager {
    config: AutoCompactConfig,
    consecutive_failures: usize,
    circuit_open: bool,
    circuit_opened_at: Option<std::time::Instant>,
    last_compression: Option<CompressionMetrics>,
}

impl AutoCompactManager {
    pub fn new(config: AutoCompactConfig) -> Self {
        Self {
            config,
            consecutive_failures: 0,
            circuit_open: false,
            circuit_opened_at: None,
            last_compression: None,
        }
    }

    pub fn with_threshold(percentage: usize) -> Self {
        let config = AutoCompactConfig {
            token_threshold: percentage,
            ..Default::default()
        };
        Self::new(config)
    }

    /// Check if compression should trigger based on token count.
    /// When the circuit breaker is open, allows a half-open probe once
    /// `circuit_cooldown_secs` has elapsed since the breaker opened.
    pub fn should_compress(&self, current_tokens: usize, context_window: usize) -> bool {
        if self.circuit_open {
            let cooldown_elapsed = self.circuit_opened_at.is_some_and(|opened_at| {
                opened_at.elapsed()
                    >= std::time::Duration::from_secs(self.config.circuit_cooldown_secs)
            });
            if !cooldown_elapsed {
                debug!("Circuit breaker open, skipping auto-compression");
                return false;
            }
            debug!("AutoCompact circuit breaker cooldown elapsed; allowing half-open probe");
        }

        let threshold = (context_window * self.config.token_threshold) / 100;
        current_tokens >= threshold
    }

    /// Record a successful compression (closes the circuit breaker if half-open).
    pub fn record_success(&mut self, metrics: CompressionMetrics) {
        self.consecutive_failures = 0;
        self.circuit_open = false;
        self.circuit_opened_at = None;
        self.last_compression = Some(metrics);
    }

    /// Record a failed compression
    pub fn record_failure(&mut self) {
        self.consecutive_failures += 1;
        if self.consecutive_failures >= self.config.max_consecutive_failures {
            self.circuit_open = true;
            self.circuit_opened_at = Some(std::time::Instant::now());
            warn!(
                "AutoCompact circuit breaker opened after {} consecutive failures",
                self.consecutive_failures
            );
        }
    }

    /// Reset the circuit breaker
    pub fn reset_circuit(&mut self) {
        self.circuit_open = false;
        self.circuit_opened_at = None;
        self.consecutive_failures = 0;
    }

    pub fn is_circuit_open(&self) -> bool {
        self.circuit_open
            && !self.circuit_opened_at.is_some_and(|opened_at| {
                opened_at.elapsed()
                    >= std::time::Duration::from_secs(self.config.circuit_cooldown_secs)
            })
    }

    pub fn last_compression(&self) -> Option<&CompressionMetrics> {
        self.last_compression.as_ref()
    }
}

/// Tracks which files were accessed in recent tool calls
#[derive(Debug, Clone)]
pub struct FileAccessTracker {
    /// Recent file accesses (path, timestamp)
    recent_accesses: VecDeque<(String, std::time::Instant)>,
    /// Maximum number of tool calls to track
    max_tracked_calls: usize,
}

impl Default for FileAccessTracker {
    fn default() -> Self {
        Self::new(20)
    }
}

impl FileAccessTracker {
    pub fn new(max_tracked_calls: usize) -> Self {
        Self {
            recent_accesses: VecDeque::with_capacity(max_tracked_calls),
            max_tracked_calls,
        }
    }

    /// Record a file read access
    pub fn record_access(&mut self, path: &str) {
        let now = std::time::Instant::now();

        // Remove existing entry for this path to update timestamp
        self.recent_accesses.retain(|(p, _)| p != path);

        // Add new entry
        self.recent_accesses.push_back((path.to_string(), now));

        // Trim to max size
        while self.recent_accesses.len() > self.max_tracked_calls {
            self.recent_accesses.pop_front();
        }
    }

    /// Get the N most recently accessed file paths
    pub fn get_recent_files(&self, n: usize) -> Vec<String> {
        self.recent_accesses
            .iter()
            .rev()
            .take(n)
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Get all tracked file paths with their age
    pub fn get_tracked_files(&self) -> Vec<(String, std::time::Duration)> {
        let now = std::time::Instant::now();
        self.recent_accesses
            .iter()
            .map(|(p, t)| (p.clone(), now.duration_since(*t)))
            .collect()
    }

    pub fn clear(&mut self) {
        self.recent_accesses.clear();
    }

    pub fn len(&self) -> usize {
        self.recent_accesses.len()
    }

    pub fn is_empty(&self) -> bool {
        self.recent_accesses.is_empty()
    }
}

/// Token count of a message for compression sizing. Content, reasoning,
/// images, and tool calls are MEASURED (AGENTS.md rule 4:
/// `crate::token_count::estimate_message_tokens`, never heuristics).
fn estimate_tokens(msg: &Message) -> usize {
    crate::token_count::estimate_message_tokens(msg)
}

/// MicroCompact: Fast local compression with no API call
///
/// - Strips old tool outputs from conversation
/// - Removes thinking/reasoning blocks older than N turns
/// - Keeps last 10 message pairs minimum
/// - Zero latency, runs synchronously
pub fn micro_compact(messages: &mut Vec<Message>) -> CompressionMetrics {
    micro_compact_with_budget(messages, None)
}

pub fn micro_compact_with_budget(
    messages: &mut Vec<Message>,
    max_context_tokens: Option<usize>,
) -> CompressionMetrics {
    let start = std::time::Instant::now();
    let tokens_before = messages.iter().map(estimate_tokens).sum::<usize>();
    let messages_before = messages.len();

    if messages.len() <= 12 {
        // Not enough messages to compress meaningfully; still enforce budget
        // if an explicit `max_context_tokens` ceiling was requested.
        if let Some(budget) = max_context_tokens {
            super::result_compaction::trim_kept_tool_results_to_budget(messages, budget);
        }
        let tokens_after = messages.iter().map(estimate_tokens).sum::<usize>();
        return CompressionMetrics::new(
            CompressionMethod::Micro,
            tokens_before,
            tokens_after,
            messages_before,
            messages.len(),
            start.elapsed().as_millis() as u64,
        )
        .with_budget_target(max_context_tokens);
    }

    // Keep system message + last 10 pairs (20 messages) + user messages for context
    const MIN_MESSAGES_TO_KEEP: usize = 22;

    // Preserve the system message BY ROLE — the first message is not
    // guaranteed to BE the system prompt (bootstrap noise can precede it),
    // mirroring the hardened compaction path.
    let system_msg = messages
        .iter()
        .find(|m| m.role == "system")
        .cloned()
        .or_else(|| messages.first().cloned());
    let keep_start = messages.len().saturating_sub(MIN_MESSAGES_TO_KEEP);

    // Early return if there's nothing meaningful to compress; still enforce
    // `max_context_tokens` when explicitly requested (13..=23 message band).
    if keep_start <= 1 {
        if let Some(budget) = max_context_tokens {
            super::result_compaction::trim_kept_tool_results_to_budget(messages, budget);
        }
        let tokens_after = messages.iter().map(estimate_tokens).sum::<usize>();
        return CompressionMetrics::new(
            CompressionMethod::Micro,
            tokens_before,
            tokens_after,
            messages_before,
            messages.len(),
            start.elapsed().as_millis() as u64,
        )
        .with_budget_target(max_context_tokens);
    }

    // Process messages to compress
    // Ensure valid range - if keep_start <= 1, there's nothing to compress
    let to_compress = if keep_start > 1 {
        &messages[1..keep_start]
    } else {
        &[]
    };
    let recent = &messages[keep_start..];

    // Build new message list
    let mut compressed = Vec::new();

    // Always keep system message
    if let Some(sys) = system_msg {
        compressed.push(sys);
    }

    let summary_msg = if !to_compress.is_empty() {
        let old_user_count = to_compress.iter().filter(|m| m.role == "user").count();
        let old_assistant_count = to_compress.iter().filter(|m| m.role == "assistant").count();
        let old_tool_count = to_compress.iter().filter(|m| m.role == "tool").count();

        let summary = format!(
            "[MICRO-COMPACT: {} earlier messages omitted without LLM summary ({} user, {} assistant, {} tool results). \
             Earlier conversation details are NOT in context; check the work ledger or re-read files before citing.]",
            to_compress.len(),
            old_user_count,
            old_assistant_count,
            old_tool_count
        );
        Some(Message::user(summary))
    } else {
        None
    };

    let mut cleaned_recent = Vec::with_capacity(recent.len());
    // Add recent messages cleanly: leave kept tool bodies intact when the
    // post-drop history fits `max_context_tokens` (`AGENTS.md` Rule 4).
    for (i, msg) in recent.iter().enumerate() {
        let mut cleaned = msg.clone();

        // Strip reasoning from older messages in the "recent" section
        // Keep reasoning for the last 2 exchanges
        let is_recent = i >= recent.len().saturating_sub(4);
        if !is_recent {
            cleaned.reasoning_content = None;
        }

        cleaned_recent.push(cleaned);
    }

    // Preserve the ORIGINAL TASK — the first user message after the system
    // prompt. `to_compress` slices `&messages[1..keep_start]` away, which
    // destroys the user's initial prompt on a long run; pin it right after
    // the system message so the model never loses its root objective.
    if let Some(task) = super::Agent::original_task_anchor(messages) {
        if !recent
            .iter()
            .any(|r| r.content.text() == task.content.text())
        {
            match max_context_tokens {
                Some(budget) => {
                    let msg_overhead = estimate_tokens(&Message::user(""));
                    let fixed_tokens = compressed
                        .iter()
                        .map(estimate_tokens)
                        .sum::<usize>()
                        .saturating_add(summary_msg.as_ref().map_or(0, estimate_tokens))
                        .saturating_add(cleaned_recent.iter().map(estimate_tokens).sum::<usize>())
                        .saturating_add(msg_overhead);
                    let task_room = budget.saturating_sub(fixed_tokens);
                    if let Some(pinned) = super::context_management::render_task_anchor_within_room(
                        task.content.text(),
                        task_room,
                    ) {
                        compressed.push(Message::user(pinned));
                    }
                }
                None => {
                    compressed.push(Message::user(super::context_management::task_anchor_text(
                        task.content.text(),
                    )));
                }
            }
        }
    }

    if let Some(summary) = summary_msg {
        compressed.push(summary);
    }
    compressed.extend(cleaned_recent);

    // The recent window can open on a `role: "tool"` message whose matching
    // assistant tool_call was compacted away, and can hold an assistant
    // `tool_calls` message whose results never landed — providers 400 on
    // both. Enforce the same tool-call pairing invariants as the hardened
    // compaction path so the post-compaction list is always API-valid.
    let mut sanitized = super::Agent::apply_tool_call_pair_invariants(compressed);

    // Only if the post-drop history still exceeds `max_context_tokens`, trim
    // kept tool results by the measured excess with omitted-span and re-read
    // instructions (`truncate_result`), rather than imposing a 500-char cap.
    if let Some(budget) = max_context_tokens {
        super::result_compaction::trim_kept_tool_results_to_budget(&mut sanitized, budget);
    }

    let tokens_after = sanitized.iter().map(estimate_tokens).sum::<usize>();
    let messages_after = sanitized.len();

    let metrics = CompressionMetrics::new(
        CompressionMethod::Micro,
        tokens_before,
        tokens_after,
        messages_before,
        messages_after,
        start.elapsed().as_millis() as u64,
    )
    .with_budget_target(max_context_tokens);

    *messages = sanitized;
    metrics
}

/// AutoCompact: Automatic compression using LLM summarization
///
/// - Uses LLM to generate summary via API call
/// - Replaces old messages with summary message
/// - Uses cheapest available model if configured
pub async fn auto_compact(
    client: &ApiClient,
    messages: &mut Vec<Message>,
    config: &AutoCompactConfig,
) -> Result<CompressionMetrics> {
    auto_compact_cancelable(client, None, messages, config).await
}

pub(crate) async fn auto_compact_cancelable(
    client: &ApiClient,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    messages: &mut Vec<Message>,
    _config: &AutoCompactConfig,
) -> Result<CompressionMetrics> {
    let start = std::time::Instant::now();
    let tokens_before = messages.iter().map(estimate_tokens).sum::<usize>();
    let messages_before = messages.len();

    if messages.len() <= 8 {
        return Ok(CompressionMetrics::new(
            CompressionMethod::Auto,
            tokens_before,
            tokens_before,
            messages_before,
            messages_before,
            start.elapsed().as_millis() as u64,
        ));
    }

    // Keep system message and recent messages
    // Preserve the system message BY ROLE so a leading non-system bootstrap
    // line can never masquerade as (or displace) the real system prompt.
    let system_msg = messages
        .iter()
        .find(|m| m.role == "system")
        .cloned()
        .or_else(|| messages.first().cloned());
    let keep_recent = 6;
    let recent_start = messages.len().saturating_sub(keep_recent);
    let recent_msgs: Vec<Message> = messages[recent_start..].to_vec();
    let to_summarize = &messages[1..recent_start];

    if to_summarize.is_empty() {
        return Ok(CompressionMetrics::new(
            CompressionMethod::Auto,
            tokens_before,
            tokens_before,
            messages_before,
            messages_before,
            start.elapsed().as_millis() as u64,
        ));
    }

    // Build summary prompt with proportional Rule-4 budget
    let max_ctx = client.config().context_length;
    let reserve = COMPACT_SUMMARY_MAX_TOKENS.min(max_ctx / 2) + 512;
    let summarizer_input_budget = max_ctx.saturating_sub(reserve);
    let (formatted_messages, transcript_truncated) =
        super::context::format_messages_for_summarizer_with_meta(
            to_summarize,
            summarizer_input_budget,
        );

    let summary_content = format!(
        "Summarize the following conversation history concisely. \
         Preserve key facts, decisions, file paths, and action items. \
         Omit routine tool outputs unless they contain errors or important results.\n{}\n\n{}",
        super::context::PER_FILE_FINDINGS_INSTRUCTION,
        formatted_messages
    );

    let summary_request = vec![
        Message::system("You are a context summarizer. Compress conversation history while preserving critical information for task completion. Be concise."),
        Message::user(summary_content),
    ];

    // Call LLM for summary: a bounded side call (streamed, capped output,
    // lowered reasoning effort, 60 s wall cap — typed SideCallTimeout).
    let response = super::side_chat_cancelable(
        client,
        cancel,
        summary_request,
        SideCall::new("auto_compact_summary")
            .max_tokens(COMPACT_SUMMARY_MAX_TOKENS)
            .time_cap_secs(60),
    )
    .await?;

    let summary = response
        .choices
        .first()
        .map(|c| c.message.content.text().to_string())
        .unwrap_or_else(|| "[Context compression: conversation history]".to_string());

    // Build compressed message list
    let mut compressed = Vec::new();
    if let Some(sys) = system_msg {
        compressed.push(sys);
    }

    let auto_header = if transcript_truncated {
        format!(
            "[AUTO-COMPACT SUMMARY — {} earlier messages (summarizer transcript truncated to fit budget)]:\n{}",
            to_summarize.len(),
            summary
        )
    } else {
        format!(
            "[AUTO-COMPACT SUMMARY — {} earlier messages]:\n{}",
            to_summarize.len(),
            summary
        )
    };
    let auto_summary_msg = Message::user(auto_header);

    // Preserve the ORIGINAL TASK — the first user message after the system
    // prompt — so the LLM summary can't erase the root objective on a long
    // run (the anchor message lives inside `to_summarize` otherwise).
    if let Some(task) = super::Agent::original_task_anchor(messages) {
        if !recent_msgs
            .iter()
            .any(|r| r.content.text() == task.content.text())
        {
            let msg_overhead = estimate_tokens(&Message::user(""));
            let fixed_tokens = compressed
                .iter()
                .map(estimate_tokens)
                .sum::<usize>()
                .saturating_add(estimate_tokens(&auto_summary_msg))
                .saturating_add(recent_msgs.iter().map(estimate_tokens).sum::<usize>())
                .saturating_add(msg_overhead);
            let task_room = max_ctx.saturating_sub(fixed_tokens);
            if let Some(pinned) = super::context_management::render_task_anchor_within_room(
                task.content.text(),
                task_room,
            ) {
                compressed.push(Message::user(pinned));
            }
        }
    }

    compressed.push(auto_summary_msg);

    compressed.extend(recent_msgs);

    // The recent window may open on a `role: "tool"` message whose matching
    // assistant tool_call was summarized away, or hold an assistant with
    // dangling tool_calls — providers 400 on both. Enforce the same tool-call
    // pairing invariants as the hardened compaction path.
    let sanitized = super::Agent::apply_tool_call_pair_invariants(compressed);

    let tokens_after = sanitized.iter().map(estimate_tokens).sum::<usize>();
    let messages_after = sanitized.len();

    let metrics = CompressionMetrics::new(
        CompressionMethod::Auto,
        tokens_before,
        tokens_after,
        messages_before,
        messages_after,
        start.elapsed().as_millis() as u64,
    )
    .with_llm_tokens(
        response.usage.prompt_tokens,
        response.usage.completion_tokens,
    );

    *messages = sanitized;
    Ok(metrics)
}

/// FullCompact: Nuclear option for extreme context pressure
///
/// - Compresses entire conversation into single summary
/// - Re-injects recently accessed files
/// - Preserves active plans and skill schemas
/// - Leaves target budget post-compression
pub async fn full_compact(
    client: &ApiClient,
    messages: &mut Vec<Message>,
    file_tracker: &FileAccessTracker,
    target_budget: usize,
) -> Result<CompressionMetrics> {
    full_compact_with_safety(
        client,
        messages,
        file_tracker,
        target_budget,
        &crate::config::SafetyConfig::default(),
    )
    .await
}

async fn full_compact_with_safety(
    client: &ApiClient,
    messages: &mut Vec<Message>,
    file_tracker: &FileAccessTracker,
    target_budget: usize,
    safety: &crate::config::SafetyConfig,
) -> Result<CompressionMetrics> {
    full_compact_with_safety_cancelable(client, None, messages, file_tracker, target_budget, safety)
        .await
}

async fn full_compact_with_safety_cancelable(
    client: &ApiClient,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    messages: &mut Vec<Message>,
    file_tracker: &FileAccessTracker,
    target_budget: usize,
    safety: &crate::config::SafetyConfig,
) -> Result<CompressionMetrics> {
    let start = std::time::Instant::now();
    let tokens_before = messages.iter().map(estimate_tokens).sum::<usize>();
    let messages_before = messages.len();

    // Always preserve the system prompt (by role), the ORIGINAL TASK, and the
    // most recent user message. The nuclear compaction must not erase the
    // root objective either — the same anchor invariant as every other path.
    let system_msg = messages
        .iter()
        .find(|m| m.role == "system")
        .cloned()
        .or_else(|| messages.first().cloned());
    let last_user_msg = messages.iter().rev().find(|m| m.role == "user").cloned();

    if messages.len() <= 4 {
        super::result_compaction::trim_kept_tool_results_to_budget(messages, target_budget);
        let tokens_after = messages.iter().map(estimate_tokens).sum::<usize>();
        return Ok(CompressionMetrics::new(
            CompressionMethod::Full,
            tokens_before,
            tokens_after,
            messages_before,
            messages.len(),
            start.elapsed().as_millis() as u64,
        )
        .with_budget_target(Some(target_budget)));
    }

    // Build comprehensive summary prompt
    let summary_prompt = "Create a comprehensive but concise summary of this entire conversation. \
         Include: 1) Task goal and current status, 2) Key files modified/accessed, \
         3) Important decisions made, 4) Current blockers or next steps, \
         5) Any active plans or schemas in use."
        .to_string();

    let max_ctx = client.config().context_length;
    let reserve = COMPACT_SUMMARY_MAX_TOKENS.min(max_ctx / 2) + 512;
    let summarizer_input_budget = max_ctx.saturating_sub(reserve);
    let (formatted_conversation, transcript_truncated) =
        super::context::format_messages_for_summarizer_with_meta(messages, summarizer_input_budget);

    let summary_request = vec![
        Message::system("You are a comprehensive context summarizer. Preserve all critical information for continuing the task."),
        Message::user(format!("{}\n\nConversation:\n{}",
            summary_prompt,
            formatted_conversation
        )),
    ];

    // Get summary from LLM: a bounded side call (streamed, capped output,
    // lowered reasoning effort, 90 s wall cap — typed SideCallTimeout).
    let response = super::side_chat_cancelable(
        client,
        cancel,
        summary_request,
        SideCall::new("full_compact_summary")
            .max_tokens(COMPACT_SUMMARY_MAX_TOKENS)
            .time_cap_secs(90),
    )
    .await?;

    let summary = response
        .choices
        .first()
        .map(|c| c.message.content.text().to_string())
        .unwrap_or_else(|| "[Full context compression applied]".to_string());

    // Build new compressed context
    let mut compressed = Vec::new();

    // 1. System prompt
    if let Some(sys) = system_msg {
        compressed.push(sys);
    }

    // 2. Summary of the transcript the summarizer received (labeled honestly
    // when that transcript had to be shrunk to fit `summarizer_input_budget`).
    let summary_header = if transcript_truncated {
        "[FULL-COMPACT — Summary of truncated conversation transcript (input shrunk to fit summarizer budget)]"
    } else {
        "[FULL-COMPACT — Summary of conversation transcript]"
    };
    let summary_msg = Message::user(format!(
        "{summary_header}:\n{summary}\n\n[Recent files and context follow]"
    ));

    // 1b. Original task anchor — the nuclear compaction must not erase the
    // root objective either. The whole conversation becomes a summary, so
    // the anchor is the only verbatim trace of the original task that stays.
    let original_task = super::Agent::original_task_anchor(messages);
    let original_task_text = original_task.as_ref().map(|t| t.content.text().to_string());
    if let Some(task) = original_task {
        let already_preserved = last_user_msg
            .as_ref()
            .is_some_and(|u| u.content.text() == task.content.text());
        if !already_preserved {
            let msg_overhead = estimate_tokens(&Message::user(""));
            let fixed_tokens = compressed
                .iter()
                .map(estimate_tokens)
                .sum::<usize>()
                .saturating_add(estimate_tokens(&summary_msg))
                .saturating_add(last_user_msg.as_ref().map_or(0, estimate_tokens))
                .saturating_add(msg_overhead);
            let task_room = target_budget.saturating_sub(fixed_tokens);
            if let Some(pinned) = super::context_management::render_task_anchor_within_room(
                task.content.text(),
                task_room,
            ) {
                compressed.push(Message::user(pinned));
            }
        }
    }

    let summary_idx = compressed.len();
    compressed.push(summary_msg);

    // 3. Re-inject recently accessed files bounded to measured `target_budget`
    let recent_files = file_tracker.get_recent_files(5);
    let validator =
        crate::safety::path_validator::PathValidator::new(safety, super::current_project_root());
    let eligible_files: Vec<(String, String)> = recent_files
        .into_iter()
        .filter_map(|path| {
            let anchored = crate::tools::workspace_root::anchor(&path);
            validator.validate(&anchored).ok()?;
            let quoted_label = crate::safety::source_context::quote_untrusted_label(&path);
            Some((anchored, quoted_label))
        })
        .collect();

    if eligible_files.is_empty() {
        // No eligible recent files will follow; avoid leaving a dangling promise
        // when no trailing user message follows either.
        let last_user_follows = last_user_msg
            .as_ref()
            .is_some_and(|u| compressed.last().map(|m| m.content.text()) != Some(u.content.text()));
        if !last_user_follows {
            compressed[summary_idx] = Message::user(format!("{summary_header}:\n{summary}"));
        }
        let last_user_tokens = if last_user_follows {
            last_user_msg.as_ref().map_or(0, estimate_tokens)
        } else {
            0
        };
        let total_with_summary = crate::token_count::estimate_messages_tokens(&compressed)
            .saturating_add(last_user_tokens);
        if total_with_summary > target_budget {
            let msg_overhead = estimate_tokens(&Message::user(""));
            let other_tokens: usize = compressed
                .iter()
                .enumerate()
                .filter(|(idx, _)| *idx != summary_idx)
                .map(|(_, m)| estimate_tokens(m))
                .sum::<usize>()
                .saturating_add(last_user_tokens);
            let summary_msg_budget =
                target_budget.saturating_sub(other_tokens.saturating_add(msg_overhead));
            let fitted = fit_summary_with_omitted_files_notice(
                summary_header,
                &summary,
                &[],
                0,
                summary_msg_budget,
            );
            install_fitted_summary_or_omit(
                &mut compressed,
                summary_idx,
                fitted,
                last_user_msg.as_ref(),
            );
        }
    } else {
        let last_user_tokens = last_user_msg
            .as_ref()
            .map(crate::token_count::estimate_message_tokens)
            .unwrap_or(0);
        let base_tokens =
            crate::token_count::estimate_messages_tokens(&compressed) + last_user_tokens;
        let remaining_file_budget = target_budget.saturating_sub(base_tokens);
        let header = "\n## Recently Accessed Files:\n";
        let initial_msg_tokens =
            crate::token_count::estimate_message_tokens(&Message::user(header));

        let mut pushed_file_section = false;
        if initial_msg_tokens < remaining_file_budget {
            let content_pool = remaining_file_budget.saturating_sub(initial_msg_tokens);
            let per_file_token_cap = (content_pool / eligible_files.len().max(1)).max(64);
            let mut used_file_tokens = initial_msg_tokens;
            let mut included: Vec<IncludedRecentFile> = Vec::new();
            let mut skipped_for_budget: Vec<String> = Vec::new();
            let mut file_context = String::from(header);

            for (anchored, quoted_label) in &eligible_files {
                if used_file_tokens >= remaining_file_budget {
                    skipped_for_budget.push(quoted_label.clone());
                    continue;
                }
                if let Ok(content) = crate::tools::file::read_to_string_capped_async(
                    std::path::Path::new(anchored),
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                )
                .await
                {
                    let args = serde_json::json!({"path": anchored}).to_string();
                    let content = super::tool_dispatch::sanitize_tool_context(
                        "compact_file",
                        &args,
                        &content,
                        safety.trust_gate_tool_results,
                    )
                    .content;
                    let avail = remaining_file_budget.saturating_sub(used_file_tokens);
                    let file_cap = per_file_token_cap.min(avail);
                    if file_cap < 32 {
                        skipped_for_budget.push(quoted_label.clone());
                        continue;
                    }
                    let empty_section = format!("\n### {quoted_label}\n```\n\n```\n");
                    let wrapper_tok = crate::token_count::estimate_content_tokens(&empty_section);
                    if wrapper_tok >= file_cap {
                        skipped_for_budget.push(quoted_label.clone());
                        continue;
                    }
                    let mut inner_cap = file_cap.saturating_sub(wrapper_tok);
                    let mut accepted: Option<(String, String, usize, usize)> = None;
                    loop {
                        let truncated =
                            super::context::shrink_text_head_tail_to_tokens(&content, inner_cap);
                        let section = format!("\n### {quoted_label}\n```\n{truncated}\n```\n");
                        let sanitized_section = super::tool_dispatch::sanitize_tool_context(
                            "compact_file",
                            &args,
                            &section,
                            safety.trust_gate_tool_results,
                        )
                        .content;
                        let candidate = format!("{file_context}{sanitized_section}");
                        let candidate_msg_tok =
                            crate::token_count::estimate_message_tokens(&Message::user(&candidate));
                        let section_delta = candidate_msg_tok.saturating_sub(used_file_tokens);
                        if candidate_msg_tok <= remaining_file_budget && section_delta <= file_cap {
                            accepted =
                                Some((candidate, sanitized_section, candidate_msg_tok, inner_cap));
                            break;
                        }
                        if inner_cap == 0 {
                            break;
                        }
                        let over_total = candidate_msg_tok.saturating_sub(remaining_file_budget);
                        let over_cap = section_delta.saturating_sub(file_cap);
                        let step = over_total.max(over_cap).max(1);
                        inner_cap = inner_cap.saturating_sub(step);
                    }
                    if let Some((candidate, sanitized_section, candidate_msg_tok, used_inner)) =
                        accepted
                    {
                        file_context = candidate;
                        used_file_tokens = candidate_msg_tok;
                        included.push(IncludedRecentFile {
                            quoted_label: quoted_label.clone(),
                            rendered_section: sanitized_section,
                            shrinkable: Some(ShrinkableRecentFile {
                                anchored: anchored.clone(),
                                sanitized_content: content,
                                inner_cap: used_inner,
                            }),
                        });
                    } else {
                        skipped_for_budget.push(quoted_label.clone());
                    }
                } else {
                    let unavail = format!("\n### {quoted_label} (unavailable)\n");
                    let candidate = format!("{file_context}{unavail}");
                    let candidate_msg_tok =
                        crate::token_count::estimate_message_tokens(&Message::user(&candidate));
                    if candidate_msg_tok <= remaining_file_budget {
                        file_context = candidate;
                        used_file_tokens = candidate_msg_tok;
                        included.push(IncludedRecentFile {
                            quoted_label: quoted_label.clone(),
                            rendered_section: unavail,
                            shrinkable: None,
                        });
                    } else {
                        skipped_for_budget.push(quoted_label.clone());
                    }
                }
            }

            if skipped_for_budget.is_empty() {
                if !included.is_empty() {
                    compressed.push(Message::user(file_context));
                    pushed_file_section = true;
                }
            } else if let Some(fitted_section) = fit_recent_files_with_omission_note(
                header,
                &mut included,
                &mut skipped_for_budget,
                remaining_file_budget,
                safety.trust_gate_tool_results,
            ) {
                compressed.push(Message::user(fitted_section));
                pushed_file_section = true;
            }
        }

        if !pushed_file_section {
            // Either `header` itself did not fit `remaining_file_budget`, or not
            // even a standalone omission message fit as an extra `Message::user`.
            // Replace `[Recent files and context follow]` directly on `summary_msg`
            // so it never dangles and every skipped recent file is accounted for
            // inside `target_budget` (accounting for `Message::user("")` framing).
            let all_labels: Vec<String> = eligible_files
                .iter()
                .map(|(_, quoted)| quoted.clone())
                .collect();
            let msg_overhead = estimate_tokens(&Message::user(""));
            let other_tokens: usize = compressed
                .iter()
                .enumerate()
                .filter(|(idx, _)| *idx != summary_idx)
                .map(|(_, m)| crate::token_count::estimate_message_tokens(m))
                .sum::<usize>()
                .saturating_add(last_user_tokens);
            let summary_msg_budget =
                target_budget.saturating_sub(other_tokens.saturating_add(msg_overhead));
            let fitted = fit_summary_with_omitted_files_notice(
                summary_header,
                &summary,
                &all_labels,
                remaining_file_budget,
                summary_msg_budget,
            );
            install_fitted_summary_or_omit(
                &mut compressed,
                summary_idx,
                fitted,
                last_user_msg.as_ref(),
            );
        }
    }

    // 4. Keep last user message if different from recent files message
    if let Some(last_user) = last_user_msg {
        // Only add if it's not already the last message
        if compressed.last().map(|m| m.content.text()) != Some(last_user.content.text()) {
            compressed.push(last_user);
        }
    }

    // If `compressed` still exceeds `target_budget` even without the summary
    // (e.g. system prompt + a large non-anchor trailing user turn), shrink
    // non-anchor plain text where possible before computing `fits_budget`.
    if crate::token_count::estimate_messages_tokens(&compressed) > target_budget {
        super::result_compaction::trim_kept_tool_results_to_budget(&mut compressed, target_budget);
    }
    if crate::token_count::estimate_messages_tokens(&compressed) > target_budget {
        let msg_overhead = estimate_tokens(&Message::user(""));
        if let Some(last_idx) = compressed.iter().rposition(|m| m.role == "user") {
            let is_anchor = compressed[last_idx]
                .content
                .text()
                .starts_with("[ORIGINAL TASK]")
                || original_task_text
                    .as_deref()
                    .is_some_and(|t| t == compressed[last_idx].content.text());
            let is_plain_text = !compressed[last_idx].content.has_images()
                && compressed[last_idx].tool_calls.is_none()
                && compressed[last_idx].tool_call_id.is_none()
                && compressed[last_idx].name.is_none()
                && compressed[last_idx].reasoning_content.is_none();
            if !is_anchor && is_plain_text {
                let other_kept: usize = compressed
                    .iter()
                    .enumerate()
                    .filter(|(idx, _)| *idx != last_idx)
                    .map(|(_, m)| estimate_tokens(m))
                    .sum();
                let available_for_last =
                    target_budget.saturating_sub(other_kept.saturating_add(msg_overhead));
                if available_for_last > 0 {
                    let raw_last = compressed[last_idx].content.text().to_string();
                    let mut cap = available_for_last;
                    loop {
                        let shrunk =
                            super::context::shrink_text_head_tail_to_tokens(&raw_last, cap);
                        if shrunk.is_empty() {
                            break;
                        }
                        let cand = Message::user(shrunk);
                        let tok = estimate_tokens(&cand);
                        if other_kept.saturating_add(tok) <= target_budget {
                            compressed[last_idx] = cand;
                            break;
                        }
                        if cap <= 1 {
                            break;
                        }
                        let excess = other_kept
                            .saturating_add(tok)
                            .saturating_sub(target_budget)
                            .max(1);
                        cap = cap.saturating_sub(excess);
                    }
                }
            }
        }
    }

    let tokens_after = compressed.iter().map(estimate_tokens).sum::<usize>();
    let messages_after = compressed.len();

    let metrics = CompressionMetrics::new(
        CompressionMethod::Full,
        tokens_before,
        tokens_after,
        messages_before,
        messages_after,
        start.elapsed().as_millis() as u64,
    )
    .with_budget_target(Some(target_budget))
    .with_llm_tokens(
        response.usage.prompt_tokens,
        response.usage.completion_tokens,
    );

    *messages = compressed;
    Ok(metrics)
}

struct ShrinkableRecentFile {
    anchored: String,
    sanitized_content: String,
    inner_cap: usize,
}

struct IncludedRecentFile {
    quoted_label: String,
    rendered_section: String,
    shrinkable: Option<ShrinkableRecentFile>,
}

fn fit_recent_files_with_omission_note(
    header: &str,
    included: &mut Vec<IncludedRecentFile>,
    skipped_for_budget: &mut Vec<String>,
    remaining_file_budget: usize,
    trust_gate_tool_results: bool,
) -> Option<String> {
    loop {
        let n = skipped_for_budget.len();
        let list = skipped_for_budget.join(", ");
        let notes = [
            format!("\n[Omitted {n} recent file(s) due to {remaining_file_budget}-token budget: {list}]\n"),
            format!("\n[Omitted {n} recent file(s) due to {remaining_file_budget}-token budget]\n"),
            format!("\n[Omitted {n} recent file(s) for budget]\n"),
        ];
        let mut prefix = String::from(header);
        for item in included.iter() {
            prefix.push_str(&item.rendered_section);
        }

        for note in &notes {
            let candidate = format!("{prefix}{note}");
            if crate::token_count::estimate_message_tokens(&Message::user(&candidate))
                <= remaining_file_budget
            {
                return Some(candidate);
            }
        }

        if included.is_empty() {
            for note in &notes {
                let standalone = note.trim().to_string();
                if crate::token_count::estimate_message_tokens(&Message::user(&standalone))
                    <= remaining_file_budget
                {
                    return Some(standalone);
                }
            }
            return None;
        }

        let shortest_candidate = format!("{prefix}{}", &notes[2]);
        let over = crate::token_count::estimate_message_tokens(&Message::user(&shortest_candidate))
            .saturating_sub(remaining_file_budget)
            .max(1);

        let should_pop = match included
            .last_mut()
            .and_then(|item| item.shrinkable.as_mut())
        {
            Some(sh) if sh.inner_cap > 0 => {
                let next_cap = sh.inner_cap.saturating_sub(over);
                if next_cap == 0 && !sh.sanitized_content.is_empty() {
                    true
                } else {
                    sh.inner_cap = next_cap;
                    let truncated = super::context::shrink_text_head_tail_to_tokens(
                        &sh.sanitized_content,
                        sh.inner_cap,
                    );
                    let args = serde_json::json!({"path": sh.anchored}).to_string();
                    let last = included.last_mut().expect("checked non-empty");
                    let section = format!("\n### {}\n```\n{truncated}\n```\n", last.quoted_label);
                    last.rendered_section = super::tool_dispatch::sanitize_tool_context(
                        "compact_file",
                        &args,
                        &section,
                        trust_gate_tool_results,
                    )
                    .content;
                    false
                }
            }
            _ => true,
        };

        if should_pop {
            let popped = included.pop().expect("checked non-empty");
            skipped_for_budget.insert(0, popped.quoted_label);
        }
    }
}

fn install_fitted_summary_or_omit(
    compressed: &mut Vec<Message>,
    summary_idx: usize,
    fitted_summary: String,
    last_user_msg: Option<&Message>,
) {
    if !fitted_summary.is_empty() {
        compressed[summary_idx] = Message::user(fitted_summary);
        return;
    }
    let has_other_user = compressed
        .iter()
        .enumerate()
        .any(|(idx, m)| idx != summary_idx && m.role == "user")
        || last_user_msg.is_some();
    if has_other_user {
        compressed.remove(summary_idx);
    } else {
        compressed[summary_idx] = Message::user("");
    }
}

fn truncate_to_content_tokens(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 || text.is_empty() {
        return String::new();
    }
    if crate::token_count::estimate_content_tokens(text) <= max_tokens {
        return text.to_string();
    }
    let char_ends: Vec<usize> = text
        .char_indices()
        .map(|(i, ch)| i + ch.len_utf8())
        .collect();
    let mut lo = 0usize;
    let mut hi = char_ends.len();
    let mut best_end = 0usize;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let end = char_ends[mid];
        if crate::token_count::estimate_content_tokens(&text[..end]) <= max_tokens {
            best_end = end;
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    text[..best_end].to_string()
}

fn fit_summary_with_omitted_files_notice(
    summary_header: &str,
    summary: &str,
    skipped_for_budget: &[String],
    remaining_file_budget: usize,
    summary_msg_budget: usize,
) -> String {
    use crate::token_count::estimate_content_tokens;

    if summary_msg_budget == 0 {
        return String::new();
    }

    if skipped_for_budget.is_empty() {
        let full = format!("{summary_header}:\n{summary}");
        if estimate_content_tokens(&full) <= summary_msg_budget {
            return full;
        }
        let header_shell = format!("{summary_header}:\n");
        let shell_tok = estimate_content_tokens(&header_shell);
        if shell_tok < summary_msg_budget {
            let mut cap = summary_msg_budget.saturating_sub(shell_tok);
            loop {
                let shrunk = super::context::shrink_text_head_tail_to_tokens(summary, cap);
                let candidate = if shrunk.is_empty() {
                    summary_header.to_string()
                } else {
                    format!("{summary_header}:\n{shrunk}")
                };
                let tok = estimate_content_tokens(&candidate);
                if tok <= summary_msg_budget {
                    return candidate;
                }
                if cap == 0 {
                    break;
                }
                cap = cap.saturating_sub((tok - summary_msg_budget).max(1));
            }
        }
        if estimate_content_tokens(summary_header) <= summary_msg_budget {
            return summary_header.to_string();
        }
        let truncated = truncate_to_content_tokens(summary_header, summary_msg_budget);
        debug_assert!(estimate_content_tokens(&truncated) <= summary_msg_budget);
        return if estimate_content_tokens(&truncated) <= summary_msg_budget {
            truncated
        } else {
            String::new()
        };
    }

    let n = skipped_for_budget.len();
    let list = skipped_for_budget.join(", ");
    let trailers = [
        format!("[Omitted {n} recent file(s) due to {remaining_file_budget}-token budget: {list}]"),
        format!("[Omitted {n} recent file(s) for budget: {list}]"),
        format!("[Omitted {n} recent file(s) due to {remaining_file_budget}-token budget]"),
        format!("[Omitted {n} recent file(s) for budget]"),
    ];

    for trailer in &trailers {
        let candidate = format!("{summary_header}:\n{summary}\n\n{trailer}");
        if estimate_content_tokens(&candidate) <= summary_msg_budget {
            return candidate;
        }
    }

    let short_trailer = &trailers[3];
    let shell = format!("{summary_header}:\n\n\n{short_trailer}");
    let shell_tok = estimate_content_tokens(&shell);
    if shell_tok < summary_msg_budget {
        let mut cap = summary_msg_budget.saturating_sub(shell_tok);
        loop {
            let shrunk = super::context::shrink_text_head_tail_to_tokens(summary, cap);
            let candidate = if shrunk.is_empty() {
                format!("{summary_header}:\n\n{short_trailer}")
            } else {
                format!("{summary_header}:\n{shrunk}\n\n{short_trailer}")
            };
            let tok = estimate_content_tokens(&candidate);
            if tok <= summary_msg_budget {
                return candidate;
            }
            if cap == 0 {
                break;
            }
            cap = cap.saturating_sub((tok - summary_msg_budget).max(1));
        }
    }

    let minimal_marker = format!("[Omitted {n} file(s)]");
    let fallback_candidates = [
        format!("{summary_header}:\n\n{short_trailer}"),
        short_trailer.clone(),
        minimal_marker.clone(),
    ];
    for cand in &fallback_candidates {
        if estimate_content_tokens(cand) <= summary_msg_budget {
            return cand.clone();
        }
    }

    let truncated = truncate_to_content_tokens(&minimal_marker, summary_msg_budget);
    debug_assert!(estimate_content_tokens(&truncated) <= summary_msg_budget);
    if estimate_content_tokens(&truncated) <= summary_msg_budget {
        truncated
    } else {
        String::new()
    }
}

/// Three-layer compression orchestrator
pub struct CompressionOrchestrator {
    auto_manager: AutoCompactManager,
    file_tracker: FileAccessTracker,
    metrics_history: Vec<CompressionMetrics>,
}

impl Default for CompressionOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl CompressionOrchestrator {
    pub fn new() -> Self {
        Self {
            auto_manager: AutoCompactManager::new(AutoCompactConfig::default()),
            file_tracker: FileAccessTracker::default(),
            metrics_history: Vec::new(),
        }
    }

    pub fn with_config(config: AutoCompactConfig) -> Self {
        Self {
            auto_manager: AutoCompactManager::new(config),
            file_tracker: FileAccessTracker::default(),
            metrics_history: Vec::new(),
        }
    }

    /// Run MicroCompact (synchronous, no API call)
    pub fn run_micro(&mut self, messages: &mut Vec<Message>) -> CompressionMetrics {
        let metrics = micro_compact(messages);
        self.metrics_history.push(metrics.clone());
        metrics
    }

    /// Run MicroCompact bounded to `max_context_tokens`
    pub fn run_micro_with_budget(
        &mut self,
        messages: &mut Vec<Message>,
        max_context_tokens: usize,
    ) -> CompressionMetrics {
        let metrics = micro_compact_with_budget(messages, Some(max_context_tokens));
        self.metrics_history.push(metrics.clone());
        metrics
    }

    /// Run AutoCompact (async, uses LLM)
    pub async fn run_auto(
        &mut self,
        client: &ApiClient,
        messages: &mut Vec<Message>,
    ) -> Result<CompressionMetrics> {
        self.run_auto_cancelable(client, None, messages).await
    }

    pub(crate) async fn run_auto_cancelable(
        &mut self,
        client: &ApiClient,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        messages: &mut Vec<Message>,
    ) -> Result<CompressionMetrics> {
        match auto_compact_cancelable(client, cancel, messages, &self.auto_manager.config).await {
            Ok(metrics) => {
                self.auto_manager.record_success(metrics.clone());
                self.metrics_history.push(metrics.clone());
                Ok(metrics)
            }
            Err(e) => {
                if !super::is_cancellation_or_hard_budget_error(&e) {
                    self.auto_manager.record_failure();
                }
                Err(e)
            }
        }
    }

    /// Run FullCompact (async, nuclear option)
    pub async fn run_full(
        &mut self,
        client: &ApiClient,
        messages: &mut Vec<Message>,
    ) -> Result<CompressionMetrics> {
        self.run_full_with_safety(client, messages, &crate::config::SafetyConfig::default())
            .await
    }

    pub async fn run_full_with_safety(
        &mut self,
        client: &ApiClient,
        messages: &mut Vec<Message>,
        safety: &crate::config::SafetyConfig,
    ) -> Result<CompressionMetrics> {
        self.run_full_with_safety_cancelable(client, None, messages, safety)
            .await
    }

    pub(crate) async fn run_full_with_safety_cancelable(
        &mut self,
        client: &ApiClient,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        messages: &mut Vec<Message>,
        safety: &crate::config::SafetyConfig,
    ) -> Result<CompressionMetrics> {
        let max_context_tokens = client
            .config()
            .derive_context_budget()
            .map(|(budget, _)| budget)
            .unwrap_or_else(|_| (client.config().context_length * 3 / 5).max(2_048));
        self.run_full_with_budget_cancelable(client, cancel, messages, max_context_tokens, safety)
            .await
    }

    pub(crate) async fn run_full_with_budget_cancelable(
        &mut self,
        client: &ApiClient,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        messages: &mut Vec<Message>,
        max_context_tokens: usize,
        safety: &crate::config::SafetyConfig,
    ) -> Result<CompressionMetrics> {
        // Re-inject recent files into the measured context window (`AGENTS.md`
        // Rule 4), leaving 1,024 tokens of turn-framing headroom rather than
        // discarding half the window.
        let target_budget = max_context_tokens
            .saturating_sub(1_024)
            .max(max_context_tokens.min(1_024));
        let metrics = full_compact_with_safety_cancelable(
            client,
            cancel,
            messages,
            &self.file_tracker,
            target_budget,
            safety,
        )
        .await?;
        self.metrics_history.push(metrics.clone());
        Ok(metrics)
    }

    /// Check if auto-compression should trigger and run it
    pub async fn check_and_compress(
        &mut self,
        client: &ApiClient,
        messages: &mut Vec<Message>,
        current_tokens: usize,
        context_window: usize,
    ) -> Option<CompressionMetrics> {
        if !self
            .auto_manager
            .should_compress(current_tokens, context_window)
        {
            return None;
        }

        // Try AutoCompact first
        match self.run_auto(client, messages).await {
            Ok(metrics) => {
                info!("AutoCompact triggered: {}", metrics.summary());
                Some(metrics)
            }
            Err(e) => {
                warn!("AutoCompact failed, falling back to MicroCompact: {}", e);
                let metrics = self.run_micro_with_budget(messages, context_window);
                info!("MicroCompact fallback: {}", metrics.summary());
                Some(metrics)
            }
        }
    }

    /// Record a file access
    pub fn record_file_access(&mut self, path: &str) {
        self.file_tracker.record_access(path);
    }

    /// Get the file access tracker
    pub fn file_tracker(&self) -> &FileAccessTracker {
        &self.file_tracker
    }

    /// Get compression history
    pub fn metrics_history(&self) -> &[CompressionMetrics] {
        &self.metrics_history
    }

    /// Get total tokens saved across all compressions
    pub fn total_tokens_saved(&self) -> usize {
        self.metrics_history.iter().map(|m| m.tokens_saved).sum()
    }

    /// Reset the orchestrator state
    pub fn reset(&mut self) {
        self.auto_manager.reset_circuit();
        self.file_tracker.clear();
        self.metrics_history.clear();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/compression/compression_test.rs"]
mod tests;
