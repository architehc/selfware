//! Agent Memory Management
//!
//! Tracks token usage and manages the agent's conversation context.
//! Features:
//! - Token estimation for messages
//! - Context window limit awareness
//! - Message summarization for long conversations
//! - Memory statistics for monitoring

use crate::api::types::Message;
use crate::config::Config;
use crate::token_count::estimate_tokens_with_overhead;
use crate::tools::codemap::update_memory_tokens;
use anyhow::Result;
use chrono::Utc;
use std::collections::VecDeque;

/// Maximum number of memory entries before eviction kicks in.
const MAX_MEMORY_ENTRIES: usize = 10_000;

/// Honest truncation markers ordered from most descriptive to most compact so
/// oversized single entries can be truncated and measured within `max_memory_tokens`.
const MEMORY_TRUNCATION_MARKERS: [&str; 3] = [
    "\n[...truncated to fit memory token budget...]",
    "[...truncated...]",
    "[truncated]",
];

pub struct AgentMemory {
    context_window: usize,
    max_memory_tokens: usize,
    entries: VecDeque<MemoryEntry>,
    /// Running total of `entries[*].token_estimate`. Maintained incrementally so
    /// that token-budget eviction is O(1) instead of O(N²).
    total_tokens: usize,
}

pub struct MemoryEntry {
    pub timestamp: String,
    pub role: String,
    pub content: String,
    pub token_estimate: usize,
    /// Tool calls made by the assistant, if any.  Preserved so that
    /// structured tool-call content is not lost when a message is stored
    /// in memory.
    pub tool_calls: Option<Vec<crate::api::types::ToolCall>>,
    /// Number of image blocks in the original message.  Preserved so
    /// that multimodal content presence is not lost.
    pub image_count: usize,
}

impl MemoryEntry {
    pub fn from_message(msg: &Message) -> Self {
        let content = msg.content.text_all();
        let mut token_estimate = estimate_tokens(&content)
            + msg.content.image_count() * crate::token_count::DEFAULT_IMAGE_TOKEN_ESTIMATE;
        if let Some(ref reasoning) = msg.reasoning_content {
            token_estimate += crate::token_count::estimate_content_tokens(reasoning);
        }
        if let Some(ref name) = msg.name {
            token_estimate += crate::token_count::estimate_content_tokens(name);
        }
        if let Some(ref tool_call_id) = msg.tool_call_id {
            token_estimate += crate::token_count::estimate_content_tokens(tool_call_id);
        }
        if let Some(ref tool_calls) = msg.tool_calls {
            for call in tool_calls {
                token_estimate += 10
                    + crate::token_count::estimate_content_tokens(&call.id)
                    + crate::token_count::estimate_content_tokens(&call.function.name)
                    + crate::token_count::estimate_content_tokens(&call.function.arguments);
            }
        }
        Self {
            timestamp: Utc::now().to_rfc3339(),
            role: msg.role.clone(),
            content,
            token_estimate,
            tool_calls: msg.tool_calls.clone(),
            image_count: msg.content.image_count(),
        }
    }
}

fn estimate_tokens(content: &str) -> usize {
    estimate_tokens_with_overhead(content, 10)
}

fn floor_utf8_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_utf8_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Truncate `content` to fit within `token_budget` (including the 10-token
/// per-entry overhead measured by [`estimate_tokens`]) with an explicit
/// truncation marker whose token cost is measured inside `token_budget`.
///
/// Returns `None` when `token_budget` is too small to fit even the most compact
/// honest truncation marker plus entry overhead.
fn fit_content_with_marker(content: &str, token_budget: usize) -> Option<(String, usize)> {
    let marker = MEMORY_TRUNCATION_MARKERS
        .into_iter()
        .find(|m| estimate_tokens(m) <= token_budget)?;
    let mut best = (marker.to_string(), estimate_tokens(marker));

    let mut lo = 0usize;
    let mut hi = content.len();
    while lo < hi {
        let mid_raw = lo + (hi - lo).div_ceil(2);
        let mut mid = floor_utf8_boundary(content, mid_raw);
        if mid <= lo {
            mid = ceil_utf8_boundary(content, mid_raw);
        }
        let mut candidate = String::with_capacity(mid + marker.len());
        candidate.push_str(&content[..mid]);
        candidate.push_str(marker);
        let measured = estimate_tokens(&candidate);
        if measured <= token_budget {
            best = (candidate, measured);
            lo = mid;
        } else {
            if mid == 0 {
                break;
            }
            let next_hi = floor_utf8_boundary(content, mid - 1);
            if next_hi < lo {
                break;
            }
            hi = next_hi;
        }
    }

    Some(best)
}

fn fit_entry_to_budget(mut entry: MemoryEntry, max_memory_tokens: usize) -> Option<MemoryEntry> {
    if max_memory_tokens == 0 {
        return None;
    }
    if entry.token_estimate <= max_memory_tokens {
        return Some(entry);
    }

    let content_tokens = estimate_tokens(&entry.content);
    let non_content_tokens = entry.token_estimate.saturating_sub(content_tokens);

    if non_content_tokens < max_memory_tokens {
        if let Some((truncated, measured)) =
            fit_content_with_marker(&entry.content, max_memory_tokens - non_content_tokens)
        {
            entry.content = truncated;
            entry.token_estimate = non_content_tokens + measured;
            return Some(entry);
        }
    }

    // Auxiliary fields (`tool_calls`, images, reasoning) left no room for an
    // honest truncation marker; drop the auxiliary payload on the stored memory
    // entry and fit the text + marker strictly within `max_memory_tokens`.
    entry.tool_calls = None;
    entry.image_count = 0;
    let (truncated, measured) = fit_content_with_marker(&entry.content, max_memory_tokens)?;
    entry.content = truncated;
    entry.token_estimate = measured;
    Some(entry)
}

impl AgentMemory {
    pub fn new(config: &Config) -> Result<Self> {
        // Memory must never exceed the real context window.  Derive the cap
        // from `context_length` (the actual context window the model will
        // use), bounded by the resource quota as a secondary safety net.
        let memory_token_cap = config
            .context_length
            .min(config.resources.quotas.max_context_tokens);

        // Reserve 5 % for tool definitions, formatting, and estimation variance.
        let max_memory_tokens = memory_token_cap.saturating_mul(95) / 100;
        Ok(Self {
            context_window: config.context_length,
            max_memory_tokens,
            entries: VecDeque::new(),
            total_tokens: 0,
        })
    }

    /// Add a message to memory.
    ///
    /// Two eviction strategies are applied in order:
    /// 1. **Entry count limit** -- when the number of entries reaches
    ///    `MAX_MEMORY_ENTRIES`, the oldest 25 % of entries are removed.
    /// 2. **Token budget** -- when the total estimated tokens (including the
    ///    new entry) would exceed `MAX_MEMORY_TOKENS`, the oldest entries are
    ///    removed one at a time until the total is under budget.
    pub fn add_message(&mut self, msg: &Message) {
        if self.max_memory_tokens == 0 {
            self.clear();
            return;
        }

        let Some(new_entry) =
            fit_entry_to_budget(MemoryEntry::from_message(msg), self.max_memory_tokens)
        else {
            update_memory_tokens(self.total_tokens);
            return;
        };

        // Entry count eviction
        if self.entries.len() >= MAX_MEMORY_ENTRIES {
            let remove_count = MAX_MEMORY_ENTRIES / 4;
            for removed in self.entries.drain(..remove_count) {
                self.total_tokens = self.total_tokens.saturating_sub(removed.token_estimate);
            }
        }

        let new_tokens = new_entry.token_estimate;

        // Token budget eviction -- evict oldest entries while over budget.
        // Uses the running `total_tokens` counter for O(1) eviction instead of
        // re-summing the entire VecDeque on every pop.
        while self.total_tokens.saturating_add(new_tokens) > self.max_memory_tokens
            && !self.entries.is_empty()
        {
            if let Some(removed) = self.entries.pop_front() {
                self.total_tokens = self.total_tokens.saturating_sub(removed.token_estimate);
            }
        }

        self.total_tokens = self.total_tokens.saturating_add(new_tokens);
        self.entries.push_back(new_entry);
        update_memory_tokens(self.total_tokens);
    }

    /// Estimate total token usage across all memory entries.
    pub fn total_estimated_tokens(&self) -> usize {
        self.total_tokens
    }

    /// Get total estimated tokens in memory
    pub fn total_tokens(&self) -> usize {
        self.total_estimated_tokens()
    }

    /// Check if memory is approaching the memory token budget.
    pub fn is_near_limit(&self) -> bool {
        self.total_tokens().saturating_mul(100) > self.max_memory_tokens.saturating_mul(85)
    }

    /// Get the context window size
    pub fn context_window(&self) -> usize {
        self.context_window
    }

    /// Get the maximum tokens allowed in memory.
    pub fn max_memory_tokens(&self) -> usize {
        self.max_memory_tokens
    }

    /// Get number of entries
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Check if memory is empty
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Clear all entries
    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_tokens = 0;
        update_memory_tokens(0);
    }

    /// Add a raw memory entry from checkpoint data (used during resume).
    ///
    /// Unlike `add_message`, this accepts pre-serialized fields from a
    /// `TaskCheckpoint`'s `memory_entries` and restores them directly without
    /// going through `Message` conversion. This preserves the exact timestamp,
    /// role, content, and token estimate from the checkpoint.
    pub fn add_raw_entry(
        &mut self,
        timestamp: String,
        role: String,
        content: String,
        token_estimate: usize,
    ) {
        if self.max_memory_tokens == 0 {
            self.clear();
            return;
        }

        let measured_content_tokens = estimate_tokens(&content);
        let effective_estimate = token_estimate.max(measured_content_tokens);
        let (fitted_content, fitted_tokens) = if effective_estimate > self.max_memory_tokens {
            let Some((truncated, measured)) =
                fit_content_with_marker(&content, self.max_memory_tokens)
            else {
                update_memory_tokens(self.total_tokens);
                return;
            };
            (truncated, measured)
        } else {
            (content, effective_estimate)
        };

        // Entry count eviction
        if self.entries.len() >= MAX_MEMORY_ENTRIES {
            let remove_count = MAX_MEMORY_ENTRIES / 4;
            for removed in self.entries.drain(..remove_count) {
                self.total_tokens = self.total_tokens.saturating_sub(removed.token_estimate);
            }
        }

        // Token budget eviction
        while self.total_tokens.saturating_add(fitted_tokens) > self.max_memory_tokens
            && !self.entries.is_empty()
        {
            if let Some(removed) = self.entries.pop_front() {
                self.total_tokens = self.total_tokens.saturating_sub(removed.token_estimate);
            }
        }

        let entry = MemoryEntry {
            timestamp,
            role,
            content: fitted_content,
            token_estimate: fitted_tokens,
            tool_calls: None,
            image_count: 0,
        };

        self.total_tokens = self.total_tokens.saturating_add(fitted_tokens);
        self.entries.push_back(entry);
        update_memory_tokens(self.total_tokens);
    }

    /// Set the total token count directly (used during checkpoint resume to
    /// restore the agent's token budget awareness without re-estimating every
    /// entry), bounded to `[measured_entries_sum, max_memory_tokens]`.
    pub fn set_total_tokens(&mut self, tokens: usize) {
        let entries_sum: usize = self
            .entries
            .iter()
            .fold(0usize, |acc, e| acc.saturating_add(e.token_estimate));
        self.total_tokens = tokens.max(entries_sum).min(self.max_memory_tokens);
        update_memory_tokens(self.total_tokens);
    }

    /// Get recent entries (last n)
    pub fn recent(&self, n: usize) -> Vec<&MemoryEntry> {
        self.entries.iter().rev().take(n).collect()
    }

    /// Get a formatted summary of recent memory
    pub fn summary(&self, n: usize) -> String {
        let recent = self.recent(n);
        recent
            .iter()
            .rev()
            .map(|e| {
                if e.content.chars().count() > 50 {
                    let preview: String = e.content.chars().take(50).collect();
                    format!("[{}] {}: {}...", e.timestamp, e.role, preview)
                } else {
                    format!("[{}] {}: {}", e.timestamp, e.role, e.content)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test config builders: default-then-tweak is clearer
#[path = "../../tests/unit/memory/mod_test.rs"]
mod tests;
