//! Host Micro-Benchmark for Pure-Rust BERT-Style Discrete Masked Diffusion (`d = 128`).
//!
//! Measures host CPU latency (`p50`/`p95` `us` and `ms`), `us/token`, effective parallel
//! tokens/sec, exact weight + activation byte footprints (`0 B` KV cache), unmasking trajectory,
//! Shannon entropy reduction, and slot-fill alignment across `K in [1, 2, 4, 8]` steps on
//! 5 mobile Speech-IDE tasks. Compares side-by-side against [`JepaNextStepPredictor`] on the
//! exact same scenarios and reports code-verified architectural specs for pinned autoregressive
//! GGUFs (`FunctionGemma-270M`, `LFM3-1.7B`) with zero fabricated mobile device numbers.

#![deny(missing_docs)]

use std::env;
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use selfware_mobile::engine::detect_cpu_isa;
use selfware_mobile::jepa_predictor::{
    JepaContextInput, JepaNextStepPredictor, JEPA_LATENT_DIM, JEPA_NEURAL_HIDDEN_DIM,
};
use selfware_mobile::masked_diffusion::{
    encode_voice_prompt_template, token_id_by_name, DiffusionDenoiseResult, MaskedDiffusionModel,
    DIFFUSION_FFN_DIM, DIFFUSION_HEAD_DIM, DIFFUSION_HIDDEN_DIM, DIFFUSION_MAX_FOOTPRINT_BYTES,
    DIFFUSION_MAX_SEQ_LEN, DIFFUSION_NUM_HEADS, DIFFUSION_NUM_LAYERS, DIFFUSION_VOCAB_SIZE,
    MASK_TOKEN_ID, WEIGHT_INIT_MODE,
};
use selfware_mobile::privacy::{find_pinned_model, PrivacyLedger, PrivacyMode};
use selfware_mobile::voice_router::{
    probe_host_device_profile, TIER1_ROUTER_MODEL_ID, TIER2_BUILDER_MODEL_ID,
    TIER2_SLQ_BUILDER_MODEL_ID,
};

struct CliArgs {
    json_out: Option<PathBuf>,
    iters: usize,
    warmup: usize,
}

fn parse_args() -> Result<CliArgs, String> {
    let default_iters = if cfg!(debug_assertions) { 20 } else { 100 };
    let default_warmup = if cfg!(debug_assertions) { 2 } else { 10 };
    let mut args = CliArgs {
        json_out: None,
        iters: default_iters,
        warmup: default_warmup,
    };
    let raw: Vec<String> = env::args().skip(1).collect();
    let mut i = 0usize;
    while i < raw.len() {
        match raw[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: masked_diffusion_bench [--json-out <PATH>] [--iters <N>] [--warmup <N>]\n\
                     \n\
                     Options:\n\
                       --json-out <PATH>  Write structured JSON report to <PATH>\n\
                       --iters <N>        Timed iterations per (scenario, K) pair (default: 100 release / 20 debug)\n\
                       --warmup <N>       Warmup iterations per (scenario, K) pair (default: 10 release / 2 debug)\n\
                       -h, --help         Show this help message"
                );
                std::process::exit(0);
            }
            "--json-out" => {
                i += 1;
                let path = raw
                    .get(i)
                    .ok_or_else(|| "--json-out requires a path argument".to_string())?;
                args.json_out = Some(PathBuf::from(path));
            }
            "--iters" => {
                i += 1;
                let val = raw
                    .get(i)
                    .ok_or_else(|| "--iters requires an integer argument".to_string())?;
                args.iters = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --iters value: {val}"))?
                    .max(1);
            }
            "--warmup" => {
                i += 1;
                let val = raw
                    .get(i)
                    .ok_or_else(|| "--warmup requires an integer argument".to_string())?;
                args.warmup = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --warmup value: {val}"))?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(args)
}

struct BenchScenario {
    name: &'static str,
    task_kind: &'static str,
    transcript: &'static str,
    prompt_tokens: Vec<u32>,
    reference_masked_tokens: Vec<u32>,
    jepa_widgets: &'static [&'static str],
    jepa_actions: &'static [&'static str],
    jepa_record_count: usize,
    jepa_theme_hex: Option<&'static str>,
}

fn tok(name: &str) -> u32 {
    token_id_by_name(name).unwrap_or_else(|| panic!("missing vocab token: {name}"))
}

fn build_scenarios() -> Vec<BenchScenario> {
    vec![
        BenchScenario {
            name: "migraine_slot_fill",
            task_kind: "slot_filling",
            transcript: "Build me a private migraine tracker with pain slider and trend chart",
            prompt_tokens: encode_voice_prompt_template(
                "Build me a private migraine tracker with pain slider and trend chart",
                3,
                2,
                2,
            ),
            reference_masked_tokens: vec![
                tok("ui:Slider"),
                tok("ui:LineChart"),
                tok("ui:Checklist"),
                tok("act:AppendRecord"),
                tok("act:ComputeSummary"),
                tok("guard:ForbidNetworkEgress"),
                tok("guard:RequireLocalStorageOnly"),
            ],
            jepa_widgets: &["VStack", "Form", "Slider"],
            jepa_actions: &["AppendRecord"],
            jepa_record_count: 3,
            jepa_theme_hex: Some("#6D28D9"),
        },
        BenchScenario {
            name: "pomodoro_ast_draft",
            task_kind: "ast_synthesis",
            transcript: "Create a 25 minute pomodoro focus sprint timer",
            prompt_tokens: encode_voice_prompt_template(
                "Create a 25 minute pomodoro focus sprint timer",
                3,
                2,
                2,
            ),
            reference_masked_tokens: vec![
                tok("ui:Timer"),
                tok("ui:ProgressBar"),
                tok("ui:Metric"),
                tok("act:AppendRecord"),
                tok("act:ComputeSummary"),
                tok("guard:ForbidNetworkEgress"),
                tok("guard:RequireLocalStorageOnly"),
            ],
            jepa_widgets: &["VStack", "Timer", "Button"],
            jepa_actions: &["AppendRecord", "SpeakText"],
            jepa_record_count: 5,
            jepa_theme_hex: Some("#0284C7"),
        },
        BenchScenario {
            name: "budget_expense_slots",
            task_kind: "slot_filling",
            transcript: "Create a private budget and expense tracker",
            prompt_tokens: encode_voice_prompt_template(
                "Create a private budget and expense tracker",
                3,
                2,
                2,
            ),
            reference_masked_tokens: vec![
                tok("ui:NumberInput"),
                tok("ui:BarChart"),
                tok("ui:SearchBar"),
                tok("act:AppendRecord"),
                tok("act:ComputeSummary"),
                tok("guard:ForbidNetworkEgress"),
                tok("guard:RequireLocalStorageOnly"),
            ],
            jepa_widgets: &["VStack", "Form", "NumberInput", "List"],
            jepa_actions: &["AppendRecord", "ComputeSummary"],
            jepa_record_count: 14,
            jepa_theme_hex: Some("#6D28D9"),
        },
        BenchScenario {
            name: "hydration_habit_edit",
            task_kind: "ast_synthesis",
            transcript: "Edit my hydration habit tracker with daily goal progress",
            prompt_tokens: encode_voice_prompt_template(
                "Edit my hydration habit tracker with daily goal progress",
                3,
                2,
                2,
            ),
            reference_masked_tokens: vec![
                tok("ui:ProgressBar"),
                tok("ui:Metric"),
                tok("ui:Toggle"),
                tok("act:AppendRecord"),
                tok("act:ComputeSummary"),
                tok("guard:ForbidNetworkEgress"),
                tok("guard:RequireLocalStorageOnly"),
            ],
            jepa_widgets: &["VStack", "ProgressBar", "Metric"],
            jepa_actions: &["AppendRecord", "IncrementField"],
            jepa_record_count: 7,
            jepa_theme_hex: None,
        },
        BenchScenario {
            name: "voice_clause_parallel",
            task_kind: "clause_drafting",
            transcript: "Create a private workout and recovery journal with local export",
            prompt_tokens: encode_voice_prompt_template(
                "Create a private workout and recovery journal with local export",
                4,
                3,
                2,
            ),
            reference_masked_tokens: vec![
                tok("ui:Form"),
                tok("ui:LineChart"),
                tok("ui:Metric"),
                tok("ui:DatePicker"),
                tok("act:AppendRecord"),
                tok("act:ComputeSummary"),
                tok("act:ExportLocalFile"),
                tok("guard:ForbidNetworkEgress"),
                tok("guard:RequireLocalStorageOnly"),
            ],
            jepa_widgets: &["VStack", "Form", "LineChart"],
            jepa_actions: &["AppendRecord", "ExportLocalFile"],
            jepa_record_count: 9,
            jepa_theme_hex: Some("#0F172A"),
        },
    ]
}

#[derive(Debug, Serialize)]
struct ScenarioStepMetric {
    scenario: String,
    task_kind: String,
    steps_k: usize,
    seq_len: usize,
    initial_mask_count: usize,
    final_unmasked_count: usize,
    unmask_fraction: f32,
    weight_bytes: usize,
    activation_bytes: usize,
    kv_cache_bytes: usize,
    total_footprint_bytes: usize,
    total_p50_us: f64,
    total_p95_us: f64,
    total_mean_us: f64,
    total_p50_ms: f64,
    per_step_p50_us: f64,
    us_per_masked_token: f64,
    us_per_seq_token: f64,
    effective_parallel_tps: f64,
    seq_tps: f64,
    target_token_accuracy: f64,
    slot_set_recall: f64,
    mean_confidence: f32,
    step1_entropy_nats: f32,
    final_entropy_nats: f32,
    entropy_reduction_nats: f32,
    weight_init_mode: String,
    predicted_masked_tokens: Vec<String>,
}

#[derive(Debug, Serialize)]
struct KSummaryRow {
    steps_k: usize,
    mean_p50_us: f64,
    mean_p95_us: f64,
    mean_p50_ms: f64,
    mean_per_step_us: f64,
    mean_us_per_seq_token: f64,
    mean_us_per_masked_token: f64,
    mean_effective_parallel_tps: f64,
    mean_seq_tps: f64,
    mean_target_token_accuracy: f64,
    mean_slot_set_recall: f64,
    mean_confidence: f32,
    mean_entropy_reduction_nats: f32,
}

#[derive(Debug, Serialize)]
struct JepaSideBySideRow {
    scenario: String,
    p50_us: f64,
    p95_us: f64,
    weight_bytes: usize,
    generated_tokens: usize,
    latent_dim: usize,
    top_chip: String,
    diffusion_k4_p50_us: f64,
    latency_ratio_k4_vs_jepa: f64,
    footprint_ratio_diffusion_vs_jepa: f64,
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn evaluate_accuracy(
    prompt: &[u32],
    res: &DiffusionDenoiseResult,
    reference: &[u32],
) -> (f64, f64) {
    let mut masked_preds = Vec::new();
    for (idx, &orig) in prompt.iter().enumerate() {
        if orig == MASK_TOKEN_ID {
            masked_preds.push(res.tokens[idx]);
        }
    }
    if masked_preds.is_empty() || reference.is_empty() {
        return (1.0, 1.0);
    }
    let n = masked_preds.len().min(reference.len());
    let exact_matches = (0..n).filter(|&i| masked_preds[i] == reference[i]).count();
    let set_matches = reference
        .iter()
        .filter(|&&r| masked_preds.contains(&r))
        .count();
    (
        (exact_matches as f64) / (n as f64),
        (set_matches as f64) / (reference.len() as f64),
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = parse_args().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

    let ledger = PrivacyLedger::default();
    assert_eq!(ledger.cloud_bytes_sent, 0);
    assert!(ledger.is_airgapped());

    let host_profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
    let cpu_isa = format!("{:?}", detect_cpu_isa());
    let build_profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let diffusion = MaskedDiffusionModel::global();
    let jepa = JepaNextStepPredictor::global();
    let weight_bytes = diffusion.weight_footprint_bytes();
    assert!(
        weight_bytes <= DIFFUSION_MAX_FOOTPRINT_BYTES,
        "diffusion weight footprint {weight_bytes} exceeded 512 KiB"
    );

    let scenarios = build_scenarios();
    let k_values = [1usize, 2, 4, 8];
    let mut all_metrics = Vec::new();

    for scenario in &scenarios {
        let masked_indices: Vec<usize> = scenario
            .prompt_tokens
            .iter()
            .enumerate()
            .filter_map(|(idx, &t)| (t == MASK_TOKEN_ID).then_some(idx))
            .collect();

        for &k in &k_values {
            for _ in 0..cli.warmup {
                let res = diffusion.denoise_steps(black_box(&scenario.prompt_tokens), k)?;
                black_box(res);
            }

            let mut times_us = Vec::with_capacity(cli.iters);
            let mut last_res = None;
            for _ in 0..cli.iters {
                let t0 = Instant::now();
                let res = diffusion.denoise_steps(black_box(&scenario.prompt_tokens), k)?;
                let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
                black_box(&res);
                times_us.push(elapsed_us);
                last_res = Some(res);
            }
            times_us.sort_by(|a, b| a.total_cmp(b));
            let res = last_res.expect("at least 1 timed iteration");

            let total_p50_us = percentile_sorted(&times_us, 0.50);
            let total_p95_us = percentile_sorted(&times_us, 0.95);
            let total_mean_us = times_us.iter().sum::<f64>() / (times_us.len() as f64);
            let seq_len = scenario.prompt_tokens.len();
            let mask_cnt = res.initial_masked_count.max(1);
            let per_step_p50_us = total_p50_us / (k as f64);
            let us_per_masked_token = total_p50_us / (mask_cnt as f64);
            let us_per_seq_token = total_p50_us / (seq_len as f64);
            let effective_parallel_tps =
                (mask_cnt as f64) / ((total_p50_us / 1_000_000.0).max(1e-9));
            let seq_tps = (seq_len as f64) / ((total_p50_us / 1_000_000.0).max(1e-9));

            let (target_token_accuracy, slot_set_recall) = evaluate_accuracy(
                &scenario.prompt_tokens,
                &res,
                &scenario.reference_masked_tokens,
            );
            let mean_confidence = if masked_indices.is_empty() {
                1.0
            } else {
                masked_indices
                    .iter()
                    .map(|&idx| res.confidences[idx])
                    .sum::<f32>()
                    / (masked_indices.len() as f32)
            };
            let predicted_masked_tokens: Vec<String> = masked_indices
                .iter()
                .map(|&idx| res.token_names[idx].clone())
                .collect();
            let final_unmasked_count = res
                .initial_masked_count
                .saturating_sub(res.step_traces.last().map_or(0, |t| t.remaining_masked));
            let unmask_fraction = res.step_traces.last().map_or(1.0, |t| t.unmask_fraction);

            all_metrics.push(ScenarioStepMetric {
                scenario: scenario.name.to_string(),
                task_kind: scenario.task_kind.to_string(),
                steps_k: k,
                seq_len,
                initial_mask_count: res.initial_masked_count,
                final_unmasked_count,
                unmask_fraction,
                weight_bytes,
                activation_bytes: res.activation_footprint_bytes,
                kv_cache_bytes: 0,
                total_footprint_bytes: weight_bytes + res.activation_footprint_bytes,
                total_p50_us,
                total_p95_us,
                total_mean_us,
                total_p50_ms: total_p50_us / 1_000.0,
                per_step_p50_us,
                us_per_masked_token,
                us_per_seq_token,
                effective_parallel_tps,
                seq_tps,
                target_token_accuracy,
                slot_set_recall,
                mean_confidence,
                step1_entropy_nats: res.step1_entropy_nats,
                final_entropy_nats: res.final_entropy_nats,
                entropy_reduction_nats: res.entropy_reduction_nats,
                weight_init_mode: res.weight_init_mode,
                predicted_masked_tokens,
            });
        }
    }

    // Aggregate summary per K
    let mut k_summary = Vec::new();
    for &k in &k_values {
        let rows: Vec<&ScenarioStepMetric> =
            all_metrics.iter().filter(|m| m.steps_k == k).collect();
        let n = rows.len() as f64;
        k_summary.push(KSummaryRow {
            steps_k: k,
            mean_p50_us: rows.iter().map(|r| r.total_p50_us).sum::<f64>() / n,
            mean_p95_us: rows.iter().map(|r| r.total_p95_us).sum::<f64>() / n,
            mean_p50_ms: rows.iter().map(|r| r.total_p50_ms).sum::<f64>() / n,
            mean_per_step_us: rows.iter().map(|r| r.per_step_p50_us).sum::<f64>() / n,
            mean_us_per_seq_token: rows.iter().map(|r| r.us_per_seq_token).sum::<f64>() / n,
            mean_us_per_masked_token: rows.iter().map(|r| r.us_per_masked_token).sum::<f64>() / n,
            mean_effective_parallel_tps: rows.iter().map(|r| r.effective_parallel_tps).sum::<f64>()
                / n,
            mean_seq_tps: rows.iter().map(|r| r.seq_tps).sum::<f64>() / n,
            mean_target_token_accuracy: rows.iter().map(|r| r.target_token_accuracy).sum::<f64>()
                / n,
            mean_slot_set_recall: rows.iter().map(|r| r.slot_set_recall).sum::<f64>() / n,
            mean_confidence: rows.iter().map(|r| r.mean_confidence).sum::<f32>()
                / (rows.len() as f32),
            mean_entropy_reduction_nats: rows.iter().map(|r| r.entropy_reduction_nats).sum::<f32>()
                / (rows.len() as f32),
        });
    }

    // Side-by-side JEPA benchmark on identical scenarios
    let neural_h = vec![0.18f32; JEPA_NEURAL_HIDDEN_DIM];
    let mut jepa_rows = Vec::new();
    let jepa_weight_bytes = jepa.weight_footprint_bytes();
    for scenario in &scenarios {
        let jepa_input = JepaContextInput {
            user_transcript: scenario.transcript,
            existing_widget_kinds: scenario.jepa_widgets,
            existing_action_kinds: scenario.jepa_actions,
            record_count: scenario.jepa_record_count,
            active_theme_hex: scenario.jepa_theme_hex,
            neural_hidden_state: Some(&neural_h),
        };
        for _ in 0..cli.warmup {
            let rep = jepa.predict(black_box(&jepa_input), 4);
            black_box(rep);
        }
        let mut times_us = Vec::with_capacity(cli.iters);
        let mut top_chip = String::new();
        let mut gen_tokens = 0usize;
        for _ in 0..cli.iters {
            let t0 = Instant::now();
            let rep = jepa.predict(black_box(&jepa_input), 4);
            let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            black_box(&rep);
            times_us.push(elapsed_us);
            gen_tokens = rep.generated_tokens;
            if let Some(first) = rep.suggestions.first() {
                top_chip = format!("{} ({:.2})", first.chip_label, first.confidence);
            }
        }
        times_us.sort_by(|a, b| a.total_cmp(b));
        let p50_us = percentile_sorted(&times_us, 0.50);
        let p95_us = percentile_sorted(&times_us, 0.95);
        let k4_p50_us = all_metrics
            .iter()
            .find(|m| m.scenario == scenario.name && m.steps_k == 4)
            .map_or(0.0, |m| m.total_p50_us);

        jepa_rows.push(JepaSideBySideRow {
            scenario: scenario.name.to_string(),
            p50_us,
            p95_us,
            weight_bytes: jepa_weight_bytes,
            generated_tokens: gen_tokens,
            latent_dim: JEPA_LATENT_DIM,
            top_chip,
            diffusion_k4_p50_us: k4_p50_us,
            latency_ratio_k4_vs_jepa: k4_p50_us / p50_us.max(1e-9),
            footprint_ratio_diffusion_vs_jepa: (weight_bytes as f64) / (jepa_weight_bytes as f64),
        });
    }

    // Code-verified architectural comparison rows for pinned AR GGUFs
    let ar_models: Vec<Value> = [
        TIER1_ROUTER_MODEL_ID,
        TIER2_BUILDER_MODEL_ID,
        TIER2_SLQ_BUILDER_MODEL_ID,
    ]
    .iter()
    .filter_map(|&id| find_pinned_model(id))
    .map(|m| {
        json!({
            "model_id": m.model_id,
            "quant_format": m.quant_format,
            "weight_bytes": m.size_bytes,
            "weight_mib": (m.size_bytes as f64) / (1024.0 * 1024.0),
            "weight_ratio_vs_diffusion": (m.size_bytes as f64) / (weight_bytes as f64),
            "kv_cache_policy": m.kv_precision,
            "steps_for_32_tokens": 32,
            "device_tok_per_s": Value::Null,
            "status": "not_measured_on_mobile_device"
        })
    })
    .collect();

    let report = json!({
        "benchmark": "masked_diffusion_host_microbench",
        "scope_note": "Host CPU micro-benchmark only. Mobile phone (iPhone / Solana Seeker / Android) tok/s, NPU/GPU latency, and energy are NOT measured or claimed here.",
        "host": {
            "os": env::consts::OS,
            "arch": env::consts::ARCH,
            "build_profile": build_profile,
            "cpu_isa": cpu_isa,
            "total_ram_mb": host_profile.total_ram_mb,
            "performance_cores": host_profile.performance_cores,
            "efficiency_cores": host_profile.efficiency_cores,
            "iters": cli.iters,
            "warmup": cli.warmup,
        },
        "privacy_ledger": {
            "privacy_mode": format!("{:?}", ledger.privacy_mode),
            "cloud_bytes_sent": ledger.cloud_bytes_sent,
            "on_device_voice_only": ledger.on_device_voice_only,
            "is_airgapped": ledger.is_airgapped(),
        },
        "model_architecture": {
            "hidden_dim": DIFFUSION_HIDDEN_DIM,
            "num_layers": DIFFUSION_NUM_LAYERS,
            "num_heads": DIFFUSION_NUM_HEADS,
            "head_dim": DIFFUSION_HEAD_DIM,
            "ffn_dim": DIFFUSION_FFN_DIM,
            "vocab_size": DIFFUSION_VOCAB_SIZE,
            "max_seq_len": DIFFUSION_MAX_SEQ_LEN,
            "parameter_count": diffusion.parameter_count(),
            "weight_footprint_bytes": weight_bytes,
            "weight_footprint_kib": (weight_bytes as f64) / 1024.0,
            "footprint_budget_bytes": DIFFUSION_MAX_FOOTPRINT_BYTES,
            "kv_cache_bytes": 0,
            "weight_init_mode": WEIGHT_INIT_MODE,
        },
        "k_scaling_summary": k_summary,
        "scenario_step_metrics": all_metrics,
        "jepa_side_by_side": jepa_rows,
        "ar_model_architectural_comparison": ar_models,
    });

    // Human-readable output
    println!("================================================================================");
    println!("Selfware Mobile — Masked Diffusion Host Micro-Benchmark (0 B Cloud Egress)");
    println!("================================================================================");
    println!(
        "Host: {} / {} | Profile: {} | CPU ISA: {} | RAM: {} MiB | P-cores: {} | E-cores: {}",
        env::consts::OS,
        env::consts::ARCH,
        build_profile,
        cpu_isa,
        host_profile.total_ram_mb,
        host_profile.performance_cores,
        host_profile.efficiency_cores
    );
    println!(
        "Privacy: {:?} | cloud_bytes_sent={} B | is_airgapped={}",
        ledger.privacy_mode,
        ledger.cloud_bytes_sent,
        ledger.is_airgapped()
    );
    println!(
        "Diffusion Model: d={}, L_max={}, V={}, layers={}, heads={}, ffn={} | params={} | weights={} B ({:.2} KiB <= 512 KiB) | KV=0 B | init={}",
        DIFFUSION_HIDDEN_DIM,
        DIFFUSION_MAX_SEQ_LEN,
        DIFFUSION_VOCAB_SIZE,
        DIFFUSION_NUM_LAYERS,
        DIFFUSION_NUM_HEADS,
        DIFFUSION_FFN_DIM,
        diffusion.parameter_count(),
        weight_bytes,
        (weight_bytes as f64) / 1024.0,
        WEIGHT_INIT_MODE
    );
    println!("Note: Host CPU measurements only; mobile phone tok/s and battery/energy are NOT measured here.\n");

    println!(
        "{:<4} | {:>10} | {:>10} | {:>8} | {:>10} | {:>11} | {:>12} | {:>8} | {:>8} | {:>9}",
        "K",
        "p50 (us)",
        "p95 (us)",
        "p50 (ms)",
        "step (us)",
        "us/mask_tok",
        "par_tok/s",
        "acc",
        "conf",
        "dH (nats)"
    );
    println!("{}", "-".repeat(114));
    for row in report["k_scaling_summary"].as_array().unwrap() {
        println!(
            "{:<4} | {:>10.2} | {:>10.2} | {:>8.3} | {:>10.2} | {:>11.2} | {:>12.0} | {:>8.3} | {:>8.3} | {:>9.3}",
            row["steps_k"].as_u64().unwrap(),
            row["mean_p50_us"].as_f64().unwrap(),
            row["mean_p95_us"].as_f64().unwrap(),
            row["mean_p50_ms"].as_f64().unwrap(),
            row["mean_per_step_us"].as_f64().unwrap(),
            row["mean_us_per_masked_token"].as_f64().unwrap(),
            row["mean_effective_parallel_tps"].as_f64().unwrap(),
            row["mean_target_token_accuracy"].as_f64().unwrap(),
            row["mean_confidence"].as_f64().unwrap(),
            row["mean_entropy_reduction_nats"].as_f64().unwrap(),
        );
    }

    println!("\nSide-by-Side vs JepaNextStepPredictor ({jepa_weight_bytes} B, 0 decode tokens):");
    println!(
        "{:<24} | {:>10} | {:>10} | {:>12} | {:>12} | Top JEPA Chip",
        "Scenario", "JEPA p50", "Diff K4 p50", "K4/JEPA Lat", "Wt Ratio"
    );
    println!("{}", "-".repeat(96));
    for row in report["jepa_side_by_side"].as_array().unwrap() {
        println!(
            "{:<24} | {:>8.2}us | {:>9.2}us | {:>11.2}x | {:>11.2}x | {}",
            row["scenario"].as_str().unwrap(),
            row["p50_us"].as_f64().unwrap(),
            row["diffusion_k4_p50_us"].as_f64().unwrap(),
            row["latency_ratio_k4_vs_jepa"].as_f64().unwrap(),
            row["footprint_ratio_diffusion_vs_jepa"].as_f64().unwrap(),
            row["top_chip"].as_str().unwrap(),
        );
    }

    println!(
        "\nPinned Autoregressive GGUF Comparison (Code-Verified Specs; Mobile tok/s Not Measured):"
    );
    for row in report["ar_model_architectural_comparison"]
        .as_array()
        .unwrap()
    {
        println!(
            "  - {} ({}): {} B ({:.1} MiB, {:.0}x diffusion), KV={}, 32-tok steps=32, device_tok_per_s=null ({})",
            row["model_id"].as_str().unwrap(),
            row["quant_format"].as_str().unwrap(),
            row["weight_bytes"].as_u64().unwrap(),
            row["weight_mib"].as_f64().unwrap(),
            row["weight_ratio_vs_diffusion"].as_f64().unwrap(),
            row["kv_cache_policy"].as_str().unwrap(),
            row["status"].as_str().unwrap(),
        );
    }

    let pretty = serde_json::to_string_pretty(&report)?;
    if let Some(ref out_path) = cli.json_out {
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(out_path, &pretty)?;
        println!("\nWrote JSON report to {}", out_path.display());
    }

    println!("\n=== JSON REPORT ===\n{pretty}");
    Ok(())
}
