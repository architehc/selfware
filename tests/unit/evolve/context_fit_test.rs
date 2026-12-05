use std::fs;

use selfware::evolve::context_fit::{fit_tier, FitBudget, RequestedMode, TierMeasurer};
use selfware::evolve::{ContextMode, Graph, Node};

/// One Rust file whose Full > Compact > Lite, with an inline test block so
/// FullExtended > Full. Bodies are large enough that the comment-stripped
/// Compact projection outweighs the signature-only Lite skeleton.
const ALPHA_RS: &str = r#"
//! Module doc comment that compact strips.
//! A second line of module docs to pad the comment overhead.

use std::collections::HashMap;

/// Doc comment on a public function.
pub fn alpha_one(x: usize) -> usize {
    // line comment explaining the arithmetic below
    let mut acc = x + 1;
    // accumulate over a small range so the body has real weight
    for i in 0..x {
        acc += i * 2;
        acc = acc % 1024;
    }
    acc * 2
}

/// Another documented helper with a match-heavy body.
pub fn alpha_two(s: &str) -> String {
    // classify the input length, then build the output string
    let label = match s.len() {
        0 => "empty",
        1..=4 => "short",
        5..=12 => "medium",
        _ => "long",
    };
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
        }
    }
    format!("{label}:{out}!")
}

/// Count words per line into a map; body is pure logic, no comments survive.
pub fn alpha_three(lines: &[&str]) -> HashMap<usize, usize> {
    let mut counts = HashMap::new();
    for (idx, line) in lines.iter().enumerate() {
        let words = line.split_whitespace().count();
        counts.insert(idx, words);
    }
    counts
}

/// Extra signature so the Lite skeleton outweighs the two-card Map.
pub fn alpha_four(flag: bool) -> Option<&'static str> {
    if flag {
        Some("yes")
    } else {
        None
    }
}

/// Another signature-only entry for the skeleton.
pub fn alpha_five(values: &[u64]) -> u64 {
    values.iter().copied().sum()
}

/// And one more, keeping the measured Lite > Map margin comfortable.
pub fn alpha_six(input: &str, times: usize) -> String {
    input.repeat(times)
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_works() {
        assert_eq!(super::alpha_one(1), 4);
    }
}
"#;

fn fixture() -> (tempfile::TempDir, Graph) {
    let dir = tempfile::tempdir().unwrap();
    let src_dir = dir.path().join("src");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("alpha.rs"), ALPHA_RS).unwrap();

    let mut code = Node::code("crate::alpha", "src/alpha.rs");
    code.tokens = selfware::token_count::estimate_content_tokens(ALPHA_RS);
    let test_block = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn it_works() {\n        assert_eq!(super::alpha_one(1), 4);\n    }\n}\n";
    code.inline_test_tokens = selfware::token_count::estimate_content_tokens(test_block);
    code.inline_test_ranges = 1;

    let mut test_node = Node::code("crate::alpha_tests", "src/alpha.rs");
    test_node.layer = selfware::evolve::NodeLayer::Test;
    test_node.tokens = code.inline_test_tokens;

    (
        dir,
        Graph {
            nodes: vec![code, test_node],
            edges: vec![],
        },
    )
}

fn budget_for(tokens: usize) -> FitBudget {
    // fit_ratio 1.0 and zero reserve so `usable()` is exactly `tokens`.
    FitBudget {
        context_length: tokens,
        output_reserve: 0,
        fit_ratio: 1.0,
    }
}

#[test]
fn fit_tier_picks_richest_tier_that_fits() {
    let (dir, graph) = fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());

    let full_extended = measurer.measure(&ContextMode::FullExtended);
    let full = measurer.measure(&ContextMode::Full);
    let compact = measurer.measure(&ContextMode::Compact);
    let lite = measurer.measure(&ContextMode::Lite);
    let map = measurer.measure(&ContextMode::Map);

    // Measured tiers are strictly ordered on this fixture.
    assert!(full_extended > full, "{full_extended} > {full}");
    assert!(full > compact, "{full} > {compact}");
    assert!(compact > lite, "{compact} > {lite}");
    assert!(lite > map, "{lite} > {map}");

    // Budget between full and full_extended resolves to Full.
    let outcome = fit_tier(&measurer, &budget_for(full));
    assert_eq!(outcome.mode, ContextMode::Full);
    assert!(outcome.fits);

    // Budget between lite and compact resolves to Lite.
    let outcome = fit_tier(&measurer, &budget_for(lite));
    assert_eq!(outcome.mode, ContextMode::Lite);
    assert!(outcome.fits);
}

#[test]
fn fit_tier_falls_to_map_with_fits_false_when_nothing_fits() {
    let (dir, graph) = fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());
    let outcome = fit_tier(&measurer, &budget_for(1));
    assert_eq!(outcome.mode, ContextMode::Map);
    assert!(!outcome.fits, "even Map exceeds a 1-token budget");
    assert!(outcome.measured_tokens > outcome.budget_tokens);
}

#[test]
fn fit_tier_short_circuits_io_when_full_fits() {
    let (dir, graph) = fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());
    let _full = measurer.measure(&ContextMode::Full);
    let reads_before = measurer.io_reads();
    let outcome = fit_tier(&measurer, &budget_for(usize::MAX));
    assert_eq!(outcome.mode, ContextMode::FullExtended);
    assert_eq!(
        measurer.io_reads(),
        reads_before,
        "FullExtended/Full are scan-time counts; no file I/O expected"
    );
}

#[test]
fn fit_budget_usable_subtracts_reserve_and_applies_ratio() {
    let budget = FitBudget::new(100_000, 65_536, 0.70);
    // output_reserve = min(65_536, 100_000/4) = 25_000; usable = 75_000 * 0.70
    assert_eq!(budget.output_reserve, 25_000);
    assert_eq!(budget.usable(), 52_500);
}

#[test]
fn requested_mode_parse_accepts_auto_and_tiers() {
    assert_eq!(RequestedMode::parse("auto").unwrap(), RequestedMode::Auto);
    assert_eq!(
        RequestedMode::parse("lite").unwrap(),
        RequestedMode::Fixed(ContextMode::Lite)
    );
    assert_eq!(
        RequestedMode::parse("full_extended").unwrap(),
        RequestedMode::Fixed(ContextMode::FullExtended)
    );
    assert!(RequestedMode::parse("bogus").is_err());
}

const WORKER_PY: &str = r#"def compute_answer(seed):
    # walk a small range so the body has real weight
    acc = seed + 1
    for i in range(seed):
        acc += i * 2
        acc = acc % 1024
    return acc


def render_label(name):
    return f"label:{name}!"
"#;

/// Mixed Rust + Python fixture: one .rs node (Lite projects it to a
/// skeleton) and one .py Code node (Lite ships it verbatim — no skeleton
/// exists for Python).
fn mixed_fixture() -> (tempfile::TempDir, Graph) {
    let (dir, mut graph) = fixture();
    fs::write(dir.path().join("src/worker.py"), WORKER_PY).unwrap();
    let mut worker = Node::code("crate::worker.py", "src/worker.py");
    worker.tokens = selfware::token_count::estimate_content_tokens(WORKER_PY);
    // Keep only the production .rs node; the Test-layer twin is irrelevant
    // to this measurement.
    graph.nodes.retain(|node| node.id == "crate::alpha");
    graph.nodes.push(worker);
    (dir, graph)
}

#[test]
fn lite_measures_non_rust_code_nodes_at_full_tokens_matching_shipped_verbatim() {
    let (dir, graph) = mixed_fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());
    let measured = measurer.measure(&ContextMode::Lite);

    let skeleton =
        selfware::evolve::extract_rust_skeleton(std::path::Path::new("src/alpha.rs"), ALPHA_RS)
            .token_count;
    let worker_tokens = selfware::token_count::estimate_content_tokens(WORKER_PY);
    assert_eq!(
        measured,
        skeleton + worker_tokens,
        "Lite ships the .py node verbatim, so the measurer must count full \
         tokens for it — not the 0.18 signature fraction"
    );

    // And the shipped envelope must match the measurement token-for-token.
    let included: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let envelope =
        selfware::evolve::build_envelope(&graph, &ContextMode::Lite, &included, "rev", |rel| {
            std::fs::read_to_string(dir.path().join(rel)).ok()
        });
    let worker_doc = envelope
        .documents
        .iter()
        .find(|doc| doc.path == "src/worker.py")
        .expect("Lite must not drop a non-Rust Code node");
    assert_eq!(worker_doc.content, WORKER_PY, "Lite ships .py verbatim");
    assert_eq!(envelope.total_tokens, measured);
}

#[test]
fn full_envelope_includes_non_rust_code_nodes_verbatim() {
    let (dir, graph) = mixed_fixture();
    let included: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let envelope =
        selfware::evolve::build_envelope(&graph, &ContextMode::Full, &included, "rev", |rel| {
            std::fs::read_to_string(dir.path().join(rel)).ok()
        });
    let worker_doc = envelope
        .documents
        .iter()
        .find(|doc| doc.path == "src/worker.py")
        .expect("Full must include the .py Code node");
    assert_eq!(worker_doc.content, WORKER_PY);
}

#[test]
fn auto_fit_on_mixed_fixture_uses_the_aligned_lite_measurement() {
    let (dir, graph) = mixed_fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());

    // A budget that fits verbatim-.py Lite must resolve to Lite; one that
    // only fits the old 0.18 underestimate must NOT (that was the bug:
    // auto-fit picked Lite, then the shipped verbatim content overflowed).
    let lite = measurer.measure(&ContextMode::Lite);
    let understated = lite - selfware::token_count::estimate_content_tokens(WORKER_PY)
        + (selfware::token_count::estimate_content_tokens(WORKER_PY) as f64 * 0.18).round()
            as usize;

    let outcome = fit_tier(&measurer, &budget_for(lite));
    assert_eq!(outcome.mode, ContextMode::Lite);
    assert!(outcome.fits);

    let outcome = fit_tier(&measurer, &budget_for(understated));
    assert_ne!(
        outcome.mode,
        ContextMode::Lite,
        "a budget below the real Lite cost must not pick Lite"
    );
}

#[test]
fn tier_measurer_surfaces_used_fallback_when_node_source_is_unreadable() {
    let (dir, graph) = fixture();
    let measurer = TierMeasurer::new(&graph, dir.path());
    let (_, lite_fb) = measurer.measure_with_fallback(&ContextMode::Lite);
    let (_, compact_fb) = measurer.measure_with_fallback(&ContextMode::Compact);
    assert!(!lite_fb, "readable fixture must not set used_fallback");
    assert!(!compact_fb, "readable fixture must not set used_fallback");

    let measured_outcome = fit_tier(&measurer, &budget_for(measurer.measure(&ContextMode::Lite)));
    assert!(!measured_outcome.used_fallback);
    assert_eq!(
        measured_outcome.exact_measured_tokens(),
        Some(measured_outcome.measured_tokens)
    );

    // Graph referencing an unreadable/missing .rs file -> fractional fallback is flagged.
    let empty_dir = tempfile::tempdir().unwrap();
    let mut missing = Node::code("crate::missing", "src/missing.rs");
    missing.tokens = 1000;
    let missing_graph = Graph {
        nodes: vec![missing],
        edges: vec![],
    };
    let fb_measurer = TierMeasurer::new(&missing_graph, empty_dir.path());
    let (fb_lite, fb_flag) = fb_measurer.measure_with_fallback(&ContextMode::Lite);
    assert_eq!(fb_lite, 180);
    assert!(
        fb_flag,
        "fractional fallback on missing source must set used_fallback"
    );

    let fb_outcome = fit_tier(&fb_measurer, &budget_for(500));
    assert_eq!(fb_outcome.mode, ContextMode::Lite);
    assert!(fb_outcome.used_fallback);
    assert!(
        !fb_outcome.fits,
        "fallback-tainted tier must never report fits=true"
    );
    assert_eq!(fb_outcome.exact_measured_tokens(), None);
}

#[test]
fn fit_budget_from_measured_overhead_honors_unpinned_vs_explicit_ratio() {
    // Unpinned: context_length - min(max_tokens, context_length / 2) - overhead_tokens
    let measured = FitBudget::from_measured_overhead(100_000, 40_000, 1_500, None);
    assert_eq!(measured.usable(), 58_500);

    // Pinned ratio delegates directly to FitBudget::new
    let pinned = FitBudget::from_measured_overhead(100_000, 65_536, 1_500, Some(0.70));
    assert_eq!(pinned, FitBudget::new(100_000, 65_536, 0.70));
    assert_eq!(pinned.usable(), 52_500);

    // EvolveServer::with_config with non-empty ConfigSources and Default context_fit_ratio
    // activates FitBudget::from_measured_overhead rather than 0.70 heuristic.
    let (dir, graph) = fixture();
    let mut loaded_cfg = selfware::config::Config {
        context_length: 100_000,
        max_tokens: 10_000,
        context_mode: "auto".to_string(),
        ..Default::default()
    };
    loaded_cfg
        .sources
        .set("context_fit_ratio", selfware::config::ConfigSource::Default);
    let server = selfware::evolve::EvolveServer::with_config(graph, dir.path(), &loaded_cfg)
        .expect("server with Default provenance");
    assert!(!server.session_token().is_empty());
}

#[test]
fn tier_measurer_flags_fallback_on_incomplete_map_unreadable_non_rust_and_unreadable_aux() {
    let empty_dir = tempfile::tempdir().unwrap();
    let mut non_rust = Node::code("crate::cfg", "config.toml");
    non_rust.tokens = 300;
    let mut aux = Node::code("crate::aux", "docs/missing.md");
    aux.layer = selfware::evolve::NodeLayer::Auxiliary;
    aux.tokens = 900;
    let graph = Graph {
        nodes: vec![non_rust, aux],
        edges: vec![],
    };
    let measurer = TierMeasurer::new(&graph, empty_dir.path());

    let (_, lite_fb) = measurer.measure_with_fallback(&ContextMode::Lite);
    assert!(
        lite_fb,
        "unreadable non-.rs node in Lite must set used_fallback"
    );

    let (custom_tokens, custom_fb) = measurer.measure_with_fallback(&ContextMode::Custom);
    assert!(
        custom_fb,
        "unreadable Auxiliary node in Custom must set used_fallback"
    );
    assert_eq!(
        custom_tokens, 300,
        "unreadable Auxiliary node must not add unmeasured n.tokens (900) to Custom total"
    );

    let (_, map_fb) = measurer.measure_with_fallback(&ContextMode::Map);
    assert!(
        map_fb,
        "incomplete Map with unreadable Code node must set used_fallback"
    );
    let map_fit = fit_tier(&measurer, &budget_for(200));
    assert_eq!(map_fit.mode, ContextMode::Map);
    assert!(!map_fit.fits, "incomplete Map must never report fits=true");
}
