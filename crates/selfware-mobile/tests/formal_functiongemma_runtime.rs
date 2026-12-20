//! Conformance tests for `formal/FunctionGemmaRuntimeBounds.lean`.
//!
//! The table is the Lean-exported FunctionGemma runtime contract (sampling,
//! token budget, prefill ownership/cancel, grammar-mask gate, cache key, vocab
//! piece limit, fast-chip token cap). These tests check the table invariants and
//! bind the accessible mobile runtime constants/constructors to the model.

use selfware_mobile::engine::native_server::{
    FunctionGemmaCallGrammarMask, FunctionGemmaGrammarVocab, MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES,
};
use std::collections::BTreeMap;
use std::sync::Arc;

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

#[test]
fn functiongemma_runtime_table_conforms_to_lean_invariants() {
    let rows = parse_rows(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../formal/functiongemma_runtime_table.json"
    )));
    assert_eq!(rows.len(), 75, "expected 4+2+19+30+3+3+8+6 rows");

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for [domain, spec, expected] in &rows {
        *counts.entry(domain.as_str()).or_default() += 1;
        match domain.as_str() {
            "sampler" => {
                let kv = parse_kv(spec);
                let mode = kv["mode"].as_str();
                let logits = kv["logits"].as_str();
                assert!(mode == "greedy" || mode == "stochastic");
                if logits == "all_non_finite" {
                    assert_eq!(expected, "halt:non_finite_logits", "{spec}");
                } else {
                    assert!(expected.starts_with("token:"), "{spec}");
                }
            }
            "legacy_bug" => match spec.as_str() {
                "legacy_greedy_all_non_finite" => assert_eq!(expected, "token:0"),
                "fixed_greedy_all_non_finite" => {
                    assert_eq!(expected, "halt:non_finite_logits")
                }
                other => panic!("unexpected legacy row {other}"),
            },
            "decode" => {
                let kv = parse_kv(spec);
                let budget: usize = kv["budget"].parse().unwrap();
                let emitted: usize = kv["emitted"].parse().unwrap();
                let halted = kv["halted"].as_str();
                let outcome = kv["outcome"].as_str();
                let exp = parse_kv(expected);
                let next_emitted: usize = exp["emitted"].parse().unwrap();
                let next_halted = exp["halted"].as_str();
                assert!(next_emitted <= budget, "emitted must stay bounded: {spec}");
                if halted != "none" {
                    assert_eq!(next_emitted, emitted, "terminal must absorb");
                    assert_eq!(next_halted, halted, "terminal must preserve reason");
                } else if emitted >= budget {
                    assert_eq!(next_emitted, emitted);
                    assert_eq!(next_halted, "length_limit");
                } else if outcome.starts_with("halt:") {
                    assert_eq!(next_emitted, emitted);
                    assert_eq!(
                        next_halted,
                        outcome.strip_prefix("halt:").unwrap(),
                        "{spec}"
                    );
                } else {
                    assert!(outcome.starts_with("token:"), "{spec}");
                    assert_eq!(next_emitted, emitted + 1);
                    assert_eq!(next_halted, "none");
                }
            }
            "request" => {
                let kv = parse_kv(spec);
                let phase = kv["phase"].as_str();
                let prompt: usize = kv["prompt"].parse().unwrap();
                let prefilled: usize = kv["prefilled"].parse().unwrap();
                let event = kv["event"].as_str();
                if expected == "rejected" {
                    continue;
                }
                let out = expected.strip_prefix("accepted:").expect("accepted prefix");
                let okv = parse_kv(out);
                let out_phase = okv["phase"].as_str();
                let out_prefilled: usize = okv["prefilled"].parse().unwrap();
                match event {
                    "decode" => {
                        assert_eq!(phase, "decoding");
                        assert_eq!(out_phase, "decoding");
                        assert_eq!(out_prefilled, prefilled);
                        assert_eq!(okv["kv"], kv["kv"]);
                        assert_eq!(okv["grammar"], kv["grammar"]);
                    }
                    "cancel_or_error" => {
                        assert_eq!(out_phase, "halted");
                        assert_eq!(out_prefilled, 0);
                        assert_eq!(okv["kv"], "false");
                        assert_eq!(okv["grammar"], "false");
                    }
                    "reset" => {
                        assert_eq!(out_phase, "idle");
                        assert_eq!(okv["prompt"], "0");
                        assert_eq!(out_prefilled, 0);
                        assert_eq!(okv["kv"], "false");
                        assert_eq!(okv["grammar"], "false");
                    }
                    "finish_prefill" => {
                        assert_eq!(phase, "prefilling");
                        assert_eq!(prefilled, prompt);
                        assert_eq!(out_phase, "decoding");
                        assert_eq!(out_prefilled, prefilled);
                        assert_eq!(okv["kv"], "true");
                        assert_eq!(okv["grammar"], "true");
                    }
                    "prefill:2" => {
                        assert_eq!(phase, "prefilling");
                        assert_eq!(out_prefilled, prefilled + 2);
                        assert!(out_prefilled <= prompt);
                    }
                    "begin:4" => {
                        assert_eq!(phase, "idle");
                        assert_eq!(out_phase, "prefilling");
                        assert_eq!(okv["prompt"], "4");
                        assert_eq!(out_prefilled, 0);
                        assert_eq!(okv["kv"], "false");
                        assert_eq!(okv["grammar"], "false");
                    }
                    other => panic!("unexpected request event {other}"),
                }
            }
            "mask" => match spec.as_str() {
                "status=ok" => assert_eq!(expected, "allow_token"),
                "status=desynced" => assert_eq!(expected, "halt:error"),
                "status=empty_mask" => assert_eq!(expected, "halt:grammar_dead_end"),
                other => panic!("unexpected mask spec {other}"),
            },
            "vocab" => {
                let kv = parse_kv(spec);
                let len: usize = kv["piece_len"].parse().unwrap();
                if len <= MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES {
                    assert_eq!(expected, "accepted");
                } else {
                    assert_eq!(expected, "rejected");
                }
            }
            "fast_chip" => {
                let kv = parse_kv(spec);
                let max: usize = expected.strip_prefix("max=").unwrap().parse().unwrap();
                if let Some(req) = kv.get("requested") {
                    assert!(
                        (1..=2).contains(&max),
                        "fast-chip clamp must stay in [1,2]: {spec} -> {max}"
                    );
                    let requested: usize = req.parse().unwrap();
                    let want = if requested == 0 { 1 } else { requested.min(2) };
                    assert_eq!(max, want);
                } else {
                    let requested: usize = kv["non_fast_requested"].parse().unwrap();
                    assert_eq!(max, requested);
                }
            }
            "cache" => {
                if spec == "same_all_fields" {
                    assert_eq!(expected, "reuse");
                } else {
                    assert_eq!(expected, "reset", "cache mismatch must reset: {spec}");
                }
            }
            other => panic!("unexpected FunctionGemma formal domain {other}"),
        }
    }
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
fn mobile_grammar_vocab_and_fast_chip_match_table_limits() {
    // Boundary: a 256 KiB piece is accepted; 256 KiB + 1 is rejected fail-closed.
    let at_limit = FunctionGemmaGrammarVocab::from_pieces(
        vec![vec![b'a'; MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES]],
        vec![],
        vec![],
    );
    assert!(
        at_limit.vocab_error().is_none(),
        "piece at MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES must be accepted"
    );

    let oversized = FunctionGemmaGrammarVocab::from_pieces(
        vec![vec![b'z'; MAX_FG_GRAMMAR_VOCAB_PIECE_BYTES + 1]],
        vec![],
        vec![],
    );
    assert!(
        oversized.vocab_error().is_some(),
        "oversized vocab piece must fail closed"
    );

    let desynced_mask = FunctionGemmaCallGrammarMask::new_fast_chip(
        Arc::new(oversized),
        vec!["chip_a".to_string()],
        2,
    );
    assert!(desynced_mask.is_desynced());
    assert!(desynced_mask.mask_error().is_some());

    let small = FunctionGemmaGrammarVocab::from_pieces(
        vec![vec![b'a'], vec![b'b'], vec![b'c']],
        vec![2],
        vec![],
    );
    assert!(small.vocab_error().is_none());
    let fast =
        FunctionGemmaCallGrammarMask::new_fast_chip(Arc::new(small), vec!["chip_a".to_string()], 2);
    assert_eq!(fast.effective_max_tokens(0), 1);
    assert_eq!(fast.effective_max_tokens(1), 1);
    assert_eq!(fast.effective_max_tokens(2), 2);
    assert_eq!(fast.effective_max_tokens(5), 2);
}
