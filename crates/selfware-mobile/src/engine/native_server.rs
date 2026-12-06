//! Lean mobile-native causal model trait & chat prompt formatters (zero `axum` / `tokio` deps).
//!
//! Mirrors `src/engine/native_server.rs` verbatim for [`NativeCausalModel`],
//! [`NativeChatMessage`], [`NativeStreamResult`], and [`format_chat_prompt_for_arch`]
//! (supporting FunctionGemma `<start_function_declaration>` format and LFM3
//! `<|startoftext|><|im_start|>` ChatML format).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::compute_backend::ComputeBackendKind;
use super::kv_cache::KvCacheStats;
use super::quant_kernels::CpuIsa;

/// Single chat message passed to [`format_chat_prompt_for_arch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeChatMessage {
    /// Conversation role (`"system"`, `"developer"`, `"user"`, `"assistant"`, `"tool"`).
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

/// Measured output and telemetry returned by [`NativeCausalModel::generate_streaming`].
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
    /// Finish reason (`"stop"`, `"length"`, `"cancelled"`, etc.).
    pub finish_reason: String,
    /// Measured KV-cache / recurrent-state snapshot captured for this request.
    pub kv_stats: KvCacheStats,
}

/// Architecture-agnostic interface implemented by `NativeGemma3Engine` and `NativeLfm3Engine`.
pub trait NativeCausalModel: Send + 'static {
    /// Canonical model identifier.
    fn model_id(&self) -> &str;

    /// GGUF architecture family (e.g. `"gemma3"`, `"lfm3"`).
    fn architecture(&self) -> &str;

    /// Runtime-selected CPU SIMD tier executing this engine's kernels.
    fn cpu_isa(&self) -> CpuIsa;

    /// Active pure-Rust compute backend (`apple-metal` or `cpu-simd` on mobile).
    fn compute_backend(&self) -> ComputeBackendKind {
        ComputeBackendKind::CpuSimd
    }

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

    /// Whether this model supports retaining KV/recurrent state across turns.
    fn supports_prefix_cache(&self) -> bool {
        false
    }

    /// Number of prompt tokens currently retained in the live KV prefix cache.
    fn cached_prefix_len(&self) -> usize {
        0
    }

    /// Generate up to `max_tokens` while attempting to reuse any shared
    /// leading prompt prefix already resident in the KV cache.
    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_with_prefix_reuse(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        self.reset_kv();
        let res = self.generate_streaming(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            on_piece,
        )?;
        Ok((res, 0))
    }

    /// Reset and reclaim per-request KV-cache / recurrent-state memory.
    fn reset_kv(&mut self);
}

/// Format a chat conversation and optional OpenAI `tools` specification into a
/// prompt string for the given model architecture (`"gemma3"` / FunctionGemma or `"lfm3"`).
pub fn format_chat_prompt_for_arch(
    arch: &str,
    messages: &[NativeChatMessage],
    tools: Option<&Value>,
) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "gemma3" | "gemma" | "functiongemma" => format_gemma3_prompt(messages, tools),
        "lfm3" | "lfm2" | "lfm" => format_lfm3_prompt(messages, tools),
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
                out.push('\n');
            }
            let serialized = serde_json::to_string(&tool_items).unwrap_or_else(|_| "[]".into());
            out.push_str("<tools>\n");
            out.push_str(&serialized);
            out.push_str("\n</tools>");
        }
        out.push_str("<|im_end|>\n");
    }

    for msg in rest {
        let role = msg.role.trim().to_ascii_lowercase();
        out.push_str("<|im_start|>");
        out.push_str(&role);
        out.push('\n');
        out.push_str(&msg.content);
        out.push_str("<|im_end|>\n");
    }

    out.push_str("<|im_start|>assistant\n");
    out
}
