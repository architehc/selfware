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
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// Canonical agent roles for workspace/role/model memory isolation (`P1.5`).
pub const CANONICAL_AGENT_ROLES: [&str; 4] = ["coder", "reviewer", "verifier", "router"];

/// First-class local/edge model families isolated by default (`P1.5`).
pub const CANONICAL_MODEL_FAMILIES: [&str; 5] =
    ["slq", "omni", "bonsai", "inkling", "functiongemma"];

/// Trust boundary governing whether persisted or checkpointed memory may flow
/// into an active agent session (`P1.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrustScope {
    /// Repository listed in trusted projects with clean untainted session state.
    TrustedWorkspace,
    /// Unreviewed/default checkout without external taint.
    #[default]
    UntrustedWorkspace,
    /// Session or artifact carrying untrusted/external taint.
    TaintedExternal,
}

impl TrustScope {
    pub fn as_slug(self) -> &'static str {
        match self {
            Self::TrustedWorkspace => "trusted_workspace",
            Self::UntrustedWorkspace => "untrusted_workspace",
            Self::TaintedExternal => "tainted_external",
        }
    }

    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "trusted_workspace" | "trusted" => Self::TrustedWorkspace,
            "tainted_external" | "tainted" => Self::TaintedExternal,
            _ => Self::UntrustedWorkspace,
        }
    }

    /// Derive trust scope for `workspace_root` combined with active taint status.
    pub fn for_workspace(workspace_root: &Path, tainted: bool) -> Self {
        if tainted {
            Self::TaintedExternal
        } else if crate::config::trust::is_config_trusted(&workspace_root.join("selfware.toml")) {
            Self::TrustedWorkspace
        } else {
            Self::UntrustedWorkspace
        }
    }

    /// Information-flow lattice check: lower-trust or tainted records may NEVER
    /// flow into a higher-trust session (`TaintedExternal -/-> Untrusted/Trusted`,
    /// `UntrustedWorkspace -/-> TrustedWorkspace`).
    pub fn can_flow_into(self, viewer: Self) -> bool {
        matches!(
            (self, viewer),
            (Self::TrustedWorkspace, _)
                | (
                    Self::UntrustedWorkspace,
                    Self::UntrustedWorkspace | Self::TaintedExternal
                )
                | (Self::TaintedExternal, Self::TaintedExternal)
        )
    }
}

/// Normalize an arbitrary role label into one of [`CANONICAL_AGENT_ROLES`]
/// (`coder`, `reviewer`, `verifier`, `router`), defaulting to `"coder"`.
pub fn normalize_agent_role(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "reviewer" | "review" | "code_review" | "auditor" => "reviewer".to_string(),
        "verifier" | "verify" | "tester" | "testing" | "qa" => "verifier".to_string(),
        "router" | "route" | "orchestrator" | "planner" | "dispatcher" => "router".to_string(),
        "coder" | "code" | "implementer" | "implementation" | "editor" | "general" | "" => {
            "coder".to_string()
        }
        _ if lower.contains("review") => "reviewer".to_string(),
        _ if lower.contains("verif") || lower.contains("test") => "verifier".to_string(),
        _ if lower.contains("rout") => "router".to_string(),
        _ => "coder".to_string(),
    }
}

/// Normalize a model name/path into a canonical model partition identifier
/// (`slq`, `omni`, `bonsai`, `inkling`, `functiongemma`, or a sanitized slug).
pub fn normalize_model_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("functiongemma")
        || lower.contains("function-gemma")
        || lower.contains("function_gemma")
        || lower == "boot-assistant"
    {
        return "functiongemma".to_string();
    }
    if lower.contains("slq") {
        return "slq".to_string();
    }
    if lower.contains("omni") {
        return "omni".to_string();
    }
    if lower.contains("bonsai") {
        return "bonsai".to_string();
    }
    if lower.contains("inkling") {
        return "inkling".to_string();
    }
    let mut slug = String::with_capacity(lower.len());
    let mut prev_sep = false;
    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_sep = false;
        } else if !prev_sep && !slug.is_empty() {
            slug.push('_');
            prev_sep = true;
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "unknown_model".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// Compute a canonical 64-hex SHA-256 digest for `workspace_root` (resolving
/// symlinks such as `/tmp` -> `/private/tmp` when present).
pub fn canonical_workspace_digest(workspace_root: &Path) -> String {
    let canonical =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())
}

/// Inspectable partition metadata isolating persisted learning, episodic/consolidated
/// memory, and checkpoint operational state by `(workspace_digest, role, model_id, trust_scope)`.
/// Cross-model sharing defaults to `false` (`P1.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryPartitionMetadata {
    pub workspace_digest: String,
    pub role: String,
    pub model_id: String,
    #[serde(default)]
    pub trust_scope: TrustScope,
    #[serde(default)]
    pub cross_model_shared: bool,
}

impl MemoryPartitionMetadata {
    pub fn new(workspace_root: &Path, role: &str, model_id: &str, trust_scope: TrustScope) -> Self {
        Self::from_raw_digest(
            canonical_workspace_digest(workspace_root),
            role,
            model_id,
            trust_scope,
        )
    }

    pub fn from_raw_digest(
        workspace_digest: impl Into<String>,
        role: &str,
        model_id: &str,
        trust_scope: TrustScope,
    ) -> Self {
        let digest_raw = workspace_digest.into();
        let clean_digest: String = digest_raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        Self {
            workspace_digest: if clean_digest.is_empty() {
                "unknown_workspace".to_string()
            } else {
                clean_digest
            },
            role: normalize_agent_role(role),
            model_id: normalize_model_id(model_id),
            trust_scope,
            cross_model_shared: false,
        }
    }

    pub fn with_cross_model_shared(mut self, shared: bool) -> Self {
        self.cross_model_shared = shared;
        self
    }

    /// 16-char prefix of `workspace_digest` safe for directory layout.
    pub fn short_workspace_digest(&self) -> &str {
        let end = self.workspace_digest.len().min(16);
        &self.workspace_digest[..end]
    }

    /// Relative directory path `partitions/<ws_16>/<role>/<model_id>/<trust_scope>`
    /// under a learning or memory store root (`P1.5`).
    pub fn partition_rel_dir(&self) -> PathBuf {
        PathBuf::from("partitions")
            .join(self.short_workspace_digest())
            .join(&self.role)
            .join(&self.model_id)
            .join(self.trust_scope.as_slug())
    }

    /// True iff a memory record produced in `self` may be read by `viewer`.
    ///
    /// Enforces:
    /// 1. Exact `workspace_digest` match
    /// 2. Exact normalized `role` match (`coder`, `reviewer`, `verifier`, `router`)
    /// 3. Monotonic `trust_scope` flow (`self.trust_scope.can_flow_into(viewer.trust_scope)`)
    /// 4. Same `model_id`, unless BOTH `self.cross_model_shared` AND
    ///    `viewer_explicit_cross_model_share` are `true` (default OFF).
    pub fn allows_access_from(
        &self,
        viewer: &MemoryPartitionMetadata,
        viewer_explicit_cross_model_share: bool,
    ) -> bool {
        self.workspace_digest == viewer.workspace_digest
            && self.role == viewer.role
            && self.trust_scope.can_flow_into(viewer.trust_scope)
            && (self.model_id == viewer.model_id
                || (self.cross_model_shared && viewer_explicit_cross_model_share))
    }
}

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
    /// Active `(workspace_digest, role, model_id, trust_scope)` partition (`P1.5`).
    partition: Option<MemoryPartitionMetadata>,
    /// Explicit opt-in for cross-model memory sharing (default `false`, `P1.5`).
    explicit_cross_model_share: bool,
    /// Optional explicit workspace role override (`coder`, `reviewer`, `verifier`, `router`).
    role_override: Option<String>,
    /// Canonical/normalized paths read via a fresh `file_read` in the current session (`P1.5`).
    verified_session_reads: HashSet<String>,
    /// Most recent structured prefill & TTFT telemetry snapshot (`P1.7`).
    last_prefill_snapshot: RwLock<Option<crate::agent::llm_wait::PrefillProgressSnapshot>>,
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
    /// True when this entry originates from a prior session/checkpoint and has
    /// NOT been verified by a fresh `file_read` in the current session (`P1.5`).
    pub unverified_stale_memory: bool,
    /// Optional partition provenance for cross-session/cross-model filtering (`P1.5`).
    pub source_partition: Option<MemoryPartitionMetadata>,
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
            unverified_stale_memory: false,
            source_partition: None,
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
        // Reserve 5% of the effective memory cap (`min(context_length, max_context_tokens)`)
        // as verified by Lean 4 theorem `PA24` (`memory_retention:quota_bounds_context_length`).
        let memory_token_cap = config
            .context_length
            .min(config.resources.quotas.max_context_tokens);
        let max_memory_tokens = memory_token_cap.saturating_mul(95) / 100;
        Ok(Self {
            context_window: config.context_length,
            max_memory_tokens,
            entries: VecDeque::new(),
            total_tokens: 0,
            partition: None,
            explicit_cross_model_share: false,
            role_override: None,
            verified_session_reads: HashSet::new(),
            last_prefill_snapshot: RwLock::new(None),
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

        let Some(mut new_entry) =
            fit_entry_to_budget(MemoryEntry::from_message(msg), self.max_memory_tokens)
        else {
            update_memory_tokens(self.total_tokens);
            return;
        };
        if new_entry.source_partition.is_none() {
            new_entry.source_partition = self.partition.clone();
        }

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
            // Entries hydrated from a prior session/checkpoint are stale until a
            // fresh `file_read` runs in the current session (`P1.5`).
            unverified_stale_memory: true,
            source_partition: self.partition.clone(),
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

    /// Inspect the active memory partition (`P1.5`).
    pub fn partition(&self) -> Option<&MemoryPartitionMetadata> {
        self.partition.as_ref()
    }

    /// Bind `AgentMemory` to a `(workspace_digest, role, model_id, trust_scope)` partition.
    pub fn set_partition(&mut self, partition: MemoryPartitionMetadata) {
        self.partition = Some(partition);
    }

    /// Whether cross-model memory sharing has been explicitly opted into (default `false`).
    pub fn explicit_cross_model_share(&self) -> bool {
        self.explicit_cross_model_share
    }

    /// Enable or disable cross-model memory sharing (default `false`, `P1.5`).
    pub fn set_explicit_cross_model_share(&mut self, allow: bool) {
        self.explicit_cross_model_share = allow;
        if let Some(ref mut p) = self.partition {
            p.cross_model_shared = allow;
        }
    }

    /// Optional explicit workspace role override (`coder`, `reviewer`, `verifier`, `router`).
    pub fn role_override(&self) -> Option<&str> {
        self.role_override.as_deref()
    }

    /// Override the agent's workspace role for memory isolation (`P1.5`).
    pub fn set_role_override(&mut self, role: Option<String>) {
        self.role_override = role.map(|r| normalize_agent_role(&r));
    }

    /// Record that `path` was read via a fresh `file_read` in the current session,
    /// clearing `unverified_stale_memory` for matching remembered snippets (`P1.5`).
    pub fn mark_file_verified_by_fresh_read(&mut self, path: &str) {
        let key = path.trim().to_string();
        if key.is_empty() {
            return;
        }
        self.verified_session_reads.insert(key.clone());
        for entry in &mut self.entries {
            if entry.unverified_stale_memory && entry.content.contains(&key) {
                entry.unverified_stale_memory = false;
            }
        }
    }

    /// Check whether `path` has been freshly read in the current session (`P1.5`).
    pub fn is_file_verified_in_current_session(&self, path: &str) -> bool {
        self.verified_session_reads.contains(path.trim())
    }

    /// Add a remembered file snippet from a prior session, tagging it with
    /// `unverified_stale_memory = true` unless `path` has already been verified by
    /// a fresh `file_read` in this session (`P1.5`).
    pub fn add_remembered_file_snippet(
        &mut self,
        path: &str,
        snippet: &str,
        source_partition: Option<MemoryPartitionMetadata>,
    ) {
        if let (Some(ref viewer), Some(ref src)) = (&self.partition, &source_partition) {
            if !src.allows_access_from(viewer, self.explicit_cross_model_share) {
                return;
            }
        }
        let body = format!("Remembered snippet ({}):\n{}", path.trim(), snippet);
        let tokens = estimate_tokens(&body);
        self.add_raw_entry(Utc::now().to_rfc3339(), "memory".to_string(), body, tokens);
        let verified = self.is_file_verified_in_current_session(path);
        if let Some(last) = self.entries.back_mut() {
            last.unverified_stale_memory = !verified;
            last.source_partition = source_partition.or_else(|| self.partition.clone());
        }
    }

    /// Filter out any memory entries whose `source_partition` is not allowed to
    /// flow into `viewer` (isolating foreign-model operational attempts when
    /// `!self.explicit_cross_model_share`, `P1.5`) and mark remaining prior-session
    /// entries as `unverified_stale_memory = true`.
    pub fn isolate_for_viewer(
        &mut self,
        viewer: &MemoryPartitionMetadata,
        mark_existing_stale: bool,
    ) {
        let allow_cross_model = self.explicit_cross_model_share;
        self.entries.retain_mut(|entry| {
            let allowed = match entry.source_partition {
                Some(ref src) => src.allows_access_from(viewer, allow_cross_model),
                None => true,
            };
            if allowed && mark_existing_stale {
                entry.unverified_stale_memory = true;
            }
            allowed
        });
        self.total_tokens = self
            .entries
            .iter()
            .fold(0usize, |acc, e| acc.saturating_add(e.token_estimate));
        self.partition = Some(viewer.clone().with_cross_model_shared(allow_cross_model));
        update_memory_tokens(self.total_tokens);
    }

    /// Render remembered memory entries for prompt context, explicitly annotating
    /// entries that carry `unverified_stale_memory: true` so the model performs a
    /// fresh `file_read` before quoting remembered file contents as current fact (`P1.5`).
    pub fn format_remembered_entries_for_prompt(&self, n: usize) -> String {
        let recent = self.recent(n);
        if recent.is_empty() {
            return String::new();
        }
        recent
            .into_iter()
            .rev()
            .filter(|entry| match (&self.partition, &entry.source_partition) {
                (Some(viewer), Some(src)) => {
                    src.allows_access_from(viewer, self.explicit_cross_model_share)
                }
                _ => true,
            })
            .map(|entry| {
                if entry.unverified_stale_memory {
                    format!(
                        "[{}] {} [unverified_stale_memory: true — run a fresh file_read in this session before quoting remembered file contents as current fact]: {}",
                        entry.timestamp, entry.role, entry.content
                    )
                } else {
                    format!("[{}] {}: {}", entry.timestamp, entry.role, entry.content)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Store the latest structured prefill progress snapshot (`P1.7`).
    pub fn set_last_prefill_snapshot(
        &self,
        snapshot: crate::agent::llm_wait::PrefillProgressSnapshot,
    ) {
        *self
            .last_prefill_snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
    }

    /// Retrieve the most recent structured prefill progress snapshot (`P1.7`).
    pub fn last_prefill_snapshot(&self) -> Option<crate::agent::llm_wait::PrefillProgressSnapshot> {
        self.last_prefill_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test config builders: default-then-tweak is clearer
#[path = "../../tests/unit/memory/mod_test.rs"]
mod tests;
