use anyhow::Result;
use tracing::debug;
use uuid::Uuid;

use super::tui_events::AgentEvent;
use super::*;
use crate::analysis::vector_store::EmbeddingProvider;
use crate::session::cache::LlmCacheEntry;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, Default)]
struct AgentLlmTimingSlot {
    prev_tools_hash: Option<u64>,
    prev_system_hash: Option<u64>,
    prev_message_hashes: Vec<u64>,
    latest_breakdown: Option<super::llm_wait::LlmTimingBreakdown>,
}

static AGENT_LLM_TIMING_SLOTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, AgentLlmTimingSlot>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(crate) fn remove_llm_timing_slot(key: usize) {
    if let Ok(mut map) = AGENT_LLM_TIMING_SLOTS.lock() {
        map.remove(&key);
    }
}

pub(crate) fn clear_llm_timing_slot(key: usize) {
    if let Ok(mut map) = AGENT_LLM_TIMING_SLOTS.lock() {
        map.remove(&key);
    }
}

fn hash_message_for_prefix(msg: &Message) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    msg.role.hash(&mut hasher);
    msg.content.text_all().hash(&mut hasher);
    msg.tool_call_id.hash(&mut hasher);
    if let Some(ref calls) = msg.tool_calls {
        for call in calls {
            call.id.hash(&mut hasher);
            call.function.name.hash(&mut hasher);
            call.function.arguments.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn hash_tools_for_prefix(tools: &Option<Vec<crate::api::types::ToolDefinition>>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match tools {
        None => 0u8.hash(&mut hasher),
        Some(defs) => {
            1u8.hash(&mut hasher);
            defs.len().hash(&mut hasher);
            for d in defs {
                d.function.name.hash(&mut hasher);
                d.function.description.hash(&mut hasher);
                d.function.parameters.to_string().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

/// Providers may repeat cumulative snapshots or briefly send smaller ones.
/// Session counters and events must add only new tokens, like the run ledger.
#[cfg(test)]
fn streaming_usage_delta(
    previous: &mut crate::api::Usage,
    current: &crate::api::Usage,
) -> (u64, u64) {
    let (prompt, completion, _) = streaming_usage_delta_with_total(previous, current);
    (prompt, completion)
}

fn streaming_usage_delta_with_total(
    previous: &mut crate::api::Usage,
    current: &crate::api::Usage,
) -> (u64, u64, u64) {
    let prev_total = previous.total_tokens;
    let prompt = current.prompt_tokens.saturating_sub(previous.prompt_tokens) as u64;
    let completion = current
        .completion_tokens
        .saturating_sub(previous.completion_tokens) as u64;
    previous.prompt_tokens = previous.prompt_tokens.max(current.prompt_tokens);
    previous.completion_tokens = previous.completion_tokens.max(current.completion_tokens);
    previous.total_tokens = previous.total_tokens.max(current.total_tokens).max(
        previous
            .prompt_tokens
            .saturating_add(previous.completion_tokens),
    );
    let total = previous.total_tokens.saturating_sub(prev_total) as u64;
    previous.cost = current.cost;
    previous.reasoning_tokens = match (previous.reasoning_tokens, current.reasoning_tokens) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    previous.completion_tokens_details = crate::api::types::merge_completion_details_max(
        previous.completion_tokens_details.as_ref(),
        current.completion_tokens_details.as_ref(),
    );
    previous.prompt_tokens_details = crate::api::types::merge_prompt_details_max(
        previous.prompt_tokens_details.as_ref(),
        current.prompt_tokens_details.as_ref(),
    );
    (prompt, completion, total)
}

/// Char budget for one streaming response on a mutation task (~8k tokens).
/// Past it with no tool call in flight, the response is a runaway monologue:
/// measured 2026-08-24 on TB 3.0 `cli-2ph-simplex`, where two such responses
/// (~1,059 log lines in the first) consumed a 2500s task timeout without a
/// single edit. Cutting the stream lets the no-action escalation fire on
/// schedule instead of after a 20-minute stall.
pub(crate) const MONOLOGUE_CHAR_BUDGET: usize = 32_000;

/// The cutoff condition: over budget, no tool call in flight (native calls
/// parsed, or XML tool markup in the content), and a mutation task. Read-only
/// tasks and plain chat are exempt — long prose is the deliverable there.
pub(crate) fn is_runaway_monologue(
    streamed_chars: usize,
    tool_call_in_flight: bool,
    requires_mutation: bool,
) -> bool {
    requires_mutation && !tool_call_in_flight && streamed_chars > MONOLOGUE_CHAR_BUDGET
}

/// Marker appended to truncated content so the model sees in its own history
/// that the monologue was cut, and what to do instead.
fn monologue_cut_notice(chars: usize) -> String {
    format!(
        "\n\n[selfware: response truncated at {chars} chars — long analysis produced \
         no tool call; respond with the next tool call only]"
    )
}

/// All tool-call / reasoning markup regions that local models may emit
/// inside `content` and that must be hidden from display. Each entry is
/// `(open_tag, close_tag)`; the streaming renderer suppresses everything
/// between (and including) them. The recorded `content` is never touched —
/// the parser still sees every byte.
///
/// Indices 2..=4 are reasoning regions (see [`is_think_tag`]); the rest are
/// tool-call regions. Keep the first five in place: tests and the wait-phase
/// classifier address them by index.
const SUPPRESSED_TAGS: &[(&str, &str)] = &[
    ("<tool_call>", "</tool_call>"),
    ("<tool>", "</tool>"),
    ("<think>", "</think>"),
    ("<thinking>", "</thinking>"),
    ("<|channel>", "<channel|>"),
    // Bare Qwen call without the `<tool_call>` wrapper (the parser accepts it).
    ("<function=", "</function>"),
    // Kimi/Moonshot tool section and bare call.
    ("<|open|>tools", "<|close|>tools"),
    ("<|open|>call ", "<|close|>call"),
    // DeepSeek V4 DSML and tool_calls wrappers.
    ("<｜DSML｜function_calls>", "</｜DSML｜function_calls>"),
    ("<|DSML|function_calls>", "</|DSML|function_calls>"),
    ("<｜DSML｜invoke", "</｜DSML｜invoke>"),
    ("<|DSML|invoke", "</|DSML|invoke>"),
    ("<｜tool▁calls▁begin｜>", "<｜tool▁calls▁end｜>"),
    ("<|tool_calls_begin|>", "<|tool_calls_end|>"),
    ("<｜tool▁call▁begin｜>", "<｜tool▁call▁end｜>"),
    ("<|tool_call_begin|>", "<|tool_call_end|>"),
    // FunctionGemma / Gemma 3-4 function calls & reasoning blocks.
    ("<start_function_call>", "<end_function_call>"),
    ("<thought>", "</thought>"),
    // Llama 3 python_tag tool calls & Mistral [TOOL_CALLS] sections.
    ("<|python_tag|>", "<|eom_id|>"),
    ("[TOOL_CALLS]", "[/TOOL_CALLS]"),
];

/// Whether a [`SUPPRESSED_TAGS`] index is a reasoning region (its inner text
/// is reasoning, not a tool call).
fn is_think_tag(idx: usize) -> bool {
    matches!(idx, 2..=4)
        || matches!(
            SUPPRESSED_TAGS.get(idx),
            Some(&(open, _)) if open == "<thought>"
        )
}

/// Wrapper / closing tokens that carry nothing displayable on their own and
/// must be dropped when they appear OUTSIDE a suppressed region: a stray
/// `</tool_call>` after a bare `<function=…></function>` call or a `<tool>`
/// block (seen live on qwen38-flash-next, 0.9.1), a doubled closer, Kimi
/// section separators. Only exact tokens are listed — none can occur in
/// ordinary prose.
const STRAY_MARKUP: &[&str] = &[
    "</tool_call>",
    "</tool>",
    "</function>",
    "</think>",
    "</thinking>",
    "</thought>",
    "<channel|>",
    "<|close|>tools",
    "<|close|>call",
    "<|close|>message",
    "<|close|>argument",
    "<|sep|>",
    "</｜DSML｜function_calls>",
    "</|DSML|function_calls>",
    "</｜DSML｜invoke>",
    "</|DSML|invoke>",
    "<｜tool▁calls▁end｜>",
    "<|tool_calls_end|>",
    "<｜tool▁call▁end｜>",
    "<|tool_call_end|>",
    "<end_function_call>",
    "<|eom_id|>",
    "[/TOOL_CALLS]",
];

/// Find the earliest opening tag from `SUPPRESSED_TAGS` in `buf`.
/// Returns `(byte_offset, tag_index)` or `None`.
fn find_earliest_open_tag(buf: &str) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (i, &(open, _)) in SUPPRESSED_TAGS.iter().enumerate() {
        if let Some(pos) = buf.find(open) {
            if best.is_none() || best.is_some_and(|(b, _)| pos < b) {
                best = Some((pos, i));
            }
        }
    }
    best
}

/// Find the earliest stray markup token in `buf`: `(byte_offset, len)`.
/// At equal offsets the longest token wins.
fn find_earliest_stray(buf: &str) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for tok in STRAY_MARKUP {
        if let Some(pos) = buf.find(tok) {
            let better = match best {
                None => true,
                Some((b, len)) => pos < b || (pos == b && tok.len() > len),
            };
            if better {
                best = Some((pos, tok.len()));
            }
        }
    }
    best
}

/// Byte offset where a trailing, possibly-incomplete markup token starts:
/// `buf` ends with a proper prefix of an opening tag or a stray token, so
/// the rest of it may arrive in the next chunk. `None` when the tail is
/// plain text.
fn partial_markup_start(buf: &str) -> Option<usize> {
    let tokens = SUPPRESSED_TAGS
        .iter()
        .map(|(open, _)| *open)
        .chain(STRAY_MARKUP.iter().copied());
    let mut longest = 0;
    for tok in tokens {
        for prefix_len in (1..tok.len()).rev() {
            if prefix_len <= longest {
                break;
            }
            if !tok.is_char_boundary(prefix_len) {
                continue;
            }
            if buf.ends_with(&tok[..prefix_len]) {
                longest = prefix_len;
                break;
            }
        }
    }
    (longest > 0).then(|| buf.len() - longest)
}

/// Check if `buf` ends with a prefix of any opening suppressed tag or stray
/// markup token, indicating we should buffer instead of printing (the rest
/// of the tag may arrive in the next chunk).
#[cfg(test)]
fn has_partial_tag_at_end(buf: &str) -> bool {
    partial_markup_start(buf).is_some()
}

/// Remove closing suppressed tags that have no opener in `text` (e.g. a
/// native-FC model echoing `</tool_call>` after its call). The opener-driven
/// filter never sees them, so they leaked into the chat as a bare
/// `</tool_call>` message (0.9.1 TUI field finding).
pub(crate) fn strip_orphan_close_tags(text: &str) -> std::borrow::Cow<'_, str> {
    if !SUPPRESSED_TAGS
        .iter()
        .any(|(_, close)| text.contains(close))
    {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = text.to_string();
    for (_, close) in SUPPRESSED_TAGS {
        out = out.replace(close, "");
    }
    std::borrow::Cow::Owned(out)
}

/// The user-visible part of a complete model response: every suppressed
/// block (tool-call markup, `<think>` reasoning) and any stray closing tag
/// removed — the same text the streaming filter would have shown.
pub(crate) fn visible_response_text(content: &str) -> String {
    let mut rest = content;
    let mut out = String::new();
    while let Some((start, idx)) = find_earliest_open_tag(rest) {
        out.push_str(&rest[..start]);
        let (open, close) = SUPPRESSED_TAGS[idx];
        let after_open = &rest[start + open.len()..];
        match after_open.find(close) {
            Some(end) => rest = &after_open[end + close.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    strip_orphan_close_tags(&out).trim().to_string()
}

/// Extract a tool name from a suppressed XML block for a clean one-line
/// summary.  Tries `<name>x</name>` (used by `<tool>` blocks), the
/// existing `<function=x>` / `<function>x</function>` patterns, and Kimi's
/// `call tool="x"`.
fn extract_display_name(xml: &str) -> Option<String> {
    // <name>tool_name</name> — used in <tool> blocks from Qwen
    if let Some(start) = xml.find("<name>") {
        let rest = &xml[start + "<name>".len()..];
        if let Some(end) = rest.find("</name>") {
            let name = rest[..end].trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    if let Some(start) = xml.find("call tool=\"") {
        let rest = &xml[start + "call tool=\"".len()..];
        if let Some(end) = rest.find('"') {
            let name = rest[..end].trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    // DeepSeek DSML: <｜DSML｜invoke name="tool_name"> or <|DSML|invoke name="tool_name">
    if let Some(start) = xml.find("invoke name=\"") {
        let rest = &xml[start + "invoke name=\"".len()..];
        if let Some(end) = rest.find('"') {
            let name = rest[..end].trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    // DeepSeek tool_call_begin: <｜tool▁call▁begin｜>function<｜tool▁sep｜>tool_name
    for sep in ["<｜tool▁sep｜>", "<|tool_sep|>"] {
        if let Some(pos) = xml.find(sep) {
            let after = &xml[pos + sep.len()..];
            let candidate = after
                .trim_start()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !candidate.is_empty() && candidate != "function" {
                return Some(candidate.to_string());
            }
        }
    }
    // FunctionGemma: <start_function_call>call:tool_name{...}<end_function_call>
    if let Some(pos) = xml.find("call:") {
        let after = &xml[pos + "call:".len()..];
        let candidate = after
            .trim_start()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.')
            .next()
            .unwrap_or("");
        if !candidate.is_empty() {
            return Some(candidate.to_string());
        }
    }
    Agent::extract_tool_name(xml)
}

/// One displayable piece of a streamed response after markup filtering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DisplayPiece {
    /// Prose to show.
    Text(String),
    /// A suppressed tool-call region closed; carries the tool name when one
    /// could be read from the markup.
    ToolCall(Option<String>),
    /// The trimmed inner text of an inline reasoning block
    /// (`<think>…</think>` and friends).
    Think(String),
}

/// Incremental display filter for streamed `content`: turns raw chunks into
/// [`DisplayPiece`]s so no tool-call markup (opening tag, body, closing tag,
/// a stray closer after the region, Kimi section tokens) ever reaches the
/// terminal or the TUI, even when a tag is split across chunks. It only
/// decides what is SHOWN; the caller keeps accumulating the raw content for
/// the parser.
#[derive(Debug, Default)]
pub(crate) struct StreamDisplayFilter {
    buf: String,
    inside: Option<usize>,
}

impl StreamDisplayFilter {
    /// Whether the stream is currently inside a suppressed region.
    #[cfg(test)]
    pub(crate) fn inside_region(&self) -> bool {
        self.inside.is_some()
    }

    /// Whether the stream is currently inside an inline reasoning region.
    pub(crate) fn inside_think(&self) -> bool {
        self.inside.is_some_and(is_think_tag)
    }

    /// Whether the stream is currently inside a tool-call region.
    pub(crate) fn inside_tool_call(&self) -> bool {
        self.inside.is_some_and(|i| !is_think_tag(i))
    }

    /// Peek at the tool name inside an open tool-call region (`Some(name)`
    /// once the `<function=name>` / `<name>` tag has streamed, or `Some("")`
    /// while the tag header is still arriving).
    pub(crate) fn current_tool_name(&self) -> Option<String> {
        if self.inside_tool_call() {
            Some(extract_display_name(&self.buf).unwrap_or_default())
        } else {
            None
        }
    }

    /// Peek at the inner text of an open inline reasoning region (`<think>…</think>`).
    pub(crate) fn current_think_text(&self) -> Option<&str> {
        let idx = self.inside.filter(|&i| is_think_tag(i))?;
        let (open, _) = SUPPRESSED_TAGS[idx];
        self.buf.strip_prefix(open)
    }

    /// Feed one chunk; returns the pieces that are ready to display.
    pub(crate) fn push(&mut self, text: &str) -> Vec<DisplayPiece> {
        self.buf.push_str(text);
        let mut out = Vec::new();
        loop {
            if let Some(idx) = self.inside {
                let (open, close) = SUPPRESSED_TAGS[idx];
                let Some(end_pos) = self.buf.find(close) else {
                    break; // wait for the closing tag
                };
                let end = end_pos + close.len();
                let block: String = self.buf.drain(..end).collect();
                self.inside = None;
                if is_think_tag(idx) {
                    let inner = &block[open.len()..block.len() - close.len()];
                    let trimmed = inner.trim();
                    if !trimmed.is_empty() {
                        out.push(DisplayPiece::Think(trimmed.to_string()));
                    }
                } else {
                    out.push(DisplayPiece::ToolCall(extract_display_name(&block)));
                }
                continue;
            }
            let open = find_earliest_open_tag(&self.buf);
            let stray = find_earliest_stray(&self.buf);
            let open_first = match (open, stray) {
                (Some((pos, _)), Some((stray_pos, _))) => pos <= stray_pos,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if let (true, Some((pos, idx))) = (open_first, open) {
                Self::push_text(&mut out, &self.buf[..pos]);
                self.buf.drain(..pos);
                self.inside = Some(idx);
            } else if let Some((pos, len)) = stray {
                Self::push_text(&mut out, &self.buf[..pos]);
                self.buf.drain(..pos + len);
            } else {
                let keep_from = partial_markup_start(&self.buf).unwrap_or(self.buf.len());
                Self::push_text(&mut out, &self.buf[..keep_from]);
                self.buf.drain(..keep_from);
                break;
            }
        }
        out
    }

    /// End of stream: a held partial token was plain text after all and is
    /// shown; an unclosed region stays hidden (its text is not displayed —
    /// callers that must show the answer compare against what WAS shown).
    pub(crate) fn finish(&mut self) -> Vec<DisplayPiece> {
        let mut out = Vec::new();
        if self.inside.is_none() {
            Self::push_text(&mut out, &self.buf);
        }
        self.inside = None;
        self.buf.clear();
        out
    }

    fn push_text(out: &mut Vec<DisplayPiece>, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(DisplayPiece::Text(prev)) = out.last_mut() {
            prev.push_str(text);
        } else {
            out.push(DisplayPiece::Text(text.to_string()));
        }
    }
}

/// Whether a finished stream produced nothing AND never explained why.
///
/// Extracted as a pure function so the discrimination can be tested
/// exhaustively. It is the part that silently regresses: every argument here
/// has a benign case that must stay `Ok`, and widening the condition by one
/// term turns an honest empty response into a spurious failure.
///
/// Note on coverage: this covers the DECISION only. That the decision reaches
/// the non-streaming fallback at both call sites is behavioural, and is covered
/// by the container fixture in target/install-validation (a server that answers
/// `[DONE]` when streamed and a real completion when not), not by this crate's
/// unit tests.
pub(crate) fn is_unexplained_empty_stream(
    no_content: bool,
    no_reasoning: bool,
    no_tool_calls: bool,
    provider_explained_itself: bool,
    cancelled: bool,
) -> bool {
    no_content && no_reasoning && no_tool_calls && !provider_explained_itself && !cancelled
}

/// Whether the consumer's loop ended on a stream that PRODUCED output but
/// never reached an accepted terminal indication — the [DONE] sentinel or a
/// provider `finish_reason` — and did not exit for a deliberate reason
/// (caller cancel, runaway-monologue cutoff).
///
/// This is the consumer-side mirror of the producer's `collect()` terminal
/// contract (see `crate::api::streaming::StreamingResponse::collect`), so the
/// two sides agree on what "complete" means: the same shapes the producer
/// fails with a typed protocol error must also fail here instead of being
/// promoted to a stored success with a synthesized `finish_reason: stream_end`.
/// Deliberate truncations — cancel and the runaway-monologue cutoff — are not
/// incomplete-provider streams and stay `Ok` with their own recovery
/// semantics. All-empty streams are excluded: they fall through to
/// [`is_unexplained_empty_stream`] so the `EmptyStream` discrimination is
/// preserved exactly.
pub(crate) fn stream_ended_truncated_without_terminal(
    ended_with_done: bool,
    has_finish_reason: bool,
    produced_output: bool,
    cancelled: bool,
    runaway_cut: bool,
) -> bool {
    !ended_with_done && !has_finish_reason && produced_output && !cancelled && !runaway_cut
}

/// Text-mode prose pipeline for one streamed response: echo gate (a
/// word-for-word repeat of the last tool-free answer is not printed again),
/// then the line renderer (Markdown styling, blank-line collapse). `shown`
/// is every prose byte of this response that is on screen — printed now or
/// already there — and goes to the answer ledger at the end.
struct TextProse {
    renderer: output::live::ProseRenderer,
    echo: output::live::EchoGate,
    shown: String,
}

impl TextProse {
    fn new() -> Self {
        Self {
            renderer: output::live::ProseRenderer::new(output::markdown_styled())
                .with_linker(output::hyperlink::Linker::for_terminal()),
            echo: output::live::EchoGate::new(output::live::echo_target()),
            shown: String::new(),
        }
    }

    fn push(&mut self, text: &str) -> String {
        self.shown.push_str(text);
        let pass = self.echo.push(text);
        self.renderer.push(&pass)
    }

    fn finish(&mut self) -> String {
        let pass = self.echo.finish();
        let mut out = self.renderer.push(&pass);
        out.push_str(&self.renderer.finish());
        out
    }
}

/// Print rendered prose lines to a (possibly raw-mode) terminal.
fn print_prose(rendered: &str) {
    use std::io::Write;
    if rendered.is_empty() || output::should_suppress_output() {
        return;
    }
    // Replace \n with \r\n so every newline resets to col 0
    let safe = rendered.replace('\n', "\r\n");
    let _lock = output::OUTPUT_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    print!("{}", safe);
    std::io::stdout().flush().ok();
    output::note_streamed_text(&safe);
}

impl Agent {
    /// Extract function name from a tool_call XML block for clean display
    pub(super) fn extract_tool_name(xml: &str) -> Option<String> {
        // Match <function=name> or <function>name pattern
        if let Some(start) = xml.find("<function=") {
            let rest = &xml[start + "<function=".len()..];
            let end = rest.find(['>', '<', '\n']).unwrap_or(rest.len());
            let name = rest[..end].trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
        // Also try <function>name</function> pattern
        if let Some(start) = xml.find("<function>") {
            let rest = &xml[start + "<function>".len()..];
            if let Some(end) = rest.find("</function>") {
                let name = rest[..end].trim();
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
        None
    }

    /// Route filtered stream pieces: prose to the TUI, or (text mode) into
    /// `prose`, returning the rendered lines ready to print; a closed
    /// tool-call region becomes a TUI progress event only (text mode
    /// announces each call once, with the dispatch line "Step N → tool
    /// arg"); inline reasoning goes into the accumulated reasoning.
    fn show_display_pieces(
        &self,
        pieces: Vec<DisplayPiece>,
        reasoning: &mut String,
        prose: Option<&mut TextProse>,
    ) -> String {
        let tui_active = crate::output::is_tui_active();
        let mut rendered = String::new();
        let mut prose = prose;
        for piece in pieces {
            match piece {
                DisplayPiece::Text(text) => {
                    // The TUI renders it; structured output turns it into
                    // stream-json `text_delta` lines (stdout is JSON-only).
                    if tui_active || crate::output::is_json_mode() {
                        self.emit_event(AgentEvent::AssistantDelta { text });
                    } else if let Some(p) = prose.as_deref_mut() {
                        rendered.push_str(&p.push(&text));
                    }
                }
                DisplayPiece::ToolCall(Some(name)) if tui_active => {
                    self.emit_event(AgentEvent::ToolProgress {
                        name,
                        status: "parsing".into(),
                    });
                }
                DisplayPiece::ToolCall(_) => {}
                DisplayPiece::Think(inner) => {
                    if !output::is_compact() {
                        reasoning.push_str(&inner);
                    }
                }
            }
        }
        rendered
    }

    /// A reasoning block ended in default text mode. On a terminal the
    /// indicator was transient (the spinner line); a non-tty log gets one
    /// summary line instead, so it still records that reasoning happened.
    fn end_reasoning_indicator(&self, block: &str) {
        if output::is_plain_mode()
            && !output::is_verbose()
            && !output::is_compact()
            && !block.trim().is_empty()
        {
            output::thinking(block, false);
        }
    }

    /// Check LLM cache for a matching previous request
    /// Returns cached response if found, None otherwise
    async fn check_llm_cache(
        &self,
        messages: &[Message],
        tools: &Option<Vec<crate::api::types::ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<Option<LlmCacheEntry>> {
        let prompt = Self::messages_to_prompt(messages);
        let key = Self::llm_cache_request_key(&self.config.model, messages, tools, thinking)?;

        // Compute a real context hash from the full key so that entries with
        // different model / prompt / tools / thinking never collide.
        let context_hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut h);
            h.finish()
        };

        // Generate embedding for the prompt
        let embedding = self.cache_manager.llm_embedding.embed(&prompt).await?;

        // Look up in cache using the real context hash
        let cached = self
            .cache_manager
            .llm_cache
            .lookup(&prompt, &embedding, context_hash, &self.config.model)
            .await;

        Ok(cached)
    }

    /// Convert messages to a single prompt string for caching
    fn messages_to_prompt(messages: &[Message]) -> String {
        messages
            .iter()
            .map(|m| format!("[{}]: {}", m.role, m.content))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Serialize every request field that can affect the completion. Display
    /// formatting intentionally collapses multimodal messages to their first
    /// text block, so it is unsuitable as a cache identity.
    fn llm_cache_request_key(
        model: &str,
        messages: &[Message],
        tools: &Option<Vec<crate::api::types::ToolDefinition>>,
        thinking: ThinkingMode,
    ) -> Result<String> {
        Ok(serde_json::to_string(&serde_json::json!({
            "model": model,
            "messages": messages,
            "tools": tools,
            "thinking": format!("{thinking:?}"),
        }))?)
    }

    /// Cache a response after streaming completes
    ///
    /// This function stores the LLM response in the cache for future reuse,
    /// using embeddings for semantic matching of similar requests.
    pub async fn cache_response(
        &self,
        messages: &[Message],
        tools: &Option<Vec<crate::api::types::ToolDefinition>>,
        thinking: ThinkingMode,
        content: &str,
        reasoning: &Option<String>,
        tool_calls: &Option<Vec<ToolCall>>,
    ) {
        // Never cache a response that carried tool calls: the cache stores only
        // text (content + reasoning) and a later cache hit returns None for tool
        // calls, so it would silently replace a needed tool invocation with stale
        // prose. Only pure-text responses are safe to serve from cache.
        if tool_calls.as_ref().is_some_and(|calls| !calls.is_empty()) {
            return;
        }

        // Also never cache a response whose *content* contains a text/XML tool
        // call (e.g. GLM/Qwen style). Without native tool_calls this would be
        // stored as plain prose and replayed as a non-tool completion on a hit.
        let parsed = crate::tool_parser::parse_tool_calls(content);
        if !parsed.tool_calls.is_empty() || !parsed.rejections.is_empty() {
            return;
        }

        let prompt = Self::messages_to_prompt(messages);
        let key = match Self::llm_cache_request_key(&self.config.model, messages, tools, thinking) {
            Ok(key) => key,
            Err(error) => {
                debug!("Failed to serialize LLM cache key: {error}");
                return;
            }
        };

        // Compute a real context hash from the full key (includes model).
        let context_hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut h);
            h.finish()
        };

        let embedding = match self.cache_manager.llm_embedding.embed(&prompt).await {
            Ok(e) => e,
            Err(e) => {
                debug!("Failed to generate embedding for cache: {}", e);
                return;
            }
        };

        let entry = LlmCacheEntry {
            id: Uuid::new_v4().to_string(),
            prompt: prompt.clone(),
            embedding,
            response: content.to_string(),
            reasoning: reasoning.clone(),
            model: self.config.model.clone(),
            input_tokens: u32::try_from(
                crate::token_count::estimate_messages_tokens(messages)
                    + tools
                        .as_deref()
                        .map(crate::token_count::estimate_tool_definitions_tokens)
                        .unwrap_or(0),
            )
            .unwrap_or(u32::MAX),
            output_tokens: u32::try_from(
                crate::token_count::estimate_content_tokens(content)
                    + reasoning
                        .as_deref()
                        .map(crate::token_count::estimate_content_tokens)
                        .unwrap_or(0),
            )
            .unwrap_or(u32::MAX),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            hit_count: 0,
            context_hash,
            file_paths: vec![],
        };

        self.cache_manager.llm_cache.store(entry).await;
    }

    /// Chat with streaming, displaying output as it arrives
    /// Returns (content, reasoning, tool_calls) tuple.
    ///
    /// `meta_out` is populated with the request body and per-turn timing /
    /// finish_reason / token usage when set to `Some(_)` by the caller. This
    /// is how the per-turn debug capture in `execute_step_internal` learns
    /// what was actually sent over the wire and how the model ended its turn.
    /// True when the current task requires code changes — the monologue
    /// cutoff applies only then. Empty task context (plain interactive chat)
    /// is never cut: long prose answers are legitimate deliverables there.
    fn task_requires_mutation_now(&self) -> bool {
        !self.current_task_context.is_empty()
            && !self.current_task_is_read_only()
            && super::tool_dispatch::task_requires_mutation(self.task_context_for_classification())
    }

    /// Surface one waiting heartbeat: always as a [`ProgressEvent`]
    /// (stream-json / stderr trace), and on whichever spinner is still live
    /// (TUI or terminal) as `"<phrase> — <phase> <N>s"`. Once the spinner has
    /// stopped (content or reasoning is visibly streaming) only the progress
    /// event is emitted.
    ///
    /// [`ProgressEvent`]: super::progress::ProgressEvent
    pub(super) fn report_llm_wait(
        &self,
        event: super::progress::ProgressEvent,
        base_phrase: &str,
        tui_spinner_live: bool,
        terminal_spinner: Option<&crate::ui::spinner::TerminalSpinner>,
    ) {
        if tui_spinner_live {
            if let Some(text) = super::llm_wait::spinner_status(base_phrase, &event, true) {
                self.emit_event(AgentEvent::SpinnerUpdate { message: text });
            }
        } else if let Some(s) = terminal_spinner {
            // The terminal spinner already appends its own elapsed time.
            if let Some(text) = super::llm_wait::spinner_status(base_phrase, &event, false) {
                s.set_message(&text);
            }
        }
        self.emit_progress(event);
    }

    /// Return the most recent structured prefill & first-token latency telemetry
    /// snapshot captured during inference (`P1.7`).
    pub fn latest_prefill_progress_snapshot(
        &self,
    ) -> Option<super::llm_wait::PrefillProgressSnapshot> {
        self.memory.last_prefill_snapshot()
    }

    /// Run a NON-streaming model call with the waiting heartbeat and `< 2s`
    /// (`25ms` poll) hard cancellation (`P1.7`): every `LLM_WAIT_TICK` an
    /// `llm_waiting phase=awaiting_response` progress event is emitted until
    /// the response arrives or cancellation aborts the in-flight request future.
    pub(super) async fn await_nonstreaming_llm<F, T>(&self, fut: F) -> Result<T>
    where
        F: std::future::Future<Output = Result<T>>,
    {
        let cancel = self.cancel_token();
        let started = std::time::Instant::now();
        let est_prompt = self.estimate_messages_tokens();
        let initial_snap = super::llm_wait::PrefillProgressSnapshot::new_prefill(
            std::time::Duration::ZERO,
            est_prompt,
            0,
            &self.config.model,
        );
        self.memory.set_last_prefill_snapshot(initial_snap);

        let mut ticker = super::llm_wait::LlmWaitTicker::start();
        // Boxed so the caller's async frame does not grow by the request future.
        let outcome = super::llm_wait::await_with_phase_ticks_cancellable(
            Box::pin(fut),
            &mut ticker,
            super::llm_wait::LlmWaitPhase::AwaitingResponse,
            || cancel.load(std::sync::atomic::Ordering::Relaxed) || crate::is_shutdown_requested(),
            |ev| {
                let snap = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                    started.elapsed(),
                    est_prompt,
                    0,
                    &self.config.model,
                );
                self.memory.set_last_prefill_snapshot(snap);
                self.emit_progress(ev);
            },
        )
        .await;

        match outcome {
            Some(res) => {
                let mut done_snap = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                    started.elapsed(),
                    est_prompt,
                    0,
                    &self.config.model,
                );
                done_snap.update_decode(
                    started.elapsed(),
                    Some(started.elapsed()),
                    0,
                    super::llm_wait::LlmWaitPhase::AwaitingResponse,
                );
                self.memory.set_last_prefill_snapshot(done_snap);
                res
            }
            None => {
                let mut cancelled_snap = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                    started.elapsed(),
                    est_prompt,
                    0,
                    &self.config.model,
                );
                cancelled_snap.prefill_phase = "cancelled".to_string();
                self.memory.set_last_prefill_snapshot(cancelled_snap);
                Err(crate::errors::AgentError::for_current_shutdown().into())
            }
        }
    }

    /// Surface a response that did NOT stream (non-streaming call, fallback
    /// or cache hit) on the event channel in structured-output mode, so a
    /// stream-json consumer still receives the answer as a `text_delta`
    /// rather than only in the final result object.
    pub(super) fn emit_unstreamed_text(&self, content: &str) {
        if !crate::output::is_json_mode() || crate::output::is_tui_active() {
            return;
        }
        let visible = visible_response_text(content);
        if !visible.is_empty() {
            self.emit_event(AgentEvent::AssistantDelta {
                text: format!("{visible}\n"),
            });
        }
    }

    fn strip_redundant_turn_context_note_for_prefix_cache(
        &self,
        mut messages: Vec<Message>,
        tools_suppressed: bool,
    ) -> Vec<Message> {
        let Some(last) = messages.last() else {
            return messages;
        };
        if last.role != "user" {
            return messages;
        }
        let text = last.content.text();
        let trimmed = text.trim();
        let Some(inner) = trimmed
            .strip_prefix("<selfware_context_note kind=turn_context>")
            .and_then(|s| s.strip_suffix("</selfware_context_note>"))
        else {
            return messages;
        };
        let exact_finalization_turn = tools_suppressed
            && (self.exact_output_readonly_contract_ready()
                || self.all_mutated_files_read_back_after_last_write());
        let bounded_short_run = self.turns_run() <= 6
            && self.review_phase().is_none()
            && crate::token_count::estimate_messages_tokens(&messages) < 4_000;
        if !exact_finalization_turn && !bounded_short_run {
            return messages;
        }
        // Never strip turn_context notes carrying review_status, failure guidance,
        // learning hints, or RAG chunks — only strip redundant `# Project tree` /
        // `## Work ledger` tails whose underlying read/edit messages are already
        // verbatim in `messages` (`P0.3` & `P0.4c` KV prefix-cache preservation).
        let only_tree_or_ledger = inner
            .split("\n\n")
            .map(str::trim)
            .filter(|sec| !sec.is_empty())
            .all(|sec| {
                sec.starts_with("# Project tree")
                    || sec.starts_with("## Work ledger")
                    || sec.starts_with("- read ")
                    || sec.starts_with("- wrote ")
                    || sec.starts_with("- edited ")
                    || sec.starts_with("- searched ")
                    || sec.starts_with("- ran ")
            });
        if only_tree_or_ledger {
            messages.pop();
        }
        messages
    }

    pub(super) async fn chat_streaming(
        &self,
        messages: Vec<Message>,
        tools: Option<Vec<crate::api::types::ToolDefinition>>,
        thinking: ThinkingMode,
        meta_out: Option<&mut crate::api::types::ChatMetadata>,
    ) -> Result<(String, Option<String>, Option<Vec<ToolCall>>)> {
        use std::io::{self, Write};

        if self.is_cancelled() || crate::is_shutdown_requested() {
            return Err(crate::errors::AgentError::for_current_shutdown().into());
        }

        let messages =
            self.strip_redundant_turn_context_note_for_prefix_cache(messages, tools.is_none());

        // --- Cache Integration: Check for cached response before API call ---
        if let Some(cached) = self.check_llm_cache(&messages, &tools, thinking).await? {
            debug!("LLM cache hit: returning cached response");
            self.emit_unstreamed_text(&cached.response);
            return Ok((cached.response, cached.reasoning, None));
        }

        // Clone messages and tools for caching after streaming (they will be moved below)
        let messages_for_cache = messages.clone();
        let tools_for_cache = tools.clone();

        // Prompt size for the "Sending prompt · ~N tokens" spinner until the
        // first byte arrives: the shared estimator over the messages and the
        // tool schemas (per-content cached, so a turn re-counts only what is
        // new). An estimate — the server's own count arrives with usage.
        let prompt_tokens_estimate = crate::token_count::estimate_messages_tokens(&messages)
            + tools
                .as_deref()
                .map(crate::token_count::estimate_tool_definitions_tokens)
                .unwrap_or(0);
        let prefill_label = |elapsed_secs: Option<u64>| {
            super::llm_wait::prefill_spinner_status(
                prompt_tokens_estimate,
                super::llm_wait::LlmWaitTokenSource::Estimate,
                elapsed_secs,
            )
        };

        // Activate the sticky status bar if running interactively
        let mode_label = match self.execution_mode() {
            crate::config::ExecutionMode::Normal => "normal",
            crate::config::ExecutionMode::AutoEdit => "auto-edit",
            crate::config::ExecutionMode::Yolo => "YOLO",
            crate::config::ExecutionMode::Daemon => "daemon",
        };
        let sticky_state = crate::ui::sticky_bar::StickyState::new(mode_label, &self.config.model);
        // Sticky bar is tracked for state (tokens, activity, bash count) but
        // NOT rendered during streaming — cursor positioning breaks with raw
        // stdout output. The state is used for the post-task summary line.
        let _sticky: Option<crate::ui::sticky_bar::StickyBar> = None;

        // Start the spinner with an honest waiting label (no invented
        // activity) until the first token arrives.
        let initial_phrase = crate::ui::loading_phrases::waiting_label();
        let tui_active = crate::output::is_tui_active();
        // In JSON or quiet mode, streamed prose must NOT be printed to stdout —
        // it would pollute the machine-readable output stream. The text is still
        // accumulated into `content` and returned via the normal result path.
        let suppress_stream_stdout = crate::output::is_json_mode() || crate::output::is_quiet();
        // Track whether the TUI spinner is logically active (to avoid
        // sending SpinnerUpdate/SpinnerStop after it has already stopped).
        let mut tui_spinner_active = false;
        // Until the first byte arrives the spinner names what is measured:
        // the prompt being sent and its size. The TUI label carries the
        // elapsed seconds (refreshed every second below); the terminal
        // spinner renders its own.
        let mut spinner = if tui_active {
            self.emit_event(AgentEvent::SpinnerStart {
                message: prefill_label(Some(0)),
            });
            tui_spinner_active = true;
            None
        } else {
            Some(crate::ui::spinner::TerminalSpinner::start(&prefill_label(
                None,
            )))
        };
        let mut phrase_rotation = tokio::time::Instant::now();
        let _last_bar_update = tokio::time::Instant::now();

        // Acquire concurrency governor permit before sending the streaming request,
        // honouring `< 2s` (`25ms` poll) cancellation even while queued on permits.
        // The permit is held for the duration of the streaming response and released on drop.
        let cancel = self.cancel_token();
        let _stream_permit = {
            let mut acquire_fut = Box::pin(self.governor.acquire_stream());
            loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed)
                    || crate::is_shutdown_requested()
                {
                    if tui_active && tui_spinner_active {
                        self.emit_event(AgentEvent::SpinnerStop);
                    } else {
                        drop(spinner.take());
                    }
                    return Err(crate::errors::AgentError::for_current_shutdown().into());
                }
                tokio::select! {
                    biased;
                    permit_res = &mut acquire_fut => {
                        break permit_res.map_err(|e| anyhow::anyhow!("concurrency governor error: {}", e))?;
                    }
                    _ = tokio::time::sleep(super::llm_wait::CANCEL_POLL_INTERVAL) => {}
                }
            }
        };

        // Waiting heartbeat + structured `PrefillProgressSnapshot` (`P1.7`):
        // track elapsed time, prompt/prefix-cache token breakdown, cancel hint,
        // and selectable faster `/model` alternatives once prefill exceeds threshold.
        let mut wait_ticker = super::llm_wait::LlmWaitTicker::start();
        let request_started = std::time::Instant::now();
        let mut prefill_snapshot = super::llm_wait::PrefillProgressSnapshot::new_prefill(
            std::time::Duration::ZERO,
            prompt_tokens_estimate,
            0,
            &self.config.model,
        );
        self.memory
            .set_last_prefill_snapshot(prefill_snapshot.clone());
        const TUI_PREFILL_REFRESH: tokio::time::Duration = tokio::time::Duration::from_secs(1);
        // Boxed: keeps the large request future out of this (already deep)
        // async frame — inlining it overflowed the test-thread stack.
        let attempts_before = self.client.usage_attempts().len();
        let mut send_fut = Box::pin(self.client.chat_stream_with_meta(messages, tools, thinking));
        let (stream, mut request_meta) = loop {
            tokio::select! {
                biased;
                _ = async {
                    loop {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed)
                            || crate::is_shutdown_requested()
                        {
                            return;
                        }
                        tokio::time::sleep(super::llm_wait::CANCEL_POLL_INTERVAL).await;
                    }
                } => {
                    prefill_snapshot = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                        request_started.elapsed(),
                        prompt_tokens_estimate,
                        0,
                        &self.config.model,
                    );
                    prefill_snapshot.prefill_phase = "cancelled".to_string();
                    self.memory.set_last_prefill_snapshot(prefill_snapshot);
                    if tui_active && tui_spinner_active {
                        self.emit_event(AgentEvent::SpinnerStop);
                    } else {
                        drop(spinner.take());
                    }
                    return Err(crate::errors::AgentError::for_current_shutdown().into());
                }
                sent = &mut send_fut => break sent?,
                _ = tokio::time::sleep_until(wait_ticker.next_due()) => {
                    // Headers not back yet: still queued / prefilling.
                    prefill_snapshot = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                        request_started.elapsed(),
                        prompt_tokens_estimate,
                        0,
                        &self.config.model,
                    );
                    self.memory.set_last_prefill_snapshot(prefill_snapshot.clone());
                    let event = wait_ticker.fire(
                        super::llm_wait::LlmWaitPhase::Prefill,
                        0,
                        super::llm_wait::LlmWaitTokenSource::Estimate,
                    );
                    self.emit_progress(event);
                }
                _ = tokio::time::sleep(TUI_PREFILL_REFRESH), if (tui_active && tui_spinner_active) || spinner.is_some() => {
                    let elapsed = request_started.elapsed();
                    prefill_snapshot = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                        elapsed,
                        prompt_tokens_estimate,
                        0,
                        &self.config.model,
                    );
                    self.memory.set_last_prefill_snapshot(prefill_snapshot.clone());
                    if tui_active && tui_spinner_active {
                        let msg = if elapsed >= super::llm_wait::PREFILL_VISIBLE_HINT_THRESHOLD {
                            prefill_snapshot.format_visible_status(true)
                        } else {
                            prefill_label(Some(elapsed.as_secs()))
                        };
                        self.emit_event(AgentEvent::SpinnerUpdate { message: msg });
                    } else if let Some(s) = spinner.as_ref() {
                        if elapsed >= super::llm_wait::PREFILL_VISIBLE_HINT_THRESHOLD {
                            s.set_message(&prefill_snapshot.format_visible_status(false));
                        }
                    }
                }
            }
        };
        // request_meta is plumbed through to meta_out at the bottom of this
        // function, after we've also harvested finish_reason / token usage
        // from the SSE stream.
        let mut captured_finish_reason: Option<String> = None;
        let mut captured_prompt_tokens: Option<u32> = None;
        let mut captured_completion_tokens: Option<u32> = None;
        let mut captured_total_tokens: Option<u32> = None;
        let mut captured_cost: Option<f64> = None;
        let mut reported_usage = crate::api::Usage::default();
        // Clock for the part after the headers: request_meta carries only the
        // time to headers. The whole call is the sum; the decode-speed sample
        // below deliberately uses this part alone.
        let stream_started = std::time::Instant::now();

        let mut rx = stream.into_channel().await;
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut in_reasoning = false;
        let mut display_filter = StreamDisplayFilter::default();
        // Reasoning display state: running char count for the one-line
        // indicator, where the current reasoning block starts (plain-mode
        // summary line), the verbose stream's blank-line collapse, and
        // whether the spinner currently shows the indicator (the waiting
        // heartbeat must not overwrite it).
        let mut reasoning_chars = 0usize;
        let mut reasoning_block_start = 0usize;
        let mut reasoning_collapser = output::live::BlankCollapser::default();
        let mut reasoning_indicator_live = false;
        // Text-mode prose pipeline (None in TUI / JSON / quiet mode).
        let mut text_prose = (!tui_active && !suppress_stream_stdout).then(TextProse::new);
        let mut captured_logprobs: Option<serde_json::Value> = None;
        // How the loop below ended. `stream_ended_with_done` tracks the
        // [DONE] sentinel; `runaway_cut` tracks the deliberate monologue
        // cutoff. Both matter for the terminal-indication guard after the
        // loop: a stream that produced content but never reached an accepted
        // terminal is truncated, not complete.
        let mut stream_ended_with_done = false;
        let mut runaway_cut = false;
        // Headers can arrive before the prefill ends: the "Sending prompt"
        // label stays until the first chunk of the response.
        let mut first_byte_seen = false;
        let mut first_token_at: Option<std::time::Instant> = None;
        let mut last_speed_update = std::time::Instant::now();
        let mut last_measured_tps: Option<f64> = None;
        let mut reasoning_ended_at: Option<std::time::Instant> = None;
        let mut native_tool_text = String::new();
        let mut active_native_tool_name: Option<String> = None;
        let mut saw_incomplete_usage_chunk = false;

        loop {
            // Use select + `recv_or_tick_cancellable` (`25ms` poll << `2s` ceiling)
            // so cancellation immediately aborts the streaming loop (`P1.7`).
            let chunk_result = tokio::select! {
                biased;
                step_opt = super::llm_wait::recv_or_tick_cancellable(
                    &mut rx,
                    &wait_ticker,
                    || cancel.load(std::sync::atomic::Ordering::Relaxed)
                        || crate::is_shutdown_requested(),
                ) => {
                    let Some(step) = step_opt else {
                        let cached_reused = reported_usage
                            .prompt_tokens_details
                            .as_ref()
                            .and_then(|d| d.cached_tokens)
                            .unwrap_or(0);
                        prefill_snapshot.update_decode(
                            request_started.elapsed(),
                            first_token_at.map(|t| t.saturating_duration_since(request_started)),
                            cached_reused,
                            super::llm_wait::LlmWaitPhase::Prefill,
                        );
                        prefill_snapshot.prefill_phase = "cancelled".to_string();
                        self.memory.set_last_prefill_snapshot(prefill_snapshot);
                        if tui_active && tui_spinner_active {
                            self.emit_event(AgentEvent::SpinnerStop);
                        } else {
                            drop(spinner.take());
                        }
                        drop(rx);
                        return Err(crate::errors::AgentError::for_current_shutdown().into());
                    };
                    match step {
                        super::llm_wait::RecvOrTick::Item(Some(r)) => r,
                        super::llm_wait::RecvOrTick::Item(None) => break,
                        super::llm_wait::RecvOrTick::Tick => {
                            let phase = super::llm_wait::LlmWaitPhase::classify(
                                &content,
                                &reasoning,
                                tool_calls.len() + usize::from(!native_tool_text.is_empty()),
                                in_reasoning || display_filter.inside_think(),
                            );
                            let (tokens, source) = super::llm_wait::tokens_so_far_with_tools(
                                captured_completion_tokens,
                                &content,
                                &reasoning,
                                &native_tool_text,
                            );
                            let event = wait_ticker.fire(phase, tokens, source);
                            if first_byte_seen {
                                self.report_llm_wait(
                                    event,
                                    initial_phrase,
                                    tui_active && tui_spinner_active,
                                    spinner.as_ref().filter(|_| {
                                        !reasoning_indicator_live && reasoning_ended_at.is_none()
                                    }),
                                );
                            } else {
                                // Nothing back yet: keep "Sending prompt".
                                self.emit_progress(event);
                            }
                            continue;
                        }
                    }
                }
                _ = tokio::time::sleep(TUI_PREFILL_REFRESH),
                    if ((tui_active && tui_spinner_active) || spinner.is_some()) && !first_byte_seen =>
                {
                    let elapsed = request_started.elapsed();
                    let cached_reused = reported_usage
                        .prompt_tokens_details
                        .as_ref()
                        .and_then(|d| d.cached_tokens)
                        .unwrap_or(0);
                    prefill_snapshot = super::llm_wait::PrefillProgressSnapshot::new_prefill(
                        elapsed,
                        prompt_tokens_estimate,
                        cached_reused,
                        &self.config.model,
                    );
                    self.memory.set_last_prefill_snapshot(prefill_snapshot.clone());
                    if tui_active && tui_spinner_active {
                        let msg = if elapsed >= super::llm_wait::PREFILL_VISIBLE_HINT_THRESHOLD {
                            prefill_snapshot.format_visible_status(true)
                        } else {
                            prefill_label(Some(elapsed.as_secs()))
                        };
                        self.emit_event(AgentEvent::SpinnerUpdate { message: msg });
                    } else if let Some(s) = spinner.as_ref() {
                        if elapsed >= super::llm_wait::PREFILL_VISIBLE_HINT_THRESHOLD {
                            s.set_message(&prefill_snapshot.format_visible_status(false));
                        }
                    }
                    continue;
                }
                _ = tokio::time::sleep(TUI_PREFILL_REFRESH),
                    if first_byte_seen
                        && !in_reasoning
                        && reasoning_ended_at.is_some()
                        && content.trim().is_empty()
                        && tool_calls.is_empty()
                        && native_tool_text.is_empty()
                        && !display_filter.inside_tool_call()
                        && (tui_spinner_active || spinner.is_some()) =>
                {
                    let (tokens, source) = super::llm_wait::tokens_so_far_with_tools(
                        captured_completion_tokens,
                        &content,
                        &reasoning,
                        &native_tool_text,
                    );
                    let buf_secs = reasoning_ended_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
                    let tool_hint = format!("buffering {}s", buf_secs);
                    let text = super::llm_wait::live_spinner_status_detailed(
                        super::llm_wait::LlmWaitPhase::Streaming,
                        tokens,
                        source,
                        last_measured_tps,
                        Some(&tool_hint),
                        None,
                    );
                    if tui_active && tui_spinner_active {
                        self.emit_event(AgentEvent::SpinnerUpdate { message: text });
                    } else if let Some(s) = spinner.as_ref() {
                        s.set_message(&text);
                    }
                    continue;
                }
            };

            let chunk = chunk_result?;
            // First byte: the "Sending prompt" label is replaced right away
            // by the live status below.
            let first_chunk = !std::mem::replace(&mut first_byte_seen, true);
            if first_token_at.is_none()
                && matches!(
                    &chunk,
                    StreamChunk::Content(_)
                        | StreamChunk::Reasoning(_)
                        | StreamChunk::ToolCall(_)
                        | StreamChunk::ToolCallProgress { .. }
                )
            {
                let ttft_at = std::time::Instant::now();
                first_token_at = Some(ttft_at);
                let cached_reused = reported_usage
                    .prompt_tokens_details
                    .as_ref()
                    .and_then(|d| d.cached_tokens)
                    .unwrap_or(0);
                prefill_snapshot.update_decode(
                    request_started.elapsed(),
                    Some(ttft_at.saturating_duration_since(request_started)),
                    cached_reused,
                    super::llm_wait::LlmWaitPhase::Streaming,
                );
                self.memory
                    .set_last_prefill_snapshot(prefill_snapshot.clone());
            }

            // Runaway-monologue cutoff: checked per chunk, before processing.
            if is_runaway_monologue(
                content.len() + reasoning.len(),
                // Any supported call syntax counts as in flight: the old
                // `contains("<tool")` missed Kimi `<|open|>call` and bare
                // Qwen `<function=`, so a long file_write in those formats
                // was cut mid-call and lost (review, 0.9.1).
                !tool_calls.is_empty()
                    || !native_tool_text.is_empty()
                    || crate::tool_parser::text_opens_tool_call(&content),
                self.task_requires_mutation_now(),
            ) {
                let streamed = content.len() + reasoning.len();
                warn!("runaway monologue truncated at {streamed} chars (no tool call in flight)");
                content.push_str(&monologue_cut_notice(streamed));
                runaway_cut = true;
                break;
            }

            // NOTE: Do not call bar.update() during streaming — cursor
            // save/restore doesn't work reliably while stdout is actively
            // printing content and causes the bar to spam every line.
            // The bar is shown once at the end via bar.finish().

            match chunk {
                StreamChunk::Content(text) => {
                    if in_reasoning {
                        in_reasoning = false;
                        sticky_state
                            .is_thinking
                            .store(false, std::sync::atomic::Ordering::Relaxed);
                        sticky_state.thinking_secs.store(
                            sticky_state.started.elapsed().as_secs(),
                            std::sync::atomic::Ordering::Relaxed,
                        );
                        if tui_active {
                            self.emit_event(AgentEvent::ThinkingEnd);
                        } else if !suppress_stream_stdout {
                            // End the inline reasoning line, if one is open
                            // (no extra blank line).
                            output::close_stream_line();
                            self.end_reasoning_indicator(&reasoning[reasoning_block_start..]);
                        }
                        reasoning_indicator_live = false;
                        reasoning_ended_at = Some(std::time::Instant::now());
                        if let Some(s) = spinner.as_ref() {
                            s.set_message(initial_phrase);
                        }
                    }
                    sticky_state.set_activity("Generating...");
                    // Always accumulate full content for parsing
                    content.push_str(&text);

                    // Filter tool-call / reasoning markup from the display;
                    // `content` above keeps every byte for the parser.
                    let pieces = display_filter.push(&text);
                    let has_visible_text = pieces
                        .iter()
                        .any(|p| matches!(p, DisplayPiece::Text(t) if !t.is_empty()));
                    if tui_active && tui_spinner_active && has_visible_text {
                        self.emit_event(AgentEvent::SpinnerStop);
                        tui_spinner_active = false;
                    }
                    let rendered =
                        self.show_display_pieces(pieces, &mut reasoning, text_prose.as_mut());
                    if !rendered.is_empty() {
                        if let Some(s) = spinner.take() {
                            // Drop stops the spinner task and clears its line;
                            // let the task fully exit before printing.
                            drop(s);
                            tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
                        }
                        print_prose(&rendered);
                    }
                    if display_filter.inside_tool_call() || display_filter.inside_think() {
                        // A long tool call (a file_write body) or inline <think>
                        // streams with nothing to print: show live streaming
                        // progress (tool name / tokens / tok/s), never silence.
                        if tui_active && !tui_spinner_active {
                            self.emit_event(AgentEvent::SpinnerStart {
                                message: "Streaming tool call…".to_string(),
                            });
                            tui_spinner_active = true;
                        } else if spinner.is_none() && text_prose.is_some() {
                            spinner = Some(crate::ui::spinner::TerminalSpinner::start(
                                "Composing tool call…",
                            ));
                        }
                    }
                }
                StreamChunk::Reasoning(text) => {
                    // TUI: the reasoning pane gets every delta. Text mode:
                    // under --verbose the full reasoning streams (blank runs
                    // collapsed); by default a live one-line indicator shows
                    // tokens, chars, live tok/s, and the latest reasoning snippet.
                    if tui_active && tui_spinner_active {
                        self.emit_event(AgentEvent::SpinnerStop);
                        tui_spinner_active = false;
                    }
                    sticky_state
                        .is_thinking
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    sticky_state.set_activity("Thinking...");
                    if !in_reasoning {
                        reasoning_block_start = reasoning.len();
                    }
                    reasoning_ended_at = None;
                    reasoning_chars += text.chars().count();
                    reasoning.push_str(&text);
                    if tui_active {
                        in_reasoning = true;
                        self.emit_event(AgentEvent::ThinkingDelta { text });
                    } else if output::is_compact() {
                        // Not shown; the spinner keeps the waiting heartbeat.
                    } else if suppress_stream_stdout {
                        // JSON / quiet: nothing is shown (as before).
                        drop(spinner.take());
                    } else if output::is_verbose() {
                        if let Some(s) = spinner.take() {
                            drop(s);
                            tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
                        }
                        if !in_reasoning {
                            reasoning_collapser = output::live::BlankCollapser::default();
                            output::thinking_prefix();
                        }
                        in_reasoning = true;
                        let shown = reasoning_collapser.push(&text);
                        if !shown.is_empty() {
                            output::thinking(&shown, true);
                            io::stdout().flush().ok();
                        }
                    } else {
                        in_reasoning = true;
                        reasoning_indicator_live = true;
                        if spinner.is_none() {
                            let label = output::live::reasoning_indicator(reasoning_chars);
                            spinner = Some(crate::ui::spinner::TerminalSpinner::start(&label));
                        }
                    }
                }
                StreamChunk::ToolCallProgress { name, delta } => {
                    if in_reasoning {
                        in_reasoning = false;
                        sticky_state
                            .is_thinking
                            .store(false, std::sync::atomic::Ordering::Relaxed);
                        sticky_state.thinking_secs.store(
                            sticky_state.started.elapsed().as_secs(),
                            std::sync::atomic::Ordering::Relaxed,
                        );
                        if tui_active {
                            self.emit_event(AgentEvent::ThinkingEnd);
                        } else if !suppress_stream_stdout {
                            output::close_stream_line();
                            self.end_reasoning_indicator(&reasoning[reasoning_block_start..]);
                        }
                        reasoning_indicator_live = false;
                    }
                    sticky_state.set_activity("Composing tool call...");
                    native_tool_text.push_str(&delta);
                    if !name.is_empty() {
                        active_native_tool_name = Some(name);
                    }
                    if tui_active && !tui_spinner_active {
                        self.emit_event(AgentEvent::SpinnerStart {
                            message: "Streaming tool call…".to_string(),
                        });
                        tui_spinner_active = true;
                    } else if spinner.is_none() && text_prose.is_some() {
                        spinner = Some(crate::ui::spinner::TerminalSpinner::start(
                            "Composing tool call…",
                        ));
                    }
                }
                StreamChunk::ToolCall(call) => {
                    if in_reasoning {
                        in_reasoning = false;
                        sticky_state
                            .is_thinking
                            .store(false, std::sync::atomic::Ordering::Relaxed);
                        sticky_state.thinking_secs.store(
                            sticky_state.started.elapsed().as_secs(),
                            std::sync::atomic::Ordering::Relaxed,
                        );
                        if tui_active {
                            self.emit_event(AgentEvent::ThinkingEnd);
                        } else if !suppress_stream_stdout {
                            output::close_stream_line();
                            self.end_reasoning_indicator(&reasoning[reasoning_block_start..]);
                        }
                        reasoning_indicator_live = false;
                    }
                    if !call.function.name.is_empty() {
                        active_native_tool_name = Some(call.function.name.clone());
                    }
                    tool_calls.push(call);
                    native_tool_text.clear();
                    for tc in &tool_calls {
                        native_tool_text.push_str(&tc.function.name);
                        native_tool_text.push_str(&tc.function.arguments);
                    }
                }
                StreamChunk::Usage(u, coverage) => {
                    debug!(
                        "Token usage: {} prompt, {} completion",
                        u.prompt_tokens, u.completion_tokens
                    );
                    let (prompt_delta, completion_delta, total_delta) =
                        streaming_usage_delta_with_total(&mut reported_usage, &u);
                    sticky_state.add_tokens(completion_delta);
                    output::record_tokens(prompt_delta, completion_delta);
                    self.session_main_loop_tokens.fetch_add(
                        prompt_delta.saturating_add(completion_delta),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                    output::print_token_usage(
                        reported_usage.prompt_tokens as u64,
                        reported_usage.completion_tokens as u64,
                    );

                    if coverage.prompt {
                        captured_prompt_tokens = Some(reported_usage.prompt_tokens as u32);
                    }
                    if coverage.completion {
                        captured_completion_tokens = Some(reported_usage.completion_tokens as u32);
                    }
                    if coverage.total {
                        captured_total_tokens = Some(reported_usage.total_tokens as u32);
                    }
                    if u.cost.is_some() {
                        captured_cost = reported_usage.cost;
                    }

                    let chunk_complete =
                        coverage.is_complete() && u.total_tokens > 0 && u.is_complete_for_budget();
                    if !chunk_complete {
                        saw_incomplete_usage_chunk = true;
                    }
                    if saw_incomplete_usage_chunk {
                        self.emit_event(AgentEvent::TokenUsageIncomplete {
                            prompt_tokens: prompt_delta,
                            completion_tokens: completion_delta,
                        });
                    } else {
                        self.emit_event(AgentEvent::TokenUsageWithTotal {
                            prompt_tokens: prompt_delta,
                            completion_tokens: completion_delta,
                            total_tokens: total_delta,
                        });
                    }
                }
                StreamChunk::Logprobs(lp) => {
                    if let Some(existing) = &mut captured_logprobs {
                        crate::api::streaming::merge_logprobs(existing, lp);
                    } else {
                        captured_logprobs = Some(lp);
                    }
                }
                StreamChunk::FinishReason(reason) => {
                    captured_finish_reason = Some(reason);
                }
                StreamChunk::ExecutionAttribution(attr) => {
                    let prev = request_meta.runtime_attribution.take().unwrap_or_default();
                    let non_cuda = attr
                        .compute_backend
                        .as_deref()
                        .is_some_and(|b| b != "nvidia-cuda");
                    request_meta.runtime_attribution =
                        Some(crate::api::types::RuntimeExecutionAttribution {
                            gguf_sha256: attr.gguf_sha256.or(prev.gguf_sha256),
                            runtime_model_id: attr.runtime_model_id.or(prev.runtime_model_id),
                            compute_backend: attr.compute_backend.or(prev.compute_backend),
                            cuda_device_ordinal: if non_cuda {
                                None
                            } else {
                                attr.cuda_device_ordinal.or(prev.cuda_device_ordinal)
                            },
                            cuda_device_name: if non_cuda {
                                None
                            } else {
                                attr.cuda_device_name.or(prev.cuda_device_name)
                            },
                            chat_template_version: attr
                                .chat_template_version
                                .or(prev.chat_template_version),
                            tool_schema_version: attr
                                .tool_schema_version
                                .or(prev.tool_schema_version),
                            tool_schema_sha256: attr.tool_schema_sha256.or(prev.tool_schema_sha256),
                        });
                }
                StreamChunk::Error(msg) => {
                    return Err(anyhow::anyhow!(
                        "Provider streamed an error mid-response: {}",
                        msg
                    ));
                }
                StreamChunk::Done => {
                    stream_ended_with_done = true;
                    break;
                }
            }

            // Refresh the live streaming status every 150ms while a spinner is
            // active so the user sees tokens, live tok/s speed, active tool name,
            // and reasoning snippets flowing in real time. Also continuously
            // feed measured decode speed into the client's speed tracker so
            // adaptive timeouts stay aligned with real endpoint speed.
            let spinner_live = if tui_active {
                tui_spinner_active
            } else {
                spinner.is_some()
            };
            if first_chunk || phrase_rotation.elapsed() >= tokio::time::Duration::from_millis(150) {
                let (tokens, source) = super::llm_wait::tokens_so_far_with_tools(
                    captured_completion_tokens,
                    &content,
                    &reasoning,
                    &native_tool_text,
                );
                let live_tps = first_token_at.and_then(|started| {
                    let secs = started.elapsed().as_secs_f64();
                    (secs >= 0.15 && tokens > 0).then_some(tokens as f64 / secs)
                });
                if let Some(tps) = live_tps {
                    last_measured_tps = Some(tps);
                    if tokens >= 16
                        && last_speed_update.elapsed() >= std::time::Duration::from_secs(2)
                    {
                        self.client
                            .speed_tracker
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .record(tps);
                        last_speed_update = std::time::Instant::now();
                    }
                }
                if spinner_live {
                    let post_reasoning_buffer = !in_reasoning
                        && reasoning_ended_at.is_some()
                        && content.trim().is_empty()
                        && tool_calls.is_empty()
                        && native_tool_text.is_empty();
                    let phase = if post_reasoning_buffer {
                        super::llm_wait::LlmWaitPhase::Streaming
                    } else {
                        super::llm_wait::LlmWaitPhase::classify(
                            &content,
                            &reasoning,
                            tool_calls.len() + usize::from(!native_tool_text.is_empty()),
                            in_reasoning || display_filter.inside_think(),
                        )
                    };
                    let active_tool = display_filter
                        .current_tool_name()
                        .or_else(|| active_native_tool_name.clone())
                        .or_else(|| post_reasoning_buffer.then(|| "buffering…".to_string()));
                    let active_reasoning = if !reasoning.is_empty() {
                        Some(reasoning.as_str())
                    } else {
                        display_filter.current_think_text()
                    };
                    if tui_active {
                        let text = super::llm_wait::live_spinner_status_detailed(
                            phase,
                            tokens,
                            source,
                            live_tps,
                            active_tool.as_deref(),
                            active_reasoning,
                        );
                        self.emit_event(AgentEvent::SpinnerUpdate { message: text });
                    } else if let Some(s) = spinner.as_ref() {
                        let text = if reasoning_indicator_live || display_filter.inside_think() {
                            let think_chars = if reasoning_chars > 0 {
                                reasoning_chars
                            } else {
                                active_reasoning.map(|r| r.chars().count()).unwrap_or(0)
                            };
                            output::live::reasoning_live_indicator(
                                think_chars,
                                tokens,
                                source == super::llm_wait::LlmWaitTokenSource::Usage,
                                live_tps,
                                active_reasoning,
                            )
                        } else {
                            super::llm_wait::live_spinner_status_detailed(
                                phase,
                                tokens,
                                source,
                                live_tps,
                                active_tool.as_deref(),
                                active_reasoning,
                            )
                        };
                        s.set_message(&text);
                    }
                }
                phrase_rotation = tokio::time::Instant::now();
            }
        }

        if tui_active && tui_spinner_active {
            self.emit_event(AgentEvent::SpinnerStop);
        }
        drop(rx);

        // Flush the display filter: a held partial token that never became
        // markup is shown; an unclosed region stays hidden.
        let pieces = display_filter.finish();
        let mut rendered = self.show_display_pieces(pieces, &mut reasoning, text_prose.as_mut());
        if let Some(prose) = text_prose.as_mut() {
            rendered.push_str(&prose.finish());
        }
        if !rendered.is_empty() {
            if let Some(s) = spinner.take() {
                drop(s);
                tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
            }
            print_prose(&rendered);
        }
        // Prose always ends its last line; only an inline reasoning line can
        // still be open. (The old unconditional println! left a blank line
        // after every response.)
        if !tui_active && !suppress_stream_stdout {
            output::close_stream_line();
            if in_reasoning {
                self.end_reasoning_indicator(&reasoning[reasoning_block_start..]);
            }
        }
        // What reached the screen, for the final answer's print-once check
        // and the next response's echo gate. A response with a tool call is
        // narration, never an echo target.
        if let Some(prose) = text_prose.take() {
            let tool_free =
                tool_calls.is_empty() && !crate::tool_parser::text_opens_tool_call(&content);
            output::record_shown_prose(&prose.shown, tool_free);
        }

        // Terminal-indication guard, mirror of the producer (W2b). The
        // producer's `collect()` (`crate::api::streaming`) fails a stream that
        // produced events but never reached an accepted terminal — the [DONE]
        // sentinel or a provider `finish_reason`. This consumer reads the raw
        // channel, so it must reach the same verdict itself instead of
        // promoting truncation to success by synthesizing "stream_end"
        // (2026-09-21 review, P2; consumer side) — half-written prose or a
        // partial tool call must not be handed to execution as a clean turn.
        // Deliberate truncations stay benign: caller cancel and the
        // runaway-monologue cutoff carry their own recovery semantics.
        // All-empty streams fall through to the narrow EmptyStream guard
        // below, preserving the exact error discrimination of that shape.
        let produced_output =
            !content.is_empty() || !reasoning.is_empty() || !tool_calls.is_empty();
        if stream_ended_truncated_without_terminal(
            stream_ended_with_done,
            captured_finish_reason.is_some(),
            produced_output,
            cancel.load(std::sync::atomic::Ordering::Relaxed),
            runaway_cut,
        ) {
            return Err(crate::errors::ApiError::Parse(format!(
                "stream ended before an accepted terminal indication (no [DONE], no finish_reason): \
                 truncated after {} content chars / {} reasoning chars / {} tool call(s)",
                content.len(),
                reasoning.len(),
                tool_calls.len(),
            ))
            .into());
        }

        // Response caching is NOT display — it must run regardless of output
        // mode. (It was previously nested under the display guard above, so
        // json/quiet mode accidentally skipped caching.)
        if !tui_active && !content.is_empty() {
            let reasoning_opt: Option<String> = if reasoning.is_empty() {
                None
            } else {
                Some(reasoning.clone())
            };
            let tool_calls_opt: Option<Vec<ToolCall>> = if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls.clone())
            };

            self.cache_response(
                &messages_for_cache,
                &tools_for_cache,
                thinking,
                &content,
                &reasoning_opt,
                &tool_calls_opt,
            )
            .await;
        }

        // Mirror the non-streaming path: emit `LlmResponseReceived` once the
        // SSE stream has produced its final usage / finish-reason chunks.  The
        // request-side event was already emitted inside
        // `chat_stream_with_meta`.
        //
        // By this point the stream reached an accepted terminal ([DONE] or a
        // provider finish_reason) or ended deliberately (cancel /
        // runaway-monologue cutoff) — the truncated-without-terminal case was
        // rejected above. The synthesize "stream_end" fallback therefore only
        // fires for a stream that ended on [DONE] without a finish_reason
        // chunk, which is a complete stream, not a truncation.
        // Whole call = time to headers + the stream after them. One value for
        // every consumer: the wrap-up forecast's call shape
        // (agent::call_forecast), the `llm_response_received` event (whose
        // contract is the full call — it used to get the stream part only)
        // and the turn artifact's `elapsed_ms` (which used to get the header
        // part only: 879 ms for a 701 s call).
        let time_to_headers_ms = request_meta
            .time_to_headers_ms
            .unwrap_or(request_meta.elapsed_ms);
        let whole_call_ms =
            time_to_headers_ms.saturating_add(stream_started.elapsed().as_millis() as u64);
        let ttft_duration = first_token_at.map(|t| t.saturating_duration_since(request_started));
        let ttft_ms = ttft_duration.map(|d| d.as_millis() as u64);
        let decode_elapsed_ms = match ttft_ms {
            Some(ttft) => whole_call_ms.saturating_sub(ttft),
            None => 0,
        };
        {
            let final_cached_reused = reported_usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens)
                .unwrap_or(0);
            if reported_usage.prompt_tokens > 0 {
                prefill_snapshot.estimated_prompt_tokens = reported_usage.prompt_tokens;
            }
            let effective_prompt_tokens = prefill_snapshot.estimated_prompt_tokens;
            let final_phase = super::llm_wait::LlmWaitPhase::classify(
                &content,
                &reasoning,
                tool_calls.len() + usize::from(!native_tool_text.is_empty()),
                false,
            );
            prefill_snapshot.update_decode(
                std::time::Duration::from_millis(whole_call_ms),
                ttft_duration,
                final_cached_reused,
                final_phase,
            );
            self.memory.set_last_prefill_snapshot(prefill_snapshot);

            // P1.4: Record separated warm prefix reuse, cold prefill evaluation, TTFT,
            // decode throughput, and prefix-cache eviction reason — never reporting
            // `total_prompt_tokens / warm_ms` as cold prefill throughput.
            let eviction_reason = self.record_prefix_cache_observation_and_reason(
                &messages_for_cache,
                &tools_for_cache,
                effective_prompt_tokens,
                final_cached_reused,
            );
            let completion_count = captured_completion_tokens
                .map(|c| c as usize)
                .unwrap_or_else(|| {
                    super::llm_wait::tokens_so_far_with_tools(
                        None,
                        &content,
                        &reasoning,
                        &native_tool_text,
                    )
                    .0
                });
            let timing_breakdown = super::llm_wait::LlmTimingBreakdown::compute(
                effective_prompt_tokens,
                final_cached_reused,
                completion_count,
                ttft_ms,
                decode_elapsed_ms,
                eviction_reason,
            );
            self.store_latest_llm_timing_breakdown(timing_breakdown.clone());
            crate::output::print_llm_timing_breakdown(&timing_breakdown);
        }
        self.client.record_call_shape(
            captured_prompt_tokens.unwrap_or(0) as u64,
            captured_completion_tokens.unwrap_or(0) as u64,
            whole_call_ms,
        );
        self.emit_progress(super::progress::ProgressEvent::LlmResponseReceived {
            finish_reason: captured_finish_reason
                .clone()
                .unwrap_or_else(|| "stream_end".into()),
            completion_tokens: captured_completion_tokens.unwrap_or(0),
            elapsed_ms: whole_call_ms,
        });

        // Feed the endpoint's measured decode speed into the client's adaptive
        // timeout (`P1.4`: use post-first-token decode duration when available so
        // prefill wait after headers does not artificially depress decode `tok/s`).
        let decode_or_stream_secs = first_token_at
            .map(|t| t.elapsed().as_secs_f64())
            .filter(|&s| s >= 0.005)
            .unwrap_or_else(|| stream_started.elapsed().as_secs_f64());
        if decode_or_stream_secs > 0.0 && captured_completion_tokens.unwrap_or(0) > 0 {
            self.client
                .speed_tracker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record(captured_completion_tokens.unwrap_or(0) as f64 / decode_or_stream_secs);
        }

        // Recorded before the meta block consumes it below.
        let provider_explained_itself = captured_finish_reason.is_some();

        let expected_prompt_floor =
            crate::api::types::expected_prompt_floor_for(prompt_tokens_estimate);
        let stream_attempts: Vec<_> = self
            .client
            .usage_attempts()
            .into_iter()
            .skip(attempts_before)
            .collect();
        let ledger_attempt = stream_attempts.last();
        let stream_accounted_usage = stream_attempts
            .iter()
            .any(|a| a.usage.is_some() || a.estimated_usage.is_some())
            .then(|| {
                let mut total = crate::api::types::Usage {
                    cost: Some(0.0),
                    ..Default::default()
                };
                for attempt in &stream_attempts {
                    let mut usage = attempt.usage.clone().unwrap_or_default();
                    if let Some(ref estimated) = attempt.estimated_usage {
                        let cost = usage.cost;
                        crate::api::usage::add_usage(&mut usage, estimated);
                        usage.cost = cost;
                    }
                    crate::api::usage::add_response_usage(&mut total, &usage);
                }
                total
            });
        let ledger_floor_verified = ledger_attempt
            .as_ref()
            .and_then(|a| a.prompt_floor_verified);
        let effective_prompt_for_floor = reported_usage.effective_prompt_tokens_for_floor();
        let prompt_floor_verified = ledger_floor_verified.or_else(|| {
            let floor = expected_prompt_floor?;
            if let Some(raw) = ledger_attempt.as_ref().and_then(|a| a.raw_usage.as_ref()) {
                let raw_effective = raw.effective_prompt_tokens_for_floor();
                let ok = raw.is_complete_for_budget() && raw.verifies_prompt_floor(floor);
                if !ok {
                    warn!(
                        reported_prompt_tokens = raw.prompt_tokens,
                        effective_prompt_tokens = raw_effective,
                        expected_prompt_floor = floor,
                        "Streaming response failed prompt-floor verification"
                    );
                }
                return Some(ok);
            }
            let _ = captured_prompt_tokens.filter(|&p| p > 0)?;
            if effective_prompt_for_floor == 0 {
                return None;
            }
            let ok = reported_usage.verifies_prompt_floor(floor);
            if !ok {
                warn!(
                    reported_prompt_tokens = reported_usage.prompt_tokens,
                    effective_prompt_tokens = effective_prompt_for_floor,
                    expected_prompt_floor = floor,
                    "Streaming response failed prompt-floor verification"
                );
            }
            Some(ok)
        });

        if let Some(slot) = meta_out {
            *slot = crate::api::types::ChatMetadata {
                request_body: request_meta.request_body,
                elapsed_ms: whole_call_ms,
                time_to_headers_ms: Some(time_to_headers_ms),
                finish_reason: captured_finish_reason,
                prompt_tokens: captured_prompt_tokens,
                completion_tokens: captured_completion_tokens,
                total_tokens: captured_total_tokens,
                cost: captured_cost,
                accounted_usage: stream_accounted_usage,
                logprobs: captured_logprobs,
                requested_max_tokens: request_meta.requested_max_tokens,
                effective_max_tokens: request_meta.effective_max_tokens,
                max_tokens_clamped: request_meta.max_tokens_clamped,
                prompt_floor_verified,
                runtime_attribution: request_meta.runtime_attribution,
            };
        }

        // A stream that produced nothing AND never declared a finish_reason did
        // not complete — the provider closed it. Returning Ok here hands the
        // agent an empty turn, which execution.rs answers by nudging the model
        // to respond, pushing more tokens at a backend that is already failing.
        //
        // Deliberately narrow, so the honest empty cases stay Ok:
        //   - cancelled by the caller      -> the loop broke on the cancel token
        //   - finish_reason present        -> the provider explained itself
        //                                     (`length` is ReasoningBudgetExhausted)
        //   - reasoning-only or tool-only  -> tokens were produced
        if is_unexplained_empty_stream(
            content.is_empty(),
            reasoning.is_empty(),
            tool_calls.is_empty(),
            provider_explained_itself,
            cancel.load(std::sync::atomic::Ordering::Relaxed) || crate::is_shutdown_requested(),
        ) {
            return Err(crate::errors::ApiError::EmptyStream.into());
        }

        if cancel.load(std::sync::atomic::Ordering::Relaxed) || crate::is_shutdown_requested() {
            return Err(crate::errors::AgentError::for_current_shutdown().into());
        }

        if prompt_floor_verified == Some(false) {
            let effective_prompt_tokens = match ledger_attempt.as_ref() {
                Some(a) => a
                    .raw_usage
                    .as_ref()
                    .map(|u| u.effective_prompt_tokens_for_floor())
                    .unwrap_or(0),
                None => effective_prompt_for_floor,
            };
            let expected_floor = ledger_attempt
                .as_ref()
                .and_then(|a| a.expected_prompt_floor)
                .or(expected_prompt_floor)
                .unwrap_or(0);
            return Err(crate::errors::ApiError::PromptFloorViolation {
                effective_prompt_tokens,
                expected_floor,
            }
            .into());
        }

        let (est_prompt, est_completion) = stream_attempts
            .iter()
            .filter_map(|a| a.estimated_usage.as_ref())
            .fold((0u64, 0u64), |(p, c), est| {
                (
                    p.saturating_add(est.prompt_tokens as u64),
                    c.saturating_add(est.completion_tokens as u64),
                )
            });
        let any_incomplete_attempt = stream_attempts
            .iter()
            .any(|a| !a.reported_fields.is_complete() || a.estimated_usage.is_some());
        if est_prompt > 0
            || est_completion > 0
            || (any_incomplete_attempt && !saw_incomplete_usage_chunk)
        {
            self.emit_event(AgentEvent::TokenUsageIncomplete {
                prompt_tokens: est_prompt,
                completion_tokens: est_completion,
            });
        }

        Ok((
            content,
            if reasoning.is_empty() {
                None
            } else {
                Some(reasoning)
            },
            if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
        ))
    }

    fn record_prefix_cache_observation_and_reason(
        &self,
        messages: &[Message],
        tools: &Option<Vec<crate::api::types::ToolDefinition>>,
        prompt_tokens: usize,
        cached_reused_tokens: usize,
    ) -> Option<String> {
        let key = self.workspace_baseline_slot.0;
        let tools_hash = hash_tools_for_prefix(tools);
        let msg_hashes: Vec<u64> = messages.iter().map(hash_message_for_prefix).collect();
        let system_hash = messages
            .first()
            .filter(|m| m.role == "system")
            .map(hash_message_for_prefix);

        let mut map = AGENT_LLM_TIMING_SLOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let slot = map.entry(key).or_default();

        let reason = if slot.prev_message_hashes.is_empty() {
            if cached_reused_tokens == 0 && prompt_tokens > 0 {
                Some("cold_start".to_string())
            } else {
                None
            }
        } else {
            let tools_changed = slot.prev_tools_hash != Some(tools_hash);
            let system_changed = slot.prev_system_hash != system_hash;
            let prefix_len = slot.prev_message_hashes.len().min(msg_hashes.len());
            let prefix_intact = msg_hashes[..prefix_len] == slot.prev_message_hashes[..prefix_len];

            if cached_reused_tokens == 0 && prompt_tokens > 0 {
                if tools_changed {
                    Some("tool_schemas_changed".to_string())
                } else if system_changed {
                    Some("system_prompt_changed".to_string())
                } else if !prefix_intact {
                    Some("mid_history_rewrite".to_string())
                } else {
                    Some("server_kv_cache_miss".to_string())
                }
            } else if !prefix_intact {
                Some("mid_history_rewrite".to_string())
            } else {
                None
            }
        };

        slot.prev_tools_hash = Some(tools_hash);
        slot.prev_system_hash = system_hash;
        slot.prev_message_hashes = msg_hashes;
        reason
    }

    pub(crate) fn store_latest_llm_timing_breakdown(
        &self,
        breakdown: super::llm_wait::LlmTimingBreakdown,
    ) {
        let key = self.workspace_baseline_slot.0;
        let mut map = AGENT_LLM_TIMING_SLOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        map.entry(key).or_default().latest_breakdown = Some(breakdown);
    }

    /// Latest turn's separated warm-prefix / cold-prefill / TTFT / decode timing
    /// breakdown (`P1.4`).
    pub fn latest_llm_timing_breakdown(&self) -> Option<super::llm_wait::LlmTimingBreakdown> {
        let key = self.workspace_baseline_slot.0;
        AGENT_LLM_TIMING_SLOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .and_then(|s| s.latest_breakdown.clone())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/streaming/streaming_test.rs"]
mod tests;

#[cfg(test)]
mod empty_stream_guard_tests {
    use super::is_unexplained_empty_stream;

    /// The only shape that is an error: nothing produced, nothing explained,
    /// nobody cancelled.
    #[test]
    fn only_an_unexplained_silent_stream_is_an_error() {
        assert!(is_unexplained_empty_stream(true, true, true, false, false));
    }

    /// Every benign empty case must stay Ok. Each of these was a real shape a
    /// provider can legitimately return.
    #[test]
    fn honest_empty_cases_are_not_errors() {
        // Cancelled by the caller — the loop broke on the cancel token.
        assert!(!is_unexplained_empty_stream(true, true, true, false, true));
        // The provider explained itself; `length` is ReasoningBudgetExhausted.
        assert!(!is_unexplained_empty_stream(true, true, true, true, false));
        // Reasoning arrived, answer did not: tokens were produced.
        assert!(!is_unexplained_empty_stream(
            true, false, true, false, false
        ));
        // Tool-only completion: a valid turn with no prose.
        assert!(!is_unexplained_empty_stream(
            true, true, false, false, false
        ));
        // Content arrived.
        assert!(!is_unexplained_empty_stream(
            false, true, true, false, false
        ));
    }

    /// Exhaustive: exactly one of the 32 combinations may be an error.
    #[test]
    fn exactly_one_of_thirty_two_combinations_errors() {
        let mut errors = 0;
        for bits in 0..32u8 {
            if is_unexplained_empty_stream(
                bits & 1 != 0,
                bits & 2 != 0,
                bits & 4 != 0,
                bits & 8 != 0,
                bits & 16 != 0,
            ) {
                errors += 1;
            }
        }
        assert_eq!(errors, 1, "the guard must stay narrow");
    }
}

#[cfg(test)]
mod truncated_stream_guard_tests {
    use super::stream_ended_truncated_without_terminal as trunc;

    /// The consumer-side equivalent of the producer's P2 hole: a stream that
    /// sent CONTENT and then closed without [DONE] and without a provider
    /// finish_reason is TRUNCATED, not a stored success.
    #[test]
    fn content_then_close_without_terminal_is_truncated() {
        // ended_with_done=false, has_finish_reason=false,
        // produced_output=true, cancelled=false, runaway_cut=false
        assert!(trunc(false, false, true, false, false));
    }

    /// Every accepted terminal / deliberate exit must stay Ok.
    #[test]
    fn accepted_terminals_and_deliberate_exits_are_not_truncated() {
        // [DONE] sentinel arrived: complete, whatever else happened.
        assert!(!trunc(true, false, true, false, false));
        // Provider finish_reason arrived (clean-EOF providers with no [DONE]).
        assert!(!trunc(false, true, true, false, false));
        assert!(!trunc(true, true, true, false, false));
        // Caller cancelled: deliberate, the content shown is the partial view.
        assert!(!trunc(false, false, true, true, false));
        // Runaway-monologue cutoff: deliberate truncation with its own notice.
        assert!(!trunc(false, false, true, false, true));
        // Nothing produced: that shape belongs to the EmptyStream guard.
        assert!(!trunc(false, false, false, false, false));
    }

    /// Exhaustive: exactly ONE of the 32 combinations may be an error — the
    /// stream produced output but reached no accepted terminal and ended
    /// without a deliberate exit. Every other combination is a complete
    /// stream ([DONE] or finish_reason), a deliberate truncation (cancel /
    /// runaway cut), or an all-empty shape that belongs to the EmptyStream
    /// guard.
    #[test]
    fn exactly_one_of_thirty_two_combinations_is_truncated() {
        let mut errors = 0;
        for bits in 0..32u8 {
            if trunc(
                bits & 1 != 0,  // ended_with_done
                bits & 2 != 0,  // has_finish_reason
                bits & 4 != 0,  // produced_output
                bits & 8 != 0,  // cancelled
                bits & 16 != 0, // runaway_cut
            ) {
                errors += 1;
            }
        }
        assert_eq!(
            errors, 1,
            "the consumer guard must match the producer contract exactly"
        );
    }
}

#[cfg(test)]
mod sticky_prompt_floor_guard_tests {
    use super::*;
    use crate::errors::ApiError;

    #[tokio::test]
    async fn chat_streaming_fails_closed_when_trailing_zero_or_all_zero_usage_follows_above_floor_chunk(
    ) {
        const SSE_ABOVE_FLOOR_THEN_ZERO_PROMPT: &str = "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}],\"usage\":{\"prompt_tokens\":3000,\"completion_tokens\":1,\"total_tokens\":3001}}\n\ndata: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":0,\"completion_tokens\":5,\"total_tokens\":5}}\n\ndata: [DONE]\n\n";
        const SSE_ABOVE_FLOOR_THEN_ALL_ZERO: &str = "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}],\"usage\":{\"prompt_tokens\":3000,\"completion_tokens\":1,\"total_tokens\":3001}}\n\ndata: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":0,\"completion_tokens\":0,\"total_tokens\":0}}\n\ndata: [DONE]\n\n";

        let (endpoint, _, server) = crate::api::client::review_regressions::server(vec![
            (200, SSE_ABOVE_FLOOR_THEN_ZERO_PROMPT),
            (200, SSE_ABOVE_FLOOR_THEN_ALL_ZERO),
        ])
        .await;
        let mut config = crate::config::Config {
            endpoint,
            context_length: 65_536,
            max_tokens: 4_096,
            ..Default::default()
        };
        config.cache.enabled = false;
        config.retry.max_retries = 0;
        let agent = Agent::new(config).await.unwrap();
        let large_messages = vec![Message::user(
            (0..1_200)
                .map(|i| format!("context_chunk_{i} "))
                .collect::<String>(),
        )];

        // 1. Trailing 0/5/5 snapshot after 3000/1/3001 flips prompt_floor_verified to Some(false)
        //    and fails chat_streaming closed with effective_prompt_tokens == 0.
        let mut meta = crate::api::types::ChatMetadata::default();
        let err_zero_prompt = agent
            .chat_streaming(
                large_messages.clone(),
                None,
                ThinkingMode::Disabled,
                Some(&mut meta),
            )
            .await
            .expect_err("trailing 0/5/5 usage snapshot must fail chat_streaming closed");
        assert!(
            matches!(
                err_zero_prompt.downcast_ref::<ApiError>(),
                Some(ApiError::PromptFloorViolation {
                    effective_prompt_tokens: 0,
                    ..
                })
            ),
            "expected PromptFloorViolation(0) for trailing 0/5/5, got: {err_zero_prompt:?}"
        );
        assert_eq!(meta.prompt_floor_verified, Some(false));
        assert_eq!(
            agent
                .client
                .usage_attempts()
                .last()
                .and_then(|a| a.prompt_floor_verified),
            Some(false)
        );

        // 2. Trailing 0/0/0 snapshot after 3000/1/3001 also flips prompt_floor_verified to Some(false)
        //    and fails chat_streaming closed even when meta_out is None.
        let err_all_zero = agent
            .chat_streaming(large_messages, None, ThinkingMode::Disabled, None)
            .await
            .expect_err("trailing 0/0/0 usage snapshot must fail chat_streaming closed");
        assert!(
            matches!(
                err_all_zero.downcast_ref::<ApiError>(),
                Some(ApiError::PromptFloorViolation {
                    effective_prompt_tokens: 0,
                    ..
                })
            ),
            "expected PromptFloorViolation(0) for trailing 0/0/0, got: {err_all_zero:?}"
        );
        assert_eq!(
            agent
                .client
                .usage_attempts()
                .last()
                .and_then(|a| a.prompt_floor_verified),
            Some(false)
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn streaming_omitted_usage_charges_fallback_once_and_emits_incomplete_token_usage() {
        #[derive(Default)]
        struct Events(std::sync::Mutex<Vec<super::AgentEvent>>);
        impl super::super::tui_events::EventEmitter for Events {
            fn emit(&self, event: super::AgentEvent) {
                self.0.lock().unwrap().push(event);
            }
        }

        const SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"single fallback charge reply\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let (endpoint, _, server) =
            crate::api::client::review_regressions::server(vec![(200, SSE)]).await;
        let events = std::sync::Arc::new(Events::default());
        let mut config = crate::config::Config {
            endpoint,
            ..Default::default()
        };
        config.cache.enabled = false;
        config.agent.streaming = true;
        let mut agent = super::Agent::new(config)
            .await
            .unwrap()
            .with_event_emitter(events.clone());
        agent.messages = vec![crate::api::types::Message::user("check single charge")];

        let resp = agent.get_assistant_step_response(false).await.unwrap();
        assert_eq!(resp.content, "single fallback charge reply");
        let meta = resp.metadata.expect("streaming metadata must be captured");
        assert_eq!(meta.prompt_tokens, None);
        assert_eq!(meta.completion_tokens, None);
        assert_eq!(meta.total_tokens, None);
        let accounted = meta
            .accounted_usage
            .expect("streaming metadata must carry accounted_usage from attempt ledger");

        let expected_output =
            crate::token_count::estimate_content_tokens("single fallback charge reply");
        let usage = agent.cumulative_token_usage();
        assert_eq!(
            usage.output, expected_output,
            "omitted streaming completion tokens must be charged once ({expected_output}), never double-charged ({})",
            usage.output
        );
        assert_eq!(usage.input, accounted.prompt_tokens);
        assert_eq!(usage.output, accounted.completion_tokens);
        assert_eq!(usage.total, accounted.total_tokens);
        assert!(
            agent.current_task_has_estimated_fallback(),
            "omitted streaming usage must still mark has_estimated_fallback = true"
        );

        let recorded = events.0.lock().unwrap().clone();
        assert!(
            !recorded.iter().any(|e| matches!(
                e,
                super::AgentEvent::TokenUsage { .. }
                    | super::AgentEvent::TokenUsageWithTotal { .. }
            )),
            "omitted streaming usage must never emit complete AgentEvent::TokenUsage/TokenUsageWithTotal: {recorded:?}"
        );
        let (inc_prompt, inc_completion, inc_count) =
            recorded
                .iter()
                .fold((0u64, 0u64, 0usize), |(p, c, n), e| match e {
                    super::AgentEvent::TokenUsageIncomplete {
                        prompt_tokens,
                        completion_tokens,
                    } => (p + prompt_tokens, c + completion_tokens, n + 1),
                    _ => (p, c, n),
                });
        assert_eq!(
            inc_count, 1,
            "expected one TokenUsageIncomplete event: {recorded:?}"
        );
        assert_eq!(inc_prompt, usage.input as u64);
        assert_eq!(inc_completion, usage.output as u64);

        server.await.unwrap();
    }
}
