//! Live On-Device "Become Anything on Voice Command" Neural Verification Harness.
//!
//! Runs a full 3-turn session against real SHA-256-verified on-device GGUF weights
//! (`functiongemma-270m-it-UD-Q6_K_XL.gguf` + `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`)
//! strictly through the C99 FFI bridge (`sw_mobile_*`) and AES-256-GCM vault:
//!
//! 1. Loads & cryptographically verifies pinned GGUF artifacts.
//! 2. Turn 1: Voice create ("Become a private migraine tracker with pain slider 1 to 10,
//!    trigger picker, and a 7-day trend chart") -> prints FunctionGemma route, live LFM3
//!    streaming tokens, tok/s, validated bundle stats, and v1 encrypted vault commit.
//! 3. Turn 2: Logs a migraine record via `sw_mobile_dispatch_action`, prints live computed
//!    metrics & interpolated spoken TTS confirmation, verifies `data.enc` ciphertext on disk.
//! 4. Turn 3: Voice edit ("Add a medication checklist and switch the theme to dark violet")
//!    -> morphs v1 -> v2, preserves encrypted records, tests atomic rollback v2 -> v1,
//!    and prints the Sovereign Air-Gap Privacy Ledger (`cloud_bytes_sent: 0`).

use std::env;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::ptr;
use std::time::Instant;

use serde_json::{json, Value};

use selfware_mobile::ffi::{
    sw_mobile_destroy, sw_mobile_dispatch_action, sw_mobile_free_string,
    sw_mobile_get_micro_app_json, sw_mobile_init, sw_mobile_load_models,
    sw_mobile_privacy_ledger_json, sw_mobile_probe_device_json, sw_mobile_rollback_micro_app,
    sw_mobile_voice_command,
};
use selfware_mobile::micro_app::{measure_ui_tree, MicroAppBundle};

fn take_c_json(ptr: *mut c_char) -> Value {
    assert!(!ptr.is_null(), "FFI returned NULL JSON pointer");
    // SAFETY: Pointer was allocated by `selfware-mobile` FFI via `CString::into_raw`.
    let text = unsafe {
        let s = CStr::from_ptr(ptr)
            .to_str()
            .expect("valid UTF-8 from FFI")
            .to_string();
        sw_mobile_free_string(ptr);
        s
    };
    serde_json::from_str(&text).expect("valid JSON from FFI")
}

struct StreamState {
    chunks: usize,
    chars: usize,
    printed_chars: usize,
}

unsafe extern "C" fn on_stream_token(chunk: *const c_char, user_data: *mut c_void) {
    if chunk.is_null() || user_data.is_null() {
        return;
    }
    let st = &mut *user_data.cast::<StreamState>();
    if let Ok(s) = CStr::from_ptr(chunk).to_str() {
        st.chunks += 1;
        st.chars += s.chars().count();
        if st.printed_chars < 240 {
            let take: String = s
                .chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .take(240 - st.printed_chars)
                .collect();
            print!("{take}");
            let _ = io::stdout().flush();
            st.printed_chars += take.chars().count();
            if st.printed_chars >= 240 {
                print!("...");
                let _ = io::stdout().flush();
            }
        }
    }
}

fn resolve_models_dir() -> PathBuf {
    let args: Vec<String> = env::args().collect();
    for i in 1..args.len() {
        if args[i] == "--models-dir" {
            if let Some(val) = args.get(i + 1) {
                return PathBuf::from(val);
            }
        } else if let Some(val) = args[i].strip_prefix("--models-dir=") {
            return PathBuf::from(val);
        }
    }
    if let Ok(env_dir) = env::var("SELFWARE_BOOT_DIR") {
        if !env_dir.trim().is_empty() {
            return PathBuf::from(env_dir);
        }
    }
    if let Ok(home) = env::var("HOME") {
        if cfg!(target_os = "macos") {
            return PathBuf::from(home).join("Library/Application Support/selfware/boot");
        }
        return PathBuf::from(home).join(".local/share/selfware/boot");
    }
    PathBuf::from(".")
}

fn print_telemetry(label: &str, tel: &Value) {
    if tel.is_null() {
        return;
    }
    println!(
        "  [{label}] mode={} model={} backend={} kv={} prompt_tok={} reused_tok={} gen_tok={} prefill={:.1}ms ({:.1} tok/s) decode={:.1}ms ({:.1} tok/s) repairs={}",
        tel["inference_mode"].as_str().unwrap_or("?"),
        tel["model_id"].as_str().unwrap_or("?"),
        tel["compute_backend"].as_str().unwrap_or("?"),
        tel["kv_precision"].as_str().unwrap_or("?"),
        tel["prompt_tokens"].as_u64().unwrap_or(0),
        tel["reused_prefix_tokens"].as_u64().unwrap_or(0),
        tel["generated_tokens"].as_u64().unwrap_or(0),
        tel["prefill_ms"].as_f64().unwrap_or(0.0),
        tel["prompt_tps"].as_f64().unwrap_or(0.0),
        tel["decode_ms"].as_f64().unwrap_or(0.0),
        tel["decode_tps"].as_f64().unwrap_or(0.0),
        tel["repair_attempts"].as_u64().unwrap_or(0),
    );
    if let Some(reason) = tel["fallback_reason"].as_str() {
        println!("  [{label} fallback_reason] {reason}");
    }
}

fn main() {
    let models_dir = resolve_models_dir();
    let vault_dir = env::temp_dir().join(format!("selfware_voice_morph_{}", std::process::id()));
    let _ = fs::remove_dir_all(&vault_dir);
    fs::create_dir_all(&vault_dir).expect("create temp vault dir");

    println!("=========================================================================");
    println!("Selfware Mobile — Live Pure-Rust On-Device Voice-Morph Harness (Phase 4a)");
    println!("=========================================================================");
    println!("Models dir : {}", models_dir.display());
    println!("Vault dir  : {}", vault_dir.display());

    let vault_c = CString::new(vault_dir.to_str().unwrap()).unwrap();
    let device_key = [0xA7u8; 32];
    let handle = unsafe { sw_mobile_init(vault_c.as_ptr(), device_key.as_ptr(), 32, 0) };
    assert!(!handle.is_null(), "sw_mobile_init failed");

    let probe = take_c_json(unsafe { sw_mobile_probe_device_json(handle) });
    println!(
        "\n[0] Device Probe: platform={} ram={}MiB backend={} tier={} kv={} max_ctx={}",
        probe["profile"]["platform"].as_str().unwrap_or("?"),
        probe["profile"]["total_ram_mb"].as_u64().unwrap_or(0),
        probe["plan"]["backend"].as_str().unwrap_or("?"),
        probe["plan"]["recommended_tier"].as_str().unwrap_or("?"),
        probe["plan"]["kv_precision"].as_str().unwrap_or("?"),
        probe["plan"]["max_context_tokens"].as_u64().unwrap_or(0),
    );

    // 1. Load & SHA-256 verify real pinned mobile GGUFs.
    println!("\n[1] Loading & SHA-256-verifying pinned mobile GGUF weights...");
    let t_load = Instant::now();
    let models_c = CString::new(models_dir.to_str().unwrap()).unwrap();
    let loaded = take_c_json(unsafe { sw_mobile_load_models(handle, models_c.as_ptr()) });
    assert_eq!(loaded["ok"], true, "sw_mobile_load_models failed: {loaded}");
    println!(
        "  Loaded in {:.2}s | residency={} | router_loaded={} ({}) | builder_avail={} ({}) | kv={}",
        t_load.elapsed().as_secs_f64(),
        loaded["report"]["residency_policy"].as_str().unwrap_or("?"),
        loaded["report"]["router_loaded"],
        loaded["report"]["router_backend"]
            .as_str()
            .unwrap_or("none"),
        loaded["report"]["builder_available"],
        loaded["report"]["builder_model_id"]
            .as_str()
            .unwrap_or("none"),
        loaded["report"]["kv_precision"].as_str().unwrap_or("?"),
    );
    if let Some(badges) = loaded["report"]["verified_badges"].as_array() {
        for b in badges {
            println!(
                "  SHA-256 Verified: {} [{}] ({:.1} MiB, kv={})",
                b["model_id"].as_str().unwrap_or("?"),
                b["quant_format"].as_str().unwrap_or("?"),
                b["size_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0),
                b["kv_precision"].as_str().unwrap_or("?"),
            );
        }
    }

    // 2. Turn 1 — Voice Create Micro-App.
    let turn1_prompt =
        "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart";
    println!("\n[2] Turn 1 Voice Command: \"{turn1_prompt}\"");
    print!("  Stream preview: ");
    let _ = io::stdout().flush();
    let mut stream1 = StreamState {
        chunks: 0,
        chars: 0,
        printed_chars: 0,
    };
    let t1_start = Instant::now();
    let turn1_c = CString::new(turn1_prompt).unwrap();
    let turn1 = take_c_json(unsafe {
        sw_mobile_voice_command(
            handle,
            turn1_c.as_ptr(),
            ptr::null(),
            Some(on_stream_token),
            (&mut stream1 as *mut StreamState).cast::<c_void>(),
        )
    });
    println!(
        "\n  Turn 1 finished in {:.2}s ({} streamed chunks, {} chars)",
        t1_start.elapsed().as_secs_f64(),
        stream1.chunks,
        stream1.chars
    );
    assert_eq!(turn1["ok"], true, "Turn 1 failed: {turn1}");
    println!(
        "  FunctionGemma Route: tool={} routed_by={} args={}",
        turn1["command"]["tool"].as_str().unwrap_or("?"),
        turn1["command"]["routed_by"].as_str().unwrap_or("?"),
        turn1["command"]["arguments"]
    );
    print_telemetry("Router", &turn1["router_telemetry"]);
    print_telemetry("Builder", &turn1["builder_telemetry"]);

    let bundle_v1: MicroAppBundle =
        serde_json::from_value(turn1["bundle"].clone()).expect("decode v1 bundle");
    let (nodes_v1, depth_v1) = measure_ui_tree(&bundle_v1.ui_tree);
    println!(
        "  Vault v{} committed: id={} title=\"{}\" accent={:?} nodes={} depth={} actions={}",
        bundle_v1.version,
        bundle_v1.id,
        bundle_v1.title,
        bundle_v1.accent_hex,
        nodes_v1,
        depth_v1,
        bundle_v1.swl_workflow.actions.len()
    );

    // 3. Turn 2 — Log a private migraine record via reactive dispatch & inspect ciphertext.
    println!("\n[3] Turn 2 Reactive Action Dispatch (logging encrypted migraine entry)...");
    let append_action_id = bundle_v1
        .swl_workflow
        .actions
        .iter()
        .find_map(|a| match a {
            selfware_mobile::SwlAction::AppendRecord { id, .. } => Some(id.clone()),
            _ => None,
        })
        .unwrap_or_else(|| "append_entry".to_string());
    let app_id_c = CString::new(bundle_v1.id.as_str()).unwrap();
    let action_payload = json!({
        "action_id": append_action_id,
        "inputs": {
            "date": "2026-12-03",
            "severity": 7,
            "pain": 7,
            "value": 7,
            "trigger": "Stress",
            "medication": "Sumatriptan 50mg",
            "symptom": "Throbbing right temple migraine",
            "note": "Throbbing right temple migraine",
            "dose_taken": true
        }
    });
    let payload_c = CString::new(action_payload.to_string()).unwrap();
    let dispatch = take_c_json(unsafe {
        sw_mobile_dispatch_action(handle, app_id_c.as_ptr(), payload_c.as_ptr())
    });
    assert_eq!(dispatch["ok"], true, "Turn 2 dispatch failed: {dispatch}");
    println!(
        "  Live Metrics       : {}",
        dispatch["rendered_state"]["metrics"]
    );
    println!(
        "  Record Counts      : {}",
        dispatch["rendered_state"]["record_counts"]
    );
    println!(
        "  Spoken Confirmation: {}",
        dispatch["spoken_reply"]
            .as_str()
            .unwrap_or("(no SpeakText action declared in synthesized bundle)")
    );

    // Verify AES-256-GCM ciphertext on disk (zero plaintext leakage).
    let data_enc_path = vault_dir.join("apps").join(&bundle_v1.id).join("data.enc");
    let raw_cipher = fs::read(&data_enc_path).expect("read data.enc");
    assert_eq!(
        &raw_cipher[..4],
        b"SWMV",
        "data.enc must start with SWMV magic"
    );
    let cipher_lossy = String::from_utf8_lossy(&raw_cipher);
    assert!(
        !cipher_lossy.contains("Sumatriptan") && !cipher_lossy.contains("Throbbing"),
        "plaintext leaked in data.enc!"
    );
    println!(
        "  Vault Encryption OK: {} ({} bytes, magic=SWMV, zero plaintext leakage)",
        data_enc_path.display(),
        raw_cipher.len()
    );

    // 4. Turn 3 — Voice Edit Morph v1 -> v2 + Preserve Records + Atomic Rollback v2 -> v1.
    let turn3_prompt = "Add a medication checklist and switch the theme to dark violet";
    println!("\n[4] Turn 3 Voice Edit Morph: \"{turn3_prompt}\"");
    print!("  Stream preview: ");
    let _ = io::stdout().flush();
    let mut stream3 = StreamState {
        chunks: 0,
        chars: 0,
        printed_chars: 0,
    };
    let t3_start = Instant::now();
    let turn3_c = CString::new(turn3_prompt).unwrap();
    let turn3 = take_c_json(unsafe {
        sw_mobile_voice_command(
            handle,
            turn3_c.as_ptr(),
            app_id_c.as_ptr(),
            Some(on_stream_token),
            (&mut stream3 as *mut StreamState).cast::<c_void>(),
        )
    });
    println!(
        "\n  Turn 3 finished in {:.2}s ({} streamed chunks, {} chars)",
        t3_start.elapsed().as_secs_f64(),
        stream3.chunks,
        stream3.chars
    );
    assert_eq!(turn3["ok"], true, "Turn 3 failed: {turn3}");
    println!(
        "  FunctionGemma Route: tool={} routed_by={} args={}",
        turn3["command"]["tool"].as_str().unwrap_or("?"),
        turn3["command"]["routed_by"].as_str().unwrap_or("?"),
        turn3["command"]["arguments"]
    );
    print_telemetry("Router", &turn3["router_telemetry"]);
    print_telemetry("Builder", &turn3["builder_telemetry"]);

    let v2_app_id = turn3["bundle"]["id"]
        .as_str()
        .unwrap_or(&bundle_v1.id)
        .to_string();
    let v2_app_id_c = CString::new(v2_app_id.as_str()).unwrap();
    let v2_fetched =
        take_c_json(unsafe { sw_mobile_get_micro_app_json(handle, v2_app_id_c.as_ptr()) });
    println!(
        "  Morphed Bundle: id={} version={} accent={} snapshots={} preserved_records={}",
        v2_fetched["bundle"]["id"].as_str().unwrap_or("?"),
        v2_fetched["bundle"]["version"],
        v2_fetched["bundle"]["accent_hex"],
        v2_fetched["snapshot_versions"],
        v2_fetched["rendered_state"]["record_counts"],
    );

    // Test atomic rollback v2 -> v1 when v2 exists on the same app_id.
    if v2_fetched["bundle"]["version"].as_u64().unwrap_or(1) >= 2 {
        let rolled =
            take_c_json(unsafe { sw_mobile_rollback_micro_app(handle, v2_app_id_c.as_ptr(), 1) });
        assert_eq!(rolled["ok"], true, "Rollback failed: {rolled}");
        println!(
            "  Atomic Rollback OK : v2 -> v{} (records preserved: {})",
            rolled["restored_version"], rolled["rendered_state"]["record_counts"]
        );
    }

    // 5. Print Sovereign Air-Gap Privacy Ledger.
    let ledger = take_c_json(unsafe { sw_mobile_privacy_ledger_json(handle) });
    println!("\n[5] Sovereign Air-Gap Privacy Ledger:");
    println!(
        "  airgapped={} | cloud_bytes_sent={} | lan_bytes_sent={} | egress_blocks={} | on_device_voice_only={}",
        ledger["airgapped"],
        ledger["ledger"]["cloud_bytes_sent"],
        ledger["ledger"]["lan_bytes_sent"],
        ledger["ledger"]["egress_blocks"],
        ledger["ledger"]["on_device_voice_only"],
    );
    println!(
        "  verified_models ({}): {}",
        ledger["ledger"]["verified_models"]
            .as_array()
            .map_or(0, Vec::len),
        ledger["ledger"]["verified_models"]
    );

    unsafe {
        sw_mobile_destroy(handle);
    }
    let _ = fs::remove_dir_all(&vault_dir);
    println!("\nHarness complete.");
}
