use super::*;

#[test]
fn test_estimate_content_tokens_non_zero() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let tokens = estimate_content_tokens("hello world");
    assert!(tokens > 0);
}

#[test]
fn test_estimate_tokens_with_overhead() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let tokens = estimate_tokens_with_overhead("hello", 10);
    assert!(tokens >= 11);
}

#[test]
fn test_estimate_content_tokens_code() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let tokens = estimate_content_tokens("fn main() { println!(\"hi\"); }");
    assert!(tokens > 0);
}

#[test]
fn test_cache_returns_consistent_results() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let content = "The quick brown fox jumps over the lazy dog";
    let first = estimate_content_tokens(content);
    // Second call should hit the cache and return the same value.
    let second = estimate_content_tokens(content);
    assert_eq!(first, second);
}

// ── Code token-count calibration (2026-09-21 review, P2) ────────────────
//
// The generic tokenizer (cl100k / HF fallbacks) systematically UNDER-COUNTS
// code: measured on the production context path, a 350k context cap
// admitted ~385k actual server tokens (≈9-10% low), pushing prefill to
// ~51s against a 60s cliff. `estimate_content_tokens` now multiplies
// code-shaped content by the measured `CODE_CALIBRATION_FACTOR`. These
// tests pin the calibration: representative code corpora must no longer be
// systematically low, prose must be untouched, and the measured constant
// must not drift.

/// Representative code samples large enough to trigger calibration
/// (raw token count ≥ CODE_SHAPE_MIN_TOKENS). Each must be classified as
/// code-shaped.
fn code_corpus() -> Vec<&'static str> {
    let rust = "
pub fn merge_sort<T: Ord + Clone>(mut items: Vec<T>) -> Vec<T> {
    if items.len() <= 1 { return items; }
    let mid = items.len() / 2;
    let right = merge_sort(items.split_off(mid));
    let mut left = merge_sort(items);
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left[i] <= right[j] { out.push(left[i].clone()); i += 1; }
        else { out.push(right[j].clone()); j += 1; }
    }
    out.extend(left.drain(i..));
    out.extend(right.drain(j..));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_already_sorted() {
        assert_eq!(merge_sort(vec![1, 2, 3]), vec![1, 2, 3]);
    }
    #[test]
    fn sorts_reversed() {
        assert_eq!(merge_sort(vec![3, 2, 1]), vec![1, 2, 3]);
    }
}
";
    let python = "
import json
from collections import defaultdict


def build_index(documents):
    index = defaultdict(list)
    for doc_id, text in enumerate(documents):
        for token in text.lower().split():
            index[token].append(doc_id)
    return dict(index)


def search(index, query):
    results = set()
    for term in query.lower().split():
        if term in index:
            results.update(index[term])
    return sorted(results)


def main():
    docs = ['the quick brown fox', 'jumps over the lazy dog', 'the fox and the dog']
    idx = build_index(docs)
    found = search(idx, 'fox dog')
    for doc in found:
        print(doc)


if __name__ == '__main__':
    main()
";
    let typescript = "
interface Repository<T> {
    findById(id: string): Promise<T | null>;
    findAll(query?: Partial<T>): Promise<T[]>;
    save(entity: T): Promise<T>;
    delete(id: string): Promise<boolean>;
}

class InMemoryRepository<T> implements Repository<T> {
    private store = new Map<string, T>();
    async findById(id: string): Promise<T | null> {
        return this.store.get(id) ?? null;
    }
    async findAll(query?: Partial<T>): Promise<T[]> {
        if (!query) { return [...this.store.values()]; }
        return [...this.store.values()].filter((entry) =>
            Object.entries(query).every(([key, value]) => entry[key] === value)
        );
    }
    async save(entity: T): Promise<T> {
        const id = (entity as any).id ?? crypto.randomUUID();
        this.store.set(id, entity);
        return entity;
    }
    async delete(id: string): Promise<boolean> {
        return this.store.delete(id);
    }
}

export const getRepository = <T>(): Repository<T> => new InMemoryRepository<T>();
";
    let c = "
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct node {
    int value;
    struct node *next;
} node_t;

static node_t *head = NULL;

void push_front(int value) {
    node_t *n = malloc(sizeof(node_t));
    n->value = value;
    n->next = head;
    head = n;
}

int pop_front(void) {
    if (!head) { return -1; }
    node_t *old = head;
    int value = old->value;
    head = old->next;
    free(old);
    return value;
}

int contains(int value) {
    for (node_t *cur = head; cur; cur = cur->next) {
        if (cur->value == value) { return 1; }
    }
    return 0;
}

int main(void) {
    push_front(3);
    push_front(2);
    push_front(1);
    printf(\"%d %d %d\\n\", contains(1), contains(2), contains(9));
    return 0;
}
";
    let json = r#"{
  "service": "api-gateway",
  "listeners": [
    { "port": 8080, "protocol": "https", "tls": { "enabled": true, "min_version": "1.2" } },
    { "port": 8081, "protocol": "http", "tls": { "enabled": false } }
  ],
  "routing": [
    { "path": "/v1/users", "upstream": "users-svc", "methods": ["GET", "POST", "PUT"] },
    { "path": "/v1/orders", "upstream": "orders-svc", "methods": ["GET", "DELETE"] },
    { "path": "/v1/invoices", "upstream": "billing-svc", "methods": ["GET", "POST"] }
  ],
  "limits": {
    "requests_per_second": 1000,
    "body_max_bytes": 1048576,
    "timeout_ms": { "connect": 500, "read": 3000, "write": 3000 }
  }
}"#;
    vec![rust, python, typescript, c, json]
}

/// Representative PROSE samples: must NOT be classified code-shaped and
/// must pass through `apply_code_calibration` unchanged.
fn prose_corpus() -> Vec<String> {
    let article = "The gateway forwards requests to upstream services after authenticating \
        the caller. Retries are bounded and the circuit breaker opens after five consecutive \
        failures, giving the backend a chance to recover before the next attempt. Observability \
        stays unchanged: every hop emits a span so a slow read surfaces in the existing \
        dashboards without new instrumentation.";
    let prose = article.repeat(12); // large enough that raw count would clear the floor
    let chat = "Thanks for the detailed write-up. The tradeoff is clear now: we accept the \
        latency increase on cold starts and keep the simpler deployment model. I will \
        summarize the decision in the meeting notes and flag the follow-up items for next \
        week, then close the thread.";
    vec![prose, chat.to_string()]
}

#[test]
fn every_code_sample_is_classified_code_shaped() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    for sample in code_corpus() {
        let raw = TOKENIZER.count(sample);
        assert!(
            raw >= CODE_SHAPE_MIN_TOKENS,
            "test corpus sample too small to exercise calibration: raw={raw} tokens"
        );
        assert!(
            is_code_shaped(sample),
            "representative code sample must be classified code-shaped"
        );
        let calibrated = apply_code_calibration(raw, sample);
        assert!(
            calibrated >= raw,
            "calibration must never shrink a code estimate"
        );
    }
}

#[test]
fn code_corpus_is_no_longer_systematically_low() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let samples = code_corpus();
    let raw_total: usize = samples.iter().map(|s| TOKENIZER.count(s)).sum();
    let calibrated_total: usize = samples
        .iter()
        .map(|s| apply_code_calibration(TOKENIZER.count(s), s))
        .sum();
    // The measured shortfall was ~9%; the calibration must lift the
    // aggregate by at least the measured amount (1.08 lower bound), or the
    // prefill-cliff regression is back.
    assert!(
        calibrated_total >= (raw_total as f32 * 1.08) as usize,
        "code corpus estimate still systematically low: raw={raw_total}, calibrated={calibrated_total}"
    );
    assert!(
        calibrated_total <= (raw_total as f32 * 1.15).ceil() as usize,
        "calibration overshoots the measured shortfall: raw={raw_total}, calibrated={calibrated_total}"
    );
}

#[test]
fn prose_corpus_is_not_calibrated() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    for sample in prose_corpus() {
        let raw = TOKENIZER.count(&sample);
        assert!(
            !is_code_shaped(&sample),
            "prose must not be classified as code"
        );
        assert_eq!(
            apply_code_calibration(raw, &sample),
            raw,
            "prose token estimates must pass through unchanged"
        );
    }
}

#[test]
fn measured_calibration_factor_is_pinned() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    // The constant is the measured 385/350 ratio from the 2026-09-21
    // review. If it drifts outside a tight band the pin fails, forcing a
    // re-measurement rather than a silent budget change.
    assert!(
        (1.05..=1.15).contains(&CODE_CALIBRATION_FACTOR),
        "CODE_CALIBRATION_FACTOR drifted from the measured value: {CODE_CALIBRATION_FACTOR}"
    );
}

#[test]
fn test_hash_content_deterministic() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let a = hash_content("hello");
    let b = hash_content("hello");
    assert_eq!(a, b);

    let c = hash_content("world");
    assert_ne!(a, c);
}

#[test]
fn test_hf_tokenizer_repo_known_families() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    // Qwen models should map to a Qwen tokenizer repo
    assert!(hf_tokenizer_repo("Qwen/Qwen2.5-Coder-32B").is_some());
    assert!(hf_tokenizer_repo("qwen2.5-7b").is_some());

    // GLM models should map to a GLM tokenizer repo
    assert!(hf_tokenizer_repo("z-ai/glm-5.2").is_some());
    assert!(hf_tokenizer_repo("THUDM/glm-4-9b").is_some());

    // Other known families
    assert!(hf_tokenizer_repo("gpt-4o").is_some());
    assert!(hf_tokenizer_repo("llama-3-8b").is_some());
    assert!(hf_tokenizer_repo("mistral-7b").is_some());

    // Gemma and FunctionGemma / boot-assistant families
    assert_eq!(
        hf_tokenizer_repo("boot-assistant"),
        Some("unsloth/functiongemma-270m-it")
    );
    assert_eq!(
        hf_tokenizer_repo("functiongemma-270m-it-UD-Q6_K_XL.gguf"),
        Some("unsloth/functiongemma-270m-it")
    );
    assert_eq!(
        hf_tokenizer_repo("gemma-3-27b-it"),
        Some("unsloth/gemma-3-1b-it")
    );
}

#[test]
fn test_hf_tokenizer_repo_unknown_returns_none() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    // Unknown model families should return None so the caller
    // falls back to cl100k instead of hardcoding a tokenizer.
    assert!(hf_tokenizer_repo("some-random-model").is_none());
    assert!(hf_tokenizer_repo("").is_none());
}

#[test]
fn test_for_model_falls_back_gracefully() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    // Using a model name with no mapped HF repo should still produce
    // a working TokenizerState (cl100k or heuristic) — never panic.
    let state = TokenizerState::for_model(Some("unknown-model-xyz"));
    let count = state.count("fn main() { println!(\"hello\"); }");
    assert!(
        count > 0,
        "fallback tokenizer must produce a positive count"
    );
}

#[test]
fn test_for_model_none_falls_back_gracefully() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    // No model at all should still work — cl100k or heuristic.
    let state = TokenizerState::for_model(None);
    let count = state.count("hello world");
    assert!(count > 0);
}

#[test]
fn test_configured_model_slot_used_when_env_absent() {
    // The CLI registers the loaded config's model here instead of the
    // tokenizer reloading the config itself (P2-11).
    let _model_guard = ConfiguredModelGuard::hold();
    let _guard = crate::test_support::EnvGuard::clear_selfware_env();
    set_configured_model("slot-model");
    assert_eq!(configured_model_name().as_deref(), Some("slot-model"));
}

#[test]
fn test_configured_model_slot_beats_env_var_with_unset_env_fallback() {
    // MD #13: Config::load already applies `SELFWARE_MODEL`, and CLI `--model`
    // then overrides it via `set_configured_model`. Therefore `CONFIGURED_MODEL`
    // must take precedence over `SELFWARE_MODEL`, while `SELFWARE_MODEL` serves
    // as the fallback before any model has been registered.
    let _model_guard = ConfiguredModelGuard::hold();
    let _guard = crate::test_support::EnvGuard::clear_selfware_env();
    if let Ok(mut slot) = CONFIGURED_MODEL.write() {
        *slot = None;
    }
    std::env::set_var("SELFWARE_MODEL", "env-model");
    assert_eq!(configured_model_name().as_deref(), Some("env-model"));

    set_configured_model("cli-override-model");
    assert_eq!(
        configured_model_name().as_deref(),
        Some("cli-override-model")
    );
}

// ---- Ported from tests/unit/tokens (wave-3 D1): estimate_messages_tokens ----

#[test]
fn test_estimate_messages_tokens_simple() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    use crate::api::types::Message;

    let messages = vec![
        Message::system("You are a helpful assistant"),
        Message::user("Hello, how are you?"),
        Message::assistant("I'm doing well, thank you!"),
    ];

    let estimate = estimate_messages_tokens(&messages);
    // At least 4 tokens overhead per message (3 messages) + content
    assert!(estimate > 12);
}

#[test]
fn test_estimate_messages_tokens_with_tool_calls() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    use crate::api::types::{Message, ToolCall, ToolFunction};

    let mut msg = Message::assistant("Let me read that file for you.");
    msg.tool_calls = Some(vec![ToolCall {
        id: "call_1".to_string(),
        call_type: "function".to_string(),
        function: ToolFunction {
            name: "file_read".to_string(),
            arguments: r#"{"path": "test.txt"}"#.to_string(),
        },
    }]);

    let messages = vec![msg];
    let estimate = estimate_messages_tokens(&messages);

    // Should include tool call overhead
    assert!(estimate > 20);
}

#[test]
fn test_estimate_messages_tokens_empty() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    let messages: Vec<crate::api::types::Message> = vec![];
    let estimate = estimate_messages_tokens(&messages);
    assert_eq!(estimate, 0);
}

#[test]
fn test_estimate_messages_tokens_counts_reasoning_content() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    use crate::api::types::Message;

    let mut msg_with_reasoning = Message::assistant("Final answer text.");
    let reasoning_text =
        "This is extensive internal chain-of-thought reasoning that takes up tokens.";
    msg_with_reasoning.reasoning_content = Some(reasoning_text.to_string());

    let msg_without_reasoning = Message::assistant("Final answer text.");

    let tokens_with = estimate_messages_tokens(&[msg_with_reasoning]);
    let tokens_without = estimate_messages_tokens(&[msg_without_reasoning]);

    let expected_diff = estimate_tokens(reasoning_text);
    assert!(
        expected_diff > 0,
        "reasoning text must have non-zero token estimate"
    );
    assert_eq!(
        tokens_with - tokens_without,
        expected_diff,
        "estimate_messages_tokens must count reasoning_content when present"
    );
}

#[test]
fn test_estimate_messages_tokens_counts_sender_name() {
    let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
    use crate::api::types::Message;

    let mut named = Message::user("context payload");
    named.name = Some("selfware_ctx_0123456789abcdef".to_string());
    named.reasoning_content = Some("retained reasoning".to_string());
    let unnamed = Message::user("context payload");

    assert_eq!(
        estimate_messages_tokens(std::slice::from_ref(&named))
            - estimate_messages_tokens(&[unnamed]),
        estimate_tokens("selfware_ctx_0123456789abcdef") + estimate_tokens("retained reasoning")
    );
    assert_eq!(
        crate::agent::context::estimate_message_tokens(&named),
        estimate_messages_tokens(std::slice::from_ref(&named)),
        "single-message and conversation estimators must count the same serialized fields"
    );
}

#[test]
fn set_configured_model_updates_active_tokenizer_after_first_use() {
    let _model_guard = ConfiguredModelGuard::hold();
    let _guard = crate::test_support::EnvGuard::clear_selfware_env();

    // Force initial tokenizer use with an unknown model (no HF repo match).
    set_configured_model("some-random-model");
    let _ = estimate_content_tokens("initial token count call");
    assert_eq!(TOKENIZER.active_repo(), None);

    // Switching to a Qwen model after first use must update the active repo.
    set_configured_model("qwen3.5-27b");
    assert_eq!(TOKENIZER.active_repo(), hf_tokenizer_repo("qwen3.5-27b"));
    assert!(TOKENIZER.active_repo().is_some());
    // Restore default mock model before releasing `EnvGuard` so parallel unit
    // tests continue using the baseline fallback tokenizer.
    set_configured_model("mock-model");
}

#[test]
fn cache_keys_by_actual_backend_clears_on_switch_and_retries_failed_hf_load() {
    use tokenizers::models::wordlevel::WordLevel;
    use tokenizers::pre_tokenizers::whitespace::Whitespace;

    struct ResetIsolatedGuard;
    impl Drop for ResetIsolatedGuard {
        fn drop(&mut self) {
            TEST_ISOLATED_CTX.with(|cell| *cell.borrow_mut() = None);
        }
    }
    let _reset = ResetIsolatedGuard;

    let word_level: WordLevel = serde_json::from_str(
        r#"{"type":"WordLevel","vocab":{"<unk>":0,"alpha":1,"beta":2,"gamma":3},"unk_token":"<unk>"}"#,
    )
    .expect("deserialize synthetic WordLevel model");
    let mut synthetic_tok = Tokenizer::new(word_level);
    synthetic_tok.with_pre_tokenizer(Some(Whitespace));
    let tok_json = synthetic_tok
        .to_string(false)
        .expect("serialize synthetic tokenizer");

    // 1. Simulate transient HF load failure for `boot-assistant` (`unsloth/functiongemma-270m-it`):
    //    fallback counts MUST be keyed under `Cl100k` (never `Hf("unsloth/functiongemma-270m-it")`)!
    let should_fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let should_fail_flag = std::sync::Arc::clone(&should_fail);
    let json_copy = tok_json.clone();
    let loader: TestHfLoaderFn = std::sync::Arc::new(move |_repo| {
        if should_fail_flag.load(std::sync::atomic::Ordering::SeqCst) {
            Err("simulated transient offline failure".to_string())
        } else {
            std::str::FromStr::from_str(&json_copy).map_err(|e: tokenizers::Error| e.to_string())
        }
    });
    let isolated_tokenizer = std::sync::Arc::new(ActiveTokenizer {
        state: RwLock::new(ActiveTokenizerSlot {
            desired_repo: None,
            state: std::sync::Arc::new(TokenizerState::for_model(Some("mock-model"))),
            last_failed_at: None,
        }),
    });
    TEST_ISOLATED_CTX.with(|cell| {
        *cell.borrow_mut() = Some(IsolatedTestTokenizerCtx {
            model: Some("mock-model".to_string()),
            hf_loader: Some(loader),
            tokenizer: std::sync::Arc::clone(&isolated_tokenizer),
            token_cache: HashMap::new(),
        });
    });

    set_configured_model("boot-assistant");
    let probe_text = "alpha beta gamma";
    let fallback_count = estimate_content_tokens(probe_text);
    assert!(fallback_count > 0);
    assert_eq!(
        isolated_tokenizer.active_backend_key(),
        TokenizerBackendKey::Cl100k,
        "failed HF load must report actual Cl100k fallback backend"
    );
    let probe_hash = hash_content(probe_text);
    TEST_ISOLATED_CTX.with(|cell| {
        let borrow = cell.borrow();
        let cache = &borrow.as_ref().unwrap().token_cache;
        assert!(
            !cache.contains_key(&(
                TokenizerBackendKey::Hf("unsloth/functiongemma-270m-it"),
                probe_hash,
                probe_text.len()
            )),
            "failed HF load must never populate cache under the HF repo key"
        );
        assert!(cache.contains_key(&(TokenizerBackendKey::Cl100k, probe_hash, probe_text.len())));
    });

    // 2. Transient failure resolves: next call retries HF load, switches backend to `Hf`,
    //    and clears stale fallback caches!
    should_fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let recovered_count = estimate_content_tokens(probe_text);
    assert_eq!(recovered_count, 3);
    assert_eq!(
        isolated_tokenizer.active_backend_key(),
        TokenizerBackendKey::Hf("unsloth/functiongemma-270m-it")
    );
    TEST_ISOLATED_CTX.with(|cell| {
        let borrow = cell.borrow();
        let cache = &borrow.as_ref().unwrap().token_cache;
        assert!(
            !cache.contains_key(&(TokenizerBackendKey::Cl100k, probe_hash, probe_text.len())),
            "backend switch must clear prior Cl100k cache entries"
        );
        assert_eq!(
            cache.get(&(
                TokenizerBackendKey::Hf("unsloth/functiongemma-270m-it"),
                probe_hash,
                probe_text.len()
            )),
            Some(&(3, 3, false))
        );
    });
}

fn test_png_data_url(width: u32, height: u32) -> String {
    use base64::Engine as _;
    let mut bytes = Vec::with_capacity(24);
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[test]
fn image_sniffer_parses_png_gif_webp_jpeg_and_scales_vision_tiles() {
    use base64::Engine as _;
    let b64 = |bytes: &[u8], mime: &str| {
        format!(
            "data:image/{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    };

    // PNG IHDR dimensions & vision tile token scaling
    assert_eq!(
        measure_image_url_tokens(&test_png_data_url(512, 512)),
        Some(255)
    );
    assert_eq!(
        measure_image_url_tokens(&test_png_data_url(1024, 1024)),
        Some(765)
    );
    assert_eq!(
        measure_image_url_tokens(&test_png_data_url(2048, 1024)),
        Some(1105)
    );
    assert_eq!(
        measure_image_url_tokens(&test_png_data_url(2048, 768)),
        Some(1445)
    );
    assert_eq!(measure_image_url_tokens(&test_png_data_url(0, 512)), None);

    // GIF89a
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&640u16.to_le_bytes());
    gif.extend_from_slice(&480u16.to_le_bytes());
    assert_eq!(
        sniff_data_image_dimensions(&b64(&gif, "gif")),
        Some((640, 480))
    );

    // WebP VP8, VP8L, VP8X
    let mut vp8 = b"RIFF\x24\x00\x00\x00WEBPVP8 \x18\x00\x00\x00\x00\x00\x00\x9d\x01\x2a".to_vec();
    vp8.extend_from_slice(&800u16.to_le_bytes());
    vp8.extend_from_slice(&600u16.to_le_bytes());
    assert_eq!(
        sniff_data_image_dimensions(&b64(&vp8, "webp")),
        Some((800, 600))
    );

    let mut vp8l = b"RIFF\x14\x00\x00\x00WEBPVP8L\x08\x00\x00\x00\x2f".to_vec();
    let bits: u32 = (1024 - 1) | ((768 - 1) << 14);
    vp8l.extend_from_slice(&bits.to_le_bytes());
    assert_eq!(
        sniff_data_image_dimensions(&b64(&vp8l, "webp")),
        Some((1024, 768))
    );

    let mut vp8x = b"RIFF\x1e\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00".to_vec();
    let (w_m1, h_m1) = (1920u32 - 1, 1080u32 - 1);
    vp8x.extend_from_slice(&[w_m1 as u8, (w_m1 >> 8) as u8, (w_m1 >> 16) as u8]);
    vp8x.extend_from_slice(&[h_m1 as u8, (h_m1 >> 8) as u8, (h_m1 >> 16) as u8]);
    assert_eq!(
        sniff_data_image_dimensions(&b64(&vp8x, "webp")),
        Some((1920, 1080))
    );

    // JPEG with >4 KiB APP1/EXIF segment before SOF2
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    let exif_len: u16 = 5000;
    jpeg.extend_from_slice(&exif_len.to_be_bytes());
    jpeg.resize(jpeg.len() + usize::from(exif_len) - 2, 0xAA);
    jpeg.extend_from_slice(&[0xFF, 0xC2, 0x00, 0x0B, 0x08]);
    jpeg.extend_from_slice(&1080u16.to_be_bytes());
    jpeg.extend_from_slice(&1920u16.to_be_bytes());
    jpeg.extend_from_slice(&[0x03, 0x01, 0x11, 0x00]);
    assert_eq!(
        sniff_data_image_dimensions(&b64(&jpeg, "jpeg")),
        Some((1920, 1080))
    );
}

#[test]
fn hf_encode_failure_falls_back_to_cl100k_and_context_fit_fails_closed_on_unmeasured() {
    use crate::api::types::{ContentBlock, ImageUrl, Message, MessageContent};

    // 1. HF encode Err falls through to cl100k_base before chars/N heuristic.
    let prose = "The quick brown fox jumps over the lazy dog again and again in plain English.";
    let bpe_expected = cl100k_fallback()
        .expect("cl100k")
        .encode_with_special_tokens(prose)
        .len();
    assert_ne!(bpe_expected, heuristic_estimate(prose));
    let (count, used_heur) = encode_hf_with_cl100k_fallback(|_| Err(()), prose);
    assert_eq!(count, bpe_expected);
    assert!(
        !used_heur,
        "HF encode failure must use cl100k, not heuristic"
    );

    // 2. Unmeasured image (remote URL or dimensionless stub) fails closed on both fit gates.
    {
        let _tok = IsolatedTokenizerGuard::isolate_for_test(None);
        let remote_img = Message::user_multimodal(MessageContent::Blocks(vec![
            ContentBlock::Text {
                text: "check diagram".to_string(),
            },
            ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: "https://example.com/diagram.png".to_string(),
                    detail: None,
                    measured_tokens: None,
                },
            },
        ]));
        let fit = measure_messages_tokens_for_fit(std::slice::from_ref(&remote_img));
        assert_eq!(fit.unmeasured_images, 1);
        assert!(!fit.used_heuristic_fallback);
        assert!(!fit.is_measured_for_fit());
        assert!(crate::agent::Agent::fit_request_to_context_budget(
            vec![remote_img.clone()],
            32_768,
            None,
            &crate::agent::context::PathKeys::default(),
        )
        .is_err());
        let (raw_fit, cal_fit) =
            measure_raw_and_calibrated_input_tokens_for_fit(&[remote_img], None);
        assert!(crate::api::client::resolve_output_token_budget_for_fit(
            1024, raw_fit, cal_fit, 32_768, 512, "test",
        )
        .is_err());

        // 2b. Valid 2048x1024 PNG data-URL WITHOUT `measured_tokens` (tile formula only)
        // still fails closed on BOTH fit gates while preserving display estimate.
        let formula_only_img = Message::user_multimodal(MessageContent::Blocks(vec![
            ContentBlock::Text {
                text: "check diagram".to_string(),
            },
            ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: test_png_data_url(2048, 1024),
                    detail: None,
                    measured_tokens: None,
                },
            },
        ]));
        let formula_fit = measure_messages_tokens_for_fit(std::slice::from_ref(&formula_only_img));
        assert_eq!(formula_fit.unmeasured_images, 1);
        assert!(!formula_fit.is_measured_for_fit());
        assert!(estimate_message_tokens(&formula_only_img) > 1105);
        assert!(crate::agent::Agent::fit_request_to_context_budget(
            vec![formula_only_img.clone()],
            32_768,
            None,
            &crate::agent::context::PathKeys::default(),
        )
        .is_err());
        let (formula_raw, formula_cal) =
            measure_raw_and_calibrated_input_tokens_for_fit(&[formula_only_img], None);
        assert!(crate::api::client::resolve_output_token_budget_for_fit(
            1024,
            formula_raw,
            formula_cal,
            32_768,
            512,
            "test",
        )
        .is_err());

        // 2c. Corrupt / 0x0 data:image/png WITH `measured_tokens: Some(512)` also fails closed.
        let zero_dim_img = Message::user_multimodal(MessageContent::Blocks(vec![
            ContentBlock::Text {
                text: "check diagram".to_string(),
            },
            ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: test_png_data_url(0, 512),
                    detail: None,
                    measured_tokens: Some(512),
                },
            },
        ]));
        let zero_dim_fit = measure_messages_tokens_for_fit(std::slice::from_ref(&zero_dim_img));
        assert_eq!(zero_dim_fit.unmeasured_images, 1);
        assert!(!zero_dim_fit.is_measured_for_fit());
        assert!(crate::agent::Agent::fit_request_to_context_budget(
            vec![zero_dim_img.clone()],
            32_768,
            None,
            &crate::agent::context::PathKeys::default(),
        )
        .is_err());
        let (zero_raw, zero_cal) =
            measure_raw_and_calibrated_input_tokens_for_fit(&[zero_dim_img], None);
        assert!(crate::api::client::resolve_output_token_budget_for_fit(
            1024, zero_raw, zero_cal, 32_768, 512, "test",
        )
        .is_err());

        // 2d. Valid 2048x1024 PNG data-URL WITH `measured_tokens: Some(1400)` succeeds on both fit gates.
        let valid_img = Message::user_multimodal(MessageContent::Blocks(vec![
            ContentBlock::Text {
                text: "check diagram".to_string(),
            },
            ContentBlock::ImageUrl {
                image_url: ImageUrl {
                    url: test_png_data_url(2048, 1024),
                    detail: None,
                    measured_tokens: Some(1400),
                },
            },
        ]));
        let ok_fit = measure_messages_tokens_for_fit(std::slice::from_ref(&valid_img));
        assert_eq!(ok_fit.unmeasured_images, 0);
        assert!(ok_fit.is_measured_for_fit());
        assert!(ok_fit.tokens > 1400);
        assert!(crate::agent::Agent::fit_request_to_context_budget(
            vec![valid_img.clone()],
            32_768,
            None,
            &crate::agent::context::PathKeys::default(),
        )
        .is_ok());
        let (ok_raw, ok_cal) = measure_raw_and_calibrated_input_tokens_for_fit(&[valid_img], None);
        assert!(crate::api::client::resolve_output_token_budget_for_fit(
            1024, ok_raw, ok_cal, 32_768, 512, "test",
        )
        .is_ok());
    }

    // 3. Heuristic chars/N fallback fails closed on both fit gates.
    {
        let _heur = IsolatedTokenizerGuard::isolate_heuristic_for_test();
        let msg = Message::user("plain prose message under chars/4 fallback");
        let fit = measure_messages_tokens_for_fit(std::slice::from_ref(&msg));
        assert!(fit.used_heuristic_fallback);
        assert!(!fit.is_measured_for_fit());
        assert!(crate::agent::Agent::fit_request_to_context_budget(
            vec![msg.clone()],
            32_768,
            None,
            &crate::agent::context::PathKeys::default(),
        )
        .is_err());
        let (raw_fit, cal_fit) = measure_raw_and_calibrated_input_tokens_for_fit(&[msg], None);
        assert!(crate::api::client::resolve_output_token_budget_for_fit(
            1024, raw_fit, cal_fit, 32_768, 512, "test",
        )
        .is_err());
    }
}
