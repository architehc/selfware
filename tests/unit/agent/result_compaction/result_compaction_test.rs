use super::*;
use crate::agent::context::{ContextCompressor, WorkLedger};
use crate::agent::Agent;
use crate::token_count::estimate_content_tokens;

// ---------------------------------------------------------------------------
// Fixtures built from the val082 turn-artifact shapes
// ---------------------------------------------------------------------------
//
// c24 (context 24,000, max_tokens 8,192 -> 11,008-token history budget,
// threshold 8,256): system prompt ~21k chars (~5.3k tokens), task ~2.4k
// chars, whole-file reads of ~21k chars (~5.5k tokens), text tool calling
// (`<tool_result>` user messages), 2–5 messages per request.
//
// b2_65536 (65,536 / 8,192 -> 44,237-token budget, threshold 33,177): the
// same system prompt, reads of 20–41k chars (5–12k tokens) and one of
// verification.rs at 136k chars (~35k tokens).

/// A Rust source file of roughly `target_tokens` tokens (measured): a
/// `pub fn` every 12 lines, `#[test]` fns in the second half — the header
/// plus the fewest items that measure at least `target_tokens`.
///
/// Found with the same galloping search as the result cut (identical output
/// to appending one item and re-measuring the whole file each time, which
/// was quadratic: 44 s of the 45 s the 35k-token fixture took).
fn rust_source(stem: &str, target_tokens: usize) -> String {
    let item = |i: usize| {
        format!(
            "/// Doc for {stem}_{i}.\npub fn {stem}_{i}(input: &str) -> usize {{\n    let mut \
             total = 0usize;\n    for (n, ch) in input.chars().enumerate() {{\n        if \
             ch.is_alphanumeric() {{\n            total += n % 7;\n        }}\n    }}\n    \
             total + {i}\n}}\n\n"
        )
    };
    let with_items = |n: usize| -> String {
        let mut out = String::from("use std::collections::HashMap;\n\n");
        for i in 0..n {
            out.push_str(&item(i));
        }
        out
    };
    if estimate_content_tokens(&with_items(0)) >= target_tokens {
        return with_items(0);
    }
    // The most items still under the target, then one more.
    let per_item = estimate_content_tokens(&item(0)).max(1);
    let below = largest_fitting(target_tokens, target_tokens / per_item, &mut |n| {
        estimate_content_tokens(&with_items(n)) < target_tokens
    });
    with_items(below + 1)
}

fn native_call(id: &str, name: &str, args: serde_json::Value) -> Message {
    let mut message = Message::assistant("");
    message.tool_calls = Some(vec![crate::api::types::ToolCall {
        id: id.to_string(),
        call_type: "function".to_string(),
        function: crate::api::types::ToolFunction {
            name: name.to_string(),
            arguments: args.to_string(),
        },
    }]);
    message
}

fn read_payload(content: &str) -> String {
    serde_json::json!({
        "content": content,
        "encoding": "utf-8",
        "total_lines": content.lines().count(),
        "truncated": false,
        "valid_utf8": true,
    })
    .to_string()
}

fn xml_call(path: &str) -> Message {
    Message::assistant(format!(
        "<tool>\n<name>file_read</name>\n<arguments>{{\"path\": \"{path}\"}}</arguments>\n</tool>"
    ))
}

fn xml_result(payload: &str) -> Message {
    let escaped = payload
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Message::user(format!("<tool_result>{escaped}</tool_result>"))
}

const TASK: &str = "TASK SENTINEL: review src/agent/*.rs read-only and report with path:line \
                    citations for every finding.";

fn system_prompt() -> Message {
    // ~5.3k tokens like the live system prompt.
    Message::system(
        "You are selfware, a careful coding agent. Follow the tool protocol.\n".repeat(380),
    )
}

/// b2_65536 shape, native tool calling: system, task, then `reads` whole-file
/// reads of ~`read_tokens` each.
fn native_history(reads: &[(&str, usize)]) -> Vec<Message> {
    let mut messages = vec![system_prompt(), Message::user(TASK)];
    for (i, (path, tokens)) in reads.iter().enumerate() {
        let id = format!("call_{i}");
        let stem = format!("f{i}");
        messages.push(native_call(
            &id,
            "file_read",
            serde_json::json!({ "path": path }),
        ));
        messages.push(Message::tool(
            read_payload(&rust_source(&stem, *tokens)),
            id,
        ));
    }
    messages
}

fn assert_pairs_valid(messages: &[Message]) {
    for (i, m) in messages.iter().enumerate() {
        if let Some(calls) = m.tool_calls.as_deref() {
            for call in calls {
                assert!(
                    messages[i + 1..]
                        .iter()
                        .any(|r| r.role == "tool"
                            && r.tool_call_id.as_deref() == Some(call.id.as_str())),
                    "call {} lost its result",
                    call.id
                );
            }
        }
        if m.role == "tool" {
            let id = m.tool_call_id.as_deref().unwrap();
            assert!(
                messages[..i].iter().any(|a| a
                    .tool_calls
                    .as_ref()
                    .is_some_and(|c| c.iter().any(|c| c.id == id))),
                "result {id} lost its call"
            );
        }
    }
}

fn payload_of(m: &Message) -> serde_json::Value {
    let text = m.content.text();
    let inner = if let Some(start) = text.find("<tool_result>") {
        let rest = &text[start + "<tool_result>".len()..];
        rest[..rest.rfind("</tool_result>").unwrap()]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    } else {
        text.to_string()
    };
    serde_json::from_str(&inner).expect("result stays valid JSON")
}

// ---------------------------------------------------------------------------
// Compaction pass
// ---------------------------------------------------------------------------

#[test]
fn b2_shape_few_huge_reads_compact_below_budget_keeping_anchor_pairs_and_recent_reads() {
    let budget = 44_237; // 65,536 window, max_tokens 8,192
    let mut messages = native_history(&[
        ("src/agent/task_policy.rs", 8_000),
        ("tests/unit/agent/task_policy/task_policy_test.rs", 5_000),
        ("src/agent/turn_artifacts.rs", 7_000),
        ("src/agent/progress.rs", 8_000),
        ("src/agent/loop_control.rs", 9_000),
        ("tests/unit/agent/loop_control/loop_control_test.rs", 9_000),
    ]);
    let before_len = messages.len();
    let before_tokens = estimate_messages_tokens(&messages);
    assert!(
        before_tokens > budget,
        "precondition: {before_tokens} over {budget}"
    );
    assert!(
        messages.len() <= 14,
        "precondition: a small message count (the summary path's blind spot)"
    );
    let recent: Vec<String> = messages[messages.len() - 3..]
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();

    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_token_budget(budget),
        &|_| None,
    )
    .expect("compacted");

    let after = estimate_messages_tokens(&messages);
    assert!(after <= budget, "{after} > {budget}");
    assert_eq!(report.after_tokens, after);
    assert_eq!(report.before_tokens, before_tokens);
    assert_eq!(messages.len(), before_len, "no message is dropped");
    assert_eq!(messages[1].content.text(), TASK, "task anchor untouched");
    assert_pairs_valid(&messages);
    // Oldest first: `task_policy.rs` and `task_policy_test.rs` become stubs to pay
    // the bulk of the ~12.8k excess, and `turn_artifacts.rs` shrinks by ONLY the
    // small remaining excess rather than losing its whole body to a 500-token stub,
    // while the most recent reads stay completely intact.
    assert_eq!(
        report.stubbed,
        vec![
            "file_read src/agent/task_policy.rs",
            "file_read tests/unit/agent/task_policy/task_policy_test.rs",
        ]
    );
    assert!(report.truncated[0].contains("src/agent/turn_artifacts.rs"));
    let recent_after: Vec<String> = messages[messages.len() - 3..]
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert_eq!(recent_after, recent, "the most recent reads stay intact");
}

#[test]
fn c24_shape_xml_reads_with_three_messages_compact_instead_of_dropping() {
    let budget = 11_008; // 24,000 window, max_tokens 8,192
    let mut messages = vec![
        system_prompt(),
        Message::user(TASK),
        xml_call("src/agent/context.rs"),
        xml_result(&read_payload(&rust_source("ctx", 5_500))),
        xml_call("src/agent/compression.rs"),
        xml_result(&read_payload(&rust_source("cmp", 5_500))),
    ];
    let before = estimate_messages_tokens(&messages);
    assert!(before > budget);

    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_token_budget(budget),
        &|_| Some("defines ContextCompressor and the work ledger".to_string()),
    )
    .expect("compacted");
    assert!(estimate_messages_tokens(&messages) <= budget);
    assert_eq!(messages.len(), 6);
    // Both results are still XML tool results in their own user messages.
    assert!(Agent::is_tool_result_user_message(&messages[3]));
    assert!(Agent::is_tool_result_user_message(&messages[5]));
    // The older read is a stub that says its content is gone.
    let stub = payload_of(&messages[3]);
    assert_eq!(stub[COMPACTED_RESULT_KEY], "stub");
    assert_eq!(stub["path"], "src/agent/context.rs");
    assert_eq!(stub["content_in_context"], false);
    assert!(stub["note"]
        .as_str()
        .unwrap()
        .contains("NO LONGER in your context"));
    assert_eq!(
        stub["findings"],
        "defines ContextCompressor and the work ledger"
    );
    assert_eq!(report.stubbed, vec!["file_read src/agent/context.rs"]);
}

#[test]
fn stub_symbols_carry_real_line_numbers_including_range_offsets() {
    let content = "use x;\n\npub fn alpha() {}\nstruct Beta;\n    async fn gamma(&self) {\n}\n";
    let stub: serde_json::Value = serde_json::from_str(&build_stub(
        "file_read",
        r#"{"path":"src/a.rs","line_range":[100,105]}"#,
        &read_payload(content),
        400,
        None,
    ))
    .unwrap();
    let symbols: Vec<&str> = stub["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert_eq!(
        symbols,
        vec![
            "102: pub fn alpha() {}",
            "103: struct Beta;",
            "104: async fn gamma(&self)"
        ]
    );
    assert_eq!(stub["line_range"], serde_json::json!([100, 105]));
    assert_eq!(
        stub["content_hash"],
        format!(
            "{:016x}",
            crate::agent::context::content_fingerprint(content)
        )
    );
}

#[test]
fn a_numbered_view_supplies_its_own_line_numbers() {
    let digest = symbol_digest(
        "  41| pub fn a() {\n  42|     1\n  43| }\n  44| enum E {}\n",
        1,
    );
    assert_eq!(
        digest,
        vec![
            (41, "pub fn a()".to_string()),
            (44, "enum E {}".to_string())
        ]
    );
}

#[test]
fn stubs_stay_within_their_token_budget() {
    let payload = read_payload(&rust_source("big", 12_000));
    for budget in [200, 300, 500] {
        let stub = build_stub(
            "file_read",
            r#"{"path":"src/big.rs"}"#,
            &payload,
            budget,
            None,
        );
        assert!(
            estimate_content_tokens(&stub) <= budget,
            "stub {} > {budget}",
            estimate_content_tokens(&stub)
        );
        let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
        assert!(
            v["symbols_omitted"].as_u64().unwrap() > 0,
            "omission is stated"
        );
    }
}

/// b2_65536 turn 15: one read of verification.rs (136,803 chars) next to
/// the system prompt and the task. The latest read is cut to whole leading
/// lines that fit, never stubbed, and names the lines that are NOT shown.
#[test]
fn a_single_huge_latest_read_is_cut_to_named_lines_not_dropped() {
    let budget = 20_000;
    let mut messages = native_history(&[("src/agent/verification.rs", 35_000)]);
    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_token_budget(budget),
        &|_| None,
    )
    .expect("compacted");
    assert!(estimate_messages_tokens(&messages) <= budget);
    assert_eq!(
        report.truncated,
        vec!["file_read src/agent/verification.rs"]
    );
    let cut = payload_of(&messages[3]);
    assert_eq!(cut[COMPACTED_RESULT_KEY], "truncated");
    let shown = cut["shown_line_range"].as_array().unwrap();
    let shown_end = shown[1].as_u64().unwrap();
    assert_eq!(shown[0], 1);
    assert!(shown_end > 50, "keeps a useful head: {shown_end}");
    let content = cut["content"].as_str().unwrap();
    assert_eq!(content.lines().count() as u64, shown_end);
    assert!(cut["note"]
        .as_str()
        .unwrap()
        .contains(&format!("lines {}-", shown_end + 1)));
    assert!(cut["note"]
        .as_str()
        .unwrap()
        .contains("NOT in your context"));
    assert_pairs_valid(&messages);
}

#[test]
fn compaction_is_idempotent_and_never_restubs() {
    let budget = 30_000;
    let mut messages = native_history(&[
        ("src/a.rs", 8_000),
        ("src/b.rs", 8_000),
        ("src/c.rs", 8_000),
        ("src/d.rs", 8_000),
    ]);
    compact_tool_results_to_budget(&mut messages, budget, 2, 300, &|_| None).unwrap();
    let snapshot: Vec<String> = messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert!(
        compact_tool_results_to_budget(&mut messages, budget, 2, 300, &|_| None).is_none(),
        "fits already: nothing to do"
    );
    // Asked for less, a stub is never rebuilt from its own text: its one
    // further step is the slim form (identity only — symbols and findings
    // live in the work ledger), which is terminal.
    let stub_before: serde_json::Value = serde_json::from_str(&snapshot[3]).unwrap();
    assert_eq!(stub_before[COMPACTED_RESULT_KEY], "stub");
    let _ = compact_tool_results_to_budget(&mut messages, 1_000, 2, 300, &|_| None);
    let slim = payload_of(&messages[3]);
    assert_eq!(slim[COMPACTED_RESULT_KEY], "stub");
    assert_eq!(slim["slim"], true, "{slim}");
    assert_eq!(slim["path"], stub_before["path"]);
    assert_eq!(slim["content_in_context"], false);
    let slim_text = messages[3].content.text().to_string();
    let _ = compact_tool_results_to_budget(&mut messages, 1_000, 2, 300, &|_| None);
    assert_eq!(messages[3].content.text(), slim_text, "slim is terminal");
}

#[test]
fn a_fitting_history_is_left_alone() {
    let mut messages = native_history(&[("src/a.rs", 1_000)]);
    let before: Vec<String> = messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert!(compact_tool_results_to_budget(&mut messages, 100_000, 2, 300, &|_| None).is_none());
    let after: Vec<String> = messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert_eq!(before, after);
}

// ---------------------------------------------------------------------------
// Ledger and presence
// ---------------------------------------------------------------------------

#[test]
fn the_ledger_records_a_digest_before_compaction_and_never_counts_a_stub_as_a_read() {
    let mut messages = native_history(&[
        ("src/a.rs", 6_000),
        ("src/b.rs", 6_000),
        ("src/c.rs", 6_000),
    ]);
    let mut ledger = WorkLedger::new();
    ledger.begin_turn(Some(TASK));
    ledger.observe(&messages, None);
    compact_tool_results_to_budget(&mut messages, 14_000, 2, 300, &|_| None).unwrap();
    ledger.begin_turn(Some(TASK));
    ledger.observe(&messages, None);
    let a = ledger
        .files()
        .iter()
        .find(|f| f.path == "src/a.rs")
        .unwrap();
    assert_eq!(a.reads, 1, "the stub is not a second read");
    assert!(
        !a.partial,
        "the stub does not turn the read into a partial one"
    );
    assert!(
        a.symbols
            .iter()
            // The fixture documents every item (`/// Doc for ...`).
            .any(|(line, s)| *line == 4 && s == "pub fn f0_0(input: &str) -> usize [doc]"),
        "digest recorded from the full content: {:?}",
        &a.symbols[..3.min(a.symbols.len())]
    );
}

#[test]
fn presence_tracks_whole_ranges_truncated_and_stubbed_reads() {
    let mut messages = native_history(&[
        ("src/a.rs", 3_000),
        ("src/b.rs", 3_000),
        ("src/c.rs", 3_000),
    ]);
    messages.push(native_call(
        "r",
        "file_read",
        serde_json::json!({"path": "src/d.rs", "line_range": [10, 20]}),
    ));
    messages.push(Message::tool(read_payload(&"fn x() {}\n".repeat(11)), "r"));
    let _ = compact_tool_results_to_budget(&mut messages, 10_000, 1, 200, &|_| None);
    let presence = ContextPresence::from_messages(&messages, &|p| p.to_string());
    assert!(!presence.whole("src/a.rs"), "stubbed");
    assert!(presence.ranges("src/a.rs").is_empty());
    assert_eq!(presence.ranges("src/d.rs"), vec![(10, 20)]);
}

/// Replay of the b2_65536 failure: the ledger rendered for the request that
/// is actually sent must tell the model which files' content is gone (so it
/// re-reads a range instead of inventing), which is still there (so it does
/// not re-read), and never forbid re-reading content that is gone.
#[test]
fn replay_rendered_request_tells_the_model_which_content_is_gone() {
    let compressor = ContextCompressor::new(44_237);
    let mut history = native_history(&[
        ("src/agent/last_tool.rs", 6_000),
        ("src/agent/task_policy.rs", 8_000),
        ("src/agent/turn_artifacts.rs", 8_000),
        ("src/agent/progress.rs", 8_000),
        ("src/agent/loop_control.rs", 8_000),
    ]);
    compressor.begin_ledger_turn(Some(TASK));
    compressor.observe_work(&history);
    let budget = 30_000;
    compact_tool_results_to_budget(
        &mut history,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_token_budget(budget),
        &|p| compressor.file_finding(p),
    )
    .unwrap();

    let request = Agent::finish_request_with_tail_and_ledger(
        history,
        vec![],
        &|h, cap| compressor.render_work_ledger_for(cap, h),
        budget + 6_000,
        None,
        &compressor.path_keys(),
    )
    .expect("fits");
    let tail = request.last().unwrap().content.text().to_string();
    assert!(tail.contains("Work ledger"), "ledger attached: {tail}");
    let line_of = |path: &str| {
        tail.lines()
            .find(|l| l.starts_with(&format!("- {path} — ")))
            .unwrap_or_else(|| panic!("{path} listed in:\n{tail}"))
            .to_string()
    };
    assert!(line_of("src/agent/last_tool.rs").contains("[content NOT in context]"));
    assert!(line_of("src/agent/task_policy.rs").contains("[content NOT in context]"));
    assert!(line_of("src/agent/loop_control.rs").contains("[content in context]"));
    assert!(line_of("src/agent/progress.rs").contains("[content in context]"));
    // With 6,000 tokens of ledger room, full signatures fit across all three
    // gone files without any fixed 200-token per-file cap; under a tighter
    // budget, the digest falls back to kind-and-name.
    let digest = tail
        .lines()
        .find(|l| l.contains("symbols (index, not code; [doc] = documented): 4: pub fn f0_0"))
        .unwrap_or_else(|| panic!("a gone file carries its digest with line numbers:\n{tail}"));
    assert!(
        digest.contains("pub fn f0_1(input: &str) -> usize [doc]"),
        "6,000-token room must preserve full signatures: {digest}"
    );
    let tight_ledger = compressor
        .render_work_ledger_for(950, &request[..request.len() - 1])
        .expect("tight ledger renders");
    assert!(
        tight_ledger.contains(": pub fn f") && tight_ledger.contains(" [doc];"),
        "tight ledger budget must fall back to kind+name digest: {tight_ledger}"
    );
    assert!(tail.contains("re-read just the line range you need"));
    assert!(
        tail.contains("Your context cannot hold every file at once"),
        "with content gone, the model is told to write up part by part"
    );
    assert!(tail.contains("never answer from memory of content that is not in context"));
    assert!(
        !tail.contains("Do not re-read a file listed here"),
        "must never forbid re-reading content that is gone"
    );
    assert!(crate::token_count::estimate_messages_tokens(&request) <= budget + 6_000);
}

/// `trim_messages` (the request-fitting and history trim) compacts results
/// in place before it drops whole messages: on the c24 shape nothing is
/// dropped and the task anchor survives.
#[test]
fn trim_compacts_before_dropping_on_the_c24_shape() {
    let mut messages = vec![
        system_prompt(),
        Message::user(TASK),
        xml_call("src/agent/context.rs"),
        xml_result(&read_payload(&rust_source("ctx", 5_500))),
        xml_call("src/agent/compression.rs"),
        xml_result(&read_payload(&rust_source("cmp", 3_000))),
    ];
    let (dropped, saved) = Agent::trim_messages(
        &mut messages,
        11_008,
        Some(1),
        &crate::agent::context::PathKeys::default(),
    );
    assert_eq!(dropped, 0, "no message dropped");
    assert!(saved > 0);
    assert_eq!(messages.len(), 6);
    assert_eq!(messages[1].content.text(), TASK);
    assert!(estimate_messages_tokens(&messages) <= 11_008);
    assert!(
        messages[5].content.text().contains("fn cmp_0"),
        "latest read intact"
    );
}

/// Live 65,536 rerun: the auto-loaded review overview (skeletons of 30
/// files, ~17.7k tokens, coalesced with the task into one 56k-char user
/// message) stayed pinned while every read the model asked for was stubbed,
/// and the model thrashed re-reading. The overview goes first; the task and
/// the directives in the same message stay verbatim.
#[test]
fn the_auto_loaded_overview_goes_before_any_read_and_the_task_stays() {
    let mut overview = format!(
        "{REFERENCE_OVERVIEW_MARKER}\n\n\n## Codebase Overview (30 Rust files, function/struct \
         signatures)\nYou already have the full project structure below. Use `file_read` only \
         for files you need to see in full detail.\n\n"
    );
    for f in 0..30 {
        overview.push_str(&format!(
            "// tests/unit/mod_{f}_test.rs\nL1: use super::*\n"
        ));
        for i in 0..40 {
            overview.push_str(&format!("L{}: fn test_case_{f}_{i}()\n", 4 + i * 9));
        }
        overview.push('\n');
    }
    let directive =
        "<selfware_system_directive>\nSELFWARE INPUT CENSUS\n</selfware_system_directive>";
    let first = format!("{overview}\n\n{TASK}\n\n{directive}");
    let mut messages = vec![system_prompt(), Message::user(first)];
    messages.extend(native_history(&[("src/a.rs", 3_000), ("src/b.rs", 3_000)]).split_off(2));
    let before = estimate_messages_tokens(&messages);
    let reads: Vec<String> = messages[2..]
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    let report = compact_tool_results_to_budget(
        &mut messages,
        before - 2_000,
        RECENT_RESULTS_KEPT_INTACT,
        300,
        &|_| None,
    )
    .expect("compacted");
    assert_eq!(report.overviews_removed, 1);
    assert!(report.stubbed.is_empty(), "no read stubbed: {report:?}");
    let first = messages[1].content.text();
    assert!(!first.contains("fn test_case_3_7()"), "overview gone");
    assert!(first.contains("NOT in your context any more"));
    assert!(first.contains(TASK), "task verbatim");
    assert!(first.contains(directive), "directive verbatim");
    let after: Vec<String> = messages[2..]
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert_eq!(after, reads, "reads untouched");
    assert!(report
        .describe()
        .contains("1 auto-loaded codebase overview(s) removed"));
}

// ---------------------------------------------------------------------------
// val083 shapes: stub bloat, ping-pong re-reads, unseen results
// ---------------------------------------------------------------------------
//
// long_review (65,536 -> 44,237-token budget, threshold 33,177, text tool
// calling): ranged reads of 200-300 lines (~3-4k tokens each). At turn 68
// the request carried 30 stubs (~12.9k tokens, 26 distinct: checkpointing.rs
// 700-1000 three times) against ~1.1k tokens of intact reads, and every new
// read pushed the latest ones out: checkpointing.rs 120-400 and 700-1000
// were each read 3-4 times.

/// One XML assistant turn issuing ranged `file_read`s.
fn xml_ranged_calls(reads: &[(&str, usize, usize)]) -> Message {
    let calls: String = reads
        .iter()
        .map(|(p, a, b)| {
            format!(
                "<tool>\n<name>file_read</name>\n<arguments>{{\"path\": \"{p}\", \
                 \"line_range\": [{a}, {b}]}}</arguments>\n</tool>\n"
            )
        })
        .collect();
    Message::assistant(calls)
}

fn ranged_payload(stem: &str, tokens: usize) -> String {
    read_payload(&rust_source(stem, tokens))
}

/// system, task, then one assistant turn + result per ranged read.
fn long_review_history(reads: &[(&str, usize, usize, usize)]) -> Vec<Message> {
    let mut messages = vec![system_prompt(), Message::user(TASK)];
    for (i, (path, a, b, tokens)) in reads.iter().enumerate() {
        messages.push(xml_ranged_calls(&[(path, *a, *b)]));
        messages.push(xml_result(&ranged_payload(&format!("r{i}"), *tokens)));
    }
    messages
}

#[test]
fn long_review_ping_pong_read_supersedes_the_earlier_copy_before_any_recent_read_goes() {
    let cp = "/work/src/agent/checkpointing.rs";
    let mut messages = long_review_history(&[
        (cp, 120, 400, 3_500),
        (cp, 400, 700, 3_500),
        (cp, 700, 1000, 3_500),
        (cp, 120, 400, 3_500),
        (cp, 700, 1000, 3_500),
    ]);
    let before = estimate_messages_tokens(&messages);
    // 5k over: two reads worth.
    let budget = before - 5_000;
    let report = compact_tool_results_to_budget(&mut messages, budget, 2, 500, &|_| None)
        .expect("compacted");
    // The two earlier copies are superseded; nothing else needed to go.
    assert_eq!(
        report.superseded.len(),
        2,
        "the first 120-400 and 700-1000 copies: {report:?}"
    );
    assert!(report.stubbed.is_empty(), "{report:?}");
    assert!(report.truncated.is_empty(), "{report:?}");
    for idx in [3, 7] {
        let v = payload_of(&messages[idx]);
        assert_eq!(v["superseded"], true, "{v}");
        assert_eq!(v["content_in_context"], false);
    }
    // 400-700 (not read again) and the two latest reads are intact.
    for idx in [5, 9, 11] {
        assert!(
            payload_of(&messages[idx]).get("content").is_some(),
            "message {idx} intact"
        );
    }
    assert!(estimate_messages_tokens(&messages) <= budget);
    // The ledger's presence view: every range still readable is in context.
    let presence = ContextPresence::from_messages(&messages, &|p| p.to_string());
    assert_eq!(presence.ranges(cp), vec![(120, 1000)]);
}

#[test]
fn old_stubs_are_slimmed_before_a_recent_read_is_stubbed() {
    // Ten older reads stubbed by earlier passes (turn-68 shape), then two
    // fresh reads the model is working on.
    let mut messages = long_review_history(&[
        ("/work/src/agent/execution.rs", 956, 1150, 3_000),
        ("/work/src/agent/execution.rs", 1150, 1400, 3_000),
        ("/work/src/agent/execution.rs", 1400, 1650, 3_000),
        ("/work/src/agent/execution.rs", 1650, 1900, 3_000),
        ("/work/src/agent/execution.rs", 1900, 2100, 3_000),
        ("/work/src/agent/verification.rs", 1, 200, 3_000),
        ("/work/src/agent/verification.rs", 200, 400, 3_000),
        ("/work/src/agent/verification.rs", 400, 600, 3_000),
        ("/work/src/agent/verification.rs", 600, 800, 3_000),
        ("/work/src/agent/verification.rs", 800, 1000, 3_000),
    ]);
    let finding = |p: &str| Some(format!("finding for {p}: the gate blocks on Unknown"));
    compact_tool_results_to_budget(&mut messages, 20_000, 2, 500, &finding).expect("stubbed");
    let stubs_before = (2..messages.len())
        .filter(|&i| {
            messages[i].role == "user"
                && payload_of(&messages[i])
                    .get(COMPACTED_RESULT_KEY)
                    .and_then(Value::as_str)
                    == Some("stub")
        })
        .count();
    assert!(stubs_before >= 6, "{stubs_before}");
    // Findings go only into the stub of a path's LAST result.
    let with_findings: Vec<String> = (2..messages.len())
        .filter(|&i| messages[i].role == "user")
        .map(|i| payload_of(&messages[i]))
        .filter(|v| v.get("findings").is_some())
        .map(|v| v["path"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        with_findings.len() <= 2,
        "one finding per path, not per range: {with_findings:?}"
    );

    // Two new reads arrive; the model has seen them (a later assistant turn).
    messages.push(xml_ranged_calls(&[(
        "/work/src/agent/checkpointing.rs",
        120,
        400,
    )]));
    messages.push(xml_result(&ranged_payload("cp1", 3_500)));
    messages.push(xml_ranged_calls(&[(
        "/work/src/agent/checkpointing.rs",
        700,
        1000,
    )]));
    messages.push(xml_result(&ranged_payload("cp2", 3_500)));
    messages.push(Message::assistant("Stage 4: persist path reviewed."));
    let n = messages.len();
    let stub_tokens: usize = (2..n - 5)
        .filter(|&i| messages[i].role == "user")
        .map(|i| estimate_content_tokens(messages[i].content.text()))
        .sum();
    let budget = estimate_messages_tokens(&messages) - stub_tokens / 2;
    let report = compact_tool_results_to_budget_opts(
        &mut messages,
        budget,
        2,
        500,
        &finding,
        true,
        &crate::agent::context::PathKeys::default(),
    )
    .expect("compacted");
    // Every old stub is slimmed before any further read is stubbed, and
    // the only read stubbed is an older one, never the two recent reads.
    assert_eq!(report.slimmed.len(), stubs_before, "{report:?}");
    assert!(
        report
            .stubbed
            .iter()
            .all(|l| !l.contains("checkpointing.rs")),
        "no recent read stubbed: {report:?}"
    );
    assert!(
        report
            .truncated
            .iter()
            .all(|l| !l.contains("checkpointing.rs")),
        "no recent read truncated: {report:?}"
    );
    assert!(payload_of(&messages[n - 4]).get("content").is_some());
    assert!(payload_of(&messages[n - 2]).get("content").is_some());
    let slim = (2..n - 5)
        .filter(|&i| messages[i].role == "user")
        .map(|i| payload_of(&messages[i]))
        .find(|v| v.get("slim").is_some())
        .expect("a slimmed stub");
    assert!(slim.get("path").is_some() && slim.get("line_range").is_some());
    assert!(slim.get("symbols").is_none());
    assert!(slim["note"].as_str().unwrap().contains("work ledger"));
    assert!(estimate_messages_tokens(&messages) <= budget);
}

#[test]
fn a_soft_pass_never_touches_results_the_model_has_not_seen() {
    // c24 shape: one assistant turn with three reads, all results unseen.
    let mut messages = vec![
        system_prompt(),
        Message::user(TASK),
        xml_ranged_calls(&[
            ("src/agent/context.rs", 1, 112),
            ("src/agent/context.rs", 113, 284),
            ("src/agent/context.rs", 285, 390),
        ]),
        xml_result(&ranged_payload("a", 1_500)),
        xml_result(&ranged_payload("b", 1_500)),
        xml_result(&ranged_payload("c", 1_500)),
    ];
    let budget = estimate_messages_tokens(&messages) - 2_000;
    let snapshot: Vec<String> = messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert!(
        compact_tool_results_to_budget_opts(
            &mut messages,
            budget,
            2,
            200,
            &|_| None,
            true,
            &crate::agent::context::PathKeys::default()
        )
        .is_none(),
        "nothing the soft pass may touch"
    );
    let after: Vec<String> = messages
        .iter()
        .map(|m| m.content.text().to_string())
        .collect();
    assert_eq!(after, snapshot);
    // The hard pass (request budget) still may.
    let report =
        compact_tool_results_to_budget(&mut messages, budget, 2, 200, &|_| None).expect("hard");
    assert!(!report.stubbed.is_empty() || !report.truncated.is_empty());
    assert!(estimate_messages_tokens(&messages) <= budget);
}

#[test]
fn a_wider_later_read_supersedes_a_narrow_one_but_not_the_reverse() {
    assert!(read_covers(None, Some((10, 20))));
    assert!(read_covers(Some((1, 400)), Some((120, 400))));
    assert!(!read_covers(Some((120, 400)), Some((1, 400))));
    assert!(!read_covers(Some((120, 400)), None));
    assert!(read_covers(None, None));
}

// ---------------------------------------------------------------------------
// Whole-file reads larger than the window (c24 shape): first chunk, numbered
// ---------------------------------------------------------------------------

#[test]
fn c24_whole_read_is_delivered_as_a_numbered_first_chunk_with_an_index_of_the_rest() {
    // c24: first request 5,880 of 11,008 tokens -> room (11,008-5,880)/2.
    let room = (11_008 - 5_880) / 2;
    let source = rust_source("ctx", 5_500);
    let total = source.lines().count();
    let payload = read_payload(&source);
    let chunk = chunk_whole_read(&payload, room).expect("chunked");
    assert!(estimate_content_tokens(&chunk) <= room, "fits the room");
    let v: serde_json::Value = serde_json::from_str(&chunk).unwrap();
    assert_eq!(v[CHUNKED_WHOLE_READ_KEY], true);
    assert_eq!(v["line_numbers"], true);
    assert_eq!(v["total_lines"], total);
    let shown = v["shown_line_range"].as_array().unwrap();
    let keep = shown[1].as_u64().unwrap() as usize;
    assert_eq!(shown[0], 1);
    assert!(keep > 20 && keep < total, "{keep} of {total}");
    let content = v["content"].as_str().unwrap();
    assert!(
        content.starts_with("  1\t") || content.starts_with("1\t"),
        "numbered"
    );
    assert_eq!(content.lines().count(), keep);
    // The index covers the WHOLE file, past the chunk.
    let last_symbol = v["symbols"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap();
    let n: usize = last_symbol.split(':').next().unwrap().parse().unwrap();
    assert!(n > keep, "index reaches past the chunk: {last_symbol}");
    assert!(v["note"]
        .as_str()
        .unwrap()
        .contains(&format!("line_range [{}, ...]", keep + 1)));
    // The ledger's presence view: only the shown lines are in context.
    let messages = vec![
        system_prompt(),
        Message::user(TASK),
        xml_call("src/agent/context.rs"),
        xml_result(&chunk),
    ];
    let presence = ContextPresence::from_messages(&messages, &|p| p.to_string());
    assert!(!presence.whole("src/agent/context.rs"));
    assert_eq!(presence.ranges("src/agent/context.rs"), vec![(1, keep)]);
    // Stubbed later, it still names its lines, not the whole file.
    let stub: serde_json::Value = serde_json::from_str(&build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &chunk,
        300,
        None,
    ))
    .unwrap();
    assert_eq!(stub["line_range"], serde_json::json!([1, keep]));
}

#[test]
fn a_whole_read_that_fits_is_left_alone_and_tiny_rooms_get_the_floor() {
    let small = read_payload(&rust_source("s", 800));
    assert!(chunk_whole_read(&small, 5_000).is_none(), "fits");
    // Zero real room produces no over-budget chunk; an explicit 1,024-token room bounds the chunk to <= 1,024 tokens.
    let big = read_payload(&rust_source("b", 6_000));
    assert!(
        chunk_whole_read(&big, 0).is_none(),
        "zero room must not invent a 1,024-token floor"
    );
    let chunk = chunk_whole_read(&big, MIN_WHOLE_READ_CHUNK_TOKENS).expect("chunked");
    let tokens = estimate_content_tokens(&chunk);
    assert!(
        tokens <= MIN_WHOLE_READ_CHUNK_TOKENS && tokens > MIN_WHOLE_READ_CHUNK_TOKENS / 2,
        "{tokens}"
    );
    // Not a successful read (no content): untouched.
    assert!(chunk_whole_read(&"x".repeat(20_000), 100).is_none());
}

// ---------------------------------------------------------------------------
// Supersession needs a later result that DELIVERED the lines
// ---------------------------------------------------------------------------
//
// External review of f11e6f68 (2026-09-25): an earlier full read was stubbed
// as "superseded" by a later result for the same path that carried no file
// content — a failed read, a stub, a truncated head, an "unchanged since
// turn N" note — deleting the only readable copy while an unrelated older
// read could have been compacted instead.

fn supersession_history(later: serde_json::Value) -> Vec<Message> {
    vec![
        Message::system("Review"),
        Message::user("Review src/a.rs"),
        native_call(
            "older",
            "file_read",
            serde_json::json!({"path": "src/older.rs"}),
        ),
        Message::tool(read_payload(&"pub fn older() {}\n".repeat(400)), "older"),
        native_call("a", "file_read", serde_json::json!({"path": "src/a.rs"})),
        Message::tool(read_payload(&"pub fn important() {}\n".repeat(400)), "a"),
        native_call("b", "file_read", serde_json::json!({"path": "src/a.rs"})),
        Message::tool(later.to_string(), "b"),
        Message::assistant("Continue review"),
    ]
}

fn compact_supersession(messages: &mut [Message], spare: usize) -> ResultCompactionReport {
    let budget = estimate_messages_tokens(messages) - spare;
    compact_tool_results_to_budget_opts(
        messages,
        budget,
        2,
        300,
        &|_| None,
        true,
        &crate::agent::context::PathKeys::default(),
    )
    .expect("over budget")
}

fn contentless_later_results() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        (
            "failed read",
            serde_json::json!({"error": "permission denied"}),
        ),
        (
            "already compacted stub",
            serde_json::json!({"compacted_tool_result": "stub", "tool": "file_read",
                "path": "src/a.rs", "line_range": null, "content_in_context": false}),
        ),
        (
            "truncated whole read",
            serde_json::json!({"compacted_tool_result": "truncated", "path": "src/a.rs",
                "content": "pub fn important() {}", "shown_line_range": [1, 1],
                "total_lines": 400}),
        ),
        (
            "unchanged re-read note",
            serde_json::json!({"path": "src/a.rs",
                crate::agent::context::UNCHANGED_REREAD_NOTE_KEY: 1,
                "note": "Unchanged since turn 1: use the earlier result."}),
        ),
    ]
}

#[test]
fn a_later_result_without_the_content_never_supersedes_the_earlier_read() {
    for (label, later) in contentless_later_results() {
        let mut messages = supersession_history(later);
        let report = compact_supersession(&mut messages, 500);
        assert!(report.superseded.is_empty(), "{label}: {report:?}");
        let kept = payload_of(&messages[5]);
        assert!(
            kept.get(COMPACTED_RESULT_KEY).is_none(),
            "{label}: the only readable copy of src/a.rs was compacted: {kept}"
        );
        let presence = ContextPresence::from_messages(&messages, &|p| p.to_string());
        assert!(presence.whole("src/a.rs"), "{label}");
        assert!(
            !presence.whole("src/older.rs"),
            "{label}: the unrelated older read goes instead"
        );
    }
}

#[test]
fn a_later_xml_error_never_supersedes_the_earlier_read() {
    let mut messages = vec![
        Message::system("Review"),
        Message::user("Review src/a.rs"),
        xml_call("src/older.rs"),
        xml_result(&read_payload(&"pub fn older() {}\n".repeat(400))),
        xml_call("src/a.rs"),
        xml_result(&read_payload(&"pub fn important() {}\n".repeat(400))),
        xml_call("src/a.rs"),
        Message::user("<tool_result><error>permission denied</error></tool_result>"),
        Message::assistant("Continue review"),
    ];
    let report = compact_supersession(&mut messages, 500);
    assert!(report.superseded.is_empty(), "{report:?}");
    assert!(payload_of(&messages[5]).get(COMPACTED_RESULT_KEY).is_none());
}

#[test]
fn a_real_later_full_read_still_supersedes_the_earlier_copy() {
    let later: serde_json::Value =
        serde_json::from_str(&read_payload(&"pub fn important() {}\n".repeat(400))).unwrap();
    let mut messages = supersession_history(later);
    let report = compact_supersession(&mut messages, 500);
    assert_eq!(report.superseded, vec!["file_read src/a.rs".to_string()]);
    assert_eq!(payload_of(&messages[5])["superseded"], true);
    let presence = ContextPresence::from_messages(&messages, &|p| p.to_string());
    assert!(presence.whole("src/a.rs"), "the later copy is intact");
    assert!(presence.whole("src/older.rs"), "nothing else had to go");
}

#[test]
fn a_truncated_head_supersedes_only_the_lines_it_shows() {
    // `shown_line_range` is honored for every truncation format: the head
    // shows line 1 again, so an earlier read of lines 1-1 is superseded
    // (a whole read is not — see the test above).
    let head = serde_json::json!({"compacted_tool_result": "truncated", "path": "src/a.rs",
        "content": "pub fn important() {}", "shown_line_range": [1, 1], "total_lines": 400});
    let mut messages = supersession_history(head);
    messages[4] = native_call(
        "a",
        "file_read",
        serde_json::json!({"path": "src/a.rs", "line_range": [1, 1]}),
    );
    let report = compact_supersession(&mut messages, 500);
    assert_eq!(
        report.superseded,
        vec!["file_read src/a.rs:1-1".to_string()]
    );
}

#[test]
fn an_unchanged_note_whose_earlier_result_was_compacted_stops_pointing_at_it() {
    // Rule 5 sweep: the note says the earlier result "is still in your
    // context above — use it". Once compaction stubs that result, the note
    // must say the content is gone instead.
    let note = serde_json::json!({"path": "src/a.rs",
        crate::agent::context::UNCHANGED_REREAD_NOTE_KEY: 1,
        "note": "Unchanged since turn 1: this read of `src/a.rs` returned exactly the same \
                 content as your earlier read of the same path and range, and that earlier \
                 result is still in your context above — use it."});
    let mut messages = supersession_history(note);
    // Both old reads have to go.
    let big = estimate_content_tokens(messages[3].content.text())
        + estimate_content_tokens(messages[5].content.text());
    compact_supersession(&mut messages, big - 400);
    assert!(payload_of(&messages[5]).get(COMPACTED_RESULT_KEY).is_some());
    let note = payload_of(&messages[7]);
    assert!(
        note.get(crate::agent::context::UNCHANGED_REREAD_NOTE_KEY)
            .is_none(),
        "{note}"
    );
    assert_eq!(note["content_in_context"], false, "{note}");
    assert!(
        note["note"].as_str().unwrap().contains("NO LONGER"),
        "{note}"
    );

    // While the earlier result is intact, the note is left as it is.
    let note = serde_json::json!({"path": "src/a.rs",
        crate::agent::context::UNCHANGED_REREAD_NOTE_KEY: 1, "note": "use it"});
    let mut messages = supersession_history(note.clone());
    compact_supersession(&mut messages, 500);
    assert_eq!(payload_of(&messages[7]), note);
}

// ---------------------------------------------------------------------------
// The result cut measures only around an estimate
// ---------------------------------------------------------------------------
//
// External reviews (2026-09-25): the cut's binary search re-tokenized the
// whole candidate prefix at every step. The search now starts at an
// arithmetic estimate and gallops; the cut must be the one a bisection of
// the whole range finds, never over the budget.

fn candidates_measured(f: impl FnOnce()) -> usize {
    CANDIDATES_MEASURED.with(|c| c.set(0));
    f();
    CANDIDATES_MEASURED.with(|c| c.get())
}

#[test]
fn the_galloping_search_finds_what_a_bisection_finds() {
    for upper in 0..40usize {
        for answer in 0..=upper {
            for start in 0..=upper + 3 {
                let mut calls = 0usize;
                let got = largest_fitting(upper, start, &mut |k| {
                    assert!(k > 0 && k <= upper, "probe {k} outside 1..={upper}");
                    calls += 1;
                    k <= answer
                });
                assert_eq!(got, answer, "upper {upper} answer {answer} start {start}");
                assert_eq!(got, bisect_fitting(upper, &mut |k| k <= answer));
                if start == answer {
                    assert!(calls <= 2, "an exact estimate costs <= 2 calls: {calls}");
                }
            }
        }
    }
}

#[test]
fn the_c24_read_cut_is_the_exact_search_cut_with_a_few_measurements() {
    let source = rust_source("ctx", 5_500);
    let payload = read_payload(&source);
    let args = r#"{"path":"src/agent/context.rs"}"#;
    for budget in [300, 700, 1_500, 2_500, 4_000] {
        let mut fast = String::new();
        let fast_calls = candidates_measured(|| {
            fast = truncate_result("file_read", args, &payload, budget);
        });
        let mut exact = String::new();
        let exact_calls = candidates_measured(|| {
            exact = truncate_result_bisect("file_read", args, &payload, budget);
        });
        assert_eq!(fast, exact, "same cut at {budget}");
        assert!(
            estimate_content_tokens(&fast) <= budget,
            "never over {budget}"
        );
        assert!(
            fast_calls <= 6 && fast_calls < exact_calls,
            "{budget}: {fast_calls} whole candidates measured (bisection: {exact_calls})"
        );
    }
}

#[test]
fn the_cut_measures_a_bounded_number_of_candidates_whatever_the_read_size() {
    // No repeated full-prefix tokenization: the number of whole candidates
    // measured does not grow with the read (the bisection's grows with
    // log2 of its line count), so the work is linear in the read.
    let args = r#"{"path":"src/agent/verification.rs"}"#;
    let mut counts = Vec::new();
    for tokens in [5_500, 35_000] {
        let payload = read_payload(&rust_source("v", tokens));
        let budget = tokens / 2;
        let mut cut = String::new();
        let calls = candidates_measured(|| {
            cut = truncate_result("file_read", args, &payload, budget);
        });
        let mut exact = String::new();
        let exact_calls = candidates_measured(|| {
            exact = truncate_result_bisect("file_read", args, &payload, budget);
        });
        assert_eq!(cut, exact, "{tokens}: same cut");
        assert!(estimate_content_tokens(&cut) <= budget);
        assert!(calls <= 6, "{tokens}: {calls} candidates measured");
        assert!(
            calls < exact_calls,
            "{tokens}: {calls} measured, bisection {exact_calls}"
        );
        eprintln!("{tokens}-token read: {calls} candidates measured (bisection {exact_calls})");
        counts.push(calls);
    }
    assert!(counts[1] <= counts[0] + 2, "{counts:?}");
}

#[test]
fn rust_source_matches_the_append_and_measure_loop() {
    for target in [800, 5_500] {
        let mut out = String::from("use std::collections::HashMap;\n\n");
        let mut i = 0usize;
        while estimate_content_tokens(&out) < target {
            out.push_str(&format!(
                "/// Doc for s_{i}.\npub fn s_{i}(input: &str) -> usize {{\n    let mut \
                 total = 0usize;\n    for (n, ch) in input.chars().enumerate() {{\n        if \
                 ch.is_alphanumeric() {{\n            total += n % 7;\n        }}\n    }}\n    \
                 total + {i}\n}}\n\n"
            ));
            i += 1;
        }
        assert_eq!(rust_source("s", target), out, "{target}");
    }
}

// ---------------------------------------------------------------------------
// A resumed ledger rebuilds what compaction left in the stubs
// ---------------------------------------------------------------------------
//
// External review (2026-09-25): the work ledger is not persisted; on resume
// it is rebuilt from the checkpointed messages, and reads already stubbed
// were skipped — coverage, symbol index and findings of every compacted
// read were lost across a resume.

fn stubbed_review_history(live: &mut WorkLedger) -> Vec<Message> {
    let mut messages = vec![system_prompt(), Message::user(TASK)];
    for (id, args) in [
        ("r1", serde_json::json!({"path": "src/a.rs"})),
        (
            "r2",
            serde_json::json!({"path": "src/b.rs", "line_range": [1, 40]}),
        ),
        ("r_pad", serde_json::json!({"path": "src/pad.rs"})),
        ("r3", serde_json::json!({"path": "src/c.rs"})),
    ] {
        messages.push(native_call(id, "file_read", args));
        messages.push(Message::tool(read_payload(&rust_source(id, 3_000)), id));
    }
    messages.push(Message::assistant("Continue the review"));
    live.begin_turn(Some("review"));
    live.observe(&messages, None);
    live.absorb_summary("- src/a.rs: the parser entry point and its error recovery");
    let live_ref = &*live;
    let s1_initial = build_stub(
        "file_read",
        r#"{"path":"src/a.rs"}"#,
        messages[3].content.text(),
        400,
        live_ref.file_finding("src/a.rs").as_deref(),
    );
    let s2_initial = build_stub(
        "file_read",
        r#"{"path":"src/b.rs","line_range":[1,40]}"#,
        messages[5].content.text(),
        400,
        None,
    );
    let stub_cap = estimate_content_tokens(&s1_initial)
        .max(estimate_content_tokens(&s2_initial))
        .max(400)
        + 16;
    let s1 = build_stub(
        "file_read",
        r#"{"path":"src/a.rs"}"#,
        messages[3].content.text(),
        stub_cap,
        live_ref.file_finding("src/a.rs").as_deref(),
    );
    let s2 = build_stub(
        "file_read",
        r#"{"path":"src/b.rs","line_range":[1,40]}"#,
        messages[5].content.text(),
        stub_cap,
        None,
    );
    let pad_trimmed = truncate_result(
        "file_read",
        r#"{"path":"src/pad.rs"}"#,
        messages[7].content.text(),
        600,
    );
    let mut probe = messages.clone();
    probe[3] = Message::tool(s1, "r1");
    probe[5] = Message::tool(s2, "r2");
    probe[7] = Message::tool(pad_trimmed, "r_pad");
    let budget = estimate_messages_tokens(&probe);
    compact_tool_results_to_budget_opts(
        &mut messages,
        budget,
        1,
        stub_cap,
        &|p| live_ref.file_finding(p),
        true,
        &crate::agent::context::PathKeys::default(),
    )
    .expect("compacted");
    for idx in [3, 5] {
        assert_eq!(payload_of(&messages[idx])[COMPACTED_RESULT_KEY], "stub");
    }
    messages
}

fn resume(messages: &[Message]) -> WorkLedger {
    let mut checkpoint =
        crate::session::checkpoint::TaskCheckpoint::new("t1".to_string(), "review".to_string());
    checkpoint.messages = messages.to_vec();
    let json = serde_json::to_string(&checkpoint).unwrap();
    let restored: crate::session::checkpoint::TaskCheckpoint = serde_json::from_str(&json).unwrap();
    let mut rebuilt = WorkLedger::new();
    rebuilt.begin_turn(Some("review"));
    rebuilt.observe(&restored.messages, None);
    rebuilt
}

fn entry<'a>(ledger: &'a WorkLedger, path: &str) -> &'a crate::agent::context::LedgerFileEntry {
    ledger
        .files()
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} not in the ledger: {:?}", ledger.files()))
}

#[test]
fn a_resumed_ledger_keeps_coverage_symbols_and_findings_of_stubbed_reads() {
    let mut live = WorkLedger::new();
    let messages = stubbed_review_history(&mut live);
    // The live ledger does not count a stub as another read.
    live.observe(&messages, None);
    assert_eq!(entry(&live, "src/a.rs").reads, 1);

    let rebuilt = resume(&messages);
    let a = entry(&rebuilt, "src/a.rs");
    assert!(a.whole_file);
    assert_eq!(a.reads, 1);
    assert!(!a.symbols.is_empty(), "the stub's symbol index");
    assert_eq!(a.content_hash, entry(&live, "src/a.rs").content_hash);
    assert!(
        a.note
            .as_ref()
            .is_some_and(|(_, _, n)| n.contains("parser entry point")),
        "{:?}",
        a.note
    );
    assert_eq!(entry(&rebuilt, "src/b.rs").ranges, vec![(1, 40)]);
    assert!(entry(&rebuilt, "src/c.rs").whole_file);
}

#[test]
fn a_resumed_ledger_keeps_the_coverage_of_slimmed_and_skips_superseded_stubs() {
    let mut live = WorkLedger::new();
    let mut messages = stubbed_review_history(&mut live);
    let existing_whole_stub = messages[3].content.text().to_string();
    messages[3].content = MessageContent::Text(slim_stub_from_payload(
        "file_read",
        r#"{"path":"src/a.rs"}"#,
        Some(&existing_whole_stub),
        false,
    ));
    messages[5].content = MessageContent::Text(slim_stub_from_payload(
        "file_read",
        r#"{"path":"src/b.rs","line_range":[1,40]}"#,
        Some(messages[5].content.text()),
        true,
    ));
    let rebuilt = resume(&messages);
    assert!(
        entry(&rebuilt, "src/a.rs").whole_file,
        "a slim stub derived from a verified whole-file stub keeps whole-file coverage"
    );
    assert!(
        !rebuilt.files().iter().any(|f| f.path == "src/b.rs"),
        "a superseded stub defers to the later read that carries its lines"
    );
    // An unverified null-range slim stub (lacking `whole_read: true` and `1..=total_lines`)
    // fails closed as partial coverage and never claims `whole_file`.
    let mut unverified_msgs = vec![
        Message::system("sys"),
        Message::user("review"),
        native_call(
            "u1",
            "file_read",
            serde_json::json!({"path": "src/unverified.rs"}),
        ),
        Message::tool(
            slim_stub("file_read", r#"{"path":"src/unverified.rs"}"#, false),
            "u1",
        ),
    ];
    let unverified_ledger = resume(&unverified_msgs);
    let unverified_entry = entry(&unverified_ledger, "src/unverified.rs");
    assert!(!unverified_entry.whole_file);
    assert!(unverified_entry.partial);
    let rendered_unverified = unverified_ledger.render(2_000).unwrap_or_default();
    assert!(
        !rendered_unverified.contains("whole file"),
        "{rendered_unverified}"
    );
    let _ = &mut unverified_msgs;

    // A later read of the same file is not taken for a changed version: the
    // slim stub restored no content hash to compare against.
    let mut later = messages.clone();
    later.push(native_call(
        "r4",
        "file_read",
        serde_json::json!({"path": "src/a.rs"}),
    ));
    later.push(Message::tool(read_payload(&rust_source("r1", 3_000)), "r4"));
    let mut rebuilt = resume(&messages);
    rebuilt.observe(&later, None);
    assert!(entry(&rebuilt, "src/a.rs").whole_file);
}

#[test]
fn stage4_slimmed_chunked_whole_read_restores_chunk_span_without_whole_file_or_clearing_modified_turn(
) {
    let source = rust_source("chunk", 12_000);
    let raw_payload = read_payload(&source);
    let total_lines = source.lines().count();
    let chunked = chunk_whole_read(&raw_payload, 1_400).expect("chunked whole-file read");
    let chunk_v: Value = serde_json::from_str(&chunked).unwrap();
    let shown = chunk_v["shown_line_range"].as_array().unwrap();
    let keep = shown[1].as_u64().unwrap() as usize;
    assert!(
        keep > 0 && keep < total_lines,
        "keep={keep}, total={total_lines}"
    );

    let filler = rust_source("recent", 5_000);
    let mut messages = vec![
        Message::system("sys"),
        Message::user("edit and review"),
        native_call(
            "w0",
            "file_edit",
            serde_json::json!({"path": "src/chunked.rs", "old_str": "a", "new_str": "b"}),
        ),
        Message::tool("{\"ok\":true}".to_string(), "w0"),
        native_call(
            "r_chunk",
            "file_read",
            serde_json::json!({"path": "src/chunked.rs"}),
        ),
        Message::tool(chunked, "r_chunk"),
        native_call(
            "r_other1",
            "file_read",
            serde_json::json!({"path": "src/other1.rs"}),
        ),
        Message::tool(read_payload(&filler), "r_other1"),
        native_call(
            "r_other2",
            "file_read",
            serde_json::json!({"path": "src/other2.rs"}),
        ),
        Message::tool(read_payload(&filler), "r_other2"),
        native_call(
            "r_latest",
            "file_read",
            serde_json::json!({"path": "src/latest.rs"}),
        ),
        Message::tool(read_payload(&rust_source("lat", 1_200)), "r_latest"),
    ];

    // Budget forces Stage 3 (stub `r_chunk`, `r_other1`) + Stage 4 (`slim_pass` on those stubs).
    let report = compact_tool_results_to_budget(&mut messages, 1_100, 1, 200, &|_| None)
        .expect("compaction ran");
    assert!(
        report.slimmed.iter().any(|s| s.contains("src/chunked.rs")),
        "expected stage-4 slimming on chunked read, got: {report:?}"
    );

    let slim_v: Value = serde_json::from_str(messages[5].content.text()).unwrap();
    assert_eq!(slim_v["slim"], true, "{slim_v}");
    assert_eq!(
        slim_v["line_range"],
        serde_json::json!([1, keep]),
        "{slim_v}"
    );
    assert_eq!(slim_v["total_lines"], total_lines, "{slim_v}");
    assert_eq!(slim_v[CHUNKED_WHOLE_READ_KEY], true, "{slim_v}");
    assert_eq!(slim_v["partial_read"], true, "{slim_v}");

    // Seed an initial read before the edit so `w0` sets `modified_turn`, then ensure
    // resuming over the stage-4 slimmed chunk restores `(1, keep)` (`partial: true`),
    // never renders `whole file`, and never clears `modified_turn`!
    let mut history_with_edit = vec![
        Message::system("sys"),
        Message::user("edit and review"),
        native_call(
            "r_pre",
            "file_read",
            serde_json::json!({"path": "src/chunked.rs", "line_range": [1, 10]}),
        ),
        Message::tool(
            serde_json::json!({"content": "fn pre() {}\n", "lines_returned": 1, "total_lines": total_lines}).to_string(),
            "r_pre",
        ),
    ];
    history_with_edit.extend_from_slice(&messages[2..]);

    let rebuilt = resume(&history_with_edit);
    let restored = entry(&rebuilt, "src/chunked.rs");
    assert!(
        !restored.whole_file,
        "slimmed chunk must not restore whole_file: {restored:?}"
    );
    assert!(
        restored.partial,
        "slimmed chunk must restore partial=true: {restored:?}"
    );
    assert_eq!(restored.ranges, vec![(1, keep)]);
    assert_eq!(restored.total_lines, Some(total_lines));
    assert!(
        restored.modified_turn.is_some(),
        "partial chunked reread after edit must NOT clear modified_turn: {restored:?}"
    );

    let rendered = rebuilt.render(4_000).expect("rendered ledger");
    let chunked_line = rendered
        .lines()
        .find(|l| l.contains("src/chunked.rs") && !l.contains("file_edit"))
        .expect("chunked file read line");
    assert!(
        !chunked_line.contains("whole file"),
        "rendered ledger must never claim whole file for chunked read: {chunked_line}"
    );
    assert!(
        chunked_line.contains(&format!("lines 1-{keep} of {total_lines}")),
        "rendered ledger must name chunk span: {chunked_line}"
    );
    assert!(
        chunked_line.contains("you modified it at turn"),
        "rendered ledger must keep post-edit partial reread warning: {chunked_line}"
    );
}

// ---------------------------------------------------------------------------
// Outlines (c24, val091: the stub of src/agent/context.rs kept 5 of its 17
// items and the model re-read the whole file 19 times)
// ---------------------------------------------------------------------------

/// The val091 c24 shape of src/agent/context.rs: 17 items (a const, a
/// struct, an impl, 10 `pub fn`s, private fns) in ~390 lines of ~5k tokens,
/// most of it bodies.
fn c24_context_source() -> String {
    let body = |i: usize| -> String {
        (0..24)
            .map(|j| {
                format!(
                    "        let step_{j} = messages.len().saturating_mul({j}) + limit + {i}; \
                     // budget step {j}\n"
                )
            })
            .collect()
    };
    let mut s = String::from("// c24 fixture header\nuse std::collections::HashMap;\n\n");
    s.push_str("const MESSAGE_OVERHEAD_TOKENS: usize = 4;\n\n");
    s.push_str("fn safe_tail_start(messages: &[String]) -> usize {\n    messages.len()\n}\n\n");
    s.push_str("pub struct ContextCompressor {\n    budget: usize,\n}\n\n");
    s.push_str("impl ContextCompressor {\n");
    for i in 0..10 {
        if i % 3 == 0 {
            s.push_str(&format!("    /// Documented method {i}.\n"));
        }
        s.push_str(&format!(
            "    pub fn method_{i}(&self, messages: &[String], limit: usize) -> usize {{\n"
        ));
        s.push_str(&body(i));
        s.push_str("        0\n    }\n\n");
    }
    s.push_str("}\n\n");
    for i in 0..3 {
        s.push_str(&format!(
            "fn helper_{i}(messages: &[String]) -> usize {{\n    messages.len() + {i}\n}}\n\n"
        ));
    }
    s
}

/// `(line, text)` of every `pub fn` in `source`.
fn pub_fn_lines(source: &str) -> Vec<(usize, String)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with("pub fn "))
        .map(|(i, l)| {
            let name = l.trim_start()["pub fn ".len()..]
                .split('(')
                .next()
                .unwrap()
                .to_string();
            (i + 1, name)
        })
        .collect()
}

fn outline_lines(v: &serde_json::Value) -> Vec<String> {
    v["symbols"]
        .as_array()
        .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

/// Every `pub fn` of `source` is in the outline, with its own line number.
fn assert_outline_has_every_pub_fn(outline: &[String], source: &str) {
    let fns = pub_fn_lines(source);
    assert!(!fns.is_empty());
    for (line, name) in fns {
        assert!(
            outline
                .iter()
                .any(|o| o.starts_with(&format!("{line}: ")) && o.contains(&name)),
            "`{name}` (line {line}) missing from the outline: {outline:?}"
        );
    }
}

#[test]
fn compact_symbol_keeps_kind_and_name_only() {
    let cases = [
        (
            "pub async fn load<T: Clone>(path: &Path) -> Result<T>",
            "pub async fn load",
        ),
        (
            "pub(crate) const fn limit() -> usize",
            "pub(crate) const fn limit",
        ),
        ("pub const MAX_TOKENS: usize = 4;", "pub const MAX_TOKENS"),
        ("static mut COUNTER: u32 = 0;", "static mut COUNTER"),
        ("pub struct Foo<T> where T: Clone", "pub struct Foo"),
        ("macro_rules! outline", "macro_rules! outline"),
        ("def run(self, x):", "def run"),
        (
            "export const handler = async (req) =>",
            "export const handler",
        ),
        (
            "impl<T: Clone> Trait for Foo<T> where T: Send",
            "impl<T: Clone> Trait for Foo<T>",
        ),
        ("pub fn r#type(&self) -> &str", "pub fn r#type"),
    ];
    for (full, compact) in cases {
        assert_eq!(compact_symbol(full), compact, "{full}");
    }
}

#[test]
fn a_c24_stub_keeps_the_complete_outline_at_the_24k_stub_budget() {
    let source = c24_context_source();
    let payload = read_payload(&source);
    let budget = stub_token_budget(11_008);
    assert_eq!(budget, 200, "the c24 stub budget");
    let all = symbol_digest(&source, 1);
    assert_eq!(all.len(), 17, "the val091 context.rs item count");

    // 1. At the 200-token caller budget (`R2-4`), `build_stub` must strictly
    // honor `max_tokens` (`<= 200`) rather than inflating up to 1,024, keeping
    // the measured prefix that fits and counting omitted items honestly.
    let stub = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &payload,
        budget,
        Some("the compressor's budget helpers"),
    );
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    let outline = outline_lines(&v);
    let omitted = v
        .get("symbols_omitted")
        .and_then(|o| o.as_u64())
        .unwrap_or(0) as usize;
    assert!(!outline.is_empty(), "fitted prefix kept: {v}");
    assert_eq!(outline.len() + omitted, all.len(), "{v}");
    assert!(outline
        .iter()
        .any(|o| o.starts_with("4: const MESSAGE_OVERHEAD_TOKENS")));
    let tokens = estimate_content_tokens(&stub);
    assert!(
        tokens <= budget,
        "must fit caller budget {budget}, got {tokens}"
    );
    assert!(tokens * 5 < estimate_content_tokens(&payload), "{tokens}");
    assert_eq!(v["content_in_context"], false);

    // 2. When the caller supplies a budget large enough for the complete
    // kind-and-name outline (`stub_token_budget(32_000) == 500`), every item is
    // retained without omission and still bounded by that caller budget.
    let roomy_budget = stub_token_budget(32_000);
    let roomy_stub = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &payload,
        roomy_budget,
        Some("the compressor's budget helpers"),
    );
    let rv: serde_json::Value = serde_json::from_str(&roomy_stub).unwrap();
    let roomy_outline = outline_lines(&rv);
    assert_eq!(
        roomy_outline.len(),
        all.len(),
        "every item: {roomy_outline:?}"
    );
    assert!(rv.get("symbols_omitted").is_none(), "{rv}");
    assert_outline_has_every_pub_fn(&roomy_outline, &source);
    assert!(roomy_outline
        .iter()
        .any(|o| o.contains("impl ContextCompressor")));
    let roomy_tokens = estimate_content_tokens(&roomy_stub);
    assert!(
        roomy_tokens <= roomy_budget,
        "{roomy_tokens} > {roomy_budget}"
    );
}

#[test]
fn an_outline_that_fits_the_ordinary_budget_keeps_full_signatures() {
    let source = "pub fn alpha(x: usize) -> usize {\n    x\n}\n\nstruct Beta;\n";
    let stub = build_stub(
        "file_read",
        r#"{"path":"src/a.rs"}"#,
        &read_payload(source),
        400,
        None,
    );
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    assert_eq!(
        outline_lines(&v),
        vec!["1: pub fn alpha(x: usize) -> usize", "5: struct Beta;"]
    );
    assert!(v.get("symbols_form").is_none(), "signatures kept: {v}");
}

#[test]
fn a_stubbed_chunk_keeps_its_index_of_the_lines_it_did_not_show() {
    let source = c24_context_source();
    let payload = read_payload(&source);
    let chunk = chunk_whole_read(&payload, 2_000).expect("chunked");
    let cv: serde_json::Value = serde_json::from_str(&chunk).unwrap();
    let keep = cv["shown_line_range"][1].as_u64().unwrap() as usize;
    assert!(keep < source.lines().count());
    // The chunk's own index is complete.
    let chunk_outline = outline_lines(&cv);
    assert!(cv.get("symbols_omitted").is_none(), "{cv}");
    assert!(chunk_outline
        .iter()
        .all(|o| o.split(':').next().unwrap().parse::<usize>().unwrap() > keep));
    // Stubbed, the chunk keeps the items of the lines it showed AND of the
    // rest within the caller's budget (before: only the shown lines' items survived).
    let roomy_budget = stub_token_budget(32_000);
    let stub = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &chunk,
        roomy_budget,
        None,
    );
    assert!(estimate_content_tokens(&stub) <= roomy_budget);
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    let outline = outline_lines(&v);
    assert_outline_has_every_pub_fn(&outline, &source);
    assert_eq!(outline.len(), 17, "{outline:?}");
}

#[test]
fn a_truncated_latest_read_carries_the_outline_of_the_lines_it_cut() {
    let source = c24_context_source();
    let payload = read_payload(&source);
    let cut = truncate_result(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &payload,
        1_500,
    );
    assert!(estimate_content_tokens(&cut) <= 1_500);
    let v: serde_json::Value = serde_json::from_str(&cut).unwrap();
    let shown_end = v["shown_line_range"][1].as_u64().unwrap() as usize;
    assert!(shown_end < source.lines().count());
    let outline = outline_lines(&v);
    assert_outline_has_every_pub_fn(&outline, &source);
    assert!(
        pub_fn_lines(&source).iter().any(|(l, _)| *l > shown_end),
        "precondition: pub fns in the cut lines"
    );
}

#[test]
fn an_outline_too_large_for_the_ceiling_keeps_a_measured_prefix_and_says_so() {
    let payload = read_payload(&rust_source("huge", 40_000));
    let stub = build_stub(
        "file_read",
        r#"{"path":"src/huge.rs"}"#,
        &payload,
        300,
        None,
    );
    assert!(estimate_content_tokens(&stub) <= 300);
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    assert!(v["symbols_omitted"].as_u64().unwrap() > 0);
    assert!(!outline_lines(&v).is_empty());
}

#[test]
fn an_outline_reread_note_compacts_to_an_outline_stub_not_a_json_head() {
    let source = c24_context_source();
    let symbols = symbol_digest(&source, 1);
    let lines: Vec<String> = symbols.iter().map(|(n, s)| format!("{n}: {s}")).collect();
    let note = serde_json::json!({
        "path": "src/agent/context.rs",
        OUTLINE_REREAD_KEY: 3,
        "content_returned": false,
        "total_lines": source.lines().count(),
        "note": "x".repeat(2_000),
        "symbols": lines,
    })
    .to_string();
    let stub = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &note,
        400,
        None,
    );
    assert!(estimate_content_tokens(&stub) <= 400);
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    assert_eq!(v[COMPACTED_RESULT_KEY], "stub");
    assert_eq!(v["outline_only"], true);
    assert!(v.get("content_hash").is_none(), "no content, no hash: {v}");
    assert_outline_has_every_pub_fn(&outline_lines(&v), &source);
    // The ledger's resume path does not take it for a whole-file read.
    let messages = vec![
        system_prompt(),
        Message::user(TASK),
        native_call(
            "o1",
            "file_read",
            serde_json::json!({"path": "src/agent/context.rs"}),
        ),
        Message::tool(stub, "o1"),
    ];
    let mut ledger = WorkLedger::new();
    ledger.observe(&messages, None);
    assert!(!ledger
        .files()
        .iter()
        .any(|f| f.path.ends_with("context.rs") && f.whole_file));
}

/// A grep_search result of `n` `pub fn` hits in one file (the val091 c24
/// shape: 33 hits in compression.rs).
fn grep_payload(file: &str, n: usize) -> String {
    let matches: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            serde_json::json!({
                "file": file,
                "line": 50 + i * 20,
                "column": 5,
                "content": format!(
                    "    pub fn f{i}(&self, messages: &[Message], budget: usize) -> Vec<Message> {{"
                ),
                "context_before": [],
                "context_after": [],
            })
        })
        .collect();
    serde_json::json!({
        "count": n, "matches": matches, "total_matches": n, "truncated": false
    })
    .to_string()
}

#[test]
fn a_stubbed_one_file_grep_keeps_every_hit_with_its_line() {
    let payload = grep_payload("src/agent/compression.rs", 33);
    let args = r#"{"pattern":"^\\s*pub (async )?fn","path":"src/agent/compression.rs"}"#;
    let tight_budget = stub_token_budget(11_008);
    let tight_stub = build_stub("grep_search", args, &payload, tight_budget, None);
    let tight_tokens = estimate_content_tokens(&tight_stub);
    assert!(
        tight_tokens <= tight_budget,
        "grep stub must honor 200-token caller budget (`R2-4`), got {tight_tokens}"
    );
    let tv: serde_json::Value = serde_json::from_str(&tight_stub).unwrap();
    let tight_hits = outline_lines(&tv);
    let tight_omitted = tv
        .get("symbols_omitted")
        .and_then(|o| o.as_u64())
        .unwrap_or(0) as usize;
    assert!(!tight_hits.is_empty());
    assert_eq!(tight_hits.len() + tight_omitted, 33, "{tv}");

    // When the caller budget accommodates all 33 hits (`OUTLINE_STUB_MAX_TOKENS`),
    // every hit is retained without omission and within the caller budget.
    let stub = build_stub("grep_search", args, &payload, OUTLINE_STUB_MAX_TOKENS, None);
    let v: serde_json::Value = serde_json::from_str(&stub).unwrap();
    assert_eq!(v[COMPACTED_RESULT_KEY], "stub");
    assert_eq!(v["file"], "src/agent/compression.rs");
    let hits = outline_lines(&v);
    assert_eq!(hits.len(), 33, "{v}");
    assert!(v.get("symbols_omitted").is_none());
    for i in 0..33 {
        let prefix = format!("{}: pub fn f{i}", 50 + i * 20);
        assert!(
            hits.iter().any(|h| h.starts_with(&prefix)),
            "missing hit `{prefix}` in {hits:?}"
        );
    }
    assert!(estimate_content_tokens(&stub) < estimate_content_tokens(&payload));
    assert!(estimate_content_tokens(&stub) <= OUTLINE_STUB_MAX_TOKENS);
}

#[test]
fn head_within_and_truncate_result_do_not_stop_at_five_quarters_on_cheap_head_dense_tail() {
    // Cheap ASCII head (~1 token per 4 chars) followed by a dense emoji/CJK tail
    // (~1-2 tokens per char) that skews the whole-string average token rate (`S2-S1`).
    let cheap_head: String = (0..120)
        .map(|i| format!("plain ascii line number {i} with simple words\n"))
        .collect();
    let dense_tail: String = "🦀🔥🧪⚙️漢字テスト".repeat(600);
    let combined = format!("{cheap_head}{dense_tail}");

    let head_budget = estimate_content_tokens(&cheap_head);
    let kept = head_within(&combined, head_budget);
    assert!(
        estimate_content_tokens(&kept) <= head_budget,
        "kept head must fit budget"
    );
    assert!(
        kept.contains("plain ascii line number 110"),
        "head_within must not stop early at guess * 5 / 4 when cheap ASCII head fits: len={}",
        kept.len()
    );
}

#[test]
fn trim_kept_tool_results_goes_below_256_floor_and_trims_non_tool_messages() {
    // 1. Sub-256 tool result trim brings total within a 220-token budget (`S2-7`).
    let call_id = "c_sub256";
    let big_json = serde_json::json!({
        "stdout": format!("HEAD_SUB256\n{}", "line of output\n".repeat(120)),
        "exit_code": 0
    })
    .to_string();
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("go"),
        native_call(call_id, "shell_exec", serde_json::json!({"command": "ls"})),
        Message::tool(big_json, call_id),
    ];
    trim_kept_tool_results_to_budget(&mut msgs, 220);
    let after = estimate_messages_tokens(&msgs);
    assert!(
        after <= 220,
        "sub-256 trim must bring 4-message history inside 220-token budget (got {after})"
    );
    let tool_json: serde_json::Value = serde_json::from_str(msgs[3].content.text()).unwrap();
    assert!(tool_json["note"]
        .as_str()
        .unwrap()
        .contains("cut to fit the context budget"));

    // 2. Pure non-tool history over budget is shrunk rather than skipped (`S2-7`).
    let mut non_tool = vec![
        Message::system("sys"),
        Message::user(format!("START_USER\n{}\nEND_USER", "word ".repeat(800))),
    ];
    assert!(estimate_messages_tokens(&non_tool) > 300);
    trim_kept_tool_results_to_budget(&mut non_tool, 300);
    let non_tool_after = estimate_messages_tokens(&non_tool);
    assert!(
        non_tool_after <= 300,
        "non-tool messages must be shrunk when excess remains (got {non_tool_after})"
    );
}

#[test]
fn slim_stub_notes_claim_only_what_the_ledger_keeps() {
    let read = slim_stub("file_read", r#"{"path":"src/a.rs"}"#, false);
    assert!(read.contains("symbol index"), "{read}");
    let shell = slim_stub("shell_exec", r#"{"command":"grep -n fn src/a.rs"}"#, false);
    assert!(
        !shell.contains("symbol index") && !shell.contains("ledger"),
        "{shell}"
    );
    assert!(shell.contains("Re-run the tool"), "{shell}");
    let grep = slim_stub(
        "grep_search",
        r#"{"pattern":"fn","path":"src/a.rs"}"#,
        false,
    );
    assert!(!grep.contains("symbol index"), "{grep}");
}

#[test]
fn the_ledger_keeps_a_one_file_searchs_hits_after_its_result_is_gone() {
    let args = serde_json::json!({"pattern": "^\\s*pub fn", "path": "src/agent/compression.rs"});
    let messages = vec![
        system_prompt(),
        Message::user(TASK),
        native_call("g1", "grep_search", args),
        Message::tool(grep_payload("src/agent/compression.rs", 33), "g1"),
    ];
    let mut ledger = WorkLedger::new();
    ledger.begin_turn(Some(TASK));
    ledger.observe(&messages, None);
    let search = ledger.searches().first().expect("recorded").clone();
    assert_eq!(search.hits.len(), 33);
    let rendered = ledger.render(2_000).unwrap();
    let hits_line = rendered
        .lines()
        .find(|l| l.contains("hits (line: text):"))
        .unwrap_or_else(|| panic!("{rendered}"));
    assert!(
        hits_line.contains("50: pub fn f0(&self, messages: &[Message], budget: usize) -> Vec<Message>"),
        "2,000-token ledger room must retain full hit signatures without a 320-token cap: {hits_line}"
    );
    assert!(
        hits_line.contains(&format!("{}: pub fn f32", 50 + 32 * 20)),
        "all 33 hits: {hits_line}"
    );
    assert!(!hits_line.contains("more)"), "{hits_line}");

    let tight_rendered = ledger.render(520).unwrap();
    let tight_hits_line = tight_rendered
        .lines()
        .find(|l| l.contains("hits (line: text):"))
        .unwrap_or_else(|| panic!("{tight_rendered}"));
    assert!(
        tight_hits_line.contains("50: pub fn f0;"),
        "genuinely tight ledger budget falls back to kind+name hits: {tight_hits_line}"
    );
    assert!(
        tight_hits_line.contains(&format!("{}: pub fn f32", 50 + 32 * 20)),
        "all 33 hits in tight mode: {tight_hits_line}"
    );
    // Several files: no hits recorded (the count only, as before).
    let mut two = serde_json::from_str::<serde_json::Value>(&grep_payload("src/a.rs", 2)).unwrap();
    two["matches"][1]["file"] = serde_json::json!("src/b.rs");
    assert!(single_file_grep_hits(&two).is_none());
}

#[test]
fn the_outline_marks_items_with_a_doc_comment_directly_above() {
    let source = c24_context_source();
    let digest = symbol_digest(&source, 1);
    let marked: Vec<&str> = digest
        .iter()
        .filter(|(_, s)| s.ends_with(DOC_MARK))
        .map(|(_, s)| s.as_str())
        .collect();
    // method_0, _3, _6, _9 carry `/// Documented method N.`; nothing else.
    assert_eq!(marked.len(), 4, "{digest:?}");
    for i in [0, 3, 6, 9] {
        assert!(
            marked.iter().any(|s| s.contains(&format!("method_{i}("))),
            "{marked:?}"
        );
    }
    // Attributes between the doc and the item keep it; a blank line or
    // code resets it; the compact form keeps the mark.
    let d = symbol_digest(
        "/// A.\n#[inline]\npub fn a() {}\n/// B.\n\npub fn b() {}\nlet x = 1;\npub fn c() {}\n",
        1,
    );
    assert_eq!(d[0], (3, format!("pub fn a() {{}}{DOC_MARK}")));
    assert_eq!(d[1], (6, "pub fn b() {}".to_string()));
    assert_eq!(d[2], (8, "pub fn c() {}".to_string()));
    assert_eq!(compact_symbol(&d[0].1), format!("pub fn a{DOC_MARK}"));
}

#[test]
fn xml_envelope_round_trip_is_byte_faithful() {
    // Compaction opens and re-closes XML results: the payload the model
    // sees afterwards must equal the payload it saw before (0.9.4: the old
    // decode/re-escape delivered `&amp;`/`&lt;` for `&`/`<`).
    let lt = "<";
    for payload in [
        "x < y && y > z; s = 'a &amp; b' + '<div>'".to_string(),
        format!("breakout {lt}/tool_result> kept inert"),
    ] {
        let wrapped = crate::agent::result_envelope::wrap(&payload, true);
        let env = open_envelope(&wrapped, true).expect("success envelope");
        assert_eq!(env.payload, payload);
        assert_eq!(close_envelope(&env, &env.payload, true), wrapped);
    }
}

#[test]
fn compact_reference_overviews_evicts_both_honest_and_legacy_headers() {
    let mut messages = vec![
        Message::user(format!(
            "{REFERENCE_OVERVIEW_MARKER}\n\n\
             ## Codebase Overview (12 Rust files, function/struct signatures)\n\
             Loaded signatures for 12 of 20 Rust files (4 non-Rust files in workspace; 8 Rust files omitted for budget — use directory_tree / symbol_search / file_read for the rest).\n\n\
             // src/lib.rs\n\
             L1: pub fn entry_one(x: usize) -> usize\n\
             L9: pub struct ConfigState\n\n\
             Actual user follow-up instruction stays intact."
        )),
        Message::user(format!(
            "{REFERENCE_OVERVIEW_MARKER}\n\n\
             ## Codebase Overview (2 Rust files, function/struct signatures)\n\
             You already have the full project structure below. Use `file_read` only for files you need to see in full detail.\n\n\
             // src/old.rs\n\
             L1: pub fn legacy_fn() -> bool\n\n\
             Legacy user tail stays intact."
        )),
    ];

    let removed = compact_reference_overviews(&mut messages);
    assert_eq!(removed, 2);
    assert!(messages[0]
        .content
        .text()
        .contains(REFERENCE_OVERVIEW_REMOVED_NOTE));
    assert!(!messages[0].content.text().contains("entry_one"));
    assert!(messages[0]
        .content
        .text()
        .contains("Actual user follow-up instruction stays intact."));
    assert!(messages[1]
        .content
        .text()
        .contains(REFERENCE_OVERVIEW_REMOVED_NOTE));
    assert!(!messages[1].content.text().contains("legacy_fn"));
    assert!(messages[1]
        .content
        .text()
        .contains("Legacy user tail stays intact."));
}

#[test]
fn one_token_over_budget_trims_excess_without_collapsing_to_stub() {
    let mut messages = native_history(&[
        ("src/agent/huge_read.rs", 6_000),
        ("src/agent/recent_a.rs", 1_000),
        ("src/agent/recent_b.rs", 1_000),
    ]);
    let before = estimate_messages_tokens(&messages);
    let budget = before - 1;
    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_token_budget(budget),
        &|_| None,
    )
    .expect("1 token over budget must compact");

    let after = estimate_messages_tokens(&messages);
    assert!(after <= budget, "{after} > {budget}");
    assert!(
        after + 600 >= budget,
        "1-token overflow must trim only the excess, not drop thousands of tokens: before={before}, budget={budget}, after={after}"
    );
    assert!(report.stubbed.is_empty(), "{report:?}");
    assert_eq!(report.truncated, vec!["file_read src/agent/huge_read.rs"]);
}

#[test]
fn partial_keep_within_old_128_slack_band_head_trims_instead_of_collapsing_to_stub() {
    let mut messages = native_history(&[
        ("src/agent/target_read.rs", 2_000),
        ("src/agent/recent_a.rs", 1_000),
        ("src/agent/recent_b.rs", 1_000),
    ]);
    let total = estimate_messages_tokens(&messages);
    let candidate_tokens = estimate_content_tokens(messages[3].content.text());
    let stub_tokens = 300; // >= MIN_TRUNCATED_RESULT_TOKENS (256)
                           // Put `candidate_tokens - excess` at `stub_tokens + 64` (inside the retired `+ 128` band).
    let excess = candidate_tokens - (stub_tokens + 64);
    let budget = total - excess;

    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_tokens,
        &|_| None,
    )
    .expect("compacted");
    assert!(
        report.stubbed.is_empty(),
        "must head-trim rather than collapsing to stub when partial keep > stub_tokens: {report:?}"
    );
    assert_eq!(report.truncated, vec!["file_read src/agent/target_read.rs"]);
}

#[test]
fn manual_compact_on_roomy_window_does_not_blame_context_window_in_ledger_header() {
    let compressor = ContextCompressor::new(128_000);
    let mut messages = native_history(&[("src/agent/old_read.rs", 1_500)]);
    for i in 0..14 {
        messages.push(Message::user(format!("Follow-up question {i}")));
        messages.push(Message::assistant(format!("Follow-up answer {i}")));
    }
    compressor.begin_ledger_turn(Some(TASK));
    compressor.observe_work(&messages);

    // Manual `/compact micro` drops `old_read.rs` without budget pressure.
    crate::agent::compression::micro_compact(&mut messages);

    let ledger = compressor
        .render_work_ledger_for(4_000, &messages)
        .expect("ledger renders");
    assert!(
        ledger.contains("[content NOT in context]"),
        "file should be reported as not in context: {ledger}"
    );
    assert!(
        !ledger.contains("Your context cannot hold every file at once"),
        "manual /compact on a roomy window must not falsely blame the context window: {ledger}"
    );
}

#[test]
fn build_stub_remeasures_json_escaped_head_and_prefits_symbols_omitted() {
    // 1. Heavily quoted/backslash/control-char payload whose JSON escaping doubles token cost.
    let quoted_payload = r#"{"line":"\"alpha\"\\beta\n\"gamma\"\t\"delta\""}"#.repeat(120);
    for max_tokens in [120usize, 160, 200, 300] {
        let stub = build_stub(
            "shell_exec",
            r#"{"command":"cat noisy.json"}"#,
            &quoted_payload,
            max_tokens,
            None,
        );
        let measured = estimate_content_tokens(&stub);
        assert!(
            measured <= max_tokens,
            "JSON-escaped head stub exceeded max_tokens ({measured} > {max_tokens}): {stub}"
        );
        let parsed: serde_json::Value = serde_json::from_str(&stub).unwrap();
        assert_eq!(parsed[COMPACTED_RESULT_KEY], "stub");
    }

    // 2. Outline reread note carrying `symbols_omitted` must fit `symbols_omitted` inside `max_tokens`.
    let source = c24_context_source();
    let symbols = symbol_digest(&source, 1);
    let lines: Vec<String> = symbols.iter().map(|(n, s)| format!("{n}: {s}")).collect();
    // Pick the exact token count of the stub WITHOUT `symbols_omitted` so post-hoc insertion
    // would have overflowed `max_tokens`.
    let note_no_omit = serde_json::json!({
        "path": "src/agent/context.rs",
        OUTLINE_REREAD_KEY: 2,
        "content_returned": false,
        "total_lines": source.lines().count(),
        "symbols": lines,
    })
    .to_string();
    let probe_stub = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &note_no_omit,
        500,
        None,
    );
    let tight_exact_cap = estimate_content_tokens(&probe_stub);

    let note_with_omit = serde_json::json!({
        "path": "src/agent/context.rs",
        OUTLINE_REREAD_KEY: 2,
        "content_returned": false,
        "total_lines": source.lines().count(),
        "symbols": lines,
        "symbols_omitted": 42,
    })
    .to_string();
    let fitted = build_stub(
        "file_read",
        r#"{"path":"src/agent/context.rs"}"#,
        &note_with_omit,
        tight_exact_cap,
        None,
    );
    let measured = estimate_content_tokens(&fitted);
    assert!(
        measured <= tight_exact_cap,
        "outline stub with symbols_omitted exceeded max_tokens ({measured} > {tight_exact_cap}): {fitted}"
    );
    let fv: serde_json::Value = serde_json::from_str(&fitted).unwrap();
    assert!(fv["symbols_omitted"].as_u64().unwrap_or(0) >= 42);
}

#[test]
fn trim_kept_tool_results_relabels_provisional_floor_cut_when_final_budget_is_met() {
    let long_args = serde_json::json!({
        "command": format!("cargo test --package selfware --test {}", "very_long_filter_name_".repeat(8))
    });
    let big_out = |tag: &str| {
        serde_json::json!({
            "stdout": format!("{tag}\n{}", "output line with details\n".repeat(120)),
            "exit_code": 0
        })
        .to_string()
    };
    let mut msgs = vec![
        Message::system("sys"),
        Message::user("run checks"),
        native_call("c1", "shell_exec", long_args.clone()),
        Message::tool(big_out("FIRST"), "c1"),
        native_call("c2", "shell_exec", serde_json::json!({"command": "ls"})),
        Message::tool(big_out("SECOND"), "c2"),
        native_call("c3", "shell_exec", serde_json::json!({"command": "pwd"})),
        Message::tool(big_out("THIRD"), "c3"),
    ];
    // Budget requires shrinking c1 to its 96-token floor (where long_args makes base > 96,
    // provisionally producing `(budget still exceeded)`) and then shrinking c2 to meet budget.
    let budget = 520;
    assert!(estimate_messages_tokens(&msgs) > budget + 500);
    trim_kept_tool_results_to_budget(&mut msgs, budget);

    let after = estimate_messages_tokens(&msgs);
    assert!(
        after <= budget,
        "final budget must be met ({after} <= {budget})"
    );

    let first_json: serde_json::Value = serde_json::from_str(msgs[3].content.text()).unwrap();
    let first_note = first_json["note"].as_str().unwrap();
    assert!(
        first_note.contains("cut to fit the context budget")
            && !first_note.contains("budget still exceeded"),
        "provisional floor-cut note must be relabeled once overall budget is met: {first_note}"
    );
}

#[test]
fn context_presence_drops_whole_on_stale_partial_file_read_and_blocks_overwrite() {
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    let target = root.join("growing.rs");
    let v1 = "pub fn line_one() -> usize { 1 }\npub fn line_two() -> usize { 2 }\n";
    std::fs::write(&target, v1).unwrap();
    let target_str = target.to_string_lossy().into_owned();
    crate::tools::file::record_file_snapshot(&target_str, v1);

    let mut compressor = ContextCompressor::new(64_000);
    compressor.set_key_root(root.clone());

    let mut msgs = vec![
        Message::system("sys"),
        Message::user("inspect growing.rs"),
        native_call("r1", "file_read", serde_json::json!({"path": "growing.rs"})),
        Message::tool(read_payload(v1), "r1"),
    ];
    assert!(compressor.is_file_whole_in_context("growing.rs", &msgs));
    assert!(compressor.can_overwrite_existing_file("growing.rs", &msgs));

    // Simulate an intervening shell mutation on disk after the full read.
    let v2 = format!("{v1}pub fn line_three() -> usize {{ 3 }}\n");
    std::fs::write(&target, &v2).unwrap();
    assert_eq!(crate::tools::file::is_file_stale(&target_str), Some(true));

    // Even before another read, `can_overwrite_existing_file` refuses stale overwrite.
    assert!(!compressor.can_overwrite_existing_file("growing.rs", &msgs));

    // A subsequent partial read (`has_more: true` or ranged) must drop `whole` presence.
    msgs.push(native_call(
        "r2",
        "file_read",
        serde_json::json!({"path": "growing.rs", "line_range": [1, 1]}),
    ));
    msgs.push(Message::tool(
        serde_json::json!({
            "content": "pub fn line_one() -> usize { 1 }\n",
            "lines_returned": 1,
            "total_lines": 3,
            "has_more": true,
            "truncated": true
        })
        .to_string(),
        "r2",
    ));
    assert!(
        !compressor.is_file_whole_in_context("growing.rs", &msgs),
        "partial file_read after disk change must invalidate earlier whole-file presence"
    );

    crate::tools::file::clear_file_snapshot(&target_str);
}

#[test]
fn older_result_near_520_tokens_with_40_token_excess_head_trims_under_500_stub_budget() {
    // E2-4 regression: an older ~520-token read with a 40-token excess under
    // `stub_tokens == 500` previously failed `old_tokens > excess + stub_tokens.max(256)`
    // (`520 > 540` false) AND failed `replace_payload`'s 64-token `MIN_SAVING_TOKENS`
    // stub check, leaving history over `max_tokens`. It must head-trim cleanly.
    let mut line_count = 20usize;
    let older_payload = loop {
        let src: String = (0..line_count)
            .map(|i| format!("pub fn item_{i}(x: usize) -> usize {{ x + {i} }}\n"))
            .collect();
        let payload = read_payload(&src);
        let tok = estimate_content_tokens(&payload);
        if tok >= 515 {
            assert!(
                tok <= 535,
                "expected ~520-token (< 540) older tool result, got {tok} at line_count={line_count}"
            );
            break payload;
        }
        line_count += 1;
    };
    let mut messages = native_history(&[
        ("src/agent/older_520.rs", 100),
        ("src/agent/recent_a.rs", 1_000),
        ("src/agent/recent_b.rs", 1_000),
    ]);
    messages[3] = Message::tool(older_payload, "call_0");

    let before = estimate_messages_tokens(&messages);
    let excess = 40usize;
    let budget = before - excess;
    let stub_tokens = 500usize;

    let report = compact_tool_results_to_budget(
        &mut messages,
        budget,
        RECENT_RESULTS_KEPT_INTACT,
        stub_tokens,
        &|_| None,
    )
    .expect("40-token excess on ~520-token older read must head-trim");

    let after = estimate_messages_tokens(&messages);
    assert!(
        after <= budget,
        "head-trim must bring history inside budget ({after} <= {budget})"
    );
    assert!(
        report.stubbed.is_empty(),
        "older read must head-trim instead of stubbing: {report:?}"
    );
    assert_eq!(report.truncated, vec!["file_read src/agent/older_520.rs"]);
}

#[test]
fn trim_kept_tool_results_shrinks_below_96_token_floor_without_overcutting_later_results() {
    // E2-3 regression: without `.max(96)`, when the first tool result cannot pay
    // the entire excess on its own (`old_tokens.saturating_sub(excess) < 96`),
    // it shrinks to its smallest valid closed envelope (~55 tokens) instead of
    // stopping at 96 tokens and forcing later results over budget.
    let make_out = |tag: &str| {
        serde_json::json!({
            "stdout": format!("{tag}\n{}", "alpha beta gamma delta\n".repeat(40)),
            "exit_code": 0
        })
        .to_string()
    };
    let mut msgs = vec![
        Message::system("s"),
        Message::user("u"),
        native_call("c1", "shell_exec", serde_json::json!({"command": "ls"})),
        Message::tool(make_out("FIRST"), "c1"),
        native_call("c2", "shell_exec", serde_json::json!({"command": "pwd"})),
        Message::tool(make_out("SECOND"), "c2"),
    ];

    let min_c1 = truncate_result(
        "shell_exec",
        r#"{"command":"ls"}"#,
        msgs[3].content.text(),
        0,
    );
    let min_c1_tokens = estimate_content_tokens(&min_c1);
    assert!(
        min_c1_tokens < 90,
        "precondition: minimal shell_exec envelope ({min_c1_tokens} tok) is strictly below old 96 floor"
    );

    // Build a probe where c1 is at its minimal (<90 tok) envelope and c2 keeps ~85 tokens
    // (still below 96*2, so the old 96-token floor on c1 + c2 could not fit or had to wipe c2's head).
    let target_c2 = truncate_result(
        "shell_exec",
        r#"{"command":"pwd"}"#,
        msgs[5].content.text(),
        82,
    );
    let mut probe = msgs.clone();
    probe[3] = Message::tool(min_c1, "c1");
    probe[5] = Message::tool(target_c2, "c2");
    let budget = estimate_messages_tokens(&probe);

    trim_kept_tool_results_to_budget(&mut msgs, budget);

    let after = estimate_messages_tokens(&msgs);
    assert!(
        after <= budget,
        "sub-96 tool trim must meet tight budget ({after} <= {budget})"
    );
    let c1_after = estimate_content_tokens(msgs[3].content.text());
    assert!(
        c1_after < 96,
        "first tool result must shrink below old 96-token floor, got {c1_after}"
    );
    let c2_json: serde_json::Value = serde_json::from_str(msgs[5].content.text()).unwrap();
    assert!(
        !c2_json["head"].as_str().unwrap_or_default().is_empty(),
        "c2 should retain non-empty head once c1 shrinks below 96: {c2_json}"
    );
}

#[test]
fn truncate_result_non_file_read_never_exceeds_budget_when_base_fits_and_never_expands_note_after_fit(
) {
    // G2-3 regression: JSON-heavy payloads whose quotes/newlines expand on JSON
    // escaping used to exceed `max_tokens` after the 6-step loop and then have
    // the longer `"partially trimmed..."` note swapped in without shrinking `head`
    // or remeasuring.
    let escaped_heavy_payload = serde_json::json!({
        "stdout": (0..120)
            .map(|i| format!("line {i}: \"quoted_key_{i}\"=\"quoted_val_{i}\"\\path\\seg\n"))
            .collect::<String>(),
        "exit_code": 0
    })
    .to_string();
    let args = r#"{"command":"rg --json pattern src/"}"#;

    // Measure the empty-head short-note base budget.
    let base_probe = serde_json::json!({
        COMPACTED_RESULT_KEY: "truncated",
        "tool": "shell_exec",
        "args": args,
        "note": "This result was cut to fit the context budget: only `head` is in your context. Re-run the tool with a narrower query if you need the rest.",
        "head": "",
    })
    .to_string();
    let base_tokens = estimate_content_tokens(&base_probe);

    for budget in [
        base_tokens,
        base_tokens + 1,
        base_tokens + 4,
        base_tokens + 15,
        base_tokens + 40,
        base_tokens + 120,
    ] {
        let cut = truncate_result("shell_exec", args, &escaped_heavy_payload, budget);
        let bisect = truncate_result_bisect("shell_exec", args, &escaped_heavy_payload, budget);
        let measured = estimate_content_tokens(&cut);
        assert!(
            measured <= budget,
            "truncate_result exceeded budget {budget} with {measured} tokens: {cut}"
        );
        assert!(
            estimate_content_tokens(&bisect) <= budget,
            "truncate_result_bisect exceeded budget {budget}"
        );
        assert_eq!(
            cut, bisect,
            "truncate_result and truncate_result_bisect must agree at budget {budget}"
        );
        let parsed: serde_json::Value = serde_json::from_str(&cut).unwrap();
        let note = parsed["note"].as_str().unwrap();
        assert!(
            note.contains("cut to fit the context budget")
                && !note.contains("budget still exceeded"),
            "fitted payload at budget {budget} must carry cut-to-fit note: {note}"
        );
    }

    for sub_base_budget in [0usize, 10, base_tokens.saturating_sub(1)] {
        if sub_base_budget >= base_tokens {
            continue;
        }
        let cut = truncate_result("shell_exec", args, &escaped_heavy_payload, sub_base_budget);
        let parsed: serde_json::Value = serde_json::from_str(&cut).unwrap();
        assert_eq!(
            parsed["head"].as_str(),
            Some(""),
            "sub-base budget {sub_base_budget} must shrink head to empty before reporting partial trim"
        );
        assert!(
            parsed["note"]
                .as_str()
                .unwrap()
                .contains("partially trimmed toward the context budget (budget still exceeded)"),
            "sub-base budget {sub_base_budget} must carry honest partial-trim note: {parsed}"
        );
    }
}

#[test]
fn relabel_partial_budget_cuts_across_file_read_and_shell_truncations_never_increases_tokens() {
    // G2-4 regression: `relabel_partial_budget_cuts` must shrink each relabeled
    // `file_read` (`content` / `symbols`) and non-`file_read` (`head`) message so
    // no message's `estimate_message_tokens` increases and `estimate_messages_tokens`
    // never grows when history remains over budget.
    let src_a = rust_source("alpha", 1_200);
    let src_b = rust_source("beta", 900);
    let args_a = r#"{"path":"src/alpha.rs"}"#;
    let args_b = r#"{"path":"src/beta.rs"}"#;
    let cut_a = truncate_result("file_read", args_a, &read_payload(&src_a), 320);
    let cut_b = truncate_result("file_read", args_b, &read_payload(&src_b), 240);

    let shell_payload = serde_json::json!({
        "stdout": "build line with warnings and paths\n".repeat(120),
        "exit_code": 0
    })
    .to_string();
    let shell_args_1 = r#"{"command":"cargo check --tests"}"#;
    let shell_args_2 = r#"{"command":"cargo test --lib"}"#;
    let cut_sh_1 = truncate_result("shell_exec", shell_args_1, &shell_payload, 160);
    let cut_sh_2 = truncate_result("shell_exec", shell_args_2, &shell_payload, 140);

    let mut msgs = vec![
        Message::system("system prompt"),
        Message::user("inspect files and build outputs"),
        native_call(
            "r_a",
            "file_read",
            serde_json::json!({"path": "src/alpha.rs"}),
        ),
        Message::tool(cut_a, "r_a"),
        native_call(
            "r_b",
            "file_read",
            serde_json::json!({"path": "src/beta.rs"}),
        ),
        Message::tool(cut_b, "r_b"),
        native_call(
            "s_1",
            "shell_exec",
            serde_json::json!({"command": "cargo check --tests"}),
        ),
        Message::tool(cut_sh_1, "s_1"),
        native_call(
            "s_2",
            "shell_exec",
            serde_json::json!({"command": "cargo test --lib"}),
        ),
        Message::tool(cut_sh_2, "s_2"),
    ];

    let before_total = estimate_messages_tokens(&msgs);
    let before_each: Vec<usize> = msgs
        .iter()
        .map(crate::token_count::estimate_message_tokens)
        .collect();

    relabel_partial_budget_cuts(&mut msgs);

    let after_total = estimate_messages_tokens(&msgs);
    assert!(
        after_total <= before_total,
        "relabel_partial_budget_cuts grew total message tokens from {before_total} to {after_total}"
    );
    for (idx, (msg, &before_tok)) in msgs.iter().zip(before_each.iter()).enumerate() {
        let after_tok = crate::token_count::estimate_message_tokens(msg);
        assert!(
            after_tok <= before_tok,
            "message[{idx}] grew from {before_tok} to {after_tok} tokens on relabel: {}",
            msg.content.text()
        );
    }

    for idx in [3usize, 5, 7, 9] {
        let parsed: serde_json::Value = serde_json::from_str(msgs[idx].content.text())
            .expect("relabeled truncated payload must stay valid JSON");
        let note = parsed["note"].as_str().unwrap();
        assert!(
            note.contains("partially trimmed toward the context budget (budget still exceeded)")
                && !note.contains("cut to fit the context budget"),
            "message[{idx}] must carry honest partial-trim note: {note}"
        );
        if idx == 3 || idx == 5 {
            let content = parsed["content"].as_str().unwrap();
            let range = parsed["shown_line_range"].as_array().unwrap();
            if range.is_empty() {
                assert!(content.is_empty());
            } else {
                let start = range[0].as_u64().unwrap() as usize;
                let end = range[1].as_u64().unwrap() as usize;
                assert_eq!(content.split('\n').count(), end - start + 1);
            }
        }
    }
}

#[test]
fn stage6_truncate_result_trims_outline_symbols_sets_omitted_and_drops_every_item_wording() {
    let source = c24_context_source();
    let symbols = symbol_digest(&source, 1);
    let lines: Vec<String> = symbols
        .iter()
        .map(|(n, s)| format!("{n}: {}", compact_symbol(s)))
        .collect();
    let total_syms = lines.len();
    let args = r#"{"path":"src/agent/context.rs"}"#;

    for marker_key in [OUTLINE_REREAD_KEY, "unchanged_since_step"] {
        let mut outline_payload = serde_json::json!({
            "path": "src/agent/context.rs",
            "content_returned": false,
            "content_in_context": false,
            "total_lines": source.lines().count(),
            "prior_shown_line_range": [1, 189],
            "note": "NO file content is returned by this read. `src/agent/context.rs` is unchanged since your whole-file read at turn 1. `symbols` is its outline: every item with its line number.",
            "symbols": lines,
            "symbols_form": "kind and name only; signatures elided",
        });
        outline_payload[marker_key] = serde_json::json!(1);
        let payload_str = outline_payload.to_string();

        let tight_budget = 160usize;
        let cut = truncate_result("file_read", args, &payload_str, tight_budget);
        let bisect = truncate_result_bisect("file_read", args, &payload_str, tight_budget);
        assert_eq!(
            cut, bisect,
            "truncate_result and truncate_result_bisect must agree on outline payload ({marker_key})"
        );
        let cut_tokens = estimate_content_tokens(&cut);
        assert!(
            cut_tokens <= tight_budget,
            "truncated outline ({cut_tokens}) exceeded {tight_budget}: {cut}"
        );
        let v: serde_json::Value = serde_json::from_str(&cut).expect("valid JSON");
        assert_eq!(v[COMPACTED_RESULT_KEY], "truncated");
        assert!(
            v.get("head").is_none(),
            "must not fall back to raw head cut: {v}"
        );
        assert_eq!(v[marker_key], 1);
        let kept = v["symbols"].as_array().expect("symbols array").len();
        let omitted = v["symbols_omitted"].as_u64().expect("symbols_omitted set") as usize;
        assert!(
            omitted > 0 && kept < total_syms,
            "kept={kept}, omitted={omitted}"
        );
        assert_eq!(kept + omitted, total_syms);
        let note = v["note"].as_str().unwrap();
        assert!(!note.contains("every item"), "{note}");
        assert!(!note.contains("whole-file read"), "{note}");

        // End-to-end stage-6 compaction when the latest tool result is an oversized outline payload.
        let mut msgs = vec![
            Message::system("sys"),
            Message::user("inspect context.rs"),
            native_call(
                "o_latest",
                "file_read",
                serde_json::json!({"path": "src/agent/context.rs"}),
            ),
            Message::tool(payload_str.clone(), "o_latest"),
        ];
        let before = estimate_messages_tokens(&msgs);
        let target_budget = before - 80;
        let report = compact_tool_results_to_budget(
            &mut msgs,
            target_budget,
            RECENT_RESULTS_KEPT_INTACT,
            stub_token_budget(target_budget),
            &|_| None,
        )
        .expect("stage 6 must shrink oversized outline");
        assert_eq!(report.truncated, vec!["file_read src/agent/context.rs"]);
        assert!(estimate_messages_tokens(&msgs) <= target_budget);
        let stage6_v: serde_json::Value =
            serde_json::from_str(msgs[3].content.text()).expect("valid stage-6 outline JSON");
        assert!(stage6_v.get("head").is_none(), "{stage6_v}");
        assert!(
            stage6_v["symbols_omitted"].as_u64().unwrap() > 0,
            "{stage6_v}"
        );
        let stage6_note = stage6_v["note"].as_str().unwrap();
        assert!(!stage6_note.contains("every item"), "{stage6_note}");
        assert!(!stage6_note.contains("whole-file read"), "{stage6_note}");
    }
}

#[test]
fn delivered_file_read_span_and_stubs_clamp_short_body_and_inflated_shown_range() {
    let short = serde_json::json!({
        "content": "l1\nl2\nl3",
        "total_lines": 12
    });
    let span_short = delivered_file_read_span(&serde_json::json!({"path": "src/s.rs"}), &short)
        .expect("delivers clamped span");
    assert_eq!(span_short.presence_range, Some((1, 3)));
    assert_eq!(span_short.ledger_range, Some((1, 3)));
    assert!(!span_short.whole_file);

    let stub_short: serde_json::Value = serde_json::from_str(&build_stub(
        "file_read",
        r#"{"path":"src/s.rs"}"#,
        &short.to_string(),
        350,
        None,
    ))
    .unwrap();
    assert_eq!(stub_short["line_range"], serde_json::json!([1, 3]));
    assert!(stub_short.get("whole_read").is_none(), "{stub_short}");

    let shown = serde_json::json!({
        "content": "x",
        "total_lines": 900,
        "shown_line_range": [1, 300]
    });
    let span_shown = delivered_file_read_span(&serde_json::json!({"path": "src/b.rs"}), &shown)
        .expect("delivers clamped shown span");
    assert_eq!(span_shown.presence_range, Some((1, 1)));
    assert_eq!(span_shown.ledger_range, Some((1, 1)));
    assert!(!span_shown.whole_file);

    let stub_shown: serde_json::Value = serde_json::from_str(&build_stub(
        "file_read",
        r#"{"path":"src/b.rs"}"#,
        &shown.to_string(),
        350,
        None,
    ))
    .unwrap();
    assert_eq!(stub_shown["line_range"], serde_json::json!([1, 1]));
    assert!(stub_shown.get("whole_read").is_none(), "{stub_shown}");
}
