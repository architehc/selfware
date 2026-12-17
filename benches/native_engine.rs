//! Criterion & allocation-counting benchmarks for M3 (`F3`):
//! Native Gemma 3 / FunctionGemma Engine Optimization.
//!
//! Run BEFORE `src/engine/` edits with:
//! `cargo bench --bench native_engine -- --save-baseline before`
//! Run AFTER `src/engine/` edits with:
//! `cargo bench --bench native_engine -- --baseline before`

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use criterion::{criterion_group, criterion_main, Criterion};
use selfware::boot::model::{boot_dir, find_bundled_model, MODEL_FILE_NAME};
use selfware::engine::{
    probe_all_compute_backends, select_best_backend, ComputeBackendKind, ComputeDevicePreference,
    GgmlType, GgufModelFile, GgufTokenizer, KvPrecision, NativeCausalModel, NativeGemma3Engine,
    NativeGenOptions,
};

struct CountingAllocator;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAllocator = CountingAllocator;

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize, Duration) {
    let c0 = ALLOC_COUNT.load(Ordering::Relaxed);
    let b0 = ALLOC_BYTES.load(Ordering::Relaxed);
    let started = Instant::now();
    let out = f();
    let elapsed = started.elapsed();
    let c1 = ALLOC_COUNT.load(Ordering::Relaxed);
    let b1 = ALLOC_BYTES.load(Ordering::Relaxed);
    (out, c1.saturating_sub(c0), b1.saturating_sub(b0), elapsed)
}

struct BenchGgufFixture {
    path: PathBuf,
    _temp_guard: Option<tempfile::NamedTempFile>,
    is_synthetic: bool,
}

fn push_gguf_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u64).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn push_kv_u32(out: &mut Vec<u8>, key: &str, v: u32) {
    push_gguf_str(out, key);
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_kv_f32(out: &mut Vec<u8>, key: &str, v: f32) {
    push_gguf_str(out, key);
    out.extend_from_slice(&6u32.to_le_bytes());
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_kv_bool(out: &mut Vec<u8>, key: &str, v: bool) {
    push_gguf_str(out, key);
    out.extend_from_slice(&7u32.to_le_bytes());
    out.push(u8::from(v));
}

fn push_kv_str(out: &mut Vec<u8>, key: &str, v: &str) {
    push_gguf_str(out, key);
    out.extend_from_slice(&8u32.to_le_bytes());
    push_gguf_str(out, v);
}

fn push_kv_str_arr(out: &mut Vec<u8>, key: &str, vals: &[String]) {
    push_gguf_str(out, key);
    out.extend_from_slice(&9u32.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
    for s in vals {
        push_gguf_str(out, s);
    }
}

fn push_kv_i32_arr(out: &mut Vec<u8>, key: &str, vals: &[i32]) {
    push_gguf_str(out, key);
    out.extend_from_slice(&9u32.to_le_bytes());
    out.extend_from_slice(&5u32.to_le_bytes());
    out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_kv_f32_arr(out: &mut Vec<u8>, key: &str, vals: &[f32]) {
    push_gguf_str(out, key);
    out.extend_from_slice(&9u32.to_le_bytes());
    out.extend_from_slice(&6u32.to_le_bytes());
    out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn encode_f32_tensor(vals: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 4);
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_q8_0_tensor(rows: usize, cols: usize, seed: usize) -> Vec<u8> {
    assert_eq!(cols % 32, 0);
    // Exact IEEE-754 binary16 encoding for 1/128 = 0.0078125 (0x2000).
    const F16_SCALE_BITS: u16 = 0x2000;
    let blocks = rows * (cols / 32);
    let mut out = Vec::with_capacity(blocks * 34);
    for b in 0..blocks {
        out.extend_from_slice(&F16_SCALE_BITS.to_le_bytes());
        for j in 0..32usize {
            let v = (((b.wrapping_mul(31).wrapping_add(j).wrapping_add(seed)) % 15) as i8) - 7;
            out.push(v as u8);
        }
    }
    out
}

/// Build a valid, self-contained micro Gemma 3 GGUF in memory so `native_engine`
/// can compile and run cleanly on CI/headless hosts without cached model weights.
fn build_synthetic_bench_gemma3_gguf_bytes() -> Vec<u8> {
    const ALIGN: usize = 32;
    const TOKEN_TYPE_NORMAL: i32 = 1;
    const TOKEN_TYPE_CONTROL: i32 = 3;
    let n_layers = 2usize;
    let n_embd = 64usize;
    let n_ff = 128usize;
    let n_head = 2usize;
    let n_head_kv = 1usize;
    let head_dim = 32usize;

    let mut tokens = vec![
        "<pad>".to_string(),
        "<eos>".to_string(),
        "<bos>".to_string(),
        "<unk>".to_string(),
        "<start_function_call>".to_string(),
        "<end_function_call>".to_string(),
        "<escape>".to_string(),
        "<start_function_declaration>".to_string(),
        "<end_function_declaration>".to_string(),
        "<start_of_turn>".to_string(),
        "<end_of_turn>".to_string(),
    ];
    let mut token_types = vec![TOKEN_TYPE_CONTROL; tokens.len()];
    for extra in ["\n", "\t"] {
        tokens.push(extra.to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
    }
    for byte in 32u8..=126u8 {
        tokens.push((byte as char).to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
    }
    while tokens.len() < 128 {
        tokens.push(format!("extra_{}", tokens.len()));
        token_types.push(TOKEN_TYPE_NORMAL);
    }
    let vocab_size = tokens.len();
    let scores = vec![0.0f32; vocab_size];

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    push_kv_str(&mut kv_buf, "general.architecture", "gemma3");
    kv_count += 1;
    push_kv_str(&mut kv_buf, "general.name", "synthetic-bench-gemma3");
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.context_length", 8192);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
    kv_count += 1;
    push_kv_u32(
        &mut kv_buf,
        "gemma3.attention.head_count_kv",
        n_head_kv as u32,
    );
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
    kv_count += 1;
    push_kv_u32(
        &mut kv_buf,
        "gemma3.attention.value_length",
        head_dim as u32,
    );
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 512);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
    kv_count += 1;
    push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
    kv_count += 1;
    push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
    kv_count += 1;
    push_kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
    kv_count += 1;
    push_kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
    kv_count += 1;
    push_kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
    kv_count += 1;
    push_kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
    kv_count += 1;
    push_kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
    kv_count += 1;
    push_kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
    kv_count += 1;
    push_kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
    kv_count += 1;

    let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
    tensors.push((
        "token_embd.weight".to_string(),
        vec![n_embd as u64, vocab_size as u64],
        GgmlType::Q8_0,
        encode_q8_0_tensor(vocab_size, n_embd, 1),
    ));
    tensors.push((
        "output_norm.weight".to_string(),
        vec![n_embd as u64],
        GgmlType::F32,
        encode_f32_tensor(&vec![1.0f32; n_embd]),
    ));

    for l in 0..n_layers {
        let s = (l + 1) * 19;
        tensors.push((
            format!("blk.{l}.attn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![1.0f32; n_embd]),
        ));
        tensors.push((
            format!("blk.{l}.attn_q.weight"),
            vec![n_embd as u64, (n_head * head_dim) as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_head * head_dim, n_embd, s + 1),
        ));
        tensors.push((
            format!("blk.{l}.attn_k.weight"),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_head_kv * head_dim, n_embd, s + 2),
        ));
        tensors.push((
            format!("blk.{l}.attn_v.weight"),
            vec![n_embd as u64, (n_head_kv * head_dim) as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_head_kv * head_dim, n_embd, s + 3),
        ));
        tensors.push((
            format!("blk.{l}.attn_q_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![1.0f32; head_dim]),
        ));
        tensors.push((
            format!("blk.{l}.attn_k_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![1.0f32; head_dim]),
        ));
        tensors.push((
            format!("blk.{l}.attn_output.weight"),
            vec![(n_head * head_dim) as u64, n_embd as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_embd, n_head * head_dim, s + 4),
        ));
        tensors.push((
            format!("blk.{l}.post_attention_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![0.95f32; n_embd]),
        ));
        tensors.push((
            format!("blk.{l}.ffn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![1.0f32; n_embd]),
        ));
        tensors.push((
            format!("blk.{l}.ffn_gate.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_ff, n_embd, s + 5),
        ));
        tensors.push((
            format!("blk.{l}.ffn_up.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_ff, n_embd, s + 6),
        ));
        tensors.push((
            format!("blk.{l}.ffn_down.weight"),
            vec![n_ff as u64, n_embd as u64],
            GgmlType::Q8_0,
            encode_q8_0_tensor(n_embd, n_ff, s + 7),
        ));
        tensors.push((
            format!("blk.{l}.post_ffw_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32_tensor(&vec![0.95f32; n_embd]),
        ));
    }

    let mut offsets = Vec::with_capacity(tensors.len());
    let mut cursor = 0usize;
    for (_, _, _, data) in &tensors {
        let aligned = cursor.div_ceil(ALIGN) * ALIGN;
        offsets.push(aligned);
        cursor = aligned + data.len();
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    out.extend_from_slice(&kv_count.to_le_bytes());
    out.extend_from_slice(&kv_buf);
    for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
        push_gguf_str(&mut out, name);
        out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            out.extend_from_slice(&d.to_le_bytes());
        }
        out.extend_from_slice(&qtype.id().to_le_bytes());
        out.extend_from_slice(&(off as u64).to_le_bytes());
    }
    let data_start = out.len().div_ceil(ALIGN) * ALIGN;
    out.resize(data_start, 0);
    for ((_, _, _, data), &off) in tensors.iter().zip(offsets.iter()) {
        let target = data_start + off;
        if out.len() < target {
            out.resize(target, 0);
        }
        out.extend_from_slice(data);
    }
    out
}

fn create_synthetic_bench_fixture() -> BenchGgufFixture {
    let mut tmp = tempfile::NamedTempFile::new().expect("create temp synthetic GGUF");
    let bytes = build_synthetic_bench_gemma3_gguf_bytes();
    std::io::Write::write_all(&mut tmp, &bytes).expect("write synthetic GGUF");
    std::io::Write::flush(&mut tmp).expect("flush synthetic GGUF");
    let path = tmp.path().to_path_buf();
    BenchGgufFixture {
        path,
        _temp_guard: Some(tmp),
        is_synthetic: true,
    }
}

fn bench_gguf_fixture() -> &'static BenchGgufFixture {
    static FIXTURE: OnceLock<BenchGgufFixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        if let Some(env_val) = std::env::var_os("SELFWARE_BENCH_GGUF") {
            let trimmed_cow = env_val.to_string_lossy();
            let trimmed = trimmed_cow.trim();
            if trimmed.eq_ignore_ascii_case("synthetic") {
                return create_synthetic_bench_fixture();
            }
            if !trimmed.is_empty() {
                let p = PathBuf::from(&env_val);
                if p.is_file() {
                    return BenchGgufFixture {
                        path: p,
                        _temp_guard: None,
                        is_synthetic: false,
                    };
                }
            }
        }
        let shipped = boot_dir().join(MODEL_FILE_NAME);
        if shipped.is_file() {
            return BenchGgufFixture {
                path: shipped,
                _temp_guard: None,
                is_synthetic: false,
            };
        }
        if let Some(bundled) = find_bundled_model() {
            if bundled.is_file() {
                return BenchGgufFixture {
                    path: bundled,
                    _temp_guard: None,
                    is_synthetic: false,
                };
            }
        }
        create_synthetic_bench_fixture()
    })
}

fn cached_gguf_path() -> PathBuf {
    bench_gguf_fixture().path.clone()
}

fn load_engine_with_device(device_env: &str, max_context: usize) -> NativeGemma3Engine {
    let fixture = bench_gguf_fixture();
    let effective_ctx = if fixture.is_synthetic && max_context >= 4_096 {
        8_192
    } else {
        max_context
    };
    let prev_device = std::env::var_os("SELFWARE_ENGINE_DEVICE");
    std::env::set_var("SELFWARE_ENGINE_DEVICE", device_env);
    let kv = if device_env == "cpu" {
        Some(KvPrecision::Q8_0)
    } else {
        Some(KvPrecision::F16)
    };
    let res = NativeGemma3Engine::load_with_kv(&fixture.path, effective_ctx, kv);
    match prev_device {
        Some(v) => std::env::set_var("SELFWARE_ENGINE_DEVICE", v),
        None => std::env::remove_var("SELFWARE_ENGINE_DEVICE"),
    }
    res.expect("load NativeGemma3Engine")
}

fn decode_32tok_group_and_label(engine: &NativeGemma3Engine) -> (&'static str, &'static str) {
    match engine.compute_backend() {
        ComputeBackendKind::AppleMetal => {
            assert!(
                engine.uses_metal_single_cb(),
                "gemma3_metal_decode_32tok requires AppleMetal with Metal Single-CB active"
            );
            ("gemma3_metal_decode_32tok", "apple-metal")
        }
        ComputeBackendKind::NvidiaCuda => ("gemma3_cuda_decode_32tok", "nvidia-cuda"),
        ComputeBackendKind::AmdMlirHip => ("gemma3_amd_hip_decode_32tok", "amd-mlir-hip"),
        ComputeBackendKind::Vulkan => ("gemma3_vulkan_decode_32tok", "vulkan"),
        ComputeBackendKind::OpenCl => ("gemma3_opencl_decode_32tok", "opencl"),
        ComputeBackendKind::CpuSimd => ("gemma3_cpu_simd_decode_32tok", "cpu-simd"),
    }
}

/// ~4k-char FunctionGemma developer + tools prefix matching real `boot --bench` Axis 3 shape.
fn build_4k_developer_prefix() -> String {
    let mut s = String::from(
        "<bos><start_of_turn>developer\n\
         You are FunctionGemma, a concise local diagnostics and configuration assistant for Selfware.\n\
         When a user asks about hardware, environment, endpoints, model cards, or repair steps, \
         invoke the exact matching tool with grounded arguments and never fabricate configuration fields.\n\
         Available tools:\n",
    );
    let tools = [
        ("diagnose_hardware", "Inspect CPU ISA, Apple Metal / NVIDIA CUDA / AMD ROCm GPUs, RAM, and VRAM capacities."),
        ("diagnose_environment", "Check HTTP_PROXY, HTTPS_PROXY, NO_PROXY, SSL_CERT_FILE, PATH, and local socket connectivity."),
        ("diagnose_endpoint", "Probe local or remote OpenAI-compatible HTTP endpoints for 401/403/404/502/timeout failures."),
        ("recommend_model", "Rank verified recipe cards and KV quantization precisions for the measured host memory budget."),
        ("configure_recommended", "Write the recommended verified model configuration card after explicit user confirmation."),
        ("show_download_commands", "Display verified GGUF download commands and SHA-256 verification instructions."),
        ("explain_capabilities", "Summarize context lengths, throughput characteristics, and tool-calling capabilities across tiers."),
        ("repair_plan", "Generate an ordered diagnostic and remediation checklist for broken startup or proxy errors."),
    ];
    // Emit structured schema declarations to reach ~4,000 characters reliably.
    for (idx, (name, desc)) in tools.iter().chain(tools[..2].iter()).enumerate() {
        s.push_str(&format!(
            "<start_of_function_declaration>declaration:{name}_{idx}{{description:{desc},parameters:{{properties:{{target:{{description:Optional subsystem or endpoint URI to inspect,type:STRING}},verbose:{{description:Include measured hardware telemetry,type:BOOLEAN}}}},type:OBJECT}}}}<end_of_function_declaration>\n"
        ));
    }
    s.push_str("<end_of_turn>\n");
    assert!(
        s.len() >= 3_800 && s.len() <= 4_600,
        "expected ~4k char prefix, got {} bytes",
        s.len()
    );
    s
}

const TURN_64_CHAR_SUFFIX: &str =
    "<start_of_turn>user\nDiagnose my Apple M2 Max GPU, RAM, and local endpoint.<end_of_turn>\n<start_of_turn>model\n";

const DECODE_32_PROMPT: &str =
    "Explain in thorough technical detail how memory allocation, virtual memory paging, CPU L1/L2 caches, and SIMD vector instructions work together in modern systems:\n1.";

fn build_cpu_prefill_prompt() -> String {
    let mut p = String::from("<bos><start_of_turn>user\n");
    for i in 0..8 {
        p.push_str(&format!(
            "Step {i}: analyze local memory bandwidth, cache line alignment, rotary positional embeddings, and quantized key-value paging behavior across transformer layers. "
        ));
    }
    p.push_str("<end_of_turn>\n<start_of_turn>model\n");
    p
}

fn print_alloc_report_once() {
    static REPORTED: OnceLock<()> = OnceLock::new();
    REPORTED.get_or_init(|| {
        let opts_stochastic = NativeGenOptions {
            max_tokens: 32,
            temperature: 0.7,
            top_k: 40,
            top_p: 0.95,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let opts_greedy = NativeGenOptions {
            max_tokens: 32,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // 1. Auto-selected compute backend (Metal Single-CB / CUDA / HIP / CPU SIMD) stochastic vs greedy 32-token decode
        let fixture = bench_gguf_fixture();
        let mut auto_eng = load_engine_with_device("auto", 4_096);
        let reports = probe_all_compute_backends();
        let expected_auto = select_best_backend(ComputeDevicePreference::Auto, &reports)
            .unwrap_or(ComputeBackendKind::CpuSimd);
        let actual_auto = auto_eng.compute_backend();
        if fixture.is_synthetic {
            assert!(
                actual_auto == expected_auto || actual_auto == ComputeBackendKind::CpuSimd,
                "synthetic fixture auto backend {actual_auto:?} unexpected (probed {expected_auto:?})"
            );
            if actual_auto != expected_auto {
                eprintln!(
                    "[native_engine] synthetic fixture below production GPU op gate; running on {actual_auto:?} instead of {expected_auto:?}"
                );
            }
        } else {
            assert_eq!(
                actual_auto,
                expected_auto,
                "expected auto backend {expected_auto:?}"
            );
        }
        let (auto_group, auto_label) = decode_32tok_group_and_label(&auto_eng);

        // Warmup run so one-time lazy buffers/caches are populated
        let _ = auto_eng
            .generate(DECODE_32_PROMPT, &opts_stochastic)
            .expect("auto warmup");

        let (m_stoch, m_cnt, m_bytes, m_dur) =
            measure_allocs(|| auto_eng.generate(DECODE_32_PROMPT, &opts_stochastic).expect("auto stoch"));
        let m_toks = m_stoch.token_ids.len().max(1);
        println!(
            "[native_engine_alloc] {auto_group}_stochastic (backend={auto_label} synthetic={}): tokens={} alloc_count={} alloc_bytes={} allocs_per_tok={:.2} bytes_per_tok={:.1} total_ms={:.2} decode_tps={:.2}",
            fixture.is_synthetic,
            m_stoch.token_ids.len(),
            m_cnt,
            m_bytes,
            m_cnt as f64 / m_toks as f64,
            m_bytes as f64 / m_toks as f64,
            m_dur.as_secs_f64() * 1000.0,
            m_stoch.decode_tps,
        );

        let (m_greedy, mg_cnt, mg_bytes, mg_dur) =
            measure_allocs(|| auto_eng.generate(DECODE_32_PROMPT, &opts_greedy).expect("auto greedy"));
        let mg_toks = m_greedy.token_ids.len().max(1);
        println!(
            "[native_engine_alloc] {auto_group}_greedy (backend={auto_label} synthetic={}): tokens={} alloc_count={} alloc_bytes={} allocs_per_tok={:.2} bytes_per_tok={:.1} total_ms={:.2} decode_tps={:.2}",
            fixture.is_synthetic,
            m_greedy.token_ids.len(),
            mg_cnt,
            mg_bytes,
            mg_cnt as f64 / mg_toks as f64,
            mg_bytes as f64 / mg_toks as f64,
            mg_dur.as_secs_f64() * 1000.0,
            m_greedy.decode_tps,
        );

        // 2. Prefix-reuse multi-turn (~4k-char dev+tools prefix + 64-char user turn)
        let dev_prefix = build_4k_developer_prefix();
        let full_turn = format!("{dev_prefix}{TURN_64_CHAR_SUFFIX}");
        let mut nop = |_: &str| true;
        let opts_prefix_warm = NativeGenOptions {
            max_tokens: 0,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        let opts_prefix_turn = NativeGenOptions {
            max_tokens: 1,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        auto_eng.reset_kv();
        let (_, warm_reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut auto_eng,
            &dev_prefix,
            opts_prefix_warm.max_tokens,
            opts_prefix_warm.temperature,
            opts_prefix_warm.top_k,
            opts_prefix_warm.top_p,
            opts_prefix_warm.seed,
            &mut nop,
        )
        .expect("warm 4k dev prefix");
        let ((turn_res, reused_toks), p_cnt, p_bytes, p_dur) = measure_allocs(|| {
            NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut auto_eng,
                &full_turn,
                opts_prefix_turn.max_tokens,
                opts_prefix_turn.temperature,
                opts_prefix_turn.top_k,
                opts_prefix_turn.top_p,
                opts_prefix_turn.seed,
                &mut nop,
            )
            .expect("turn2 prefix reuse")
        });
        println!(
            "[native_engine_alloc] prefix_reuse_4k_plus_64char: warm_reused={} turn2_reused={} prompt_tokens={} alloc_count={} alloc_bytes={} total_ms={:.3} prefill_ms={:.3}",
            warm_reused,
            reused_toks,
            turn_res.prompt_tokens,
            p_cnt,
            p_bytes,
            p_dur.as_secs_f64() * 1000.0,
            turn_res.prefill_ms,
        );

        // 3. CPU SIMD stochastic 32-token decode
        let mut cpu_eng = load_engine_with_device("cpu", 2_048);
        assert_eq!(cpu_eng.compute_backend(), ComputeBackendKind::CpuSimd);
        let _ = cpu_eng
            .generate(DECODE_32_PROMPT, &opts_stochastic)
            .expect("cpu warmup");
        let (c_stoch, c_cnt, c_bytes, c_dur) =
            measure_allocs(|| cpu_eng.generate(DECODE_32_PROMPT, &opts_stochastic).expect("cpu stoch"));
        let c_toks = c_stoch.token_ids.len().max(1);
        println!(
            "[native_engine_alloc] cpu_simd_stochastic_32tok: tokens={} alloc_count={} alloc_bytes={} allocs_per_tok={:.2} bytes_per_tok={:.1} total_ms={:.2} decode_tps={:.2}",
            c_stoch.token_ids.len(),
            c_cnt,
            c_bytes,
            c_cnt as f64 / c_toks as f64,
            c_bytes as f64 / c_toks as f64,
            c_dur.as_secs_f64() * 1000.0,
            c_stoch.decode_tps,
        );
    });
}

fn bench_gemma3_metal_stochastic_decode(c: &mut Criterion) {
    print_alloc_report_once();
    let mut engine = load_engine_with_device("auto", 2_048);
    if std::env::var("SELFWARE_REQUIRE_METAL_BENCH").as_deref() == Ok("1") {
        assert_eq!(
            engine.compute_backend(),
            ComputeBackendKind::AppleMetal,
            "SELFWARE_REQUIRE_METAL_BENCH=1 requires AppleMetal backend (provide real GGUF weights meeting the production GPU op gate), got {:?}",
            engine.compute_backend()
        );
    }
    let (group_name, backend_label) = decode_32tok_group_and_label(&engine);
    if engine.compute_backend() != ComputeBackendKind::AppleMetal {
        eprintln!(
            "[native_engine] engine backend is {backend_label} (synthetic={}); recording Criterion group `{group_name}` instead of `gemma3_metal_decode_32tok`",
            bench_gguf_fixture().is_synthetic
        );
    }

    let opts_stochastic = NativeGenOptions {
        max_tokens: 32,
        temperature: 0.7,
        top_k: 40,
        top_p: 0.95,
        seed: 42,
        include_special_tokens: false,
        stop_token_ids: Vec::new(),
    };
    let opts_greedy = NativeGenOptions {
        max_tokens: 32,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };

    // Warmup
    let _ = engine.generate(DECODE_32_PROMPT, &opts_stochastic);

    let mut group = c.benchmark_group(group_name);
    group.sample_size(15);
    group.measurement_time(Duration::from_secs(5));
    group.bench_function("stochastic_temp07_topk40_topp095", |b| {
        b.iter(|| {
            let res = engine
                .generate(black_box(DECODE_32_PROMPT), black_box(&opts_stochastic))
                .unwrap_or_else(|e| panic!("{backend_label} stochastic decode failed: {e}"));
            black_box(res.token_ids.len())
        });
    });
    group.bench_function("greedy_temp00", |b| {
        b.iter(|| {
            let res = engine
                .generate(black_box(DECODE_32_PROMPT), black_box(&opts_greedy))
                .unwrap_or_else(|e| panic!("{backend_label} greedy decode failed: {e}"));
            black_box(res.token_ids.len())
        });
    });
    group.finish();
}

fn bench_gemma3_prefix_reuse_multiturn(c: &mut Criterion) {
    print_alloc_report_once();
    let mut engine = load_engine_with_device("auto", 4_096);
    let dev_prefix = build_4k_developer_prefix();
    let full_turn = format!("{dev_prefix}{TURN_64_CHAR_SUFFIX}");

    let opts_warm = NativeGenOptions {
        max_tokens: 0,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };
    let opts_turn = NativeGenOptions {
        max_tokens: 1,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };

    let mut group = c.benchmark_group("gemma3_prefix_reuse_4k");
    group.sample_size(15);
    group.measurement_time(Duration::from_secs(5));
    group.bench_function("reuse_4k_dev_plus_64char_turn", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            let mut nop = |_: &str| true;
            for _ in 0..iters {
                engine.reset_kv();
                engine
                    .generate_streaming_with_prefix_reuse(&dev_prefix, &opts_warm, &mut nop)
                    .expect("warm prefix");
                let started = Instant::now();
                let (res, reused) = engine
                    .generate_streaming_with_prefix_reuse(
                        black_box(&full_turn),
                        black_box(&opts_turn),
                        &mut nop,
                    )
                    .expect("reuse turn");
                total += started.elapsed();
                black_box((res.token_ids, reused));
            }
            total
        });
    });
    group.finish();
}

fn bench_gemma3_tokenizer_4k_encode(c: &mut Criterion) {
    print_alloc_report_once();
    let gguf = GgufModelFile::open(&cached_gguf_path()).expect("open gguf");
    let tokenizer: GgufTokenizer = gguf.load_tokenizer().expect("load tokenizer");
    let full_turn = format!("{}{}", build_4k_developer_prefix(), TURN_64_CHAR_SUFFIX);

    let mut group = c.benchmark_group("gemma3_tokenizer_4k");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(3));
    group.bench_function("cold_encode_4k_prompt", |b| {
        b.iter(|| {
            let ids = tokenizer.encode(black_box(&full_turn));
            black_box(ids.len())
        });
    });
    group.finish();
}

fn bench_gemma3_cpu_simd_prefill_decode(c: &mut Criterion) {
    print_alloc_report_once();
    let mut engine = load_engine_with_device("cpu", 2_048);
    assert_eq!(engine.compute_backend(), ComputeBackendKind::CpuSimd);
    let prompt = build_cpu_prefill_prompt();
    let opts = NativeGenOptions {
        max_tokens: 16,
        temperature: 0.7,
        top_k: 40,
        top_p: 0.95,
        seed: 42,
        include_special_tokens: false,
        stop_token_ids: Vec::new(),
    };
    let _ = engine.generate(&prompt, &opts);

    let mut group = c.benchmark_group("gemma3_cpu_simd");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(6));
    group.bench_function("prefill_200tok_decode_16tok_stochastic", |b| {
        b.iter(|| {
            let res = engine
                .generate(black_box(&prompt), black_box(&opts))
                .expect("cpu prefill+decode");
            black_box(res.token_ids.len())
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_gemma3_metal_stochastic_decode,
    bench_gemma3_prefix_reuse_multiturn,
    bench_gemma3_tokenizer_4k_encode,
    bench_gemma3_cpu_simd_prefill_decode,
);
criterion_main!(benches);
