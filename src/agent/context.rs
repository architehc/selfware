use super::result_compaction::ContextPresence;
use crate::api::client::SideCall;
use crate::api::types::{Message, Usage};
use crate::api::ApiClient;
use anyhow::Result;
use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use tracing::{debug, info, warn};

/// Side-call purpose of the automatic compressor's summary (typed timeout
/// label and `side_call:<purpose>` heartbeat phase).
pub(crate) const CONTEXT_SUMMARY_PURPOSE: &str = "context_summary";
/// Wall-time cap of that side call.
pub(crate) const CONTEXT_SUMMARY_TIME_CAP_SECS: u64 = 180;

/// Advance a tail start index past any leading `role == "tool"` messages and
/// any leading XML tool-result user messages (`<tool_result>` markup) so the
/// kept tail never begins on an orphan tool result (whose matching assistant
/// tool_call was compacted away). Those leading tool results move into the
/// summarized/dropped region instead, keeping tool-call pairs intact and
/// avoiding unpaired-tool_calls 400s. Skipping the XML tool-result USER
/// variant is also required by the strict role-alternation guarantee: the
/// boundary marker must never sit directly before a tool-result user message,
/// because coalescing would break the tool_use/tool_result pairing.
fn safe_tail_start(messages: &[Message], desired: usize) -> usize {
    let mut start = desired.min(messages.len());
    while start < messages.len()
        && (messages[start].role == "tool"
            || super::Agent::is_tool_result_user_message(&messages[start]))
    {
        start += 1;
    }
    start
}

/// Estimate the token cost of a single message, including text, images,
/// per-message overhead, and tool calls. This is the single source of truth
/// for message-level token estimation — both `ContextCompressor` and
/// `trim_message_history` use it.
pub fn estimate_message_tokens(m: &Message) -> usize {
    crate::token_count::estimate_message_tokens(m)
}

/// Summarizer instruction for a per-file findings section, parsed back by
/// [`WorkLedger::absorb_summary`] (shared with `compression::auto_compact`).
pub(crate) const PER_FILE_FINDINGS_INSTRUCTION: &str = "End with a section `FILES READ:` \
     containing one line per file whose contents were read, formatted exactly as \
     `- <path>: <1-2 sentence key finding relevant to the task>`. Only list files that \
     were actually read above.";

/// The native tool calls an assistant message made, rendered for the
/// summarizer (`[called file_read {"path":…}]`). Without it a native-FC
/// history shows the summarizer empty assistant turns and bare result JSON,
/// so it cannot tell WHICH file a result came from — no per-file findings.
pub(crate) fn summarizer_tool_call_suffix(m: &Message) -> String {
    let Some(calls) = m.tool_calls.as_deref().filter(|c| !c.is_empty()) else {
        return String::new();
    };
    calls
        .iter()
        .map(|c| format!(" [called {} {}]", c.function.name, c.function.arguments))
        .collect()
}

/// Shrink `text` to fit within `token_budget` (measured via
/// `crate::token_count::estimate_content_tokens`) using UTF-8 char-boundary
/// safe 60% head / 40% tail preservation.
pub(crate) fn shrink_text_head_tail_to_tokens(text: &str, token_budget: usize) -> String {
    if crate::token_count::estimate_content_tokens(text) <= token_budget {
        return text.to_string();
    }
    let total_chars = text.chars().count();
    if token_budget == 0 || total_chars == 0 {
        return String::new();
    }
    let build_candidate = |keep_chars: usize| -> String {
        let head_chars = (keep_chars * 3) / 5;
        let tail_chars = keep_chars.saturating_sub(head_chars);
        let head_end = text
            .char_indices()
            .nth(head_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(text.len());
        let tail_start = if tail_chars == 0 {
            text.len()
        } else {
            text.char_indices()
                .nth(total_chars.saturating_sub(tail_chars))
                .map(|(idx, _)| idx)
                .unwrap_or(0)
        };
        if head_end >= tail_start {
            return text.to_string();
        }
        let omitted = total_chars.saturating_sub(head_chars + tail_chars);
        format!(
            "{}\n...[{} chars truncated]...\n{}",
            &text[..head_end],
            omitted,
            &text[tail_start..]
        )
    };

    let mut lo = 0usize;
    let mut hi = total_chars;
    let mut best = String::new();
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cand = build_candidate(mid);
        if crate::token_count::estimate_content_tokens(&cand) <= token_budget {
            best = cand;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    if !best.is_empty() {
        return best;
    }
    let full_marker = format!("...[{total_chars} chars truncated]...");
    if crate::token_count::estimate_content_tokens(&full_marker) <= token_budget {
        return full_marker;
    }
    for short in ["...[truncated]...", "..."] {
        if crate::token_count::estimate_content_tokens(short) <= token_budget {
            return short.to_string();
        }
    }
    let offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let mut c_lo = 1usize;
    let mut c_hi = offsets.len();
    let mut best_chars = 0usize;
    while c_lo <= c_hi {
        let mid = c_lo + (c_hi - c_lo) / 2;
        let end = offsets.get(mid).copied().unwrap_or(text.len());
        if crate::token_count::estimate_content_tokens(&text[..end]) <= token_budget {
            best_chars = mid;
            c_lo = mid + 1;
        } else {
            c_hi = mid - 1;
        }
    }
    if best_chars > 0 {
        let end = offsets.get(best_chars).copied().unwrap_or(text.len());
        text[..end].to_string()
    } else {
        String::new()
    }
}

/// Render `to_summarize` messages for the Stage-2 / auto-compact summarizer
/// within `summarizer_input_budget` tokens (measured via Rule-4
/// `estimate_content_tokens`), returning `(rendered, was_truncated)`.
/// Messages are passed untruncated whenever the rendered prompt fits;
/// otherwise per-message budgets are allocated from a strictly bounded pool
/// so their sum plus framing stays inside `summarizer_input_budget`.
pub(crate) fn format_messages_for_summarizer_with_meta(
    to_summarize: &[Message],
    summarizer_input_budget: usize,
) -> (String, bool) {
    if to_summarize.is_empty() {
        return (String::new(), false);
    }

    let full_rendered = to_summarize
        .iter()
        .enumerate()
        .map(|(i, m)| {
            format!(
                "[{}] {}: {}{}",
                i,
                m.role,
                m.content.text(),
                summarizer_tool_call_suffix(m)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    if crate::token_count::estimate_content_tokens(&full_rendered) <= summarizer_input_budget {
        return (full_rendered, false);
    }
    if summarizer_input_budget == 0 {
        return (String::new(), true);
    }

    let n = to_summarize.len();
    let msg_tokens: Vec<usize> = to_summarize
        .iter()
        .map(|m| {
            let text_tok = crate::token_count::estimate_content_tokens(m.content.text());
            let calls_tok: usize = m
                .tool_calls
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|c| {
                    crate::token_count::estimate_content_tokens(&format!(
                        " [called {} {}]",
                        c.function.name, c.function.arguments
                    ))
                })
                .sum();
            text_tok.saturating_add(calls_tok)
        })
        .collect();
    let total_tokens: usize = msg_tokens.iter().sum();

    let framing_overhead: usize = to_summarize
        .iter()
        .enumerate()
        .map(|(i, m)| {
            crate::token_count::estimate_content_tokens(&format!("[{}] {}: \n\n", i, m.role))
        })
        .sum();
    let body_budget = summarizer_input_budget.saturating_sub(framing_overhead);
    if body_budget == 0 {
        let marker = format!(
            "...[{} messages truncated to fit {}-token summarizer budget]...",
            n, summarizer_input_budget
        );
        let fitted = shrink_text_head_tail_to_tokens(&marker, summarizer_input_budget);
        return (fitted, true);
    }
    // Reserve at most half of `body_budget` for per-message floors so
    // `sum(msg_budget) <= body_budget` always holds even on many messages.
    let floor_per_msg = (body_budget / n.saturating_mul(2).max(1)).min(64);
    let remaining_pool = body_budget.saturating_sub(floor_per_msg.saturating_mul(n));

    let rendered = to_summarize
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let raw = m.content.text();
            let share = ((msg_tokens[i] as u128 * remaining_pool as u128)
                / total_tokens.max(1) as u128) as usize;
            let msg_budget = floor_per_msg.saturating_add(share);
            if msg_budget == 0 {
                return format!("[{}] {}:", i, m.role);
            }
            let calls = m.tool_calls.as_deref().unwrap_or(&[]);
            if calls.is_empty() {
                let content = shrink_text_head_tail_to_tokens(raw, msg_budget);
                return format!("[{}] {}: {}", i, m.role, content);
            }
            let full_suffix = summarizer_tool_call_suffix(m);
            let full_body = format!("{raw}{full_suffix}");
            if crate::token_count::estimate_content_tokens(&full_body) <= msg_budget {
                return format!("[{}] {}: {full_body}", i, m.role);
            }
            let raw_tok = crate::token_count::estimate_content_tokens(raw);
            let calls_tok: Vec<usize> = calls
                .iter()
                .map(|c| {
                    crate::token_count::estimate_content_tokens(&format!(
                        " [called {} {}]",
                        c.function.name, c.function.arguments
                    ))
                })
                .collect();
            let total_calls_tok: usize = calls_tok.iter().sum();
            let denom = raw_tok.saturating_add(total_calls_tok).max(1) as u128;
            let text_budget = ((raw_tok as u128 * msg_budget as u128) / denom) as usize;
            let content = if raw.is_empty() || text_budget == 0 {
                if !raw.is_empty() && msg_budget > 1 {
                    shrink_text_head_tail_to_tokens(raw, 1)
                } else {
                    String::new()
                }
            } else {
                shrink_text_head_tail_to_tokens(raw, text_budget)
            };
            let used_text_tok = crate::token_count::estimate_content_tokens(&content);
            // Strictly cap `args_pool` at remaining `msg_budget` (never `.max(calls.len())`)
            // and charge each `" [called {name} ...]"` wrapper inside `args_pool` (`S2-8`).
            let args_pool = msg_budget.saturating_sub(used_text_tok);
            let mut left_in_pool = args_pool;
            let mut suffix = String::new();
            for (idx, c) in calls.iter().enumerate() {
                if left_in_pool == 0 {
                    break;
                }
                let wrapper_only = format!(" [called {}]", c.function.name);
                let wrapper_tok = crate::token_count::estimate_content_tokens(&wrapper_only);
                if wrapper_tok > left_in_pool {
                    break;
                }
                let proportional = ((calls_tok[idx] as u128 * args_pool as u128)
                    / total_calls_tok.max(1) as u128) as usize;
                let call_budget = if idx + 1 == calls.len() {
                    left_in_pool
                } else {
                    proportional.max(wrapper_tok).min(left_in_pool)
                };
                let arg_budget = call_budget.saturating_sub(wrapper_tok);
                let mut shrunk_args = if arg_budget == 0 {
                    String::new()
                } else {
                    shrink_text_head_tail_to_tokens(&c.function.arguments, arg_budget)
                };
                let mut entry = if shrunk_args.is_empty() {
                    wrapper_only.clone()
                } else {
                    format!(" [called {} {}]", c.function.name, shrunk_args)
                };
                while crate::token_count::estimate_content_tokens(&entry) > call_budget
                    && !shrunk_args.is_empty()
                {
                    let cur = crate::token_count::estimate_content_tokens(&entry);
                    let next_arg_budget = crate::token_count::estimate_content_tokens(&shrunk_args)
                        .saturating_sub(cur.saturating_sub(call_budget).max(1));
                    shrunk_args = if next_arg_budget == 0 {
                        String::new()
                    } else {
                        shrink_text_head_tail_to_tokens(&c.function.arguments, next_arg_budget)
                    };
                    entry = if shrunk_args.is_empty() {
                        wrapper_only.clone()
                    } else {
                        format!(" [called {} {}]", c.function.name, shrunk_args)
                    };
                }
                let entry_tok = crate::token_count::estimate_content_tokens(&entry);
                if entry_tok <= left_in_pool {
                    suffix.push_str(&entry);
                    left_in_pool = left_in_pool.saturating_sub(entry_tok);
                } else {
                    break;
                }
            }
            format!("[{}] {}: {}{}", i, m.role, content, suffix)
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    if crate::token_count::estimate_content_tokens(&rendered) > summarizer_input_budget {
        let fitted = shrink_text_head_tail_to_tokens(&rendered, summarizer_input_budget);
        return (fitted, true);
    }
    (rendered, true)
}

/// Hard upper limit on message count. If the message list exceeds this,
/// `should_compress` returns true regardless of token estimate, so the
/// conversation is always bounded.
const MAX_MESSAGE_COUNT: usize = 512;

/// Tokens a context summary is assumed to cost when predicting whether one
/// can help: the p90 of the 23 real summaries in the val083 runs, measured
/// with `estimate_content_tokens` (c24: 160–623, median ~300; long_review:
/// 522–1,028).
pub(crate) const SUMMARY_TOKENS_ESTIMATE: usize = 720;

/// Smallest summarizable portion (history minus system prompt and kept
/// tail) worth a summary call. A call took 9–68 s (c24: 16 calls, 470 s,
/// 32% of the run) and returns up to ~720 tokens (p90), so below ~2x that
/// the expected saving is under one small read; the c24 calls that saved
/// 160–256 tokens were of this kind.
pub(crate) const MIN_SUMMARIZABLE_TOKENS: usize = 1_500;

/// Failed summary calls (error / timeout) without an accepted summary in
/// between after which summaries are disabled for the rest of the task.
/// The growth-gated backoff alone had no ceiling: a dead summarizer on a
/// 128k context allowed ~80 attempts x `CONTEXT_SUMMARY_TIME_CAP_SECS`
/// (~2 h of stalls) in one task. Three failures cost at most ~4.5 min;
/// result compaction and the hard fallback keep the history in budget.
pub(crate) const MAX_SUMMARY_FAILURES_PER_TASK: usize = 3;

/// How a history splits for a summary: what would be summarized and what
/// is kept verbatim (system prompt + recent tail), both measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SummarySplit {
    pub summarizable_tokens: usize,
    pub kept_tokens: usize,
}

pub struct ContextCompressor {
    token_budget: usize,
    compression_threshold: usize,
    min_messages_to_keep: usize,
    /// Summarizable size at the last summary that was rejected for leaving
    /// the history above the threshold; no new call until the summarizable
    /// portion has grown by `MIN_SUMMARIZABLE_TOKENS` (val083 c24: 7 of 16
    /// summaries left the history above the threshold and ran again the
    /// next turn).
    summary_backoff: Option<usize>,
    /// Why `summary_backoff` is set: the summary left the history above the
    /// threshold, or the summary call itself FAILED (timeout / error). A
    /// failing summarizer used to be retried on every step with no bound
    /// (review, 0.9.1); it now backs off the same way.
    summary_backoff_failed: bool,
    /// Failed summary calls since the last accepted summary in this task.
    /// At `MAX_SUMMARY_FAILURES_PER_TASK` summaries are disabled until
    /// [`Self::reset_summary_state_for_task`]; a rescaled backoff (see
    /// [`Self::rebase_summary_backoff`]) never clears it.
    summary_failures: usize,
    /// Roots the ledger's path keys are computed against: the agent's own
    /// workspace root (`Agent::new` sets it, a worktree switch moves it; see
    /// [`PathKeys`]). A standalone compressor falls back to the current
    /// project root.
    path_keys: Option<PathKeys>,
    /// Shared cancellation token from the owning `Agent`, if any.
    cancel_token: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Progress that must outlive every trim/compaction (see [`WorkLedger`]).
    /// Behind a mutex so the `&self` compression paths can record what they
    /// are about to drop before dropping it.
    ledger: Mutex<WorkLedger>,
}

impl ContextCompressor {
    pub fn new(token_budget: usize) -> Self {
        // Default: compress at 75% (content zone), leaving 20% headroom + 5% thinking.
        Self::with_content_ratio(token_budget, 0.75)
    }

    /// Create with a custom content ratio (fraction of budget that triggers compression).
    pub fn with_content_ratio(token_budget: usize, content_ratio: f32) -> Self {
        Self {
            token_budget,
            compression_threshold: (token_budget as f32 * content_ratio) as usize,
            min_messages_to_keep: 6,
            summary_backoff: None,
            summary_backoff_failed: false,
            summary_failures: 0,
            path_keys: None,
            cancel_token: None,
            ledger: Mutex::new(WorkLedger::new()),
        }
    }

    /// Attach the owning agent's cancellation token so context-summary side
    /// calls abort promptly on cancel/shutdown.
    pub(crate) fn set_cancel_token(
        &mut self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        self.cancel_token = Some(cancel);
    }

    /// Update the compression threshold when the session's context budget or
    /// content ratio changes (e.g. after endpoint fallback or model switch).
    pub fn set_token_budget(&mut self, token_budget: usize, content_ratio: f32) {
        self.token_budget = token_budget;
        self.compression_threshold = (token_budget as f32 * content_ratio) as usize;
    }

    /// The hard conversation token budget this compressor was configured against.
    pub fn token_budget(&self) -> usize {
        self.token_budget
    }

    fn with_ledger<R>(&self, f: impl FnOnce(&mut WorkLedger) -> R) -> R {
        // A poisoned ledger is still valid data (every update is a plain
        // field write); recover it rather than losing the progress record.
        let mut guard = self
            .ledger
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }

    /// Record the successful tool results (and note sources) in `messages`
    /// into the work ledger. Idempotent; called before every trim/compaction
    /// so nothing is dropped unrecorded.
    pub fn observe_work(&self, messages: &[Message]) {
        let keys = self.path_keys();
        self.with_ledger(|l| l.observe_keyed(messages, &|m, p| keys.key_in(m, p)));
    }

    /// Record that file content or messages were evicted due to context budget
    /// pressure (as opposed to a manual `/compact` on a roomy window).
    pub(crate) fn note_budget_eviction(&self) {
        self.with_ledger(|l| l.note_budget_eviction());
    }

    /// Fix the root the ledger's path keys are computed against.
    pub fn set_key_root(&mut self, root: std::path::PathBuf) {
        self.path_keys = Some(PathKeys::at(Some(root.as_path())));
    }

    /// Move the path keys to `root` (a worktree entered or left): results
    /// still unrecorded in `messages` are recorded under the root they were
    /// produced under FIRST, then every ledger key is re-made in the new
    /// root's space (the other checkout's files keep their identity as
    /// absolute paths — see [`PathKeys`]).
    pub(crate) fn switch_key_root(&mut self, messages: &[Message], root: std::path::PathBuf) {
        self.observe_work(messages);
        let mut keys = self.path_keys();
        let previous = keys.switch(messages, root);
        let rebase = |k: &str| keys.rebase(k, previous.as_deref());
        self.with_ledger(|l| l.rebase_paths(&rebase));
        self.path_keys = Some(keys);
    }

    /// The root for path keys (see `path_keys`).
    pub fn key_root(&self) -> std::path::PathBuf {
        self.path_keys
            .as_ref()
            .and_then(|k| k.current().map(std::path::Path::to_path_buf))
            .unwrap_or_else(super::current_project_root)
    }

    /// The path keys (see [`PathKeys`]); a standalone compressor keys
    /// against the current project root.
    pub(crate) fn path_keys(&self) -> PathKeys {
        self.path_keys
            .clone()
            .unwrap_or_else(|| PathKeys::at(Some(super::current_project_root().as_path())))
    }

    /// Start a new model turn for the ledger (resets it on a task change).
    pub fn begin_ledger_turn(&self, task: Option<&str>) {
        self.with_ledger(|l| l.begin_turn(task));
    }

    /// The rendered, bounded work ledger (`None` when empty).
    pub fn render_work_ledger(&self, max_tokens: usize) -> Option<String> {
        self.with_ledger(|l| l.render(max_tokens))
    }

    /// The rendered ledger for a request whose history is `messages`: each
    /// file says whether its content is in that history (see
    /// `WorkLedger::render_in_context`).
    pub fn render_work_ledger_for(
        &self,
        max_tokens: usize,
        messages: &[Message],
    ) -> Option<String> {
        let keys = self.path_keys();
        let presence =
            ContextPresence::from_messages_keyed_at(messages, keys.current(), &|m, p| {
                keys.key_in(m, p)
            });
        self.with_ledger(|l| l.render_in_context(max_tokens, &presence))
    }

    /// Whether the entire contents of `path` are currently present in `messages`
    /// (as opposed to a chunked/ranged read or an evicted stub).
    pub fn is_file_whole_in_context(&self, path: &str, messages: &[Message]) -> bool {
        let keys = self.path_keys();
        let presence =
            ContextPresence::from_messages_keyed_at(messages, keys.current(), &|m, p| {
                keys.key_in(m, p)
            });
        let root = self.key_root();
        let key = WorkLedger::normalize_path(path, Some(root.as_path()));
        presence.whole(&key)
    }

    /// Record that `path` was newly created from scratch in the current task.
    pub(crate) fn note_session_created_file(&self, path: &str) {
        let root = self.key_root();
        let key = WorkLedger::normalize_path(path, Some(root.as_path()));
        self.with_ledger(|l| {
            l.created_files.insert(key);
        });
    }

    /// Clear `path` from the session-created files set (e.g. after `file_delete`
    /// or a failed greenfield scaffold write).
    pub(crate) fn clear_session_created_file(&self, path: &str) {
        let root = self.key_root();
        let key = WorkLedger::normalize_path(path, Some(root.as_path()));
        self.with_ledger(|l| {
            l.created_files.remove(&key);
        });
    }

    /// Whether overwriting an already-existing file `path` with whole-file
    /// `file_write` is safe: either the full file is currently in `messages`,
    /// or the agent itself created `path` from scratch in this task and no
    /// budget eviction/drop has occurred since — and the file has not changed
    /// on disk since its last recorded snapshot.
    pub(crate) fn can_overwrite_existing_file(&self, path: &str, messages: &[Message]) -> bool {
        let keys = self.path_keys();
        let root = self.key_root();
        let abs = canonical_absolute_path(path, Some(root.as_path()));
        if crate::tools::file::is_file_stale(path) == Some(true)
            || crate::tools::file::is_file_stale(&abs) == Some(true)
        {
            return false;
        }
        let presence =
            ContextPresence::from_messages_keyed_at(messages, keys.current(), &|m, p| {
                keys.key_in(m, p)
            });
        let key = WorkLedger::normalize_path(path, Some(root.as_path()));
        presence.whole(&key)
            || (!presence.had_budget_drop()
                && !presence.was_evicted_by_budget(&key)
                && self.with_ledger(|l| !l.had_budget_eviction && l.created_files.contains(&key)))
    }

    /// The ledger's recorded finding for a file (stub text for in-place
    /// result compaction).
    pub fn file_finding(&self, path: &str) -> Option<String> {
        let root = self.key_root();
        let key = WorkLedger::normalize_path(path, Some(root.as_path()));
        self.with_ledger(|l| l.file_finding(&key))
    }

    /// The ledger's current model turn (the numbering its entries use).
    pub fn work_ledger_turn(&self) -> usize {
        self.with_ledger(|l| l.turn())
    }

    /// A copy of the current ledger (inspection / tests).
    pub fn work_ledger(&self) -> WorkLedger {
        self.with_ledger(|l| l.clone())
    }

    pub fn should_compress(&self, messages: &[Message]) -> bool {
        // Hard cap on message count to prevent unbounded Vec growth.
        if messages.len() > MAX_MESSAGE_COUNT {
            warn!(
                "Message count {} exceeds hard limit {}, forcing compression",
                messages.len(),
                MAX_MESSAGE_COUNT
            );
            return true;
        }

        let estimated = self.estimate_tokens(messages);
        debug!(
            "Estimated tokens: {}/{}",
            estimated, self.compression_threshold
        );
        estimated > self.compression_threshold
    }

    /// Whether `messages` exceed the hard message-count cap (which
    /// [`Self::should_compress`] enforces regardless of tokens).
    pub fn over_message_cap(&self, messages: &[Message]) -> bool {
        messages.len() > MAX_MESSAGE_COUNT
    }

    pub fn estimate_tokens(&self, messages: &[Message]) -> usize {
        messages.iter().map(estimate_message_tokens).sum()
    }

    pub fn compression_threshold(&self) -> usize {
        self.compression_threshold
    }

    /// Whether [`Self::compress_with_task`] returns `messages` unchanged
    /// WITHOUT a summarizer call because the history is at most the kept
    /// tail (plus the system message). Callers use it to name the real
    /// reason a summary compaction fell back to the hard limit.
    pub fn too_few_to_summarize(&self, messages: &[Message]) -> bool {
        messages.len() <= self.min_messages_to_keep + 1
    }

    /// The split [`Self::compress_with_task`] would make: the messages
    /// between the first one and the kept tail are summarized. `None` when
    /// it would make no summarizer call.
    /// `kept_tokens` includes the task anchor the summary re-adds when the
    /// kept tail does not carry the task.
    pub fn summary_split(&self, messages: &[Message], task: Option<&str>) -> Option<SummarySplit> {
        if self.too_few_to_summarize(messages) {
            return None;
        }
        let recent_start = safe_tail_start(
            messages,
            messages.len().saturating_sub(self.min_messages_to_keep),
        );
        if recent_start <= 1 {
            return None;
        }
        let summarizable_tokens = self.estimate_tokens(&messages[1..recent_start]);
        let base_kept_tokens = self
            .estimate_tokens(messages)
            .saturating_sub(summarizable_tokens);
        let anchor_room = self
            .token_budget
            .saturating_sub(base_kept_tokens.saturating_add(SUMMARY_TOKENS_ESTIMATE));
        let anchor_tokens = resolve_task_text(messages, task)
            .filter(|t| {
                !messages[recent_start..]
                    .iter()
                    .any(|r| r.role == "user" && r.content.text().contains(t.as_str()))
            })
            .and_then(|t| {
                super::context_management::render_task_anchor_within_room(&t, anchor_room)
            })
            .map_or(0, |pinned| estimate_message_tokens(&Message::user(pinned)));
        let kept_tokens = base_kept_tokens + anchor_tokens;
        Some(SummarySplit {
            summarizable_tokens,
            kept_tokens,
        })
    }

    /// Why a summary call should NOT be made for `messages` (a reason for
    /// the `kept` event), or `None` when one can bring the history under
    /// the compression threshold: the summarizable part is at least
    /// `MIN_SUMMARIZABLE_TOKENS`, the kept part plus a
    /// `SUMMARY_TOKENS_ESTIMATE` summary fits the threshold, and a
    /// rejected summary is not simply being repeated.
    pub fn summary_skip_reason(&self, messages: &[Message], task: Option<&str>) -> Option<String> {
        let Some(split) = self.summary_split(messages, task) else {
            return Some(format!(
                "too few messages to summarize ({}); no summary call made",
                messages.len()
            ));
        };
        if self.summaries_disabled() {
            return Some(format!(
                "context summaries disabled for the rest of this task after {} failed \
                 summary calls; no summary call made",
                self.summary_failures
            ));
        }
        let s = split.summarizable_tokens;
        if s < MIN_SUMMARIZABLE_TOKENS {
            return Some(format!(
                "summarizable part ~{s} tokens is below the {MIN_SUMMARIZABLE_TOKENS}-token \
                 floor worth a summary call; no summary call made"
            ));
        }
        let predicted = split.kept_tokens + SUMMARY_TOKENS_ESTIMATE;
        if predicted > self.compression_threshold {
            return Some(format!(
                "a summary cannot bring the history under the threshold: kept part ~{} + \
                 summary ~{SUMMARY_TOKENS_ESTIMATE} > {} tokens; no summary call made",
                split.kept_tokens, self.compression_threshold
            ));
        }
        if let Some(rejected_at) = self.summary_backoff {
            if s < rejected_at + MIN_SUMMARIZABLE_TOKENS {
                let outcome = if self.summary_backoff_failed {
                    "failed"
                } else {
                    "left the history above the threshold"
                };
                return Some(format!(
                    "the last summary (of ~{rejected_at} tokens) {outcome} and the \
                     summarizable part has grown only to ~{s}; no summary call made"
                ));
            }
        }
        None
    }

    /// Remember a summary that was rejected for leaving the history above
    /// the threshold (see [`Self::summary_skip_reason`]).
    pub fn note_summary_rejected(&mut self, summarizable_tokens: usize) {
        self.summary_backoff = Some(summarizable_tokens);
        self.summary_backoff_failed = false;
    }

    /// Remember a summary call that FAILED (error or timeout): the same
    /// growth-gated backoff as a rejected summary, so a summarizer that keeps
    /// failing is not called again on every step.
    /// Returns `true` when THIS failure disabled summaries for the rest of
    /// the task (the `MAX_SUMMARY_FAILURES_PER_TASK`-th failure), so the
    /// caller can say so once.
    pub fn note_summary_failed(&mut self, summarizable_tokens: usize) -> bool {
        self.summary_backoff = Some(summarizable_tokens);
        self.summary_backoff_failed = true;
        self.summary_failures += 1;
        self.summary_failures == MAX_SUMMARY_FAILURES_PER_TASK
    }

    /// A summary was accepted: the backoff no longer applies and the
    /// summarizer demonstrably works again.
    pub fn note_summary_accepted(&mut self) {
        self.summary_backoff = None;
        self.summary_backoff_failed = false;
        self.summary_failures = 0;
    }

    /// Summaries are off for the rest of the task: the summarizer failed
    /// `MAX_SUMMARY_FAILURES_PER_TASK` times without an accepted summary.
    pub fn summaries_disabled(&self) -> bool {
        self.summary_failures >= MAX_SUMMARY_FAILURES_PER_TASK
    }

    /// Failed summary calls since the last accepted summary in this task.
    pub fn summary_failures(&self) -> usize {
        self.summary_failures
    }

    /// A new task starts with a fresh summarizer record: no backoff and no
    /// failure count (both are per-task).
    pub fn reset_summary_state_for_task(&mut self) {
        self.summary_backoff = None;
        self.summary_backoff_failed = false;
        self.summary_failures = 0;
    }

    /// Rescale the backoff after the history was shrunk without a summary
    /// (hard compression, trim, result compaction). The backoff waits for the
    /// summarizable part to grow `MIN_SUMMARIZABLE_TOKENS` past its size at
    /// the last rejected/failed summary; after a trim the part is SMALLER
    /// than that size, so the gate could stay shut for the rest of the task
    /// even when a summary would work. The recorded size is lowered to the
    /// current summarizable size, so the same growth is required from the
    /// post-shrink history. The failure cap is not touched.
    pub fn rebase_summary_backoff(&mut self, messages: &[Message], task: Option<&str>) {
        let Some(at) = self.summary_backoff else {
            return;
        };
        let current = self
            .summary_split(messages, task)
            .map_or(0, |s| s.summarizable_tokens);
        if current < at {
            debug!(
                "summary backoff rebased after a shrink: ~{at} -> ~{current} summarizable tokens"
            );
            self.summary_backoff = Some(current);
        }
    }

    /// Returns the (possibly) compressed messages and the token usage the
    /// summarizer LLM call consumed (zero when no call was made), so the caller
    /// can account it against the budget.
    pub async fn compress(
        &self,
        client: &ApiClient,
        messages: &[Message],
    ) -> Result<(Vec<Message>, Usage)> {
        self.compress_with_task(client, messages, None).await
    }

    /// [`Self::compress`] carrying `task` (the active checkpoint's task
    /// description — authoritative) forward verbatim instead of guessing it
    /// from "the first user message after the system prompt", which after an
    /// earlier compaction is a summary/boundary note, not the task.
    pub async fn compress_with_task(
        &self,
        client: &ApiClient,
        messages: &[Message],
        task: Option<&str>,
    ) -> Result<(Vec<Message>, Usage)> {
        let zero_usage = Usage::default;
        // Record progress before anything is summarized away.
        self.observe_work(messages);
        if self.too_few_to_summarize(messages) {
            warn!("Too few messages to compress, returning as-is");
            return Ok((messages.to_vec(), zero_usage()));
        }

        info!("Compressing context: {} messages", messages.len());

        // Preserve the system message BY ROLE — the first message is not
        // guaranteed to BE the system prompt (bootstrap noise can precede it),
        // mirroring the hardened compaction path.
        let system_msg = messages
            .iter()
            .find(|m| m.role == "system")
            .cloned()
            .or_else(|| messages.first().cloned());
        let recent_start = safe_tail_start(
            messages,
            messages.len().saturating_sub(self.min_messages_to_keep),
        );
        let recent_msgs: Vec<Message> = messages[recent_start..].to_vec();
        let to_summarize = &messages[1..recent_start];

        if to_summarize.is_empty() {
            return Ok((messages.to_vec(), zero_usage()));
        }

        let max_ctx = client.config().context_length;
        let reserve = super::compression::COMPACT_SUMMARY_MAX_TOKENS.min(max_ctx / 2) + 512;
        let summarizer_input_budget = self
            .compression_threshold
            .min(max_ctx.saturating_sub(reserve));
        let (formatted_messages, transcript_truncated) =
            format_messages_for_summarizer_with_meta(to_summarize, summarizer_input_budget);

        let summary_content = format!(
            "Summarize these previous interactions concisely. Preserve key facts, decisions, and file paths. Omit routine tool outputs unless they indicate errors.\n{}\n\n{}",
            PER_FILE_FINDINGS_INSTRUCTION,
            formatted_messages
        );

        let summary_request = vec![
            Message::system("You are a context summarizer. Compress conversation history while preserving critical information for task completion."),
            Message::user(summary_content)
        ];

        // A bounded side call, like the other compaction summaries
        // (compression::auto_compact / full_compact): streamed, no tools,
        // output capped at COMPACT_SUMMARY_MAX_TOKENS instead of the session
        // max_tokens, session reasoning effort lowered, and a hard wall cap
        // that fails as the typed `SideCallTimeout`. The previous
        // `client.chat` went out non-streaming with the session's
        // max_tokens and extra_body (enable_thinking/xhigh) under a 120 s
        // outer timeout (external review 2026-09-25 wire capture). 90 s
        // matches full_compact, which likewise summarizes the whole
        // pre-tail history.
        let response = super::side_chat_cancelable(
            client,
            self.cancel_token.as_deref(),
            summary_request,
            SideCall::new(CONTEXT_SUMMARY_PURPOSE)
                .max_tokens(super::compression::COMPACT_SUMMARY_MAX_TOKENS)
                .time_cap_secs(CONTEXT_SUMMARY_TIME_CAP_SECS),
        )
        .await?;

        let summary = response
            .choices
            .first()
            .map(|c| c.message.content.text().to_string())
            .unwrap_or_else(|| "[Context compression failed: empty API response]".to_string());
        info!("Generated summary: {} chars", summary.len());
        // Per-file findings feed the work ledger (only for files it already
        // knows were read — the summary cannot add a read).
        self.with_ledger(|l| l.absorb_summary(&summary));
        // The summarizer call already spent tokens — carry them out on every
        // post-call return path (including the "compression didn't help" one).
        let usage = response.usage.clone();

        let mut compressed = Vec::new();
        if let Some(sys) = system_msg {
            compressed.push(sys);
        }

        let summary_banner = if transcript_truncated {
            format!(
                "[CONTEXT SUMMARY - {} earlier messages compressed (summarizer transcript truncated to fit budget)]:\n{}",
                to_summarize.len(),
                summary
            )
        } else {
            format!(
                "[CONTEXT SUMMARY - {} earlier messages compressed]:\n{}",
                to_summarize.len(),
                summary
            )
        };
        let summary_msg = Message::user(summary_banner);
        let recent_marker = Message::user("[RECENT CONTEXT]:");
        let continue_msg = Message::user("Based on the above summary, please continue the task.");

        // Preserve the ORIGINAL TASK — the first user message after the
        // system prompt — so summarize-based compression of an autonomous
        // long run can't erase the root objective (the anchor lives inside
        // `to_summarize` otherwise and survives only at the summarizer's whim).
        if let Some(task) = resolve_task_text(messages, task) {
            if !recent_msgs
                .iter()
                .any(|r| r.role == "user" && r.content.text().contains(task.as_str()))
            {
                let msg_overhead = estimate_message_tokens(&Message::user(""));
                let fixed_tokens = crate::token_count::estimate_messages_tokens(&compressed)
                    .saturating_add(estimate_message_tokens(&summary_msg))
                    .saturating_add(estimate_message_tokens(&recent_marker))
                    .saturating_add(estimate_message_tokens(&continue_msg))
                    .saturating_add(crate::token_count::estimate_messages_tokens(&recent_msgs))
                    .saturating_add(msg_overhead);
                let task_room = self.token_budget.min(max_ctx).saturating_sub(fixed_tokens);
                if let Some(pinned) =
                    super::context_management::render_task_anchor_within_room(&task, task_room)
                {
                    compressed.push(Message::user(pinned));
                }
            }
        }

        compressed.push(summary_msg);
        compressed.push(recent_marker);
        compressed.push(continue_msg);
        // Keep messages in chronological order (recent_msgs is already chronological)
        compressed.extend(recent_msgs);

        // The boundary markers above are up to FOUR consecutive user-role
        // messages; strict role-alternation providers reject that shape with
        // a 400. Coalesce adjacent PLAIN user turns (never XML tool-result
        // user messages — `safe_tail_start` keeps those out of the window
        // opening) so the rebuilt boundary alternates.
        let compressed = super::Agent::coalesce_adjacent_user_turns(compressed);

        // Tool-call pairing invariants: `safe_tail_start` already stops the
        // recent window from OPENING on an orphan tool result, but a dangling
        // assistant `tool_calls` at the TAIL (e.g. an interrupted final turn)
        // still 400s. Enforce the same invariants as the hardened compaction
        // path so every compression route yields an API-valid message list.
        let mut compressed = super::Agent::apply_tool_call_pair_invariants(compressed);
        // A kept "unchanged since turn N" note whose earlier result was
        // summarized away now says the content is gone.
        super::result_compaction::repoint_orphaned_unchanged_notes(
            &mut compressed,
            &self.path_keys(),
        );

        let original_estimate = self.estimate_tokens(messages);
        let new_estimate = self.estimate_tokens(&compressed);

        if new_estimate >= original_estimate {
            warn!(
                "Compression increased token count ({} -> {}), returning original",
                original_estimate, new_estimate
            );
            return Ok((messages.to_vec(), usage));
        }

        info!(
            "Compression saved {} tokens ({} -> {}), {} messages ({} -> {})",
            original_estimate - new_estimate,
            original_estimate,
            new_estimate,
            messages.len(),
            compressed.len(),
            messages.len()
        );

        Ok((compressed, usage))
    }

    pub fn hard_compress(&self, messages: &[Message]) -> Vec<Message> {
        self.hard_compress_with_task(messages, None)
    }

    /// [`Self::hard_compress`] carrying `task` (the active checkpoint's task
    /// description) forward verbatim. Without it the boundary falls back to
    /// the first user message before the kept tail — and to a bare
    /// "[Earlier context was compressed]" note when the history is short,
    /// which is how the e2e c40 run lost its task.
    pub fn hard_compress_with_task(
        &self,
        messages: &[Message],
        task: Option<&str>,
    ) -> Vec<Message> {
        // Emergency compaction keeps only a 3-message tail: record progress
        // first so the ledger still lists what was read.
        self.observe_work(messages);
        self.note_budget_eviction();
        let mut result = Vec::new();
        // Preserve the system message BY ROLE — a non-system bootstrap line can
        // otherwise masquerade as the "system" message and the real prompt is
        // dropped (mirrors the hardened compaction path).
        let sys_idx = messages
            .iter()
            .position(|m| m.role == "system")
            .or_else(|| (!messages.is_empty()).then_some(0));
        if let Some(idx) = sys_idx {
            result.push(messages[idx].clone());
        }

        // The kept tail never reaches back over the system prompt. On a
        // history of <= 3 messages the old `len - 3` tail started AT the
        // system prompt: it was pushed a second time, and the "original task"
        // search window was empty, so the boundary became a bare
        // "[Earlier context was compressed]" note that the next trim pinned
        // as the "task" while the real task (now behind a duplicate system
        // message) was dropped — the e2e c40 loss, reconstructed from its
        // session log (7 → 4 → 3 → 5 messages).
        let body_start = sys_idx.map_or(0, |i| i + 1);
        let tail_start = messages.len().saturating_sub(3).max(body_start);

        let tail_begin = safe_tail_start(messages, tail_start);
        // Preserve the original task objective so an emergency compaction
        // doesn't make the model forget the task on a long run: the explicit
        // (checkpoint) task when given, else the first user message before
        // the kept tail. Keep the FULL task whenever the post-compression
        // history still has measured room (`AGENTS.md` Rule 4); truncate to
        // fit only when the task itself exceeds remaining room, and label
        // truncated tasks honestly rather than claiming they were preserved.
        let raw_task = match task.filter(|t| !t.trim().is_empty()) {
            Some(t) => Some(t.to_string()),
            None => messages
                .iter()
                .enumerate()
                .find(|(idx, m)| *idx >= body_start && *idx < tail_start && m.role == "user")
                .map(|(_, m)| m.content.text().to_string()),
        };
        // The kept tail already carries the task verbatim: don't duplicate it.
        let tail_carries_task = |t: &str| {
            messages[tail_begin..]
                .iter()
                .any(|m| m.role == "user" && m.content.text().contains(t))
        };
        let raw_task = raw_task.filter(|t| {
            let (clean, _) = super::context_management::unwrap_task_anchor_text(t);
            !(task.is_some() && !clean.is_empty() && tail_carries_task(&clean))
        });

        let needs_continue = messages[tail_begin..]
            .iter()
            .rfind(|m| m.role != "system")
            .is_some_and(|m| m.role != "user");
        let trailing_continue_tokens = if needs_continue {
            estimate_message_tokens(&Message::user(
                "[Continue the task based on the summary above]",
            ))
        } else {
            0
        };
        let msg_overhead = estimate_message_tokens(&Message::user(""));
        let fixed_tokens = crate::token_count::estimate_messages_tokens(&result)
            .saturating_add(crate::token_count::estimate_messages_tokens(
                &messages[tail_begin..],
            ))
            .saturating_add(trailing_continue_tokens)
            .saturating_add(msg_overhead);
        let task_room = self.token_budget.saturating_sub(fixed_tokens);

        // ONE boundary message combining the task anchor and the compression
        // note, sized strictly to `task_room` via binary search over UTF-8
        // char boundaries (`AGENTS.md` Rules 3 & 4). Omitted when `task_room`
        // cannot hold even a minimal measured marker.
        let boundary = super::context_management::render_hard_compress_boundary(
            raw_task.as_deref(),
            task_room,
        );
        let pushed_boundary = boundary.is_some();
        if let Some(boundary_text) = boundary {
            result.push(Message::user(boundary_text));
        }

        // Keep only last few messages (must end with user for next assistant response)
        let mut first_tail = true;
        for msg in messages[tail_begin..].iter() {
            // The system prompt is already first; never duplicate it.
            if msg.role == "system" {
                continue;
            }
            // Skip if this would create consecutive assistants
            if let Some(last) = result.last() {
                if last.role == "assistant" && msg.role == "assistant" {
                    continue; // Skip duplicate assistant
                }
            }
            // Fold a leading real user turn into the boundary message so the
            // tail cannot open on two consecutive user-role messages. XML
            // tool-result user messages and image-bearing turns are never
            // folded (the tool_use/tool_result pairing must keep its own
            // user message). Never fold into the system message when no
            // boundary user message fit `task_room`.
            let fold = pushed_boundary && first_tail && super::Agent::is_mergeable_user_turn(msg);
            first_tail = false;
            if fold {
                if let Some(last) = result.last_mut() {
                    let prev = last.content.text().to_string();
                    last.content = crate::api::types::MessageContent::Text(format!(
                        "{prev}\n\n{}",
                        msg.content.text()
                    ));
                    continue;
                }
            }
            result.push(msg.clone());
        }

        // End with a user message to prompt the assistant whenever measured budget allows.
        // Never claim `"based on the summary above"` when no boundary note was emitted,
        // and never push `cont` unconditionally past `self.token_budget`.
        if result.last().map(|m| m.role.as_str()) != Some("user") {
            let cont = Message::user(if pushed_boundary {
                "[Continue the task based on the summary above]"
            } else {
                "[Continue the task]"
            });
            if crate::token_count::estimate_messages_tokens(&result)
                .saturating_add(estimate_message_tokens(&cont))
                <= self.token_budget
            {
                result.push(cont);
            }
        }

        // The consecutive-assistant pruning above can strand a `tool` result
        // whose assistant tool_call was skipped — drop any orphan, same
        // invariants as every other compression path.
        super::Agent::apply_tool_call_pair_invariants(result)
    }
}

/// The task text a compressor carries forward: the explicit (checkpoint)
/// task when given — its pinned prefix for oversized tasks — else the
/// messages-only heuristic (first user message after the system prompt).
/// `path` with `.` and `..` resolved lexically (no filesystem access): `..`
/// pops a normal component, is dropped at the filesystem root, and is kept
/// at the start of a relative path.
fn lexical_normalize(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => out.push(component),
            },
            other => out.push(other),
        }
    }
    out.iter().map(|c| c.as_os_str()).collect()
}

/// Resolve existing symlinks on `path` or its deepest existing ancestor
/// (`std::fs::canonicalize` on the file or existing ancestor + remaining tail),
/// falling back to `lexical_normalize` when no ancestor exists.
fn canonicalize_existing_or_ancestor(path: &std::path::Path, depth: usize) -> std::path::PathBuf {
    if depth > 32 {
        return lexical_normalize(path);
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    while let Some(parent) = cur.parent() {
        let Some(name) = cur.file_name() else {
            break;
        };
        if let Ok(meta) = std::fs::symlink_metadata(cur) {
            if meta.file_type().is_symlink() {
                if let Ok(link_target) = std::fs::read_link(cur) {
                    let resolved_link = if link_target.is_absolute() {
                        link_target
                    } else {
                        parent.join(link_target)
                    };
                    let mut base = canonicalize_existing_or_ancestor(&resolved_link, depth + 1);
                    for comp in tail.iter().rev() {
                        base.push(comp);
                    }
                    return lexical_normalize(&base);
                }
            }
        }
        tail.push(name.to_os_string());
        if !parent.as_os_str().is_empty() {
            if let Ok(mut canon_parent) = std::fs::canonicalize(parent) {
                for comp in tail.iter().rev() {
                    canon_parent.push(comp);
                }
                return lexical_normalize(&canon_parent);
            }
        }
        cur = parent;
    }
    lexical_normalize(path)
}

/// ONE canonical key per file for every path-keyed record of the agent (the
/// work ledger's reads, writes, modification tracking and summary findings,
/// compaction stubs, the unchanged re-read note, the re-read tracker, the
/// context map): `.` and `..` resolved and symlinks canonicalized on existing
/// files or existing parent directories when `root` exists on disk, then
/// stripped against `canonicalize(root)` so `/var/folders/.../ws/foo.rs`,
/// `/private/var/folders/.../ws/foo.rs`, `sub_link/foo.rs` (`sub_link -> .`),
/// `example.rs`, `./example.rs`, and `sub/../example.rs` map to the exact same
/// key. A path inside `root` becomes root-relative with `/` separators (`.` for
/// the root itself); a path outside stays absolute.
fn preserve_macos_system_link_spelling(
    lex_input: &std::path::Path,
    resolved: std::path::PathBuf,
) -> std::path::PathBuf {
    for (short_prefix, private_prefix) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
        if lex_input.starts_with(short_prefix) {
            if let Ok(rel) = resolved.strip_prefix(private_prefix) {
                return std::path::Path::new(short_prefix).join(rel);
            }
        }
    }
    resolved
}

pub(crate) fn canonical_workspace_path(path: &str, root: Option<&std::path::Path>) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let raw = std::path::Path::new(trimmed);
    let render = |p: &std::path::Path| -> String {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    };
    if let Some(root_raw) = root {
        if let Ok(canon_root) = std::fs::canonicalize(root_raw) {
            let joined = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                root_raw.join(raw)
            };
            let lex_joined = lexical_normalize(&joined);
            let resolved = canonicalize_existing_or_ancestor(&joined, 0);
            if let Ok(rel) = resolved.strip_prefix(&canon_root) {
                let rel = render(rel);
                return if rel.is_empty() { ".".to_string() } else { rel };
            }
            return preserve_macos_system_link_spelling(&lex_joined, resolved)
                .to_string_lossy()
                .into_owned();
        }
    }
    let root = root.map(lexical_normalize);
    let resolved = match (&root, raw.is_absolute()) {
        (Some(root), false) => lexical_normalize(&root.join(raw)),
        _ => lexical_normalize(raw),
    };
    if let Some(root) = &root {
        if let Ok(rel) = resolved.strip_prefix(root) {
            let rel = render(rel);
            return if rel.is_empty() { ".".to_string() } else { rel };
        }
        return resolved.to_string_lossy().into_owned();
    }
    if resolved.is_absolute() {
        return resolved.to_string_lossy().into_owned();
    }
    let rel = render(&resolved);
    if rel.is_empty() {
        ".".to_string()
    } else {
        rel
    }
}

/// `canonical_workspace_path` as an absolute path (`root` joined to a
/// relative path, symlinks on existing files/ancestors resolved when `root`
/// exists on disk, else `.`/`..` resolved lexically): the key for internal maps
/// that are never shown to the model. An absolute path's key does not
/// depend on the root, so a record made under one root still matches after
/// the root changes (worktree switch, tests sharing one process).
pub(crate) fn canonical_absolute_path(path: &str, root: Option<&std::path::Path>) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let raw = std::path::Path::new(trimmed);
    let joined = match root {
        Some(root) if !raw.is_absolute() => root.join(raw),
        _ => raw.to_path_buf(),
    };
    let lex_joined = lexical_normalize(&joined);
    if let Some(root_raw) = root {
        if let Ok(canon_root) = std::fs::canonicalize(root_raw) {
            let resolved = canonicalize_existing_or_ancestor(&joined, 0);
            if let Ok(rel) = resolved.strip_prefix(&canon_root) {
                return lexical_normalize(root_raw)
                    .join(rel)
                    .to_string_lossy()
                    .into_owned();
            }
            return preserve_macos_system_link_spelling(&lex_joined, resolved)
                .to_string_lossy()
                .into_owned();
        }
    } else if raw.is_absolute() && std::fs::symlink_metadata(raw).is_ok() {
        return preserve_macos_system_link_spelling(
            &lex_joined,
            canonicalize_existing_or_ancestor(&joined, 0),
        )
        .to_string_lossy()
        .into_owned();
    }
    lex_joined.to_string_lossy().into_owned()
}

/// The roots an agent's history-derived path keys are computed against: the
/// workspace root in effect NOW, plus — for every tool result produced
/// before the last root switch (entering or leaving a git worktree) — the
/// root it was produced under.
///
/// A tool call names `src/a.rs`; which file that is depends on the root the
/// tool resolved it against. External review of f11e6f68: with one root
/// frozen at construction, `src/a.rs` in a worktree and `src/a.rs` in the
/// original checkout shared every key (ledger coverage, stale tracking,
/// compaction pairing). Keys are therefore made in the CURRENT root's space
/// ([`canonical_workspace_path`]: root-relative inside it, absolute
/// outside), and a result from an earlier root is first anchored at that
/// root — so the other checkout's `src/a.rs` keys as its absolute path and
/// never matches the current checkout's `src/a.rs`, and switching back maps
/// it to `src/a.rs` again. Never the process cwd.
///
/// Results are identified by `tool_call_id` (native tool calling, the same
/// identity the call/result pairing relies on) or by the fingerprint of the
/// result message (XML tool calling). An XML result rewritten in place after
/// the switch (compacted to a stub or a head) loses its attribution and is
/// keyed against the current root: a stub delivers nothing, so only a
/// truncated head of an XML read from before a switch can be misattributed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PathKeys {
    current: Option<std::path::PathBuf>,
    earlier: std::collections::HashMap<String, std::path::PathBuf>,
}

impl PathKeys {
    /// Keys against `root` (`None` = lexical keys only), no earlier roots.
    pub(crate) fn at(root: Option<&std::path::Path>) -> Self {
        Self {
            current: root.map(std::path::Path::to_path_buf),
            earlier: std::collections::HashMap::new(),
        }
    }

    /// The root in effect now.
    pub(crate) fn current(&self) -> Option<&std::path::Path> {
        self.current.as_deref()
    }

    /// Key of a path named now (a call being made in the current root).
    pub(crate) fn key(&self, path: &str) -> String {
        canonical_workspace_path(path, self.current())
    }

    /// Key of a path named by the call behind the tool-result `message`,
    /// resolved against the root that result was produced under.
    pub(crate) fn key_in(&self, message: &Message, path: &str) -> String {
        match result_identity(message).and_then(|id| self.earlier.get(&id)) {
            Some(root) if Some(root.as_path()) != self.current() => {
                self.rebase(path, Some(root.as_path()))
            }
            _ => self.key(path),
        }
    }

    /// A key (or path) made against `old` re-made in the current root's
    /// space.
    pub(crate) fn rebase(&self, key: &str, old: Option<&std::path::Path>) -> String {
        canonical_workspace_path(&canonical_absolute_path(key, old), self.current())
    }

    /// Switch to `root`: every tool result in `messages` not already
    /// attributed to an earlier root was produced under the one in effect
    /// until now. Attributions of results no longer in `messages` are
    /// dropped (bounded by the history). Returns the previous root.
    pub(crate) fn switch(
        &mut self,
        messages: &[Message],
        root: std::path::PathBuf,
    ) -> Option<std::path::PathBuf> {
        let previous = self.current.replace(root);
        let live: HashSet<String> = messages.iter().filter_map(result_identity).collect();
        self.earlier.retain(|id, _| live.contains(id));
        if let Some(previous) = &previous {
            for id in live {
                self.earlier.entry(id).or_insert_with(|| previous.clone());
            }
        }
        previous
    }
}

/// Identity of a tool-result message for [`PathKeys`]: its `tool_call_id`
/// (native), or the fingerprint of its text (XML `<tool_result>` envelope).
fn result_identity(message: &Message) -> Option<String> {
    match message.role.as_str() {
        "tool" => message.tool_call_id.as_ref().map(|id| format!("id:{id}")),
        "user" => {
            let text = message.content.text();
            text.contains("<tool_result>")
                .then(|| format!("xml:{:016x}", fnv1a64(&["xml-result", text])))
        }
        _ => None,
    }
}

fn resolve_task_text(messages: &[Message], task: Option<&str>) -> Option<String> {
    match task.filter(|t| !t.trim().is_empty()) {
        Some(t) => Some(t.to_string()),
        None => super::Agent::original_task_anchor(messages).map(|m| m.content.text().to_string()),
    }
}

// =============================================================================
// Work ledger
// =============================================================================
//
// Small context windows lost their PROGRESS on every trim/compaction: the task
// anchor survived, but which files had been read and what was learned did
// not, so the model re-read the same files after each trim (agents10 c24: 23
// trims, the same files re-read each time, wall-cap kill; external run at
// 65,536: 4 trims, four files read 5x, one test file 10x, no report).
//
// The ledger is built ONLY from successful tool results the agent actually
// received (`file_read`, `grep_search`, and the file-mutating tools for the
// deliverable list), lives outside the message history (so no trim can drop
// it), and is rendered — bounded, measured, oldest entries dropped first — at
// the END of each request. It never lands in the system message, which stays
// byte-stable between turns.

/// Heading that opens the rendered ledger inside the request tail.
pub(crate) const WORK_LEDGER_HEADER: &str = "## Work ledger (survives context trimming)";

/// Stored entries (oldest evicted first). Rendering is bounded by tokens
/// separately; these only bound memory.
const LEDGER_MAX_FILES: usize = 128;
const LEDGER_MAX_SEARCHES: usize = 32;
const LEDGER_MAX_WRITES: usize = 64;
/// Longest per-file note kept (chars): 1–3 lines of findings.
const LEDGER_NOTE_MAX_CHARS: usize = 240;
/// Per-file remembered range hashes (oldest evicted first).
const LEDGER_MAX_RANGE_HASHES: usize = 32;
/// Per-file remembered symbols (digest), by line. A memory bound: 64 kept
/// only the first 64 items of a file (val091 compression.rs has 57,
/// context_management.rs 51 — larger files lost their tail).
const LEDGER_MAX_SYMBOLS: usize = 512;
/// Remembered processed-result fingerprints (bounded FIFO).
const LEDGER_SEEN_CAP: usize = 4096;

/// JSON key that marks a `file_read` result answered with an "unchanged
/// since turn N" note instead of the content (see
/// `Agent::unchanged_reread_note`).
pub(crate) const UNCHANGED_REREAD_NOTE_KEY: &str = "unchanged_since_turn";

/// Token cap for the rendered ledger at a given context budget: 1/16 of the
/// window, with a 150-token floor so small windows retain file progress and
/// large windows scale proportionally (24k -> 1,500; 128k -> 8,000).
pub(crate) fn work_ledger_token_cap(max_context_tokens: usize) -> usize {
    (max_context_tokens / 16).max(150)
}

/// Where a per-file note came from — rendered, so the model knows whether it
/// is reading its own words or a summarizer's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerNoteSource {
    /// The model's own text in a later assistant message naming the file.
    ModelNote,
    /// A per-file line of a compaction summary.
    Summary,
}

#[derive(Debug, Clone)]
pub struct LedgerFileEntry {
    pub path: String,
    /// A read without `line_range` returned the whole file.
    pub whole_file: bool,
    /// Merged, sorted inclusive line ranges seen via `line_range` reads.
    pub ranges: Vec<(usize, usize)>,
    pub total_lines: Option<usize>,
    pub reads: u32,
    pub last_read_turn: usize,
    /// FNV-1a 64 (16 hex chars) of the `content` the LATEST read returned:
    /// the whole file for a whole-file read, only the requested slice for a
    /// `line_range` read. It identifies that result, not the file version —
    /// two different ranges hash differently without the file changing.
    /// Change detection therefore compares only reads of the SAME exact
    /// range (see `read_hashes`), never a range hash against a whole-file one.
    pub content_hash: String,
    /// The latest read's result was not parseable in full (truncated in
    /// context): the model saw only part of it.
    pub partial: bool,
    pub note: Option<(LedgerNoteSource, usize, String)>,
    /// Turn of the latest successful write/edit to this path that no read
    /// has covered in full since. Cleared only when a reread covers the
    /// whole new version (a whole-file read, or ranges spanning every line).
    pub modified_turn: Option<usize>,
    /// With `modified_turn` set: `true` once a partial reread has started
    /// fresh coverage of the new version (`ranges` then lists only lines seen
    /// AFTER the edit); `false` while the recorded coverage and note still
    /// describe the pre-edit version.
    pub reread_since_modified: bool,
    /// Content hash per exact read range (`None` = whole file) for the
    /// version the current coverage describes; bounded.
    read_hashes: Vec<(Option<(usize, usize)>, String)>,
    /// Digest of what was read: key definitions with their line numbers,
    /// recorded from the full result BEFORE any trim or compaction can drop
    /// it (merged across reads of the same version; bounded). Rendered for
    /// files whose content is no longer in context.
    pub symbols: Vec<(usize, String)>,
    /// Number of symbols dropped from `symbols` by `LEDGER_MAX_SYMBOLS`.
    pub truncated_symbols: usize,
    seq: u64,
}

#[derive(Debug, Clone)]
pub struct LedgerSearch {
    pub pattern: String,
    pub path: String,
    pub matches: Option<u64>,
    pub turn: usize,
    /// The hits `(line, text)` when every match was in one file (see
    /// `result_compaction::single_file_grep_hits`); bounded.
    pub hits: Vec<(usize, String)>,
    /// Number of single-file grep hits dropped by `LEDGER_MAX_SYMBOLS`.
    pub truncated_hits: usize,
    seq: u64,
}

#[derive(Debug, Clone)]
pub struct LedgerWrite {
    pub path: String,
    pub tool: String,
    pub count: u32,
    pub last_turn: usize,
    seq: u64,
}

#[derive(Debug, Clone, Default)]
pub struct WorkLedger {
    turn: usize,
    task_key: Option<u64>,
    files: Vec<LedgerFileEntry>,
    searches: Vec<LedgerSearch>,
    writes: Vec<LedgerWrite>,
    evicted_files: usize,
    evicted_searches: usize,
    evicted_writes: usize,
    truncated_symbols: usize,
    seen: HashSet<u64>,
    seen_order: VecDeque<u64>,
    seq: u64,
    had_budget_eviction: bool,
    created_files: std::collections::BTreeSet<String>,
}

/// The ledger's content hash (FNV-1a 64) of one read's `content`, shared
/// with the result-compaction stubs so a stub's `content_hash` matches the
/// ledger line.
pub(crate) fn content_fingerprint(content: &str) -> u64 {
    fnv1a64(&[content])
}

/// Deterministic FNV-1a 64 (stable across runs, unlike `DefaultHasher`).
fn fnv1a64(parts: &[&str]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.as_bytes().iter().chain(std::iter::once(&0xffu8)) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn arg_path(args: &serde_json::Value) -> Option<String> {
    ["path", "file_path", "file", "filepath"]
        .iter()
        .find_map(|k| args.get(*k).and_then(|v| v.as_str()))
        .map(str::to_string)
}

fn truncate_note(s: &str) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= LEDGER_NOTE_MAX_CHARS {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(LEDGER_NOTE_MAX_CHARS).collect();
        format!("{cut}…")
    }
}

/// Merge `(start, end)` into a sorted, non-overlapping range list.
fn merge_range(ranges: &mut Vec<(usize, usize)>, range: (usize, usize)) {
    let range = if range.0 <= range.1 {
        range
    } else {
        (range.1, range.0)
    };
    ranges.push(range);
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges.drain(..) {
        match merged.last_mut() {
            Some(last) if s <= last.1.saturating_add(1) => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    *ranges = merged;
}

/// Payload of a SUCCESSFUL tool result, or `None` for a failure. `xml` is the
/// text tool-calling envelope (`<tool_result>…</tool_result>`, escaped).
fn successful_payload(text: &str, xml: bool) -> Option<String> {
    if xml {
        let start = text.find("<tool_result>")? + "<tool_result>".len();
        let rest = &text[start..];
        let end = rest.rfind("</tool_result>").unwrap_or(rest.len());
        let inner = rest[..end].trim();
        if inner.starts_with("<error>") {
            return None;
        }
        Some(super::result_envelope::decode(inner))
    } else {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(text)
        {
            if map.contains_key("error") && map.len() == 1 {
                return None;
            }
        }
        Some(text.to_string())
    }
}

/// A sentence of the model's own text that states something about the file:
/// it names the file, is not an intention to (re-)read it, and carries no
/// tool markup.
fn note_for_path(text: &str, path: &str) -> Option<String> {
    let base = std::path::Path::new(path)
        .file_name()
        .map(|b| b.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    if base.len() < 3 {
        return None;
    }
    const INTENTIONS: &[&str] = &[
        "let me",
        "i'll",
        "i will",
        "i need to",
        "i should",
        "i'm going to",
        "next",
        "now ",
        "first",
        "read ",
        "reading",
        "re-read",
    ];
    for line in text.lines() {
        for sentence in line.split_inclusive(". ") {
            let s = sentence.trim();
            if !s.contains(base.as_str()) || s.chars().count() < 20 {
                continue;
            }
            let lower = s.trim_start_matches(['-', '*', ' ']).to_ascii_lowercase();
            if INTENTIONS.iter().any(|p| lower.starts_with(p))
                || s.contains('<')
                || s.contains("{\"")
            {
                continue;
            }
            return Some(truncate_note(s));
        }
    }
    None
}

type RenderedFileParts<'a> = (
    String,
    Option<(&'static str, &'a [(usize, String)], usize)>,
    String,
);

impl WorkLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evicted_files(&self) -> usize {
        self.evicted_files
    }

    pub fn evicted_searches(&self) -> usize {
        self.evicted_searches
    }

    pub fn evicted_writes(&self) -> usize {
        self.evicted_writes
    }

    pub fn truncated_symbols(&self) -> usize {
        self.truncated_symbols
    }

    /// Advance the turn counter (one per model request). Resets the ledger
    /// when the active task changed (interactive sessions run several tasks
    /// through one agent; the ledger then re-learns from whatever history is
    /// still present).
    pub fn begin_turn(&mut self, task: Option<&str>) {
        let key = task.map(|t| fnv1a64(&[t]));
        if key.is_some() && self.task_key.is_some() && key != self.task_key {
            *self = Self::default();
        }
        if key.is_some() {
            self.task_key = key;
        }
        self.turn += 1;
    }

    pub fn turn(&self) -> usize {
        self.turn
    }

    pub fn files(&self) -> &[LedgerFileEntry] {
        &self.files
    }

    pub fn searches(&self) -> &[LedgerSearch] {
        &self.searches
    }

    pub fn writes(&self) -> &[LedgerWrite] {
        &self.writes
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.searches.is_empty() && self.writes.is_empty()
    }

    pub(crate) fn note_budget_eviction(&mut self) {
        self.had_budget_eviction = true;
        self.created_files.clear();
    }

    fn mark_seen(&mut self, fp: u64) -> bool {
        if !self.seen.insert(fp) {
            return false;
        }
        self.seen_order.push_back(fp);
        while self.seen_order.len() > LEDGER_SEEN_CAP {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// Re-make every path key with `rebase` (a worktree switch; see
    /// [`PathKeys::rebase`]). Keys stay one per file: the map is a bijection
    /// on files, so entries never merge.
    pub(crate) fn rebase_paths(&mut self, rebase: &dyn Fn(&str) -> String) {
        for f in &mut self.files {
            f.path = rebase(&f.path);
        }
        for s in &mut self.searches {
            s.path = rebase(&s.path);
        }
        for w in &mut self.writes {
            w.path = rebase(&w.path);
        }
        self.created_files = self.created_files.iter().map(|p| rebase(p)).collect();
    }

    /// The ledger key of a path: `canonical_workspace_path`.
    pub(crate) fn normalize_path(path: &str, root: Option<&std::path::Path>) -> String {
        canonical_workspace_path(path, root)
    }

    /// Record every not-yet-seen successful tool result in `messages` and
    /// every new note source (assistant text naming a read file, compaction
    /// summary lines). Idempotent: re-observing the same history adds nothing.
    pub fn observe(&mut self, messages: &[Message], root: Option<&std::path::Path>) {
        self.observe_keyed(messages, &|_, p| Self::normalize_path(p, root));
    }

    /// [`Self::observe`] with each path keyed by `key(result message, path)`
    /// (see [`PathKeys::key_in`]).
    pub(crate) fn observe_keyed(
        &mut self,
        messages: &[Message],
        key: &dyn Fn(&Message, &str) -> String,
    ) {
        use std::collections::HashMap;
        let mut native_calls: HashMap<String, (String, String)> = HashMap::new();
        let mut xml_calls: VecDeque<(String, String, u64)> = VecDeque::new();

        for message in messages {
            let text = message.content.text();
            match message.role.as_str() {
                "assistant" => {
                    let reasoning = message.reasoning_content.as_deref().unwrap_or_default();
                    let msg_fp = fnv1a64(&["assistant", text, reasoning]);
                    if self.mark_seen(msg_fp) {
                        self.absorb_model_notes(&format!("{text}\n{reasoning}"));
                    }
                    match message.tool_calls.as_deref() {
                        Some(calls) if !calls.is_empty() => {
                            xml_calls.clear();
                            for call in calls {
                                native_calls.insert(
                                    call.id.clone(),
                                    (call.function.name.clone(), call.function.arguments.clone()),
                                );
                            }
                        }
                        _ => {
                            xml_calls = if text.contains('<') {
                                crate::api::tool_calling::extract_tool_calls_from_text(text)
                                    .into_iter()
                                    .map(|c| (c.function.name, c.function.arguments, msg_fp))
                                    .collect()
                            } else {
                                VecDeque::new()
                            };
                        }
                    }
                }
                "tool" => {
                    let Some(id) = message.tool_call_id.as_deref() else {
                        continue;
                    };
                    let Some((name, args)) = native_calls.get(id).cloned() else {
                        continue;
                    };
                    if !self.mark_seen(fnv1a64(&["tool", id, &name, &args, text])) {
                        continue;
                    }
                    // The CALL's identity, not its text: a result compacted
                    // after it was recorded is the same read, not a new one.
                    let first_sight = self.mark_seen(fnv1a64(&["tool-call", id, &name, &args]));
                    if let Some(payload) = successful_payload(text, false) {
                        self.record_result(
                            &name,
                            &args,
                            &payload,
                            &|p| key(message, p),
                            first_sight,
                        );
                    }
                }
                "user" => {
                    if text.contains("<tool_result>") {
                        let Some((name, args, owner)) = xml_calls.pop_front() else {
                            continue;
                        };
                        let owner = format!("{owner:x}");
                        let position = format!("{}", xml_calls.len());
                        if !self.mark_seen(fnv1a64(&["xml", &owner, &name, &args, text])) {
                            continue;
                        }
                        let first_sight =
                            self.mark_seen(fnv1a64(&["xml-call", &owner, &name, &args, &position]));
                        if let Some(payload) = successful_payload(text, true) {
                            self.record_result(
                                &name,
                                &args,
                                &payload,
                                &|p| key(message, p),
                                first_sight,
                            );
                        }
                    } else if (text.contains("[CONTEXT SUMMARY")
                        || text.contains("[AUTO-COMPACT SUMMARY")
                        || text.contains("[STRUCTURED SUMMARY"))
                        && self.mark_seen(fnv1a64(&["summary", text]))
                    {
                        self.absorb_summary(text);
                    }
                }
                _ => {}
            }
        }
    }

    fn record_result(
        &mut self,
        name: &str,
        args: &str,
        payload: &str,
        key: &dyn Fn(&str) -> String,
        first_sight: bool,
    ) {
        // A result compacted in place (stub / truncated head) is not a new
        // read: the full result was recorded before it was compacted. Seen
        // for the FIRST time already compacted — a history rebuilt on
        // resume — it is the only record left of that read: restore what
        // the stub names.
        if super::result_compaction::is_compacted_payload(payload) {
            if first_sight && name == "file_read" {
                self.restore_compacted_read(args, payload, key);
            }
            return;
        }
        let args: serde_json::Value = serde_json::from_str(args).unwrap_or_default();
        match name {
            "file_read" => {
                let Some(path) = arg_path(&args) else {
                    return;
                };
                let path = key(&path);
                let arg_range = args
                    .get("line_range")
                    .and_then(|r| r.as_array())
                    .and_then(|r| Some((r.first()?.as_u64()?, r.get(1)?.as_u64()?)))
                    .map(|(a, b)| (a as usize, b as usize));
                let parsed = serde_json::from_str::<serde_json::Value>(payload).ok();
                // An error payload or an "unchanged"/"outline" re-read note
                // carries no new delivered lines: never record as a read.
                if parsed.as_ref().is_some_and(|v| {
                    v.get("error").is_some()
                        || v.get(UNCHANGED_REREAD_NOTE_KEY).is_some()
                        || v.get(super::result_compaction::OUTLINE_REREAD_KEY)
                            .is_some()
                }) {
                    return;
                }
                // Hash the file text, not file_read's line-number prefixes:
                // the same range read raw and numbered is the same version.
                let content = parsed
                    .as_ref()
                    .and_then(crate::tools::line_numbers::raw_file_read_content);
                let content = content.as_deref();
                let total_lines = parsed
                    .as_ref()
                    .and_then(|v| v.get("total_lines"))
                    .and_then(|t| t.as_u64())
                    .map(|t| t as usize);
                let delivered = parsed
                    .as_ref()
                    .and_then(|v| super::result_compaction::delivered_file_read_span(&args, v));
                let (range, hash, partial, allow_whole) = match (content, &parsed, delivered) {
                    (Some(c), _, Some(span)) => (
                        span.ledger_range,
                        Some(fnv1a64(&[c])),
                        false,
                        span.whole_file || span.allow_whole_promotion,
                    ),
                    (Some(c), _, None) => (None, Some(fnv1a64(&[c])), true, false),
                    (None, Some(_), _) => (None, Some(fnv1a64(&[payload])), true, false),
                    (None, None, _) => (arg_range, Some(fnv1a64(&[payload])), true, false),
                };
                // With the index a chunk carries of the lines it does not
                // show (merged by line).
                let symbols = content
                    .map(|c| {
                        super::result_compaction::merged_symbols(
                            parsed.as_ref(),
                            c,
                            range.map_or(1, |r| r.0.max(1)),
                        )
                    })
                    .unwrap_or_default();
                self.record_file_read(
                    path,
                    range,
                    total_lines,
                    hash,
                    partial,
                    allow_whole,
                    symbols,
                );
            }
            "grep_search" => {
                let pattern = args
                    .get("pattern")
                    .and_then(|p| p.as_str())
                    .unwrap_or_default()
                    .to_string();
                if pattern.is_empty() {
                    return;
                }
                let path = key(args.get("path").and_then(|p| p.as_str()).unwrap_or("."));
                let parsed_search = serde_json::from_str::<serde_json::Value>(payload).ok();
                let matches = parsed_search.as_ref().and_then(|v| {
                    v.get("total_matches")
                        .or_else(|| v.get("count"))
                        .and_then(|n| n.as_u64())
                });
                let mut hits = parsed_search
                    .as_ref()
                    .and_then(super::result_compaction::single_file_grep_hits)
                    .map(|(_, hits)| hits)
                    .unwrap_or_default();
                let truncated_hits = hits.len().saturating_sub(LEDGER_MAX_SYMBOLS);
                if truncated_hits > 0 {
                    self.truncated_symbols = self.truncated_symbols.saturating_add(truncated_hits);
                    hits.truncate(LEDGER_MAX_SYMBOLS);
                }
                let seq = self.next_seq();
                let turn = self.turn;
                self.searches
                    .retain(|s| !(s.pattern == pattern && s.path == path));
                self.searches.push(LedgerSearch {
                    pattern,
                    path,
                    matches,
                    turn,
                    hits,
                    truncated_hits,
                    seq,
                });
                if self.searches.len() > LEDGER_MAX_SEARCHES {
                    self.searches.remove(0);
                    self.evicted_searches = self.evicted_searches.saturating_add(1);
                }
            }
            // Every file-mutating tool, with the dispatcher's own path
            // extraction: `file_multi_edit` names its paths inside `edits`
            // and `patch_apply` inside the diff — a top-level `path` lookup
            // missed both, so their edits never invalidated read coverage.
            "file_write" | "file_edit" | "file_multi_edit" | "file_delete" | "file_fim_edit"
            | "patch_apply" => {
                let mut paths: Vec<String> =
                    super::tool_dispatch::helpers::written_paths_for_tool_call(name, &args)
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                if paths.is_empty() {
                    paths.extend(arg_path(&args));
                }
                let mut recorded = HashSet::new();
                for path in paths {
                    let path = key(&path);
                    if recorded.insert(path.clone()) {
                        self.record_write(name, path);
                    }
                }
            }
            _ => {}
        }
    }

    fn record_write(&mut self, name: &str, path: String) {
        let turn = self.turn;
        let seq = self.next_seq();
        if let Some(entry) = self.files.iter_mut().find(|f| f.path == path) {
            // The recorded coverage (including any post-edit partial
            // coverage) now describes an older version.
            entry.modified_turn = Some(turn);
            entry.reread_since_modified = false;
        }
        if let Some(w) = self.writes.iter_mut().find(|w| w.path == path) {
            w.count += 1;
            w.last_turn = turn;
            w.tool = name.to_string();
            w.seq = seq;
        } else {
            self.writes.push(LedgerWrite {
                path,
                tool: name.to_string(),
                count: 1,
                last_turn: turn,
                seq,
            });
            if self.writes.len() > LEDGER_MAX_WRITES {
                self.writes.remove(0);
                self.evicted_writes = self.evicted_writes.saturating_add(1);
            }
        }
    }

    /// Restore a `file_read` from its compacted form (see `record_result`):
    /// a full stub gives coverage, line count, content hash, symbol index
    /// and the finding it carried; a slim stub its coverage; a truncated
    /// head the lines it shows. A superseded stub is skipped (the later read
    /// carrying its lines is recorded itself), and so is a stub that names
    /// no read of its own (an orphaned unchanged re-read note).
    fn restore_compacted_read(&mut self, args: &str, payload: &str, key: &dyn Fn(&str) -> String) {
        use super::result_compaction::COMPACTED_RESULT_KEY;
        let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
            return;
        };
        if v.get("superseded").is_some()
            || v.get("outline_only").and_then(|o| o.as_bool()) == Some(true)
        {
            return;
        }
        let args_v: serde_json::Value = serde_json::from_str(args).unwrap_or_default();
        let Some(path) = arg_path(&args_v) else {
            return;
        };
        let path = key(&path);
        let pair = |x: Option<&serde_json::Value>| -> Option<(usize, usize)> {
            let r = x?.as_array()?;
            Some((r.first()?.as_u64()? as usize, r.get(1)?.as_u64()? as usize))
        };
        let total_lines = v
            .get("total_lines")
            .and_then(|t| t.as_u64())
            .map(|t| t as usize);
        match v.get(COMPACTED_RESULT_KEY).and_then(|k| k.as_str()) {
            Some("stub") => {
                let hash = v
                    .get("content_hash")
                    .and_then(|h| h.as_str())
                    .and_then(|h| u64::from_str_radix(h, 16).ok());
                if hash.is_none() && v.get("slim").is_none() {
                    return;
                }
                let symbols: Vec<(usize, String)> = v
                    .get("symbols")
                    .and_then(|s| s.as_array())
                    .map(|s| {
                        s.iter()
                            .filter_map(|line| {
                                let (n, text) = line.as_str()?.split_once(": ")?;
                                Some((n.trim().parse().ok()?, text.to_string()))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let stub_shipped_count = v
                    .get("lines_in_result")
                    .or_else(|| v.get("lines_returned"))
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize);
                let raw_range =
                    pair(v.get("shown_line_range")).or_else(|| pair(v.get("line_range")));
                let range = match (raw_range, stub_shipped_count) {
                    (_, Some(0)) => None,
                    (Some((a, b)), Some(cnt)) => {
                        let start = a.min(b).max(1);
                        let mut end = a.max(b).min(start.saturating_add(cnt - 1));
                        if v.get("shown_line_range").is_some() {
                            if let Some(tot) = total_lines.filter(|&n| n > 0) {
                                end = end.min(tot);
                            }
                        }
                        (start <= end).then_some((start, end))
                    }
                    (None, Some(cnt)) if total_lines.is_some_and(|tot| tot > cnt) => Some((1, cnt)),
                    (other, _) => other,
                };
                let partial_by_count = match (stub_shipped_count, total_lines) {
                    (Some(cnt), Some(tot)) => cnt < tot,
                    (_, Some(0)) => true,
                    _ => false,
                };
                let has_arg_range = pair(args_v.get("line_range")).is_some();
                let is_chunked_or_partial = v
                    .get(super::result_compaction::CHUNKED_WHOLE_READ_KEY)
                    .and_then(|b| b.as_bool())
                    == Some(true)
                    || v.get("partial_read").and_then(|b| b.as_bool()) == Some(true)
                    || v.get("truncated").and_then(|b| b.as_bool()) == Some(true)
                    || v.get("has_more").and_then(|b| b.as_bool()) == Some(true)
                    || (v.get("shown_line_range").is_some() && !has_arg_range)
                    || partial_by_count;
                let has_positive_total = total_lines.is_some_and(|n| n > 0);
                let covers_all_lines = matches!(
                    (range, total_lines),
                    (Some((start, end)), Some(n)) if n > 0 && start <= 1 && end >= n
                );
                let has_whole_proof = has_positive_total
                    && !is_chunked_or_partial
                    && (covers_all_lines
                        || (range.is_none()
                            && (v.get("whole_read").and_then(|b| b.as_bool()) == Some(true)
                                || hash.is_some())));
                let partial = is_chunked_or_partial || (range.is_none() && !has_whole_proof);
                let allow_whole = has_positive_total && !is_chunked_or_partial;
                self.record_file_read(
                    path.clone(),
                    range,
                    total_lines,
                    hash,
                    partial,
                    allow_whole,
                    symbols,
                );
                if let Some(finding) = v.get("findings").and_then(|f| f.as_str()) {
                    let turn = self.turn;
                    if let Some(entry) = self.files.iter_mut().find(|f| f.path == path) {
                        if entry.note.is_none() {
                            entry.note =
                                Some((LedgerNoteSource::Summary, turn, truncate_note(finding)));
                        }
                    }
                }
            }
            Some("truncated") => {
                if v.get("content").and_then(|c| c.as_str()).is_some() {
                    if let Some(span) =
                        super::result_compaction::delivered_file_read_span(&args_v, &v)
                    {
                        let first_line = span.ledger_range.map_or(1, |r| r.0.max(1));
                        let symbols = v
                            .get("content")
                            .and_then(|c| c.as_str())
                            .map(|c| {
                                super::result_compaction::merged_symbols(Some(&v), c, first_line)
                            })
                            .unwrap_or_default();
                        self.record_file_read(
                            path,
                            span.ledger_range,
                            total_lines,
                            None,
                            false,
                            false,
                            symbols,
                        );
                    }
                    return;
                }
                let Some(raw_range) = pair(v.get("shown_line_range")) else {
                    return;
                };
                let stub_shipped_count = v
                    .get("lines_in_result")
                    .or_else(|| v.get("lines_returned"))
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize);
                if stub_shipped_count == Some(0) {
                    return;
                }
                let start = raw_range.0.min(raw_range.1).max(1);
                let mut end = raw_range.0.max(raw_range.1);
                if let Some(cnt) = stub_shipped_count {
                    end = end.min(start.saturating_add(cnt - 1));
                }
                if let Some(tot) = total_lines.filter(|&n| n > 0) {
                    end = end.min(tot);
                }
                if start > end {
                    return;
                }
                self.record_file_read(
                    path,
                    Some((start, end)),
                    total_lines,
                    None,
                    false,
                    false,
                    Vec::new(),
                );
            }
            _ => {}
        }
    }

    fn record_file_read(
        &mut self,
        path: String,
        range: Option<(usize, usize)>,
        total_lines: Option<usize>,
        hash: Option<u64>,
        partial: bool,
        allow_whole: bool,
        symbols: Vec<(usize, String)>,
    ) {
        let seq = self.next_seq();
        let turn = self.turn;
        // `None`: the content's hash is unknown (a slim stub or a truncated
        // head restored on resume) — nothing to compare a later read with.
        let hash = hash.map(|h| format!("{h:016x}"));
        let range = range.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        if let Some(entry) = self.files.iter_mut().find(|f| f.path == path) {
            // The recorded coverage belongs to another version when the SAME
            // exact range (or the whole file) now returns different content,
            // or when the file was modified and nothing was reread since.
            // Different ranges are never compared with each other, and a
            // range hash is never compared with a whole-file hash.
            let content_changed = hash.as_ref().is_some_and(|hash| {
                entry
                    .read_hashes
                    .iter()
                    .any(|(k, h)| *k == range && h != hash)
            });
            let edited_unseen = entry.modified_turn.is_some() && !entry.reread_since_modified;
            if content_changed || edited_unseen {
                // Fresh coverage of the new version: the old ranges,
                // whole-file flag, line count and findings are invalid.
                entry.whole_file = false;
                entry.ranges.clear();
                entry.read_hashes.clear();
                entry.total_lines = None;
                entry.note = None;
                entry.symbols.clear();
                entry.truncated_symbols = 0;
            }
            let dropped = Self::merge_symbols(&mut entry.symbols, symbols);
            if dropped > 0 {
                entry.truncated_symbols = entry.truncated_symbols.saturating_add(dropped);
                self.truncated_symbols = self.truncated_symbols.saturating_add(dropped);
            }
            entry.total_lines = total_lines.or(entry.total_lines);
            match range {
                Some(r) => merge_range(&mut entry.ranges, r),
                None if !partial && allow_whole && entry.total_lines.is_some_and(|n| n > 0) => {
                    entry.whole_file = true;
                }
                None => {}
            }
            entry.reads += 1;
            entry.last_read_turn = turn;
            entry.partial = partial;
            if let Some(hash) = hash {
                entry.content_hash = hash.clone();
                entry.read_hashes.retain(|(k, _)| *k != range);
                entry.read_hashes.push((range, hash));
                if entry.read_hashes.len() > LEDGER_MAX_RANGE_HASHES {
                    entry.read_hashes.remove(0);
                }
            }
            // Ranges spanning every line of a version whose line count is
            // known (> 0) cover the whole file, strictly when the delivery
            // was not a partial chunk or truncated head.
            if !entry.whole_file && !partial && allow_whole {
                if let (Some(n), [(1, end)]) = (entry.total_lines, entry.ranges.as_slice()) {
                    if n > 0 && *end >= n {
                        entry.whole_file = true;
                    }
                }
            }
            if entry.whole_file && !partial {
                // The current version has been read in full.
                entry.modified_turn = None;
                entry.reread_since_modified = false;
            } else if entry.modified_turn.is_some() {
                entry.reread_since_modified = true;
            }
            entry.seq = seq;
        } else {
            let mut ranges = Vec::new();
            if let Some(r) = range {
                merge_range(&mut ranges, r);
            }
            let mut merged = Vec::new();
            let dropped = Self::merge_symbols(&mut merged, symbols);
            if dropped > 0 {
                self.truncated_symbols = self.truncated_symbols.saturating_add(dropped);
            }
            let whole_file = !partial
                && allow_whole
                && total_lines.is_some_and(|n| {
                    n > 0
                        && (range.is_none() || matches!(ranges.as_slice(), [(1, end)] if *end >= n))
                });
            self.files.push(LedgerFileEntry {
                path,
                whole_file,
                ranges,
                total_lines,
                reads: 1,
                last_read_turn: turn,
                content_hash: hash.clone().unwrap_or_default(),
                partial,
                note: None,
                modified_turn: None,
                reread_since_modified: false,
                read_hashes: hash.map(|h| vec![(range, h)]).unwrap_or_default(),
                symbols: merged,
                truncated_symbols: dropped,
                seq,
            });
            if self.files.len() > LEDGER_MAX_FILES {
                // Oldest activity first.
                if let Some(oldest) = self
                    .files
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, f)| f.seq)
                    .map(|(i, _)| i)
                {
                    self.files.remove(oldest);
                    self.evicted_files = self.evicted_files.saturating_add(1);
                }
            }
        }
    }

    /// Merge `new` into `into` by line (sorted, deduplicated, bounded),
    /// returning how many items were dropped past `LEDGER_MAX_SYMBOLS`.
    fn merge_symbols(into: &mut Vec<(usize, String)>, new: Vec<(usize, String)>) -> usize {
        for (line, text) in new {
            if !into.iter().any(|(l, _)| *l == line) {
                into.push((line, text));
            }
        }
        into.sort_by_key(|(l, _)| *l);
        let dropped = into.len().saturating_sub(LEDGER_MAX_SYMBOLS);
        into.truncate(LEDGER_MAX_SYMBOLS);
        dropped
    }

    /// The recorded finding for `path` (model note or summary line), if any.
    pub fn file_finding(&self, path: &str) -> Option<String> {
        let path = path.trim().trim_start_matches("./");
        // An exact key first: after a worktree switch the other checkout's
        // `<abs>/src/a.rs` also ends with `/src/a.rs`.
        self.files
            .iter()
            .find(|f| f.path == path)
            .or_else(|| {
                self.files
                    .iter()
                    .find(|f| f.path.ends_with(&format!("/{path}")))
            })
            .and_then(|f| f.note.as_ref().map(|(_, _, n)| n.clone()))
    }

    fn absorb_model_notes(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let turn = self.turn;
        for entry in &mut self.files {
            if let Some(note) = note_for_path(text, &entry.path) {
                entry.note = Some((LedgerNoteSource::ModelNote, turn, note));
            }
        }
    }

    /// Per-file lines of a compaction summary (`- path: finding`) attach to
    /// files the ledger KNOWS were read — a summary can never add a file.
    pub fn absorb_summary(&mut self, text: &str) {
        let turn = self.turn;
        for line in text.lines() {
            let line = line.trim();
            let Some(body) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) else {
                continue;
            };
            let Some((raw_path, finding)) = body.split_once(": ") else {
                continue;
            };
            let candidate = raw_path.trim().trim_matches(['`', '*']).trim();
            let candidate = canonical_workspace_path(candidate, None);
            let candidate = candidate.as_str();
            let finding = finding.trim();
            if candidate.is_empty() || finding.chars().count() < 8 {
                continue;
            }
            // An exact key first (see `file_finding`).
            let Some(idx) = self
                .files
                .iter()
                .position(|f| f.path == candidate)
                .or_else(|| {
                    self.files.iter().position(|f| {
                        f.path.ends_with(&format!("/{candidate}"))
                            || candidate.ends_with(&format!("/{}", f.path))
                    })
                })
            else {
                continue;
            };
            let entry = &mut self.files[idx];
            // The model's own note is at least as current; a summary fills
            // an empty slot, replaces an older summary, or a model note that
            // predates the latest read.
            let replace = match &entry.note {
                None | Some((LedgerNoteSource::Summary, _, _)) => true,
                Some((LedgerNoteSource::ModelNote, t, _)) => *t < entry.last_read_turn,
            };
            if replace {
                // A summary cannot say which version of the file its finding
                // describes. While an edit has not been reread in full, it
                // may describe the pre-edit content: say so.
                let finding = match entry.modified_turn {
                    Some(t) => format!("(may predate your edit at turn {t}) {finding}"),
                    None => finding.to_string(),
                };
                entry.note = Some((LedgerNoteSource::Summary, turn, truncate_note(&finding)));
            }
        }
    }

    /// `symbols` as `"N: item; N: item"` within `max_tokens` (measured):
    /// full signatures, else every item by kind and name, else a prefix
    /// with `(+N more)` including any `pre_truncated` count-cap omissions.
    fn render_digest(
        symbols: &[(usize, String)],
        pre_truncated: usize,
        max_tokens: usize,
    ) -> String {
        use super::result_compaction::{fit_outline, Outline, OutlineBudgets};
        let join = |o: &Outline| -> String {
            let mut digest = o.lines.join("; ");
            let total_omitted = o.omitted.saturating_add(pre_truncated);
            if total_omitted > 0 {
                digest.push_str(&format!(" (+{total_omitted} more)"));
            }
            digest
        };
        let outline = fit_outline(symbols, OutlineBudgets::uniform(max_tokens), &mut |o| {
            crate::token_count::estimate_content_tokens(&join(o))
        });
        join(&outline)
    }

    fn render_file_parts<'a>(
        f: &'a LedgerFileEntry,
        presence: Option<&ContextPresence>,
    ) -> RenderedFileParts<'a> {
        let show_whole_coverage = f.whole_file && presence.is_none_or(|p| p.whole(&f.path));
        let coverage = if show_whole_coverage {
            match f.total_lines {
                Some(n) => format!("whole file ({n} lines)"),
                None => "whole file".to_string(),
            }
        } else if !f.ranges.is_empty() {
            let ranges = f
                .ranges
                .iter()
                .map(|(a, b)| format!("{a}-{b}"))
                .collect::<Vec<_>>()
                .join(", ");
            match f.total_lines {
                Some(n) => format!("lines {ranges} of {n}"),
                None => format!("lines {ranges}"),
            }
        } else if f.whole_file {
            match f.total_lines.filter(|&n| n > 0) {
                Some(n) => format!("lines 1-{n} of {n}"),
                None => "partial read".to_string(),
            }
        } else {
            match f.total_lines {
                Some(n) => format!("partial read ({n} lines)"),
                None => "partial read".to_string(),
            }
        };
        let mut line = format!(
            "- {} — {}; read {}x, last turn {}, hash {}",
            f.path,
            coverage,
            f.reads,
            f.last_read_turn,
            &f.content_hash[..8.min(f.content_hash.len())]
        );
        if show_whole_coverage && !f.ranges.is_empty() {
            let ranges = f
                .ranges
                .iter()
                .map(|(a, b)| format!("{a}-{b}"))
                .collect::<Vec<_>>()
                .join(", ");
            line.push_str(&format!(" (also ranges {ranges})"));
        }
        if f.partial {
            line.push_str(" (result was truncated: partial view)");
        }
        if let Some(t) = f.modified_turn {
            if !f.reread_since_modified {
                line.push_str(&format!(
                    " [you modified it at turn {t} — the coverage and notes here describe the \
                     pre-edit version; re-read if you need the new content]"
                ));
            } else if f.ranges.is_empty() {
                line.push_str(&format!(
                    " [you modified it at turn {t}; the re-read since was truncated — parts of \
                     the current version not seen]"
                ));
            } else {
                let ranges = f
                    .ranges
                    .iter()
                    .map(|(a, b)| format!("{a}-{b}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                line.push_str(&format!(
                    " [you modified it at turn {t}; only lines {ranges} re-read since — other \
                     lines not seen in their current version]"
                ));
            }
        }
        let mut symbols_part = None;
        if let Some(presence) = presence {
            let fmt_ranges = |r: &[(usize, usize)]| {
                r.iter()
                    .map(|(a, b)| format!("{a}-{b}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let in_ranges = presence.ranges(&f.path);
            let presence_covers_all = f
                .total_lines
                .is_some_and(|n| n > 0 && matches!(in_ranges.as_slice(), [(1, end)] if *end >= n));
            if presence.whole(&f.path) {
                line.push_str(" [content in context]");
            } else if let (true, Some(n)) = (presence_covers_all, f.total_lines) {
                line.push_str(&format!(" [in context: lines 1-{n} (all {n} lines)]"));
            } else if !in_ranges.is_empty() {
                line.push_str(&format!(
                    " [in context: lines {} only — other lines NOT in context]",
                    fmt_ranges(&in_ranges)
                ));
            } else {
                line.push_str(" [content NOT in context]");
            }
            if !presence.whole(&f.path) && !presence_covers_all && !f.symbols.is_empty() {
                symbols_part = Some((
                    "\n  symbols (index, not code; [doc] = documented): ",
                    f.symbols.as_slice(),
                    f.truncated_symbols,
                ));
            }
        }
        let note_suffix = if let Some((source, _, note)) = &f.note {
            let label = match source {
                LedgerNoteSource::ModelNote => "your note",
                LedgerNoteSource::Summary => "summary",
            };
            format!("\n  {label}: {note}")
        } else {
            String::new()
        };
        (line, symbols_part, note_suffix)
    }

    /// Render the ledger within `max_tokens` (measured with
    /// `estimate_content_tokens`). Deliverables first, then files newest
    /// first, then searches; the oldest entries are dropped first when the
    /// cap is hit, and the omission is stated. `None` when there is nothing
    /// to report or not even the header fits.
    pub fn render(&self, max_tokens: usize) -> Option<String> {
        self.render_with(max_tokens, None)
    }

    /// [`Self::render`] for a request whose history is `presence`: every
    /// file line says whether its content is still in context, and files
    /// whose content is gone carry their symbol digest — so the model knows
    /// which files it must re-read (a range) before citing, instead of
    /// answering from memory of dropped content.
    pub(crate) fn render_in_context(
        &self,
        max_tokens: usize,
        presence: &ContextPresence,
    ) -> Option<String> {
        self.render_with(max_tokens, Some(presence))
    }

    fn render_with(&self, max_tokens: usize, presence: Option<&ContextPresence>) -> Option<String> {
        use crate::token_count::estimate_content_tokens;
        if self.is_empty() {
            return None;
        }
        // Per-line costs approximate the joined text; verify the real
        // measure and re-render against a tighter limit when the join came
        // out larger (so the omission footer is never the part that is cut).
        let mut limit = max_tokens;
        for _ in 0..8 {
            let out = self.render_within(limit, presence)?;
            let measured = estimate_content_tokens(&out);
            if measured <= max_tokens {
                return Some(out);
            }
            limit = limit.checked_sub(measured - max_tokens + 8)?;
        }
        None
    }

    fn render_within(
        &self,
        max_tokens: usize,
        presence: Option<&ContextPresence>,
    ) -> Option<String> {
        use crate::token_count::estimate_content_tokens;
        let header = if presence.is_some() {
            format!(
                "{WORK_LEDGER_HEADER} — turn {}\n\
                 Built from your own successful tool results in this task. Each file says \
                 whether its content is still in your context. [content in context]: use it, \
                 do not read it again. [content NOT in context]: only this record survives — \
                 the symbol index gives definitions and line numbers, not code. Before quoting \
                 code or citing exact lines from such a file, re-read just the line range you \
                 need (file_read with line_range); never answer from memory of content that \
                 is not in context. Do not re-read whole files only to rebuild this record.{}",
                self.turn,
                if presence.is_some_and(|p| {
                    self.files.iter().any(|f| {
                        !p.whole(&f.path)
                            && p.ranges(&f.path).is_empty()
                            && (p.was_evicted_by_budget(&f.path)
                                || p.had_budget_drop()
                                || self.had_budget_eviction)
                    })
                }) {
                    // Live 65,536 rerun: the model tried to hold all 14 files
                    // at once before writing (98 reads, 14 distinct). Say
                    // plainly that the window cannot, and how to proceed —
                    // strictly when budget compaction/trimming evicted the file.
                    "\nYour context cannot hold every file at once. Work one part at a time: \
                     read what that part needs, then WRITE its findings — with exact \
                     path:line citations — in your reply right away (your own text stays in \
                     context), and move on. Do not re-read files you have already written \
                     up; do not wait until everything is in context before writing."
                } else {
                    ""
                }
            )
        } else {
            format!(
                "{WORK_LEDGER_HEADER} — turn {}\n\
                 Built from your own successful tool results in this task. Your earlier \
                 findings are summarised here; they are not the file contents. Before quoting \
                 code or citing exact lines, make sure those lines are in your context — \
                 re-read just the range you need if they are not.",
                self.turn
            )
        };
        let mut writes: Vec<&LedgerWrite> = self.writes.iter().collect();
        writes.sort_by_key(|w| std::cmp::Reverse(w.seq));
        let mut files: Vec<&LedgerFileEntry> = self.files.iter().collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.seq));
        let mut searches: Vec<&LedgerSearch> = self.searches.iter().collect();
        searches.sort_by_key(|s| std::cmp::Reverse(s.seq));

        type LazyEntry<'a> = (
            String,
            Option<(&'static str, &'a [(usize, String)], usize)>,
            String,
        );
        let deliverables_title = if self.evicted_writes > 0 {
            format!(
                "Deliverables (files you wrote/edited successfully; {} older evicted at {LEDGER_MAX_WRITES} cap):",
                self.evicted_writes
            )
        } else {
            "Deliverables (files you wrote/edited successfully):".to_string()
        };
        let files_title = if self.evicted_files > 0 {
            format!(
                "Files already read (newest first; {} older evicted at {LEDGER_MAX_FILES} cap):",
                self.evicted_files
            )
        } else {
            "Files already read (newest first):".to_string()
        };
        let searches_title = if self.evicted_searches > 0 {
            format!(
                "Searches already run ({} older evicted at {LEDGER_MAX_SEARCHES} cap):",
                self.evicted_searches
            )
        } else {
            "Searches already run:".to_string()
        };
        let sections: [(String, Vec<LazyEntry<'_>>); 3] = [
            (
                deliverables_title,
                writes
                    .iter()
                    .map(|w| {
                        (
                            format!(
                                "- {} — {} x{}, last turn {}",
                                w.path, w.tool, w.count, w.last_turn
                            ),
                            None,
                            String::new(),
                        )
                    })
                    .collect(),
            ),
            (
                files_title,
                files
                    .iter()
                    .map(|f| Self::render_file_parts(f, presence))
                    .collect(),
            ),
            (
                searches_title,
                searches
                    .iter()
                    .map(|s| {
                        let matches = s
                            .matches
                            .map(|m| format!("{m} matches"))
                            .unwrap_or_else(|| "results".to_string());
                        let line = format!(
                            "- grep {:?} in {} → {}, turn {}",
                            s.pattern, s.path, matches, s.turn
                        );
                        let hits_part = (!s.hits.is_empty()).then_some((
                            "\n  hits (line: text): ",
                            s.hits.as_slice(),
                            s.truncated_hits,
                        ));
                        (line, hits_part, String::new())
                    })
                    .collect(),
            ),
        ];

        let base_costs: Vec<Vec<usize>> = sections
            .iter()
            .map(|(_, entries)| {
                entries
                    .iter()
                    .map(|(head, _, suffix)| {
                        estimate_content_tokens(&format!("{head}{suffix}")) + 1
                    })
                    .collect()
            })
            .collect();
        let title_costs: [usize; 3] = [
            estimate_content_tokens(&sections[0].0) + 1,
            estimate_content_tokens(&sections[1].0) + 1,
            estimate_content_tokens(&sections[2].0) + 1,
        ];

        // Room kept for the omission + cap-eviction footers.
        const FOOTER_RESERVE: usize = 16;
        let cap_footer = self.render_cap_eviction_footer();
        let cap_footer_cost = if cap_footer.is_empty() {
            0
        } else {
            estimate_content_tokens(&cap_footer) + 2
        };
        let footer_reserve = FOOTER_RESERVE.saturating_add(cap_footer_cost);
        let mut used = estimate_content_tokens(&header);
        if used + footer_reserve > max_tokens {
            return None;
        }
        let mut out = header;
        let mut omitted = 0usize;
        for (sec_idx, (title, entries)) in sections.iter().enumerate() {
            let title_cost = title_costs[sec_idx];
            let mut section = String::new();
            for (i, (base_head, opt_digest, suffix)) in entries.iter().enumerate() {
                let title_extra = if section.is_empty() { title_cost } else { 0 };
                let self_base_cost = base_costs[sec_idx][i];
                if used + title_extra + self_base_cost + footer_reserve > max_tokens {
                    omitted += entries.len() - i;
                    break;
                }
                let rendered_line = if let Some((digest_label, items, pre_truncated)) = opt_digest {
                    let avail_after_self = max_tokens
                        .saturating_sub(used + title_extra + self_base_cost + footer_reserve);
                    // Reserve base lines of subsequent entries that fit so a
                    // large earlier symbol/hit list never starves later entries.
                    let mut later_base = 0usize;
                    let mut later_digests = 0usize;
                    for j in (i + 1)..entries.len() {
                        if later_base + base_costs[sec_idx][j] <= avail_after_self {
                            later_base += base_costs[sec_idx][j];
                            if entries[j].1.is_some() {
                                later_digests += 1;
                            }
                        }
                    }
                    for next_sec in (sec_idx + 1)..sections.len() {
                        if sections[next_sec].1.is_empty() {
                            continue;
                        }
                        if later_base + title_costs[next_sec] <= avail_after_self {
                            later_base += title_costs[next_sec];
                        }
                        for (j, next_entry) in sections[next_sec].1.iter().enumerate() {
                            if later_base + base_costs[next_sec][j] <= avail_after_self {
                                later_base += base_costs[next_sec][j];
                                if next_entry.1.is_some() {
                                    later_digests += 1;
                                }
                            }
                        }
                    }
                    let after_bases = avail_after_self.saturating_sub(later_base);
                    let fair_share = after_bases / (later_digests + 1);
                    let label_cost = estimate_content_tokens(digest_label);
                    let item_budget = fair_share.saturating_sub(label_cost);
                    if item_budget > 0 {
                        let digest = Self::render_digest(items, *pre_truncated, item_budget);
                        let with_digest = format!("{base_head}{digest_label}{digest}{suffix}");
                        let full_cost = estimate_content_tokens(&with_digest) + 1 + title_extra;
                        if used + full_cost + footer_reserve <= max_tokens && !digest.is_empty() {
                            with_digest
                        } else {
                            format!("{base_head}{suffix}")
                        }
                    } else {
                        format!("{base_head}{suffix}")
                    }
                } else {
                    format!("{base_head}{suffix}")
                };
                let cost = estimate_content_tokens(&rendered_line) + 1 + title_extra;
                if used + cost + footer_reserve > max_tokens {
                    omitted += entries.len() - i;
                    break;
                }
                if section.is_empty() {
                    section.push_str(title);
                }
                section.push('\n');
                section.push_str(&rendered_line);
                used += cost;
            }
            if !section.is_empty() {
                out.push_str("\n\n");
                out.push_str(&section);
            }
        }
        if omitted > 0 {
            out.push_str(&format!(
                "\n({omitted} older ledger entr{} omitted to stay within budget)",
                if omitted == 1 { "y" } else { "ies" }
            ));
        }
        if !cap_footer.is_empty() {
            out.push_str(&cap_footer);
        }
        Some(out)
    }

    fn render_cap_eviction_footer(&self) -> String {
        let mut parts = Vec::new();
        if self.evicted_writes > 0 {
            parts.push(format!(
                "{} older write{}",
                self.evicted_writes,
                if self.evicted_writes == 1 { "" } else { "s" }
            ));
        }
        if self.evicted_files > 0 {
            parts.push(format!(
                "{} older file{}",
                self.evicted_files,
                if self.evicted_files == 1 { "" } else { "s" }
            ));
        }
        if self.evicted_searches > 0 {
            parts.push(format!(
                "{} older search{}",
                self.evicted_searches,
                if self.evicted_searches == 1 { "" } else { "es" }
            ));
        }
        if self.truncated_symbols > 0 {
            parts.push(format!(
                "{} symbol/hit digest item{}",
                self.truncated_symbols,
                if self.truncated_symbols == 1 { "" } else { "s" }
            ));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!(
                "\n(older entries evicted at ledger cap: {})",
                parts.join(", ")
            )
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/context/context_test.rs"]
mod tests;
