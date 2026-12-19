use std::ffi::{c_char, CStr, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rand::Rng;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use selfware_mobile::engine::gguf_preflight::{
    encode_synthetic_gguf_v3, KvCacheDtype, SyntheticGgufSpec, GGUF_MAGIC,
};
use selfware_mobile::engine::{
    inspect_gguf_file, BonsaiConfig, ExpertKey, Gemma4AudioInput, Gemma4ImageInput,
    Gemma4MultimodalInput, GgmlType, Inkling2Config, MoeResidencyPlanner, NativeBonsaiEngine,
    NativeInkling2Engine, ResidencyTelemetry,
};
use selfware_mobile::ffi::{
    sw_mobile_benchmark_model_json, sw_mobile_destroy, sw_mobile_free_string, sw_mobile_init,
    sw_mobile_probe_device_json, sw_mobile_record_energy_snapshot,
};
use selfware_mobile::neural::{
    benchmark_local_model, evaluate_catalog_feasibility, evaluate_model_feasibility,
    read_process_peak_rss_mb, EnergyThermalSnapshot, MobileNeuralRuntime, ModelBenchmarkRecord,
    ModelBenchmarkStatus, ModelFeasibilityStatus, NeuralTelemetry, BENCHMARK_CATALOG_MODEL_IDS,
    BONSAI_27B_MODEL_ID, BONSAI_27B_SIZE_BYTES, INKLING_2_MINI_MODEL_ID, INKLING_2_MINI_SIZE_BYTES,
};
use selfware_mobile::privacy::{
    find_pinned_model, PrivacyLedger, PrivacyMode, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID,
};
use selfware_mobile::voice_router::probe_host_device_profile;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let mut rnd = [0u8; 8];
        rand::rng().fill_bytes(&mut rnd);
        let dir = std::env::temp_dir().join(format!(
            "selfware_m4_test_{prefix}_{}_{}",
            std::process::id(),
            hex::encode(rnd)
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn take_ffi_json(ptr: *mut c_char) -> Value {
    assert!(!ptr.is_null(), "FFI returned null JSON pointer");
    let text = unsafe {
        let s = CStr::from_ptr(ptr)
            .to_str()
            .expect("FFI returned valid UTF-8")
            .to_string();
        sw_mobile_free_string(ptr);
        s
    };
    serde_json::from_str(&text).expect("FFI returned valid JSON")
}

#[test]
fn bonsai_inkling2_and_moe_residency_types_are_wired() {
    // Compile-time + runtime proof that NativeBonsaiEngine, NativeInkling2Engine,
    // and MoeResidencyPlanner are wired into selfware_mobile::engine with zero new crates.
    let _bonsai_size = std::mem::size_of::<NativeBonsaiEngine>();
    let _bonsai_cfg_size = std::mem::size_of::<BonsaiConfig>();
    let _inkling_size = std::mem::size_of::<NativeInkling2Engine>();
    let _inkling_cfg_size = std::mem::size_of::<Inkling2Config>();
    let _telem_size = std::mem::size_of::<ResidencyTelemetry>();

    let mut planner = MoeResidencyPlanner::new(2, 4, 1024, 2048, 2048);
    let key = ExpertKey {
        layer: 0,
        expert: 1,
    };
    let moves = planner.record_activations(&[key], 1);
    assert!(moves.is_empty());
    let stats = planner.telemetry();
    assert_eq!(stats.total_experts, 8);
    assert_eq!(stats.vram_experts, 2);
    assert_eq!(stats.ram_experts, 2);
    assert_eq!(stats.nvme_experts, 4);
    assert_eq!(stats.vram_hits, 1);
}

#[test]
fn energy_snapshot_and_neural_telemetry_enforce_zero_egress_and_peak_rss() {
    let tampered = EnergyThermalSnapshot {
        battery_percent: Some(74),
        is_charging: Some(true),
        battery_temp_c: Some(31.4),
        thermal_status: "nominal".to_string(),
        current_now_ua: Some(382_600),
        current_avg_ua: Some(410_000),
        charge_counter_uah: Some(1_090_020),
        energy_counter_nwh: None,
        voltage_mv: Some(3_846),
        charging_source: Some("usb".to_string()),
        energy_measurement_note: Some("USB charger connected".to_string()),
        available_ram_mb: Some(2_717),
        jetsam_available_ram_mb: None,
        is_simulator: Some(false),
        cloud_egress_bytes: 999_999,
    }
    .sanitized();

    assert_eq!(tampered.cloud_egress_bytes, 0);
    let rss_before = read_process_peak_rss_mb();
    let tel = NeuralTelemetry::deterministic_fallback("test-model", "weights absent".to_string());
    let rss_after = read_process_peak_rss_mb();
    assert_eq!(tel.cloud_egress_bytes, 0);
    assert!(
        rss_before <= tel.peak_rss_mb && tel.peak_rss_mb <= rss_after,
        "expected peak RSS {:?} within monotonic window [{:?}, {:?}]",
        tel.peak_rss_mb,
        rss_before,
        rss_after
    );

    let encoded = serde_json::to_string(&tampered).expect("serialize snapshot");
    let decoded: EnergyThermalSnapshot =
        serde_json::from_str(&encoded).expect("deserialize snapshot");
    assert_eq!(decoded.cloud_egress_bytes, 0);
    assert_eq!(decoded.current_now_ua, Some(382_600));
    assert_eq!(decoded.energy_counter_nwh, None);
}

#[test]
fn ios_simulator_is_strictly_gated_from_jetsam_feasibility_and_never_fabricates_tps() {
    // iPhone 17 Pro Simulator reports host Mac RAM (98,304 MiB). Feasibility MUST return Unsupported.
    for model_id in [
        "FunctionGemma-270M",
        "LFM3-1.7B-IQ4_XS_RCO",
        "LFM3-1.7B-Q6_K_SLQ",
        "Ternary-Bonsai-2.5-27B-PTQ1_0",
        "Inkling-2-Mini-GSQ-RCO-Q2_K_XL",
    ] {
        let report = evaluate_model_feasibility(
            model_id,
            None,
            "iPhone 17 Pro",
            "ios_simulator",
            98_304,
            Some(60_000),
            Some(60_000),
            4_096,
        );
        assert_eq!(
            report.status,
            ModelFeasibilityStatus::Unsupported,
            "ios_simulator must never claim {model_id} fits Jetsam"
        );
        assert!(!report.fits);
        assert!(report.available_ram_mb.is_none());
        let reason = report.refusal_reason.as_deref().unwrap_or("");
        assert!(
            reason.contains("ios_simulator"),
            "expected explicit ios_simulator gate reason, got: {reason}"
        );

        let bench = benchmark_local_model(
            model_id,
            None,
            "iPhone 17 Pro",
            "ios_simulator",
            98_304,
            Some(60_000),
            Some(60_000),
            4_096,
            "hello",
            16,
            None,
            None,
        );
        assert_eq!(bench.status, ModelBenchmarkStatus::Unsupported);
        assert!(bench.prefill_tps.is_none());
        assert!(bench.decode_tps.is_none());
        assert_eq!(bench.cloud_egress_bytes, 0);
    }
}

#[test]
fn seeker_and_physical_ios_preflight_refuse_oversized_models_with_null_tps() {
    // Solana Seeker: 7,478 MiB total, 2,717 MiB MemAvailable.
    let seeker_catalog =
        evaluate_catalog_feasibility(None, "Seeker", "android", 7_478, Some(2_717), None, 4_096);
    assert_eq!(seeker_catalog.len(), BENCHMARK_CATALOG_MODEL_IDS.len());
    assert!(seeker_catalog[0].fits); // FunctionGemma-270M
    assert!(seeker_catalog[1].fits); // LFM3-1.7B-IQ4_XS_RCO
    assert!(seeker_catalog[2].fits); // LFM3-1.7B-Q6_K_SLQ (1820 <= 2717)
    assert_eq!(
        seeker_catalog[3].status,
        ModelFeasibilityStatus::OomPreflightRefused
    ); // Ternary-Bonsai-27B
    assert_eq!(
        seeker_catalog[4].status,
        ModelFeasibilityStatus::OomPreflightRefused
    ); // Inkling-2-Mini

    // iPhone 13 physical iOS (1,600 MiB Jetsam available): FunctionGemma + 1GB fit, SLQ/Bonsai/Inkling refused.
    let iphone13_slq = evaluate_model_feasibility(
        "LFM3-1.7B-Q6_K_SLQ",
        None,
        "iPhone 13",
        "ios",
        3_666,
        None,
        Some(1_600),
        4_096,
    );
    assert_eq!(
        iphone13_slq.status,
        ModelFeasibilityStatus::OomPreflightRefused
    );
    assert!(!iphone13_slq.fits);

    // benchmark_local_model on Bonsai-27B & Inkling-2-Mini on Seeker MUST refuse without tok/s fabrication.
    for (model_id, expected_bytes) in [
        (BONSAI_27B_MODEL_ID, BONSAI_27B_SIZE_BYTES),
        (INKLING_2_MINI_MODEL_ID, INKLING_2_MINI_SIZE_BYTES),
    ] {
        let rec = benchmark_local_model(
            model_id,
            None,
            "Seeker",
            "android",
            7_478,
            Some(2_717),
            None,
            4_096,
            "test",
            16,
            None,
            None,
        );
        assert_eq!(rec.status, ModelBenchmarkStatus::OomPreflightRefused);
        assert_eq!(rec.size_bytes, expected_bytes);
        assert!(rec.prefill_tps.is_none());
        assert!(rec.decode_tps.is_none());
        assert_eq!(rec.cloud_egress_bytes, 0);
        assert!(rec.refusal_reason.is_some());
    }

    // Even if a caller manually constructs a sanitized refused record with tok/s, sanitized() strips them.
    let coerced = ModelBenchmarkRecord {
        model_id: BONSAI_27B_MODEL_ID.to_string(),
        size_bytes: BONSAI_27B_SIZE_BYTES,
        device_model: "Seeker".to_string(),
        platform: "android".to_string(),
        status: ModelBenchmarkStatus::OomPreflightRefused,
        prefill_tps: Some(99.9),
        decode_tps: Some(42.4),
        peak_rss_mb: None,
        pre_energy: None,
        post_energy: None,
        cloud_egress_bytes: 123,
        refusal_reason: Some("OOM".to_string()),
        required_ram_mb: Some(6_200),
        available_ram_mb: Some(2_717),
        compute_backend: None,
        kv_precision: Some("RotatedQ4_0".to_string()),
    }
    .sanitized();
    assert!(coerced.prefill_tps.is_none());
    assert!(coerced.decode_tps.is_none());
    assert_eq!(coerced.cloud_egress_bytes, 0);
}

#[test]
fn gguf_preflight_on_disk_computes_real_header_memory_budget() {
    let dir = TempDirGuard::new("gguf_preflight");
    let gguf_path = dir.0.join("synthetic-bonsai.gguf");

    // Synthetic qwen35/PTQ1_0 GGUF header representing ~6 GiB of weights.
    let spec = SyntheticGgufSpec {
        architecture: "qwen35".to_string(),
        name: "Ternary-Bonsai-2.5-27B-PTQ1_0".to_string(),
        u32_kvs: vec![
            ("qwen35.block_count".to_string(), 64),
            ("qwen35.context_length".to_string(), 32_768),
            ("qwen35.embedding_length".to_string(), 5_120),
            ("qwen35.feed_forward_length".to_string(), 14_336),
            ("qwen35.attention.head_count".to_string(), 40),
            ("qwen35.attention.head_count_kv".to_string(), 8),
            ("qwen35.attention.key_length".to_string(), 128),
            ("qwen35.attention.value_length".to_string(), 128),
            ("qwen35.full_attention_interval".to_string(), 4),
            ("qwen35.ssm.conv_kernel".to_string(), 4),
            ("qwen35.ssm.state_size".to_string(), 128),
            ("qwen35.ssm.group_count".to_string(), 16),
            ("qwen35.ssm.inner_size".to_string(), 5_120),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        tensors: vec![(
            "blk.0.ffn_gate.weight".to_string(),
            vec![128, 200_000_000],
            GgmlType::Ptq1_0,
        )],
    };
    let bytes = encode_synthetic_gguf_v3(&spec);
    fs::write(&gguf_path, bytes).expect("write synthetic gguf");

    let refused = evaluate_model_feasibility(
        BONSAI_27B_MODEL_ID,
        Some(&gguf_path),
        "Seeker",
        "android",
        7_478,
        Some(2_717),
        None,
        4_096,
    );
    assert!(refused.gguf_inspected);
    assert_eq!(refused.status, ModelFeasibilityStatus::OomPreflightRefused);
    assert!(!refused.fits);
    assert!(refused.required_ram_mb.unwrap_or(0) > 5_000);
}

#[test]
fn ffi_probe_record_energy_and_benchmark_endpoints_work_end_to_end() {
    let dir = TempDirGuard::new("ffi_m4");
    let vault_dir = CString::new(dir.0.to_string_lossy().as_bytes()).unwrap();
    let key = [0x42u8; 32];
    let handle = unsafe {
        sw_mobile_init(
            vault_dir.as_ptr(),
            key.as_ptr(),
            key.len(),
            PrivacyMode::SovereignDeviceOnly.to_ffi_code(),
        )
    };
    assert!(!handle.is_null(), "sw_mobile_init must succeed");

    // 1. Record Android-style EnergyThermalSnapshot (verifying cloud_egress_bytes is forced to 0).
    let snap_c = CString::new(
        json!({
            "battery_percent": 68,
            "is_charging": true,
            "battery_temp_c": 30.5,
            "thermal_status": "nominal",
            "current_now_ua": 382_600,
            "charge_counter_uah": 1_090_020,
            "energy_counter_nwh": null,
            "voltage_mv": 3_846,
            "charging_source": "usb",
            "available_ram_mb": 2_717,
            "is_simulator": false,
            "cloud_egress_bytes": 12345
        })
        .to_string(),
    )
    .unwrap();
    let snap_resp =
        take_ffi_json(unsafe { sw_mobile_record_energy_snapshot(handle, snap_c.as_ptr()) });
    assert_eq!(snap_resp["ok"], true);
    assert_eq!(snap_resp["snapshot"]["cloud_egress_bytes"], 0);
    assert_eq!(snap_resp["snapshot"]["current_now_ua"], 382_600);

    // 2. Benchmark Bonsai-27B on Seeker (preflight refusal) and on ios_simulator (unsupported).
    let req_seeker = CString::new(
        json!({
            "model_id": BONSAI_27B_MODEL_ID,
            "device_model": "Seeker",
            "platform": "android",
            "total_ram_mb": 7_478,
            "available_ram_mb": 2_717,
            "context_len": 4_096
        })
        .to_string(),
    )
    .unwrap();
    let bench_seeker =
        take_ffi_json(unsafe { sw_mobile_benchmark_model_json(handle, req_seeker.as_ptr()) });
    assert_eq!(bench_seeker["ok"], true);
    assert_eq!(bench_seeker["record"]["status"], "oom_preflight_refused");
    assert!(bench_seeker["record"]["prefill_tps"].is_null());
    assert!(bench_seeker["record"]["decode_tps"].is_null());
    assert_eq!(bench_seeker["record"]["cloud_egress_bytes"], 0);

    let req_sim = CString::new(
        json!({
            "model_id": BONSAI_27B_MODEL_ID,
            "device_model": "iPhone 17 Pro",
            "platform": "ios_simulator",
            "total_ram_mb": 98_304,
            "available_ram_mb": 60_000,
            "context_len": 4_096
        })
        .to_string(),
    )
    .unwrap();
    let bench_sim =
        take_ffi_json(unsafe { sw_mobile_benchmark_model_json(handle, req_sim.as_ptr()) });
    assert_eq!(bench_sim["ok"], true);
    assert_eq!(bench_sim["record"]["status"], "unsupported");
    assert!(bench_sim["record"]["prefill_tps"].is_null());
    assert!(bench_sim["record"]["decode_tps"].is_null());

    // 3. Probe device includes peak_rss_mb, cloud_egress_bytes == 0, energy_snapshot, model_feasibility.
    let probe = take_ffi_json(unsafe { sw_mobile_probe_device_json(handle) });
    assert_eq!(probe["ok"], true);
    assert_eq!(probe["cloud_egress_bytes"], 0);
    assert!(probe["energy_snapshot"].is_object());
    assert_eq!(
        probe["model_feasibility"].as_array().map(|a| a.len()),
        Some(5)
    );
    assert_eq!(
        probe["last_benchmark_records"].as_array().map(|a| a.len()),
        Some(2)
    );

    unsafe { sw_mobile_destroy(handle) };
}

#[test]
fn explicit_ios_platform_respects_recorded_simulator_energy_snapshot() {
    let dir = TempDirGuard::new("ffi_ios_sim_platform_gate");
    let vault_dir = CString::new(dir.0.to_string_lossy().as_bytes()).unwrap();
    let key = [0x22u8; 32];
    let h = unsafe {
        sw_mobile_init(
            vault_dir.as_ptr(),
            key.as_ptr(),
            key.len(),
            PrivacyMode::SovereignDeviceOnly.to_ffi_code(),
        )
    };
    assert!(!h.is_null());

    // 1. Record is_simulator = true in latest_energy_snapshot
    let energy_json = CString::new(
        r#"{"battery_percent":100,"is_charging":true,"thermal_status":"nominal","available_ram_mb":16384,"jetsam_available_ram_mb":16384,"is_simulator":true,"cloud_egress_bytes":0}"#,
    )
    .unwrap();
    let snap_resp =
        take_ffi_json(unsafe { sw_mobile_record_energy_snapshot(h, energy_json.as_ptr()) });
    assert_eq!(snap_resp["ok"], true);
    assert_eq!(snap_resp["snapshot"]["is_simulator"], true);

    // 2. Request benchmark with explicit "platform": "ios" -> must resolve to "ios_simulator"
    let bench_req = CString::new(
        r#"{"model_id":"functiongemma-270m-it","device_model":"iPhone17,1","platform":"ios","max_tokens":16,"cloud_egress_bytes":0}"#,
    )
    .unwrap();
    let resp = take_ffi_json(unsafe { sw_mobile_benchmark_model_json(h, bench_req.as_ptr()) });
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["record"]["platform"], "ios_simulator");
    assert_eq!(resp["record"]["status"], "unsupported");
    assert!(resp["record"]["prefill_tps"].is_null());
    assert!(resp["record"]["decode_tps"].is_null());

    unsafe { sw_mobile_destroy(h) };

    // 3. Inline pre_energy.is_simulator = true must also force explicit "platform": "ios" -> "ios_simulator"
    let dir2 = TempDirGuard::new("ffi_pre_energy_sim_gate");
    let vault_dir2 = CString::new(dir2.0.to_string_lossy().as_bytes()).unwrap();
    let h2 = unsafe {
        sw_mobile_init(
            vault_dir2.as_ptr(),
            key.as_ptr(),
            key.len(),
            PrivacyMode::SovereignDeviceOnly.to_ffi_code(),
        )
    };
    assert!(!h2.is_null());
    let inline_req = CString::new(
        r#"{"model_id":"functiongemma-270m-it","device_model":"iPhone17,1","platform":"ios","max_tokens":16,"pre_energy":{"battery_percent":100,"is_charging":true,"thermal_status":"nominal","available_ram_mb":16384,"jetsam_available_ram_mb":16384,"is_simulator":true,"cloud_egress_bytes":0},"cloud_egress_bytes":0}"#,
    )
    .unwrap();
    let resp2 = take_ffi_json(unsafe { sw_mobile_benchmark_model_json(h2, inline_req.as_ptr()) });
    assert_eq!(resp2["ok"], true);
    assert_eq!(resp2["record"]["platform"], "ios_simulator");
    assert_eq!(resp2["record"]["status"], "unsupported");
    unsafe { sw_mobile_destroy(h2) };
}

fn build_hermetic_medgemma_gemma4_gguf_bytes(context_len: u32) -> Vec<u8> {
    const ALIGN: usize = 32;
    const TOKEN_TYPE_NORMAL: i32 = 1;
    const TOKEN_TYPE_CONTROL: i32 = 3;
    // IEEE-754 binary16 for 0.0625f32 (2^-4: sign=0, exp=11 -> 0x2C00).
    const F16_SCALE_0_0625: [u8; 2] = 0x2C00u16.to_le_bytes();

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
    fn make_q8_block(quant: i8) -> [u8; 34] {
        let mut blk = [0u8; 34];
        blk[0..2].copy_from_slice(&F16_SCALE_0_0625);
        for b in &mut blk[2..] {
            *b = quant as u8;
        }
        blk
    }
    fn enc_q8(rows: usize, cols: usize, quant: i8) -> Vec<u8> {
        let blk = make_q8_block(quant);
        let blocks = rows * (cols / 32);
        let mut out = Vec::with_capacity(blocks * 34);
        for _ in 0..blocks {
            out.extend_from_slice(&blk);
        }
        out
    }

    let n_layers = 2usize;
    let n_embd = 128usize;
    let n_ff = 256usize;
    let n_head = 4usize;
    let n_head_kv = 2usize;
    let head_dim = 64usize;
    // Sized so total weights + 4096-ctx KV budget exceeds 2 MiB (`budget.total_mib() > 0`)
    // while keeping load + 2-token deterministic CPU/Metal execution in single-digit milliseconds.
    let vocab_size = 8_192usize;

    let mut tokens = vec![
        "<pad>".to_string(),
        "<eos>".to_string(),
        "<bos>".to_string(),
        "<unk>".to_string(),
        "<|turn>".to_string(),
        "<turn|>".to_string(),
        "<|think|>".to_string(),
        "<|channel>".to_string(),
        "<channel|>".to_string(),
        " ".to_string(),
        "H".to_string(),
        "i".to_string(),
    ];
    let mut token_types = vec![
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_NORMAL,
        TOKEN_TYPE_NORMAL,
        TOKEN_TYPE_NORMAL,
    ];
    for idx in tokens.len()..vocab_size {
        let ch = (b'a' + ((idx - 12) % 26) as u8) as char;
        if idx < 12 + 26 {
            tokens.push(ch.to_string());
        } else {
            tokens.push(format!("tok_{idx}"));
        }
        token_types.push(TOKEN_TYPE_NORMAL);
    }
    let scores = vec![0.0f32; vocab_size];

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    kv_str(&mut kv_buf, "general.architecture", "gemma4");
    kv_count += 1;
    kv_str(
        &mut kv_buf,
        "general.name",
        "hermetic-medgemma-2-E4B-it-synthetic",
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.block_count", n_layers as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.context_length", context_len);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.embedding_length", n_embd as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.feed_forward_length", n_ff as u32);
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.attention.head_count", n_head as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma4.attention.head_count_kv",
        n_head_kv as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.attention.key_length", head_dim as u32);
    kv_count += 1;
    kv_u32(
        &mut kv_buf,
        "gemma4.attention.value_length",
        head_dim as u32,
    );
    kv_count += 1;
    kv_u32(&mut kv_buf, "gemma4.attention.sliding_window", 64);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma4.rope.freq_base", 1_000_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma4.rope.freq_base_swa", 10_000.0);
    kv_count += 1;
    kv_f32(&mut kv_buf, "gemma4.attention.layer_norm_rms_epsilon", 1e-6);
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
        let low_blk = make_q8_block(1);
        let hi_blk = make_q8_block(24);
        let blocks_per_row = n_embd / 32;
        let mut buf = Vec::with_capacity(vocab_size * blocks_per_row * 34);
        for row in 0..vocab_size {
            // Bias non-EOS printable token row 12 ('a') above EOS (row 1) so greedy decode emits 2 tokens.
            let blk = if row == 12 { &hi_blk } else { &low_blk };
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
            enc_f32(&vec![1.0; n_embd]),
        ),
    ];

    for layer in 0..n_layers {
        tensors.extend([
            (
                format!("blk.{layer}.attn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                format!("blk.{layer}.attn_q.weight"),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head * head_dim, n_embd, 1),
            ),
            (
                format!("blk.{layer}.attn_k.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd, 1),
            ),
            (
                format!("blk.{layer}.attn_v.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                enc_q8(n_head_kv * head_dim, n_embd, 1),
            ),
            (
                format!("blk.{layer}.attn_q_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                format!("blk.{layer}.attn_k_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; head_dim]),
            ),
            (
                format!("blk.{layer}.attn_output.weight"),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_head * head_dim, 1),
            ),
            (
                format!("blk.{layer}.post_attention_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                format!("blk.{layer}.ffn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
            (
                format!("blk.{layer}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd, 1),
            ),
            (
                format!("blk.{layer}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                enc_q8(n_ff, n_embd, 1),
            ),
            (
                format!("blk.{layer}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                enc_q8(n_embd, n_ff, 1),
            ),
            (
                format!("blk.{layer}.post_ffw_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                enc_f32(&vec![1.0; n_embd]),
            ),
        ]);
    }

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
fn medgemma_ud_q4_k_xl_real_measured_telemetry() {
    let pinned = find_pinned_model(MEDGEMMA_E4B_Q4_K_XL_MODEL_ID)
        .expect("UD-Q4_K_XL must exist in PINNED_MOBILE_MODELS");

    // 100% hermetic fixture (`MC-3`): never skip or depend on `/Users/ivo/.cache` existing!
    // Optionally honors `SELFWARE_MEDGEMMA_GGUF_PATH` when explicitly provided for full-weight
    // benchmarking; otherwise synthesizes a real self-contained `gemma4` GGUF v3 fixture in a
    // temporary directory so every CI environment executes the full verify + load + inference +
    // multimodal fail-closed + ephemeral burn pipeline.
    let hermetic_dir = TempDirGuard::new("hermetic_medgemma_e4b");
    let external_override = std::env::var_os("SELFWARE_MEDGEMMA_GGUF_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_file());

    let (gguf_path_buf, expected_sha256, expected_size_bytes, is_hermetic_fixture) =
        if let Some(ext_path) = external_override {
            (
                ext_path,
                pinned.sha256.to_string(),
                pinned.size_bytes,
                false,
            )
        } else {
            let synthetic_bytes = build_hermetic_medgemma_gemma4_gguf_bytes(4_096);
            let synthetic_sha = hex::encode(Sha256::digest(&synthetic_bytes));
            let synthetic_size = synthetic_bytes.len() as u64;
            let fixture_path = hermetic_dir.0.join("hermetic-medgemma-2-E4B-it.gguf");
            fs::write(&fixture_path, &synthetic_bytes).expect("write hermetic gemma4 GGUF fixture");
            (fixture_path, synthetic_sha, synthetic_size, true)
        };
    let gguf_path: &Path = &gguf_path_buf;

    let preflight = inspect_gguf_file(gguf_path).expect("inspect MedGemma GGUF header");
    assert!(preflight.is_gemma4(), "expected gemma4 GGUF architecture");
    let budget = preflight.estimate_memory_budget(4_096, KvCacheDtype::Q4_0, 1, false, 512);
    assert!(budget.total_mib() > 0);
    assert!(budget.weights_bytes > 0);
    assert!(budget.kv_cache_bytes > 0);

    let mut ledger = PrivacyLedger::default();
    let mut device = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
    if is_hermetic_fixture {
        // Ensure small-RAM hermetic CI containers still exercise the MedGemma2E4b runtime tier.
        device.total_ram_mb = device.total_ram_mb.max(16_384);
        device.available_ram_mb = device.available_ram_mb.max(8_192);
        device.ram_measured = true;
        device.thermal_state = selfware_mobile::voice_router::ThermalState::Nominal;
    }
    let mut rt = MobileNeuralRuntime::with_isolated_gpu_guard(PrivacyMode::SovereignDeviceOnly);
    rt.switch_model_tier(
        selfware_mobile::ModelTier::MedGemma2E4b,
        &device,
        &mut ledger,
    )
    .expect("activate MedGemma2E4b tier before loading verified weights");

    let load_t0 = Instant::now();
    let cap = rt
        .load_medgemma_e4b_from_path(
            gguf_path,
            Some((&expected_sha256, expected_size_bytes)),
            &mut ledger,
            &device,
        )
        .expect("load verified MedGemma GGUF");
    let load_ms = load_t0.elapsed().as_secs_f64() * 1000.0;
    assert!(cap.supported);
    assert!(load_ms > 0.0);
    assert_eq!(ledger.cloud_bytes_sent, 0);
    assert!(!ledger.verified_models.is_empty());

    let prompt = "Hi";
    let max_tokens = 2;
    let run1 = rt
        .run_medgemma_deterministic(prompt, max_tokens, 42, true)
        .expect("deterministic MedGemma run 1");
    let run2 = rt
        .run_medgemma_deterministic(prompt, max_tokens, 42, true)
        .expect("deterministic MedGemma run 2");

    assert!(!run1.token_ids.is_empty());
    assert_eq!(
        run1.token_ids, run2.token_ids,
        "temp=0.0 seed=42 token_ids must match bit-for-bit"
    );
    assert_eq!(
        run1.text, run2.text,
        "temp=0.0 seed=42 text must match bit-for-bit"
    );
    assert!(run1.prefill_tps > 0.0);
    assert!(run1.decode_tps > 0.0);
    assert!(run1.prefill_ms > 0.0);
    assert!(run1.decode_ms > 0.0);
    assert!(run2.prefill_tps > 0.0);
    assert!(run2.decode_tps > 0.0);

    let peak_rss_mb = read_process_peak_rss_mb().expect("peak RSS measurement must be available");
    assert!(peak_rss_mb > 0);

    // Honest fail-closed refusal for absent / non-embedded mmproj-F16.gguf vision & audio encoders.
    let vision_err = rt
        .run_medgemma_multimodal(
            &Gemma4MultimodalInput {
                prompt_text: "Describe lab chart".to_string(),
                image: Some(Gemma4ImageInput {
                    max_soft_tokens: 70,
                    soft_token_embeddings: None,
                }),
                audio: None,
            },
            max_tokens,
            42,
            true,
        )
        .expect_err("vision multimodal must fail closed when mmproj-F16 is absent");
    let vision_err_str = vision_err.to_string();
    assert!(
        vision_err_str.contains("vision encoder"),
        "expected VisionEncoderUnavailable error, got: {vision_err_str}"
    );

    let audio_err = rt
        .run_medgemma_multimodal(
            &Gemma4MultimodalInput {
                prompt_text: "Check breathing sample".to_string(),
                image: None,
                audio: Some(Gemma4AudioInput {
                    sample_rate_hz: 16_000,
                    pcm_samples: vec![0.0; 1_600],
                    supplied_only: true,
                    soft_token_embeddings: None,
                }),
            },
            max_tokens,
            42,
            true,
        )
        .expect_err("audio multimodal must fail closed when audio encoder is absent");
    let audio_err_str = audio_err.to_string();
    assert!(
        audio_err_str.contains("audio encoder"),
        "expected AudioEncoderUnavailable error, got: {audio_err_str}"
    );

    assert!(rt.burn_ephemeral());
    assert_eq!(ledger.cloud_bytes_sent, 0);

    let telemetry = json!({
        "model_id": MEDGEMMA_E4B_Q4_K_XL_MODEL_ID,
        "hermetic_fixture": is_hermetic_fixture,
        "size_bytes": expected_size_bytes,
        "pinned_catalog_size_bytes": pinned.size_bytes,
        "ctx": 4096,
        "preflight_total_mib": budget.total_mib(),
        "preflight_weights_mib": budget.weights_bytes.div_ceil(1024 * 1024),
        "preflight_ple_mib": budget.ple_weights_bytes.div_ceil(1024 * 1024),
        "preflight_kv_mib": budget.kv_cache_bytes.div_ceil(1024 * 1024),
        "load_ms": load_ms,
        "peak_rss_mb": peak_rss_mb,
        "prompt_tokens": run1.prompt_tokens,
        "generated_tokens": run1.generated_tokens,
        "prefill_ms": run1.prefill_ms,
        "decode_ms": run1.decode_ms,
        "prefill_tps": run1.prefill_tps,
        "decode_tps": run1.decode_tps,
        "run2_prefill_tps": run2.prefill_tps,
        "run2_decode_tps": run2.decode_tps,
        "deterministic_match": run1.token_ids == run2.token_ids && run1.text == run2.text,
        "burn_ephemeral": true,
        "mmproj_fail_closed": true,
        "vision_refusal": vision_err_str,
        "audio_refusal": audio_err_str,
        "cloud_egress_bytes": ledger.cloud_bytes_sent,
    });
    println!("MEDGEMMA_UD_Q4_K_XL_TELEMETRY {telemetry}");
}
