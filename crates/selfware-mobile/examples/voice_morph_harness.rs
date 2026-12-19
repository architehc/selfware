//! Live On-Device "Become Anything on Voice Command" Neural Verification Harness & Interactive REPL.
//!
//! Supports two modes strictly through the C99 FFI bridge (`sw_mobile_*`) and AES-256-GCM vault:
//!
//! 1. **Automated 3-Turn Verification Demo (default):**
//!    - Loads & SHA-256-verifies pinned on-device GGUF weights
//!      (`functiongemma-270m-it-UD-Q6_K_XL.gguf` + `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`).
//!    - Turn 1: Voice create ("Become a private migraine tracker with pain slider 1 to 10,
//!      trigger picker, and a 7-day trend chart") -> prints FunctionGemma route, live
//!      grammar-constrained LFM3 streaming tokens, tok/s, grammar mask stats, ASCII app
//!      outline, and v1 encrypted vault commit.
//!    - Turn 2: Logs a migraine record via `sw_mobile_dispatch_action`, prints live computed
//!      metrics & spoken TTS confirmation, verifies `data.enc` ciphertext on disk.
//!    - Turn 3: Voice edit ("Add a medication checklist and switch the theme to dark violet")
//!      -> morphs bundle, preserves encrypted records, tests atomic rollback when v2 exists,
//!      and prints the Sovereign Air-Gap Privacy Ledger (`cloud_bytes_sent: 0`).
//!
//! 2. **Interactive Live Voice-Morph REPL (`--interactive` / `-i`):**
//!    - Opens a persistent (or `--vault-dir <path>`) AES-256-GCM encrypted vault.
//!    - Accepts natural voice commands interactively, streams live LFM3 tokens, displays
//!      honest `[neural_live]` vs `[offline_deterministic]` badges, prefill/decode tok/s,
//!      repair count, grammar mask hits, ASCII Micro-App rendering, and spoken TTS replies.
//!    - Supports helper slash commands: `/apps`, `/use <app_id>`, `/act <action_id> [json]`,
//!      `/state`, `/rollback [version]`, `/privacy`, `/help`, `/quit`.

use std::env;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;

use serde_json::{json, Value};

use selfware_mobile::ffi::{
    sw_mobile_destroy, sw_mobile_dispatch_action, sw_mobile_free_string,
    sw_mobile_get_micro_app_json, sw_mobile_init, sw_mobile_list_micro_apps_json,
    sw_mobile_load_models, sw_mobile_privacy_ledger_json, sw_mobile_probe_device_json,
    sw_mobile_rollback_micro_app, sw_mobile_voice_command, SwMobileHandle,
};
use selfware_mobile::micro_app::{measure_ui_tree, MicroAppBundle, UiNode};

struct CliOptions {
    models_dir: PathBuf,
    vault_dir: Option<PathBuf>,
    interactive: bool,
    show_help: bool,
}

fn parse_cli_options() -> CliOptions {
    let args: Vec<String> = env::args().collect();
    let mut models_dir: Option<PathBuf> = None;
    let mut vault_dir: Option<PathBuf> = None;
    let mut interactive = false;
    let mut show_help = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--interactive" | "-i" => interactive = true,
            "--help" | "-h" => show_help = true,
            "--models-dir" => {
                if let Some(val) = args.get(i + 1) {
                    models_dir = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            "--vault-dir" => {
                if let Some(val) = args.get(i + 1) {
                    vault_dir = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            other => {
                if let Some(val) = other.strip_prefix("--models-dir=") {
                    models_dir = Some(PathBuf::from(val));
                } else if let Some(val) = other.strip_prefix("--vault-dir=") {
                    vault_dir = Some(PathBuf::from(val));
                }
            }
        }
        i += 1;
    }

    let resolved_models = models_dir.unwrap_or_else(default_models_dir);
    CliOptions {
        models_dir: resolved_models,
        vault_dir,
        interactive,
        show_help,
    }
}

fn default_models_dir() -> PathBuf {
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

fn default_repl_vault_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        if cfg!(target_os = "macos") {
            return PathBuf::from(home)
                .join("Library/Application Support/selfware/mobile-repl-vault");
        }
        return PathBuf::from(home).join(".local/share/selfware/mobile-repl-vault");
    }
    env::temp_dir().join("selfware_voice_morph_repl_vault")
}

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
    preview_limit: usize,
}

unsafe extern "C" fn on_stream_token(chunk: *const c_char, user_data: *mut c_void) {
    if chunk.is_null() || user_data.is_null() {
        return;
    }
    let st = &mut *user_data.cast::<StreamState>();
    if let Ok(s) = CStr::from_ptr(chunk).to_str() {
        st.chunks += 1;
        st.chars += s.chars().count();
        if st.printed_chars < st.preview_limit {
            let take: String = s
                .chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .take(st.preview_limit - st.printed_chars)
                .collect();
            print!("{take}");
            let _ = io::stdout().flush();
            st.printed_chars += take.chars().count();
            if st.printed_chars >= st.preview_limit {
                print!("...");
                let _ = io::stdout().flush();
            }
        }
    }
}

fn stream_preview_limit(default_limit: usize) -> usize {
    env::var("SELFWARE_STREAM_PREVIEW_LIMIT")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(default_limit)
}

fn print_usage() {
    println!("Usage: voice_morph_harness [OPTIONS]");
    println!("  --models-dir <PATH>   Directory containing SHA-256 verified GGUF weights");
    println!("  --vault-dir <PATH>    Persistent AES-256-GCM vault directory");
    println!("  -i, --interactive     Launch interactive Live Voice-Morph REPL");
    println!("  -h, --help            Show this usage message");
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

fn print_grammar_stats(handle: *mut SwMobileHandle) {
    let probe = take_c_json(unsafe { sw_mobile_probe_device_json(handle) });
    let gs = &probe["neural"]["last_grammar_stats"];
    if gs.is_object() {
        println!(
            "  [Grammar] steps={} masked={} enum_constrained={} top1_overrides={} fail_open={}",
            gs["total_steps"].as_u64().unwrap_or(0),
            gs["masked_steps"].as_u64().unwrap_or(0),
            gs["enum_constrained_steps"].as_u64().unwrap_or(0),
            gs["top1_overrides"].as_u64().unwrap_or(0),
            gs["fail_open_steps"].as_u64().unwrap_or(0),
        );
    }
}

fn print_privacy_ledger(ledger_resp: &Value) {
    println!(
        "  airgapped={} | cloud_bytes_sent={} | lan_bytes_sent={} | egress_blocks={} | on_device_voice_only={}",
        ledger_resp["airgapped"],
        ledger_resp["ledger"]["cloud_bytes_sent"],
        ledger_resp["ledger"]["lan_bytes_sent"],
        ledger_resp["ledger"]["egress_blocks"],
        ledger_resp["ledger"]["on_device_voice_only"],
    );
    if let Some(models) = ledger_resp["ledger"]["verified_models"].as_array() {
        println!("  verified_models ({}):", models.len());
        for m in models {
            println!(
                "    - {} [{}] ({:.1} MiB, kv={}, sha256_verified={})",
                m["model_id"].as_str().unwrap_or("?"),
                m["quant_format"].as_str().unwrap_or("?"),
                m["size_bytes"].as_u64().unwrap_or(0) as f64 / (1024.0 * 1024.0),
                m["kv_precision"].as_str().unwrap_or("?"),
                m["sha256_verified"]
            );
        }
    }
}

fn render_micro_app_ascii(
    bundle: &MicroAppBundle,
    rendered_state: &Value,
    snapshots: Option<&Value>,
) {
    let (node_count, depth) = measure_ui_tree(&bundle.ui_tree);
    let accent = bundle.accent_hex.as_deref().unwrap_or("default");
    let border = "─".repeat(72);
    println!("┌{border}┐");
    println!(
        "│ {} (id: {} | v{} | accent: {})",
        bundle.title, bundle.id, bundle.version, accent
    );
    println!("│ {}", bundle.description);
    println!("├{border}┤");
    println!("│ UI Tree ({node_count} nodes, depth {depth}):");
    render_ui_node_ascii(&bundle.ui_tree, "│   ", true, rendered_state);
    println!("├{border}┤");

    let metrics_str = match rendered_state["metrics"].as_object() {
        Some(map) if !map.is_empty() => map
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or(&v.to_string())))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "(none yet)".to_string(),
    };
    let counts_str = match rendered_state["record_counts"].as_object() {
        Some(map) if !map.is_empty() => map
            .iter()
            .map(|(k, v)| format!("{k}: {}", v.as_u64().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "(empty)".to_string(),
    };
    let actions_str = bundle
        .swl_workflow
        .actions
        .iter()
        .map(|a| a.id())
        .collect::<Vec<_>>()
        .join(", ");

    println!("│ Metrics     : {metrics_str}");
    println!("│ Collections : {counts_str}");
    println!("│ Actions     : {actions_str}");
    if let Some(snaps) = snapshots.and_then(Value::as_array) {
        let snap_list: Vec<String> = snaps
            .iter()
            .filter_map(Value::as_u64)
            .map(|v| format!("v{v}"))
            .collect();
        if !snap_list.is_empty() {
            println!("│ Snapshots   : {}", snap_list.join(", "));
        }
    }
    println!("└{border}┘");
}

fn render_ui_node_ascii(node: &UiNode, prefix: &str, is_last: bool, rendered_state: &Value) {
    let branch = if is_last { "└─" } else { "├─" };
    let child_prefix = format!("{prefix}{}", if is_last { "   " } else { "│  " });

    match node {
        UiNode::VStack { id, children, .. } => {
            println!("{prefix}{branch} VStack [{id}]");
            for (idx, child) in children.iter().enumerate() {
                render_ui_node_ascii(
                    child,
                    &child_prefix,
                    idx + 1 == children.len(),
                    rendered_state,
                );
            }
        }
        UiNode::HStack { id, children, .. } => {
            println!("{prefix}{branch} HStack [{id}]");
            for (idx, child) in children.iter().enumerate() {
                render_ui_node_ascii(
                    child,
                    &child_prefix,
                    idx + 1 == children.len(),
                    rendered_state,
                );
            }
        }
        UiNode::Grid {
            id,
            columns,
            min_item_width,
            spacing,
            children,
            ..
        } => {
            let cols_desc = columns
                .map(|c| format!("{}/{}/{}/{}", c.compact, c.flagship, c.foldable, c.tablet))
                .unwrap_or_else(|| "auto".to_string());
            let min_w = min_item_width
                .map(|w| format!(", min={w:.0}"))
                .unwrap_or_default();
            let gap = spacing.unwrap_or(12.0);
            println!("{prefix}{branch} Grid [{id}] (cols={cols_desc}{min_w}, gap={gap:.0})");
            for (idx, child) in children.iter().enumerate() {
                render_ui_node_ascii(
                    child,
                    &child_prefix,
                    idx + 1 == children.len(),
                    rendered_state,
                );
            }
        }
        UiNode::Card {
            id,
            title,
            children,
            ..
        } => {
            println!("{prefix}{branch} Card [{id}] \"{title}\"");
            for (idx, child) in children.iter().enumerate() {
                render_ui_node_ascii(
                    child,
                    &child_prefix,
                    idx + 1 == children.len(),
                    rendered_state,
                );
            }
        }
        UiNode::Text { id, content, .. } => {
            println!("{prefix}{branch} Text [{id}] \"{content}\"");
        }
        UiNode::Markdown { id, content } => {
            let preview: String = content.chars().take(48).collect();
            println!("{prefix}{branch} Markdown [{id}] \"{preview}\"");
        }
        UiNode::Metric {
            id,
            label,
            value_key,
            unit,
            ..
        } => {
            let val = rendered_state["metrics"][value_key].as_str().unwrap_or("—");
            let u = unit.as_deref().unwrap_or("");
            println!("{prefix}{branch} Metric [{id}] \"{label}\" = {val}{u}");
        }
        UiNode::LineChart {
            id,
            title,
            series_key,
            x_field,
            y_field,
            ..
        } => {
            println!(
                "{prefix}{branch} LineChart [{id}] \"{title}\" ({series_key}: {x_field} vs {y_field})"
            );
        }
        UiNode::BarChart {
            id,
            title,
            collection,
            x_field,
            y_field,
            ..
        } => {
            println!(
                "{prefix}{branch} BarChart [{id}] \"{title}\" ({collection}: {x_field} vs {y_field})"
            );
        }
        UiNode::List {
            id,
            title,
            collection_key,
            item_template,
        } => {
            let count = rendered_state["record_counts"][collection_key]
                .as_u64()
                .unwrap_or(0);
            println!(
                "{prefix}{branch} List [{id}] \"{}\" ({collection_key}: {count} item(s))",
                title.as_deref().unwrap_or("List")
            );
            render_ui_node_ascii(item_template, &child_prefix, true, rendered_state);
        }
        UiNode::Table {
            id,
            title,
            collection_key,
            columns,
        } => {
            let cols: Vec<&str> = columns.iter().map(|c| c.label.as_str()).collect();
            println!(
                "{prefix}{branch} Table [{id}] \"{}\" ({collection_key}: [{}])",
                title.as_deref().unwrap_or("Table"),
                cols.join(" | ")
            );
        }
        UiNode::Form {
            id,
            title,
            submit_action_id,
            children,
        } => {
            println!(
                "{prefix}{branch} Form [{id}] \"{}\" -> {submit_action_id}",
                title.as_deref().unwrap_or("Form")
            );
            for (idx, child) in children.iter().enumerate() {
                render_ui_node_ascii(
                    child,
                    &child_prefix,
                    idx + 1 == children.len(),
                    rendered_state,
                );
            }
        }
        UiNode::TextInput {
            id,
            field_key,
            label,
            ..
        } => {
            println!("{prefix}{branch} TextInput [{id}] \"{label}\" (field={field_key})");
        }
        UiNode::NumberInput {
            id,
            label,
            field,
            unit,
            ..
        } => {
            let u = unit.as_deref().unwrap_or("");
            println!("{prefix}{branch} NumberInput [{id}] \"{label}\" (field={field} {u})");
        }
        UiNode::Toggle {
            id,
            field_key,
            label,
            default_value,
        } => {
            println!(
                "{prefix}{branch} Toggle [{id}] \"{label}\" (field={field_key}, default={default_value})"
            );
        }
        UiNode::Button {
            id,
            label,
            action_id,
            ..
        } => {
            println!("{prefix}{branch} Button [{id}] [{label}] -> {action_id}");
        }
        UiNode::VoicePromptButton {
            id,
            label,
            action_id,
            ..
        } => {
            println!("{prefix}{branch} VoicePromptButton [{id}] [{label}] -> {action_id}");
        }
        UiNode::Timer {
            id,
            label,
            duration_seconds,
            ..
        } => {
            println!("{prefix}{branch} Timer [{id}] \"{label}\" ({duration_seconds}s)");
        }
        UiNode::Slider {
            id,
            label,
            field,
            min,
            max,
            value,
            unit,
            ..
        } => {
            let u = unit.as_deref().unwrap_or("");
            println!(
                "{prefix}{branch} Slider [{id}] \"{label}\" ({field}: {min}..{max}, val={value}{u})"
            );
        }
        UiNode::ProgressBar {
            id,
            label,
            value_key,
            goal,
            unit,
            ..
        } => {
            let current = rendered_state["metrics"][value_key]
                .as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let frac = (current / (*goal).max(1e-9)).clamp(0.0, 1.0);
            let filled = (frac * 10.0).round() as usize;
            let bar = format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled));
            let u = unit.as_deref().unwrap_or("");
            println!(
                "{prefix}{branch} ProgressBar [{id}] \"{label}\" [{bar}] {:.0}% ({current:.1}/{goal:.1}{u})",
                frac * 100.0
            );
        }
        UiNode::Checklist {
            id,
            title,
            collection,
            toggle_action_id,
            ..
        } => {
            let count = rendered_state["record_counts"][collection]
                .as_u64()
                .unwrap_or(0);
            println!(
                "{prefix}{branch} Checklist [{id}] \"{title}\" ({collection}: {count} item(s), toggle={toggle_action_id})"
            );
        }
        UiNode::SegmentedControl {
            id,
            label,
            field,
            options,
            ..
        } => {
            println!(
                "{prefix}{branch} SegmentedControl [{id}] \"{label}\" ({field}: [{}])",
                options.join(" | ")
            );
        }
        UiNode::DatePicker {
            id, label, field, ..
        } => {
            println!("{prefix}{branch} DatePicker [{id}] \"{label}\" (field={field})");
        }
        UiNode::SearchBar {
            id,
            placeholder,
            target_collection,
            ..
        } => {
            println!("{prefix}{branch} SearchBar [{id}] \"{placeholder}\" -> {target_collection}");
        }
        UiNode::SuggestionChips {
            id,
            source_key,
            max_chips,
            action_id,
            ..
        } => {
            println!(
                "{prefix}{branch} SuggestionChips [{id}] (key={source_key}, max={max_chips}, action={})",
                action_id.as_deref().unwrap_or("none")
            );
        }
        UiNode::KanbanBoard {
            id,
            title,
            collection,
            columns,
            ..
        } => {
            let count = rendered_state["record_counts"][collection]
                .as_u64()
                .unwrap_or(0);
            println!(
                "{prefix}{branch} KanbanBoard [{id}] \"{}\" ({collection}: {count} item(s), cols=[{}])",
                title.as_deref().unwrap_or("Kanban"),
                columns.join(" | ")
            );
        }
        UiNode::FlashcardDeck {
            id,
            title,
            collection,
            front_field,
            back_field,
            ..
        } => {
            let count = rendered_state["record_counts"][collection]
                .as_u64()
                .unwrap_or(0);
            println!(
                "{prefix}{branch} FlashcardDeck [{id}] \"{}\" ({collection}: {count} card(s), {front_field}/{back_field})",
                title.as_deref().unwrap_or("Flashcards")
            );
        }
        UiNode::TabGroup { id, tabs, .. } => {
            println!("{prefix}{branch} TabGroup [{id}] ({} tabs)", tabs.len());
            for (idx, tab) in tabs.iter().enumerate() {
                let last_tab = idx + 1 == tabs.len();
                let tbranch = if last_tab { "└─" } else { "├─" };
                let tprefix = format!("{child_prefix}{}", if last_tab { "   " } else { "│  " });
                println!("{child_prefix}{tbranch} Tab [{}] \"{}\"", tab.id, tab.title);
                render_ui_node_ascii(&tab.content, &tprefix, true, rendered_state);
            }
        }
    }
}

fn init_and_load_runtime(models_dir: &Path, vault_dir: &Path) -> (*mut SwMobileHandle, Value) {
    use rand::Rng;

    fs::create_dir_all(vault_dir).expect("create vault dir");
    let vault_c = CString::new(vault_dir.to_str().unwrap()).unwrap();
    let mut device_key = [0u8; 32];
    rand::rng().fill_bytes(&mut device_key);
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

    println!("\n[1] Loading & SHA-256-verifying pinned mobile GGUF weights...");
    let t_load = Instant::now();
    let models_c = CString::new(models_dir.to_str().unwrap()).unwrap();
    let loaded = take_c_json(unsafe { sw_mobile_load_models(handle, models_c.as_ptr()) });
    if loaded["ok"] == true {
        println!(
            "  Loaded in {:.2}s | residency={} | router_loaded={} ({}) | builder_avail={} ({}) | kv={}",
            t_load.elapsed().as_secs_f64(),
            loaded["report"]["residency_policy"].as_str().unwrap_or("?"),
            loaded["report"]["router_loaded"],
            loaded["report"]["router_backend"].as_str().unwrap_or("none"),
            loaded["report"]["builder_available"],
            loaded["report"]["builder_model_id"].as_str().unwrap_or("none"),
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
        if let Some(warnings) = loaded["report"]["warnings"].as_array() {
            for w in warnings {
                if let Some(ws) = w.as_str() {
                    println!("  Warning: {ws}");
                }
            }
        }
    } else {
        println!(
            "  Model load warning (falling back honestly to offline deterministic): {}",
            loaded["error"].as_str().unwrap_or("unknown error")
        );
    }

    (handle, loaded)
}

fn run_automated_demo(opts: &CliOptions) {
    let cleanup_vault = opts.vault_dir.is_none();
    let vault_dir = opts.vault_dir.clone().unwrap_or_else(|| {
        env::temp_dir().join(format!("selfware_voice_morph_{}", std::process::id()))
    });
    if cleanup_vault {
        let _ = fs::remove_dir_all(&vault_dir);
    }

    println!("=========================================================================");
    println!("Selfware Mobile — Live Pure-Rust On-Device Voice-Morph Harness (Phase 5a)");
    println!("=========================================================================");
    println!("Models dir : {}", opts.models_dir.display());
    println!("Vault dir  : {}", vault_dir.display());

    let (handle, loaded) = init_and_load_runtime(&opts.models_dir, &vault_dir);
    assert_eq!(loaded["ok"], true, "sw_mobile_load_models failed: {loaded}");

    // Turn 1 — Voice Create Micro-App.
    let turn1_prompt =
        "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart";
    println!("\n[2] Turn 1 Voice Command: \"{turn1_prompt}\"");
    print!("  Stream preview: ");
    let _ = io::stdout().flush();
    let mut stream1 = StreamState {
        chunks: 0,
        chars: 0,
        printed_chars: 0,
        preview_limit: stream_preview_limit(240),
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
    print_grammar_stats(handle);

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

    // Turn 2 — Log a private migraine record via reactive dispatch & inspect ciphertext.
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
            "pain_level": 7,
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

    // Turn 3 — Voice Edit Morph v1 -> v2 + Preserve Records + Atomic Rollback v2 -> v1.
    let turn3_prompt = "Add a medication checklist and switch the theme to dark violet";
    println!("\n[4] Turn 3 Voice Edit Morph: \"{turn3_prompt}\"");
    print!("  Stream preview: ");
    let _ = io::stdout().flush();
    let mut stream3 = StreamState {
        chunks: 0,
        chars: 0,
        printed_chars: 0,
        preview_limit: stream_preview_limit(240),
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
    print_grammar_stats(handle);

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

    if v2_fetched["bundle"]["version"].as_u64().unwrap_or(1) >= 2 {
        let rolled =
            take_c_json(unsafe { sw_mobile_rollback_micro_app(handle, v2_app_id_c.as_ptr(), 1) });
        assert_eq!(rolled["ok"], true, "Rollback failed: {rolled}");
        println!(
            "  Atomic Rollback OK : v2 -> v{} (records preserved: {})",
            rolled["restored_version"], rolled["rendered_state"]["record_counts"]
        );
    }

    // Print Sovereign Air-Gap Privacy Ledger.
    let ledger = take_c_json(unsafe { sw_mobile_privacy_ledger_json(handle) });
    println!("\n[5] Sovereign Air-Gap Privacy Ledger:");
    print_privacy_ledger(&ledger);

    unsafe {
        sw_mobile_destroy(handle);
    }
    if cleanup_vault {
        let _ = fs::remove_dir_all(&vault_dir);
    }
    println!("\nHarness complete.");
}

fn print_repl_help() {
    println!("Interactive Voice-Morph REPL Commands:");
    println!("  <natural voice text>          Speak/type any command (create, edit, log, export, rollback)");
    println!("  /apps                         List all encrypted Micro-Apps in this vault");
    println!("  /use <app_id>                 Switch active Micro-App and render its live state");
    println!(
        "  /act <action_id> [json]       Dispatch a local SWL action with optional JSON inputs"
    );
    println!(
        "  /state                        Render current active Micro-App UI tree & live metrics"
    );
    println!(
        "  /rollback [version]           Roll back active Micro-App to latest or specific snapshot"
    );
    println!("  /privacy                      Inspect Sovereign Air-Gap Privacy Ledger");
    println!("  /help                         Show this help text");
    println!("  /quit                         Exit the interactive REPL cleanly");
    println!("\nExample voice commands:");
    println!("  Become a fasting timer with 16-hour goal bar");
    println!("  Add dark emerald theme and water checklist");
    println!("  Log 16 hours fasting");
}

fn run_interactive_repl(opts: &CliOptions) {
    let vault_dir = opts
        .vault_dir
        .clone()
        .unwrap_or_else(default_repl_vault_dir);

    println!("=========================================================================");
    println!("Selfware Mobile — Interactive Live Voice-Morph REPL (Phase 5a)");
    println!("=========================================================================");
    println!("Models dir : {}", opts.models_dir.display());
    println!(
        "Vault dir  : {} (persistent AES-256-GCM)",
        vault_dir.display()
    );

    let (handle, _loaded) = init_and_load_runtime(&opts.models_dir, &vault_dir);

    // Auto-select first installed app if vault already has Micro-Apps.
    let mut active_app_id: Option<String> = None;
    let initial_apps = take_c_json(unsafe { sw_mobile_list_micro_apps_json(handle) });
    if let Some(apps) = initial_apps["apps"].as_array() {
        if !apps.is_empty() {
            println!(
                "\nRestored {} Micro-App(s) from encrypted vault:",
                apps.len()
            );
            for app in apps {
                println!(
                    "  - {} (v{}, \"{}\")",
                    app["id"].as_str().unwrap_or("?"),
                    app["version"],
                    app["title"].as_str().unwrap_or("?"),
                );
            }
            active_app_id = apps[0]["id"].as_str().map(str::to_string);
        }
    }

    println!("\nType any natural voice command, or `/help` for slash commands (`/quit` to exit).");

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();

    loop {
        let prompt_tag = active_app_id.as_deref().unwrap_or("no-app");
        print!("\nvoice[{prompt_tag}]> ");
        let _ = io::stdout().flush();

        line.clear();
        let bytes_read = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(err) => {
                eprintln!("Input error: {err}");
                break;
            }
        };
        if bytes_read == 0 {
            println!();
            break;
        }
        let input = line.trim();
        if input.is_empty() {
            continue;
        }

        if input.starts_with('/') {
            let mut parts = input.splitn(3, char::is_whitespace);
            let cmd = parts.next().unwrap_or("");
            let arg1 = parts.next().map(str::trim).filter(|s| !s.is_empty());
            let arg2 = parts.next().map(str::trim).filter(|s| !s.is_empty());

            match cmd {
                "/quit" | "/exit" => break,
                "/help" => print_repl_help(),
                "/privacy" => {
                    let ledger = take_c_json(unsafe { sw_mobile_privacy_ledger_json(handle) });
                    println!("[Privacy Ledger]");
                    print_privacy_ledger(&ledger);
                }
                "/apps" => {
                    let resp = take_c_json(unsafe { sw_mobile_list_micro_apps_json(handle) });
                    if resp["ok"] != true {
                        println!("Error: {}", resp["error"].as_str().unwrap_or("unknown"));
                        continue;
                    }
                    let apps = resp["apps"].as_array().cloned().unwrap_or_default();
                    if apps.is_empty() {
                        println!("No Micro-Apps installed yet. Type a voice prompt to create one!");
                    } else {
                        println!("Installed Micro-Apps ({}):", apps.len());
                        for app in apps {
                            let id = app["id"].as_str().unwrap_or("?");
                            let marker = if active_app_id.as_deref() == Some(id) {
                                "*"
                            } else {
                                " "
                            };
                            println!(
                                " {marker} {id} | v{} | \"{}\" | accent={} | snapshots={}",
                                app["version"],
                                app["title"].as_str().unwrap_or("?"),
                                app["accent_hex"].as_str().unwrap_or("default"),
                                app["snapshot_versions"],
                            );
                        }
                    }
                }
                "/use" => {
                    let Some(target) = arg1 else {
                        println!("Usage: /use <app_id>");
                        continue;
                    };
                    let Ok(id_c) = CString::new(target) else {
                        println!("Invalid app_id.");
                        continue;
                    };
                    let resp =
                        take_c_json(unsafe { sw_mobile_get_micro_app_json(handle, id_c.as_ptr()) });
                    if resp["ok"] != true {
                        println!("Error: {}", resp["error"].as_str().unwrap_or("unknown"));
                        continue;
                    }
                    active_app_id = Some(target.to_string());
                    if let Ok(bundle) =
                        serde_json::from_value::<MicroAppBundle>(resp["bundle"].clone())
                    {
                        render_micro_app_ascii(
                            &bundle,
                            &resp["rendered_state"],
                            Some(&resp["snapshot_versions"]),
                        );
                    }
                }
                "/state" => {
                    let Some(active) = active_app_id.as_deref() else {
                        println!("No active Micro-App. Create one or run `/use <app_id>`.");
                        continue;
                    };
                    let id_c = CString::new(active).unwrap();
                    let resp =
                        take_c_json(unsafe { sw_mobile_get_micro_app_json(handle, id_c.as_ptr()) });
                    if resp["ok"] != true {
                        println!("Error: {}", resp["error"].as_str().unwrap_or("unknown"));
                        continue;
                    }
                    if let Ok(bundle) =
                        serde_json::from_value::<MicroAppBundle>(resp["bundle"].clone())
                    {
                        render_micro_app_ascii(
                            &bundle,
                            &resp["rendered_state"],
                            Some(&resp["snapshot_versions"]),
                        );
                    }
                }
                "/rollback" => {
                    let Some(active) = active_app_id.as_deref() else {
                        println!("No active Micro-App to roll back.");
                        continue;
                    };
                    let target_ver: u64 = match arg1 {
                        Some(v) => match v.trim_start_matches('v').parse::<u64>() {
                            Ok(n) => n,
                            Err(_) => {
                                println!("Invalid version '{v}'. Usage: /rollback [version]");
                                continue;
                            }
                        },
                        None => 0,
                    };
                    let id_c = CString::new(active).unwrap();
                    let resp = take_c_json(unsafe {
                        sw_mobile_rollback_micro_app(handle, id_c.as_ptr(), target_ver)
                    });
                    if resp["ok"] != true {
                        println!(
                            "Rollback error: {}",
                            resp["error"].as_str().unwrap_or("unknown")
                        );
                        continue;
                    }
                    println!("Rolled back '{active}' to v{}.", resp["restored_version"]);
                    if let Ok(bundle) =
                        serde_json::from_value::<MicroAppBundle>(resp["bundle"].clone())
                    {
                        render_micro_app_ascii(
                            &bundle,
                            &resp["rendered_state"],
                            Some(&resp["snapshot_versions"]),
                        );
                    }
                }
                "/act" => {
                    let Some(active) = active_app_id.as_deref() else {
                        println!("No active Micro-App. Create one or run `/use <app_id>`.");
                        continue;
                    };
                    let Some(action_id) = arg1 else {
                        println!("Usage: /act <action_id> [json_inputs]");
                        continue;
                    };
                    let inputs: Value = match arg2 {
                        Some(raw_json) => match serde_json::from_str::<Value>(raw_json) {
                            Ok(v) if v.is_object() => v,
                            Ok(_) => {
                                println!("Action inputs must be a JSON object.");
                                continue;
                            }
                            Err(e) => {
                                println!("Invalid JSON inputs: {e}");
                                continue;
                            }
                        },
                        None => json!({}),
                    };
                    let payload = json!({
                        "action_id": action_id,
                        "inputs": inputs,
                    });
                    let id_c = CString::new(active).unwrap();
                    let payload_c = CString::new(payload.to_string()).unwrap();
                    let resp = take_c_json(unsafe {
                        sw_mobile_dispatch_action(handle, id_c.as_ptr(), payload_c.as_ptr())
                    });
                    if resp["ok"] != true {
                        println!(
                            "Action error: {}",
                            resp["error"].as_str().unwrap_or("unknown")
                        );
                        continue;
                    }
                    println!("  Metrics       : {}", resp["rendered_state"]["metrics"]);
                    println!(
                        "  Record Counts : {}",
                        resp["rendered_state"]["record_counts"]
                    );
                    if let Some(tts) = resp["spoken_reply"].as_str() {
                        println!("  TTS           : \"{tts}\"");
                    }
                    if let Some(exp) = resp["export_path"].as_str() {
                        println!("  Exported      : {exp}");
                    }
                }
                other => {
                    println!(
                        "Unknown slash command '{other}'. Type `/help` for available commands."
                    );
                }
            }
            continue;
        }

        // Natural voice command via live FunctionGemma + grammar-constrained LFM3-1.7B!
        let Ok(cmd_c) = CString::new(input) else {
            println!("Input contains embedded NUL byte.");
            continue;
        };
        let active_c_owned = active_app_id.as_deref().and_then(|s| CString::new(s).ok());
        let active_ptr = active_c_owned.as_ref().map_or(ptr::null(), |c| c.as_ptr());

        print!("  Stream: ");
        let _ = io::stdout().flush();
        let mut stream = StreamState {
            chunks: 0,
            chars: 0,
            printed_chars: 0,
            preview_limit: stream_preview_limit(320),
        };
        let t_start = Instant::now();
        let resp = take_c_json(unsafe {
            sw_mobile_voice_command(
                handle,
                cmd_c.as_ptr(),
                active_ptr,
                Some(on_stream_token),
                (&mut stream as *mut StreamState).cast::<c_void>(),
            )
        });
        println!(
            "\n  Completed in {:.2}s ({} chunks, {} chars)",
            t_start.elapsed().as_secs_f64(),
            stream.chunks,
            stream.chars
        );

        if resp["ok"] != true {
            println!(
                "  Error: {}",
                resp["error"].as_str().unwrap_or("unknown error")
            );
            continue;
        }

        let badge = if resp["inference_mode"].as_str() == Some("neural_live") {
            "[neural_live]"
        } else {
            "[offline_deterministic]"
        };
        println!(
            "  {badge} tool={} routed_by={}",
            resp["tool"].as_str().unwrap_or("?"),
            resp["command"]["routed_by"].as_str().unwrap_or("?"),
        );
        print_telemetry("Router", &resp["router_telemetry"]);
        if resp["builder_telemetry"].is_object() {
            print_telemetry("Builder", &resp["builder_telemetry"]);
            print_grammar_stats(handle);
        }

        if resp["bundle"].is_object() {
            if let Ok(bundle) = serde_json::from_value::<MicroAppBundle>(resp["bundle"].clone()) {
                let tts = format!(
                    "Morphed into {} version {} privately on device.",
                    bundle.title, bundle.version
                );
                active_app_id = Some(bundle.id.clone());
                render_micro_app_ascii(
                    &bundle,
                    &resp["rendered_state"],
                    resp.get("snapshot_versions"),
                );
                println!("  TTS: \"{tts}\"");
            }
        } else if resp["tool"].as_str() == Some("run_micro_app_action") {
            println!("  Metrics       : {}", resp["rendered_state"]["metrics"]);
            println!(
                "  Record Counts : {}",
                resp["rendered_state"]["record_counts"]
            );
            if let Some(tts) = resp["spoken_reply"].as_str() {
                println!("  TTS           : \"{tts}\"");
            } else {
                println!("  TTS           : \"Action completed privately on device.\"");
            }
        } else if resp["tool"].as_str() == Some("check_privacy_ledger") {
            print_privacy_ledger(&resp);
            println!(
                "  TTS: \"Air-gap active with {} cloud bytes sent.\"",
                resp["ledger"]["cloud_bytes_sent"]
            );
        } else {
            println!("  Result: {resp}");
        }
    }

    unsafe {
        sw_mobile_destroy(handle);
    }
    println!("Interactive Voice-Morph REPL closed.");
}

fn main() {
    let opts = parse_cli_options();
    if opts.show_help {
        print_usage();
        return;
    }
    if opts.interactive {
        run_interactive_repl(&opts);
    } else {
        run_automated_demo(&opts);
    }
}
