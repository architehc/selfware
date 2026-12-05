//! Shared token counting utilities.
//!
//! Tries to load a Hugging Face tokenizer matching the configured model
//! family, falls back to `tiktoken-rs` cl100k_base as a generic approximation,
//! and finally to a conservative heuristic if tokenizer initialization fails.
//!
//! A per-content hash cache avoids redundant tokenization for repeated strings.
//! The cache is capped at a fixed size and cleared entirely when full
//! (simple eviction that avoids the overhead of an LRU bookkeeping structure).

use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::RwLock;
use tiktoken_rs::{cl100k_base, CoreBPE};
use tokenizers::Tokenizer;
use tracing::{debug, warn};

/// Maximum number of cached token counts before the cache is cleared.
/// Sized to hold a full repository graph scan (files + inline test spans +
/// symbol spans + Compact/Lite tier projections) without mid-scan eviction.
const MAX_CACHE_ENTRIES: usize = 16_384;

/// Measured multiplier applied to tokenizer counts on CODE-SHAPED content.
///
/// The generic tokenizers (cl100k, and the HF fallbacks) systematically
/// UNDER-COUNT code. Measured 2026-09-21 on the production context path:
/// the 350k context cap admitted ~385k actual server tokens (prefill
/// measured at 7.6k tok/s → ~51s against the 60s cliff) — i.e. the
/// estimator ran ~9-10% low and the prefill nearly blew the cap. AGENTS.md
/// rule 4 says measured, not estimated: the factor below is the measured
/// ratio (385/350 ≈ 1.10) applied only where the content demonstrably
/// carries code shape, never to prose. Rounding is upward, so the estimate
/// lands at or above the measured actuals.
const CODE_CALIBRATION_FACTOR: f32 = 1.10;

/// Only meaningful-sized blocks are calibrated: a tiny snippet's relative
/// padding would be noise, and short strings elsewhere in the harness
/// (log lines, tool arguments) should not carry the code inflator.
const CODE_SHAPE_MIN_TOKENS: usize = 64;

/// True when `content` carries code shape rather than prose: a mix of
/// braces/semicolons or a language keyword. The classifier is deliberately
/// permissive in the safe direction — over-inflating prose costs budget
/// headroom, under-inflating code re-opens the measured prefill cliff.
fn is_code_shaped(content: &str) -> bool {
    let punctuation = content
        .chars()
        .filter(|c| matches!(c, '{' | '}' | ';'))
        .count();
    if punctuation >= 16 {
        return true;
    }
    const LANGUAGE_KEYWORDS: &[&str] = &[
        "fn ",
        "def ",
        "impl ",
        "struct ",
        "enum ",
        "class ",
        "interface ",
        "func ",
        "function ",
        "const ",
        "let ",
        "return ",
        "import ",
        "use ",
        "pub ",
        "elif ",
        "=>",
    ];
    LANGUAGE_KEYWORDS.iter().any(|kw| content.contains(kw))
}

/// Apply the measured code-calibration margin to a raw tokenizer count.
/// Prose (and tiny snippets) pass through untouched.
fn apply_code_calibration(count: usize, content: &str) -> usize {
    if count < CODE_SHAPE_MIN_TOKENS || !is_code_shaped(content) {
        return count;
    }
    let calibrated = (count as f32 * CODE_CALIBRATION_FACTOR).ceil() as usize;
    calibrated.max(count)
}

/// Model name registered by the CLI entry point once it has loaded the
/// effective [`Config`](crate::config::Config) (see `set_configured_model`).
/// The tokenizer must never reload the config file itself: a mid-session
/// `Config::load(None)` ignored `--config`/`-c` and printed a spurious
/// `config: <path>` line into the session output (P2-11).
static CONFIGURED_MODEL: RwLock<Option<String>> = RwLock::new(None);

/// Record the model name from the already-loaded config so the tokenizer can
/// pick a matching HF tokenizer. If the tokenizer was already initialized with
/// a different model family's repo, this refreshes the active tokenizer and
/// clears `TOKEN_CACHE`.
pub fn set_configured_model(model: &str) {
    let changed = if let Ok(mut slot) = CONFIGURED_MODEL.write() {
        let changed = slot.as_deref() != Some(model);
        *slot = Some(model.to_string());
        changed
    } else {
        false
    };
    if changed {
        if let Some(active) = Lazy::get(&TOKENIZER) {
            active.refresh_if_needed();
        }
    }
}

/// Resolve the model whose tokenizer we should try to match.
/// Precedence: `SELFWARE_MODEL` env var, then the registered config model.
fn configured_model_name() -> Option<String> {
    std::env::var("SELFWARE_MODEL")
        .ok()
        .or_else(|| CONFIGURED_MODEL.read().ok().and_then(|slot| slot.clone()))
}

fn current_desired_repo() -> Option<&'static str> {
    configured_model_name()
        .as_deref()
        .and_then(hf_tokenizer_repo)
}

struct ActiveTokenizer {
    state: RwLock<(Option<&'static str>, std::sync::Arc<TokenizerState>)>,
}

impl ActiveTokenizer {
    fn new() -> Self {
        let model = configured_model_name();
        let repo = model.as_deref().and_then(hf_tokenizer_repo);
        let state = std::sync::Arc::new(TokenizerState::for_model(model.as_deref()));
        Self {
            state: RwLock::new((repo, state)),
        }
    }

    fn current(&self) -> (Option<&'static str>, std::sync::Arc<TokenizerState>) {
        let model = configured_model_name();
        let desired_repo = model.as_deref().and_then(hf_tokenizer_repo);
        if let Ok(guard) = self.state.read() {
            if guard.0 == desired_repo {
                return (guard.0, std::sync::Arc::clone(&guard.1));
            }
        }
        let rebuilt = std::sync::Arc::new(TokenizerState::for_model(model.as_deref()));
        if let Ok(mut guard) = self.state.write() {
            guard.0 = desired_repo;
            guard.1 = std::sync::Arc::clone(&rebuilt);
        }
        (desired_repo, rebuilt)
    }

    fn refresh_if_needed(&self) {
        let _ = self.current();
    }

    fn count_with_repo(&self, content: &str) -> (Option<&'static str>, usize) {
        let (repo, state) = self.current();
        (repo, state.count(content))
    }

    #[cfg(test)]
    fn count(&self, content: &str) -> usize {
        self.count_with_repo(content).1
    }

    #[cfg(test)]
    fn active_repo(&self) -> Option<&'static str> {
        self.current().0
    }
}

// Try to load a tokenizer matching the configured model, fall back to tiktoken
// cl100k_base, and finally to a heuristic. ActiveTokenizer uses a read lock in
// the steady state and transparently rebuilds when `set_configured_model` or
// `SELFWARE_MODEL` switches the target HF tokenizer repo after first use.
static TOKENIZER: Lazy<ActiveTokenizer> = Lazy::new(ActiveTokenizer::new);

type TokenCacheKey = (Option<&'static str>, u64, usize);
/// Thread-safe cache mapping `(tokenizer_repo, content_hash, byte_len)` -> `(raw_tokens, calibrated_tokens)`.
static TOKEN_CACHE: Lazy<RwLock<HashMap<TokenCacheKey, (usize, usize)>>> =
    Lazy::new(|| RwLock::new(HashMap::with_capacity(MAX_CACHE_ENTRIES)));

static CL100K_FALLBACK: Lazy<Option<std::sync::Arc<CoreBPE>>> = Lazy::new(|| match cl100k_base() {
    Ok(bpe) => Some(std::sync::Arc::new(bpe)),
    Err(e) => {
        warn!(
            "Failed to initialize tiktoken cl100k_base: {}. \
             Using heuristic token estimate.",
            e
        );
        None
    }
});

/// Fetch (once, then from the HF cache) and load `repo`'s `tokenizer.json`.
///
/// `Tokenizer::from_pretrained` goes through hf-hub with its terminal
/// progress bar on, so the first REPL start drew an unexplained
/// "tokenizer.json [████] 6.71 MiB" bar over the welcome screen (UX field
/// test, 0.9.2). Same download and cache, without the bar.
fn load_hf_tokenizer_quietly(repo: &str) -> Result<Tokenizer, String> {
    let cache = hf_hub::Cache::from_env();
    if let Some(cached_path) = cache
        .repo(hf_hub::Repo::model(repo.to_string()))
        .get("tokenizer.json")
    {
        return Tokenizer::from_file(cached_path).map_err(|e| e.to_string());
    }
    let offline = std::env::var("HF_HUB_OFFLINE")
        .or_else(|_| std::env::var("SELFWARE_OFFLINE"))
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false);
    if offline {
        return Err(format!(
            "HF tokenizer '{repo}' not in local cache and offline mode is enabled"
        ));
    }
    let api = hf_hub::api::sync::ApiBuilder::from_env()
        .with_progress(false)
        .build()
        .map_err(|e| e.to_string())?;
    let path = api
        .model(repo.to_string())
        .get("tokenizer.json")
        .map_err(|e| e.to_string())?;
    Tokenizer::from_file(path).map_err(|e| e.to_string())
}

enum TokenizerState {
    /// HuggingFace tokenizer matched to the configured model family.
    Hf(Box<Tokenizer>),
    /// tiktoken cl100k_base — a reasonable generic approximation.
    Tiktoken(std::sync::Arc<CoreBPE>),
    /// Last-resort heuristic when no tokenizer can be loaded.
    Heuristic,
}

impl TokenizerState {
    /// Build a tokenizer state appropriate for the given model name.
    ///
    /// If `model` is `None` or we cannot determine a matching HF tokenizer
    /// repo, we fall back to the tiktoken cl100k_base encoding, which is a
    /// reasonable generic token-count approximation for most modern LLMs.
    /// If that also fails, we use a character-based heuristic.
    ///
    /// This never panics — every fallthrough path produces a usable state.
    fn for_model(model: Option<&str>) -> Self {
        // Try to load a model-specific HF tokenizer when a model name is
        // provided and looks like a HF repo id (contains '/') or a known
        // family prefix.
        if let Some(model) = model {
            if let Some(repo) = hf_tokenizer_repo(model) {
                match load_hf_tokenizer_quietly(repo) {
                    Ok(tokenizer) => {
                        debug!("Loaded HF tokenizer '{}' for model '{}'", repo, model);
                        return TokenizerState::Hf(Box::new(tokenizer));
                    }
                    Err(e) => {
                        debug!(
                            "Could not load HF tokenizer '{}' for model '{}': {}, \
                             falling back to tiktoken cl100k",
                            repo, model, e
                        );
                    }
                }
            } else {
                debug!(
                    "No HF tokenizer repo mapped for model '{}', using cl100k fallback",
                    model
                );
            }
        }

        // Generic fallback: shared tiktoken cl100k_base singleton
        match CL100K_FALLBACK.as_ref() {
            Some(bpe) => {
                debug!("Using tiktoken cl100k_base tokenizer as fallback");
                TokenizerState::Tiktoken(std::sync::Arc::clone(bpe))
            }
            None => TokenizerState::Heuristic,
        }
    }

    fn count(&self, content: &str) -> usize {
        match self {
            TokenizerState::Hf(t) => t
                .encode(content, false)
                .map(|e| e.get_tokens().len())
                .unwrap_or_else(|_| heuristic_estimate(content)),
            TokenizerState::Tiktoken(bpe) => bpe.encode_with_special_tokens(content).len(),
            TokenizerState::Heuristic => heuristic_estimate(content),
        }
    }
}

/// Map a model name to a Hugging Face tokenizer repo id when the family is
/// known. Returns `None` for unrecognized models (caller falls back to
/// cl100k).
fn hf_tokenizer_repo(model: &str) -> Option<&'static str> {
    let lower = model.to_ascii_lowercase();
    if lower.contains("qwen") {
        // All Qwen2.5 variants share the same tokenizer vocabulary.
        Some("Qwen/Qwen2.5-Coder-32B")
    } else if lower.contains("gpt-4") || lower.contains("gpt4") {
        Some("Xenova/gpt-4")
    } else if lower.contains("gpt-3.5") || lower.contains("gpt-3") {
        Some("Xenova/gpt-3.5-turbo")
    } else if lower.contains("llama-3")
        || lower.contains("llama3")
        || lower.contains("llama-4")
        || lower.contains("llama4")
    {
        // Llama 3/4 use the 128k tiktoken-based vocabulary rather than the
        // 32k SentencePiece vocabulary of Llama 1/2.
        Some("NousResearch/Meta-Llama-3-8B")
    } else if lower.contains("llama") {
        Some("hf-internal-testing/llama-tokenizer")
    } else if lower.contains("glm") {
        // GLM-4/5 family — use the public GLM-4 tokenizer which is
        // compatible. If this repo is unavailable the caller falls back
        // to cl100k.
        Some("THUDM/glm-4-9b-chat")
    } else if lower.contains("mistral") || lower.contains("mixtral") {
        Some("mistralai/Mistral-7B-v0.1")
    } else if lower.contains("deepseek") {
        Some("deepseek-ai/deepseek-coder-7b-instruct-v1.5")
    } else {
        None
    }
}

/// Estimate token count for content and add a fixed per-message overhead.
#[inline]
pub fn estimate_tokens_with_overhead(content: &str, message_overhead: usize) -> usize {
    estimate_content_tokens(content) + message_overhead
}

/// Default token estimate per image when dimensions are unknown.
/// Based on a 1024×1024 high-detail image: 4 tiles × 170 + 85 = 765.
pub const DEFAULT_IMAGE_TOKEN_ESTIMATE: usize = 765;

/// Estimate tokens for a string (never returns 0).
pub fn estimate_tokens(text: &str) -> usize {
    estimate_content_tokens(text).max(1)
}

/// Estimate the token cost of a single message, including text, images,
/// reasoning content, sender name, tool call ID, and tool calls.
pub fn estimate_message_tokens(msg: &crate::api::types::Message) -> usize {
    let mut total = estimate_tokens_with_overhead(&msg.content.text_all(), 4)
        + msg.content.image_count() * DEFAULT_IMAGE_TOKEN_ESTIMATE;
    if let Some(ref reasoning) = msg.reasoning_content {
        total += estimate_content_tokens(reasoning);
    }
    if let Some(ref name) = msg.name {
        total += estimate_content_tokens(name);
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        total += estimate_content_tokens(tool_call_id);
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10; // Overhead per tool call
            total += estimate_content_tokens(&call.id);
            total += estimate_content_tokens(&call.function.name);
            total += estimate_content_tokens(&call.function.arguments);
        }
    }
    total
}

/// Estimate tokens for a list of messages
pub fn estimate_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

/// Estimate the token count of tool definitions sent via native function calling.
/// vLLM/OpenAI count these as input tokens, so they must be included in budget calculations.
pub fn estimate_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    use std::sync::{LazyLock, Mutex};

    type ToolTokenCacheEntry = (String, String, String, usize);
    static TOOL_TOKEN_CACHE: LazyLock<
        Mutex<HashMap<(Option<&'static str>, u64), ToolTokenCacheEntry>>,
    > = LazyLock::new(|| Mutex::new(HashMap::new()));

    let repo = current_desired_repo();
    let mut total = 0;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (repo, hasher.finish());

        if let Ok(cache) = TOOL_TOKEN_CACHE.lock() {
            if let Some((n, d, s, cached)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    continue;
                }
            }
        }

        // Each tool definition has overhead + name + description + parameter schema
        let one = 10
            + estimate_tokens(&tool.function.name)
            + estimate_tokens(&tool.function.description)
            + estimate_tokens(&schema_str);
        if let Ok(mut cache) = TOOL_TOKEN_CACHE.lock() {
            if cache.len() >= 1024 {
                cache.clear();
            }
            cache.insert(
                key,
                (
                    tool.function.name.clone(),
                    tool.function.description.clone(),
                    schema_str,
                    one,
                ),
            );
        }
        total += one;
    }
    total
}

#[inline]
fn cached_raw_and_calibrated_tokens(content: &str) -> (usize, usize) {
    let repo = current_desired_repo();
    let hash = hash_content(content);
    let len = content.len();
    let key = (repo, hash, len);

    if let Ok(cache) = TOKEN_CACHE.read() {
        if let Some(&pair) = cache.get(&key) {
            return pair;
        }
    }

    let (actual_repo, raw) = TOKENIZER.count_with_repo(content);
    let calibrated = apply_code_calibration(raw, content);
    let pair = (raw, calibrated);

    if let Ok(mut cache) = TOKEN_CACHE.write() {
        if cache.len() >= MAX_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert((actual_repo, hash, len), pair);
    }
    pair
}

/// Estimate uncalibrated raw BPE tokens for a string without the `1.10x`
/// code-calibration safety multiplier (used before `ContextOverflow` checks).
#[inline]
pub fn estimate_raw_content_tokens(content: &str) -> usize {
    cached_raw_and_calibrated_tokens(content).0
}

/// Estimate uncalibrated raw BPE tokens for a single message.
pub fn estimate_raw_message_tokens(msg: &crate::api::types::Message) -> usize {
    let mut total = estimate_raw_content_tokens(&msg.content.text_all())
        + 4
        + msg.content.image_count() * DEFAULT_IMAGE_TOKEN_ESTIMATE;
    if let Some(ref reasoning) = msg.reasoning_content {
        total += estimate_raw_content_tokens(reasoning);
    }
    if let Some(ref name) = msg.name {
        total += estimate_raw_content_tokens(name);
    }
    if let Some(ref tool_call_id) = msg.tool_call_id {
        total += estimate_raw_content_tokens(tool_call_id);
    }
    if let Some(ref tool_calls) = msg.tool_calls {
        for call in tool_calls {
            total += 10;
            total += estimate_raw_content_tokens(&call.id);
            total += estimate_raw_content_tokens(&call.function.name);
            total += estimate_raw_content_tokens(&call.function.arguments);
        }
    }
    total
}

/// Estimate uncalibrated raw BPE tokens across a message slice.
pub fn estimate_raw_messages_tokens(messages: &[crate::api::types::Message]) -> usize {
    messages.iter().map(estimate_raw_message_tokens).sum()
}

/// Estimate uncalibrated raw BPE tokens across tool definitions.
pub fn estimate_raw_tool_definitions_tokens(tools: &[crate::api::types::ToolDefinition]) -> usize {
    use std::sync::Mutex;

    type RawToolTokenCacheEntry = (String, String, String, usize);
    static RAW_TOOL_TOKEN_CACHE: Lazy<
        Mutex<HashMap<(Option<&'static str>, u64), RawToolTokenCacheEntry>>,
    > = Lazy::new(|| Mutex::new(HashMap::new()));

    let repo = current_desired_repo();
    let mut total = 0;
    for tool in tools {
        let schema_str = serde_json::to_string(&tool.function.parameters).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        tool.function.name.hash(&mut hasher);
        tool.function.description.hash(&mut hasher);
        schema_str.hash(&mut hasher);
        let key = (repo, hasher.finish());

        if let Ok(cache) = RAW_TOOL_TOKEN_CACHE.lock() {
            if let Some((n, d, s, cached)) = cache.get(&key) {
                if n == &tool.function.name && d == &tool.function.description && s == &schema_str {
                    total += *cached;
                    continue;
                }
            }
        }

        let one = 10
            + estimate_raw_content_tokens(&tool.function.name).max(1)
            + estimate_raw_content_tokens(&tool.function.description).max(1)
            + estimate_raw_content_tokens(&schema_str).max(1);
        if let Ok(mut cache) = RAW_TOOL_TOKEN_CACHE.lock() {
            if cache.len() >= 1024 {
                cache.clear();
            }
            cache.insert(
                key,
                (
                    tool.function.name.clone(),
                    tool.function.description.clone(),
                    schema_str,
                    one,
                ),
            );
        }
        total += one;
    }
    total
}

/// Estimate tokens for raw content.
///
/// Results are cached by content hash and byte length to avoid redundant tokenization.
/// Code-shaped content is calibrated up by `CODE_CALIBRATION_FACTOR`
/// (measured 2026-09-21: the generic tokenizers ran ~9% low on code, so a
/// 350k context cap admitted ~385k actual server tokens).
#[inline]
pub fn estimate_content_tokens(content: &str) -> usize {
    cached_raw_and_calibrated_tokens(content).1
}

/// Compute a fast 64-bit hash of the content string for cache keying.
fn hash_content(content: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

fn heuristic_estimate(content: &str) -> usize {
    // Heuristic fallback that remains biased toward overestimation for safety.
    let factor = if content.contains('{') || content.contains(';') {
        3
    } else {
        4
    };
    (content.len() / factor).max(1)
}

#[cfg(test)]
#[path = "../tests/unit/token_count/token_count_test.rs"]
mod tests;
