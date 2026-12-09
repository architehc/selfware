//! Live release benchmark & Siri/Android/iOS use-case validation for
//! `onnx-community/functiongemma-270m-it-ONNX-GQA` (`model_q4f16.onnx`) loaded
//! via Selfware's zero-dependency pure-Rust ONNX-GQA loader into `NativeGemma3Engine`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};

use selfware_mobile::engine::{
    ensure_gemma3_gguf_cache_from_onnx_with_embd_quant, format_chat_prompt_for_arch, KvPrecision,
    NativeChatMessage, NativeGemma3Engine, NativeGenOptions, OnnxEmbeddingQuant,
};
use selfware_mobile::voice_router::{parse_functiongemma_tool_call, FUNCTIONGEMMA_MOBILE_TOOLS};

const FG_PRIME: &str = "<start_function_call>call:";

fn siri_mobile_action_tools() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "set_timer",
                "description": "Start a local countdown timer or alarm.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "duration_seconds": { "type": "integer", "description": "Duration in seconds" },
                        "label": { "type": "string", "description": "Short timer label" }
                    },
                    "required": ["duration_seconds"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "toggle_flashlight",
                "description": "Turn the device camera LED torch on or off.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean", "description": "true for on, false for off" }
                    },
                    "required": ["enabled"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "create_reminder",
                "description": "Schedule a local on-device reminder notification.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "Reminder title" },
                        "time_text": { "type": "string", "description": "Local time expression" }
                    },
                    "required": ["title"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "create_calendar_event",
                "description": "Create a local calendar event on device.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "Event title" },
                        "when": { "type": "string", "description": "Date and time expression" }
                    },
                    "required": ["title", "when"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "scan_ble_sensor",
                "description": "Scan local Bluetooth Low Energy health or IoT sensors.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "sensor_kind": { "type": "string", "description": "Sensor type such as heart_rate or thermometer" }
                    },
                    "required": ["sensor_kind"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "read_nfc_tag",
                "description": "Read a local NFC NDEF tag (foreground scan sheet on iOS).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "purpose": { "type": "string", "description": "Tag purpose such as pill_bottle or badge" }
                    },
                    "required": ["purpose"]
                }
            }
        }),
    ]
}

fn extract_called_tool_name(raw: &str) -> Option<String> {
    let after = raw.split("call:").nth(1)?;
    let end = after.find('{').unwrap_or(after.len());
    let name = after[..end].trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn run_eval_config(
    onnx_path: &Path,
    label: &str,
    embd_quant: OnnxEmbeddingQuant,
    kv_prec: KvPrecision,
) {
    let t_conv = Instant::now();
    let gguf_path = ensure_gemma3_gguf_cache_from_onnx_with_embd_quant(onnx_path, embd_quant)
        .expect("convert ONNX-GQA to GGUF cache");
    let conv_ms = t_conv.elapsed().as_secs_f64() * 1000.0;
    let gguf_mib = std::fs::metadata(&gguf_path).map(|m| m.len()).unwrap_or(0) as f64 / 1_048_576.0;

    let t_load = Instant::now();
    let mut engine = NativeGemma3Engine::load_with_kv(&gguf_path, 4096, Some(kv_prec))
        .expect("load converted ONNX-GQA into NativeGemma3Engine");
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let backend = engine.compute_backend().as_str().to_string();

    let core_cases: [(&str, &str); 8] = [
        (
            "Build a blood pressure log with systolic and diastolic inputs",
            "create_micro_app",
        ),
        (
            "Create a daily hydration tracker with a 2000 ml goal",
            "create_micro_app",
        ),
        (
            "Add a bar chart to my blood_pressure_log app",
            "edit_micro_app",
        ),
        (
            "Run log_water on water_log with 250 ml",
            "run_micro_app_action",
        ),
        (
            "Undo the last change and rollback blood_pressure_log",
            "rollback_micro_app",
        ),
        (
            "Show me the privacy ledger and check cloud egress",
            "check_privacy_ledger",
        ),
        (
            "Switch model tier to tier2_builder_slq",
            "switch_model_tier",
        ),
        (
            "Pair with my desktop node at 192.168.1.50 on LAN",
            "pair_lan_node",
        ),
    ];

    let siri_cases: [(&str, &str); 6] = [
        ("Set a timer for 10 minutes for pasta", "set_timer"),
        ("Turn on the flashlight", "toggle_flashlight"),
        (
            "Remind me at 8 PM to take evening magnesium",
            "create_reminder",
        ),
        (
            "Create a calendar event for dentist tomorrow at 2 PM",
            "create_calendar_event",
        ),
        ("Scan my Bluetooth heart rate strap", "scan_ble_sensor"),
        ("Read the NFC tag on my pill bottle", "read_nfc_tag"),
    ];

    let mut stop_token_ids = Vec::new();
    for tok in ["<end_function_call>", "<end_of_turn>", "<eos>"] {
        let ids = engine.tokenizer().encode_with_options(tok, false, true);
        if ids.len() == 1 && !stop_token_ids.contains(&ids[0]) {
            stop_token_ids.push(ids[0]);
        }
    }
    let opts = NativeGenOptions {
        max_tokens: 96,
        temperature: 0.0,
        top_p: 1.0,
        top_k: 1,
        seed: 42,
        include_special_tokens: true,
        stop_token_ids,
    };

    let mut core_ok = 0usize;
    let mut core_parsed = 0usize;
    let mut siri_ok = 0usize;
    let mut prefill_tps_sum = 0.0f64;
    let mut decode_tps_sum = 0.0f64;
    let mut n_runs = 0usize;

    let core_tools = Value::Array(FUNCTIONGEMMA_MOBILE_TOOLS.clone());
    let siri_tools = Value::Array(siri_mobile_action_tools());

    println!("\n================================================================");
    println!(
        "CONFIG: {label} | file={gguf_mib:.2} MiB | conv={conv_ms:.0}ms | load={load_ms:.0}ms | backend={backend} | kv={}",
        kv_prec.as_str()
    );
    println!("================================================================");

    let developer_core =
        "You are a model that can do function calling with the following functions.\n\
        Use edit_micro_app when modifying an existing active app (blood_pressure_log, water_log); \
        use run_micro_app_action when running a named action on an active app; \
        use create_micro_app only for brand-new apps.";
    let developer_siri = "You are a model that can do function calling with the following functions.\n\
        Choose the exact matching device tool: set_timer for countdowns, toggle_flashlight for torch/flashlight, \
        create_reminder for reminders, create_calendar_event for calendar events, scan_ble_sensor for Bluetooth sensors, \
        read_nfc_tag for NFC tags.";

    for (utterance, expected) in core_cases {
        engine.reset_kv();
        let msgs = vec![
            NativeChatMessage::new("developer", developer_core),
            NativeChatMessage::new("user", utterance),
        ];
        let mut prompt = format_chat_prompt_for_arch("gemma3", &msgs, Some(&core_tools));
        prompt.push_str(FG_PRIME);
        let res = engine.generate(&prompt, &opts).expect("generate core");
        let full = format!("{FG_PRIME}{}<end_function_call>", res.text.trim());
        let parsed = parse_functiongemma_tool_call(&full, utterance);
        let got_name = extract_called_tool_name(&full).unwrap_or_else(|| "<none>".to_string());
        if parsed.is_ok() {
            core_parsed += 1;
        }
        let exact = got_name == expected;
        if exact {
            core_ok += 1;
        }
        prefill_tps_sum += res.prompt_tps;
        decode_tps_sum += res.decode_tps;
        n_runs += 1;
        println!(
            "  [CORE {}] exp={expected:<22} got={got_name:<22} parsed={} ({:.0}/{:.1} tok/s) -> {}",
            if exact { "PASS" } else { "MISS" },
            parsed.is_ok(),
            res.prompt_tps,
            res.decode_tps,
            full.replace('\n', " ")
        );
    }

    for (utterance, expected) in siri_cases {
        engine.reset_kv();
        let msgs = vec![
            NativeChatMessage::new("developer", developer_siri),
            NativeChatMessage::new("user", utterance),
        ];
        let mut prompt = format_chat_prompt_for_arch("gemma3", &msgs, Some(&siri_tools));
        prompt.push_str(FG_PRIME);
        let res = engine.generate(&prompt, &opts).expect("generate siri");
        let full = format!("{FG_PRIME}{}<end_function_call>", res.text.trim());
        let got_name = extract_called_tool_name(&full).unwrap_or_else(|| "<none>".to_string());
        let exact = got_name == expected;
        if exact {
            siri_ok += 1;
        }
        prefill_tps_sum += res.prompt_tps;
        decode_tps_sum += res.decode_tps;
        n_runs += 1;
        println!(
            "  [SIRI {}] exp={expected:<22} got={got_name:<22} ({:.0}/{:.1} tok/s) -> {}",
            if exact { "PASS" } else { "MISS" },
            res.prompt_tps,
            res.decode_tps,
            full.replace('\n', " ")
        );
    }

    let kv_bytes = engine.kv_stats().allocated_bytes;
    println!(
        "SUMMARY {label}: core={core_ok}/8 (parsed={core_parsed}/8) | siri={siri_ok}/6 | total={}/14 | avg={:.1} prefill / {:.1} decode tok/s | kv={} B",
        core_ok + siri_ok,
        prefill_tps_sum / n_runs as f64,
        decode_tps_sum / n_runs as f64,
        kv_bytes
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--export-only") {
        let onnx_path = PathBuf::from(args.get(2).expect("missing ONNX path"));
        let quant_str = args.get(3).map(String::as_str).unwrap_or("q4_0");
        let out_path = PathBuf::from(args.get(4).expect("missing output GGUF path"));
        let embd_quant = match quant_str.to_ascii_lowercase().as_str() {
            "keep" | "f16" => OnnxEmbeddingQuant::KeepOriginal,
            "q8_0" | "q8" => OnnxEmbeddingQuant::QuantizeQ8_0,
            "q4_0" | "q4" => OnnxEmbeddingQuant::QuantizeQ4_0,
            other => panic!("unsupported --embd-quant '{other}' (expected keep|q8_0|q4_0)"),
        };
        let cached = ensure_gemma3_gguf_cache_from_onnx_with_embd_quant(&onnx_path, embd_quant)
            .expect("convert ONNX-GQA to compact GGUF");
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).expect("create output dir");
        }
        std::fs::copy(&cached, &out_path).expect("copy exported bundle");
        let mib = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0) as f64 / 1_048_576.0;
        println!(
            "Exported {} ({mib:.2} MiB, embd={quant_str})",
            out_path.display()
        );
        return;
    }

    let onnx_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("/Users/ivo/.cache/selfware-work/onnx-inspect/model_q4f16.onnx")
    });
    assert!(
        onnx_path.is_file(),
        "ONNX model not found at {}",
        onnx_path.display()
    );

    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_F16emb_F16KV",
        OnnxEmbeddingQuant::KeepOriginal,
        KvPrecision::F16,
    );
    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_F16emb_Q8KV",
        OnnxEmbeddingQuant::KeepOriginal,
        KvPrecision::Q8_0,
    );
    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_Q8emb_Q8KV",
        OnnxEmbeddingQuant::QuantizeQ8_0,
        KvPrecision::Q8_0,
    );
    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_Q4emb_Q8KV",
        OnnxEmbeddingQuant::QuantizeQ4_0,
        KvPrecision::Q8_0,
    );
    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_F16emb_GsqQ4KV",
        OnnxEmbeddingQuant::KeepOriginal,
        KvPrecision::GsqQ4_0,
    );
    run_eval_config(
        &onnx_path,
        "ONNX_q4f16_F16emb_RotatedQ4KV",
        OnnxEmbeddingQuant::KeepOriginal,
        KvPrecision::RotatedQ4_0,
    );
}
