//! Real End-to-End Inference, TurboQuant+QJL KV Cache, and Capability-Tiered Prompt Benchmark
//! for `selfware-mobile` across cached GGUF models (`FunctionGemma-270M`, `LFM3-1.7B-GSQ-1GB`,
//! and `MedGemma-2-E4B`).
//!
//! Run in release mode:
//! ```bash
//! cargo run --release -p selfware-mobile --example e2e_inference_bench
//! ```

use std::path::{Path, PathBuf};
use std::time::Instant;

use selfware_mobile::engine::{
    format_chat_prompt_for_arch, probe_hardware, ComputeDevicePreference, GgufModelFile,
    KvPrecision, NativeCausalModel, NativeChatMessage, NativeGemma3Engine, NativeGemma4Engine,
    NativeGenOptions, NativeLfm3Engine,
};
use selfware_mobile::neural::{
    read_process_peak_rss_mb, BUILDER_1GB_GGUF_FILENAME, ROUTER_GGUF_FILENAME, ROUTER_KV_PRECISION,
};
use selfware_mobile::privacy::PrivacyMode;
use selfware_mobile::voice_router::{
    build_capability_tiered_prompt, parse_functiongemma_tool_call, plan_mobile_runtime,
    probe_host_device_profile, MobileDeviceProfile, MobilePlatform, ThermalState,
    FUNCTIONGEMMA_MOBILE_TOOLS,
};

fn default_boot_models_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SELFWARE_MOBILE_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("selfware")
        .join("boot")
}

fn default_medgemma_path() -> PathBuf {
    if let Ok(p) = std::env::var("SELFWARE_MEDGEMMA_GGUF") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".cache")
        .join("selfware-models")
        .join("medgemma-2-E4B-it-UD-Q4_K_XL.gguf")
}

fn bench_hardware_probe() {
    let hw = probe_hardware();
    let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
    let plan = plan_mobile_runtime(&profile);
    println!("=== 1. LIVE HARDWARE & RAM CAPABILITY PROBE ===");
    println!(
        "  total_ram_mb={} avail_ram_mb={} measured={} source={}",
        hw.ram_total_mb, hw.ram_available_mb, hw.ram_available_measured, hw.ram_measurement_source
    );
    println!(
        "  cpu_cores={} perf_cores={} isa={} sme_svl={}B page_size={}B",
        hw.cpu_cores, hw.perf_cpu_cores, hw.cpu_isa, hw.sme_svl_bytes, hw.page_size_bytes
    );
    println!(
        "  gpu_backend={} gpu_name={:?} unified_mem={}",
        hw.gpu_backend, hw.gpu_name, hw.gpu_unified_memory
    );
    println!(
        "  host_profile: total={}MiB avail={}MiB pcores={} ecores={} metal={} vulkan={}",
        profile.total_ram_mb,
        profile.available_ram_mb,
        profile.performance_cores,
        profile.efficiency_cores,
        profile.has_metal,
        profile.has_vulkan
    );
    println!(
        "  runtime_plan: tier={:?} kv={} ctx={} backend={:?} threads={} medgemma={:?}",
        plan.recommended_tier,
        plan.kv_precision,
        plan.max_context_tokens,
        plan.backend,
        plan.worker_threads,
        plan.medgemma_e4b_residency_tier
    );
}

fn bench_functiongemma_tiers(models_dir: &Path) {
    let path = models_dir.join(ROUTER_GGUF_FILENAME);
    println!("\n=== 2. FUNCTIONGEMMA-270M E2E ROUTING ACROSS CAPABILITY TIERS ===");
    if !path.exists() {
        println!("  [SKIP] missing {}", path.display());
        return;
    }

    let mut engine = match NativeGemma3Engine::load_with_kv(&path, 2048, Some(ROUTER_KV_PRECISION))
    {
        Ok(e) => e,
        Err(err) => {
            println!("  [ERR] failed to load FunctionGemma-270M: {err}");
            return;
        }
    };
    println!(
        "  backend={} kv={} peak_rss={}MiB",
        engine.compute_backend().as_str(),
        engine.kv_stats().precision,
        read_process_peak_rss_mb().unwrap_or(0)
    );

    let tier_profiles = [
        (
            "Tier0_4GB_Phone",
            MobileDeviceProfile {
                platform: MobilePlatform::Ios,
                total_ram_mb: 3_665,
                available_ram_mb: 1_800,
                ram_measured: true,
                performance_cores: 2,
                efficiency_cores: 4,
                has_metal: true,
                has_vulkan: false,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                low_power_mode: false,
                low_power_measured: true,
                privacy_mode: PrivacyMode::SovereignDeviceOnly,
            },
            "Make a private daily water tracker in ocean blue",
        ),
        (
            "Tier1_8GB_Seeker",
            MobileDeviceProfile {
                platform: MobilePlatform::Android,
                total_ram_mb: 7_494,
                available_ram_mb: 4_080,
                ram_measured: true,
                performance_cores: 4,
                efficiency_cores: 4,
                has_metal: false,
                has_vulkan: false,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                low_power_mode: false,
                low_power_measured: true,
                privacy_mode: PrivacyMode::SovereignDeviceOnly,
            },
            "Create a blood pressure log with systolic and diastolic inputs",
        ),
        (
            "Tier2_12GB_Flagship",
            MobileDeviceProfile {
                platform: MobilePlatform::Android,
                total_ram_mb: 12_288,
                available_ram_mb: 6_500,
                ram_measured: true,
                performance_cores: 8,
                efficiency_cores: 0,
                has_metal: false,
                has_vulkan: true,
                thermal_state: ThermalState::Nominal,
                thermal_measured: true,
                low_power_mode: false,
                low_power_measured: true,
                privacy_mode: PrivacyMode::SovereignDeviceOnly,
            },
            "Check my privacy ledger and verify zero cloud bytes sent",
        ),
    ];

    for (label, prof, utterance) in &tier_profiles {
        let cap = build_capability_tiered_prompt(None, prof, None);
        engine.reset_kv();
        let msgs = [
            NativeChatMessage::new("developer", cap.router_system_prompt.clone()),
            NativeChatMessage::new("user", (*utterance).to_string()),
        ];
        let tools_val = serde_json::Value::Array(FUNCTIONGEMMA_MOBILE_TOOLS.clone());
        let mut prompt = format_chat_prompt_for_arch("gemma3", &msgs, Some(&tools_val));
        const FG_PRIME: &str = "<start_function_call>call:";
        prompt.push_str(FG_PRIME);
        let mut collected = String::from(FG_PRIME);
        let opts = NativeGenOptions {
            max_tokens: 64,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: true,
            stop_token_ids: Vec::new(),
        };
        let res = engine.generate_streaming(&prompt, &opts, |piece| {
            collected.push_str(piece);
            !collected.contains("<end_function_call>") && !collected.contains("<end_of_turn>")
        });
        match res {
            Ok(out) => {
                let parsed = parse_functiongemma_tool_call(&collected, utterance);
                println!(
                    "  [{label}] tier={} kv_plan={} prompt_toks={} prefill={:.1} tok/s decode={:.1} tok/s parsed_ok={} rss={}MiB",
                    cap.tier_label,
                    cap.kv_precision,
                    out.prompt_tokens,
                    out.prompt_tps,
                    out.decode_tps,
                    parsed.is_ok(),
                    read_process_peak_rss_mb().unwrap_or(0)
                );
                println!("    RAW: {}", collected.replace('\n', "\\n"));
            }
            Err(err) => println!("  [{label}] ERR: {err}"),
        }
    }
}

fn bench_lfm3_kv_precisions_and_e2e(models_dir: &Path) {
    let path = models_dir.join(BUILDER_1GB_GGUF_FILENAME);
    println!("\n=== 3. LFM3-1.7B-GSQ-1GB KV PRECISION MATRIX & LIVE MICRO-APP RESPONSE ===");
    if !path.exists() {
        println!("  [SKIP] missing {}", path.display());
        return;
    }

    let tier1_prof = MobileDeviceProfile {
        platform: MobilePlatform::Android,
        total_ram_mb: 7_494,
        available_ram_mb: 3_300,
        ram_measured: true,
        performance_cores: 4,
        efficiency_cores: 4,
        has_metal: false,
        has_vulkan: false,
        thermal_state: ThermalState::Nominal,
        thermal_measured: true,
        low_power_mode: false,
        low_power_measured: true,
        privacy_mode: PrivacyMode::SovereignDeviceOnly,
    };
    let cap = build_capability_tiered_prompt(None, &tier1_prof, None);

    // Long context prompt (~512 tokens) to measure real KV cache footprint across precisions.
    let mut long_ctx = String::new();
    for i in 0..18 {
        long_ctx.push_str(&format!(
            "Vault history #{i}: date=2026-12-{:02} water_ml={} mood=steady cloud_egress=0B.\n",
            (i % 28) + 1,
            1800 + i * 50
        ));
    }
    let prompt = format!(
        "<|im_start|>system\n{}<|im_end|>\n<|im_start|>user\n{}\nBuild a minimal private daily hydration tracker Micro-App JSON.<|im_end|>\n<|im_start|>assistant\n",
        cap.builder_system_prompt, long_ctx
    );

    for &(label, prec) in &[
        ("F16", KvPrecision::F16),
        ("RotatedQ4_0", KvPrecision::RotatedQ4_0),
        ("RotatedQ4K2V", KvPrecision::RotatedQ4K2V),
        ("TurboQuantK3V2", KvPrecision::TurboQuantK3V2),
        ("RotatedQ2_0", KvPrecision::RotatedQ2_0),
    ] {
        let mut engine = match NativeLfm3Engine::load_with_kv(&path, 2048, Some(prec)) {
            Ok(e) => e,
            Err(err) => {
                println!("  [{label}] load error: {err}");
                continue;
            }
        };
        let backend = NativeCausalModel::compute_backend(&engine)
            .as_str()
            .to_string();
        let mut text = String::new();
        match engine.generate_streaming(&prompt, 64, 0.0, 1, 1.0, 42, &mut |piece| {
            text.push_str(piece);
            true
        }) {
            Ok(out) => {
                let st = out.kv_stats;
                let preview: String = text.chars().take(180).collect();
                println!(
                    "  [{label:14}] backend={backend:11} active_kv={:<15} seq={} kv_alloc={:7} B (ratio_f32={:5.2}x) prefill={:6.1} tok/s decode={:5.1} tok/s rss={}MiB",
                    format!("{}", st.precision),
                    st.seq_len,
                    st.allocated_bytes,
                    st.compression_ratio,
                    out.prompt_tps,
                    out.decode_tps,
                    read_process_peak_rss_mb().unwrap_or(0)
                );
                if matches!(prec, KvPrecision::RotatedQ4_0 | KvPrecision::TurboQuantK3V2) {
                    println!("    RESPONSE({label}): {}", preview.replace('\n', " "));
                }
            }
            Err(err) => println!("  [{label}] generate error: {err}"),
        }
        let _ = engine.advise_release_weight_pages();
    }
}

fn bench_medgemma_e4b_before_after(medgemma_path: &Path) {
    println!("\n=== 4. MEDGEMMA-2-E4B (4.8 GB, 42 LAYERS): BEFORE (CPU) vs AFTER (METAL 42L + TURBOQUANT) ===");
    if !medgemma_path.exists() {
        println!("  [SKIP] missing {}", medgemma_path.display());
        return;
    }

    let tier1_prof = MobileDeviceProfile {
        platform: MobilePlatform::Android,
        total_ram_mb: 7_660,
        available_ram_mb: 4_200,
        ram_measured: true,
        performance_cores: 4,
        efficiency_cores: 4,
        has_metal: false,
        has_vulkan: false,
        thermal_state: ThermalState::Nominal,
        thermal_measured: true,
        low_power_mode: false,
        low_power_measured: true,
        privacy_mode: PrivacyMode::SovereignDeviceOnly,
    };
    let cap = build_capability_tiered_prompt(None, &tier1_prof, None);
    let sys_prompt = cap
        .clinical_system_prompt
        .as_deref()
        .unwrap_or("Provide concise non-diagnostic clinical triage education.");

    let msgs = vec![
        NativeChatMessage::new("system", sys_prompt),
        NativeChatMessage::new(
            "user",
            "My 5-year-old (19 kg) has a 38.9 C fever for 12 hours, drinking fluids well, playful between naps, no rash or stiff neck. Summarize key home monitoring points and red flags in 3 short bullets.",
        ),
    ];
    let formatted = NativeGemma4Engine::format_gemma4_prompt(&msgs, None, false, true);

    let configs = [
        (
            "BEFORE_CPU_RotatedQ4_0",
            ComputeDevicePreference::Cpu,
            KvPrecision::RotatedQ4_0,
            24usize,
        ),
        (
            "AFTER_METAL42L_RotatedQ4_0",
            ComputeDevicePreference::Auto,
            KvPrecision::RotatedQ4_0,
            64usize,
        ),
        (
            "AFTER_METAL42L_TurboQuantK3V2",
            ComputeDevicePreference::Auto,
            KvPrecision::TurboQuantK3V2,
            64usize,
        ),
    ];

    for (label, dev_pref, kv_prec, max_toks) in configs {
        let gguf = match GgufModelFile::open(medgemma_path) {
            Ok(g) => g,
            Err(err) => {
                println!("  [{label}] open error: {err}");
                return;
            }
        };
        let mut engine = match NativeGemma4Engine::from_gguf_with_kv_and_device(
            gguf,
            2048,
            Some(kv_prec),
            dev_pref,
            0,
        ) {
            Ok(e) => e,
            Err(err) => {
                println!("  [{label}] load error: {err}");
                continue;
            }
        };
        let backend = engine.compute_backend().as_str().to_string();
        match engine.generate_deterministic(&formatted, max_toks, 42, true) {
            Ok(out) => {
                let st = out.kv_stats;
                let t_burn = Instant::now();
                engine.burn_ephemeral_session();
                let burn_ms = t_burn.elapsed().as_secs_f64() * 1000.0;
                println!(
                    "  [{label:30}] backend={backend:11} kv={:<15} prompt={} gen={} prefill={:6.2} tok/s decode={:5.2} tok/s kv_alloc={:7} B burn={:.2}ms rss={}MiB",
                    format!("{}", st.precision),
                    out.prompt_tokens,
                    out.generated_tokens,
                    out.prefill_tps,
                    out.decode_tps,
                    st.allocated_bytes,
                    burn_ms,
                    read_process_peak_rss_mb().unwrap_or(0)
                );
                println!("    RESPONSE: {}", out.text.trim().replace('\n', " "));
            }
            Err(err) => println!("  [{label}] generate error: {err}"),
        }
        let _ = engine.advise_release_weight_pages();
    }
}

fn main() {
    let router_only = std::env::args().any(|a| a == "--router-only");
    let models_dir = default_boot_models_dir();
    let medgemma_path = default_medgemma_path();
    bench_hardware_probe();
    bench_functiongemma_tiers(&models_dir);
    if !router_only {
        bench_lfm3_kv_precisions_and_e2e(&models_dir);
        bench_medgemma_e4b_before_after(&medgemma_path);
    }
}
