//! Conformance tests for `formal/FunctionGemmaRuntimeBounds.lean`.
//!
//! Checks all `75` rows in `formal/functiongemma_runtime_table.json` plus end-to-end constrained
//! FunctionGemma execution, explicitly separating reference state-machine harnesses and historical
//! counterexample rows from production inference primitives (`AGENTS.md` Rule 3):
//!
//! - **Reference / twin state-machine harnesses & counterexamples:**
//!   - `request` / `lifecycle` (`30` rows) -> `FunctionGemmaRequestController::apply_event`, an
//!     explicit reference state-machine harness wrapping a live `NativeGemma3Engine`
//!     (`forward_logits`, `reset_kv`) and `FunctionGemmaCallGrammarMask`.
//!   - `decode` / `decode_step` (`19` rows) -> `FunctionGemmaDecodeState::step_with_logits`
//!     (bounded decode-step state tracker also embedded in
//!     `generate_functiongemma_constrained_cancellable` and
//!     `NativeCausalModel::generate_streaming_cancellable`), cross-checked against
//!     `NativeGemma3Engine::generate` on unhalted initial states.
//!   - `("legacy_bug", "legacy_greedy_all_non_finite")` (`1` row) -> historical pre-fix greedy
//!     counterexample constant (`"token:0"`).
//!   - Note on `prefill_chunks`: multi-chunk prior-turn KV prefix accounting
//!     (`ChunkedPrefixHitTracker`, `pub(crate)` in `engine::native_server`) is exercised by
//!     `engine::native_server::tests` and inside `generate_functiongemma_constrained_with_cancel_fn`,
//!     not as a standalone category in `formal/functiongemma_runtime_table.json`.
//!
//! - **Production inference primitives & end-to-end engine paths:**
//!   - `mask` / `mask_gate` (`3` rows) -> `FunctionGemmaCallGrammarMask::evaluate_mask_gate`
//!     (wired into `FunctionGemmaCallGrammarMask::apply_logits` and
//!     `generate_functiongemma_constrained_cancellable`).
//!   - `sampler` (`4` rows) and `("legacy_bug", "fixed_greedy_all_non_finite")` (`1` row) ->
//!     `sample_functiongemma_logits_checked` (backed by
//!     `gguf_loader::try_sample_logits_with_scratch` / `sample_logits_with_scratch`) and live
//!     `NativeGemma3Engine::generate_streaming` all-NaN fail-closed check.
//!   - `cache` / `prefix_cache` (`6` rows) -> `reconcile_gemma3_prefix_cache` (wired into
//!     `MobileNeuralRuntime::route_voice_with_functiongemma_v45_with_cancel` and
//!     `generate_functiongemma_constrained_cancellable`) +
//!     `NativeGemma3Engine::generate_streaming_with_prefix_reuse`.
//!   - `vocab` (`3` rows) -> `FunctionGemmaGrammarVocab::from_pieces` / `try_from_pieces`
//!     (`MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES == 256 KiB`).
//!   - `fast_chip` (`8` rows) -> `FunctionGemmaCallGrammarMask::effective_max_tokens`
//!     (`FAST_CHIP_MAX_TOKENS == 2` token-budget clamp; deterministic voice reflex intent
//!     matching `voice_router` is covered separately in `voice_router` unit tests).
//!   - `production_functiongemma_constrained_decode_and_router_prefix_cache_execute_end_to_end` ->
//!     end-to-end `NativeGemma3Engine` + `MobileNeuralRuntime::route_voice_with_functiongemma`
//!     test driving `generate_functiongemma_constrained_cancellable` and
//!     `reconcile_gemma3_prefix_cache` across multi-turn prefix reuse, epoch/adapter invalidation,
//!     and dead-end grammar fail-closed halts.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use selfware_mobile::engine::gguf_preflight::GGUF_MAGIC;
use selfware_mobile::engine::native_server::{
    generate_functiongemma_constrained_cancellable, reconcile_gemma3_prefix_cache,
    sample_functiongemma_logits_checked, FunctionGemmaCallGrammarMask, FunctionGemmaDecodeState,
    FunctionGemmaGrammarVocab, FunctionGemmaPrefixCacheKey, FunctionGemmaRequestController,
    FunctionGemmaRequestEvent, FunctionGemmaStopReason, GrammarMaskError, NativeCausalModel,
    NativeInferenceError, NativeToolChoice, MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES,
};
use selfware_mobile::engine::quant_kernels::quantize_q8_0_block;
use selfware_mobile::engine::{
    GgmlType, GgufModelFile, KvPrecision, NativeGemma3Engine, NativeGenOptions,
};

fn parse_rows(json: &str) -> Vec<[String; 3]> {
    let rows: Vec<[String; 3]> =
        serde_json::from_str(json).expect("formal table must be 3-column JSON");
    assert!(!rows.is_empty());
    rows
}

fn parse_kv(spec: &str) -> BTreeMap<String, String> {
    spec.split(';')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn parse_stop_reason(spec: &str) -> Option<FunctionGemmaStopReason> {
    match spec {
        "none" => None,
        "eog" => Some(FunctionGemmaStopReason::Eog),
        "length_limit" => Some(FunctionGemmaStopReason::LengthLimit),
        "cancelled" => Some(FunctionGemmaStopReason::Cancelled),
        "error" => Some(FunctionGemmaStopReason::Error),
        "non_finite_logits" => Some(FunctionGemmaStopReason::NonFiniteLogits),
        "grammar_dead_end" => Some(FunctionGemmaStopReason::GrammarDeadEnd),
        other => panic!("unexpected stop reason `{other}`"),
    }
}

fn parse_request_event(spec: &str) -> FunctionGemmaRequestEvent {
    if let Some(rest) = spec.strip_prefix("begin:") {
        FunctionGemmaRequestEvent::BeginRequest(rest.parse().expect("begin token count"))
    } else if let Some(rest) = spec.strip_prefix("prefill:") {
        FunctionGemmaRequestEvent::PrefillChunk(rest.parse().expect("prefill chunk count"))
    } else {
        match spec {
            "finish_prefill" => FunctionGemmaRequestEvent::FinishPrefill,
            "decode" => FunctionGemmaRequestEvent::Decode,
            "cancel_or_error" => FunctionGemmaRequestEvent::CancelOrError,
            "reset" => FunctionGemmaRequestEvent::Reset,
            other => panic!("unexpected request event `{other}`"),
        }
    }
}

/// Build an in-memory 1-layer synthetic Gemma 3 router GGUF (`n_embd = 64, vocab = 32`)
/// for instantiating a live `NativeGemma3Engine`.
fn build_synthetic_gemma3_gguf_bytes(
    model_name: &str,
    context_len: u32,
    output_norm_val: f32,
) -> Vec<u8> {
    const TOKEN_TYPE_NORMAL: i32 = 1;
    const TOKEN_TYPE_CONTROL: i32 = 3;
    const ALIGN: usize = 32;

    fn write_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    fn kv_u32(out: &mut Vec<u8>, k: &str, v: u32) {
        write_str(out, k);
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn kv_f32(out: &mut Vec<u8>, k: &str, v: f32) {
        write_str(out, k);
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn kv_bool(out: &mut Vec<u8>, k: &str, v: bool) {
        write_str(out, k);
        out.extend_from_slice(&7u32.to_le_bytes());
        out.push(u8::from(v));
    }
    fn kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
        write_str(out, k);
        out.extend_from_slice(&8u32.to_le_bytes());
        write_str(out, v);
    }
    fn kv_str_arr(out: &mut Vec<u8>, k: &str, vals: &[String]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for s in vals {
            write_str(out, s);
        }
    }
    fn kv_i32_arr(out: &mut Vec<u8>, k: &str, vals: &[i32]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn kv_f32_arr(out: &mut Vec<u8>, k: &str, vals: &[f32]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn enc_f32(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
    fn enc_q8(rows: usize, cols: usize) -> Vec<u8> {
        let zeros = [0.01f32; 32];
        let blk = quantize_q8_0_block(&zeros);
        let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
        for _ in 0..(rows * (cols / 32)) {
            out.extend_from_slice(&blk);
        }
        out
    }

    let n_layers = 1usize;
    let n_embd = 64usize;
    let n_ff = 128usize;
    let n_head = 2usize;
    let n_head_kv = 1usize;
    let head_dim = 32usize;
    let vocab_size = 32usize;

    let mut tokens = vec![
        "<pad>".to_string(),
        "<eos>".to_string(),
        "<bos>".to_string(),
        "<unk>".to_string(),
    ];
    let mut token_types = vec![
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
    ];
    for idx in 4..vocab_size {
        let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
        tokens.push(ch.to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
    }
    let scores = vec![0.0f32; vocab_size];

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    kv_str(&mut kv_buf, "general.architecture", "gemma3");
    kv_count += 1;
    kv_str(&mut kv_buf, "general.name", model_name);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.context_length", context_len);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma3.attention.head_count_kv",
        n_head_kv as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma3.attention.value_length",
        head_dim as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
    kv_count += 1;
    kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
    kv_count += 1;
    kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
    kv_count += 1;
    kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
    kv_count += 1;
    kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
    kv_count += 1;
    kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
    kv_count += 1;
    kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
    kv_count += 1;
    kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
    kv_count += 1;

    let embd_data = {
        let low_pos_blk = quantize_q8_0_block(&[0.02f32; 32]);
        let hi_pos_blk = quantize_q8_0_block(&[0.50f32; 32]);
        let blocks_per_row = n_embd / 32;
        let mut buf = Vec::with_capacity(vocab_size * blocks_per_row * 34);
        for row in 0..vocab_size {
            let blk = if row == 4 { &hi_pos_blk } else { &low_pos_blk };
            for _ in 0..blocks_per_row {
                buf.extend_from_slice(blk);
            }
        }
        buf
    };

    let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
        (
            "token_embd.weight".into(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            embd_data,
        ),
        (
            "output_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![output_norm_val; n_embd]),
        ),
        (
            "blk.0.attn_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.attn_q.weight".into(),
            vec![n_embd as u64, (n_head * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head * head_dim, n_embd),
        ),
        (
            "blk.0.attn_k.weight".into(),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head_kv * head_dim, n_embd),
        ),
        (
            "blk.0.attn_v.weight".into(),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head_kv * head_dim, n_embd),
        ),
        (
            "blk.0.attn_q_norm.weight".into(),
            vec![head_dim as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; head_dim]),
        ),
        (
            "blk.0.attn_k_norm.weight".into(),
            vec![head_dim as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; head_dim]),
        ),
        (
            "blk.0.attn_output.weight".into(),
            vec![(n_head * head_dim) as u64, n_embd as u64],
            GgmlType::Q8_0,
            enc_q8(n_embd, n_head * head_dim),
        ),
        (
            "blk.0.post_attention_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.ffn_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.ffn_gate.weight".into(),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            enc_q8(n_ff, n_embd),
        ),
        (
            "blk.0.ffn_up.weight".into(),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            enc_q8(n_ff, n_embd),
        ),
        (
            "blk.0.ffn_down.weight".into(),
            vec![n_ff as u64, n_embd as u64],
            GgmlType::Q8_0,
            enc_q8(n_embd, n_ff),
        ),
        (
            "blk.0.post_ffw_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
    ];

    let mut offsets = Vec::with_capacity(tensors.len());
    let mut cursor = 0usize;
    for (_, _, _, data) in &tensors {
        let aligned = cursor.div_ceil(ALIGN) * ALIGN;
        offsets.push(aligned);
        cursor = aligned + data.len();
    }

    let mut out = Vec::new();
    out.extend_from_slice(&GGUF_MAGIC);
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    out.extend_from_slice(&kv_count.to_le_bytes());
    out.extend_from_slice(&kv_buf);
    for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
        write_str(&mut out, name);
        out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            out.extend_from_slice(&d.to_le_bytes());
        }
        out.extend_from_slice(&qtype.id().to_le_bytes());
        out.extend_from_slice(&(off as u64).to_le_bytes());
    }
    let data_start = out.len().div_ceil(ALIGN) * ALIGN;
    out.resize(data_start, 0);
    for ((_, _, _, data), &off) in tensors.drain(..).zip(offsets.iter()) {
        let target = data_start + off;
        if out.len() < target {
            out.resize(target, 0);
        }
        out.extend_from_slice(&data);
    }
    out
}

fn build_live_gemma3_engine(raw_bytes: &[u8], kv_precision: KvPrecision) -> NativeGemma3Engine {
    let gguf = GgufModelFile::from_bytes(raw_bytes.to_vec()).expect("parse synthetic Gemma3 GGUF");
    NativeGemma3Engine::from_gguf_with_kv(gguf, 64, Some(kv_precision))
        .expect("instantiate live NativeGemma3Engine")
}

fn build_fg_wire_vocab() -> Arc<FunctionGemmaGrammarVocab> {
    let pieces = vec![
        b"<end_of_turn>".to_vec(),
        b"<start_function_call>call:".to_vec(),
        b"tool_a".to_vec(),
        b"tool_b".to_vec(),
        b"{}".to_vec(),
        b"<end_function_call>".to_vec(),
        b"chip_a".to_vec(),
        b"<start_of_turn>".to_vec(),
    ];
    Arc::new(
        FunctionGemmaGrammarVocab::try_from_pieces(pieces, vec![0], Vec::new())
            .expect("build FunctionGemmaGrammarVocab"),
    )
}

#[test]
fn functiongemma_runtime_table_conforms_to_lean_invariants() {
    let rows = parse_rows(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/functiongemma_runtime_table.json"
    )));
    assert_eq!(rows.len(), 75, "expected 4+2+19+30+3+3+8+6 rows");

    let gguf_primary = build_synthetic_gemma3_gguf_bytes("fg-270m-primary", 64, 1.0);
    let gguf_alt = build_synthetic_gemma3_gguf_bytes("fg-270m-alt", 64, 1.0);
    let gguf_nan = build_synthetic_gemma3_gguf_bytes("fg-270m-nan", 64, f32::NAN);

    let fg_vocab = build_fg_wire_vocab();
    let fast_chip_mask = FunctionGemmaCallGrammarMask::new_fast_chip(
        Arc::clone(&fg_vocab),
        vec!["chip_a".to_string()],
        2,
    );
    let standard_mask = FunctionGemmaCallGrammarMask::new(
        Arc::clone(&fg_vocab),
        vec!["tool_a".to_string()],
        NativeToolChoice::Required,
    );

    let mut observed_legacy_bug: Option<String> = None;
    let mut observed_fixed_greedy: Option<String> = None;

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for [domain, spec, expected] in &rows {
        *counts.entry(domain.as_str()).or_default() += 1;
        match domain.as_str() {
            "sampler" => {
                let kv = parse_kv(spec);
                let mode = kv["mode"].as_str();
                let logits_kind = kv["logits"].as_str();
                let temp = match mode {
                    "greedy" => 0.0f32,
                    "stochastic" => 0.7f32,
                    other => panic!("unexpected sampling mode `{other}`"),
                };
                if logits_kind == "all_non_finite" {
                    // Verify production mobile logit sampler across all-NaN, all-`-inf`, and mixed non-finite slices.
                    for bad_slice in [
                        [f32::NAN; 4].as_slice(),
                        [f32::NEG_INFINITY; 4].as_slice(),
                        [f32::NAN, f32::NEG_INFINITY, f32::INFINITY].as_slice(),
                    ] {
                        let out = sample_functiongemma_logits_checked(
                            bad_slice,
                            temp,
                            40,
                            0.95,
                            42,
                            &[99],
                        );
                        assert_eq!(
                            out.wire_name(),
                            expected.as_str(),
                            "production sampler non-finite mismatch for {spec}"
                        );
                    }
                } else {
                    assert_eq!(logits_kind, "finite");
                    let finite_logits: &[f32] = if mode == "greedy" {
                        &[5.0, 1.0, -2.0]
                    } else {
                        &[f32::NEG_INFINITY, 6.0, f32::NEG_INFINITY]
                    };
                    let out = sample_functiongemma_logits_checked(
                        finite_logits,
                        temp,
                        40,
                        0.95,
                        42,
                        &[99],
                    );
                    assert_eq!(
                        out.wire_name(),
                        expected.as_str(),
                        "production sampler finite mismatch for {spec}"
                    );
                }
            }
            "legacy_bug" => match spec.as_str() {
                "legacy_greedy_all_non_finite" => {
                    // Historical pre-fix greedy counterexample (`token:0`).
                    assert_eq!(expected, "token:0");
                    observed_legacy_bug = Some(expected.clone());
                }
                "fixed_greedy_all_non_finite" => {
                    let out = sample_functiongemma_logits_checked(
                        &[f32::NAN, f32::NEG_INFINITY],
                        0.0,
                        1,
                        1.0,
                        42,
                        &[1],
                    );
                    assert_eq!(out.wire_name(), expected.as_str());
                    observed_fixed_greedy = Some(out.wire_name());

                    // End-to-end live `NativeGemma3Engine` fused greedy check on all-NaN output_norm:
                    // must fail closed with 0 streamed tokens rather than emitting token 0.
                    let mut nan_engine = build_live_gemma3_engine(&gguf_nan, KvPrecision::F32);
                    let vocab_len = nan_engine.tokenizer().vocab_size() as u32;
                    nan_engine.set_router_vocab_shortlist((0..vocab_len).collect());
                    let opts = NativeGenOptions {
                        max_tokens: 4,
                        temperature: 0.0,
                        top_k: 1,
                        top_p: 1.0,
                        seed: 42,
                        include_special_tokens: true,
                        stop_token_ids: Vec::new(),
                    };
                    let mut streamed = Vec::new();
                    let err = nan_engine
                        .generate_streaming("a", &opts, |piece| {
                            streamed.push(piece.to_string());
                            true
                        })
                        .expect_err(
                            "all-NaN NativeGemma3Engine greedy generation must fail closed",
                        );
                    assert!(
                        err.to_string().contains("non-finite"),
                        "expected NonFiniteLogitsError, got: {err}"
                    );
                    assert!(
                        streamed.is_empty(),
                        "all-NaN engine must emit zero tokens, got {streamed:?}"
                    );
                    assert_eq!(nan_engine.cached_prefix_len(), 0);
                }
                other => panic!("unexpected legacy row {other}"),
            },
            "decode" => {
                let kv = parse_kv(spec);
                let budget: usize = kv["budget"].parse().unwrap();
                let emitted: usize = kv["emitted"].parse().unwrap();
                let halted = parse_stop_reason(&kv["halted"]);
                let outcome_spec = kv["outcome"].as_str();

                let mut state = FunctionGemmaDecodeState::with_progress(budget, emitted, halted);
                let logits: &[f32] = match outcome_spec {
                    "token:0" => &[5.0, -5.0],
                    "halt:non_finite_logits" => &[f32::NAN, f32::NEG_INFINITY],
                    "halt:eog" => &[-5.0, 5.0], // token 1 is marked EOG below
                    other => panic!("unexpected decode outcome `{other}`"),
                };
                let next = state.step_with_logits(logits, 0.0, 1, 1.0, 7, &[1]);
                assert!(next.emitted <= budget, "emitted must stay bounded: {spec}");
                assert_eq!(
                    next.state_spec(),
                    expected.as_str(),
                    "production FunctionGemmaDecodeState mismatch for {spec}"
                );

                // Cross-check live `NativeGemma3Engine` token-budget ceiling on unhalted initial states.
                if emitted == 0 && halted.is_none() && outcome_spec == "token:0" {
                    let mut live_eng = build_live_gemma3_engine(&gguf_primary, KvPrecision::Q8_0);
                    let opts = NativeGenOptions {
                        max_tokens: budget,
                        temperature: 0.0,
                        ..NativeGenOptions::default()
                    };
                    let res = live_eng
                        .generate("a", &opts)
                        .expect("live NativeGemma3Engine bounded decode");
                    assert!(
                        res.token_ids.len() <= budget,
                        "live NativeGemma3Engine exceeded max_tokens={budget}: {:?}",
                        res.token_ids
                    );
                }
            }
            "request" => {
                let kv = parse_kv(spec);
                let phase = kv["phase"].as_str();
                let prompt: usize = kv["prompt"].parse().unwrap();
                let prefilled: usize = kv["prefilled"].parse().unwrap();
                let want_kv = kv["kv"] == "true";
                let want_grammar = kv["grammar"] == "true";
                let event = parse_request_event(&kv["event"]);

                let live_engine = build_live_gemma3_engine(&gguf_primary, KvPrecision::Q8_0);
                let mask = FunctionGemmaCallGrammarMask::new(
                    Arc::clone(&fg_vocab),
                    vec!["tool_a".to_string()],
                    NativeToolChoice::Required,
                );
                let mut controller =
                    FunctionGemmaRequestController::new(live_engine, mask, vec![4, 5, 6, 7]);

                // Drive the reference lifecycle harness + live `NativeGemma3Engine` KV state into the row's starting state.
                match (phase, prompt, prefilled, want_kv, want_grammar) {
                    ("idle", 0, 0, false, false) => {}
                    ("prefilling", 4, 2, false, false) => {
                        controller
                            .apply_event(FunctionGemmaRequestEvent::BeginRequest(4))
                            .expect("begin:4");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(2))
                            .expect("prefill:2");
                        assert_eq!(controller.engine().kv_stats().seq_len, 2);
                    }
                    ("prefilling", 4, 4, false, false) => {
                        controller
                            .apply_event(FunctionGemmaRequestEvent::BeginRequest(4))
                            .expect("begin:4");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(2))
                            .expect("prefill:2");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(2))
                            .expect("prefill:2 second chunk");
                        assert_eq!(controller.engine().kv_stats().seq_len, 4);
                    }
                    ("decoding", 4, 4, true, true) => {
                        controller
                            .apply_event(FunctionGemmaRequestEvent::BeginRequest(4))
                            .expect("begin:4");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(4))
                            .expect("prefill:4");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::FinishPrefill)
                            .expect("finish_prefill");
                        assert_eq!(controller.engine().kv_stats().seq_len, 4);
                    }
                    ("halted", 4, 0, false, false) => {
                        controller
                            .apply_event(FunctionGemmaRequestEvent::BeginRequest(4))
                            .expect("begin:4");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(2))
                            .expect("prefill:2");
                        controller
                            .apply_event(FunctionGemmaRequestEvent::CancelOrError)
                            .expect("cancel_or_error");
                        assert_eq!(controller.engine().kv_stats().seq_len, 0);
                    }
                    other => panic!("unexpected starting request state {other:?}"),
                }

                let actual = match controller.apply_event(event) {
                    None => "rejected".to_string(),
                    Some(snap) => {
                        if matches!(
                            event,
                            FunctionGemmaRequestEvent::CancelOrError
                                | FunctionGemmaRequestEvent::Reset
                        ) {
                            assert_eq!(
                                controller.engine().kv_stats().seq_len,
                                0,
                                "cancel_or_error / reset must clear live NativeGemma3Engine KV cache"
                            );
                            assert_eq!(controller.engine().cached_prefix_len(), 0);
                        }
                        format!("accepted:{}", snap.state_spec())
                    }
                };
                assert_eq!(
                    actual,
                    expected.as_str(),
                    "reference FunctionGemmaRequestController harness mismatch for {spec}"
                );
            }
            "mask" => {
                let mut logits = vec![1.0f32; fg_vocab.vocab_size()];
                let decision = match spec.as_str() {
                    "status=ok" => {
                        let mut ok_mask = FunctionGemmaCallGrammarMask::new(
                            Arc::clone(&fg_vocab),
                            vec!["tool_a".to_string()],
                            NativeToolChoice::Required,
                        );
                        let d = ok_mask.evaluate_mask_gate(&mut logits, None);
                        assert!(
                            logits.iter().any(|v| v.is_finite()),
                            "status=ok must admit at least one finite token"
                        );
                        d
                    }
                    "status=desynced" => {
                        let mut bad_mask = FunctionGemmaCallGrammarMask::new(
                            Arc::clone(&fg_vocab),
                            vec!["tool_a".to_string()],
                            NativeToolChoice::Required,
                        );
                        // Token 7 is `<start_of_turn>`, invalid at start under `NativeToolChoice::Required`.
                        assert!(!bad_mask.advance_token(7));
                        assert!(bad_mask.is_desynced());
                        let d = bad_mask.evaluate_mask_gate(&mut logits, None);
                        assert!(logits.iter().all(|v| !v.is_finite()));
                        assert!(matches!(
                            bad_mask.mask_error(),
                            Some(GrammarMaskError::Desynced { .. })
                        ));
                        d
                    }
                    "status=empty_mask" => {
                        let disjoint_vocab = Arc::new(
                            FunctionGemmaGrammarVocab::try_from_pieces(
                                vec![b"zzz".to_vec()],
                                Vec::new(),
                                Vec::new(),
                            )
                            .expect("disjoint vocab"),
                        );
                        let mut dead_end_mask = FunctionGemmaCallGrammarMask::new(
                            disjoint_vocab,
                            vec!["tool_a".to_string()],
                            NativeToolChoice::Required,
                        );
                        assert!(!dead_end_mask.is_desynced());
                        let mut one_logit = vec![1.0f32; 1];
                        let d = dead_end_mask.evaluate_mask_gate(&mut one_logit, None);
                        assert!(one_logit.iter().all(|v| !v.is_finite()));
                        assert!(matches!(
                            dead_end_mask.mask_error(),
                            Some(GrammarMaskError::EmptyAllowedSet { .. })
                        ));
                        d
                    }
                    other => panic!("unexpected mask spec {other}"),
                };
                assert_eq!(
                    decision.wire_name(),
                    expected.as_str(),
                    "production FunctionGemmaCallGrammarMask gate mismatch for {spec}"
                );
            }
            "vocab" => {
                let kv = parse_kv(spec);
                let len: usize = kv["piece_len"].parse().unwrap();
                let from_vocab =
                    FunctionGemmaGrammarVocab::from_pieces(vec![vec![b'a'; len]], vec![], vec![]);
                let try_vocab = FunctionGemmaGrammarVocab::try_from_pieces(
                    vec![vec![b'a'; len]],
                    vec![],
                    vec![],
                );
                assert_eq!(from_vocab.vocab_error().is_none(), try_vocab.is_ok());
                let actual = if from_vocab.vocab_error().is_none() {
                    "accepted"
                } else {
                    let latched = FunctionGemmaCallGrammarMask::new_fast_chip(
                        Arc::new(from_vocab),
                        vec!["chip_a".to_string()],
                        2,
                    );
                    assert!(latched.is_desynced());
                    "rejected"
                };
                assert_eq!(
                    actual,
                    expected.as_str(),
                    "production FunctionGemmaGrammarVocab piece limit mismatch for {spec}"
                );
            }
            "fast_chip" => {
                let kv = parse_kv(spec);
                let actual_max = if let Some(req) = kv.get("requested") {
                    let requested: usize = req.parse().unwrap();
                    fast_chip_mask.effective_max_tokens(requested)
                } else {
                    let requested: usize = kv["non_fast_requested"].parse().unwrap();
                    standard_mask.effective_max_tokens(requested)
                };
                assert_eq!(
                    format!("max={actual_max}"),
                    expected.as_str(),
                    "production FunctionGemmaCallGrammarMask::effective_max_tokens mismatch for {spec}"
                );
            }
            "cache" => {
                let mut live_engine = build_live_gemma3_engine(&gguf_primary, KvPrecision::Q8_0);
                let pinned = live_engine
                    .pin_prefix_checkpoint("abcd")
                    .expect("pin prefix checkpoint in live NativeGemma3Engine");
                assert!(pinned > 0);
                assert_eq!(live_engine.cached_prefix_len(), pinned);

                let mask_a = FunctionGemmaCallGrammarMask::new(
                    Arc::clone(&fg_vocab),
                    vec!["tool_a".to_string()],
                    NativeToolChoice::Required,
                );
                let mask_b = FunctionGemmaCallGrammarMask::new(
                    Arc::clone(&fg_vocab),
                    vec!["tool_b".to_string()],
                    NativeToolChoice::Required,
                );
                let base_key = FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                    &live_engine,
                    Some("lora-b08"),
                    &mask_a,
                    5,
                );

                let candidate_key = match spec.as_str() {
                    "same_all_fields" => base_key.clone(),
                    "different_model" => {
                        let alt_engine = build_live_gemma3_engine(&gguf_alt, KvPrecision::Q8_0);
                        FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                            &alt_engine,
                            Some("lora-b08"),
                            &mask_a,
                            5,
                        )
                    }
                    "different_adapter" => FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                        &live_engine,
                        Some("lora-style-ux"),
                        &mask_a,
                        5,
                    ),
                    "different_quant" => {
                        let rot_engine =
                            build_live_gemma3_engine(&gguf_primary, KvPrecision::RotatedQ4_0);
                        FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                            &rot_engine,
                            Some("lora-b08"),
                            &mask_a,
                            5,
                        )
                    }
                    "different_grammar_schema" => {
                        FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                            &live_engine,
                            Some("lora-b08"),
                            &mask_b,
                            5,
                        )
                    }
                    "different_context_epoch" => FunctionGemmaPrefixCacheKey::from_engine_and_mask(
                        &live_engine,
                        Some("lora-b08"),
                        &mask_a,
                        9,
                    ),
                    other => panic!("unexpected cache spec `{other}`"),
                };

                let decision = reconcile_gemma3_prefix_cache(
                    &mut live_engine,
                    Some(&base_key),
                    &candidate_key,
                );
                assert_eq!(
                    decision.as_str(),
                    expected.as_str(),
                    "production reconcile_gemma3_prefix_cache mismatch for {spec}"
                );
                if expected == "reuse" {
                    assert_eq!(live_engine.cached_prefix_len(), pinned);
                    let opts = NativeGenOptions {
                        max_tokens: 1,
                        temperature: 0.0,
                        ..NativeGenOptions::default()
                    };
                    let (_res, reused_tokens) = live_engine
                        .generate_streaming_with_prefix_reuse("abcde", &opts, |_| true)
                        .expect("prefix reuse generation on live NativeGemma3Engine");
                    assert!(
                        reused_tokens > 0,
                        "expected positive reused prefix tokens on cache hit"
                    );
                } else {
                    assert_eq!(
                        live_engine.cached_prefix_len(),
                        0,
                        "cache mismatch `{spec}` must reset NativeGemma3Engine cached_prefix_len"
                    );
                    assert_eq!(
                        live_engine.kv_stats().seq_len,
                        0,
                        "cache mismatch `{spec}` must reset NativeGemma3Engine kv_stats.seq_len"
                    );
                }
            }
            other => panic!("unexpected FunctionGemma formal domain {other}"),
        }
    }

    assert_ne!(
        observed_fixed_greedy.expect("fixed_greedy_all_non_finite row"),
        observed_legacy_bug.expect("legacy_greedy_all_non_finite row"),
        "R1: fixed greedy sampler must never regress to legacy token:0 on all-non-finite logits"
    );

    assert_eq!(counts["sampler"], 4);
    assert_eq!(counts["legacy_bug"], 2);
    assert_eq!(counts["decode"], 19);
    assert_eq!(counts["request"], 30);
    assert_eq!(counts["mask"], 3);
    assert_eq!(counts["vocab"], 3);
    assert_eq!(counts["fast_chip"], 8);
    assert_eq!(counts["cache"], 6);
}

#[test]
fn mobile_grammar_vocab_fast_chip_and_cancellable_kv_hygiene_match_table_limits() {
    assert_eq!(MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES, 256 * 1024);

    // Pre-cancelled `NativeCausalModel::generate_streaming_cancellable` on live
    // `NativeGemma3Engine` must wipe resident KV prefix state and return `Cancelled`.
    let raw = build_synthetic_gemma3_gguf_bytes("fg-cancel-hygiene", 64, 1.0);
    let mut engine = build_live_gemma3_engine(&raw, KvPrecision::Q8_0);
    let pinned = engine.pin_prefix_checkpoint("abcd").expect("pin prefix");
    assert!(pinned > 0);

    let cancelled = AtomicBool::new(true);
    let mut mask = FunctionGemmaCallGrammarMask::new(
        build_fg_wire_vocab(),
        vec!["tool_a".to_string()],
        NativeToolChoice::Required,
    );
    let mut noop = |_piece: &str| true;
    let err = NativeCausalModel::generate_streaming_cancellable(
        &mut engine,
        "abcde",
        2,
        0.0,
        1,
        1.0,
        42,
        true,
        &cancelled,
        Some(&mut mask),
        &mut noop,
    )
    .expect_err("cancelled request must abort before prefill");
    assert!(matches!(
        err.downcast_ref::<NativeInferenceError>(),
        Some(NativeInferenceError::Cancelled(_))
    ));
    assert_eq!(
        engine.cached_prefix_len(),
        0,
        "cancelled request must reset NativeGemma3Engine KV cache"
    );
    assert_eq!(engine.kv_stats().seq_len, 0);
}

/// Build a 1-layer synthetic FunctionGemma GGUF whose vocabulary resolves FunctionGemma wire
/// tokens (`<start_function_call>`, `<end_function_call>`, `<escape>`, `<end_of_turn>`) so
/// `NativeCausalModel::functiongemma_grammar_vocab` returns `Some(...)`.
fn build_synthetic_functiongemma_wire_gguf_bytes(model_name: &str, context_len: u32) -> Vec<u8> {
    const TOKEN_TYPE_NORMAL: i32 = 1;
    const TOKEN_TYPE_CONTROL: i32 = 3;
    const ALIGN: usize = 32;

    fn write_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    fn kv_u32(out: &mut Vec<u8>, k: &str, v: u32) {
        write_str(out, k);
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn kv_f32(out: &mut Vec<u8>, k: &str, v: f32) {
        write_str(out, k);
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn kv_bool(out: &mut Vec<u8>, k: &str, v: bool) {
        write_str(out, k);
        out.extend_from_slice(&7u32.to_le_bytes());
        out.push(u8::from(v));
    }
    fn kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
        write_str(out, k);
        out.extend_from_slice(&8u32.to_le_bytes());
        write_str(out, v);
    }
    fn kv_str_arr(out: &mut Vec<u8>, k: &str, vals: &[String]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for s in vals {
            write_str(out, s);
        }
    }
    fn kv_i32_arr(out: &mut Vec<u8>, k: &str, vals: &[i32]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn kv_f32_arr(out: &mut Vec<u8>, k: &str, vals: &[f32]) {
        write_str(out, k);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn enc_f32(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
    fn enc_q8(rows: usize, cols: usize) -> Vec<u8> {
        let zeros = [0.01f32; 32];
        let blk = quantize_q8_0_block(&zeros);
        let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
        for _ in 0..(rows * (cols / 32)) {
            out.extend_from_slice(&blk);
        }
        out
    }

    let n_layers = 1usize;
    let n_embd = 64usize;
    let n_ff = 128usize;
    let n_head = 2usize;
    let n_head_kv = 1usize;
    let head_dim = 32usize;
    let tokens: Vec<String> = vec![
        "<pad>",
        "<eos>",
        "<bos>",
        "<unk>",
        "<start_of_turn>",
        "<end_of_turn>",
        "<start_function_call>",
        "<end_function_call>",
        "<escape>",
        "call:",
        "check_privacy_ledger",
        "ping",
        "{",
        "}",
        "\n",
        " ",
        "user",
        "model",
        "developer",
        "query",
        ":",
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        "g",
        "h",
        "i",
        "j",
        "k",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let vocab_size = tokens.len();
    let mut token_types = vec![TOKEN_TYPE_NORMAL; vocab_size];
    for t in token_types.iter_mut().take(9) {
        *t = TOKEN_TYPE_CONTROL;
    }
    let scores = vec![0.0f32; vocab_size];

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    kv_str(&mut kv_buf, "general.architecture", "gemma3");
    kv_count += 1;
    kv_str(&mut kv_buf, "general.name", model_name);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.context_length", context_len);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma3.attention.head_count_kv",
        n_head_kv as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma3.attention.value_length",
        head_dim as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
    kv_count += 1;
    kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
    kv_count += 1;
    kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
    kv_count += 1;
    kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
    kv_count += 1;
    kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
    kv_count += 1;
    kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
    kv_count += 1;
    kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
    kv_count += 1;
    kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
    kv_count += 1;

    let embd_data = {
        let blocks_per_row = n_embd / 32;
        let mut buf = Vec::with_capacity(vocab_size * blocks_per_row * 34);
        for row in 0..vocab_size {
            let weight = match row {
                6 => 0.90f32,  // "<start_function_call>" wins at BeforeTurnStart; masked inside args
                13 => 0.80f32, // "}" closes args immediately
                7 => 0.70f32,  // "<end_function_call>"
                9 => 0.50f32,  // "call:"
                10 => 0.45f32, // "check_privacy_ledger"
                12 => 0.40f32, // "{"
                11 => 0.35f32, // "ping"
                _ => 0.02f32,
            };
            let blk = quantize_q8_0_block(&[weight; 32]);
            for _ in 0..blocks_per_row {
                buf.extend_from_slice(&blk);
            }
        }
        buf
    };

    let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
        (
            "token_embd.weight".into(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            embd_data,
        ),
        (
            "output_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.attn_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.attn_q.weight".into(),
            vec![n_embd as u64, (n_head * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head * head_dim, n_embd),
        ),
        (
            "blk.0.attn_k.weight".into(),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head_kv * head_dim, n_embd),
        ),
        (
            "blk.0.attn_v.weight".into(),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            enc_q8(n_head_kv * head_dim, n_embd),
        ),
        (
            "blk.0.attn_q_norm.weight".into(),
            vec![head_dim as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; head_dim]),
        ),
        (
            "blk.0.attn_k_norm.weight".into(),
            vec![head_dim as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; head_dim]),
        ),
        (
            "blk.0.attn_output.weight".into(),
            vec![(n_head * head_dim) as u64, n_embd as u64],
            GgmlType::Q8_0,
            enc_q8(n_embd, n_head * head_dim),
        ),
        (
            "blk.0.post_attention_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.ffn_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
        (
            "blk.0.ffn_gate.weight".into(),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            enc_q8(n_ff, n_embd),
        ),
        (
            "blk.0.ffn_up.weight".into(),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            enc_q8(n_ff, n_embd),
        ),
        (
            "blk.0.ffn_down.weight".into(),
            vec![n_ff as u64, n_embd as u64],
            GgmlType::Q8_0,
            enc_q8(n_embd, n_ff),
        ),
        (
            "blk.0.post_ffw_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            enc_f32(&vec![1.0; n_embd]),
        ),
    ];

    let mut offsets = Vec::with_capacity(tensors.len());
    let mut cursor = 0usize;
    for (_, _, _, data) in &tensors {
        let aligned = cursor.div_ceil(ALIGN) * ALIGN;
        offsets.push(aligned);
        cursor = aligned + data.len();
    }

    let mut out = Vec::new();
    out.extend_from_slice(&GGUF_MAGIC);
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    out.extend_from_slice(&kv_count.to_le_bytes());
    out.extend_from_slice(&kv_buf);
    for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
        write_str(&mut out, name);
        out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            out.extend_from_slice(&d.to_le_bytes());
        }
        out.extend_from_slice(&qtype.id().to_le_bytes());
        out.extend_from_slice(&(off as u64).to_le_bytes());
    }
    let data_start = out.len().div_ceil(ALIGN) * ALIGN;
    out.resize(data_start, 0);
    for ((_, _, _, data), &off) in tensors.drain(..).zip(offsets.iter()) {
        let target = data_start + off;
        if out.len() < target {
            out.resize(target, 0);
        }
        out.extend_from_slice(&data);
    }
    out
}

#[test]
fn production_functiongemma_constrained_decode_and_router_prefix_cache_execute_end_to_end() {
    use selfware_mobile::neural::{InferenceMode, MobileNeuralRuntime};
    use selfware_mobile::{PrivacyLedger, PrivacyMode, TIER1_ROUTER_MODEL_ID};
    use sha2::{Digest, Sha256};

    let fg_gguf_bytes =
        build_synthetic_functiongemma_wire_gguf_bytes("fg-270m-wire-prod-e2e", 4096);
    let gguf =
        GgufModelFile::from_bytes(fg_gguf_bytes.clone()).expect("parse FunctionGemma wire GGUF");
    let mut engine = NativeGemma3Engine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
        .expect("build live FunctionGemma wire engine");
    let vocab = NativeCausalModel::functiongemma_grammar_vocab(&engine)
        .expect("FunctionGemma wire tokens must resolve FunctionGemmaGrammarVocab");

    // 1. Constrained generation through `generate_functiongemma_constrained_cancellable`
    //    executes `reconcile_gemma3_prefix_cache`, `evaluate_mask_gate`,
    //    `sample_functiongemma_logits_checked`, and `FunctionGemmaDecodeState`.
    let prompt_turn1 =
        "<start_of_turn>developer\na b<end_of_turn>\n<start_of_turn>user\nc d<end_of_turn>\n<start_of_turn>model\n";
    let prompt_turn2 =
        "<start_of_turn>developer\na b<end_of_turn>\n<start_of_turn>user\nc e<end_of_turn>\n<start_of_turn>model\n";
    let uncancelled = AtomicBool::new(false);
    let mut cache_key: Option<FunctionGemmaPrefixCacheKey> = None;

    let mut mask_t1 = FunctionGemmaCallGrammarMask::new(
        Arc::clone(&vocab),
        vec!["check_privacy_ledger".to_string()],
        NativeToolChoice::Required,
    )
    .with_allow_multiple_calls(false);
    let mut noop = |_piece: &str| true;
    let (res1, reused1, state1) = generate_functiongemma_constrained_cancellable(
        &mut engine,
        prompt_turn1,
        16,
        0.0,
        1,
        1.0,
        7,
        true,
        true,
        Some("lora-b08"),
        1,
        &mut cache_key,
        &uncancelled,
        Some(&mut mask_t1),
        &mut noop,
    )
    .expect("Turn 1 constrained FunctionGemma decode");
    assert!(
        FunctionGemmaCallGrammarMask::accepts_envelope(
            &["check_privacy_ledger"],
            NativeToolChoice::Required,
            &res1.text,
        ),
        "constrained decode must emit a grammar-valid FunctionGemma call, got {:?}",
        res1.text
    );
    assert_eq!(reused1, 0, "cold Turn 1 must start with 0 reused tokens");
    assert_eq!(state1.emitted, res1.token_ids.len());
    assert_eq!(state1.halted, Some(FunctionGemmaStopReason::Eog));
    assert!(mask_t1.stats().total_steps > 0);
    assert!(cache_key.is_some());

    // 2. Matching 5-tuple `FunctionGemmaPrefixCacheKey` reuses resident KV prefix (`reused2 > 0`).
    let mut mask_t2 = FunctionGemmaCallGrammarMask::new(
        Arc::clone(&vocab),
        vec!["check_privacy_ledger".to_string()],
        NativeToolChoice::Required,
    )
    .with_allow_multiple_calls(false);
    let (_res2, reused2, state2) = generate_functiongemma_constrained_cancellable(
        &mut engine,
        prompt_turn2,
        16,
        0.0,
        1,
        1.0,
        7,
        true,
        true,
        Some("lora-b08"),
        1,
        &mut cache_key,
        &uncancelled,
        Some(&mut mask_t2),
        &mut noop,
    )
    .expect("Turn 2 warm prefix reuse constrained decode");
    assert!(
        reused2 > 0,
        "Turn 2 with identical 5-tuple cache key must reuse prefix tokens"
    );
    assert_eq!(state2.halted, Some(FunctionGemmaStopReason::Eog));

    // 3. Changing `context_epoch` or grammar schema invalidates stale KV prefix via
    //    `reconcile_gemma3_prefix_cache` (`reused3 == 0`).
    let mut mask_t3 = FunctionGemmaCallGrammarMask::new(
        Arc::clone(&vocab),
        vec!["ping".to_string()],
        NativeToolChoice::Required,
    )
    .with_allow_multiple_calls(false);
    let (_res3, reused3, _state3) = generate_functiongemma_constrained_cancellable(
        &mut engine,
        prompt_turn2,
        16,
        0.0,
        1,
        1.0,
        7,
        true,
        true,
        Some("lora-b08"),
        2,
        &mut cache_key,
        &uncancelled,
        Some(&mut mask_t3),
        &mut noop,
    )
    .expect("Turn 3 invalidated prefix constrained decode");
    assert_eq!(
        reused3, 0,
        "context_epoch / grammar_schema change must reset KV cache before prefill"
    );

    // 4. Dead-end grammar mask (`undeclared_nonexistent_tool`) fails closed via `evaluate_mask_gate`
    //    and wipes KV cache + `cache_key`.
    let mut dead_mask = FunctionGemmaCallGrammarMask::new(
        Arc::clone(&vocab),
        vec!["zzz_not_in_vocab_xyz".to_string()],
        NativeToolChoice::Required,
    );
    let dead_err = generate_functiongemma_constrained_cancellable(
        &mut engine,
        prompt_turn2,
        8,
        0.0,
        1,
        1.0,
        7,
        true,
        true,
        Some("lora-b08"),
        2,
        &mut cache_key,
        &uncancelled,
        Some(&mut dead_mask),
        &mut noop,
    )
    .expect_err("dead-end grammar mask must fail closed");
    assert!(matches!(
        dead_err.downcast_ref::<NativeInferenceError>(),
        Some(NativeInferenceError::GrammarMaskFailed(_))
    ));
    assert_eq!(engine.cached_prefix_len(), 0);
    assert!(cache_key.is_none());

    // 5. Production `MobileNeuralRuntime::route_voice_with_functiongemma` executes the wired
    //    constrained decode + `reconcile_gemma3_prefix_cache` path on an FD-verified router GGUF.
    let tmp_dir = std::env::temp_dir().join(format!(
        "sw_formal_fg_prod_rt_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let gguf_path = tmp_dir.join("fg-wire-router.gguf");
    std::fs::write(&gguf_path, &fg_gguf_bytes).expect("write synthetic FunctionGemma GGUF");
    let expected_sha = hex::encode(Sha256::digest(&fg_gguf_bytes));

    let mut ledger = PrivacyLedger::default();
    let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
    rt.register_verified_model_against_digest(
        TIER1_ROUTER_MODEL_ID,
        "SELFWARE-V4-PROMPTLESS-Q4_0",
        "Q8_0",
        &gguf_path,
        &expected_sha,
        fg_gguf_bytes.len() as u64,
        true,
        &mut ledger,
    )
    .expect("register FD-verified FunctionGemma router");

    let out1 = rt
        .route_voice_with_functiongemma("a b c", None, &[])
        .expect("live constrained FunctionGemma route turn 1");
    assert_eq!(
        out1.telemetry.inference_mode,
        InferenceMode::NeuralLive,
        "expected NeuralLive constrained FunctionGemma call, got fallback_reason={:?}, raw={:?}",
        out1.telemetry.fallback_reason,
        out1.raw_output
    );
    let key1 = rt
        .router_prefix_cache_key()
        .expect("router_prefix_cache_key populated after Turn 1")
        .clone();
    assert_eq!(key1.context_epoch, 1);
    assert_eq!(key1.adapter_id, None);
    assert_ne!(
        key1.grammar_schema_hash, 0,
        "FunctionGemma grammar mask schema hash must be bound in production router cache key"
    );

    rt.set_router_adapter_id(Some("lora-style-ux".to_string()));
    assert_eq!(rt.bump_router_context_epoch(), 2);
    let out2 = rt
        .route_voice_with_functiongemma("a b d", None, &[])
        .expect("live constrained FunctionGemma route turn 2 after epoch/adapter update");
    assert_eq!(out2.telemetry.inference_mode, InferenceMode::NeuralLive);
    let key2 = rt
        .router_prefix_cache_key()
        .expect("router_prefix_cache_key updated after Turn 2");
    assert_eq!(key2.context_epoch, 2);
    assert_eq!(key2.adapter_id.as_deref(), Some("lora-style-ux"));

    // `P2 #3`: Mid-chunk `forward_logits` error inside `FunctionGemmaRequestController::PrefillChunk`
    // must reset the engine's KV cache (`seq_len == 0`) instead of leaving partially prefilled state.
    let err_engine = NativeGemma3Engine::from_gguf_with_kv(
        GgufModelFile::from_bytes(fg_gguf_bytes).expect("parse gguf"),
        8,
        Some(KvPrecision::Q8_0),
    )
    .expect("build 8-token max_context gemma3 engine");
    let fg_vocab = NativeCausalModel::functiongemma_grammar_vocab(&err_engine).expect("fg vocab");
    let err_mask = FunctionGemmaCallGrammarMask::new(
        fg_vocab,
        vec!["check_privacy_ledger".to_string()],
        NativeToolChoice::Required,
    );
    // Token 0 is valid (`4`), token 1 (`u32::MAX`) triggers a mid-chunk `forward_logits` error
    // after token 0 has already populated KV slot 0!
    let mut err_ctrl = FunctionGemmaRequestController::new(err_engine, err_mask, vec![4, u32::MAX]);
    err_ctrl
        .apply_event(FunctionGemmaRequestEvent::BeginRequest(2))
        .expect("begin request");
    assert!(
        err_ctrl
            .apply_event(FunctionGemmaRequestEvent::PrefillChunk(2))
            .is_none(),
        "mid-chunk out-of-range token must fail PrefillChunk"
    );
    assert_eq!(
        err_ctrl.engine().kv_stats().seq_len,
        0,
        "mid-chunk PrefillChunk error must reset_kv() so no partial KV slots remain"
    );
    assert_eq!(err_ctrl.engine().cached_prefix_len(), 0);
    assert_eq!(err_ctrl.snapshot().prefilled, 0);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
