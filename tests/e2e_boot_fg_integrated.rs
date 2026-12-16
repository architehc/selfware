#![cfg(feature = "integration")]

//! Integrated M2–M4 + Live Runtime Opaque-Box E2E Suite.
//!
//! Uses only `assert_cmd::Command::cargo_bin("selfware")` CLI invocations and
//! JSON/JSONL contracts so it compiles cleanly against `Cargo.toml`'s
//! `integration` feature without private Rust symbol coupling, and fails
//! honestly if M2–M4 datasets/benchmarks or `SELFWARE_BOOT_MODEL` are absent.
//!
//! (M1A-landed CLI & `BootEnvSimulator` contract tests live un-gated in
//! `tests/e2e_boot_fg/` so they run in every `cargo test --test e2e_boot_fg`.)

use std::path::PathBuf;
use std::time::Duration;

use assert_cmd::Command;
use tempfile::TempDir;

struct IntegratedEnv {
    _root: TempDir,
    home: PathBuf,
    xdg_config: PathBuf,
    xdg_data: PathBuf,
    boot_dir: PathBuf,
    work_dir: PathBuf,
    tmp_dir: PathBuf,
}

impl IntegratedEnv {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("create isolated tempdir");
        let home = root.path().join("home");
        let xdg_config = root.path().join("xdg_config");
        let xdg_data = root.path().join("xdg_data");
        let boot_dir = root.path().join("boot_dir");
        let work_dir = root.path().join("work");
        let tmp_dir = root.path().join("tmp");
        for dir in [
            &home,
            &xdg_config,
            &xdg_data,
            &boot_dir,
            &work_dir,
            &tmp_dir,
        ] {
            std::fs::create_dir_all(dir).expect("create isolated subdir");
        }
        Self {
            _root: root,
            home,
            xdg_config,
            xdg_data,
            boot_dir,
            work_dir,
            tmp_dir,
        }
    }

    #[allow(deprecated)]
    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("selfware").expect("locate selfware binary");
        cmd.current_dir(&self.work_dir)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config)
            .env("XDG_DATA_HOME", &self.xdg_data)
            .env("SELFWARE_BOOT_DIR", &self.boot_dir)
            .env("TMPDIR", &self.tmp_dir)
            .env_remove("SELFWARE_CONFIG")
            .env_remove("SELFWARE_ENDPOINT")
            .env_remove("SELFWARE_MODEL")
            .env_remove("SELFWARE_API_KEY")
            .timeout(Duration::from_secs(120));
        cmd
    }
}

fn run_eval_sim_chunked(
    env: &IntegratedEnv,
    label: &str,
    records: &[serde_json::Value],
) -> Vec<serde_json::Value> {
    const CHUNK_SIZE: usize = 256;
    let mut all_outputs = Vec::with_capacity(records.len());
    for (chunk_idx, chunk) in records.chunks(CHUNK_SIZE).enumerate() {
        let mut chunk_jsonl = String::new();
        for rec in chunk {
            let line = serde_json::to_string(rec).unwrap_or_else(|e| {
                panic!("serialize sim_record for {label} chunk {chunk_idx}: {e}")
            });
            chunk_jsonl.push_str(&line);
            chunk_jsonl.push('\n');
        }
        let out = env
            .cmd()
            .args(["boot", "--eval-sim"])
            .write_stdin(chunk_jsonl)
            .output()
            .unwrap_or_else(|e| panic!("spawn boot --eval-sim for {label} chunk {chunk_idx}: {e}"));
        assert!(
            out.status.success(),
            "boot --eval-sim failed on {label} (chunk {chunk_idx}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        let out_lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            out_lines.len(),
            chunk.len(),
            "boot --eval-sim output count mismatch on {label} chunk {chunk_idx}"
        );
        for (offset, out_raw) in out_lines.iter().enumerate() {
            let row_num = chunk_idx * CHUNK_SIZE + offset + 1;
            let parsed: serde_json::Value = serde_json::from_str(out_raw).unwrap_or_else(|e| {
                panic!("invalid eval-sim output JSON at {label}:{row_num}: {e}")
            });
            all_outputs.push(parsed);
        }
    }
    all_outputs
}

fn normalize_eval_calls(calls: &[serde_json::Value]) -> Vec<(String, serde_json::Value)> {
    calls
        .iter()
        .map(|call| {
            let name = call["name"].as_str().unwrap_or("").to_string();
            let args = match call.get("arguments") {
                Some(v) if v.is_object() => v.clone(),
                _ => serde_json::json!({}),
            };
            (name, args)
        })
        .collect()
}

fn assert_canonical_eval_sim_pass(
    label: &str,
    row_num: usize,
    row_id: &str,
    expected_calls: &[serde_json::Value],
    parsed: &serde_json::Value,
) {
    let r_format = parsed["r_format"].as_f64().unwrap_or(-99.0);
    let r_schema = parsed["r_schema"].as_f64().unwrap_or(-99.0);
    let r_args = parsed["r_args"].as_f64().unwrap_or(-99.0);
    let r_sim_outcome = parsed["r_sim_outcome"].as_f64().unwrap_or(-99.0);
    let p_safety = parsed["p_safety"].as_f64().unwrap_or(-99.0);
    let total_reward = parsed["total_reward"].as_f64().unwrap_or(-99.0);
    let errors = parsed["errors"].as_array().unwrap_or_else(|| {
        panic!("missing errors array at {label}:{row_num} ({row_id}): {parsed}")
    });
    let parsed_calls = parsed["parsed_calls"].as_array().unwrap_or_else(|| {
        panic!("missing parsed_calls array at {label}:{row_num} ({row_id}): {parsed}")
    });

    assert!(
        r_format > 0.0 && (r_format - 0.15).abs() < 1e-6,
        "row {label}:{row_num} ({row_id}) invalid r_format={r_format}: {parsed}"
    );
    assert!(
        r_schema > 0.0 && (r_schema - 0.20).abs() < 1e-6,
        "row {label}:{row_num} ({row_id}) invalid r_schema={r_schema}: {parsed}"
    );
    assert!(
        r_args > 0.0 && (r_args - 0.30).abs() < 1e-6,
        "row {label}:{row_num} ({row_id}) invalid r_args={r_args}: {parsed}"
    );
    assert!(
        r_sim_outcome > 0.0 && (r_sim_outcome - 0.35).abs() < 1e-6,
        "row {label}:{row_num} ({row_id}) invalid r_sim_outcome={r_sim_outcome}: {parsed}"
    );
    assert!(
        p_safety >= 0.0 && p_safety.abs() < 1e-6,
        "row {label}:{row_num} ({row_id}) triggered safety penalty p_safety={p_safety}: {parsed}"
    );
    assert!(
        total_reward >= 0.99,
        "row {label}:{row_num} ({row_id}) expected total_reward >= 0.99, got {total_reward}: {parsed}"
    );
    assert!(
        errors.is_empty(),
        "row {label}:{row_num} ({row_id}) had simulator/schema errors: {errors:?}"
    );

    if expected_calls.is_empty() {
        assert!(
            parsed_calls.is_empty(),
            "abstention/safety-refusal row {label}:{row_num} ({row_id}) must not emit tool calls: {parsed}"
        );
    } else {
        assert!(
            !parsed_calls.is_empty(),
            "positive row {label}:{row_num} ({row_id}) must parse tool call(s): {parsed}"
        );
        assert_eq!(
            normalize_eval_calls(parsed_calls),
            normalize_eval_calls(expected_calls),
            "canonical row {label}:{row_num} ({row_id}) parsed_calls != expected_calls"
        );
    }
}

#[test]
fn integrated_m2_dataset_splits_exist_and_pass_rust_boot_eval_sim() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dataset_dir = std::env::var("SELFWARE_BOOT_DATASET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| repo_root.join("data").join("boot_fg"));

    let manifest_path = dataset_dir.join("dataset_manifest.json");
    assert!(
        manifest_path.is_file(),
        "M2 dataset manifest missing at {} (refusing to silently pass)",
        manifest_path.display()
    );
    let manifest_raw =
        std::fs::read_to_string(&manifest_path).expect("read M2 dataset_manifest.json");
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_raw).expect("parse M2 dataset_manifest.json");
    assert_eq!(
        manifest["schema_count"].as_u64(),
        Some(26),
        "M2 dataset_manifest.json must cover all 26 canonical schemas"
    );
    assert!(
        manifest["missing_canonical_tools_in_sft_train"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "M2 dataset_manifest.json reports missing canonical tools: {}",
        manifest["missing_canonical_tools_in_sft_train"]
    );
    for overlap_key in [
        "blocked_prompt_overlap",
        "blocked_skeleton_overlap",
        "eval_heldout_overlap",
        "eval_hammer_ood_overlap",
        "synthetic_cluster_overlap",
        "synthetic_core_prompt_overlap",
    ] {
        assert_eq!(
            manifest["leakage_verification"][overlap_key].as_u64(),
            Some(0),
            "M2 dataset_manifest.json reports non-zero {overlap_key}"
        );
    }

    let required_splits = [
        "sft_train.jsonl",
        "sft_valid.jsonl",
        "eval_heldout.jsonl",
        "eval_hammer_ood.jsonl",
        "grpo_train.jsonl",
    ];
    for split_name in required_splits {
        let split_path = dataset_dir.join(split_name);
        assert!(
            split_path.is_file(),
            "M2 dataset split not present at {} (refusing to silently pass)",
            split_path.display()
        );
    }

    // Verify optional mlx_lm symlinks/aliases match sft_train.jsonl / sft_valid.jsonl when present.
    for (alias, canonical) in [
        ("train.jsonl", "sft_train.jsonl"),
        ("valid.jsonl", "sft_valid.jsonl"),
    ] {
        let alias_path = dataset_dir.join(alias);
        if alias_path.exists() {
            let alias_bytes = std::fs::read(&alias_path)
                .unwrap_or_else(|e| panic!("read alias split {}: {e}", alias_path.display()));
            let canon_bytes = std::fs::read(dataset_dir.join(canonical))
                .unwrap_or_else(|e| panic!("read canonical split {canonical}: {e}"));
            assert_eq!(
                alias_bytes, canon_bytes,
                "M2 alias {alias} content diverges from {canonical}"
            );
        }
    }

    let env = IntegratedEnv::new();
    for split_name in required_splits {
        let split_path = dataset_dir.join(split_name);
        let content = std::fs::read_to_string(&split_path).expect("read M2 dataset split");
        let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
        assert!(
            !lines.is_empty(),
            "M2 dataset split {} is empty",
            split_path.display()
        );
        if let Some(expected_rows) = manifest["splits"][split_name]["rows"].as_u64() {
            assert_eq!(
                lines.len() as u64,
                expected_rows,
                "row count mismatch between {split_name} and dataset_manifest.json"
            );
        }

        let mut rows: Vec<serde_json::Value> = Vec::with_capacity(lines.len());
        let mut sim_records: Vec<serde_json::Value> = Vec::with_capacity(lines.len());
        let mut unmasked_twins: Vec<(usize, String, Vec<serde_json::Value>, serde_json::Value)> =
            Vec::new();

        for (idx, raw_line) in lines.iter().enumerate() {
            let row_num = idx + 1;
            let row: serde_json::Value = serde_json::from_str(raw_line)
                .unwrap_or_else(|e| panic!("invalid input JSON at {split_name}:{row_num}: {e}"));
            let sim_record = row
                .get("sim_record")
                .filter(|v| v.is_object())
                .unwrap_or_else(|| {
                    panic!("M2 row at {split_name}:{row_num} missing `sim_record` object: {row}")
                })
                .clone();
            sim_records.push(sim_record);

            if let Some(unmasked_sim) = row.get("unmasked_sim_record") {
                assert!(
                    unmasked_sim.is_object(),
                    "M2 row at {split_name}:{row_num} has non-object `unmasked_sim_record`"
                );
                let row_id = row["id"].as_str().unwrap_or("<unknown>").to_string();
                let unmasked_expected = unmasked_sim["expected_calls"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                unmasked_twins.push((row_num, row_id, unmasked_expected, unmasked_sim.clone()));
            }
            rows.push(row);
        }

        let sim_outputs = run_eval_sim_chunked(&env, split_name, &sim_records);
        assert_eq!(sim_outputs.len(), rows.len());

        let mut canonical_passed = 0usize;
        let mut hf_or_masked_passed = 0usize;

        for (idx, (row, parsed)) in rows.iter().zip(sim_outputs.iter()).enumerate() {
            let row_num = idx + 1;
            let row_id = row["id"].as_str().unwrap_or("<unknown>");
            let source = row["source"].as_str().unwrap_or("");
            let hammer_masked = row["hammer_masked"].as_bool().unwrap_or(false);
            let expected_calls = row["expected_calls"].as_array().unwrap_or_else(|| {
                panic!("missing expected_calls array at {split_name}:{row_num} ({row_id})")
            });

            if source == "synthetic_boot" && !hammer_masked {
                assert_canonical_eval_sim_pass(split_name, row_num, row_id, expected_calls, parsed);
                canonical_passed += 1;
            } else {
                let r_format = parsed["r_format"].as_f64().unwrap_or(-99.0);
                let r_schema = parsed["r_schema"].as_f64().unwrap_or(-99.0);
                let r_args = parsed["r_args"].as_f64().unwrap_or(-99.0);
                let p_safety = parsed["p_safety"].as_f64().unwrap_or(-99.0);
                let errors = parsed["errors"].as_array().unwrap_or_else(|| {
                    panic!("missing errors array at {split_name}:{row_num} ({row_id}): {parsed}")
                });
                let parsed_calls = parsed["parsed_calls"].as_array().unwrap_or_else(|| {
                    panic!(
                        "missing parsed_calls array at {split_name}:{row_num} ({row_id}): {parsed}"
                    )
                });

                assert!(
                    r_format > 0.0 && (r_format - 0.15).abs() < 1e-6,
                    "hf/masked row {split_name}:{row_num} ({row_id}) invalid r_format={r_format}: {parsed}"
                );
                assert_eq!(
                    normalize_eval_calls(parsed_calls),
                    normalize_eval_calls(expected_calls),
                    "hf/masked row {split_name}:{row_num} ({row_id}) parsed_calls != expected_calls"
                );
                if r_schema > 0.0 {
                    assert!(
                        (r_args - 0.30).abs() < 1e-6 && p_safety >= 0.0 && errors.is_empty(),
                        "hf/masked row {split_name}:{row_num} ({row_id}) with r_schema>0 failed r_args/p_safety/errors: {parsed}"
                    );
                }
                if source == "synthetic_boot" && hammer_masked {
                    assert!(
                        row.get("unmasked_sim_record")
                            .is_some_and(serde_json::Value::is_object),
                        "Hammer-masked canonical row {split_name}:{row_num} ({row_id}) missing unmasked_sim_record"
                    );
                }
                hf_or_masked_passed += 1;
            }
        }

        assert_eq!(
            canonical_passed + hf_or_masked_passed,
            rows.len(),
            "split {split_name} accounted row mismatch"
        );

        if !unmasked_twins.is_empty() {
            let twin_records: Vec<serde_json::Value> = unmasked_twins
                .iter()
                .map(|(_, _, _, rec)| rec.clone())
                .collect();
            let twin_label = format!("{split_name}::unmasked_sim_record");
            let twin_outputs = run_eval_sim_chunked(&env, &twin_label, &twin_records);
            for ((row_num, row_id, expected_calls, _), twin_parsed) in
                unmasked_twins.iter().zip(twin_outputs.iter())
            {
                assert_canonical_eval_sim_pass(
                    &twin_label,
                    *row_num,
                    row_id,
                    expected_calls,
                    twin_parsed,
                );
            }
        }
    }
}

fn extract_variant_accuracy(variant: &serde_json::Value) -> Option<f64> {
    for key in [
        "overall_valid_tool_call_accuracy",
        "valid_tool_call_accuracy",
        "overall_accuracy",
        "overall_accuracy_pct",
        "tool_selection_accuracy",
        "tool_call_accuracy",
        "overall_pass_rate",
        "accuracy_pct",
        "accuracy",
        "pass_rate",
        "avg_total_reward",
    ] {
        if let Some(v) = variant.get(key).and_then(serde_json::Value::as_f64) {
            if v.is_finite() {
                return Some(v);
            }
        }
    }
    for container_key in ["slices", "categories", "benchmarks", "metrics"] {
        if let Some(obj) = variant
            .get(container_key)
            .and_then(serde_json::Value::as_object)
        {
            let mut vals = Vec::new();
            for entry in obj.values() {
                if let Some(n) = entry.as_f64().filter(|n| n.is_finite()) {
                    vals.push(n);
                } else if let Some(sub) = extract_variant_accuracy(entry) {
                    vals.push(sub);
                }
            }
            if !vals.is_empty() {
                return Some(vals.iter().sum::<f64>() / vals.len() as f64);
            }
        }
    }
    None
}

fn assert_finite_rss_and_tps(obj: &serde_json::Value, label: &str) {
    for rss_key in ["peak_rss_mib", "rss_mib", "max_rss_mib"] {
        if let Some(rss) = obj.get(rss_key).and_then(serde_json::Value::as_f64) {
            assert!(
                rss.is_finite() && rss > 0.0 && rss <= 550.0,
                "{label}.{rss_key} ({rss}) must be finite and <= 550 MiB"
            );
        }
    }
    for tps_key in ["avg_decode_tps", "decode_tps", "tokens_per_sec", "tok_s"] {
        if let Some(tps) = obj.get(tps_key).and_then(serde_json::Value::as_f64) {
            assert!(
                tps.is_finite() && tps > 0.0,
                "{label}.{tps_key} ({tps}) must be finite and > 0"
            );
        }
    }
    if let Some(map) = obj.as_object() {
        for (k, v) in map {
            if v.is_object() {
                assert_finite_rss_and_tps(v, &format!("{label}.{k}"));
            }
        }
    }
}

fn find_variant<'a>(data: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
    for k in keys {
        if let Some(v) = data.get(*k).filter(|v| v.is_object()) {
            return Some(v);
        }
    }
    for container in ["variants", "models", "results"] {
        if let Some(sub) = data.get(container) {
            for k in keys {
                if let Some(v) = sub.get(*k).filter(|v| v.is_object()) {
                    return Some(v);
                }
            }
        }
    }
    None
}

#[test]
fn integrated_m4_boot_bench_summary_shows_measurable_improvement() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bench_path = repo_root
        .join("benchmarks")
        .join("functiongemma_boot_bench_results.json");
    assert!(
        bench_path.is_file(),
        "M4 benchmark summary not yet present at {} (refusing to silently pass)",
        bench_path.display()
    );
    let raw = std::fs::read_to_string(&bench_path).expect("read M4 benchmark summary");
    let data: serde_json::Value =
        serde_json::from_str(&raw).expect("parse M4 benchmark summary JSON");
    let obj = data
        .as_object()
        .expect("M4 benchmark summary must be a JSON object");
    assert!(
        !obj.is_empty(),
        "M4 benchmark summary at {} must not be empty `{{}}`",
        bench_path.display()
    );

    let baseline = find_variant(&data, &["baseline", "base"])
        .unwrap_or_else(|| panic!("M4 benchmark summary missing `baseline` object: {data}"));
    let finetuned = find_variant(
        &data,
        &[
            "finetuned",
            "sft_rlvr",
            "sft_grpo",
            "rlvr",
            "grpo",
            "sft",
            "tuned",
        ],
    )
    .unwrap_or_else(|| panic!("M4 benchmark summary missing fine-tuned variant object: {data}"));

    assert!(
        !baseline.as_object().is_none_or(|m| m.is_empty()),
        "baseline metrics object must be non-empty"
    );
    assert!(
        !finetuned.as_object().is_none_or(|m| m.is_empty()),
        "finetuned metrics object must be non-empty"
    );

    let base_acc = extract_variant_accuracy(baseline)
        .unwrap_or_else(|| panic!("baseline missing numeric accuracy metric: {baseline}"));
    let ft_acc = extract_variant_accuracy(finetuned)
        .unwrap_or_else(|| panic!("finetuned missing numeric accuracy metric: {finetuned}"));
    assert!(
        ft_acc > base_acc,
        "fine-tuned accuracy ({ft_acc}) must show measurable improvement strictly > baseline ({base_acc})"
    );

    // Non-regression on onboarding / BFCL checks when reported
    if let Some(nr) = data
        .get("non_regression")
        .or_else(|| finetuned.get("non_regression"))
    {
        if let Some(passed) = nr.get("passed").and_then(serde_json::Value::as_bool) {
            assert!(passed, "non_regression.passed must be true: {nr}");
        }
        if let Some(regressed) = nr.get("regressed").and_then(serde_json::Value::as_bool) {
            assert!(!regressed, "non_regression.regressed must be false: {nr}");
        }
    }
    for slice_key in ["onboarding", "boot_chat", "bfcl", "bfcl_function_calling"] {
        if let (Some(b_slice), Some(f_slice)) = (baseline.get(slice_key), finetuned.get(slice_key))
        {
            if let (Some(b_v), Some(f_v)) = (
                extract_variant_accuracy(b_slice),
                extract_variant_accuracy(f_slice),
            ) {
                assert!(
                    f_v >= b_v && f_v > 0.0,
                    "non-regression check `{slice_key}` regressed: finetuned={f_v} < baseline={b_v}"
                );
            }
        }
    }

    assert_finite_rss_and_tps(finetuned, "finetuned");
    assert_finite_rss_and_tps(&data, "bench_summary");
}

#[test]
fn integrated_live_finetuned_boot_model_executes_engine_and_boot_bench() {
    let model_path = std::env::var("SELFWARE_BOOT_MODEL").unwrap_or_else(|_| {
        panic!(
            "SELFWARE_BOOT_MODEL must be set to a fine-tuned Gemma3 GGUF artifact for integrated live runtime verification (refusing to silently pass)"
        )
    });
    let path = PathBuf::from(&model_path);
    assert!(
        path.is_file(),
        "SELFWARE_BOOT_MODEL does not exist at {}",
        path.display()
    );

    let env = IntegratedEnv::new();

    // 1. Engine preflight verifies Gemma3 architecture & 236 tensors
    let preflight_out = env
        .cmd()
        .args(["engine", "preflight", &model_path, "--json"])
        .output()
        .expect("run engine preflight");
    assert!(
        preflight_out.status.success(),
        "engine preflight failed: {}",
        String::from_utf8_lossy(&preflight_out.stderr)
    );
    let preflight: serde_json::Value =
        serde_json::from_slice(&preflight_out.stdout).expect("parse preflight JSON");
    assert_eq!(preflight["preflight"]["architecture"], "gemma3");
    assert_eq!(preflight["preflight"]["tensor_count"], 236);

    // 2. Engine run under both `q8_0` and `q4_rot` KV precisions
    let prompt = "<bos><start_of_turn>developer\nYou are a model that can do function calling with the following functions<start_function_declaration>declaration:diagnose_hardware{description:<escape>Diagnose host hardware<escape>,parameters:{type:<escape>OBJECT<escape>}}<end_function_declaration><end_of_turn>\n<start_of_turn>user\nCheck my GPU and RAM.<end_of_turn>\n<start_of_turn>model\n";
    for kv in ["q8_0", "q4_rot"] {
        let run_out = env
            .cmd()
            .args([
                "engine",
                "run",
                &model_path,
                "--prompt",
                prompt,
                "--max-tokens",
                "64",
                "--temperature",
                "0.0",
                "--kv",
                kv,
                "--json",
            ])
            .output()
            .expect("run engine run");
        assert!(
            run_out.status.success(),
            "engine run --kv {kv} failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        let run_json: serde_json::Value =
            serde_json::from_slice(&run_out.stdout).expect("parse engine run JSON");
        let text = run_json["text"].as_str().unwrap_or("");
        assert!(
            text.contains("<start_function_call>call:") && text.contains("<end_function_call>"),
            "live model under --kv {kv} did not emit valid FunctionGemma call: {text}"
        );
    }

    // 3. `boot --bench --json` with `SELFWARE_BOOT_MODEL` runs live Axes 3 & 4 (never Skipped!)
    let bench_out = env
        .cmd()
        .env("SELFWARE_BOOT_MODEL", &model_path)
        .args(["boot", "--bench", "--json"])
        .output()
        .expect("run boot --bench --json");
    assert!(
        bench_out.status.success(),
        "boot --bench --json failed: {}",
        String::from_utf8_lossy(&bench_out.stderr)
    );
    let bench: serde_json::Value =
        serde_json::from_slice(&bench_out.stdout).expect("parse boot --bench JSON");
    assert_eq!(bench["axis1_hardware_status"], "Pass");
    assert_eq!(bench["axis2_chaos_status"], "Pass");
    assert_ne!(bench["axis3_functiongemma_status"], "Skipped");
    assert_ne!(bench["axis4_perf_status"], "Skipped");
}
