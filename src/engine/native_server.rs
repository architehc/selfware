//! Zero-external-binary, in-process pure-Rust OpenAI-compatible HTTP inference
//! server for Selfware (`EngineKind::InProcessRust`).
//!
//! Architecture:
//! - [`NativeCausalModel`]: Architecture-agnostic trait implemented by pure-Rust
//!   engines (`gemma3`, `lfm3`, `qwen35` / `bonsai`, and future models) so every
//!   in-process model is served through a single battle-tested HTTP + SSE layer.
//! - Dedicated OS inference thread (`selfware-native-infer`): CPU-bound GEMV and
//!   attention decode never execute on Tokio's async reactor threads. Requests
//!   flow through a bounded [`tokio::sync::mpsc`] queue
//!   ([`NATIVE_QUEUE_CAPACITY`] = 16); saturation returns HTTP `503` with a
//!   structured OpenAI error payload rather than growing memory unboundedly.
//! - Low-RAM hygiene: [`NativeCausalModel::reset_kv`] runs after every completed,
//!   errored, or cancelled request so KV allocations do not leak across
//!   thousands of requests, and dropping an SSE client aborts generation on the
//!   very next token via `on_piece -> false`.
//! - OpenAI-compatible endpoints:
//!   - `GET /health` (honest telemetry with `"neural_inference": true`,
//!     `"is_stub": false`, `"engine": "selfware-rust-native"`, and live
//!     [`KvCacheStats`])
//!   - `GET /v1/models` and `GET /models`
//!   - `POST /v1/chat/completions` and `POST /chat/completions` (both
//!     non-streaming JSON with tool-call extraction via
//!     [`crate::tool_parser::parse_tool_calls`] and real token-by-token SSE
//!     streaming ending with `data: [DONE]`).

use std::convert::Infallible;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle as ThreadJoinHandle};

use anyhow::{Context, Result};
use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle as TaskJoinHandle;
use tracing::{debug, warn};
use uuid::Uuid;

use super::kv_cache::KvCacheStats;
use super::quant_kernels::CpuIsa;
use super::EngineKind;
use crate::tool_parser::parse_tool_calls;

/// Canonical engine identifier reported in `/health` and `/v1/models`.
pub const NATIVE_ENGINE_LABEL: &str = "selfware-rust-native";

/// Bounded queue capacity between Axum HTTP handlers and the dedicated
/// `selfware-native-infer` OS thread.
pub const NATIVE_QUEUE_CAPACITY: usize = 16;

/// Default maximum completion tokens when neither `max_completion_tokens` nor
/// `max_tokens` is provided by the caller.
pub const DEFAULT_MAX_TOKENS: usize = 512;

// ============================================================================
// Unified Pure-Rust Causal Engine Trait & Data Types
// ============================================================================

/// A single normalized role/content message passed to a [`NativeCausalModel`]
/// prompt formatter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeChatMessage {
    /// Conversation role (e.g. `"system"`, `"developer"`, `"user"`,
    /// `"assistant"`, `"tool"`).
    pub role: String,
    /// Plain-text content of the message.
    pub content: String,
}

impl NativeChatMessage {
    /// Construct a new [`NativeChatMessage`] from role and content strings.
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
        }
    }
}

/// Measured output and telemetry returned by
/// [`NativeCausalModel::generate_streaming`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeStreamResult {
    /// Full decoded completion text.
    pub text: String,
    /// Generated token IDs in emission order.
    pub token_ids: Vec<u32>,
    /// Number of tokens in the prefilled prompt.
    pub prompt_tokens: usize,
    /// Wall-clock milliseconds spent prefilling the prompt.
    pub prefill_ms: f64,
    /// Wall-clock milliseconds spent decoding completion tokens.
    pub decode_ms: f64,
    /// Measured prompt prefill throughput in tokens per second.
    pub prompt_tps: f64,
    /// Measured completion decode throughput in tokens per second.
    pub decode_tps: f64,
    /// OpenAI finish reason (`"stop"`, `"length"`, `"cancelled"`, etc.).
    pub finish_reason: String,
    /// Measured KV-cache / recurrent-state snapshot captured for this request.
    pub kv_stats: KvCacheStats,
}

/// Architecture-agnostic interface for in-process pure-Rust causal language
/// models served by [`spawn_native_openai_server`].
pub trait NativeCausalModel: Send + 'static {
    /// Canonical model identifier exposed via `/health`, `/v1/models`, and
    /// completion responses.
    fn model_id(&self) -> &str;

    /// GGUF architecture family (e.g. `"gemma3"`, `"lfm3"`, `"qwen35"`).
    fn architecture(&self) -> &str;

    /// Runtime-selected CPU SIMD tier executing this engine's kernels.
    fn cpu_isa(&self) -> CpuIsa;

    /// Maximum supported context window in tokens.
    fn max_context(&self) -> usize;

    /// Current measured KV-cache and recurrent-state memory telemetry.
    fn kv_stats(&self) -> KvCacheStats;

    /// Render normalized chat messages and optional OpenAI `tools` definitions
    /// into an architecture-appropriate prompt string.
    fn format_chat_prompt(&self, messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
        format_chat_prompt_for_arch(self.architecture(), messages, tools)
    }

    /// Generate up to `max_tokens` tokens from `prompt`, invoking `on_piece`
    /// with each incrementally decoded UTF-8 piece.
    ///
    /// Returning `false` from `on_piece` requests immediate early termination
    /// (e.g. when an SSE client disconnects mid-stream).
    #[allow(clippy::too_many_arguments)]
    fn generate_streaming(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<NativeStreamResult>;

    /// Reset and reclaim per-request KV-cache / recurrent-state memory between
    /// requests.
    fn reset_kv(&mut self);
}

// ============================================================================
// Architecture-Specific Chat Prompt Formatting
// ============================================================================

/// Format a chat conversation and optional OpenAI `tools` specification into a
/// prompt string for the given model architecture.
///
/// Supported templates:
/// - `"gemma3"` (also `"gemma"` / `"functiongemma"`): FunctionGemma format
///   starting with `` `<bos>` ``, using `` `<start_of_turn>` `` /
///   `` `<end_of_turn>` `` delimiters and rendering OpenAI `tools` into
///   `` `<start_function_declaration>declaration:name{description:<escape>...<escape>,parameters:{...}}<end_function_declaration>` ``
///   blocks inside the `developer` turn.
/// - `"lfm3"` (also `"lfm2"` / `"lfm"`): ChatML prefixed with
///   `` `<|startoftext|>` `` and `` `<|im_start|>` `` / `` `<|im_end|>` ``
///   delimiters, embedding tool specifications inside the `system` message.
/// - `"qwen35"` / `"bonsai"` / default: standard ChatML using
///   `` `<|im_start|>` `` / `` `<|im_end|>` `` delimiters with `` `<tools>` ``
///   XML declarations when tools are supplied.
pub fn format_chat_prompt_for_arch(
    arch: &str,
    messages: &[NativeChatMessage],
    tools: Option<&Value>,
) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "gemma3" | "gemma" | "functiongemma" => format_gemma3_prompt(messages, tools),
        "lfm3" | "lfm2" | "lfm" => format_lfm3_prompt(messages, tools),
        "inkling2_loop" | "inkling2" => {
            super::native_inkling2::format_inkling2_chat_prompt(messages, tools)
        }
        _ => format_chatml_prompt(messages, tools),
    }
}

fn collect_tool_items(tools: Option<&Value>) -> Vec<&Value> {
    match tools {
        Some(Value::Array(items)) => items.iter().filter(|v| v.is_object()).collect(),
        Some(obj @ Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    }
}

fn split_leading_system_messages(messages: &[NativeChatMessage]) -> (String, &[NativeChatMessage]) {
    let mut idx = 0usize;
    let mut parts = Vec::new();
    while idx < messages.len() {
        let role = messages[idx].role.trim().to_ascii_lowercase();
        if role == "system" || role == "developer" {
            if !messages[idx].content.is_empty() {
                parts.push(messages[idx].content.as_str());
            }
            idx += 1;
        } else {
            break;
        }
    }
    (parts.join("\n"), &messages[idx..])
}

fn format_gemma3_prompt(messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
    let mut out = String::from("<bos>");
    let (system_text, rest) = split_leading_system_messages(messages);
    let tool_items = collect_tool_items(tools);
    let mut declarations = String::new();
    for item in &tool_items {
        write_functiongemma_declaration(&mut declarations, item);
    }

    if !system_text.is_empty() || !declarations.is_empty() {
        out.push_str("<start_of_turn>developer\n");
        if !system_text.is_empty() {
            out.push_str(&system_text);
        } else if !declarations.is_empty() {
            out.push_str(
                "You are a model that can do function calling with the following functions",
            );
        }
        out.push_str(&declarations);
        out.push_str("<end_of_turn>\n");
    }

    for msg in rest {
        let role = msg.role.trim().to_ascii_lowercase();
        match role.as_str() {
            "user" => {
                out.push_str("<start_of_turn>user\n");
                out.push_str(&msg.content);
                out.push_str("<end_of_turn>\n");
            }
            "assistant" | "model" => {
                out.push_str("<start_of_turn>model\n");
                out.push_str(&msg.content);
                out.push_str("<end_of_turn>\n");
            }
            "system" | "developer" => {
                out.push_str("<start_of_turn>developer\n");
                out.push_str(&msg.content);
                out.push_str("<end_of_turn>\n");
            }
            "tool" => {
                out.push_str("<start_of_turn>user\n");
                if msg.content.contains("<start_function_response>") {
                    out.push_str(&msg.content);
                } else {
                    out.push_str("<start_function_response>response:tool{result:<escape>");
                    write_fg_escaped(&mut out, &msg.content);
                    out.push_str("<escape>}<end_function_response>");
                }
                out.push_str("<end_of_turn>\n");
            }
            other => {
                out.push_str("<start_of_turn>");
                out.push_str(other);
                out.push('\n');
                out.push_str(&msg.content);
                out.push_str("<end_of_turn>\n");
            }
        }
    }

    out.push_str("<start_of_turn>model\n");
    out
}

fn write_functiongemma_declaration(out: &mut String, tool: &Value) {
    let func = tool.get("function").unwrap_or(tool);
    let Some(name) = func
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        return;
    };
    let description = func
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");

    out.push_str("<start_function_declaration>declaration:");
    out.push_str(name.trim());
    out.push_str("{description:<escape>");
    write_fg_escaped(out, description);
    out.push_str("<escape>,parameters:");
    match func.get("parameters") {
        Some(params) if !params.is_null() => write_fg_schema_value(out, params),
        _ => out.push_str("{}"),
    }
    out.push_str("}<end_function_declaration>");
}

fn write_fg_escaped(out: &mut String, text: &str) {
    if text.contains("<escape>") {
        out.push_str(&text.replace("<escape>", "&lt;escape&gt;"));
    } else {
        out.push_str(text);
    }
}

fn write_fg_schema_value(out: &mut String, val: &Value) {
    let Some(map) = val.as_object() else {
        write_fg_value(out, val);
        return;
    };

    out.push('{');
    for (idx, (key, value)) in map.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(key);
        out.push(':');
        match key.as_str() {
            "type" => {
                if let Some(ty) = value.as_str() {
                    out.push_str("<escape>");
                    write_fg_escaped(out, &ty.to_ascii_uppercase());
                    out.push_str("<escape>");
                } else {
                    write_fg_value(out, value);
                }
            }
            "properties" => {
                if let Some(props) = value.as_object() {
                    out.push('{');
                    for (p_idx, (prop_name, prop_schema)) in props.iter().enumerate() {
                        if p_idx > 0 {
                            out.push(',');
                        }
                        out.push_str(prop_name);
                        out.push(':');
                        write_fg_schema_value(out, prop_schema);
                    }
                    out.push('}');
                } else {
                    write_fg_value(out, value);
                }
            }
            "items" | "additionalProperties" if value.is_object() => {
                write_fg_schema_value(out, value);
            }
            _ => write_fg_value(out, value),
        }
    }
    out.push('}');
}

fn write_fg_value(out: &mut String, val: &Value) {
    match val {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => {
            out.push_str("<escape>");
            write_fg_escaped(out, s);
            out.push_str("<escape>");
        }
        Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_fg_value(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (idx, (key, value)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(key);
                out.push(':');
                write_fg_value(out, value);
            }
            out.push('}');
        }
    }
}

fn format_lfm3_prompt(messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
    let mut out = String::from("<|startoftext|>");
    let (system_text, rest) = split_leading_system_messages(messages);
    let tool_items = collect_tool_items(tools);

    if !system_text.is_empty() || !tool_items.is_empty() {
        out.push_str("<|im_start|>system\n");
        if !system_text.is_empty() {
            out.push_str(&system_text);
        }
        if !tool_items.is_empty() {
            if !system_text.is_empty() {
                out.push('\n');
            }
            let serialized = serde_json::to_string(&tool_items).unwrap_or_else(|_| "[]".into());
            out.push_str("List of tools: ");
            out.push_str(&serialized);
        }
        out.push_str("<|im_end|>\n");
    }

    for msg in rest {
        let role = msg.role.trim().to_ascii_lowercase();
        let canonical = match role.as_str() {
            "system" | "developer" => "system",
            "user" => "user",
            "assistant" | "model" => "assistant",
            "tool" => "tool",
            other => other,
        };
        out.push_str("<|im_start|>");
        out.push_str(canonical);
        out.push('\n');
        out.push_str(&msg.content);
        out.push_str("<|im_end|>\n");
    }

    out.push_str("<|im_start|>assistant\n");
    out
}

fn format_chatml_prompt(messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
    let mut out = String::new();
    let (system_text, rest) = split_leading_system_messages(messages);
    let tool_items = collect_tool_items(tools);

    if !system_text.is_empty() || !tool_items.is_empty() {
        out.push_str("<|im_start|>system\n");
        if !system_text.is_empty() {
            out.push_str(&system_text);
        }
        if !tool_items.is_empty() {
            if !system_text.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str("# Tools\n\n");
            out.push_str("You may call one or more functions to assist with the user query.\n\n");
            out.push_str("You are provided with function signatures within <tools></tools> XML tags:\n<tools>\n");
            for tool in &tool_items {
                if let Ok(line) = serde_json::to_string(tool) {
                    out.push_str(&line);
                    out.push('\n');
                }
            }
            out.push_str("</tools>\n\n");
            out.push_str("For each function call, return a json object with function name and arguments within <tool_call></tool_call> XML tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call>");
        }
        out.push_str("<|im_end|>\n");
    }

    for msg in rest {
        let role = msg.role.trim().to_ascii_lowercase();
        match role.as_str() {
            "system" | "developer" => {
                out.push_str("<|im_start|>system\n");
                out.push_str(&msg.content);
                out.push_str("<|im_end|>\n");
            }
            "user" => {
                out.push_str("<|im_start|>user\n");
                out.push_str(&msg.content);
                out.push_str("<|im_end|>\n");
            }
            "assistant" | "model" => {
                out.push_str("<|im_start|>assistant\n");
                out.push_str(&msg.content);
                out.push_str("<|im_end|>\n");
            }
            "tool" => {
                out.push_str("<|im_start|>user\n");
                if msg.content.contains("<tool_response>") {
                    out.push_str(&msg.content);
                } else {
                    out.push_str("<tool_response>\n");
                    out.push_str(&msg.content);
                    out.push_str("\n</tool_response>");
                }
                out.push_str("<|im_end|>\n");
            }
            other => {
                out.push_str("<|im_start|>");
                out.push_str(other);
                out.push('\n');
                out.push_str(&msg.content);
                out.push_str("<|im_end|>\n");
            }
        }
    }

    out.push_str("<|im_start|>assistant\n");
    out
}

// ============================================================================
// Dedicated Inference Worker Thread & Bounded Queue Protocol
// ============================================================================

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

enum StreamTokenEvent {
    Piece(String),
    Finished(NativeStreamResult),
    Error(String),
}

enum JobSink {
    Unary(oneshot::Sender<std::result::Result<NativeStreamResult, String>>),
    Stream(mpsc::UnboundedSender<StreamTokenEvent>),
}

struct InferenceJob {
    messages: Vec<NativeChatMessage>,
    tools: Option<Value>,
    max_tokens: usize,
    temperature: f32,
    top_k: usize,
    top_p: f32,
    seed: u64,
    cancel: Arc<AtomicBool>,
    sink: JobSink,
}

fn run_inference_worker(
    mut model: Box<dyn NativeCausalModel>,
    mut job_rx: mpsc::Receiver<InferenceJob>,
    latest_kv_stats: Arc<RwLock<KvCacheStats>>,
    global_shutdown: Arc<AtomicBool>,
) {
    while let Some(job) = job_rx.blocking_recv() {
        if global_shutdown.load(Ordering::Acquire) || job.cancel.load(Ordering::Acquire) {
            continue;
        }

        let prompt = model.format_chat_prompt(&job.messages, job.tools.as_ref());
        let job_cancel = Arc::clone(&job.cancel);
        let shutdown_flag = Arc::clone(&global_shutdown);

        match job.sink {
            JobSink::Unary(reply_tx) => {
                let mut on_piece = |_piece: &str| {
                    !job_cancel.load(Ordering::Acquire) && !shutdown_flag.load(Ordering::Acquire)
                };
                let outcome = model.generate_streaming(
                    &prompt,
                    job.max_tokens,
                    job.temperature,
                    job.top_k,
                    job.top_p,
                    job.seed,
                    &mut on_piece,
                );
                // Reclaim KV memory and refresh `/health` telemetry BEFORE
                // delivering the HTTP response so callers observing completion
                // deterministically see post-reset KV state on all OSes.
                model.reset_kv();
                let refreshed_stats = model.kv_stats();
                let mut guard = latest_kv_stats
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = refreshed_stats;
                drop(guard);

                let payload = outcome.map_err(|err| err.to_string());
                let _ = reply_tx.send(payload);
            }
            JobSink::Stream(event_tx) => {
                let mut on_piece = |piece: &str| {
                    if job_cancel.load(Ordering::Acquire) || shutdown_flag.load(Ordering::Acquire) {
                        return false;
                    }
                    event_tx
                        .send(StreamTokenEvent::Piece(piece.to_owned()))
                        .is_ok()
                };
                let outcome = model.generate_streaming(
                    &prompt,
                    job.max_tokens,
                    job.temperature,
                    job.top_k,
                    job.top_p,
                    job.seed,
                    &mut on_piece,
                );
                // Always reclaim/reset KV memory before emitting the terminal
                // SSE event so `/health` immediately reflects reclaimed memory.
                model.reset_kv();
                let refreshed_stats = model.kv_stats();
                let mut guard = latest_kv_stats
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = refreshed_stats;
                drop(guard);

                match outcome {
                    Ok(res) => {
                        let _ = event_tx.send(StreamTokenEvent::Finished(res));
                    }
                    Err(err) => {
                        let _ = event_tx.send(StreamTokenEvent::Error(err.to_string()));
                    }
                }
            }
        }
    }

    debug!("selfware-native-infer worker thread exiting cleanly");
}

// ============================================================================
// OpenAI HTTP Request / Response Wire Types
// ============================================================================

#[derive(Debug, Clone)]
struct ModelMetadata {
    model_id: String,
    architecture: String,
    cpu_isa: CpuIsa,
    max_context: usize,
    created_ts: u64,
}

#[derive(Clone)]
struct ServerState {
    meta: Arc<ModelMetadata>,
    latest_kv_stats: Arc<RwLock<KvCacheStats>>,
    job_tx: mpsc::Sender<InferenceJob>,
}

#[derive(Debug, Clone, Deserialize)]
struct ChatCompletionRequest {
    #[serde(default)]
    model: Option<String>,
    messages: Vec<OpenAiInputMessage>,
    #[serde(default)]
    tools: Option<Value>,
    #[serde(default)]
    max_tokens: Option<usize>,
    #[serde(default)]
    max_completion_tokens: Option<usize>,
    #[serde(default)]
    temperature: Option<f32>,
    #[serde(default)]
    top_p: Option<f32>,
    #[serde(default)]
    top_k: Option<usize>,
    #[serde(default)]
    seed: Option<u64>,
    #[serde(default)]
    stream: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
struct OpenAiInputMessage {
    role: String,
    #[serde(default)]
    content: Value,
    #[serde(default)]
    tool_calls: Option<Vec<Value>>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    engine: &'static str,
    engine_kind: &'static str,
    neural_inference: bool,
    is_stub: bool,
    architecture: String,
    model: String,
    cpu_isa: &'static str,
    max_context: usize,
    kv_cache: KvCacheStats,
}

#[derive(Debug, Serialize)]
struct ModelsListResponse {
    object: &'static str,
    data: Vec<ModelCard>,
}

#[derive(Debug, Serialize)]
struct ModelCard {
    id: String,
    object: &'static str,
    created: u64,
    owned_by: &'static str,
}

#[derive(Debug, Serialize)]
struct ChatCompletionResponse {
    id: String,
    object: &'static str,
    created: u64,
    model: String,
    choices: Vec<ChatChoice>,
    usage: UsageResponse,
    timings: TimingsResponse,
}

#[derive(Debug, Serialize)]
struct ChatChoice {
    index: usize,
    message: AssistantMessage,
    finish_reason: String,
}

#[derive(Debug, Serialize)]
struct AssistantMessage {
    role: &'static str,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<OpenAiToolCall>>,
}

#[derive(Debug, Serialize)]
struct OpenAiToolCall {
    id: String,
    #[serde(rename = "type")]
    call_type: &'static str,
    function: OpenAiToolFunction,
}

#[derive(Debug, Serialize)]
struct OpenAiToolFunction {
    name: String,
    arguments: String,
}

#[derive(Debug, Serialize)]
struct UsageResponse {
    prompt_tokens: usize,
    completion_tokens: usize,
    total_tokens: usize,
}

#[derive(Debug, Serialize)]
struct TimingsResponse {
    prompt_n: usize,
    prompt_ms: f64,
    prompt_per_second: f64,
    predicted_n: usize,
    predicted_ms: f64,
    predicted_per_second: f64,
    kv_allocated_bytes: usize,
    kv_compression_ratio: f64,
}

#[derive(Debug, Serialize)]
struct OpenAiErrorEnvelope<'a> {
    error: OpenAiErrorBody<'a>,
}

#[derive(Debug, Serialize)]
struct OpenAiErrorBody<'a> {
    message: &'a str,
    #[serde(rename = "type")]
    error_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

fn error_response(
    status: StatusCode,
    message: &str,
    error_type: &'static str,
    code: Option<&'static str>,
) -> Response {
    let body = OpenAiErrorEnvelope {
        error: OpenAiErrorBody {
            message,
            error_type,
            code,
        },
    };
    (status, Json(body)).into_response()
}

fn unix_timestamp_now() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

#[inline]
fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn build_usage(res: &NativeStreamResult) -> UsageResponse {
    let completion_tokens = res.token_ids.len();
    UsageResponse {
        prompt_tokens: res.prompt_tokens,
        completion_tokens,
        total_tokens: res.prompt_tokens.saturating_add(completion_tokens),
    }
}

fn build_timings(res: &NativeStreamResult) -> TimingsResponse {
    TimingsResponse {
        prompt_n: res.prompt_tokens,
        prompt_ms: finite_or_zero(res.prefill_ms),
        prompt_per_second: finite_or_zero(res.prompt_tps),
        predicted_n: res.token_ids.len(),
        predicted_ms: finite_or_zero(res.decode_ms),
        predicted_per_second: finite_or_zero(res.decode_tps),
        kv_allocated_bytes: res.kv_stats.allocated_bytes,
        kv_compression_ratio: finite_or_zero(res.kv_stats.compression_ratio),
    }
}

fn extract_content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            let mut texts = Vec::with_capacity(parts.len());
            for part in parts {
                match part {
                    Value::String(s) => texts.push(s.as_str()),
                    Value::Object(map) => {
                        if let Some(text) = map.get("text").and_then(Value::as_str) {
                            texts.push(text);
                        }
                    }
                    _ => {}
                }
            }
            texts.join("\n")
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn format_historical_tool_calls(arch: &str, tool_calls: &[Value]) -> String {
    let is_gemma = matches!(
        arch.trim().to_ascii_lowercase().as_str(),
        "gemma3" | "gemma" | "functiongemma"
    );
    let mut out = String::new();
    for call in tool_calls {
        let func = call.get("function").unwrap_or(call);
        let Some(name) = func.get("name").and_then(Value::as_str) else {
            continue;
        };
        let raw_args = func.get("arguments");
        let parsed_args = match raw_args {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s)
                .unwrap_or_else(|_| Value::Object(Default::default())),
            Some(v @ Value::Object(_)) => v.clone(),
            _ => Value::Object(Default::default()),
        };

        if is_gemma {
            out.push_str("<start_function_call>call:");
            out.push_str(name);
            write_fg_value(&mut out, &parsed_args);
            out.push_str("<end_function_call>");
        } else {
            let entry = json!({
                "name": name,
                "arguments": parsed_args,
            });
            out.push_str("<tool_call>\n");
            out.push_str(&entry.to_string());
            out.push_str("\n</tool_call>");
        }
    }
    out
}

fn normalize_input_messages(arch: &str, input: &[OpenAiInputMessage]) -> Vec<NativeChatMessage> {
    input
        .iter()
        .map(|msg| {
            let mut text = extract_content_text(&msg.content);
            if let Some(calls) = msg.tool_calls.as_deref().filter(|c| !c.is_empty()) {
                let rendered = format_historical_tool_calls(arch, calls);
                if !rendered.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&rendered);
                }
            }
            NativeChatMessage {
                role: msg.role.clone(),
                content: text,
            }
        })
        .collect()
}

fn contains_tool_call_marker(text: &str) -> bool {
    text.contains("<start_function_call>")
        || text.contains("<tool_call>")
        || text.contains("<|content_invoke_tool_json|>")
        || text.contains("<tool>")
        || text.contains("<function=")
        || text.contains("<|tool_call_begin|>")
        || text.contains("<｜tool▁call▁begin｜>")
        || text.contains("<|DSML|invoke")
        || text.contains("<｜DSML｜invoke")
}

fn has_non_empty_tools(tools: Option<&Value>) -> bool {
    !collect_tool_items(tools).is_empty()
}

fn extract_openai_tool_calls(
    raw_text: &str,
    tools_supplied: bool,
) -> (String, Option<Vec<OpenAiToolCall>>) {
    if !tools_supplied && !contains_tool_call_marker(raw_text) {
        return (raw_text.to_string(), None);
    }

    let parsed = parse_tool_calls(raw_text);
    if parsed.tool_calls.is_empty() {
        return (raw_text.to_string(), None);
    }

    let calls = parsed
        .tool_calls
        .into_iter()
        .enumerate()
        .map(|(idx, call)| OpenAiToolCall {
            id: format!("call_{}_{idx}", Uuid::new_v4().simple()),
            call_type: "function",
            function: OpenAiToolFunction {
                name: call.tool_name,
                arguments: serde_json::to_string(&call.arguments)
                    .unwrap_or_else(|_| "{}".to_string()),
            },
        })
        .collect();

    (parsed.text_content, Some(calls))
}

// ============================================================================
// Axum Endpoint Handlers
// ============================================================================

async fn health_handler(State(state): State<ServerState>) -> impl IntoResponse {
    let kv_cache = state
        .latest_kv_stats
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();

    let payload = HealthResponse {
        status: "ok",
        engine: NATIVE_ENGINE_LABEL,
        engine_kind: EngineKind::InProcessRust.as_str(),
        neural_inference: true,
        is_stub: false,
        architecture: state.meta.architecture.clone(),
        model: state.meta.model_id.clone(),
        cpu_isa: state.meta.cpu_isa.label(),
        max_context: state.meta.max_context,
        kv_cache,
    };
    (StatusCode::OK, Json(payload))
}

async fn models_handler(State(state): State<ServerState>) -> impl IntoResponse {
    let payload = ModelsListResponse {
        object: "list",
        data: vec![ModelCard {
            id: state.meta.model_id.clone(),
            object: "model",
            created: state.meta.created_ts,
            owned_by: NATIVE_ENGINE_LABEL,
        }],
    };
    (StatusCode::OK, Json(payload))
}

async fn chat_completions_handler(
    State(state): State<ServerState>,
    payload: std::result::Result<Json<ChatCompletionRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match payload {
        Ok(parsed) => parsed,
        Err(rejection) => {
            let msg = format!("invalid chat completion request: {}", rejection.body_text());
            return error_response(
                StatusCode::BAD_REQUEST,
                &msg,
                "invalid_request_error",
                Some("invalid_json"),
            );
        }
    };

    if req.messages.is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "messages must not be empty",
            "invalid_request_error",
            Some("empty_messages"),
        );
    }

    let messages = normalize_input_messages(&state.meta.architecture, &req.messages);
    let tools_supplied = has_non_empty_tools(req.tools.as_ref());
    let max_tokens = req
        .max_completion_tokens
        .or(req.max_tokens)
        .unwrap_or(DEFAULT_MAX_TOKENS)
        .min(state.meta.max_context.max(1));
    let temperature = req
        .temperature
        .filter(|t| t.is_finite() && *t >= 0.0)
        .unwrap_or(0.0);
    let top_k = req.top_k.unwrap_or(40);
    let top_p = req
        .top_p
        .filter(|p| p.is_finite() && *p > 0.0)
        .map(|p| p.min(1.0))
        .unwrap_or(0.95);
    let seed = req.seed.unwrap_or(42);
    let stream_requested = req.stream.unwrap_or(false);
    let response_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(&state.meta.model_id)
        .to_string();
    let completion_id = format!("chatcmpl-{}", Uuid::new_v4().simple());
    let created = unix_timestamp_now();

    let cancel = Arc::new(AtomicBool::new(false));

    if stream_requested {
        let (event_tx, event_rx) = mpsc::unbounded_channel::<StreamTokenEvent>();
        let job = InferenceJob {
            messages,
            tools: req.tools,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            cancel: Arc::clone(&cancel),
            sink: JobSink::Stream(event_tx),
        };

        match state.job_tx.try_send(job) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                return error_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "native engine queue full",
                    "server_error",
                    Some("queue_full"),
                );
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                return error_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "native inference worker unavailable",
                    "server_error",
                    Some("worker_closed"),
                );
            }
        }

        let sse_stream = build_sse_stream(
            event_rx,
            CancelOnDrop(cancel),
            completion_id,
            created,
            response_model,
        );
        return Sse::new(sse_stream)
            .keep_alive(KeepAlive::default())
            .into_response();
    }

    let (reply_tx, reply_rx) = oneshot::channel();
    let job = InferenceJob {
        messages,
        tools: req.tools,
        max_tokens,
        temperature,
        top_k,
        top_p,
        seed,
        cancel: Arc::clone(&cancel),
        sink: JobSink::Unary(reply_tx),
    };

    match state.job_tx.try_send(job) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            return error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "native engine queue full",
                "server_error",
                Some("queue_full"),
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            return error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "native inference worker unavailable",
                "server_error",
                Some("worker_closed"),
            );
        }
    }

    let _cancel_guard = CancelOnDrop(cancel);
    let result = match reply_rx.await {
        Ok(Ok(res)) => res,
        Ok(Err(err_msg)) => {
            if err_msg.contains("exceeds engine max_context") {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    &err_msg,
                    "invalid_request_error",
                    Some("context_length_exceeded"),
                );
            }
            warn!(error = %err_msg, "native inference generation failed");
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &err_msg,
                "server_error",
                Some("inference_error"),
            );
        }
        Err(_) => {
            return error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "native inference worker terminated before completing request",
                "server_error",
                Some("worker_closed"),
            );
        }
    };

    let (content, tool_calls) = extract_openai_tool_calls(&result.text, tools_supplied);
    let finish_reason = if tool_calls.is_some() {
        "tool_calls".to_string()
    } else if result.finish_reason.trim().is_empty() {
        "stop".to_string()
    } else {
        result.finish_reason.clone()
    };

    let response = ChatCompletionResponse {
        id: completion_id,
        object: "chat.completion",
        created,
        model: response_model,
        choices: vec![ChatChoice {
            index: 0,
            message: AssistantMessage {
                role: "assistant",
                content,
                tool_calls,
            },
            finish_reason,
        }],
        usage: build_usage(&result),
        timings: build_timings(&result),
    };

    (StatusCode::OK, Json(response)).into_response()
}

struct SseStreamState {
    rx: mpsc::UnboundedReceiver<StreamTokenEvent>,
    _cancel_guard: CancelOnDrop,
    id: String,
    created: u64,
    model: String,
    sent_role: bool,
    pending_done_marker: bool,
    finished: bool,
}

fn build_sse_stream(
    rx: mpsc::UnboundedReceiver<StreamTokenEvent>,
    cancel_guard: CancelOnDrop,
    id: String,
    created: u64,
    model: String,
) -> impl Stream<Item = std::result::Result<Event, Infallible>> + Send + 'static {
    let initial = SseStreamState {
        rx,
        _cancel_guard: cancel_guard,
        id,
        created,
        model,
        sent_role: false,
        pending_done_marker: false,
        finished: false,
    };

    stream::unfold(initial, |mut st| async move {
        if st.finished {
            return None;
        }

        if !st.sent_role {
            st.sent_role = true;
            let role_chunk = json!({
                "id": st.id,
                "object": "chat.completion.chunk",
                "created": st.created,
                "model": st.model,
                "choices": [{
                    "index": 0,
                    "delta": { "role": "assistant" },
                    "finish_reason": Value::Null,
                }],
            });
            return Some((Ok(Event::default().data(role_chunk.to_string())), st));
        }

        if st.pending_done_marker {
            st.finished = true;
            return Some((Ok(Event::default().data("[DONE]")), st));
        }

        match st.rx.recv().await {
            Some(StreamTokenEvent::Piece(piece)) => {
                let chunk = json!({
                    "id": st.id,
                    "object": "chat.completion.chunk",
                    "created": st.created,
                    "model": st.model,
                    "choices": [{
                        "index": 0,
                        "delta": { "content": piece },
                        "finish_reason": Value::Null,
                    }],
                });
                Some((Ok(Event::default().data(chunk.to_string())), st))
            }
            Some(StreamTokenEvent::Finished(res)) => {
                let finish_reason = if res.finish_reason.trim().is_empty() {
                    "stop".to_string()
                } else {
                    res.finish_reason.clone()
                };
                let final_chunk = json!({
                    "id": st.id,
                    "object": "chat.completion.chunk",
                    "created": st.created,
                    "model": st.model,
                    "choices": [{
                        "index": 0,
                        "delta": {},
                        "finish_reason": finish_reason,
                    }],
                    "usage": build_usage(&res),
                    "timings": build_timings(&res),
                });
                st.pending_done_marker = true;
                Some((Ok(Event::default().data(final_chunk.to_string())), st))
            }
            Some(StreamTokenEvent::Error(err_msg)) => {
                let err_chunk = json!({
                    "error": {
                        "message": err_msg,
                        "type": "server_error",
                        "code": "inference_error",
                    }
                });
                st.pending_done_marker = true;
                Some((Ok(Event::default().data(err_chunk.to_string())), st))
            }
            None => {
                st.finished = true;
                Some((Ok(Event::default().data("[DONE]")), st))
            }
        }
    })
}

fn build_router(state: ServerState) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/v1/models", get(models_handler))
        .route("/models", get(models_handler))
        .route("/v1/chat/completions", post(chat_completions_handler))
        .route("/chat/completions", post(chat_completions_handler))
        .with_state(state)
}

// ============================================================================
// NativeServerHandle & Server Spawner
// ============================================================================

/// Live handle to a running in-process pure-Rust OpenAI-compatible HTTP server
/// created by [`spawn_native_openai_server`].
pub struct NativeServerHandle {
    client_host: String,
    port: u16,
    meta: Arc<ModelMetadata>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    server_task: Option<TaskJoinHandle<Result<()>>>,
    worker_thread: Option<ThreadJoinHandle<()>>,
    job_tx: Option<mpsc::Sender<InferenceJob>>,
    worker_shutdown: Arc<AtomicBool>,
}

impl fmt::Debug for NativeServerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeServerHandle")
            .field("base_url", &self.base_url())
            .field("model_id", &self.meta.model_id)
            .field("architecture", &self.meta.architecture)
            .field("cpu_isa", &self.meta.cpu_isa)
            .finish()
    }
}

impl NativeServerHandle {
    /// Bound TCP port (useful when spawned with `port = 0` for an OS-assigned
    /// ephemeral port).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// OpenAI-compatible base URL (e.g. `` `http://127.0.0.1:<port>/v1` ``).
    pub fn base_url(&self) -> String {
        format!("http://{}:{}/v1", self.client_host, self.port)
    }

    /// Live health endpoint URL (e.g. `` `http://127.0.0.1:<port>/health` ``).
    pub fn health_url(&self) -> String {
        format!("http://{}:{}/health", self.client_host, self.port)
    }

    /// Model identifier served by this instance.
    pub fn model_id(&self) -> &str {
        &self.meta.model_id
    }

    /// GGUF architecture family served by this instance.
    pub fn architecture(&self) -> &str {
        &self.meta.architecture
    }

    /// Runtime-selected CPU SIMD tier used by this instance.
    pub fn cpu_isa(&self) -> CpuIsa {
        self.meta.cpu_isa
    }

    /// Gracefully shut down the HTTP listener, abort any in-flight generation,
    /// and join both the Axum server task and the dedicated OS inference worker
    /// thread.
    pub async fn shutdown(mut self) {
        self.worker_shutdown.store(true, Ordering::Release);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(mut task) = self.server_task.take() {
            if tokio::time::timeout(std::time::Duration::from_secs(2), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
        // Dropping the remaining sender closes the channel after the router has
        // dropped its clone, causing `blocking_recv()` in the worker to return
        // `None` and exit cleanly.
        self.job_tx = None;
        if let Some(handle) = self.worker_thread.take() {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = handle.join();
            })
            .await;
        }
    }
}

impl Drop for NativeServerHandle {
    fn drop(&mut self) {
        self.worker_shutdown.store(true, Ordering::Release);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.job_tx = None;
    }
}

fn format_bind_address(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        format!("127.0.0.1:{port}")
    } else if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{trimmed}]:{port}")
    } else {
        format!("{trimmed}:{port}")
    }
}

fn format_client_host(host: &str) -> String {
    match host.trim() {
        "" | "0.0.0.0" => "127.0.0.1".to_string(),
        "::" | "[::]" => "[::1]".to_string(),
        other if other.contains(':') && !other.starts_with('[') => format!("[{other}]"),
        other => other.to_string(),
    }
}

/// Spawn an in-process pure-Rust OpenAI-compatible HTTP server backed by
/// `model` on `host:port`.
///
/// Passing `port = 0` binds an OS-assigned ephemeral port discoverable via
/// [`NativeServerHandle::port`], [`NativeServerHandle::base_url`], and
/// [`NativeServerHandle::health_url`].
pub async fn spawn_native_openai_server(
    model: Box<dyn NativeCausalModel>,
    host: &str,
    port: u16,
) -> Result<NativeServerHandle> {
    let bind_addr = format_bind_address(host, port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .with_context(|| format!("failed to bind native OpenAI server on {bind_addr}"))?;
    let bound_port = listener
        .local_addr()
        .context("failed to inspect bound local socket address")?
        .port();

    let meta = Arc::new(ModelMetadata {
        model_id: model.model_id().to_string(),
        architecture: model.architecture().to_string(),
        cpu_isa: model.cpu_isa(),
        max_context: model.max_context(),
        created_ts: unix_timestamp_now(),
    });
    let latest_kv_stats = Arc::new(RwLock::new(model.kv_stats()));
    let worker_shutdown = Arc::new(AtomicBool::new(false));
    let (job_tx, job_rx) = mpsc::channel::<InferenceJob>(NATIVE_QUEUE_CAPACITY);

    let worker_kv = Arc::clone(&latest_kv_stats);
    let worker_flag = Arc::clone(&worker_shutdown);
    let worker_thread = thread::Builder::new()
        .name("selfware-native-infer".to_string())
        .spawn(move || {
            run_inference_worker(model, job_rx, worker_kv, worker_flag);
        })
        .context("failed to spawn selfware-native-infer worker thread")?;

    let state = ServerState {
        meta: Arc::clone(&meta),
        latest_kv_stats,
        job_tx: job_tx.clone(),
    };
    let router = build_router(state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
            .context("native OpenAI HTTP server exited with error")
    });

    Ok(NativeServerHandle {
        client_host: format_client_host(host),
        port: bound_port,
        meta,
        shutdown_tx: Some(shutdown_tx),
        server_task: Some(server_task),
        worker_thread: Some(worker_thread),
        job_tx: Some(job_tx),
        worker_shutdown,
    })
}

// ============================================================================
// Built-in Hermetic Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::kv_cache::KvPrecision;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    fn sample_kv_stats(seq_len: usize, allocated_bytes: usize) -> KvCacheStats {
        KvCacheStats {
            precision: KvPrecision::RotatedQ4_0,
            seq_len,
            max_context: 4096,
            allocated_bytes,
            logical_f32_bytes: allocated_bytes.saturating_mul(7),
            swa_saved_bytes: 0,
            compression_ratio: if allocated_bytes > 0 { 7.0 } else { 1.0 },
            pages_allocated: usize::from(allocated_bytes > 0),
            recurrent_state_bytes: 0,
        }
    }

    struct MockNativeModel {
        model_id: String,
        architecture: String,
        cpu_isa: CpuIsa,
        max_context: usize,
        pieces: Vec<String>,
        per_token_delay: Duration,
        kv_stats: KvCacheStats,
        resets: Arc<AtomicUsize>,
        generated_tokens: Arc<AtomicUsize>,
        aborted: Arc<AtomicBool>,
        last_prompt: Arc<Mutex<Option<String>>>,
        block_gate: Option<(Arc<Mutex<bool>>, Arc<Condvar>, Arc<AtomicBool>)>,
        fail_with: Option<String>,
    }

    impl MockNativeModel {
        fn new(pieces: Vec<&str>) -> Self {
            Self {
                model_id: "mock-functiongemma-270m".to_string(),
                architecture: "gemma3".to_string(),
                cpu_isa: CpuIsa::Scalar,
                max_context: 4096,
                pieces: pieces.into_iter().map(str::to_string).collect(),
                per_token_delay: Duration::ZERO,
                kv_stats: sample_kv_stats(0, 0),
                resets: Arc::new(AtomicUsize::new(0)),
                generated_tokens: Arc::new(AtomicUsize::new(0)),
                aborted: Arc::new(AtomicBool::new(false)),
                last_prompt: Arc::new(Mutex::new(None)),
                block_gate: None,
                fail_with: None,
            }
        }
    }

    impl NativeCausalModel for MockNativeModel {
        fn model_id(&self) -> &str {
            &self.model_id
        }

        fn architecture(&self) -> &str {
            &self.architecture
        }

        fn cpu_isa(&self) -> CpuIsa {
            self.cpu_isa
        }

        fn max_context(&self) -> usize {
            self.max_context
        }

        fn kv_stats(&self) -> KvCacheStats {
            self.kv_stats.clone()
        }

        fn format_chat_prompt(
            &self,
            messages: &[NativeChatMessage],
            tools: Option<&Value>,
        ) -> String {
            format_chat_prompt_for_arch(&self.architecture, messages, tools)
        }

        fn generate_streaming(
            &mut self,
            prompt: &str,
            max_tokens: usize,
            _temperature: f32,
            _top_k: usize,
            _top_p: f32,
            _seed: u64,
            on_piece: &mut dyn FnMut(&str) -> bool,
        ) -> Result<NativeStreamResult> {
            *self.last_prompt.lock().unwrap() = Some(prompt.to_string());

            if let Some((gate_lock, gate_cv, entered)) = &self.block_gate {
                entered.store(true, Ordering::Release);
                let mut open = gate_lock.lock().unwrap();
                while !*open {
                    open = gate_cv.wait(open).unwrap();
                }
            }

            if let Some(msg) = &self.fail_with {
                anyhow::bail!("{msg}");
            }

            let mut text = String::new();
            let mut token_ids = Vec::new();
            let mut finish_reason = "stop".to_string();

            for (idx, piece) in self.pieces.iter().take(max_tokens).enumerate() {
                if !self.per_token_delay.is_zero() {
                    thread::sleep(self.per_token_delay);
                }
                text.push_str(piece);
                token_ids.push(100 + idx as u32);
                self.generated_tokens.fetch_add(1, Ordering::AcqRel);
                if !on_piece(piece) {
                    self.aborted.store(true, Ordering::Release);
                    finish_reason = "cancelled".to_string();
                    break;
                }
            }

            let prompt_tokens = prompt.split_whitespace().count().max(1);
            let active_stats = sample_kv_stats(prompt_tokens + token_ids.len(), 65_536);
            self.kv_stats = active_stats.clone();

            Ok(NativeStreamResult {
                text,
                token_ids,
                prompt_tokens,
                prefill_ms: 4.5,
                decode_ms: 12.0,
                prompt_tps: 1200.0,
                decode_tps: 250.0,
                finish_reason,
                kv_stats: active_stats,
            })
        }

        fn reset_kv(&mut self) {
            self.resets.fetch_add(1, Ordering::AcqRel);
            self.kv_stats = sample_kv_stats(0, 0);
        }
    }

    fn test_http_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()
            .expect("build loopback reqwest client")
    }

    #[tokio::test]
    async fn health_and_models_endpoints_report_honest_native_status() {
        let model = MockNativeModel::new(vec!["hello"]);
        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let client = test_http_client();

        let health_resp = client
            .get(handle.health_url())
            .send()
            .await
            .expect("GET /health");
        assert_eq!(health_resp.status(), reqwest::StatusCode::OK);
        let health_json: Value = health_resp.json().await.expect("parse health JSON");
        assert_eq!(health_json["status"], "ok");
        assert_eq!(health_json["engine"], "selfware-rust-native");
        assert_eq!(health_json["engine_kind"], "in-process-rust");
        assert_eq!(health_json["neural_inference"], true);
        assert_eq!(health_json["is_stub"], false);
        assert_eq!(health_json["architecture"], "gemma3");
        assert_eq!(health_json["model"], "mock-functiongemma-270m");
        assert_eq!(health_json["cpu_isa"], "scalar");
        assert_eq!(health_json["max_context"], 4096);
        assert_eq!(health_json["kv_cache"]["max_context"], 4096);

        let models_resp = client
            .get(format!("{}/models", handle.base_url()))
            .send()
            .await
            .expect("GET /v1/models");
        assert_eq!(models_resp.status(), reqwest::StatusCode::OK);
        let models_json: Value = models_resp.json().await.expect("parse models JSON");
        assert_eq!(models_json["object"], "list");
        assert_eq!(models_json["data"][0]["id"], "mock-functiongemma-270m");
        assert_eq!(models_json["data"][0]["object"], "model");
        assert_eq!(models_json["data"][0]["owned_by"], "selfware-rust-native");

        let legacy_models = client
            .get(format!("http://127.0.0.1:{}/models", handle.port()))
            .send()
            .await
            .expect("GET /models");
        assert_eq!(legacy_models.status(), reqwest::StatusCode::OK);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn non_streaming_chat_completions_returns_text_tool_calls_usage_and_timings() {
        let model = MockNativeModel::new(vec![
            "Reading manifest.\n",
            "<start_function_call>",
            "call:file_read{path:<escape>Cargo.toml<escape>}",
            "<end_function_call>",
        ]);
        let resets = Arc::clone(&model.resets);
        let last_prompt = Arc::clone(&model.last_prompt);
        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let client = test_http_client();

        let body = json!({
            "model": "mock-functiongemma-270m",
            "messages": [
                {"role": "system", "content": "Inspect files carefully."},
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": "Read Cargo.toml"},
                        {"type": "text", "text": "and summarize it."}
                    ]
                }
            ],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "file_read",
                    "description": "Read a file from disk",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "path": {"type": "string", "description": "Path to file"}
                        },
                        "required": ["path"]
                    }
                }
            }],
            "max_tokens": 64,
            "temperature": 0.0,
            "stream": false
        });

        let resp = client
            .post(format!("{}/chat/completions", handle.base_url()))
            .json(&body)
            .send()
            .await
            .expect("POST /v1/chat/completions");
        assert_eq!(resp.status(), reqwest::StatusCode::OK);

        let json_body: Value = resp.json().await.expect("parse completion JSON");
        assert_eq!(json_body["object"], "chat.completion");
        assert_eq!(json_body["model"], "mock-functiongemma-270m");
        assert_eq!(json_body["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(json_body["choices"][0]["message"]["role"], "assistant");
        assert_eq!(
            json_body["choices"][0]["message"]["content"],
            "Reading manifest."
        );
        assert_eq!(
            json_body["choices"][0]["message"]["tool_calls"][0]["type"],
            "function"
        );
        assert_eq!(
            json_body["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
            "file_read"
        );
        let args_str = json_body["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .expect("arguments JSON string");
        let parsed_args: Value = serde_json::from_str(args_str).expect("valid JSON args");
        assert_eq!(parsed_args["path"], "Cargo.toml");

        assert!(json_body["usage"]["prompt_tokens"].as_u64().unwrap() > 0);
        assert_eq!(json_body["usage"]["completion_tokens"], 4);
        assert_eq!(
            json_body["usage"]["total_tokens"].as_u64().unwrap(),
            json_body["usage"]["prompt_tokens"].as_u64().unwrap() + 4
        );
        assert_eq!(json_body["timings"]["prompt_per_second"], 1200.0);
        assert_eq!(json_body["timings"]["predicted_per_second"], 250.0);
        assert_eq!(json_body["timings"]["kv_allocated_bytes"], 65_536);
        assert_eq!(json_body["timings"]["kv_compression_ratio"], 7.0);

        let captured_prompt = last_prompt.lock().unwrap().clone().unwrap();
        assert!(captured_prompt.contains("Read Cargo.toml\nand summarize it."));
        assert!(captured_prompt.contains("<start_function_declaration>declaration:file_read"));

        // Verify KV cache was reset right after the request completed.
        assert_eq!(resets.load(Ordering::Acquire), 1);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn streaming_chat_completions_emits_valid_sse_chunks_and_done_marker() {
        let model = MockNativeModel::new(vec!["Hello", ", ", "selfware", "!"]);
        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let client = test_http_client();

        let resp = client
            .post(format!("{}/chat/completions", handle.base_url()))
            .json(&json!({
                "messages": [{"role": "user", "content": "Greet me"}],
                "stream": true
            }))
            .send()
            .await
            .expect("POST /v1/chat/completions stream");
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.contains("text/event-stream"),
            "expected SSE content-type, got {content_type}"
        );

        let raw_sse = resp.text().await.expect("read SSE stream");
        let data_lines: Vec<&str> = raw_sse
            .lines()
            .filter_map(|line| {
                line.strip_prefix("data:")
                    .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
            })
            .collect();

        assert!(
            data_lines.len() >= 6,
            "expected role + 4 token + finish + [DONE] chunks, got {:?}",
            data_lines
        );
        assert_eq!(*data_lines.last().unwrap(), "[DONE]");

        let first: Value = serde_json::from_str(data_lines[0]).expect("role chunk JSON");
        assert_eq!(first["object"], "chat.completion.chunk");
        assert_eq!(first["choices"][0]["delta"]["role"], "assistant");

        let mut combined = String::new();
        let mut saw_finish_stop = false;
        for line in &data_lines[1..data_lines.len() - 1] {
            let chunk: Value = serde_json::from_str(line).expect("SSE chunk JSON");
            assert_eq!(chunk["object"], "chat.completion.chunk");
            if let Some(piece) = chunk["choices"][0]["delta"]["content"].as_str() {
                combined.push_str(piece);
            }
            if chunk["choices"][0]["finish_reason"] == "stop" {
                saw_finish_stop = true;
                assert_eq!(chunk["usage"]["completion_tokens"], 4);
                assert_eq!(chunk["timings"]["kv_allocated_bytes"], 65_536);
            }
        }
        assert_eq!(combined, "Hello, selfware!");
        assert!(
            saw_finish_stop,
            "expected terminal chunk with finish_reason=stop"
        );

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn streaming_disconnect_aborts_generation_early() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut model = MockNativeModel::new(vec!["tok "; 200]);
        model.per_token_delay = Duration::from_millis(15);
        let generated = Arc::clone(&model.generated_tokens);
        let aborted = Arc::clone(&model.aborted);
        let resets = Arc::clone(&model.resets);

        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");

        // Use a direct TCP stream so dropping the socket closes the client OS
        // handle immediately (without HTTP client pool indirection) on Unix & Windows.
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", handle.port()))
            .await
            .expect("connect to native server");
        let body = serde_json::to_string(&json!({
            "messages": [{"role": "user", "content": "Stream forever"}],
            "max_tokens": 200,
            "stream": true
        }))
        .expect("serialize streaming body");
        let raw_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            handle.port(),
            body.len(),
            body
        );
        stream
            .write_all(raw_req.as_bytes())
            .await
            .expect("write HTTP request");

        // Read until the HTTP 200 header and the first model-generated token
        // ("tok ") arrive (ensuring the worker has actually entered
        // `generate_streaming` rather than skipping a pre-cancelled queued job),
        // then drop the TCP socket to simulate a mid-stream client disconnect.
        let mut buf = Vec::new();
        let mut tmp = [0u8; 512];
        while !String::from_utf8_lossy(&buf).contains("tok ") {
            let n = stream.read(&mut tmp).await.expect("read initial SSE token");
            assert!(n > 0, "server closed before emitting first SSE token");
            buf.extend_from_slice(&tmp[..n]);
        }
        assert!(
            String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200"),
            "expected HTTP 200 OK, got {:?}",
            String::from_utf8_lossy(&buf)
        );
        drop(stream);

        // Wait for the worker to observe disconnect and reset KV.
        for _ in 0..200 {
            if aborted.load(Ordering::Acquire) && resets.load(Ordering::Acquire) >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        assert!(
            aborted.load(Ordering::Acquire),
            "expected inference worker to abort on SSE client drop (generated={}, resets={})",
            generated.load(Ordering::Acquire),
            resets.load(Ordering::Acquire)
        );
        assert!(
            generated.load(Ordering::Acquire) < 150,
            "expected early abort well before 200 tokens, generated {}",
            generated.load(Ordering::Acquire)
        );
        assert_eq!(resets.load(Ordering::Acquire), 1);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn bounded_queue_saturation_returns_http_503() {
        let gate_lock = Arc::new(Mutex::new(false));
        let gate_cv = Arc::new(Condvar::new());
        let entered = Arc::new(AtomicBool::new(false));

        let mut model = MockNativeModel::new(vec!["ok"]);
        model.block_gate = Some((
            Arc::clone(&gate_lock),
            Arc::clone(&gate_cv),
            Arc::clone(&entered),
        ));

        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let client = test_http_client();
        let url = format!("{}/chat/completions", handle.base_url());

        // 1. Occupy the single worker thread with one blocked streaming request.
        let active = client
            .post(&url)
            .json(&json!({
                "messages": [{"role": "user", "content": "hold"}],
                "stream": true
            }))
            .send()
            .await
            .expect("start blocking request");
        assert_eq!(active.status(), reqwest::StatusCode::OK);

        for _ in 0..100 {
            if entered.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(entered.load(Ordering::Acquire), "worker entered first job");

        // 2. Fill all NATIVE_QUEUE_CAPACITY (16) slots deterministically.
        let mut queued_streams = Vec::with_capacity(NATIVE_QUEUE_CAPACITY);
        for i in 0..NATIVE_QUEUE_CAPACITY {
            let resp = client
                .post(&url)
                .json(&json!({
                    "messages": [{"role": "user", "content": format!("queued-{i}")}],
                    "stream": true
                }))
                .send()
                .await
                .expect("enqueue streaming request");
            assert_eq!(resp.status(), reqwest::StatusCode::OK);
            queued_streams.push(resp);
        }

        // 3. The next request MUST receive HTTP 503 immediately.
        let overflow = client
            .post(&url)
            .json(&json!({
                "messages": [{"role": "user", "content": "overflow"}],
                "stream": false
            }))
            .send()
            .await
            .expect("overflow request");
        assert_eq!(overflow.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
        let err_json: Value = overflow.json().await.expect("503 JSON error");
        assert_eq!(err_json["error"]["message"], "native engine queue full");

        // 4. Release queued streams and unblock the worker before clean shutdown.
        drop(queued_streams);
        drop(active);
        {
            let mut open = gate_lock.lock().unwrap();
            *open = true;
            gate_cv.notify_all();
        }
        handle.shutdown().await;
    }

    #[test]
    fn format_chat_prompt_for_arch_renders_gemma3_lfm3_and_qwen35() {
        let messages = vec![
            NativeChatMessage::new("system", "You are concise."),
            NativeChatMessage::new("user", "Read Cargo.toml"),
        ];
        let tools = json!([{
            "type": "function",
            "function": {
                "name": "file_read",
                "description": "Read a file",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Target path"}
                    },
                    "required": ["path"]
                }
            }
        }]);

        let gemma = format_chat_prompt_for_arch("gemma3", &messages, Some(&tools));
        assert!(gemma.starts_with("<bos><start_of_turn>developer\nYou are concise."));
        assert!(gemma.contains(
            "<start_function_declaration>declaration:file_read{description:<escape>Read a file<escape>,parameters:{"
        ));
        assert!(gemma.contains("type:<escape>STRING<escape>"));
        assert!(gemma.contains("type:<escape>OBJECT<escape>"));
        assert!(gemma.contains("<end_function_declaration><end_of_turn>\n"));
        assert!(gemma.ends_with(
            "<start_of_turn>user\nRead Cargo.toml<end_of_turn>\n<start_of_turn>model\n"
        ));

        let lfm3 = format_chat_prompt_for_arch("lfm3", &messages, Some(&tools));
        assert!(lfm3
            .starts_with("<|startoftext|><|im_start|>system\nYou are concise.\nList of tools: "));
        assert!(lfm3.contains("\"file_read\""));
        assert!(
            lfm3.ends_with("<|im_start|>user\nRead Cargo.toml<|im_end|>\n<|im_start|>assistant\n")
        );

        let qwen35 = format_chat_prompt_for_arch("qwen35", &messages, Some(&tools));
        assert!(qwen35.starts_with("<|im_start|>system\nYou are concise."));
        assert!(qwen35.contains("<tools>\n"));
        assert!(qwen35.contains("\"file_read\""));
        assert!(qwen35.contains("</tools>"));
        assert!(qwen35
            .ends_with("<|im_start|>user\nRead Cargo.toml<|im_end|>\n<|im_start|>assistant\n"));

        let bonsai_plain = format_chat_prompt_for_arch("bonsai", &messages, None);
        assert_eq!(
            bonsai_plain,
            "<|im_start|>system\nYou are concise.<|im_end|>\n<|im_start|>user\nRead Cargo.toml<|im_end|>\n<|im_start|>assistant\n"
        );
    }

    #[tokio::test]
    async fn shutdown_releases_bound_listener_cleanly() {
        let canary_id = format!("shutdown-canary-{}", uuid::Uuid::new_v4());
        let mut model = MockNativeModel::new(vec!["bye"]);
        model.model_id = canary_id.clone();
        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let port = handle.port();
        assert!(port > 0);
        let health_url = handle.health_url();

        let client = test_http_client();
        let resp = client
            .get(&health_url)
            .send()
            .await
            .expect("health before shutdown");
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let pre_json: Value = resp.json().await.expect("parse pre-shutdown health");
        assert_eq!(pre_json["model"].as_str(), Some(canary_id.as_str()));
        drop(client);

        handle.shutdown().await;

        let check_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(250))
            .build()
            .expect("post-shutdown HTTP client");
        if let Ok(post_resp) = check_client.get(&health_url).send().await {
            if let Ok(post_json) = post_resp.json::<Value>().await {
                assert_ne!(
                    post_json["model"].as_str(),
                    Some(canary_id.as_str()),
                    "expected native server `{canary_id}` on port {port} to stop serving after shutdown()"
                );
            }
        }
    }

    #[tokio::test]
    async fn plain_completion_and_structured_error_responses() {
        let model = MockNativeModel::new(vec!["Pure ", "Rust ", "inference."]);
        let handle = spawn_native_openai_server(Box::new(model), "127.0.0.1", 0)
            .await
            .expect("spawn native server");
        let client = test_http_client();

        // Non-prefixed `/chat/completions` alias + plain text response (no tool calls).
        let ok_resp = client
            .post(format!(
                "http://127.0.0.1:{}/chat/completions",
                handle.port()
            ))
            .json(&json!({
                "messages": [{"role": "user", "content": "Say hello"}],
                "max_completion_tokens": 16
            }))
            .send()
            .await
            .expect("POST /chat/completions");
        assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);
        let ok_json: Value = ok_resp.json().await.expect("parse plain completion");
        assert_eq!(
            ok_json["choices"][0]["message"]["content"],
            "Pure Rust inference."
        );
        assert!(ok_json["choices"][0]["message"].get("tool_calls").is_none());
        assert_eq!(ok_json["choices"][0]["finish_reason"], "stop");

        // Empty messages -> 400 Bad Request with OpenAI error envelope.
        let empty_resp = client
            .post(format!("{}/chat/completions", handle.base_url()))
            .json(&json!({ "messages": [] }))
            .send()
            .await
            .expect("POST empty messages");
        assert_eq!(empty_resp.status(), reqwest::StatusCode::BAD_REQUEST);
        let empty_json: Value = empty_resp.json().await.expect("400 JSON");
        assert_eq!(empty_json["error"]["code"], "empty_messages");

        // Malformed JSON -> 400 Bad Request with OpenAI error envelope.
        let bad_json_resp = client
            .post(format!("{}/chat/completions", handle.base_url()))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body("{not valid json")
            .send()
            .await
            .expect("POST invalid JSON");
        assert_eq!(bad_json_resp.status(), reqwest::StatusCode::BAD_REQUEST);
        let bad_json: Value = bad_json_resp.json().await.expect("400 invalid JSON");
        assert_eq!(bad_json["error"]["code"], "invalid_json");

        handle.shutdown().await;

        // Model failure -> 500 Internal Server Error AND KV reset still executes.
        let mut failing_model = MockNativeModel::new(vec![]);
        failing_model.fail_with = Some("synthetic context overflow".to_string());
        let resets = Arc::clone(&failing_model.resets);
        let fail_handle = spawn_native_openai_server(Box::new(failing_model), "127.0.0.1", 0)
            .await
            .expect("spawn failing server");
        let err_resp = client
            .post(format!("{}/chat/completions", fail_handle.base_url()))
            .json(&json!({
                "messages": [{"role": "user", "content": "Trigger error"}]
            }))
            .send()
            .await
            .expect("POST failing completion");
        assert_eq!(
            err_resp.status(),
            reqwest::StatusCode::INTERNAL_SERVER_ERROR
        );
        let err_json: Value = err_resp.json().await.expect("500 JSON");
        assert!(err_json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("synthetic context overflow"));
        assert_eq!(resets.load(Ordering::Acquire), 1);

        fail_handle.shutdown().await;
    }
}
