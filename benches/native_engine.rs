//! Criterion & allocation-counting benchmarks for M3 (`F3`):
//! Native Gemma 3 / FunctionGemma Engine Optimization.
//!
//! Run BEFORE `src/engine/` edits with:
//! `cargo bench --bench native_engine -- --save-baseline before`
//! Run AFTER `src/engine/` edits with:
//! `cargo bench --bench native_engine -- --baseline before`

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use criterion::{criterion_group, criterion_main, Criterion};
use selfware::engine::{
    ComputeBackendKind, GgufModelFile, GgufTokenizer, KvPrecision, NativeCausalModel,
    NativeGemma3Engine, NativeGenOptions,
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

const CACHED_FUNCTIONGEMMA_PATH: &str =
    "/Users/ivo/Library/Application Support/selfware/boot/functiongemma-270m-it-UD-Q6_K_XL.gguf";

fn cached_gguf_path() -> PathBuf {
    let p = Path::new(CACHED_FUNCTIONGEMMA_PATH);
    assert!(
        p.is_file(),
        "Expected cached FunctionGemma 270M GGUF at {}",
        p.display()
    );
    p.to_path_buf()
}

fn load_engine_with_device(device_env: &str, max_context: usize) -> NativeGemma3Engine {
    let path = cached_gguf_path();
    let prev = std::env::var_os("SELFWARE_ENGINE_DEVICE");
    std::env::set_var("SELFWARE_ENGINE_DEVICE", device_env);
    let kv = if device_env == "cpu" {
        Some(KvPrecision::Q8_0)
    } else {
        Some(KvPrecision::F16)
    };
    let res = NativeGemma3Engine::load_with_kv(&path, max_context, kv);
    match prev {
        Some(v) => std::env::set_var("SELFWARE_ENGINE_DEVICE", v),
        None => std::env::remove_var("SELFWARE_ENGINE_DEVICE"),
    }
    res.expect("load NativeGemma3Engine")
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

        // 1. Metal Single-CB stochastic vs greedy 32-token decode
        let mut metal_eng = load_engine_with_device("auto", 4_096);
        assert_eq!(
            metal_eng.compute_backend(),
            ComputeBackendKind::AppleMetal,
            "expected AppleMetal on M2 Max"
        );
        assert!(
            metal_eng.uses_metal_single_cb(),
            "expected Metal Single-CB on 270M"
        );
        // Warmup run so one-time lazy buffers/caches are populated
        let _ = metal_eng
            .generate(DECODE_32_PROMPT, &opts_stochastic)
            .expect("metal warmup");

        let (m_stoch, m_cnt, m_bytes, m_dur) =
            measure_allocs(|| metal_eng.generate(DECODE_32_PROMPT, &opts_stochastic).expect("metal stoch"));
        let m_toks = m_stoch.token_ids.len().max(1);
        println!(
            "[native_engine_alloc] metal_single_cb_stochastic_32tok: tokens={} alloc_count={} alloc_bytes={} allocs_per_tok={:.2} bytes_per_tok={:.1} total_ms={:.2} decode_tps={:.2}",
            m_stoch.token_ids.len(),
            m_cnt,
            m_bytes,
            m_cnt as f64 / m_toks as f64,
            m_bytes as f64 / m_toks as f64,
            m_dur.as_secs_f64() * 1000.0,
            m_stoch.decode_tps,
        );

        let (m_greedy, mg_cnt, mg_bytes, mg_dur) =
            measure_allocs(|| metal_eng.generate(DECODE_32_PROMPT, &opts_greedy).expect("metal greedy"));
        let mg_toks = m_greedy.token_ids.len().max(1);
        println!(
            "[native_engine_alloc] metal_single_cb_greedy_32tok: tokens={} alloc_count={} alloc_bytes={} allocs_per_tok={:.2} bytes_per_tok={:.1} total_ms={:.2} decode_tps={:.2}",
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
        metal_eng.reset_kv();
        let (_, warm_reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut metal_eng,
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
                &mut metal_eng,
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
    assert!(engine.uses_metal_single_cb());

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

    let mut group = c.benchmark_group("gemma3_metal_decode_32tok");
    group.sample_size(15);
    group.measurement_time(Duration::from_secs(5));
    group.bench_function("stochastic_temp07_topk40_topp095", |b| {
        b.iter(|| {
            let res = engine
                .generate(black_box(DECODE_32_PROMPT), black_box(&opts_stochastic))
                .expect("metal stochastic decode");
            black_box(res.token_ids.len())
        });
    });
    group.bench_function("greedy_temp00", |b| {
        b.iter(|| {
            let res = engine
                .generate(black_box(DECODE_32_PROMPT), black_box(&opts_greedy))
                .expect("metal greedy decode");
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
