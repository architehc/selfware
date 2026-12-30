use std::collections::HashSet;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use super::*;
use crate::boot::model::{BONSAI_27B_MODEL_ID, INKLING_2_MINI_MODEL_ID, LLAMA_SERVER_RUNTIMES};

#[test]
fn all_18_cohort_ggml_types_have_exact_geometry_and_unknown_fails_closed() {
    let cohort_types: &[(u32, &str, u64, u64)] = &[
        (0, "F32", 1, 4),
        (2, "Q4_0", 32, 18),
        (8, "Q8_0", 32, 34),
        (12, "Q4_K", 256, 144),
        (13, "Q5_K", 256, 176),
        (14, "Q6_K", 256, 210),
        (16, "IQ2_XXS", 256, 66),
        (17, "IQ2_XS", 256, 74),
        (18, "IQ3_XXS", 256, 98),
        (19, "IQ1_S", 256, 50),
        (20, "IQ4_NL", 32, 18),
        (21, "IQ3_S", 256, 110),
        (22, "IQ2_S", 256, 82),
        (23, "IQ4_XS", 256, 136),
        (29, "IQ1_M", 256, 56),
        (30, "BF16", 1, 2),
        (42, "Q2_0", 64, 18),
        (143, "PTQ1_0", 128, 28),
    ];
    for &(id, name, elems, bytes) in cohort_types {
        let ty = GgmlType::from_u32(id);
        assert_eq!(ty.id(), id);
        assert_eq!(ty.name(), name);
        assert_eq!(ty.block_geometry(), Some((elems, bytes)));
        assert_eq!(ty.tensor_bytes(0), Some(0));
        assert!(ty.bits_per_weight().unwrap() > 1.0);
    }
    assert!(GgmlType::Ptq1_0.is_prism_private());
    assert!(GgmlType::Pq2_0.is_prism_private());
    assert!(!GgmlType::Q2_0.is_prism_private());

    // Unknown tensor type ID MUST fail closed instead of silently reporting 0 bytes!
    let bad_spec = SyntheticGgufSpec {
        architecture: "llama".into(),
        name: "bad-quant".into(),
        u32_kvs: vec![("llama.block_count".into(), 1)],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        tensors: vec![(
            "blk.0.attn_q.weight".into(),
            vec![128, 128],
            GgmlType::Unknown(250),
        )],
    };
    let err = inspect_gguf_reader(&mut Cursor::new(encode_synthetic_gguf_v3(&bad_spec)))
        .expect_err("unknown ggml_type must fail closed");
    assert!(
        err.to_string()
            .contains("unsupported or unknown GGUF tensor type id 250"),
        "got: {err:#}"
    );
}

#[test]
fn gguf_zero_dims_saturating_loop_layers_and_nested_array_depth_guards() {
    // 1. n_dims == 0 tensor -> 0 elements, 0 bytes; u32::MAX loop_count saturates instead of panicking.
    let spec = SyntheticGgufSpec {
        architecture: "inkling2_loop".into(),
        name: "edge-guards".into(),
        u32_kvs: vec![
            ("inkling2_loop.block_count".into(), 24),
            ("inkling2_loop.loop.start".into(), 6),
            ("inkling2_loop.loop.end".into(), 18),
            ("inkling2_loop.loop.count".into(), u32::MAX),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        tensors: vec![("empty.weight".into(), vec![], GgmlType::F32)],
    };
    let pf = inspect_gguf_reader(&mut Cursor::new(encode_synthetic_gguf_v3(&spec))).unwrap();
    assert_eq!(pf.total_params, 0);
    assert_eq!(pf.total_tensor_bytes, 0);
    assert_eq!(pf.logical_layer_count(), u32::MAX);

    // 2. 5-level nested array in GGUF KV header must be rejected (> MAX_ARRAY_NESTING_DEPTH = 4).
    let mut nested = Vec::new();
    nested.extend_from_slice(b"GGUF");
    nested.extend_from_slice(&3u32.to_le_bytes());
    nested.extend_from_slice(&0u64.to_le_bytes()); // 0 tensors
    nested.extend_from_slice(&2u64.to_le_bytes()); // 2 KVs
                                                   // KV 0: general.architecture = "llama"
    nested.extend_from_slice(&20u64.to_le_bytes());
    nested.extend_from_slice(b"general.architecture");
    nested.extend_from_slice(&8u32.to_le_bytes());
    nested.extend_from_slice(&5u64.to_le_bytes());
    nested.extend_from_slice(b"llama");
    // KV 1: 6D nested array (outer KV type = 9, then each array level has elem_type + u64 len)
    nested.extend_from_slice(&4u64.to_le_bytes());
    nested.extend_from_slice(b"deep");
    nested.extend_from_slice(&9u32.to_le_bytes()); // KV value_type = ARRAY (depth 0)
    for _ in 0..6 {
        nested.extend_from_slice(&9u32.to_le_bytes()); // elem_type = ARRAY
        nested.extend_from_slice(&1u64.to_le_bytes()); // len = 1
    }
    let depth_err = inspect_gguf_reader(&mut Cursor::new(nested))
        .expect_err("5-level nested GGUF array must fail closed");
    assert!(
        depth_err.to_string().contains("nested array depth"),
        "got: {depth_err:#}"
    );
}

#[test]
fn synthetic_micro_gguf_bonsai_27b_preflight_and_under_8gb_budget() {
    // Mirrors live Ternary-Bonsai-2.5-27B-PTQ1_0.gguf geometry (5.582 GiB).
    let spec = SyntheticGgufSpec {
        architecture: "qwen35".into(),
        name: "Ternary-Bonsai-2.5-27B".into(),
        u32_kvs: vec![
            ("qwen35.block_count".into(), 64),
            ("qwen35.embedding_length".into(), 5120),
            ("qwen35.feed_forward_length".into(), 17408),
            ("qwen35.attention.head_count".into(), 24),
            ("qwen35.attention.head_count_kv".into(), 4),
            ("qwen35.attention.key_length".into(), 256),
            ("qwen35.attention.value_length".into(), 256),
            ("qwen35.context_length".into(), 262_144),
            ("qwen35.full_attention_interval".into(), 4),
            ("qwen35.ssm.conv_kernel".into(), 4),
            ("qwen35.ssm.state_size".into(), 128),
            ("qwen35.ssm.group_count".into(), 16),
            ("qwen35.ssm.time_step_rank".into(), 48),
            ("qwen35.ssm.inner_size".into(), 6144),
            ("prism.hadamard.version".into(), 1),
            ("prism.hadamard.block_size".into(), 1024),
        ],
        bool_kvs: vec![("prism.hadamard.gdn_v_grouped".into(), true)],
        u32_array_kvs: vec![("prism.hadamard.sign_widths".into(), vec![5120, 6144, 17408])],
        string_array_kvs: vec![(
            "prism.hadamard.inverse_weight_names".into(),
            vec!["token_embd.weight".into()],
        )],
        tensors: vec![
            (
                "token_embd.weight".into(),
                vec![5120, 248_320],
                GgmlType::Ptq1_0,
            ),
            (
                "blk.0.ffn_gate.weight".into(),
                vec![5120, 5_000_000],
                GgmlType::Ptq1_0,
            ),
            ("output_norm.weight".into(), vec![5120], GgmlType::F32),
        ],
    };

    let bytes = encode_synthetic_gguf_v3(&spec);
    assert!(bytes.len() < 4096, "synthetic micro-GGUF must stay tiny");

    let pf = inspect_gguf_reader(&mut Cursor::new(&bytes)).expect("parse Bonsai GGUF");
    assert_eq!(pf.architecture, "qwen35");
    assert!(pf.requires_prism_runtime());
    assert!(pf.uses_prism_hadamard());
    let hada = pf.hadamard.as_ref().unwrap();
    assert_eq!(hada.block_size, 1024);
    assert_eq!(hada.sign_widths, vec![5120, 6144, 17408]);
    assert!(hada.gdn_v_grouped);

    // Verify exact GDN state calculation: 48 linear layers * (3*(6144+4096) + 128*6144) * 4 B = 156,893,184 B (~149.62 MiB)
    let b16_np1 = pf.estimate_memory_budget(16_384, KvCacheDtype::F16, 1, true, 512);
    let b32_q8 = pf.estimate_memory_budget(32_768, KvCacheDtype::Q8_0, 1, true, 512);
    let b64_q4 = pf.estimate_memory_budget(65_536, KvCacheDtype::Q4_0, 1, true, 512);
    let b16_np4 = pf.estimate_memory_budget(16_384, KvCacheDtype::F16, 4, true, 512);

    assert!(
        !b16_np1.defaults_used,
        "complete header must not flag defaults_used"
    );
    // Full GPU offload includes token_embd_bytes in gpu_vram_bytes.
    assert_eq!(b16_np1.gpu_vram_bytes, b16_np1.total_bytes);
    assert_eq!(b16_np1.recurrent_state_bytes, 156_893_184);
    assert_eq!(
        b16_np4.recurrent_state_bytes,
        b16_np1.recurrent_state_bytes * 4,
        "-np 4 must multiply GDN state 4x"
    );
    assert!(b16_np1.fits_total_mib(8_192));
    assert!(b16_np1.fits_vram_mib(8_192));
    assert!(b32_q8.fits_total_mib(8_192));
    assert!(b64_q4.fits_total_mib(8_192));
}

#[test]
fn synthetic_micro_gguf_inkling2_loop_preflight_and_swa_savings() {
    let spec = SyntheticGgufSpec {
        architecture: "inkling2_loop".into(),
        name: "Inkling 2 Mini GSQ-RCO".into(),
        u32_kvs: vec![
            ("inkling2_loop.block_count".into(), 24),
            ("inkling2_loop.embedding_length".into(), 2304),
            ("inkling2_loop.attention.head_count".into(), 24),
            ("inkling2_loop.attention.head_count_kv".into(), 8),
            ("inkling2_loop.attention.key_length".into(), 128),
            ("inkling2_loop.attention.value_length".into(), 128),
            ("inkling2_loop.attention.sliding_window".into(), 1024),
            ("inkling2_loop.context_length".into(), 1_048_576),
            ("inkling2_loop.shortconv.l_cache".into(), 4),
            ("inkling2_loop.loop.start".into(), 6),
            ("inkling2_loop.loop.end".into(), 18),
            ("inkling2_loop.loop.count".into(), 3),
            ("inkling2_loop.expert_count".into(), 128),
            ("inkling2_loop.expert_used_count".into(), 8),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![],
        string_array_kvs: vec![],
        tensors: vec![
            (
                "token_embd.weight".into(),
                vec![2304, 201_024],
                GgmlType::Bf16,
            ),
            (
                "blk.0.ffn_down_exps.weight".into(),
                vec![1152, 2304, 128],
                GgmlType::Q2_0,
            ),
            (
                "blk.0.ffn_gate_up_exps.weight".into(),
                vec![2304, 2304, 128],
                GgmlType::Iq2S,
            ),
            (
                "blk.1.ffn_gate_up_exps.weight".into(),
                vec![256],
                GgmlType::Iq1S,
            ),
            (
                "blk.2.ffn_gate_up_exps.weight".into(),
                vec![256],
                GgmlType::Iq1M,
            ),
            (
                "blk.3.ffn_gate_up_exps.weight".into(),
                vec![256],
                GgmlType::Iq2Xxs,
            ),
            (
                "blk.4.ffn_gate_up_exps.weight".into(),
                vec![256],
                GgmlType::Iq2Xs,
            ),
            (
                "blk.5.ffn_gate_up_exps.weight".into(),
                vec![256],
                GgmlType::Iq3Xxs,
            ),
            (
                "blk.6.ffn_down_exps.weight".into(),
                vec![256],
                GgmlType::Iq4Nl,
            ),
            ("blk.7.attn_q.weight".into(), vec![256], GgmlType::Iq4Xs),
            ("blk.8.attn_k.weight".into(), vec![256], GgmlType::Q4K),
            ("blk.9.attn_v.weight".into(), vec![256], GgmlType::Q5K),
            ("blk.10.attn_out.weight".into(), vec![256], GgmlType::Q6K),
            ("blk.11.attn_q.weight".into(), vec![256], GgmlType::Q8_0),
            ("output_norm.weight".into(), vec![2304], GgmlType::F32),
        ],
    };

    let bytes = encode_synthetic_gguf_v3(&spec);
    let pf = inspect_gguf_reader(&mut Cursor::new(&bytes)).expect("parse Inkling2 GGUF");
    assert!(pf.is_inkling2_loop());
    assert!(!pf.requires_prism_runtime());
    assert_eq!(pf.logical_layer_count(), 48);
    assert_eq!(pf.quant_histogram.len(), 15);
    assert!(pf.quant_histogram.contains_key(&42)); // Q2_0
    assert_eq!(pf.token_embd_bytes, 926_318_592); // exact BF16 token_embd size

    // Omitted `feed_forward_length` triggers scratch heuristic -> `defaults_used == true`.
    let swa_full = pf.estimate_memory_budget(32_768, KvCacheDtype::F16, 1, true, 512);
    let swa_bounded = pf.estimate_memory_budget(32_768, KvCacheDtype::F16, 1, false, 512);
    assert!(swa_bounded.defaults_used);
    assert_eq!(swa_full.kv_cache_bytes, 6 * 1024 * 1024 * 1024);
    assert!(swa_bounded.kv_cache_bytes * 4 < swa_full.kv_cache_bytes);
    assert!(
        swa_bounded.gpu_vram_bytes >= pf.token_embd_bytes + pf.non_embd_bytes,
        "full GPU offload budget must include token_embd_bytes"
    );
}

#[test]
fn synthetic_micro_gguf_lfm3_24_layer_split_6_full_5_swa_13_shortconv() {
    use crate::engine::gguf_preflight::lfm3_hybrid_layer_split;

    assert_eq!(lfm3_hybrid_layer_split(0), (0, 0, 0));
    assert_eq!(lfm3_hybrid_layer_split(1), (1, 0, 0));
    assert_eq!(lfm3_hybrid_layer_split(24), (6, 5, 13));
    for total in [0u32, 1, 2, 3, 4, 5, 18, 24, 32, 48, 64, u32::MAX] {
        let (f, s, sc) = lfm3_hybrid_layer_split(total);
        assert_eq!(
            u64::from(f) + u64::from(s) + u64::from(sc),
            u64::from(total),
            "LFM3 layer split must partition {total} exactly"
        );
    }

    // 24-element per-layer head_count_kv array: 11 attention layers (head_count_kv=4) + 13 ShortConv (0).
    let mut kv_heads_24 = vec![0u32; 24];
    for idx in [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22] {
        kv_heads_24[idx] = 4;
    }
    let lfm3 = SyntheticGgufSpec {
        architecture: "lfm3".into(),
        name: "LFM3-1.7B-GSQ".into(),
        u32_kvs: vec![
            ("lfm3.block_count".into(), 24),
            ("lfm3.embedding_length".into(), 2048),
            ("lfm3.feed_forward_length".into(), 7680),
            ("lfm3.attention.head_count".into(), 16),
            ("lfm3.attention.key_length".into(), 128),
            ("lfm3.attention.sliding_window".into(), 256),
            ("lfm3.shortconv.l_cache".into(), 7),
            ("lfm3.context_length".into(), 262_144),
        ],
        bool_kvs: vec![],
        u32_array_kvs: vec![("lfm3.attention.head_count_kv".into(), kv_heads_24)],
        string_array_kvs: vec![],
        tensors: vec![
            (
                "token_embd.weight".into(),
                vec![2048, 128_000],
                GgmlType::Q5K,
            ),
            (
                "blk.2.attn_gate.weight".into(),
                vec![2048, 16],
                GgmlType::Bf16,
            ),
            (
                "blk.0.ffn_gate.weight".into(),
                vec![2048, 7680],
                GgmlType::Iq4Xs,
            ),
        ],
    };
    let pf = inspect_gguf_reader(&mut Cursor::new(encode_synthetic_gguf_v3(&lfm3))).unwrap();
    assert!(pf.is_lfm3());
    assert_eq!(pf.head_count_kv, 4);
    assert_eq!(pf.attn_layer_count, Some(11));
    assert_eq!(pf.shortconv_layer_count, Some(13));

    // At swa_full=true, all 11 attention layers (6 Full + 5 SWA) hold `ctx` tokens;
    // ShortConv state = 13 layers * (7 - 1) * 2048 * 4 bytes = 638,976 bytes.
    let b_full = pf.estimate_memory_budget(4096, KvCacheDtype::F16, 1, true, 128);
    assert!(!b_full.defaults_used);
    assert_eq!(b_full.recurrent_state_bytes, 13 * 6 * 2048 * 4);
    assert_eq!(b_full.kv_cache_bytes, 11 * 4096 * (4 * 256) * 2);

    // At swa_full=false with ctx=4096, w=256, ubatch=128 -> swa_cells = 512:
    // 6 Full * 4096 + 5 SWA * 512 = 24,576 + 2,560 = 27,136 cells * 1024 elems * 2 B.
    let b_bounded = pf.estimate_memory_budget(4096, KvCacheDtype::F16, 1, false, 128);
    assert_eq!(
        b_bounded.kv_cache_bytes,
        (6 * 4096 + 5 * 512) * (4 * 256) * 2
    );
}

#[test]
fn ieee754_f16_rne_ptq1_0_staged_layout_q2_0_and_q8_0_exact_fixtures() {
    // 1. IEEE-754 f32_to_f16 round-to-nearest-even ties (normal + subnormal).
    let half_ulp_at_one = 2.0f32.powi(-11);
    assert_eq!(
        f32_to_f16(1.0f32 + half_ulp_at_one),
        0x3c00,
        "even tie 1.0 + 0.5 ULP must round down to 0x3c00"
    );
    assert_eq!(
        f32_to_f16(f16_to_f32(0x3c01) + half_ulp_at_one),
        0x3c02,
        "odd tie 0x3c01 + 0.5 ULP must round up to even 0x3c02"
    );
    // Subnormal f16 ULP is 2^-24; half-ULP is 2^-25.
    let half_sub = 2.0f32.powi(-25);
    assert_eq!(
        f32_to_f16(half_sub),
        0x0000,
        "subnormal tie at q=0 rounds to even 0"
    );
    // Tiny sticky bit at bottom of f32 mantissa (`exp=102, frac=1`) strictly > 0.5 ULP -> rounds up to 0x0001!
    let above_half_sub = f32::from_bits(f32::to_bits(half_sub) | 1);
    assert_eq!(f32_to_f16(above_half_sub), 0x0001);
    assert_eq!(
        f32_to_f16(3.0 * half_sub),
        0x0002,
        "subnormal tie at q=1 rounds up to even 0x0002"
    );
    assert_eq!(
        f32_to_f16(5.0 * half_sub),
        0x0002,
        "subnormal tie at q=2 rounds down to even 0x0002"
    );

    // 2. Q2_0 explicit known-bytes fixture: `{ ggml_half d; uint8_t qs[16]; }`.
    let mut q2_vals = [-1i8; 64];
    q2_vals[0] = 2; // code 3 -> 0b11 in low 2 bits of qs[0] (`block[2]`)
    q2_vals[1] = 0; // code 1 -> 0b01 in bits 2..4 of qs[0] (`block[2] == 0x07`)
    let q2_blk = pack_q2_0_block(&q2_vals, 1.0);
    assert_eq!(
        &q2_blk[0..2],
        &[0x00, 0x3c],
        "Q2_0 block[0..2] must store little-endian f16 d=1.0 (0x3c00)"
    );
    assert_eq!(q2_blk[2], 0x07);
    let mut q2_deq = [0.0f32; 64];
    dequantize_q2_0_block(&q2_blk, &mut q2_deq);
    assert_eq!(q2_deq[0], 2.0);
    assert_eq!(q2_deq[1], 0.0);
    assert_eq!(q2_deq[2], -1.0);

    // 3. PTQ1_0 explicit staged digit-major element-order fixture:
    // Set +1 at indices 16 (stage 1: i=0, m=1), 88 (stage 2: i=0, m=1), 122 (stage 3: i=0, m=1); -1 everywhere else.
    let mut trits = [-1i8; 128];
    trits[16] = 1;
    trits[88] = 1;
    trits[122] = 1;
    let ptq_blk = pack_ptq1_0_block(&trits, 0.5);
    // Stage 1 byte 0: q = 2 * 3^3 = 54 -> ceil(54 * 256 / 243) = 57; bytes 1..16 = 0.
    assert_eq!(ptq_blk[0], 57);
    assert!(ptq_blk[1..16].iter().all(|&b| b == 0));
    // Stage 2 byte 16: q = 2 * 3^3 = 54 -> 57; bytes 17..24 = 0.
    assert_eq!(ptq_blk[16], 57);
    assert!(ptq_blk[17..24].iter().all(|&b| b == 0));
    // Stage 3 byte 24: q = 2 * 3^2 = 18 -> ceil(18 * 256 / 81) = 57; byte 25 = 0.
    assert_eq!(ptq_blk[24], 57);
    assert_eq!(ptq_blk[25], 0);

    let mut ptq_deq = [0.0f32; 128];
    dequantize_ptq1_0_block(&ptq_blk, &mut ptq_deq);
    for (idx, &val) in ptq_deq.iter().enumerate() {
        let expected = if matches!(idx, 16 | 88 | 122) {
            0.5
        } else {
            -0.5
        };
        assert!(
            (val - expected).abs() < 1e-6,
            "PTQ1_0 staged index {idx}: got {val}, expected {expected}"
        );
    }

    // 4. Q8_0 explicit reconstruction & expected dot product check + SIMD parity.
    let scalar = resolve_cpu_isa(Some("scalar"));
    let host = detect_cpu_isa();
    let mut src32 = [0.0f32; 32];
    for (i, v) in src32.iter_mut().enumerate() {
        *v = (i as f32 - 16.0) * 0.25;
    }
    let expected_exact_dot: f32 = src32.iter().map(|v| v * v).sum(); // 170.5
    let q8_blk = quantize_q8_0_block(&src32);
    let mut q8_deq = [0.0f32; 32];
    dequantize_q8_0_block(&q8_blk, &mut q8_deq);
    let max_recon_err = src32
        .iter()
        .zip(q8_deq.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_recon_err < 0.02,
        "Q8_0 max reconstruction error too large: {max_recon_err}"
    );
    let q8_s = vec_dot_q8_0_f32(&q8_blk, &src32, scalar).unwrap();
    let q8_h = vec_dot_q8_0_f32(&q8_blk, &src32, host).unwrap();
    assert!((q8_s - expected_exact_dot).abs() < 0.5);
    assert!((q8_s - q8_h).abs() < 1e-3);
}

#[test]
#[should_panic(expected = "dot_f32_slice length mismatch")]
fn dot_f32_slice_panics_on_mismatched_slice_lengths() {
    let _ = dot_f32_slice(&[1.0, 2.0, 3.0], &[1.0, 2.0], CpuIsa::Scalar);
}

#[test]
fn prism_hadamard_fwht_handles_bonsai_27b_widths_and_rotated_kv_q4() {
    for width in [5120usize, 6144, 17408] {
        let orig: Vec<f32> = (0..width)
            .map(|i| ((i % 29) as f32 - 14.0) * 0.05)
            .collect();
        let signs: Vec<i32> = (0..width)
            .map(|i| if i % 2 == 0 { 1 } else { -1 })
            .collect();
        let mut x = orig.clone();
        apply_prism_hadamard_activation(&mut x, 1024, &signs).expect("forward Hadamard");
        fwht_normalized_inplace(&mut x, 1024).expect("inverse FWHT");
        for (v, &s) in x.iter_mut().zip(signs.iter()) {
            if s < 0 {
                *v = -*v;
            }
        }
        let max_err = orig
            .iter()
            .zip(x.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err < 1e-4);
    }

    let src: Vec<f32> = (0..6144).map(|i| i as f32).collect();
    let grouped = permute_gdn_v_tiled_to_grouped(&src, 16, 48, 128).unwrap();
    assert_eq!(grouped.len(), 6144);
    // Tiled [r=1, g=0] (src_head = 16) -> Grouped [g=0, r=1] (dst_head = 1).
    assert_eq!(grouped[128], src[16 * 128]);
    // Tiled [r=0, g=1] (src_head = 1) -> Grouped [g=1, r=0] (dst_head = 3).
    assert_eq!(grouped[3 * 128], src[128]);

    let mut kv: Vec<f32> = (0..256).map(|i| ((i % 17) as f32 - 8.0) * 0.1).collect();
    kv[7] = 12.0;
    let packed = quantize_kv_rotated_q4_0(&kv, 256).unwrap();
    assert_eq!(packed.len(), (256 / 32) * 18);
    let recovered = dequantize_kv_rotated_q4_0(&packed, 256).unwrap();
    let mse: f32 = kv
        .iter()
        .zip(recovered.iter())
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        / kv.len() as f32;
    assert!(mse < 0.05, "FWHT-rotated Q4_0 KV MSE too high: {mse}");
}

#[test]
fn moe_residency_planner_promotes_hot_experts_within_vram_budget() {
    let expert_bytes = 1024 * 1024;
    let mut planner =
        MoeResidencyPlanner::new(4, 8, expert_bytes, 8 * expert_bytes, 8 * expert_bytes);
    let init = planner.telemetry();
    assert_eq!(init.vram_experts, 8);
    assert_eq!(init.ram_experts, 8);
    assert_eq!(init.nvme_experts, 16);

    let hot_nvme = ExpertKey {
        layer: 3,
        expert: 7,
    };
    let hot_ram = ExpertKey {
        layer: 1,
        expert: 2,
    };
    for _ in 0..8 {
        let _ = planner.record_activations(&[hot_nvme, hot_ram], 2);
    }

    assert_eq!(planner.tier_of(hot_nvme), Some(ResidencyTier::GpuVram));
    assert_eq!(planner.tier_of(hot_ram), Some(ResidencyTier::GpuVram));
    let after = planner.telemetry();
    assert!(after.vram_used_bytes <= after.vram_budget_bytes);
    assert!(after.ram_used_bytes <= after.ram_budget_bytes);
    assert!(after.gpu_hit_rate > 0.5);
}

#[test]
fn hardware_probe_cgroup_vulkan_m5_kfd_and_10_profile_simulation_matrix() {
    // 1. Cgroup clamping & `available_memory() == 0` guard (`AGENTS.md` Rule 4).
    let gib = 1024 * 1024 * 1024u64;
    // available == 0, used == 6 GiB on 16 GiB host -> 10 GiB free, measured=true (never 16 GiB!)
    assert_eq!(
        clamp_memory_to_cgroup(16 * gib, 0, 6 * gib, 0, 0, 0),
        (16_384, 10_240, true)
    );
    // available == 0, used == 0 -> free unmeasured (`0`, `false`), NEVER 100% free!
    assert_eq!(
        clamp_memory_to_cgroup(16 * gib, 0, 0, 0, 0, 0),
        (16_384, 0, false)
    );
    // 2 GiB Docker container on 64 GiB host -> clamped to 2048 total / 1536 free!
    assert_eq!(
        clamp_memory_to_cgroup(64 * gib, 50 * gib, 14 * gib, 2 * gib, 3 * gib / 2, gib / 2),
        (2_048, 1_536, true)
    );

    // 2. Vulkan software rasterizer exclusion + Apple M5 macOS 26.2..=26.4 quirk check.
    assert!(!has_hardware_vulkan_icd_files(&[
        "lvp_icd.x86_64.json",
        "mesa_llvmpipe.json"
    ]));
    assert!(has_hardware_vulkan_icd_files(&[
        "lvp_icd.x86_64.json",
        "radeon_icd.x86_64.json"
    ]));
    assert!(is_m5_metal_quirk_target(
        "macos",
        "aarch64",
        "Apple M5 Max",
        Some("26.3.1")
    ));
    assert!(!is_m5_metal_quirk_target(
        "macos",
        "aarch64",
        "Apple M5 Max",
        Some("26.1")
    ));
    assert!(!is_m5_metal_quirk_target(
        "macos",
        "aarch64",
        "Apple M5 Max",
        Some("26.5")
    ));
    assert!(!is_m5_metal_quirk_target(
        "macos",
        "aarch64",
        "Apple M50",
        Some("26.3")
    ));
    assert!(!is_m5_metal_quirk_target(
        "macos",
        "aarch64",
        "Intel Core m5-6Y54",
        Some("26.3")
    ));

    // 3. AMD KFD parser: unmeasured vs measured `mem_info_vram_used`, and 512 MiB iGPU exclusion.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("name"), "AMD Radeon RX 9070 XT\n").unwrap();
    let bank0 = tmp.path().join("mem_banks").join("0");
    std::fs::create_dir_all(&bank0).unwrap();
    std::fs::write(
        bank0.join("properties"),
        "heap_type 1\nsize_in_bytes 17179869184\n",
    )
    .unwrap();
    let kfd_props = "simd_count 128\ngfx_target_version 120001\n";
    let amd_unmeasured = parse_amd_kfd_node(kfd_props, tmp.path()).expect("parse AMD KFD node");
    assert_eq!(amd_unmeasured.vram_total_mb, 16_384);
    assert!(!amd_unmeasured.vram_free_measured);
    assert_eq!(amd_unmeasured.vram_free_mb, 0);
    assert_eq!(
        amd_unmeasured.usable_discrete_vram_mb(),
        0,
        "unmeasured discrete VRAM must report 0 usable MiB (never 90% of total)"
    );

    // Even a 16 GiB card with unmeasured free VRAM + 8 GiB host RAM must NOT recommend Inkling/Bonsai!
    let hw_amd_unmeasured = HardwareProfile {
        os: "linux".into(),
        arch: "x86_64".into(),
        cpu_brand: "AMD Ryzen 7".into(),
        cpu_cores: 8,
        cpu_isa: CpuIsa::X86Avx2Fma,
        ram_total_mb: 16_384,
        ram_available_mb: 8_192,
        ram_available_measured: true,
        gpus: vec![GpuDevice {
            vram_free_mb: 15_000,
            vram_free_measured: false,
            ..amd_unmeasured.clone()
        }],
        cuda_driver_version: None,
        vulkan_available: true,
        metal_tensor_disable_quirk: false,
        metal_working_set_mb: None,
        disk_available_mb: Some(102_400),
        simulated: true,
        probed_in_process: false,
    };
    assert_eq!(hw_amd_unmeasured.usable_discrete_vram_mb(), 0);
    assert!(!hw_amd_unmeasured.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 32_768));
    assert!(!hw_amd_unmeasured.can_fit_cohort_model(BONSAI_27B_MODEL_ID, 32_768));
    assert_eq!(
        hw_amd_unmeasured.recommended_cohort_model_id(),
        "lfm3-1.7b-gsq-1gb"
    );

    std::fs::write(
        tmp.path().join("mem_info_vram_used"),
        format!("{}\n", 2 * gib),
    )
    .unwrap();
    let amd_measured = parse_amd_kfd_node(kfd_props, tmp.path()).unwrap();
    assert!(amd_measured.vram_free_measured);
    assert_eq!(amd_measured.vram_free_mb, 14_336);

    // Ryzen 512 MiB iGPU carveout (`gfx1036`, `vram_total_mb < 2_048`) must NOT select AmdRocmHip,
    // and 0-FB discrete node falls back to `ram_available_mb` in `effective_accelerator_memory_mb()`.
    let hw_ryzen_igpu = HardwareProfile {
        os: "linux".into(),
        arch: "x86_64".into(),
        cpu_brand: "AMD Ryzen 9 7950X".into(),
        cpu_cores: 16,
        cpu_isa: CpuIsa::X86Avx512Vnni,
        ram_total_mb: 32_768,
        ram_available_mb: 24_000,
        ram_available_measured: true,
        gpus: vec![GpuDevice {
            vendor: GpuVendor::Amd,
            name: "AMD Radeon Graphics (gfx1036)".into(),
            vram_total_mb: 512,
            vram_free_mb: 480,
            vram_free_measured: true,
            unified_memory: false,
            arch_tag: Some("gfx1036".into()),
        }],
        cuda_driver_version: None,
        vulkan_available: true,
        metal_tensor_disable_quirk: false,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
        probed_in_process: false,
    };
    assert_eq!(
        hw_ryzen_igpu.preferred_backend(),
        AcceleratorBackend::CpuX86Avx512
    );
    assert_eq!(hw_ryzen_igpu.effective_accelerator_memory_mb(), 24_000);

    // 4. Occupied 12 GiB CUDA card (`vram_free_mb = 7_900` because 4.3 GiB is busy) must NOT
    // recommend Inkling-2-Mini (requires 10,900 MiB free); it safely steps down to Bonsai-27B!
    let hw_12gb_busy = HardwareProfile {
        os: "linux".into(),
        arch: "x86_64".into(),
        cpu_brand: "Ryzen 5".into(),
        cpu_cores: 12,
        cpu_isa: CpuIsa::X86Avx2Fma,
        ram_total_mb: 16_384,
        ram_available_mb: 7_168,
        ram_available_measured: true,
        gpus: vec![GpuDevice {
            vendor: GpuVendor::Nvidia,
            name: "RTX 3060".into(),
            vram_total_mb: 12_288,
            vram_free_mb: 7_900,
            vram_free_measured: true,
            unified_memory: false,
            arch_tag: Some("sm_86".into()),
        }],
        cuda_driver_version: None,
        vulkan_available: true,
        metal_tensor_disable_quirk: false,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
        probed_in_process: false,
    };
    assert_eq!(
        hw_12gb_busy.recommended_cohort_model_id(),
        BONSAI_27B_MODEL_ID
    );

    let mut hw_12gb_free = hw_12gb_busy.clone();
    hw_12gb_free.gpus[0].vram_free_mb = 11_400;
    assert_eq!(
        hw_12gb_free.recommended_cohort_model_id(),
        INKLING_2_MINI_MODEL_ID
    );
    assert!(hw_12gb_free.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 32_768));

    // 5. Full 10-profile deterministic JSON simulation matrix — verify zero contradictions!
    let matrix: &[(&str, &str, AcceleratorBackend)] = &[
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"KVM","cpu_cores":1,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":380,"ram_available_measured":true,"disk_available_mb":10240,"gpus":[]}"#,
            "openrouter-free",
            AcceleratorBackend::CpuX86Avx2,
        ),
        (
            r#"{"os":"linux","arch":"aarch64","cpu_brand":"Neoverse-N1","cpu_cores":2,"cpu_isa":"Arm64Neon","ram_total_mb":2048,"ram_available_mb":1700,"ram_available_measured":true,"disk_available_mb":20480,"gpus":[]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::CpuArm64Neon,
        ),
        (
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Core i5","cpu_cores":6,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10500,"ram_available_measured":true,"disk_available_mb":102400,"gpus":[{"vendor":"Nvidia","name":"RTX 3050","vram_total_mb":6144,"vram_free_mb":5600,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"}],"vulkan_available":true}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M1","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":8192,"ram_available_mb":5400,"ram_available_measured":true,"disk_available_mb":65536,"gpus":[{"vendor":"Apple","name":"Apple M1","vram_total_mb":8192,"vram_free_mb":5400,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m1"}]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::AppleMetal,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 5 5600X","cpu_cores":12,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":7168,"ram_available_measured":true,"disk_available_mb":102400,"gpus":[{"vendor":"Nvidia","name":"RTX 3060","vram_total_mb":12288,"vram_free_mb":11400,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"}],"vulkan_available":true}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"ThinkPad i7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10500,"ram_available_measured":true,"disk_available_mb":102400,"gpus":[]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::CpuX86Avx2,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":32768,"ram_available_mb":24000,"ram_available_measured":true,"disk_available_mb":204800,"gpus":[{"vendor":"Amd","name":"RX 9070 XT","vram_total_mb":16384,"vram_free_mb":15600,"vram_free_measured":true,"unified_memory":false,"arch_tag":"gfx1201"}],"vulkan_available":true}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::AmdRocmHip,
        ),
        (
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":98304,"ram_available_mb":76000,"ram_available_measured":true,"disk_available_mb":512000,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":98304,"vram_free_mb":73728,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::AppleMetal,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":32,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":512000,"gpus":[{"vendor":"Nvidia","name":"RTX 3090 #0","vram_total_mb":24576,"vram_free_mb":23500,"vram_free_measured":true,"unified_memory":false},{"vendor":"Nvidia","name":"RTX 3090 #1","vram_total_mb":24576,"vram_free_mb":23500,"vram_free_measured":true,"unified_memory":false}]}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen AI Max+ 395","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":131072,"ram_available_mb":110000,"ram_available_measured":true,"disk_available_mb":512000,"gpus":[{"vendor":"Amd","name":"Radeon 8060S","vram_total_mb":98304,"vram_free_mb":96000,"vram_free_measured":true,"unified_memory":true,"arch_tag":"gfx1151"}]}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::AmdRocmHip,
        ),
    ];

    for (raw_json, exp_model, exp_backend) in matrix {
        let sim = HardwareProfile::from_json_str(raw_json).expect("valid simulated JSON");
        assert!(sim.simulated);
        assert!(sim.summary_line().contains("[SIMULATED_HARDWARE]"));
        assert_eq!(sim.preferred_backend(), *exp_backend);
        assert_eq!(sim.recommended_cohort_model_id(), *exp_model);
        if *exp_model != "openrouter-free" {
            let ctx = crate::boot::model::resolve_boot_model_context(Some(exp_model), None);
            assert!(
                sim.can_fit_cohort_model(exp_model, ctx),
                "recommended model {exp_model} contradicted can_fit_cohort_model on {raw_json}"
            );
        } else {
            assert!(!sim.can_fit_cohort_model("boot-assistant", 8192));
        }
    }
}

#[test]
fn execution_plans_vulkan_guard_strata_v02_args_and_ipc_wire_format() {
    let hw_m5 = HardwareProfile {
        os: "macos".into(),
        arch: "aarch64".into(),
        cpu_brand: "Apple M5 Max".into(),
        cpu_cores: 16,
        cpu_isa: CpuIsa::Arm64NeonI8mm,
        ram_total_mb: 65_536,
        ram_available_mb: 48_000,
        ram_available_measured: true,
        gpus: vec![GpuDevice {
            vendor: GpuVendor::Apple,
            name: "Apple M5 Max".into(),
            vram_total_mb: 65_536,
            vram_free_mb: 48_000,
            vram_free_measured: true,
            unified_memory: true,
            arch_tag: Some("apple-m5-max".into()),
        }],
        cuda_driver_version: None,
        vulkan_available: false,
        metal_tensor_disable_quirk: true,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
        probed_in_process: false,
    };

    // 1. Bonsai on M5 macOS auto-sets PrismML runtime + -np 1 --min-p 0 + Metal quirk.
    let bonsai_plan = plan_cohort_execution(
        BONSAI_27B_MODEL_ID,
        Path::new("/tmp/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"),
        8787,
        32_768,
        &hw_m5,
        None,
        false,
    )
    .unwrap();
    assert_eq!(bonsai_plan.family, RuntimeFamily::LlamaPrism);
    assert_eq!(bonsai_plan.kv_dtype, KvCacheDtype::Q8_0);
    assert!(bonsai_plan.server_args.iter().any(|a| a == "--min-p"));
    assert!(bonsai_plan
        .extra_env
        .iter()
        .any(|(k, v)| k == "GGML_METAL_TENSOR_DISABLE" && v == "1"));

    // 2. Linux CUDA without Vulkan must NOT fall back to Vulkan on LlamaPrism!
    assert_eq!(
        select_runtime_pack_with_vulkan(
            RuntimeFamily::LlamaPrism,
            "linux",
            "x86_64",
            AcceleratorBackend::NvidiaCuda,
            false
        )
        .map(|p| p.backend),
        Some(AcceleratorBackend::CpuX86Avx2)
    );
    assert_eq!(
        select_runtime_pack_with_vulkan(
            RuntimeFamily::LlamaPrism,
            "linux",
            "x86_64",
            AcceleratorBackend::NvidiaCuda,
            true
        )
        .map(|p| p.backend),
        Some(AcceleratorBackend::Vulkan)
    );

    // 3. Tiny 2 GiB dGPU (`< 3_072 MiB` effective accelerator memory) avoids `-ngl 99`.
    let hw_tiny_gpu = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"i5","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"disk_available_mb":102400,"gpus":[{"vendor":"Nvidia","name":"MX150","vram_total_mb":2048,"vram_free_mb":1800,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    let tiny_plan = plan_cohort_execution(
        "lfm3-1.7b-gsq-1gb",
        Path::new("/tmp/LFM3.gguf"),
        8787,
        65_536,
        &hw_tiny_gpu,
        None,
        false,
    )
    .unwrap();
    assert_eq!(tiny_plan.gpu_layers, 0);
    assert!(!tiny_plan.server_args.iter().any(|a| a == "-ngl"));

    // 3b. Small 4 GiB discrete GPU (`4096 MiB` free VRAM) + 8 cores + `20000 MiB` free host RAM:
    //     CPU-RAM arm fits Inkling-2-Mini & Bonsai-27B ONLY on CPU (`gpu_layers == 0`), NEVER `-ngl 99`!
    let hw_4gb_gpu_20gb_ram = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Core i7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":20000,"ram_available_measured":true,"disk_available_mb":204800,"gpus":[{"vendor":"Nvidia","name":"RTX 3050 Laptop","vram_total_mb":4096,"vram_free_mb":4096,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"}],"vulkan_available":true}"#,
    )
    .unwrap();
    assert_eq!(hw_4gb_gpu_20gb_ram.usable_discrete_vram_mb(), 4096);
    assert!(hw_4gb_gpu_20gb_ram.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 32_768));
    assert!(hw_4gb_gpu_20gb_ram.can_fit_cohort_model(BONSAI_27B_MODEL_ID, 32_768));
    assert_eq!(
        hw_4gb_gpu_20gb_ram.recommended_cohort_model_id(),
        INKLING_2_MINI_MODEL_ID
    );
    assert!(
        hw_4gb_gpu_20gb_ram
            .recommendation_rationale()
            .contains("gpu_layers=0"),
        "rationale must explain CPU execution rather than claiming 4096 MiB >= 10900 MiB"
    );
    for (mid, prefer_strata) in [
        (INKLING_2_MINI_MODEL_ID, false),
        (INKLING_2_MINI_MODEL_ID, true),
        (BONSAI_27B_MODEL_ID, false),
    ] {
        let cpu_fallback_plan = plan_cohort_execution(
            mid,
            Path::new("/tmp/CohortModel.gguf"),
            8787,
            32_768,
            &hw_4gb_gpu_20gb_ram,
            None,
            prefer_strata,
        )
        .unwrap();
        assert_eq!(
            cpu_fallback_plan.gpu_layers, 0,
            "{mid} (prefer_strata={prefer_strata}) must keep gpu_layers=0 on 4096 MiB GPU"
        );
        assert!(
            !cpu_fallback_plan.backend.is_gpu(),
            "expected CPU backend on 4096 MiB GPU, got {:?}",
            cpu_fallback_plan.backend
        );
        assert!(!cpu_fallback_plan.server_args.iter().any(|a| a == "-ngl"));
        assert!(cpu_fallback_plan
            .server_args
            .iter()
            .any(|a| a == "--no-repack"));
    }

    // 4. Strata `--serve` argv matches Strata v0.2+ CLI: `["--serve", "--native", path, "--max-context", ctx, "--kv", kv_mode]`.
    //    Apple Metal uses `--kv fp8` (live `strata-inkling 0.1.70` rejects `k8v8`/`k8v4` on Metal);
    //    CUDA retains `--kv k8v8`.
    let strata_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"),
        8787,
        32_768,
        &hw_m5,
        None,
        true,
    )
    .unwrap();
    assert_eq!(strata_plan.family, RuntimeFamily::StrataInkling);
    assert_eq!(
        strata_plan.server_args,
        vec![
            "--serve",
            "--native",
            "/tmp/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
            "--max-context",
            "32768",
            "--kv",
            "fp8",
        ]
    );

    let hw_cuda = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":32,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":512000,"cuda_driver_version":[12,8],"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    let strata_cuda_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"),
        8787,
        32_768,
        &hw_cuda,
        None,
        true,
    )
    .unwrap();
    assert_eq!(strata_cuda_plan.family, RuntimeFamily::StrataInkling);
    assert!(strata_cuda_plan
        .server_args
        .windows(2)
        .any(|w| w == ["--kv", "k8v8"]));

    // Bonsai-27B and Inkling-2-Mini llama-server plans enforce `--cache-ram 0` to keep multi-prompt
    // memory strictly bounded under their <8 GiB / <12 GiB gates.
    let bonsai_plan = plan_cohort_execution(
        BONSAI_27B_MODEL_ID,
        Path::new("/tmp/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"),
        8787,
        32_768,
        &hw_m5,
        None,
        false,
    )
    .unwrap();
    assert!(bonsai_plan
        .server_args
        .windows(2)
        .any(|w| w == ["--cache-ram", "0"]));
    let inkling_llama_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"),
        8787,
        32_768,
        &hw_m5,
        None,
        false,
    )
    .unwrap();
    assert!(inkling_llama_plan
        .server_args
        .windows(2)
        .any(|w| w == ["--cache-ram", "0"]));

    // 5. Strata v0.2+ IPC wire format (`GEN <max> temperature=... <ids_csv>` and `T <id>`).
    let cmd = encode_strata_gen_command(&StrataIpcGenRequest {
        prompt_tokens: vec![1, 42, 999],
        max_tokens: 128,
        temperature: 0.7,
        top_p: 0.95,
        top_k: 40,
        seed: 7,
    });
    assert_eq!(
        cmd,
        "GEN 128 temperature=0.7000 top_p=0.9500 top_k=40 seed=7 1,42,999\n"
    );
    assert_eq!(parse_strata_ipc_line("READY 0.1.70"), StrataIpcEvent::Ready);
    assert_eq!(
        parse_strata_ipc_line("T 200006"),
        StrataIpcEvent::Token { token_id: 200006 }
    );
    assert_eq!(
        parse_strata_ipc_line("TOK 200006"),
        StrataIpcEvent::Token { token_id: 200006 }
    );
    assert_eq!(
        parse_strata_ipc_line("DONE eos"),
        StrataIpcEvent::Done {
            finish_reason: "eos".into()
        }
    );
    assert_eq!(
        parse_strata_ipc_line("ERR out of vram"),
        StrataIpcEvent::Error {
            message: "out of vram".into()
        }
    );

    // 6. Live-verified `strata-inkling 0.1.70` `--serve` wire format frames.
    assert_eq!(
        parse_strata_ipc_line(
            "INFO engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal kv_dtype=k8v8"
        ),
        StrataIpcEvent::Info(
            "engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal kv_dtype=k8v8".into()
        )
    );
    assert_eq!(
        parse_strata_ipc_line("READY 32768 stop hold holdb"),
        StrataIpcEvent::Ready
    );
    assert_eq!(
        parse_strata_ipc_line("PP 512 2048 123.4 4149.1"),
        StrataIpcEvent::PrefillProgress {
            done: 512,
            total: 2048
        }
    );
    assert_eq!(
        parse_strata_ipc_line("T req-1 200006"),
        StrataIpcEvent::Token { token_id: 200006 }
    );
    assert_eq!(
        parse_strata_ipc_line("BT 0 200006"),
        StrataIpcEvent::Token { token_id: 200006 }
    );
    assert_eq!(
        parse_strata_ipc_line("DONE 42 128 15.3 310.2 stop 0 0 0"),
        StrataIpcEvent::Done {
            finish_reason: "stop".into()
        }
    );
    assert_eq!(
        parse_strata_ipc_line("DONE req-1 42 128 15.3 310.2 length 2 4 128"),
        StrataIpcEvent::Done {
            finish_reason: "length".into()
        }
    );
    assert_eq!(
        parse_strata_ipc_line("DONE 0 128 0.0 0.0 admit 0 0 0"),
        StrataIpcEvent::Done {
            finish_reason: "admit".into()
        }
    );
    assert_eq!(
        parse_strata_ipc_line("BDONE 0 42 stop 310.2 read=1.5 drafts=2:4"),
        StrataIpcEvent::Done {
            finish_reason: "stop".into()
        }
    );
    assert_eq!(
        parse_strata_ipc_line(
            "ERR open: Failed to open .strata file: /tmp/nonexistent-test-strata.gguf"
        ),
        StrataIpcEvent::Error {
            message: "open: Failed to open .strata file: /tmp/nonexistent-test-strata.gguf".into()
        }
    );
}

#[test]
fn runtime_packs_backend_isolation_sha256_digests_and_flat_tar_extraction() {
    let mut seen_sha = HashSet::new();
    let mut seen_mid_slices = HashSet::new();
    let mut upstream_dirs = HashSet::new();
    for pack in RUNTIME_PACKS {
        assert_eq!(pack.sha256.len(), 64);
        assert!(pack.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(pack.url.starts_with("https://github.com/"));
        assert!(pack.size_bytes > 500_000);
        assert!(seen_sha.insert(pack.sha256));
        assert!(seen_mid_slices.insert(&pack.sha256[16..48]));
        if pack.family == RuntimeFamily::LlamaUpstream
            && pack.os == "linux"
            && pack.arch == "x86_64"
        {
            assert!(
                upstream_dirs.insert(pack.install_subdir()),
                "LlamaUpstream packs for distinct backends must isolate install_subdir"
            );
        }
    }

    let mut boot_mids = HashSet::new();
    for rt in LLAMA_SERVER_RUNTIMES {
        assert_eq!(rt.sha256.len(), 64);
        assert!(rt.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(boot_mids.insert(&rt.sha256[16..48]));
    }

    // Verify `tar_listing_has_single_top_dir` distinguishes nested vs flat Strata tarballs.
    assert!(
        crate::engine::runtime_catalog::tar_listing_has_single_top_dir(
            "build/\nbuild/bin/\nbuild/bin/llama-server\n"
        )
    );
    assert!(
        !crate::engine::runtime_catalog::tar_listing_has_single_top_dir(
            "strata-inkling\nlibcudart.so.12\n"
        )
    );

    // End-to-end flat `.tar.gz` extraction test: even when `strip_top_dir=true` is passed,
    // `tar -tzf` pre-inspection preserves flat root files instead of dropping them!
    let tmp = tempfile::tempdir().expect("tempdir");
    let src_flat = tmp.path().join("src_flat");
    std::fs::create_dir_all(&src_flat).unwrap();
    std::fs::write(src_flat.join("strata-inkling"), b"STRATA_BIN").unwrap();
    let flat_tgz = tmp.path().join("strata-flat.tar.gz");
    let tar_bin = crate::engine::runtime_catalog::preferred_tar_executable();
    let status = {
        use crate::safety::process_env::SanitizedEnvExt;
        std::process::Command::new(&tar_bin)
            .sanitized_env()
            .args(["-czf"])
            .arg(&flat_tgz)
            .arg("-C")
            .arg(&src_flat)
            .arg("strata-inkling")
            .status()
            .expect("create flat tar.gz")
    };
    assert!(status.success());

    let dst_flat = tmp.path().join("dst_flat");
    std::fs::create_dir_all(&dst_flat).unwrap();
    crate::engine::runtime_catalog::extract_runtime_archive(
        &flat_tgz,
        "strata-flat.tar.gz",
        &dst_flat,
        true,
    )
    .expect("extract flat tar.gz cleanly");
    assert!(
        dst_flat.join("strata-inkling").is_file(),
        "flat root binary must not be stripped away"
    );
}

#[test]
fn honest_engine_status_probes_live_health_and_rejects_idle_or_stub_false_positives() {
    let mut hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    hw.os = std::env::consts::OS.to_string();
    hw.arch = std::env::consts::ARCH.to_string();

    // 1. Build version parser detects `< 12859` vs `>= 12859`.
    assert_eq!(
        parse_llama_version_build_number("version: 12110 (abc1234)"),
        Some(12110)
    );
    assert_eq!(
        parse_llama_version_build_number("llama-b12859-bin"),
        Some(12859)
    );

    // 2. Closed port + on-disk binary Path -> MUST report StandbyNoServer, neural_inference=false, endpoint=None!
    let closed_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);
    let tmp = tempfile::tempdir().unwrap();
    let fake_bin = tmp
        .path()
        .join(RuntimeFamily::LlamaUpstream.binary_name(&hw.os));
    std::fs::write(&fake_bin, b"not-a-running-server").unwrap();

    let idle_report = probe_local_engine_status(
        &hw,
        [closed_port],
        None,
        Some(&fake_bin),
        Duration::from_millis(100),
    );
    assert_eq!(idle_report.kind, EngineKind::StandbyNoServer);
    assert!(!idle_report.neural_inference);
    assert!(idle_report.endpoint.is_none());

    // 3. Live StubHarness (`"is_stub": true`) -> MUST report StubHarness, neural_inference=false!
    let stub_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let stub_port = stub_listener.local_addr().unwrap().port();
    let stub_handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = stub_listener.accept() {
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            let body = r#"{"status":"ok","engine":"functiongemma-270m-harness","model":"boot-assistant","is_stub":true,"neural_inference":false}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let stub_report = probe_local_engine_status(
        &hw,
        [stub_port],
        None,
        Some(&fake_bin),
        Duration::from_secs(2),
    );
    stub_handle.join().unwrap();
    assert_eq!(stub_report.kind, EngineKind::StubHarness);
    assert!(!stub_report.neural_inference);
    assert_eq!(
        stub_report.endpoint.as_deref(),
        Some(format!("http://127.0.0.1:{stub_port}/v1").as_str())
    );

    // 4. Live neural server (`"status": "ok"` + `/v1/models`) without Prism `/health`/`/props` proof
    //    -> neural_inference=true and classified honestly as ManagedLlamaUpstream (even if model ID has `bonsai`/`ptq1`).
    let live_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let live_port = live_listener.local_addr().unwrap().port();
    let live_handle = std::thread::spawn(move || {
        for _ in 0..3 {
            if let Ok((mut stream, _)) = live_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let resp = if req.starts_with("GET /props") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"ternary-bonsai-2.5-27b-ptq1","owned_by":"llamacpp","meta":{"n_ctx":32768}}]}"#
                    } else {
                        r#"{"status":"ok","slots_idle":1,"model":"ternary-bonsai-2.5-27b-ptq1"}"#
                    };
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let live_report = probe_local_engine_status(
        &hw,
        [live_port],
        None,
        Some(&fake_bin),
        Duration::from_secs(2),
    );
    live_handle.join().unwrap();
    assert_eq!(live_report.kind, EngineKind::ManagedLlamaUpstream);
    assert!(live_report.neural_inference);
    assert_eq!(
        live_report.model_id.as_deref(),
        Some("ternary-bonsai-2.5-27b-ptq1")
    );

    // 4a. Non-Prism live server MUST stay `ManagedLlamaUpstream` even when `discovered_bin`
    //     points to a genuinely archive-verified `LlamaPrism` runtime pack on disk!
    {
        use crate::boot::model::sha256_file;
        use crate::engine::runtime_catalog::{
            preferred_tar_executable, probe_local_engine_status_with_catalog,
            verified_pinned_pack_for_binary_in, write_verified_pack_marker,
        };
        use crate::safety::process_env::SanitizedEnvExt;

        let prism_tmp = tempfile::tempdir().unwrap();
        let pkg_src = prism_tmp.path().join("pkg_src").join("build").join("bin");
        std::fs::create_dir_all(&pkg_src).unwrap();
        let prism_bin_name = RuntimeFamily::LlamaPrism.binary_name(std::env::consts::OS);
        #[cfg(unix)]
        let prism_bin_payload: &[u8] = b"#!/bin/sh\necho 'version: 13000 (b13000)'\n";
        #[cfg(windows)]
        let prism_bin_payload: &[u8] = b"MZ\x90\x00selfware-test-llama-prism-b13000\r\n";
        let staged_prism_bin = pkg_src.join(prism_bin_name);
        std::fs::write(&staged_prism_bin, prism_bin_payload).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&staged_prism_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&staged_prism_bin, perms).unwrap();
        }
        let archive_name = "llama-prism-test-pack.tar.gz";
        let built_tar = prism_tmp.path().join(archive_name);
        let tar_bin = preferred_tar_executable();
        let tar_st = std::process::Command::new(&tar_bin)
            .sanitized_env()
            .arg("-czf")
            .arg(&built_tar)
            .arg("-C")
            .arg(prism_tmp.path().join("pkg_src"))
            .arg("build")
            .status()
            .expect("pack LlamaPrism test tar.gz");
        assert!(tar_st.success());
        let archive_bytes = std::fs::read(&built_tar).unwrap();
        let archive_sha: &'static str =
            Box::leak(sha256_file(&built_tar).unwrap().into_boxed_str());

        let prism_pack = RuntimePackSpec {
            family: RuntimeFamily::LlamaPrism,
            version: "b13000-prism",
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            backend: AcceleratorBackend::CpuPortable,
            archive_name,
            url: "http://127.0.0.1:9/llama-prism-test-pack.tar.gz",
            sha256: archive_sha,
            size_bytes: archive_bytes.len() as u64,
        };
        let boot_cache = prism_tmp.path().join("boot_cache");
        let prism_bin_dir = boot_cache.join(prism_pack.install_subdir());
        std::fs::create_dir_all(&prism_bin_dir).unwrap();
        std::fs::write(boot_cache.join(archive_name), &archive_bytes).unwrap();
        let verified_prism_bin = prism_bin_dir.join(prism_bin_name);
        std::fs::write(&verified_prism_bin, prism_bin_payload).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&verified_prism_bin)
                .unwrap()
                .permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&verified_prism_bin, perms).unwrap();
        }
        write_verified_pack_marker(&prism_bin_dir, prism_pack.sha256, &verified_prism_bin).unwrap();

        let prism_catalog = [prism_pack];
        let verified_pack = verified_pinned_pack_for_binary_in(&verified_prism_bin, &prism_catalog)
            .expect("on-disk LlamaPrism binary must pass archive-backed pack verification");
        assert_eq!(verified_pack.family, RuntimeFamily::LlamaPrism);

        let non_prism_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let non_prism_port = non_prism_listener.local_addr().unwrap().port();
        let non_prism_handle = std::thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((mut stream, _)) = non_prism_listener.accept() {
                    let mut req_buf = [0u8; 512];
                    let n = stream.read(&mut req_buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"qwen3-8b","owned_by":"llamacpp","meta":{"n_ctx":32768}}]}"#
                    } else if req.starts_with("GET /props") {
                        r#"{"total_slots":1,"default_generation_settings":{"n_ctx":32768,"model":"qwen3-8b"},"build_info":"b13000"}"#
                    } else {
                        r#"{"status":"ok","slots_idle":1,"model":"qwen3-8b"}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let non_prism_report = probe_local_engine_status_with_catalog(
            &hw,
            [non_prism_port],
            None,
            Some(&verified_prism_bin),
            Duration::from_secs(2),
            &prism_catalog,
        );
        non_prism_handle.join().unwrap();
        assert_eq!(
            non_prism_report.kind,
            EngineKind::ManagedLlamaUpstream,
            "live non-Prism server must not be relabeled ManagedLlamaPrism from on-disk pack cache"
        );
        assert!(non_prism_report.neural_inference);
        assert_eq!(non_prism_report.model_id.as_deref(), Some("qwen3-8b"));
    }

    // 4b. Live neural server WITH explicit Prism `/health` proof -> ManagedLlamaPrism!
    let prism_health_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let prism_health_port = prism_health_listener.local_addr().unwrap().port();
    let prism_health_handle = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = prism_health_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"ternary-bonsai-2.5-27b-ptq1","owned_by":"llamacpp","meta":{"n_ctx":32768}}]}"#
                } else {
                    r#"{"status":"ok","slots_idle":1,"engine":"llama-prism","model":"ternary-bonsai-2.5-27b-ptq1"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let prism_health_report = probe_local_engine_status(
        &hw,
        [prism_health_port],
        None,
        Some(&fake_bin),
        Duration::from_secs(2),
    );
    prism_health_handle.join().unwrap();
    assert_eq!(prism_health_report.kind, EngineKind::ManagedLlamaPrism);
    assert!(prism_health_report.neural_inference);
    assert_eq!(
        prism_health_report.model_id.as_deref(),
        Some("ternary-bonsai-2.5-27b-ptq1")
    );

    // 4c. Live neural server WITH explicit Prism `/props` proof (`prism_hadamard: true`) -> ManagedLlamaPrism!
    let prism_props_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let prism_props_port = prism_props_listener.local_addr().unwrap().port();
    let prism_props_handle = std::thread::spawn(move || {
        for _ in 0..3 {
            if let Ok((mut stream, _)) = prism_props_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"ternary-bonsai-2.5-27b-ptq1","owned_by":"llamacpp"}]}"#
                } else if req.starts_with("GET /props") {
                    r#"{"engine":"llama-prism","total_slots":1,"prism_hadamard":true,"build_info":"prism-b12859"}"#
                } else {
                    r#"{"status":"ok","slots_idle":1,"model":"ternary-bonsai-2.5-27b-ptq1"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let prism_props_report = probe_local_engine_status(
        &hw,
        [prism_props_port],
        None,
        Some(&fake_bin),
        Duration::from_secs(2),
    );
    prism_props_handle.join().unwrap();
    assert_eq!(prism_props_report.kind, EngineKind::ManagedLlamaPrism);
    assert!(prism_props_report.neural_inference);
    assert_eq!(
        prism_props_report.model_id.as_deref(),
        Some("ternary-bonsai-2.5-27b-ptq1")
    );

    // 5. Slot telemetry without `health.model` (`{"status":"ok","slots_idle":1}`) paired with a
    // bare `/v1/models` row lacking `owned_by` (`{"id":"boot-assistant"}`) MUST NOT satisfy
    // neural ownership in `probe_local_engine_port` / `probe_local_engine_status` (G9-1).
    let slots_bare_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let slots_bare_port = slots_bare_listener.local_addr().unwrap().port();
    let slots_bare_handle = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = slots_bare_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"boot-assistant"}]}"#
                } else {
                    r#"{"status":"ok","slots_idle":1}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let slots_bare_report = probe_local_engine_status(
        &hw,
        [slots_bare_port],
        None,
        Some(&fake_bin),
        Duration::from_millis(250),
    );
    slots_bare_handle.join().unwrap();
    assert_eq!(slots_bare_report.kind, EngineKind::StandbyNoServer);
    assert!(!slots_bare_report.neural_inference);
    assert!(slots_bare_report.endpoint.is_none());
    assert!(slots_bare_report.model_id.is_none());

    // 6. Missing `health.model` (`{"status":"ok","slots_idle":1}`) paired with `owned_by: "llamacpp"`
    // MUST also fail loopback neural ownership in `probe_local_engine_status`.
    let no_hm_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let no_hm_port = no_hm_listener.local_addr().unwrap().port();
    let no_hm_handle = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = no_hm_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#
                } else {
                    r#"{"status":"ok","slots_idle":1}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let no_hm_report = probe_local_engine_status(
        &hw,
        [no_hm_port],
        None,
        Some(&fake_bin),
        Duration::from_millis(250),
    );
    no_hm_handle.join().unwrap();
    assert_eq!(no_hm_report.kind, EngineKind::StandbyNoServer);
    assert!(!no_hm_report.neural_inference);
    assert!(no_hm_report.endpoint.is_none());
    assert!(no_hm_report.model_id.is_none());
}

#[tokio::test]
async fn strata_ipc_transport_handshake_streaming_control_and_quit() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (client_in, server_in) = tokio::io::duplex(4096);
    let (mut server_out, client_out) = tokio::io::duplex(4096);

    let server_task = tokio::spawn(async move {
        server_out
            .write_all(
                b"INFO engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal kv_dtype=k8v8\n\
                  READY 32768 stop hold holdb\n",
            )
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        let mut reader = BufReader::new(server_in);
        let mut line = String::new();

        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        assert_eq!(line.trim(), "HELLO");
        server_out
            .write_all(
                b"HELLO ok engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal max_ctx=32768 parallel=1\n",
            )
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        assert_eq!(line.trim(), "STATS");
        server_out
            .write_all(
                b"STATS active_slots=0 max_slots=1 vram_experts=128 ram_experts=0 total_experts=128 kv=k8v8 expert_selections=0 expert_misses=0\n",
            )
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        assert_eq!(
            line,
            "GEN 64 temperature=0.7000 top_p=0.9500 top_k=40 seed=7 1,42,999\n"
        );
        server_out
            .write_all(
                b"PP 3 3 1.2 2500.0\n\
                  T 100\n\
                  T 200\n\
                  T 300\n\
                  DONE 3 3 1.2 4.5 stop 0 0 0\n",
            )
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        assert_eq!(line.trim(), "QUIT");
    });

    let mut transport = StrataIpcTransport::new(client_in, client_out);
    assert!(!transport.is_ready());

    let banner = transport
        .wait_ready(Duration::from_secs(2))
        .await
        .expect("READY handshake");
    assert!(transport.is_ready());
    assert_eq!(
        banner.info_line.as_deref(),
        Some("engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal kv_dtype=k8v8")
    );
    assert_eq!(banner.ready_line, "READY 32768 stop hold holdb");
    assert_eq!(banner.max_context, Some(32_768));

    let hello = transport.hello(Duration::from_secs(2)).await.unwrap();
    assert!(hello.starts_with("HELLO ok engine=strata-inkling-0.1.70"));

    let stats = transport.stats(Duration::from_secs(2)).await.unwrap();
    assert!(stats.contains("vram_experts=128"));

    let req = StrataIpcGenRequest {
        prompt_tokens: vec![1, 42, 999],
        max_tokens: 64,
        temperature: 0.7,
        top_p: 0.95,
        top_k: 40,
        seed: 7,
    };
    let mut streamed = Vec::new();
    let out = transport
        .generate_streaming(&req, Duration::from_secs(2), |ev| streamed.push(ev.clone()))
        .await
        .expect("streaming generation");

    assert_eq!(out.token_ids, vec![100, 200, 300]);
    assert_eq!(out.finish_reason, "stop");
    assert_eq!(out.raw_events, streamed);
    assert_eq!(
        out.raw_events,
        vec![
            StrataIpcEvent::PrefillProgress { done: 3, total: 3 },
            StrataIpcEvent::Token { token_id: 100 },
            StrataIpcEvent::Token { token_id: 200 },
            StrataIpcEvent::Token { token_id: 300 },
            StrataIpcEvent::Done {
                finish_reason: "stop".into()
            },
        ]
    );

    transport.send_quit().await.expect("send QUIT");
    assert!(!transport.is_ready());
    server_task.await.expect("mock server task completed");
}

#[tokio::test]
async fn strata_ipc_transport_handles_errors_eof_timeouts_and_validation() {
    use tokio::io::AsyncWriteExt;

    // 1. Engine emits ERR before READY (e.g. missing model file).
    let (client_in, _server_in) = tokio::io::duplex(256);
    let (mut server_out, client_out) = tokio::io::duplex(256);
    server_out
        .write_all(b"ERR open: Failed to open .strata file: /tmp/missing.gguf\n")
        .await
        .unwrap();
    drop(server_out);
    let mut t_err = StrataIpcTransport::new(client_in, client_out);
    let err = t_err
        .wait_ready(Duration::from_secs(1))
        .await
        .expect_err("ERR before READY must fail");
    assert!(
        err.to_string().contains("Failed to open .strata file"),
        "got: {err:#}"
    );

    // 2. Stdout closes (EOF) before READY.
    let (client_in, _server_in) = tokio::io::duplex(256);
    let (server_out, client_out) = tokio::io::duplex(256);
    drop(server_out);
    let mut t_eof = StrataIpcTransport::new(client_in, client_out);
    let err = t_eof
        .wait_ready(Duration::from_secs(1))
        .await
        .expect_err("EOF before READY must fail");
    assert!(
        err.to_string().contains("closed before READY"),
        "got: {err:#}"
    );

    // 3. Handshake timeout when server stays silent.
    let (client_in, _server_in) = tokio::io::duplex(256);
    let (_server_out, client_out) = tokio::io::duplex(256);
    let mut t_timeout = StrataIpcTransport::new(client_in, client_out);
    let err = t_timeout
        .wait_ready(Duration::from_millis(40))
        .await
        .expect_err("silent server must time out");
    assert!(err.to_string().contains("timed out"), "got: {err:#}");

    // 4. Validation guards: generate before READY, empty prompt, invalid temperature/top_p.
    let valid_req = StrataIpcGenRequest {
        prompt_tokens: vec![1, 2],
        max_tokens: 8,
        temperature: 0.7,
        top_p: 0.95,
        top_k: 40,
        seed: 1,
    };
    let not_ready_err = t_timeout
        .generate(&valid_req, Duration::from_secs(1))
        .await
        .expect_err("generate before READY must fail");
    assert!(not_ready_err.to_string().contains("not ready"));

    let (client_in, _server_in) = tokio::io::duplex(1024);
    let (mut server_out, client_out) = tokio::io::duplex(1024);
    server_out.write_all(b"READY 8192 stop\n").await.unwrap();
    let mut t_val = StrataIpcTransport::new(client_in, client_out);
    t_val.wait_ready(Duration::from_secs(1)).await.unwrap();

    let mut empty_prompt = valid_req.clone();
    empty_prompt.prompt_tokens.clear();
    assert!(t_val
        .generate(&empty_prompt, Duration::from_secs(1))
        .await
        .is_err());

    let mut bad_temp = valid_req.clone();
    bad_temp.temperature = -0.1;
    assert!(t_val
        .generate(&bad_temp, Duration::from_secs(1))
        .await
        .is_err());

    let mut bad_top_p = valid_req.clone();
    bad_top_p.top_p = 1.5;
    assert!(t_val
        .generate(&bad_top_p, Duration::from_secs(1))
        .await
        .is_err());

    // 5. Mid-stream ERR during generation.
    server_out
        .write_all(b"T 11\nERR fatal GPU error: OOM\n")
        .await
        .unwrap();
    let gen_err = t_val
        .generate(&valid_req, Duration::from_secs(1))
        .await
        .expect_err("mid-stream ERR must fail");
    assert!(
        gen_err.to_string().contains("fatal GPU error: OOM"),
        "got: {gen_err:#}"
    );

    // 6. Mid-stream EOF before DONE reports token count.
    server_out.write_all(b"T 11\nT 22\n").await.unwrap();
    drop(server_out);
    let eof_err = t_val
        .generate(&valid_req, Duration::from_secs(1))
        .await
        .expect_err("EOF before DONE must fail");
    assert!(
        eof_err.to_string().contains("received 2 tokens"),
        "got: {eof_err:#}"
    );
    assert!(
        !t_val.is_ready(),
        "premature stdout EOF must mark transport not-ready"
    );

    // 7. Oversized line without newline (> 64 KiB) fails closed.
    let (client_in, _server_in) = tokio::io::duplex(256);
    let (mut server_out, client_out) = tokio::io::duplex(128 * 1024);
    let writer_task = tokio::spawn(async move {
        let oversized = vec![b'A'; 70 * 1024];
        let _ = server_out.write_all(&oversized).await;
    });
    let mut t_big = StrataIpcTransport::new(client_in, client_out);
    let cap_err = t_big
        .wait_ready(Duration::from_secs(2))
        .await
        .expect_err("oversized IPC line must fail closed");
    assert!(
        cap_err.to_string().contains("safety cap"),
        "got: {cap_err:#}"
    );
    let _ = writer_task.await;
}

#[cfg(unix)]
#[tokio::test]
async fn strata_serve_client_subprocess_lifecycle_sanitized_env_and_clean_quit() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().expect("tempdir");
    let env_dump = tmp.path().join("child_env.txt");
    let args_dump = tmp.path().join("child_args.txt");
    let mock_bin = tmp.path().join("mock-strata-inkling");

    let script = format!(
        r#"#!/bin/sh
env > '{}'
printf '%s\n' "$@" > '{}'
printf 'INFO engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal kv_dtype=k8v8\n'
printf 'READY 32768 stop hold holdb\n'
while IFS= read -r line; do
    case "$line" in
        HELLO)
            printf 'HELLO ok engine=strata-inkling-0.1.70 arch=inkling2_loop backend=metal max_ctx=32768 parallel=1\n'
            ;;
        STATS)
            printf 'STATS active_slots=0 max_slots=1 vram_experts=64 ram_experts=64 total_experts=128 kv=k8v8 expert_selections=10 expert_misses=1\n'
            ;;
        GEN\ *)
            printf 'PP 3 3 1.0 3000.0\n'
            printf 'T 200006\n'
            printf 'T 42\n'
            printf 'DONE 2 3 1.0 2.5 stop 0 0 0\n'
            ;;
        QUIT)
            exit 0
            ;;
        *)
            printf 'ERR unknown command\n'
            ;;
    esac
done
"#,
        env_dump.display(),
        args_dump.display()
    );
    std::fs::write(&mock_bin, script).unwrap();
    std::fs::set_permissions(&mock_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let args = vec![
        "--serve".to_string(),
        "--native".to_string(),
        "/tmp/Inkling-2-Mini.gguf".to_string(),
        "--max-context".to_string(),
        "32768".to_string(),
        "--kv".to_string(),
        "k8v8".to_string(),
    ];
    let extra_env = vec![(
        "STRATA_TEST_EXPLICIT_VAR".to_string(),
        "hello-metal".to_string(),
    )];

    let mut client = StrataServeClient::spawn(&mock_bin, &args, &extra_env, Duration::from_secs(5))
        .await
        .expect("spawn mock strata-inkling");
    assert!(client.pid().is_some());
    assert_eq!(client.banner().max_context, Some(32_768));
    assert!(client
        .banner()
        .info_line
        .as_deref()
        .is_some_and(|s| s.contains("strata-inkling-0.1.70")));

    let hello = client.hello(Duration::from_secs(2)).await.unwrap();
    assert!(hello.contains("HELLO ok"));
    let stats = client.stats(Duration::from_secs(2)).await.unwrap();
    assert!(stats.contains("vram_experts=64"));

    let req = StrataIpcGenRequest {
        prompt_tokens: vec![1, 2, 3],
        max_tokens: 16,
        temperature: 0.0,
        top_p: 1.0,
        top_k: 0,
        seed: 42,
    };
    let mut callback_tokens = Vec::new();
    let out = client
        .generate_streaming(&req, Duration::from_secs(3), |ev| {
            if let StrataIpcEvent::Token { token_id } = ev {
                callback_tokens.push(*token_id);
            }
        })
        .await
        .expect("generate via subprocess");
    assert_eq!(out.token_ids, vec![200_006, 42]);
    assert_eq!(callback_tokens, vec![200_006, 42]);
    assert_eq!(out.finish_reason, "stop");

    let status = client
        .shutdown(Duration::from_secs(3))
        .await
        .expect("clean QUIT shutdown");
    assert!(
        status.is_some_and(|s| s.success()),
        "expected clean exit code 0 on QUIT, got {status:?}"
    );

    // Verify sanitized GPU env kept explicit `extra_env` while dropping non-kept cargo vars.
    let child_env = std::fs::read_to_string(&env_dump).unwrap();
    assert!(
        child_env.contains("STRATA_TEST_EXPLICIT_VAR=hello-metal"),
        "explicit extra_env must survive sanitization; saw:\n{child_env}"
    );
    if std::env::var_os("CARGO_PKG_NAME").is_some() {
        assert!(
            !child_env.contains("CARGO_PKG_NAME="),
            "non-kept parent var must be stripped by sanitized_gpu_env; saw:\n{child_env}"
        );
    }

    let child_args = std::fs::read_to_string(&args_dump).unwrap();
    assert!(child_args.contains("--serve"));
    assert!(child_args.contains("k8v8"));

    // Verify `spawn_from_plan` rejects non-Strata plans and accepts Strata plans.
    let hw_metal = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"disk_available_mb":512000,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":65536,"vram_free_mb":48000,"vram_free_measured":true,"unified_memory":true}]}"#,
    )
    .unwrap();
    let llama_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling.gguf"),
        8787,
        32_768,
        &hw_metal,
        None,
        false,
    )
    .unwrap();
    assert!(
        StrataServeClient::spawn_from_plan(&mock_bin, &llama_plan, Duration::from_secs(2))
            .await
            .is_err()
    );

    let strata_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling.gguf"),
        8787,
        32_768,
        &hw_metal,
        None,
        true,
    )
    .unwrap();
    let plan_client =
        StrataServeClient::spawn_from_plan(&mock_bin, &strata_plan, Duration::from_secs(5))
            .await
            .expect("spawn_from_plan for StrataInkling");
    let plan_status = plan_client.shutdown(Duration::from_secs(3)).await.unwrap();
    assert!(plan_status.is_some_and(|s| s.success()));
}

#[cfg(unix)]
#[tokio::test]
async fn strata_serve_client_startup_err_and_process_group_cleanup_on_timeout_and_drop() {
    use std::os::unix::fs::PermissionsExt;

    use crate::tools::process_guard::tests::{all_gone, pids_while_running, wait_for_pidfile};

    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Immediate startup ERR (mirrors live `strata-inkling` missing model path).
    let err_bin = tmp.path().join("mock-strata-err");
    std::fs::write(
        &err_bin,
        "#!/bin/sh\necho 'stderr diagnostic note' >&2\necho 'ERR open: Failed to open .strata file: /missing.gguf'\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&err_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let err = match StrataServeClient::spawn(&err_bin, &[], &[], Duration::from_secs(15)).await {
        Ok(_) => panic!("startup ERR must fail spawn"),
        Err(e) => e,
    };
    let msg = format!("{err:#}");
    assert!(
        msg.contains("Failed to open .strata file: /missing.gguf"),
        "expected startup ERR message, got: {msg}"
    );

    // 2. Handshake timeout kills child AND forked grandchild via ProcessGroupGuard.
    let hang_bin = tmp.path().join("mock-strata-hang");
    let hang_pid = tmp.path().join("hang.pid");
    let hang_gc_pid = tmp.path().join("hang.gc.pid");
    std::fs::write(
        &hang_bin,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nsleep 60 &\necho $! > '{}'\nwait\n",
            hang_pid.display(),
            hang_gc_pid.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hang_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut spawn_fut = Box::pin(StrataServeClient::spawn(
        &hang_bin,
        &[],
        &[],
        Duration::from_secs(15),
    ));
    let (child_p, gc_p) = pids_while_running(&mut spawn_fut, &hang_pid, &hang_gc_pid).await;
    let timeout_err = match spawn_fut.await {
        Ok(_) => panic!("hung startup must time out"),
        Err(e) => e,
    };
    assert!(
        timeout_err.to_string().contains("timed out"),
        "got: {timeout_err:#}"
    );
    assert!(
        all_gone(&[child_p, gc_p]).await,
        "timeout must kill child {child_p} and grandchild {gc_p}"
    );

    // 3. Drop without shutdown() kills child AND forked grandchild via ProcessGroupGuard.
    let drop_bin = tmp.path().join("mock-strata-drop");
    let drop_pid = tmp.path().join("drop.pid");
    let drop_gc_pid = tmp.path().join("drop.gc.pid");
    std::fs::write(
        &drop_bin,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nsleep 60 >/dev/null 2>&1 &\necho $! > '{}'\nprintf 'READY 16384 stop hold holdb\n'\nwait\n",
            drop_pid.display(),
            drop_gc_pid.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&drop_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let client = StrataServeClient::spawn(&drop_bin, &[], &[], Duration::from_secs(15))
        .await
        .expect("spawn drop mock");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let drop_child = wait_for_pidfile(&drop_pid, deadline)
        .await
        .expect("drop child pid");
    let drop_gc = wait_for_pidfile(&drop_gc_pid, deadline)
        .await
        .expect("drop grandchild pid");
    drop(client);
    assert!(
        all_gone(&[drop_child, drop_gc]).await,
        "Drop must kill child {drop_child} and grandchild {drop_gc}"
    );
}

#[tokio::test]
async fn ensure_runtime_pack_verifies_extracted_binary_digest_and_rejects_tampering() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use crate::boot::model::sha256_file;

    let tmp = tempfile::tempdir().expect("tempdir");
    let pkg_root = tmp.path().join("pkg_src").join("build").join("bin");
    std::fs::create_dir_all(&pkg_root).unwrap();

    // 32-byte authentic binary payload; we will later tamper with an equal-length
    // 32-byte payload so even a size-only check cannot pass without SHA-256!
    #[cfg(unix)]
    let authentic_bytes: &[u8] = b"#!/bin/sh\necho version: 12859!!\n";
    #[cfg(windows)]
    let authentic_bytes: &[u8] = b"MZ\x90\x00selfware-authentic-b12859!!\n";
    #[cfg(unix)]
    let tampered_same_len: &[u8] = b"#!/bin/sh\necho TAMPERED_12859!!\n";
    #[cfg(windows)]
    let tampered_same_len: &[u8] = b"MZ\x90\x00selfware-TAMPERED_-b12859!!\n";
    assert_eq!(authentic_bytes.len(), tampered_same_len.len());

    let pack_os = std::env::consts::OS;
    let pack_arch = std::env::consts::ARCH;
    let src_bin = pkg_root.join(RuntimeFamily::LlamaUpstream.binary_name(pack_os));
    std::fs::write(&src_bin, authentic_bytes).unwrap();
    let archive_file = tmp.path().join("llama-test-pack.tar.gz");
    let tar_bin = crate::engine::runtime_catalog::preferred_tar_executable();
    let tar_status = {
        use crate::safety::process_env::SanitizedEnvExt;
        std::process::Command::new(&tar_bin)
            .sanitized_env()
            .args(["-czf"])
            .arg(&archive_file)
            .arg("-C")
            .arg(tmp.path().join("pkg_src"))
            .arg("build")
            .status()
            .expect("pack test tar.gz")
    };
    assert!(tar_status.success());

    let archive_bytes = std::fs::read(&archive_file).unwrap();
    let archive_sha = sha256_file(&archive_file).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let downloads = Arc::new(AtomicUsize::new(0));
    let downloads_srv = Arc::clone(&downloads);
    let srv = std::thread::spawn(move || {
        // Serve 3 downloads: initial install, re-install after binary tamper, re-install after legacy marker.
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().expect("accept pack download");
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            downloads_srv.fetch_add(1, Ordering::SeqCst);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                archive_bytes.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&archive_bytes).unwrap();
            stream.flush().unwrap();
        }
    });

    let leaked_url: &'static str =
        Box::leak(format!("http://127.0.0.1:{port}/llama-test-pack.tar.gz").into_boxed_str());
    let leaked_sha: &'static str = Box::leak(archive_sha.into_boxed_str());
    let pack = RuntimePackSpec {
        family: RuntimeFamily::LlamaUpstream,
        version: "b12859",
        os: pack_os,
        arch: pack_arch,
        backend: AcceleratorBackend::CpuX86Avx2,
        archive_name: "llama-test-pack.tar.gz",
        url: leaked_url,
        sha256: leaked_sha,
        size_bytes: std::fs::metadata(&archive_file).unwrap().len(),
    };

    let boot_dir = tmp.path().join("boot");

    // 1. Fresh install downloads once, extracts via staging dir, and writes structured JSON `.pack-sha256`.
    let installed_bin = ensure_runtime_pack(&boot_dir, &pack)
        .await
        .expect("initial ensure_runtime_pack");
    assert_eq!(downloads.load(Ordering::SeqCst), 1);
    assert_eq!(std::fs::read(&installed_bin).unwrap(), authentic_bytes);

    let bin_dir = boot_dir.join(pack.install_subdir());
    let marker_raw = std::fs::read_to_string(bin_dir.join(".pack-sha256")).unwrap();
    let marker_json: serde_json::Value = serde_json::from_str(&marker_raw).unwrap();
    assert_eq!(marker_json["pack_sha256"], pack.sha256);
    assert_eq!(
        marker_json["binary_size"].as_u64(),
        Some(authentic_bytes.len() as u64)
    );
    assert_eq!(
        marker_json["binary_sha256"].as_str(),
        Some(sha256_file(&src_bin).unwrap().as_str())
    );

    // 2. Untampered cache hit must NOT re-download.
    let cached_bin = ensure_runtime_pack(&boot_dir, &pack)
        .await
        .expect("cached ensure_runtime_pack");
    assert_eq!(cached_bin, installed_bin);
    assert_eq!(downloads.load(Ordering::SeqCst), 1);

    // 3. Same-length byte tampering of extracted binary invalidates cache hit and triggers clean re-install!
    std::fs::write(&installed_bin, tampered_same_len).unwrap();
    assert!(
        crate::engine::runtime_catalog::verify_cached_runtime_pack(&bin_dir, &pack).is_none(),
        "tampered binary must fail verify_cached_runtime_pack even when byte length matches"
    );
    let repaired_bin = ensure_runtime_pack(&boot_dir, &pack)
        .await
        .expect("re-install after binary tamper");
    assert_eq!(downloads.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read(&repaired_bin).unwrap(), authentic_bytes);

    // 4. Legacy plain-text `.pack-sha256` without binary digest is refused and refreshed.
    std::fs::write(bin_dir.join(".pack-sha256"), format!("{}\n", pack.sha256)).unwrap();
    assert!(crate::engine::runtime_catalog::verify_cached_runtime_pack(&bin_dir, &pack).is_none());
    let refreshed_bin = ensure_runtime_pack(&boot_dir, &pack)
        .await
        .expect("re-install after legacy plain-text marker");
    assert_eq!(downloads.load(Ordering::SeqCst), 3);
    assert_eq!(std::fs::read(&refreshed_bin).unwrap(), authentic_bytes);

    srv.join().unwrap();
}

#[tokio::test]
async fn strata_ipc_transport_enforces_max_tokens_cap_and_timeout_not_ready() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    // 1. `max_tokens = 3`: worker streams 5 tokens before noticing `STOP` and emitting `DONE`.
    //    Transport must write `STOP`, cap `token_ids` at 3, and stay ready after `DONE`.
    let (client_in, server_in) = tokio::io::duplex(4096);
    let (mut server_out, client_out) = tokio::io::duplex(4096);

    let srv = tokio::spawn(async move {
        server_out.write_all(b"READY 16384 stop\n").await.unwrap();
        let mut reader = BufReader::new(server_in);
        let mut line = String::new();

        reader.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("GEN 3 "));
        server_out
            .write_all(b"T 10\nT 20\nT 30\nT 40\nT 50\n")
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line.trim(), "STOP");
        server_out
            .write_all(b"DONE 5 2 1.0 2.0 cancel 0 0 0\n")
            .await
            .unwrap();
        server_out.flush().await.unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line.trim(), "HELLO");
        server_out
            .write_all(b"HELLO ok engine=strata\n")
            .await
            .unwrap();
    });

    let mut transport = StrataIpcTransport::new(client_in, client_out);
    transport.wait_ready(Duration::from_secs(1)).await.unwrap();
    let req = StrataIpcGenRequest {
        prompt_tokens: vec![1, 2],
        max_tokens: 3,
        temperature: 0.0,
        top_p: 1.0,
        top_k: 0,
        seed: 1,
    };
    let mut seen_tokens = Vec::new();
    let out = transport
        .generate_streaming(&req, Duration::from_secs(2), |ev| {
            if let StrataIpcEvent::Token { token_id } = ev {
                seen_tokens.push(*token_id);
            }
        })
        .await
        .expect("capped generation completes cleanly on DONE");
    assert_eq!(out.token_ids, vec![10, 20, 30]);
    assert_eq!(seen_tokens, vec![10, 20, 30]);
    assert_eq!(out.finish_reason, "cancel");
    assert!(transport.is_ready());
    let hello = transport.hello(Duration::from_secs(1)).await.unwrap();
    assert!(hello.starts_with("HELLO ok"));
    srv.await.unwrap();

    // 2. Timeout during `generate` writes `STOP` and permanently marks transport not-ready.
    let (client_in2, server_in2) = tokio::io::duplex(4096);
    let (mut server_out2, client_out2) = tokio::io::duplex(4096);
    let srv2 = tokio::spawn(async move {
        server_out2.write_all(b"READY 16384 stop\n").await.unwrap();
        let mut reader = BufReader::new(server_in2);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        server_out2.write_all(b"T 1\n").await.unwrap();
        server_out2.flush().await.unwrap();
        // Hang until STOP arrives, then ignore STOP so drain times out too.
        line.clear();
        let _ = reader.read_line(&mut line).await;
        assert_eq!(line.trim(), "STOP");
        tokio::time::sleep(Duration::from_millis(250)).await;
    });
    let mut t2 = StrataIpcTransport::new(client_in2, client_out2);
    t2.wait_ready(Duration::from_secs(1)).await.unwrap();
    let t_err = t2
        .generate(&req, Duration::from_millis(60))
        .await
        .expect_err("hung generation must time out");
    assert!(t_err.to_string().contains("timed out"), "got: {t_err:#}");
    assert!(
        !t2.is_ready(),
        "timed-out transport must report !is_ready()"
    );
    assert!(
        t2.hello(Duration::from_secs(1)).await.is_err(),
        "subsequent command on timed-out transport must fail closed"
    );
    let _ = srv2.await;
}

#[cfg(unix)]
#[tokio::test]
async fn strata_serve_client_gen_timeout_marks_not_ready_and_stops_worker_group() {
    use std::os::unix::fs::PermissionsExt;

    use crate::tools::process_guard::tests::{all_gone, wait_for_pidfile};

    let tmp = tempfile::tempdir().expect("tempdir");
    let pid_file = tmp.path().join("gen_timeout.pid");
    let gc_pid_file = tmp.path().join("gen_timeout.gc.pid");
    let mock_bin = tmp.path().join("mock-strata-gen-timeout");

    // Worker announces READY, spawns a background grandchild, then hangs mid-GEN ignoring STOP.
    let script = format!(
        r#"#!/bin/sh
echo $$ > '{}'
sleep 60 >/dev/null 2>&1 &
echo $! > '{}'
printf 'READY 16384 stop hold holdb\n'
while IFS= read -r line; do
    case "$line" in
        GEN\ *)
            printf 'T 77\n'
            sleep 60
            ;;
    esac
done
"#,
        pid_file.display(),
        gc_pid_file.display()
    );
    std::fs::write(&mock_bin, script).unwrap();
    std::fs::set_permissions(&mock_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut client = StrataServeClient::spawn(&mock_bin, &[], &[], Duration::from_secs(15))
        .await
        .expect("spawn mock strata");
    assert!(client.is_ready());

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let worker_pid = wait_for_pidfile(&pid_file, deadline)
        .await
        .expect("worker pid");
    let gc_pid = wait_for_pidfile(&gc_pid_file, deadline)
        .await
        .expect("grandchild pid");

    let req = StrataIpcGenRequest {
        prompt_tokens: vec![1, 2, 3],
        max_tokens: 8,
        temperature: 0.7,
        top_p: 0.95,
        top_k: 40,
        seed: 1,
    };
    let err = client
        .generate(&req, Duration::from_millis(120))
        .await
        .expect_err("mid-GEN hang must time out");
    assert!(err.to_string().contains("timed out"), "got: {err:#}");
    assert!(
        !client.is_ready(),
        "StrataServeClient must set is_ready() == false on timeout"
    );
    assert!(
        client.pid().is_none(),
        "worker child must be reaped after timeout cleanup"
    );
    assert!(
        all_gone(&[worker_pid, gc_pid]).await,
        "worker {worker_pid} and grandchild {gc_pid} must be stopped on GEN timeout"
    );
    assert!(client.hello(Duration::from_secs(1)).await.is_err());
    assert!(client.shutdown(Duration::from_secs(1)).await.is_ok());
}

// ============================================================================
// Phase 2a: Q6_K kernel, GGUF v3 mmap loader, SentencePiece tokenizer,
// and Pure-Rust In-Process Gemma 3 neural inference tests
// ============================================================================

#[test]
fn q6_k_block_exact_dequant_and_simd_row_dispatch_parity() {
    // Build a deterministic 210-byte `block_q6_K` with known 6-bit quants across
    // both 128-element halves, all 4 quadrants (q1..q4), and signed i8 sub-scales.
    let mut blk = [0u8; BYTES_Q6_K];
    let mut expected_q = [0i32; QK_Q6_K];
    let mut scales = [0i8; 16];
    for (i, s) in scales.iter_mut().enumerate() {
        *s = if i % 2 == 0 {
            (i as i8) + 1
        } else {
            -((i as i8) + 1)
        };
        blk[192 + i] = *s as u8;
    }

    for half in 0..2 {
        let y_off = half * 128;
        let ql_off = half * 64;
        let qh_off = half * 32;
        for l in 0..32 {
            // Choose distinct 6-bit values in 0..64 (shifted by -32 -> -32..31).
            let u1 = ((half * 17 + l * 3 + 1) % 64) as u8;
            let u2 = ((half * 19 + l * 5 + 7) % 64) as u8;
            let u3 = ((half * 23 + l * 7 + 13) % 64) as u8;
            let u4 = ((half * 29 + l * 11 + 29) % 64) as u8;

            blk[ql_off + l] = (u1 & 0x0f) | ((u3 & 0x0f) << 4);
            blk[ql_off + l + 32] = (u2 & 0x0f) | ((u4 & 0x0f) << 4);
            blk[128 + qh_off + l] = ((u1 >> 4) & 3)
                | (((u2 >> 4) & 3) << 2)
                | (((u3 >> 4) & 3) << 4)
                | (((u4 >> 4) & 3) << 6);

            expected_q[y_off + l] = i32::from(u1) - 32;
            expected_q[y_off + l + 32] = i32::from(u2) - 32;
            expected_q[y_off + l + 64] = i32::from(u3) - 32;
            expected_q[y_off + l + 96] = i32::from(u4) - 32;
        }
    }

    let d_f32 = 0.25f32;
    let d_bits = f32_to_f16(d_f32).to_le_bytes();
    blk[208] = d_bits[0];
    blk[209] = d_bits[1];

    let mut deq = [0.0f32; QK_Q6_K];
    dequantize_q6_k_block(&blk, &mut deq);

    for (idx, &val) in deq.iter().enumerate() {
        let sc = f32::from(scales[idx / 16]);
        let want = d_f32 * sc * (expected_q[idx] as f32);
        assert!(
            (val - want).abs() < 1e-5,
            "Q6_K index {idx}: got {val}, expected {want}"
        );
    }

    // Verify scalar vs host ISA parity on a 2-block (512-element) Q6_K row.
    let mut row_bytes = Vec::with_capacity(BYTES_Q6_K * 2);
    row_bytes.extend_from_slice(&blk);
    row_bytes.extend_from_slice(&blk);
    let act: Vec<f32> = (0..512).map(|i| ((i % 23) as f32 - 11.0) * 0.125).collect();
    let mut row_deq = vec![0.0f32; 512];
    dequantize_row_f32(GgmlType::Q6K, &row_bytes, &mut row_deq).unwrap();
    let ref_dot: f32 = row_deq.iter().zip(act.iter()).map(|(a, b)| a * b).sum();

    let scalar = resolve_cpu_isa(Some("scalar"));
    let host = detect_cpu_isa();
    let dot_s = vec_dot_q6_k_f32(&row_bytes, &act, scalar).unwrap();
    let dot_h = vec_dot_q6_k_f32(&row_bytes, &act, host).unwrap();
    let dot_dispatch = vec_dot_row_f32(GgmlType::Q6K, &row_bytes, &act, host).unwrap();
    assert!(
        (dot_s - ref_dot).abs() < 1e-3,
        "scalar={dot_s} ref={ref_dot}"
    );
    assert!((dot_h - ref_dot).abs() < 1e-3, "host={dot_h} ref={ref_dot}");
    assert!((dot_s - dot_h).abs() < 1e-3, "scalar={dot_s} host={dot_h}");
    assert!((dot_dispatch - dot_h).abs() < 1e-5);

    // Verify generic `dequantize_row_f32` and `vec_dot_row_f32` across all 8 formats.
    let f32_vals: Vec<f32> = (0..128).map(|i| (i as f32 - 64.0) * 0.05).collect();
    let f32_raw: Vec<u8> = f32_vals.iter().flat_map(|v| v.to_le_bytes()).collect();
    let f16_raw: Vec<u8> = f32_vals
        .iter()
        .flat_map(|v| f32_to_f16(*v).to_le_bytes())
        .collect();
    let bf16_raw: Vec<u8> = f32_vals
        .iter()
        .flat_map(|v| f32_to_bf16(*v).to_le_bytes())
        .collect();
    let mut q8_raw = Vec::new();
    let mut q4_raw = Vec::new();
    for arr in f32_vals.as_chunks::<32>().0 {
        q8_raw.extend_from_slice(&quantize_q8_0_block(arr));
        q4_raw.extend_from_slice(&quantize_q4_0_block(arr));
    }
    let q2_raw: Vec<u8> = [
        pack_q2_0_block(&[1i8; 64], 0.5),
        pack_q2_0_block(&[-1i8; 64], 0.5),
    ]
    .into_iter()
    .flatten()
    .collect();
    let ptq_raw = pack_ptq1_0_block(&[1i8; 128], 0.25).to_vec();

    let x128: Vec<f32> = (0..128).map(|i| ((i % 13) as f32 - 6.0) * 0.2).collect();
    for (qtype, raw) in [
        (GgmlType::F32, &f32_raw),
        (GgmlType::F16, &f16_raw),
        (GgmlType::Bf16, &bf16_raw),
        (GgmlType::Q8_0, &q8_raw),
        (GgmlType::Q4_0, &q4_raw),
        (GgmlType::Q2_0, &q2_raw),
        (GgmlType::Ptq1_0, &ptq_raw),
    ] {
        let mut deq_buf = vec![0.0f32; 128];
        dequantize_row_f32(qtype, raw, &mut deq_buf).unwrap();
        let expected: f32 = deq_buf.iter().zip(x128.iter()).map(|(a, b)| a * b).sum();
        let got_s = vec_dot_row_f32(qtype, raw, &x128, scalar).unwrap();
        let got_h = vec_dot_row_f32(qtype, raw, &x128, host).unwrap();
        assert!(
            (got_s - expected).abs() < 1e-3 && (got_h - expected).abs() < 1e-3,
            "qtype {:?}: scalar={got_s} host={got_h} expected={expected}",
            qtype
        );
    }

    // Unsupported type must fail closed.
    assert!(vec_dot_row_f32(GgmlType::Iq1S, &[], &[], scalar).is_err());
}

#[test]
fn gguf_tokenizer_special_tokens_sentencepiece_merges_and_byte_fallback() {
    let mut tokens: Vec<String> = vec![
        "<pad>".into(),                 // 0 (control)
        "<eos>".into(),                 // 1 (control)
        "<bos>".into(),                 // 2 (control)
        "<unk>".into(),                 // 3 (control)
        "<start_of_turn>".into(),       // 4 (control)
        "<end_of_turn>".into(),         // 5 (control)
        "<start_function_call>".into(), // 6 (user-defined)
        "<end_function_call>".into(),   // 7 (user-defined)
        "<escape>".into(),              // 8 (user-defined)
        "\n".into(),                    // 9 (user-defined)
        "h".into(),                     // 10
        "e".into(),                     // 11
        "l".into(),                     // 12
        "o".into(),                     // 13
        "he".into(),                    // 14
        "ll".into(),                    // 15
        "hello".into(),                 // 16
        "\u{2581}".into(),              // 17 ('▁')
        "w".into(),                     // 18
        "r".into(),                     // 19
        "d".into(),                     // 20
        "\u{2581}w".into(),             // 21
        "\u{2581}wo".into(),            // 22
        "\u{2581}wor".into(),           // 23
        "\u{2581}worl".into(),          // 24
        "\u{2581}world".into(),         // 25
        "hel".into(),                   // 26
        "hell".into(),                  // 27
        "user".into(),                  // 28
        "u".into(),                     // 29
        "s".into(),                     // 30
        "us".into(),                    // 31
        "use".into(),                   // 32
    ];
    let mut scores: Vec<f32> = vec![
        -1000.0, -1000.0, -1000.0, -1000.0, -1000.0, -1000.0, -1000.0, -1000.0, -1000.0, -1000.0,
        -100.0, -100.0, -100.0, -100.0, -5.0, -6.0, -1.0, -200.0, -100.0, -100.0, -100.0, -10.0,
        -9.0, -8.0, -7.0, -2.0, -4.0, -3.0, -1.5, -100.0, -100.0, -15.0, -12.0,
    ];
    let mut ttypes: Vec<i32> = vec![
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_USER_DEFINED,
        TOKEN_TYPE_USER_DEFINED,
        TOKEN_TYPE_USER_DEFINED,
        TOKEN_TYPE_USER_DEFINED,
    ];
    ttypes.resize(tokens.len(), TOKEN_TYPE_NORMAL);

    // Append full 256 byte-fallback table `<0x00>`..`<0xFF>`.
    let byte_base = tokens.len() as u32;
    for b in 0u16..256 {
        tokens.push(format!("<0x{b:02X}>"));
        scores.push(0.0);
        ttypes.push(TOKEN_TYPE_BYTE);
    }

    let tok = GgufTokenizer::from_parts(tokens, scores, ttypes, 2, 5, 3, true, false).unwrap();
    assert!(tok.is_eog(1));
    assert!(tok.is_eog(5));
    assert!(!tok.is_eog(2));

    // Input already starting with `<bos>` must NOT duplicate `<bos>`.
    let prompt = "<bos><start_of_turn>user\nhello world<start_function_call><escape>🚀<escape><end_function_call><end_of_turn>";
    let ids = tok.encode(prompt);
    assert_eq!(ids[0], 2, "must start with single <bos>");
    assert_eq!(ids[1], 4, "<start_of_turn>");
    assert_eq!(ids[2], 28, "user");
    assert_eq!(ids[3], 9, "newline");
    assert_eq!(ids[4], 16, "hello merged via score BPE");
    assert_eq!(ids[5], 25, "▁world merged via score BPE");
    assert_eq!(ids[6], 6, "<start_function_call>");
    assert_eq!(ids[7], 8, "<escape>");
    // "🚀" is UTF-8 [0xF0, 0x9F, 0x9A, 0x80] -> 4 `<0xXX>` byte-fallback tokens!
    assert_eq!(ids[8], byte_base + 0xF0);
    assert_eq!(ids[9], byte_base + 0x9F);
    assert_eq!(ids[10], byte_base + 0x9A);
    assert_eq!(ids[11], byte_base + 0x80);
    assert_eq!(ids[12], 8, "<escape>");
    assert_eq!(ids[13], 7, "<end_function_call>");
    assert_eq!(ids[14], 5, "<end_of_turn>");
    assert_eq!(ids.len(), 15);

    // Lossless round-trip with control tokens preserved vs stripped.
    assert_eq!(tok.decode(&ids, true), prompt);
    assert_eq!(
        tok.decode(&ids, false),
        "user\nhello world<start_function_call><escape>🚀<escape><end_function_call>"
    );

    // Input WITHOUT `<bos>` automatically prepends `<bos>` when `add_bos = true`.
    let no_bos = tok.encode("hello world");
    assert_eq!(no_bos, vec![2, 16, 25]);
}

/// Build a complete, real binary GGUF v3 file for a synthetic micro Gemma 3
/// model with mixed `F32`, `Q8_0`, and `Q6_K` weight tensors and an embedded
/// SentencePiece vocabulary.
fn build_synthetic_micro_gemma3_gguf() -> Vec<u8> {
    let n_layers: usize = 6; // 5 local SWA (0..5) + 1 global full (layer 5)
    let n_embd: usize = 64;
    let n_ff: usize = 128;
    let n_head: usize = 4;
    let n_head_kv: usize = 1;
    let head_dim: usize = 64; // n_head * head_dim = 256 -> exact Q6_K block width!
    let sliding_window: usize = 4;
    let vocab_size: usize = 32;

    let mut vocab: Vec<String> = vec![
        "<pad>".into(),
        "<eos>".into(),
        "<bos>".into(),
        "<unk>".into(),
        "<start_of_turn>".into(),
        "<end_of_turn>".into(),
        "\n".into(),
        "\u{2581}".into(),
    ];
    let mut scores = vec![-1000.0f32; 7];
    scores.push(-20.0);
    let mut ttypes = vec![
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_USER_DEFINED,
        TOKEN_TYPE_NORMAL,
    ];
    for ch in 'a'..='x' {
        vocab.push(ch.to_string());
        scores.push(-10.0);
        ttypes.push(TOKEN_TYPE_NORMAL);
    }
    assert_eq!(vocab.len(), vocab_size);

    fn write_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }
    fn write_kv_str(buf: &mut Vec<u8>, k: &str, v: &str) {
        write_str(buf, k);
        buf.extend_from_slice(&8u32.to_le_bytes());
        write_str(buf, v);
    }
    fn write_kv_u32(buf: &mut Vec<u8>, k: &str, v: u32) {
        write_str(buf, k);
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn write_kv_f32(buf: &mut Vec<u8>, k: &str, v: f32) {
        write_str(buf, k);
        buf.extend_from_slice(&6u32.to_le_bytes());
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn write_kv_bool(buf: &mut Vec<u8>, k: &str, v: bool) {
        write_str(buf, k);
        buf.extend_from_slice(&7u32.to_le_bytes());
        buf.push(u8::from(v));
    }

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    let mut push_kv = |f: &dyn Fn(&mut Vec<u8>)| {
        f(&mut kv_buf);
        kv_count += 1;
    };

    push_kv(&|b| write_kv_str(b, "general.architecture", "gemma3"));
    push_kv(&|b| write_kv_str(b, "general.name", "micro-gemma3-unit-test"));
    push_kv(&|b| write_kv_u32(b, "general.alignment", 32));
    push_kv(&|b| write_kv_u32(b, "gemma3.block_count", n_layers as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.context_length", 64));
    push_kv(&|b| write_kv_u32(b, "gemma3.embedding_length", n_embd as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.feed_forward_length", n_ff as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.head_count", n_head as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.head_count_kv", n_head_kv as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.key_length", head_dim as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.value_length", head_dim as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.sliding_window", sliding_window as u32));
    push_kv(&|b| write_kv_f32(b, "gemma3.rope.freq_base", 1_000_000.0));
    push_kv(&|b| write_kv_f32(b, "gemma3.attention.layer_norm_rms_epsilon", 1e-6));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.bos_token_id", 2));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.eos_token_id", 5));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.unknown_token_id", 3));
    push_kv(&|b| write_kv_bool(b, "tokenizer.ggml.add_bos_token", true));
    push_kv(&|b| write_kv_bool(b, "tokenizer.ggml.add_space_prefix", false));

    // Token strings array
    write_str(&mut kv_buf, "tokenizer.ggml.tokens");
    kv_buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
    kv_buf.extend_from_slice(&8u32.to_le_bytes()); // STRING
    kv_buf.extend_from_slice(&(vocab.len() as u64).to_le_bytes());
    for s in &vocab {
        write_str(&mut kv_buf, s);
    }
    kv_count += 1;

    // Scores array
    write_str(&mut kv_buf, "tokenizer.ggml.scores");
    kv_buf.extend_from_slice(&9u32.to_le_bytes());
    kv_buf.extend_from_slice(&6u32.to_le_bytes()); // F32
    kv_buf.extend_from_slice(&(scores.len() as u64).to_le_bytes());
    for s in &scores {
        kv_buf.extend_from_slice(&s.to_le_bytes());
    }
    kv_count += 1;

    // Token types array
    write_str(&mut kv_buf, "tokenizer.ggml.token_type");
    kv_buf.extend_from_slice(&9u32.to_le_bytes());
    kv_buf.extend_from_slice(&5u32.to_le_bytes()); // I32
    kv_buf.extend_from_slice(&(ttypes.len() as u64).to_le_bytes());
    for t in &ttypes {
        kv_buf.extend_from_slice(&t.to_le_bytes());
    }
    kv_count += 1;

    // Helpers to generate deterministic quantized tensor payloads.
    let make_f32_ones =
        |n: usize| -> Vec<u8> { (0..n).flat_map(|_| 1.0f32.to_le_bytes()).collect() };
    let make_q8_matrix = |in_cols: usize, out_rows: usize, seed: usize| -> Vec<u8> {
        let mut out = Vec::new();
        for r in 0..out_rows {
            let mut row = vec![0.0f32; in_cols];
            for (c, v) in row.iter_mut().enumerate() {
                let h = ((r * 31 + c * 17 + seed * 13) % 19) as f32 - 9.0;
                *v = h * 0.015;
            }
            for arr in row.as_chunks::<32>().0 {
                out.extend_from_slice(&quantize_q8_0_block(arr));
            }
        }
        out
    };
    let make_q6k_matrix = |in_cols: usize, out_rows: usize, seed: usize| -> Vec<u8> {
        assert_eq!(in_cols % QK_Q6_K, 0);
        let blocks_per_row = in_cols / QK_Q6_K;
        let mut out = Vec::with_capacity(out_rows * blocks_per_row * BYTES_Q6_K);
        for r in 0..out_rows {
            for b in 0..blocks_per_row {
                let mut blk = [0u8; BYTES_Q6_K];
                for (i, slot) in blk[0..128].iter_mut().enumerate() {
                    *slot = (((r + b + i + seed) % 15) as u8) | ((((r * 3 + i) % 15) as u8) << 4);
                }
                for (i, slot) in blk[128..192].iter_mut().enumerate() {
                    *slot = ((r + i + seed) % 256) as u8;
                }
                for (i, slot) in blk[192..208].iter_mut().enumerate() {
                    *slot = (((r + i) % 5) as i8 - 2) as u8;
                }
                let d_bits = f32_to_f16(0.005).to_le_bytes();
                blk[208] = d_bits[0];
                blk[209] = d_bits[1];
                out.extend_from_slice(&blk);
            }
        }
        out
    };

    // Collect (name, dims, qtype, payload_bytes).
    let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
    tensors.push((
        "output_norm.weight".into(),
        vec![n_embd as u64],
        GgmlType::F32,
        make_f32_ones(n_embd),
    ));
    tensors.push((
        "token_embd.weight".into(),
        vec![n_embd as u64, vocab_size as u64],
        GgmlType::Q8_0,
        make_q8_matrix(n_embd, vocab_size, 1),
    ));

    let q_out = n_head * head_dim; // 256
    let kv_out = n_head_kv * head_dim; // 64
    for l in 0..n_layers {
        let s = l * 10 + 7;
        tensors.push((
            format!("blk.{l}.attn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.attn_q.weight"),
            vec![n_embd as u64, q_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, q_out, s + 1),
        ));
        tensors.push((
            format!("blk.{l}.attn_k.weight"),
            vec![n_embd as u64, kv_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, kv_out, s + 2),
        ));
        tensors.push((
            format!("blk.{l}.attn_v.weight"),
            vec![n_embd as u64, kv_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, kv_out, s + 3),
        ));
        tensors.push((
            format!("blk.{l}.attn_q_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            make_f32_ones(head_dim),
        ));
        tensors.push((
            format!("blk.{l}.attn_k_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            make_f32_ones(head_dim),
        ));
        tensors.push((
            format!("blk.{l}.attn_output.weight"),
            vec![q_out as u64, n_embd as u64],
            GgmlType::Q6K,
            make_q6k_matrix(q_out, n_embd, s + 4),
        ));
        tensors.push((
            format!("blk.{l}.post_attention_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.ffn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.ffn_gate.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, n_ff, s + 5),
        ));
        tensors.push((
            format!("blk.{l}.ffn_up.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, n_ff, s + 6),
        ));
        tensors.push((
            format!("blk.{l}.ffn_down.weight"),
            vec![n_ff as u64, n_embd as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_ff, n_embd, s + 7),
        ));
        tensors.push((
            format!("blk.{l}.post_ffw_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
    }

    // Build payload blob with 32-byte aligned tensor offsets.
    let mut payload = Vec::new();
    let mut tensor_table = Vec::new();
    for (name, dims, qtype, data) in &tensors {
        let aligned_off = align_up(payload.len() as u64, 32).unwrap() as usize;
        payload.resize(aligned_off, 0);
        write_str(&mut tensor_table, name);
        tensor_table.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            tensor_table.extend_from_slice(&d.to_le_bytes());
        }
        tensor_table.extend_from_slice(&qtype.id().to_le_bytes());
        tensor_table.extend_from_slice(&(aligned_off as u64).to_le_bytes());
        payload.extend_from_slice(data);
    }

    let mut file = Vec::new();
    file.extend_from_slice(b"GGUF");
    file.extend_from_slice(&3u32.to_le_bytes());
    file.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    file.extend_from_slice(&kv_count.to_le_bytes());
    file.extend_from_slice(&kv_buf);
    file.extend_from_slice(&tensor_table);
    let data_offset = align_up(file.len() as u64, 32).unwrap() as usize;
    file.resize(data_offset, 0);
    file.extend_from_slice(&payload);
    file
}

#[test]
fn native_gemma3_synthetic_micro_model_load_forward_and_generate() {
    let gguf_bytes = build_synthetic_micro_gemma3_gguf();

    // 1. Verify truncated GGUF fails closed on open.
    let truncated = gguf_bytes[..gguf_bytes.len() - 64].to_vec();
    assert!(
        GgufModelFile::from_bytes(truncated).is_err(),
        "truncated GGUF tensor payload must fail bounds validation"
    );

    // 2. Write to disk and verify zero-copy mmap load via `NativeGemma3Engine::load`.
    let tmp = tempfile::NamedTempFile::new().expect("temp gguf file");
    std::fs::write(tmp.path(), &gguf_bytes).unwrap();

    let loaded = GgufModelFile::open(tmp.path()).expect("open micro gemma3 GGUF");
    #[cfg(unix)]
    assert!(
        loaded.is_mmap(),
        "Unix GgufModelFile::open must use zero-copy mmap"
    );
    let (emb_info, emb_bytes) = loaded.tensor_bytes("token_embd.weight").unwrap();
    assert_eq!(emb_info.dims, vec![64, 32]);
    assert_eq!(emb_bytes.len(), 32 * (64 / 32) * 34);

    let mut engine = NativeGemma3Engine::load(tmp.path(), 32).expect("load micro Gemma 3");
    assert_eq!(engine.config().n_layers, 6);
    assert!(!engine.config().is_global_layer(0));
    assert!(!engine.config().is_global_layer(4));
    assert!(engine.config().is_global_layer(5));

    // 3. Greedy generation across > sliding_window (4) positions to exercise SWA ring wrap!
    let opts = NativeGenOptions {
        max_tokens: 8,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };
    let r1 = engine.generate("abc", &opts).expect("greedy generate #1");
    let r2 = engine.generate("abc", &opts).expect("greedy generate #2");
    assert_eq!(r1.engine_kind, EngineKind::InProcessRust);
    assert_eq!(r1.prompt_tokens, 4); // <bos> + a + b + c
    assert!(!r1.token_ids.is_empty());
    assert_eq!(
        r1.token_ids, r2.token_ids,
        "greedy decoding must be deterministic"
    );
    assert_eq!(r1.text, r2.text);

    // 4. Verify forward logits are all finite across positions 0..10 (> sliding_window=4).
    engine.reset_kv_cache();
    for pos in 0..10 {
        let tok_id = (8 + (pos % 10)) as u32;
        let logits = engine.forward_logits(tok_id, pos).expect("forward_logits");
        assert_eq!(logits.len(), 32);
        assert!(
            logits.iter().all(|v| v.is_finite()),
            "all logits at pos {pos} must be finite"
        );
    }

    // 5. Verify deterministic seeded top-k/top-p sampling.
    let sample_opts = NativeGenOptions {
        max_tokens: 6,
        temperature: 0.8,
        top_k: 8,
        top_p: 0.9,
        seed: 1337,
        ..NativeGenOptions::default()
    };
    let s1 = engine.generate("ab", &sample_opts).unwrap();
    let s2 = engine.generate("ab", &sample_opts).unwrap();
    assert_eq!(
        s1.token_ids, s2.token_ids,
        "seeded sampling must be deterministic"
    );
}

#[test]
fn cli_engine_run_parses_without_colliding_with_global_model_arg() {
    use clap::Parser;

    let parsed = crate::cli::args::Cli::try_parse_from([
        "selfware",
        "engine",
        "run",
        "/tmp/functiongemma.gguf",
        "--prompt",
        "Hello world",
        "--max-tokens",
        "32",
        "--temperature",
        "0.2",
        "--ctx-size",
        "2048",
        "--json",
    ])
    .expect("`selfware engine run` must parse cleanly without colliding with global --model");

    match parsed.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Run {
                    model,
                    prompt,
                    max_tokens,
                    temperature,
                    ctx_size,
                    kv,
                    device,
                    json,
                },
        }) => {
            assert_eq!(model, Path::new("/tmp/functiongemma.gguf"));
            assert_eq!(prompt, "Hello world");
            assert_eq!(max_tokens, 32);
            assert!((temperature - 0.2).abs() < 1e-6);
            assert_eq!(ctx_size, Some(2048));
            assert_eq!(kv, crate::cli::args::EngineKvMode::Auto);
            assert_eq!(device, crate::cli::args::EngineDeviceMode::Auto);
            assert!(json);
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }

    // Verify explicit `--kv` modes parse cleanly.
    for (flag, expected) in [
        ("auto", crate::cli::args::EngineKvMode::Auto),
        ("q8_0", crate::cli::args::EngineKvMode::Q8_0),
        ("q4_rot", crate::cli::args::EngineKvMode::Q4Rot),
        ("f16", crate::cli::args::EngineKvMode::F16),
        ("f32", crate::cli::args::EngineKvMode::F32),
    ] {
        let parsed_kv = crate::cli::args::Cli::try_parse_from([
            "selfware",
            "engine",
            "run",
            "/tmp/functiongemma.gguf",
            "--prompt",
            "Hi",
            "--kv",
            flag,
        ])
        .unwrap_or_else(|e| panic!("failed to parse --kv {flag}: {e}"));
        match parsed_kv.command {
            Some(crate::cli::args::Commands::Engine {
                command: crate::cli::args::EngineCommands::Run { kv, .. },
            }) => assert_eq!(kv, expected),
            other => panic!("unexpected command for --kv {flag}: {other:?}"),
        }
    }
}

#[test]
fn cli_engine_serve_parses_defaults_and_custom_flags() {
    use clap::Parser;

    let parsed = crate::cli::args::Cli::try_parse_from([
        "selfware",
        "engine",
        "serve",
        "model.gguf",
        "--port",
        "18787",
        "--kv",
        "q4_rot",
    ])
    .expect("`selfware engine serve` must parse cleanly without colliding with global --model");

    match parsed.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Serve {
                    model,
                    host,
                    port,
                    ctx_size,
                    kv,
                    device,
                    prefix_cache,
                    no_prefix_cache,
                    prefix_cache_idle_secs,
                    lora_adapters,
                    lora_dir,
                },
        }) => {
            assert_eq!(model, Path::new("model.gguf"));
            assert_eq!(host, "127.0.0.1");
            assert_eq!(port, 18787);
            assert_eq!(ctx_size, None);
            assert_eq!(kv, crate::cli::args::EngineKvMode::Q4Rot);
            assert_eq!(device, crate::cli::args::EngineDeviceMode::Auto);
            assert!(prefix_cache);
            assert!(!no_prefix_cache);
            assert_eq!(prefix_cache_idle_secs, 300);
            assert!(lora_adapters.is_empty());
            assert_eq!(lora_dir, None);
        }
        other => panic!("unexpected parsed command: {other:?}"),
    }

    let parsed_defaults =
        crate::cli::args::Cli::try_parse_from(["selfware", "engine", "serve", "/tmp/gemma3.gguf"])
            .expect("`selfware engine serve` defaults must parse cleanly");
    match parsed_defaults.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Serve {
                    model,
                    host,
                    port,
                    ctx_size,
                    kv,
                    device,
                    prefix_cache,
                    no_prefix_cache,
                    prefix_cache_idle_secs,
                    lora_adapters,
                    lora_dir,
                },
        }) => {
            assert_eq!(model, Path::new("/tmp/gemma3.gguf"));
            assert_eq!(host, "127.0.0.1");
            assert_eq!(port, 8787);
            assert_eq!(ctx_size, None);
            assert_eq!(kv, crate::cli::args::EngineKvMode::Auto);
            assert_eq!(device, crate::cli::args::EngineDeviceMode::Auto);
            assert!(prefix_cache);
            assert!(!no_prefix_cache);
            assert_eq!(prefix_cache_idle_secs, 300);
            assert!(lora_adapters.is_empty());
            assert_eq!(lora_dir, None);
        }
        other => panic!("unexpected default serve command: {other:?}"),
    }

    // Explicit opt-out flags: `--no-prefix-cache` and `--prefix-cache=false`.
    let parsed_no_prefix = crate::cli::args::Cli::try_parse_from([
        "selfware",
        "engine",
        "serve",
        "/tmp/gemma3.gguf",
        "--no-prefix-cache",
    ])
    .expect("`selfware engine serve --no-prefix-cache` must parse cleanly");
    match parsed_no_prefix.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Serve {
                    prefix_cache,
                    no_prefix_cache,
                    ..
                },
        }) => {
            assert!(no_prefix_cache);
            assert!(!crate::cli::engine_cmd::resolve_serve_prefix_cache(
                prefix_cache,
                no_prefix_cache,
                false,
                true,
            ));
        }
        other => panic!("unexpected --no-prefix-cache serve command: {other:?}"),
    }

    let parsed_eq_false = crate::cli::args::Cli::try_parse_from([
        "selfware",
        "engine",
        "serve",
        "/tmp/gemma3.gguf",
        "--prefix-cache=false",
    ])
    .expect("`selfware engine serve --prefix-cache=false` must parse cleanly");
    match parsed_eq_false.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Serve {
                    prefix_cache,
                    no_prefix_cache,
                    ..
                },
        }) => {
            assert!(!prefix_cache);
            assert!(!no_prefix_cache);
            assert!(!crate::cli::engine_cmd::resolve_serve_prefix_cache(
                prefix_cache,
                no_prefix_cache,
                true,
                true,
            ));
        }
        other => panic!("unexpected --prefix-cache=false serve command: {other:?}"),
    }

    // Verify resolution precedence: explicit --ctx-size > explicit selfware.toml context_length > GGUF native context > fallback.
    let mut explicit_cfg = crate::config::Config {
        context_length: 131_072,
        ..Default::default()
    };
    explicit_cfg.sources.set(
        "context_length",
        crate::config::ConfigSource::ConfigFile(std::path::PathBuf::from("selfware.toml")),
    );
    assert_eq!(
        crate::cli::engine_cmd::resolve_engine_context_window(
            Some(8_192),
            Some(&explicit_cfg),
            Path::new("model.gguf"),
            Some(65_536),
            4_096,
        ),
        (8_192, true)
    );
    assert_eq!(
        crate::cli::engine_cmd::resolve_engine_context_window(
            None,
            Some(&explicit_cfg),
            Path::new("model.gguf"),
            Some(65_536),
            4_096,
        ),
        (131_072, true)
    );
    let default_cfg = crate::config::Config::default();
    assert_eq!(
        crate::cli::engine_cmd::resolve_engine_context_window(
            None,
            Some(&default_cfg),
            Path::new("model.gguf"),
            Some(65_536),
            4_096,
        ),
        (65_536, false)
    );
    assert_eq!(
        crate::cli::engine_cmd::resolve_engine_context_window(
            None,
            Some(&default_cfg),
            Path::new("model.gguf"),
            Some(0),
            4_096,
        ),
        (4_096, false)
    );

    let parsed_prefix = crate::cli::args::Cli::try_parse_from([
        "selfware",
        "engine",
        "serve",
        "/tmp/gemma3.gguf",
        "--prefix-cache",
        "--prefix-cache-idle-secs",
        "45",
    ])
    .expect("`selfware engine serve --prefix-cache` must parse cleanly");
    match parsed_prefix.command {
        Some(crate::cli::args::Commands::Engine {
            command:
                crate::cli::args::EngineCommands::Serve {
                    prefix_cache,
                    prefix_cache_idle_secs,
                    ..
                },
        }) => {
            assert!(prefix_cache);
            assert_eq!(prefix_cache_idle_secs, 45);
        }
        other => panic!("unexpected prefix-cache serve command: {other:?}"),
    }
}

#[test]
fn probe_local_engine_status_rejects_spoofed_native_stubs_and_checks_boot_fallback_policy() {
    use crate::boot::model::{is_natively_supported_architecture, should_use_in_process_rust_boot};

    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();

    // Spoofed stub claiming native engine + is_stub=true MUST stay StubHarness, and
    // missing neural proof (`neural_inference` omitted + id-only `/v1/models`) MUST stay
    // StandbyNoServer rather than falsely claiming neural inference (PA79 / Rule 3).
    for (health_body, models_body, expected_kind, expected_neural) in [
        (
            r#"{"status":"ok","engine":"selfware-rust-native","engine_kind":"in-process-rust","is_stub":true,"neural_inference":true,"model":"fake"}"#,
            r#"{"object":"list","data":[{"id":"fake","is_stub":true}]}"#,
            EngineKind::StubHarness,
            false,
        ),
        (
            r#"{"status":"ok","engine":"selfware-rust-native","engine_kind":"in-process-rust","is_stub":false,"neural_inference":false,"model":"fake"}"#,
            r#"{"object":"list","data":[{"id":"fake","neural_inference":false}]}"#,
            EngineKind::StubHarness,
            false,
        ),
        (
            r#"{"status":"ok","engine":"selfware-rust-native","model":"no-neural-flag"}"#,
            r#"{"object":"list","data":[{"id":"no-neural-flag"}]}"#,
            EngineKind::StandbyNoServer,
            false,
        ),
        (
            r#"{"status":"ok","engine":"selfware-rust-native","engine_kind":"in-process-rust","neural_inference":true,"is_stub":false,"model":"micro-gemma3"}"#,
            r#"{"object":"list","data":[{"id":"micro-gemma3","owned_by":"selfware-rust-native"}]}"#,
            EngineKind::InProcessRust,
            true,
        ),
    ] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let health_owned = health_body.to_string();
        let models_owned = models_body.to_string();
        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req_buf = [0u8; 512];
                    let n = stream.read(&mut req_buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        &models_owned
                    } else {
                        &health_owned
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let report = probe_local_engine_status(&hw, [port], None, None, Duration::from_millis(250));
        srv.join().unwrap();
        assert_eq!(report.kind, expected_kind, "health={health_body}");
        assert_eq!(
            report.neural_inference, expected_neural,
            "health={health_body}"
        );
    }

    // Boot auto-fallback policy truth table.
    assert!(is_natively_supported_architecture("gemma3"));
    assert!(is_natively_supported_architecture("GEMMA3"));
    assert!(is_natively_supported_architecture("lfm3"));
    assert!(is_natively_supported_architecture("qwen35"));
    assert!(is_natively_supported_architecture("inkling2_loop"));
    assert!(!is_natively_supported_architecture("mistral_unknown"));

    // Explicit SELFWARE_NATIVE_ENGINE=1 wins whenever architecture is natively supported.
    assert!(should_use_in_process_rust_boot(true, false, true, true));
    assert!(should_use_in_process_rust_boot(true, true, true, true));
    // Unsupported architecture never routes to in-process engine.
    assert!(!should_use_in_process_rust_boot(true, false, false, false));
    assert!(!should_use_in_process_rust_boot(false, false, false, false));
    // Zero-outside-component auto-fallback: no llama-server + not forced download + gemma3 => InProcessRust!
    assert!(should_use_in_process_rust_boot(false, false, false, true));
    // Pure-Rust InProcessRust is the first-class default for natively supported architectures
    // even when an external llama-server exists on PATH (unless SELFWARE_USE_LLAMA_SERVER=1
    // or SELFWARE_FORCE_LLAMA_DOWNLOAD=1 overrides it).
    assert!(should_use_in_process_rust_boot(false, false, true, true));
    // Forced llama download defers to download first.
    assert!(!should_use_in_process_rust_boot(false, true, false, true));
}

#[tokio::test]
async fn native_openai_server_serves_micro_gemma3_health_chat_streaming_and_status_probe() {
    use serde_json::{json, Value};

    let gguf_bytes = build_synthetic_micro_gemma3_gguf();
    let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
    std::fs::write(tmp.path(), &gguf_bytes).unwrap();

    let engine = NativeGemma3Engine::load_with_kv(tmp.path(), 64, Some(KvPrecision::Q8_0))
        .expect("load micro Gemma 3 with Q8_0 KV cache");
    assert_eq!(engine.model_id(), "micro-gemma3-unit-test");
    assert_eq!(engine.architecture(), "gemma3");
    assert_eq!(engine.max_context(), 64);

    let handle = spawn_native_openai_server_with_config(
        Box::new(engine),
        "127.0.0.1",
        0,
        NativeServerConfig {
            prefix_cache: false,
            ..NativeServerConfig::default()
        },
    )
    .await
    .expect("spawn native OpenAI HTTP server");
    let port = handle.port();
    assert!(port > 0);

    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .build()
        .expect("loopback http client");

    // 1. GET /health returns 200 with honest neural pure-Rust metadata.
    let health_resp = client
        .get(handle.health_url())
        .send()
        .await
        .expect("GET /health");
    assert_eq!(health_resp.status(), reqwest::StatusCode::OK);
    let health_text = health_resp.text().await.expect("health text");
    assert!(
        crate::boot::model::is_llama_health_json(&health_text),
        "live pure-Rust neural /health must satisfy is_llama_health_json: {health_text}"
    );
    assert!(
        !crate::boot::model::is_stub_health_json(&health_text),
        "live pure-Rust neural /health must never match is_stub_health_json: {health_text}"
    );
    assert!(crate::boot::model::is_boot_server_healthy(port).await);
    assert!(!crate::boot::model::is_stub_server_healthy(port).await);

    let health_json: Value = serde_json::from_str(&health_text).expect("parse health JSON");
    assert_eq!(health_json["status"], "ok");
    assert_eq!(health_json["engine"], "selfware-rust-native");
    assert_eq!(health_json["engine_kind"], "in-process-rust");
    assert_eq!(health_json["neural_inference"], true);
    assert_eq!(health_json["is_stub"], false);
    assert_eq!(health_json["architecture"], "gemma3");
    assert_eq!(health_json["model"], "micro-gemma3-unit-test");

    // 2. Synchronous `probe_local_engine_port` & `probe_local_engine_status` classify as InProcessRust.
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();
    let hw_clone = hw.clone();
    let (live_port, status_report) = tokio::task::spawn_blocking(move || {
        let lp = probe_local_engine_port(port, Duration::from_secs(2));
        let rep = probe_local_engine_status(&hw_clone, [port], None, None, Duration::from_secs(2));
        (lp, rep)
    })
    .await
    .expect("blocking probe task");

    let live_port = live_port.expect("probe_local_engine_port must detect live native server");
    assert!(!live_port.is_stub);
    assert!(live_port.is_in_process_rust);
    assert_eq!(live_port.engine_kind, Some(EngineKind::InProcessRust));
    assert_eq!(
        live_port.engine_label.as_deref(),
        Some("selfware-rust-native")
    );

    assert_eq!(status_report.kind, EngineKind::InProcessRust);
    assert!(status_report.neural_inference);
    assert_eq!(
        status_report.endpoint.as_deref(),
        Some(format!("http://127.0.0.1:{port}/v1").as_str())
    );
    assert_eq!(
        status_report.model_id.as_deref(),
        Some("micro-gemma3-unit-test")
    );

    // 3. POST /v1/chat/completions (stream: false) produces real generated tokens + KV telemetry.
    let unary_resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&json!({
            "model": "micro-gemma3-unit-test",
            "messages": [{"role": "user", "content": "abc"}],
            "max_tokens": 6,
            "temperature": 0.0,
            "stream": false
        }))
        .send()
        .await
        .expect("POST /v1/chat/completions unary");
    assert_eq!(unary_resp.status(), reqwest::StatusCode::OK);
    let unary_json: Value = unary_resp.json().await.expect("parse unary completion");
    assert_eq!(unary_json["object"], "chat.completion");
    assert_eq!(unary_json["choices"][0]["message"]["role"], "assistant");
    let unary_text = unary_json["choices"][0]["message"]["content"]
        .as_str()
        .expect("completion text")
        .to_string();
    let finish_reason = unary_json["choices"][0]["finish_reason"]
        .as_str()
        .expect("finish_reason");
    assert!(
        matches!(finish_reason, "stop" | "length"),
        "unexpected finish_reason: {finish_reason}"
    );
    assert!(unary_json["usage"]["prompt_tokens"].as_u64().unwrap() > 0);
    assert!(unary_json["usage"]["completion_tokens"].as_u64().unwrap() > 0);
    assert!(
        unary_json["timings"]["kv_allocated_bytes"]
            .as_u64()
            .unwrap()
            > 0,
        "expected non-zero kv_allocated_bytes telemetry, got {}",
        unary_json["timings"]
    );

    // Verify KV cache memory was reclaimed right after the request completed.
    let post_health: Value = client
        .get(handle.health_url())
        .send()
        .await
        .expect("post-request GET /health")
        .json()
        .await
        .expect("post-request health JSON");
    assert_eq!(
        post_health["kv_cache"]["allocated_bytes"].as_u64(),
        Some(0),
        "KV cache must be reset and shrunk to 0 bytes between requests"
    );

    // 4. POST /v1/chat/completions (stream: true) emits real SSE chunks + timings + [DONE].
    let sse_resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&json!({
            "model": "micro-gemma3-unit-test",
            "messages": [{"role": "user", "content": "abc"}],
            "max_tokens": 6,
            "temperature": 0.0,
            "stream": true
        }))
        .send()
        .await
        .expect("POST /v1/chat/completions stream");
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);
    let content_type = sse_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/event-stream"),
        "expected SSE content-type, got {content_type}"
    );

    let sse_raw = sse_resp.text().await.expect("read SSE response");
    let data_lines: Vec<&str> = sse_raw
        .lines()
        .filter_map(|line| {
            line.strip_prefix("data:")
                .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
        })
        .collect();
    assert!(
        data_lines.len() >= 3,
        "expected role + content + finish + [DONE] SSE lines, got {data_lines:?}"
    );
    assert_eq!(*data_lines.last().unwrap(), "[DONE]");

    let mut streamed_text = String::new();
    let mut saw_terminal = false;
    for line in &data_lines[1..data_lines.len() - 1] {
        let chunk: Value = serde_json::from_str(line).expect("parse SSE JSON chunk");
        assert_eq!(chunk["object"], "chat.completion.chunk");
        if let Some(piece) = chunk["choices"][0]["delta"]["content"].as_str() {
            streamed_text.push_str(piece);
        }
        if let Some(fr) = chunk["choices"][0]["finish_reason"].as_str() {
            saw_terminal = true;
            assert!(
                matches!(fr, "stop" | "length"),
                "unexpected SSE finish_reason: {fr}"
            );
            assert!(chunk["usage"]["completion_tokens"].as_u64().unwrap() > 0);
            assert!(chunk["timings"]["kv_allocated_bytes"].as_u64().unwrap() > 0);
        }
    }
    assert!(
        saw_terminal,
        "expected terminal SSE chunk with finish_reason and timings"
    );
    assert_eq!(
        streamed_text, unary_text,
        "greedy SSE stream must match non-streaming completion text"
    );

    drop(client);

    // 5. shutdown() cleanly terminates the listener (immune to both BSD/macOS
    //    TIME_WAIT on server-closed SSE sockets and concurrent test `127.0.0.1:0`
    //    ephemeral port recycling).
    let expected_model_id = handle.model_id().to_string();
    let health_url = handle.health_url();
    handle.shutdown().await;

    let check_client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(250))
        .build()
        .expect("post-shutdown HTTP client");
    if let Ok(resp) = check_client.get(&health_url).send().await {
        if let Ok(val) = resp.json::<Value>().await {
            assert_ne!(
                val["model"].as_str(),
                Some(expected_model_id.as_str()),
                "native server on port {port} must not still answer /health after shutdown()"
            );
        }
    }

    let post_shutdown = tokio::task::spawn_blocking(move || {
        probe_local_engine_status(&hw, [port], None, None, Duration::from_millis(200))
    })
    .await
    .expect("post-shutdown probe");
    assert_ne!(post_shutdown.kind, EngineKind::InProcessRust);

    // 6. Default `spawn_native_openai_server` (prefix_cache = true by default)
    //    retains KV prefix state across turns on NativeGemma3Engine.
    let default_engine = NativeGemma3Engine::load_with_kv(tmp.path(), 64, Some(KvPrecision::Q8_0))
        .expect("load micro Gemma 3 for default prefix cache check");
    let default_handle = spawn_native_openai_server(Box::new(default_engine), "127.0.0.1", 0)
        .await
        .expect("spawn default native OpenAI HTTP server");
    assert!(default_handle.prefix_cache_enabled());
    let default_client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .build()
        .expect("loopback default client");
    let first_resp = default_client
        .post(format!("{}/chat/completions", default_handle.base_url()))
        .json(&json!({
            "model": "micro-gemma3-unit-test",
            "messages": [{"role": "user", "content": "abc"}],
            "max_tokens": 4,
            "temperature": 0.0,
            "stream": false
        }))
        .send()
        .await
        .expect("POST /v1/chat/completions default config");
    assert_eq!(first_resp.status(), reqwest::StatusCode::OK);
    let retained_health: Value = default_client
        .get(default_handle.health_url())
        .send()
        .await
        .expect("GET /health default config")
        .json()
        .await
        .expect("parse retained health JSON");
    assert_eq!(retained_health["prefix_cache"]["enabled"], true);
    assert!(
        retained_health["prefix_cache"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0)
            > 0,
        "expected retained cached_tokens > 0 with default prefix_cache=true, got {}",
        retained_health["prefix_cache"]
    );
    assert!(
        retained_health["kv_cache"]["allocated_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0,
        "expected retained kv_cache.allocated_bytes > 0 with default prefix_cache=true, got {}",
        retained_health["kv_cache"]
    );
    default_handle.shutdown().await;
}

#[test]
fn probe_local_engine_status_rejects_bare_health_without_model_and_stub_models_list() {
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();

    // 1. Bare `{"status":"ok"}` on `/health` + 404 on `/v1/models` -> StandbyNoServer, neural_inference=false!
    let bare_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let bare_port = bare_listener.local_addr().unwrap().port();
    let bare_srv = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = bare_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    let body = r#"{"status":"ok"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let bare_rep =
        probe_local_engine_status(&hw, [bare_port], None, None, Duration::from_millis(250));
    bare_srv.join().unwrap();
    assert_eq!(bare_rep.kind, EngineKind::StandbyNoServer);
    assert!(!bare_rep.neural_inference);
    assert!(bare_rep.endpoint.is_none());
    assert!(bare_rep.model_id.is_none());
    assert!(!bare_rep.detail.contains("serving `unknown`"));

    // 2. `/health` omits `is_stub` (`{"status":"ok"}`), while `/v1/models` advertises `is_stub: true`
    // -> MUST classify as `StubHarness` with `neural_inference: false`!
    let hidden_stub_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let hidden_stub_port = hidden_stub_listener.local_addr().unwrap().port();
    let hidden_stub_srv = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = hidden_stub_listener.accept() {
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","is_stub":true,"neural_inference":false,"data":[{"id":"boot-assistant","is_stub":true}]}"#
                } else {
                    r#"{"status":"ok"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let hidden_stub_rep = probe_local_engine_status(
        &hw,
        [hidden_stub_port],
        None,
        None,
        Duration::from_millis(250),
    );
    hidden_stub_srv.join().unwrap();
    assert_eq!(hidden_stub_rep.kind, EngineKind::StubHarness);
    assert!(!hidden_stub_rep.neural_inference);
}

#[test]
fn cuda_driver_version_routing_and_multi_gpu_execution_plans() {
    use crate::engine::hardware_probe::decode_nvml_cuda_driver_version;
    use crate::engine::runtime_catalog::{
        append_env_search_paths, discover_cuda_toolkit_lib_dirs_from_sources,
        min_cuda_version_for_pack, select_runtime_pack_for_hardware,
    };

    // 1. NVML integer CUDA version decoding & `min_cuda_version_for_pack` catalog coverage.
    assert_eq!(decode_nvml_cuda_driver_version(0), None);
    assert_eq!(decode_nvml_cuda_driver_version(-1), None);
    assert_eq!(decode_nvml_cuda_driver_version(11080), Some((11, 8)));
    assert_eq!(decode_nvml_cuda_driver_version(12040), Some((12, 4)));
    assert_eq!(decode_nvml_cuda_driver_version(12080), Some((12, 8)));
    assert_eq!(decode_nvml_cuda_driver_version(13050), Some((13, 5)));

    for pack in RUNTIME_PACKS {
        let min_ver = min_cuda_version_for_pack(pack);
        if pack.backend == AcceleratorBackend::NvidiaCuda {
            assert!(
                min_ver.is_some(),
                "every NvidiaCuda pack must declare min CUDA version: {}",
                pack.archive_name
            );
            if pack.archive_name.contains("cuda-13.5") {
                assert_eq!(min_ver, Some((13, 5)));
            } else if pack.archive_name.contains("cuda13") {
                assert_eq!(min_ver, Some((13, 0)));
            } else if pack.archive_name.contains("cuda-12.8") {
                assert_eq!(min_ver, Some((12, 8)));
            } else if pack.archive_name.contains("cuda-12.4") {
                assert_eq!(min_ver, Some((12, 4)));
            } else if pack.archive_name.contains("cuda12") {
                assert_eq!(min_ver, Some((12, 0)));
            }
        } else {
            assert_eq!(min_ver, None);
        }
    }

    // 2. PC with CUDA 11.8 driver + Vulkan available -> routes from incompatible `cuda-12.8` /
    //    `cuda-12.4` pack to `Vulkan` (`gpu_layers = 99`) with an honest diagnostic note!
    let hw_cuda118_vk = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Xeon","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[11,8],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"RTX 3090","vram_total_mb":24576,"vram_free_mb":22500,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"}]}"#,
    )
    .unwrap();
    assert_eq!(hw_cuda118_vk.cuda_driver_version, Some((11, 8)));

    let plan_cuda118_vk = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini.gguf"),
        8787,
        32_768,
        &hw_cuda118_vk,
        None,
        true, // even with prefer_strata_ipc=true, Strata cuda12 is rejected on CUDA 11.8!
    )
    .unwrap();
    assert_eq!(plan_cuda118_vk.family, RuntimeFamily::LlamaUpstream);
    assert_eq!(plan_cuda118_vk.backend, AcceleratorBackend::Vulkan);
    assert_eq!(plan_cuda118_vk.gpu_layers, 99);
    assert!(plan_cuda118_vk
        .server_args
        .windows(2)
        .any(|w| w == ["-ngl", "99"]));
    assert!(
        plan_cuda118_vk.notes.iter().any(|n| n.contains(
            "CUDA driver 11.8 is older than prebuilt pack requirement CUDA 12.8; routing to vulkan"
        )),
        "expected honest CUDA->Vulkan fallback note, got {:?}",
        plan_cuda118_vk.notes
    );

    // Windows CUDA 11.8 + Vulkan available -> routes `cuda-12.4` to Windows `Vulkan` (`gpu_layers = 99`).
    let mut hw_win_cuda118_vk = hw_cuda118_vk.clone();
    hw_win_cuda118_vk.os = "windows".into();
    let plan_win_cuda118_vk = plan_cohort_execution(
        BONSAI_27B_MODEL_ID,
        Path::new("C:/models/Bonsai.gguf"),
        8787,
        32_768,
        &hw_win_cuda118_vk,
        None,
        false,
    )
    .unwrap();
    assert_eq!(plan_win_cuda118_vk.backend, AcceleratorBackend::Vulkan);
    assert_eq!(plan_win_cuda118_vk.gpu_layers, 99);
    assert!(plan_win_cuda118_vk.notes.iter().any(|n| n.contains(
        "CUDA driver 11.8 is older than prebuilt pack requirement CUDA 12.4; routing to vulkan"
    )));

    // 3. PC with CUDA 11.8 driver + NO Vulkan -> routes cleanly to CPU pack (`gpu_layers = 0`)
    //    instead of crashing on `cuda-12.8`!
    let mut hw_cuda118_no_vk = hw_cuda118_vk.clone();
    hw_cuda118_no_vk.vulkan_available = false;
    let plan_cuda118_cpu = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini.gguf"),
        8787,
        32_768,
        &hw_cuda118_no_vk,
        None,
        false,
    )
    .unwrap();
    assert_eq!(plan_cuda118_cpu.backend, AcceleratorBackend::CpuX86Avx2);
    assert_eq!(plan_cuda118_cpu.gpu_layers, 0);
    assert!(!plan_cuda118_cpu.server_args.iter().any(|a| a == "-ngl"));
    assert!(plan_cuda118_cpu
        .server_args
        .iter()
        .any(|a| a == "--no-repack"));
    assert!(
        plan_cuda118_cpu.notes.iter().any(|n| n.contains(
            "CUDA driver 11.8 is older than prebuilt pack requirement CUDA 12.8; routing to cpu-x86-avx2"
        )),
        "expected honest CUDA->CPU fallback note, got {:?}",
        plan_cuda118_cpu.notes
    );

    // 4. PC with CUDA 12.8 driver -> selects `NvidiaCuda` pack as expected!
    let mut hw_cuda128 = hw_cuda118_vk.clone();
    hw_cuda128.cuda_driver_version = Some((12, 8));
    let (sel_128, note_128) = select_runtime_pack_for_hardware(
        RuntimeFamily::LlamaUpstream,
        &hw_cuda128,
        AcceleratorBackend::NvidiaCuda,
    );
    assert_eq!(
        sel_128.map(|p| p.backend),
        Some(AcceleratorBackend::NvidiaCuda)
    );
    assert!(note_128.is_none());
    let plan_cuda128 = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini.gguf"),
        8787,
        32_768,
        &hw_cuda128,
        None,
        false,
    )
    .unwrap();
    assert_eq!(plan_cuda128.backend, AcceleratorBackend::NvidiaCuda);
    assert_eq!(plan_cuda128.gpu_layers, 99);

    // 5. Heterogeneous dual-CUDA PC (GPU 0 = GTX 1060 6 GiB, GPU 1 = RTX 4090 24 GiB) running
    //    Bonsai-27B (~7.6 GiB) -> selects `--main-gpu 1 --split-mode none`!
    let hw_hetero_dual = HardwareProfile::from_json_str(
        r#"{"os":"windows","arch":"x86_64","cpu_brand":"Core i9","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[12,8],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"GTX 1060 6GB","vram_total_mb":6144,"vram_free_mb":5500,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_61"},{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22500,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
    )
    .unwrap();
    assert_eq!(hw_hetero_dual.nvidia_gpus_indexed().len(), 2);
    assert_eq!(
        hw_hetero_dual.primary_gpu().map(|g| g.name.as_str()),
        Some("RTX 4090")
    );
    assert_eq!(hw_hetero_dual.best_single_nvidia_gpu_for(7_600), Some(1));

    for os_name in ["windows", "linux"] {
        let mut hw_case = hw_hetero_dual.clone();
        hw_case.os = os_name.into();
        let hetero_plan = plan_cohort_execution(
            BONSAI_27B_MODEL_ID,
            Path::new("/tmp/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"),
            8787,
            32_768,
            &hw_case,
            None,
            false,
        )
        .unwrap();
        assert_eq!(hetero_plan.gpu_layers, 99);
        assert!(
            hetero_plan
                .server_args
                .windows(4)
                .any(|w| w == ["--main-gpu", "1", "--split-mode", "none"]),
            "heterogeneous dual-GPU on {os_name} must pin `--main-gpu 1 --split-mode none`, got: {:?}",
            hetero_plan.server_args
        );
        assert!(!hetero_plan
            .server_args
            .iter()
            .any(|a| a == "--tensor-split"));
    }

    // Also verify `primary_gpu()` prefers measured free discrete VRAM over busy larger total VRAM.
    let hw_busy_primary = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"Busy 24GB","vram_total_mb":24576,"vram_free_mb":2000,"vram_free_measured":true,"unified_memory":false},{"vendor":"Nvidia","name":"Idle 12GB","vram_total_mb":12288,"vram_free_mb":11500,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    assert_eq!(
        hw_busy_primary.primary_gpu().map(|g| g.name.as_str()),
        Some("Idle 12GB")
    );

    // 6. Dual 12 GiB RTX 3060 PC (`2x 11 GiB` free = `22 GiB` pooled) running Inkling-2-Mini
    //    (~11.2 GiB at 64k ctx, where neither 11 GiB card fits alone) -> selects
    //    `--main-gpu 0 --split-mode layer --tensor-split 11000,11000`!
    let hw_dual_3060 = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[12,8],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"RTX 3060 #0","vram_total_mb":12288,"vram_free_mb":11000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"},{"vendor":"Nvidia","name":"RTX 3060 #1","vram_total_mb":12288,"vram_free_mb":11000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_86"}]}"#,
    )
    .unwrap();
    assert_eq!(hw_dual_3060.usable_discrete_vram_mb(), 22_000);
    assert_eq!(hw_dual_3060.best_single_nvidia_gpu_for(11_200), None);

    let pooled_plan = plan_cohort_execution(
        INKLING_2_MINI_MODEL_ID,
        Path::new("/tmp/Inkling-2-Mini.gguf"),
        8787,
        65_536, // spec_req_mb at 64k ctx > 11,000 MiB, so neither 11,000 MiB card fits alone!
        &hw_dual_3060,
        None,
        false,
    )
    .unwrap();
    assert_eq!(pooled_plan.backend, AcceleratorBackend::NvidiaCuda);
    assert_eq!(pooled_plan.gpu_layers, 99);
    assert!(
        pooled_plan.server_args.windows(6).any(|w| {
            w == [
                "--main-gpu",
                "0",
                "--split-mode",
                "layer",
                "--tensor-split",
                "11000,11000",
            ]
        }),
        "expected pooled layer split across 2x RTX 3060, got: {:?}",
        pooled_plan.server_args
    );

    // 7. Side-by-side CUDA Toolkit discovery (`v11.8` + `v12.4` + `v12.8` + `v13.0`) & safe env append.
    let tmp = tempfile::tempdir().expect("tempdir");
    let win_root = tmp.path().join("win_cuda");
    let win_v118_bin = win_root.join("v11.8").join("bin");
    let win_v124_bin = win_root.join("v12.4").join("bin");
    let win_v128_bin = win_root.join("v12.8").join("bin");
    let win_v130_bin = win_root.join("v13.0").join("bin");
    for d in [&win_v118_bin, &win_v124_bin, &win_v128_bin, &win_v130_bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    // Even if `CUDA_PATH` points to `v11.8`, `min_major = Some(12)` picks `v12.8\bin` then `v12.4\bin`!
    let win_found = discover_cuda_toolkit_lib_dirs_from_sources(
        "windows",
        Some(12),
        &[("CUDA_PATH".into(), win_root.join("v11.8"))],
        std::slice::from_ref(&win_root),
    );
    assert_eq!(win_found, vec![win_v128_bin.clone(), win_v124_bin.clone()]);

    let linux_root = tmp.path().join("usr_local");
    let lin_118 = linux_root.join("cuda-11.8").join("lib64");
    let lin_128 = linux_root.join("cuda-12.8").join("lib64");
    let lin_130 = linux_root.join("cuda-13.0").join("lib64");
    for d in [&lin_118, &lin_128, &lin_130] {
        std::fs::create_dir_all(d).unwrap();
    }
    let lin_found = discover_cuda_toolkit_lib_dirs_from_sources(
        "linux",
        Some(12),
        &[("CUDA_HOME".into(), linux_root.join("cuda-13.0"))],
        std::slice::from_ref(&linux_root),
    );
    assert_eq!(lin_found, vec![lin_128.clone()]);

    // Empty `LD_LIBRARY_PATH` must NEVER get a leading `:` (which ld.so treats as CWD `.`).
    let posix_cuda_dirs = vec![std::path::PathBuf::from("/usr/local/cuda-12.8/lib64")];
    let merged_empty = append_env_search_paths(Some(""), &posix_cuda_dirs, ':').unwrap();
    assert!(!merged_empty.starts_with(':'));
    assert_eq!(merged_empty, "/usr/local/cuda-12.8/lib64");

    let merged_existing =
        append_env_search_paths(Some("/usr/lib/x86_64-linux-gnu"), &posix_cuda_dirs, ':').unwrap();
    assert_eq!(
        merged_existing,
        "/usr/lib/x86_64-linux-gnu:/usr/local/cuda-12.8/lib64"
    );

    // Windows `;` PATH merging handles drive-letter colons (`C:\` / `D:\`) cleanly across OSes.
    let merged_win = append_env_search_paths(Some(""), &win_found, ';').unwrap();
    assert!(!merged_win.starts_with(';'));
    assert_eq!(
        merged_win,
        format!("{};{}", win_v128_bin.display(), win_v124_bin.display())
    );
}

#[test]
fn resolve_auto_kv_plan_with_provenance_rejects_shrink_when_context_explicit() {
    use crate::engine::kv_cache::{resolve_auto_kv_plan_with_provenance, KvLayerSpec};

    let specs: Vec<KvLayerSpec> = (0..24)
        .map(|l| KvLayerSpec::full_attention(l, 8, 128))
        .collect();
    let weight_bytes = 2 * 1024 * 1024 * 1024; // 2 GiB

    // Unpinned (`context_explicit = false`) auto-caps cleanly on a 3 GiB host.
    let unpinned =
        resolve_auto_kv_plan_with_provenance(3_072, weight_bytes, true, &specs, 262_144, false)
            .expect("unpinned context should auto-cap safely");
    assert!(unpinned.effective_context < 262_144);

    // Explicit (`context_explicit = true`) refuses silent shrink and names max fitting context + options.
    let err =
        resolve_auto_kv_plan_with_provenance(3_072, weight_bytes, true, &specs, 262_144, true)
            .expect_err("explicit context_length must error instead of silently shrinking");
    let msg = err.to_string();
    assert!(msg.contains("262144"), "{msg}");
    assert!(msg.contains("--ctx-size"), "{msg}");
    assert!(msg.contains("RotatedQ4_0"), "{msg}");
}

#[test]
fn cuda_and_amd_unmeasured_free_vram_report_zero_usable_and_never_outrank_measured_fit() {
    use crate::engine::gpu_amd_mlir::{AmdDeviceInfo, AmdGpuArch};
    use crate::engine::gpu_cuda::{rank_cuda_devices, CudaDeviceInfo};

    let gib = 1024u64 * 1024 * 1024;
    let measured_12g = CudaDeviceInfo {
        ordinal: 0,
        name: "NVIDIA GeForce RTX 3060".into(),
        total_mem_bytes: 12 * gib,
        free_mem_bytes: 10 * gib,
        free_mem_measured: true,
        driver_cuda_version: Some((12, 6)),
        pci_bus_id: 1,
        pci_device_id: 0,
        sm_major: 8,
        sm_minor: 6,
        multiprocessor_count: 28,
        warp_size: 32,
        max_threads_per_block: 1024,
        max_grid_dim_x: 2_147_483_647,
        max_shared_mem_per_block: 101_376,
        nvrtc_available: true,
        supports_dp4a: true,
        supports_fp8: false,
        supports_blackwell: false,
    };
    let unmeasured_24g = CudaDeviceInfo {
        ordinal: 1,
        name: "NVIDIA GeForce RTX 4090".into(),
        total_mem_bytes: 24 * gib,
        free_mem_bytes: 24 * gib,
        free_mem_measured: false,
        driver_cuda_version: Some((12, 6)),
        pci_bus_id: 2,
        pci_device_id: 0,
        sm_major: 8,
        sm_minor: 9,
        multiprocessor_count: 128,
        warp_size: 32,
        max_threads_per_block: 1024,
        max_grid_dim_x: 2_147_483_647,
        max_shared_mem_per_block: 101_376,
        nvrtc_available: true,
        supports_dp4a: true,
        supports_fp8: true,
        supports_blackwell: false,
    };
    assert_eq!(measured_12g.usable_vram_bytes(), 10 * gib);
    assert_eq!(unmeasured_24g.usable_vram_bytes(), 0);

    let ranked =
        rank_cuda_devices(&[measured_12g, unmeasured_24g], (6 * gib) as usize, None).unwrap();
    assert_eq!(
        ranked,
        vec![0, 1],
        "measured 12 GiB card that fits must outrank unmeasured 24 GiB card"
    );

    let amd_unmeasured = AmdDeviceInfo {
        ordinal: 0,
        name: "AMD Radeon RX 7900 XTX".into(),
        gcn_arch_name: "gfx1100".into(),
        arch: AmdGpuArch::Gfx1100,
        total_mem_bytes: 24 * gib,
        free_mem_bytes: 0,
        free_mem_measured: false,
        compute_units: 96,
        wavefront_size: 32,
        max_threads_per_block: 1024,
        max_grid_dim_x: 65_535,
        can_map_host_memory: false,
    };
    assert_eq!(amd_unmeasured.usable_vram_bytes(), 0);

    let mut amd_measured = amd_unmeasured;
    amd_measured.free_mem_bytes = 18 * gib;
    amd_measured.free_mem_measured = true;
    assert_eq!(amd_measured.usable_vram_bytes(), 18 * gib);
}

#[test]
fn metal_single_cb_state_budget_rejects_unmeasured_and_exhausted_working_set() {
    use crate::engine::compute_backend::metal_single_cb_state_budget_bytes;

    let weights = 2 * 1024 * 1024 * 1024u64; // 2 GiB

    // Unmeasured working set (`0` bytes) must NEVER invent a 4 GiB budget.
    assert_eq!(metal_single_cb_state_budget_bytes(0, weights), None);
    assert_eq!(metal_single_cb_state_budget_bytes(0, 0), None);

    // Exhausted working set (`<= weight_bytes`) must NEVER floor up to 64 MiB.
    assert_eq!(metal_single_cb_state_budget_bytes(weights, weights), None);
    assert_eq!(
        metal_single_cb_state_budget_bytes(weights - 1, weights),
        None
    );
    assert_eq!(
        metal_single_cb_state_budget_bytes(weights + 1, weights),
        None
    );

    // Positive measured remainder allocates 70% of remaining working set with no artificial floor.
    let working_set = weights + 1_000_000_000;
    assert_eq!(
        metal_single_cb_state_budget_bytes(working_set, weights),
        Some(700_000_000)
    );
}

#[tokio::test]
async fn native_server_health_dynamically_reflects_runtime_gpu_fallback_to_cpu_simd() {
    use crate::engine::kv_cache::{KvCacheStats, KvPrecision};
    use crate::engine::native_server::{
        spawn_native_openai_server, NativeCausalModel, NativeStreamResult,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct FallbackMockModel {
        fell_back: Arc<AtomicBool>,
    }

    impl NativeCausalModel for FallbackMockModel {
        fn model_id(&self) -> &str {
            "fallback-mock-model"
        }
        fn architecture(&self) -> &str {
            "gemma3"
        }
        fn cpu_isa(&self) -> CpuIsa {
            CpuIsa::Scalar
        }
        fn compute_backend(&self) -> ComputeBackendKind {
            if self.fell_back.load(Ordering::Acquire) {
                ComputeBackendKind::CpuSimd
            } else {
                ComputeBackendKind::AppleMetal
            }
        }
        fn max_context(&self) -> usize {
            4096
        }
        fn kv_stats(&self) -> KvCacheStats {
            KvCacheStats {
                precision: KvPrecision::RotatedQ4_0,
                seq_len: 0,
                max_context: 4096,
                allocated_bytes: 0,
                logical_f32_bytes: 0,
                swa_saved_bytes: 0,
                compression_ratio: 1.0,
                pages_allocated: 0,
                recurrent_state_bytes: 0,
            }
        }
        fn generate_streaming(
            &mut self,
            _prompt: &str,
            _max_tokens: usize,
            _temperature: f32,
            _top_k: usize,
            _top_p: f32,
            _seed: u64,
            on_piece: &mut dyn FnMut(&str) -> bool,
        ) -> anyhow::Result<NativeStreamResult> {
            // Simulate first runtime GPU matvec dispatch failing and latching CPU SIMD fallback.
            self.fell_back.store(true, Ordering::Release);
            let _ = on_piece("ok");
            Ok(NativeStreamResult {
                text: "ok".to_string(),
                token_ids: vec![1],
                prompt_tokens: 2,
                prefill_ms: 1.0,
                decode_ms: 1.0,
                prompt_tps: 2000.0,
                decode_tps: 1000.0,
                finish_reason: "stop".to_string(),
                kv_stats: self.kv_stats(),
            })
        }
        fn reset_kv(&mut self) {}
    }

    let fell_back = Arc::new(AtomicBool::new(false));
    let handle = spawn_native_openai_server(
        Box::new(FallbackMockModel {
            fell_back: Arc::clone(&fell_back),
        }),
        "127.0.0.1",
        0,
    )
    .await
    .expect("spawn fallback test server");

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // Before any turn, `/health` and `handle.compute_backend()` report `apple-metal`.
    assert_eq!(handle.compute_backend(), ComputeBackendKind::AppleMetal);
    let pre_health: serde_json::Value = client
        .get(handle.health_url())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pre_health["compute_backend"], "apple-metal");
    assert!(
        pre_health.get("max_context").is_none(),
        "FallbackMockModel using trait default must omit unmeasured max_context: {pre_health}"
    );

    // Trigger a turn that latches runtime GPU -> CPU fallback.
    let resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&serde_json::json!({
            "model": "fallback-mock-model",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 4,
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    // `/health` and `handle.compute_backend()` must dynamically report `cpu-simd`, NOT stale `apple-metal`.
    assert_eq!(handle.compute_backend(), ComputeBackendKind::CpuSimd);
    let post_health: serde_json::Value = client
        .get(handle.health_url())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(post_health["compute_backend"], "cpu-simd");

    // Reset mock back to AppleMetal and verify a STREAMING (`stream: true`) turn that falls
    // back to CPU during generation snapshots post-fallback `cpu-simd` in BOTH HTTP response
    // headers AND the terminal SSE `execution_attribution` payload (never stale `apple-metal`).
    fell_back.store(false, Ordering::Release);
    let stream_resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&serde_json::json!({
            "model": "fallback-mock-model",
            "messages": [{"role": "user", "content": "hi stream"}],
            "max_tokens": 4,
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        stream_resp
            .headers()
            .get("x-selfware-compute-backend")
            .and_then(|v| v.to_str().ok()),
        Some("cpu-simd"),
        "streaming HTTP headers must reflect post-fallback cpu-simd backend"
    );
    let sse_body = stream_resp.text().await.unwrap();
    assert!(
        sse_body.contains("\"compute_backend\":\"cpu-simd\""),
        "terminal SSE chunk must carry post-fallback cpu-simd execution_attribution: {sse_body}"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn strict_json_schema_response_format_rejects_extra_properties_on_native_server() {
    struct ExtraKeyJsonMockModel;
    impl NativeCausalModel for ExtraKeyJsonMockModel {
        fn model_id(&self) -> &str {
            "strict-json-mock"
        }
        fn architecture(&self) -> &str {
            "gemma3"
        }
        fn cpu_isa(&self) -> CpuIsa {
            CpuIsa::Scalar
        }
        fn max_context(&self) -> usize {
            4096
        }
        fn kv_stats(&self) -> KvCacheStats {
            KvCacheStats {
                precision: KvPrecision::RotatedQ4_0,
                seq_len: 0,
                max_context: 4096,
                allocated_bytes: 0,
                logical_f32_bytes: 0,
                swa_saved_bytes: 0,
                compression_ratio: 1.0,
                pages_allocated: 0,
                recurrent_state_bytes: 0,
            }
        }
        fn generate_streaming(
            &mut self,
            prompt: &str,
            _max_tokens: usize,
            _temperature: f32,
            _top_k: usize,
            _top_p: f32,
            _seed: u64,
            on_piece: &mut dyn FnMut(&str) -> bool,
        ) -> anyhow::Result<NativeStreamResult> {
            let text = if prompt.contains("EMIT_CLEAN") {
                r#"{"city":"Lisbon","country":"Portugal","temperature":19}"#
            } else {
                r#"{"city":"Lisbon","country":"Portugal","temperature":19,"extra_prop":"forbidden"}"#
            };
            let _ = on_piece(text);
            Ok(NativeStreamResult {
                text: text.to_string(),
                token_ids: vec![1, 2, 3],
                prompt_tokens: 4,
                prefill_ms: 1.0,
                decode_ms: 1.0,
                prompt_tps: 1000.0,
                decode_tps: 1000.0,
                finish_reason: "stop".to_string(),
                kv_stats: self.kv_stats(),
            })
        }
        fn reset_kv(&mut self) {}
    }

    let handle = spawn_native_openai_server(Box::new(ExtraKeyJsonMockModel), "127.0.0.1", 0)
        .await
        .expect("spawn strict json server");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let schema_rf = serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "city_report",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "city": {"type": "string"},
                    "country": {"type": "string"},
                    "temperature": {"type": "integer"}
                },
                "required": ["city", "country", "temperature"],
                "additionalProperties": false
            }
        }
    });

    // 1. Extra property -> HTTP 422 Unprocessable Entity (`structured_json_schema_violation`).
    let bad_resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&serde_json::json!({
            "model": "strict-json-mock",
            "messages": [{"role": "user", "content": "EMIT_EXTRA"}],
            "response_format": schema_rf,
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    let bad_body: serde_json::Value = bad_resp.json().await.unwrap();
    assert_eq!(
        bad_body["error"]["code"],
        "structured_json_schema_violation"
    );

    // 2. Exact required shape -> HTTP 200 OK.
    let ok_resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&serde_json::json!({
            "model": "strict-json-mock",
            "messages": [{"role": "user", "content": "EMIT_CLEAN"}],
            "response_format": schema_rf,
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    handle.shutdown().await;
}

#[cfg(target_os = "macos")]
#[test]
fn gpu_compute_executor_runtime_fallback_latches_on_matvec_error() {
    if !MetalComputeBackend::is_available() {
        return;
    }
    let slab = vec![0u8; 256];
    // SAFETY: `slab` lives for the test duration and `is_mmap == false` copies into shared memory.
    let exec = unsafe {
        GpuComputeExecutor::try_open_for_weights(ComputeDevicePreference::Metal, &slab, false)
    }
    .expect("open Metal executor")
    .expect("Metal executor present");

    assert!(!exec.has_runtime_fallback());
    let x = vec![1.0f32; 32];
    let mut out = vec![0.0f32; 4];
    // Out-of-bounds byte_offset triggers a runtime matvec error and MUST latch fallback.
    assert!(exec
        .matvec_quant(GgmlType::F32, 1024, 4, 32, &x, &mut out)
        .is_err());
    assert!(exec.has_runtime_fallback());
}

#[tokio::test]
async fn strata_ready_banner_rejects_missing_or_undercut_max_context() {
    use tokio::io::AsyncWriteExt;

    // 1. Bare `READY` with no integer `max_context` must fail and leave `is_ready() == false`.
    {
        let (client_in, _server_in) = tokio::io::duplex(1024);
        let (mut server_out, client_out) = tokio::io::duplex(1024);
        let mut transport = StrataIpcTransport::new(client_in, client_out);
        server_out.write_all(b"READY stop hold\n").await.unwrap();
        let err = transport
            .wait_ready(Duration::from_secs(1))
            .await
            .expect_err("READY without max_context must be rejected");
        assert!(
            err.to_string().contains("max_context"),
            "unexpected error: {err}"
        );
        assert!(!transport.is_ready());
        assert_eq!(transport.banner().max_context, None);
    }

    // 2. `READY` with `max_context` below planned `min_context` must fail and leave `is_ready() == false`.
    {
        let (client_in, _server_in) = tokio::io::duplex(1024);
        let (mut server_out, client_out) = tokio::io::duplex(1024);
        let mut transport = StrataIpcTransport::new(client_in, client_out);
        server_out.write_all(b"READY 8192 stop\n").await.unwrap();
        let err = transport
            .wait_ready_with_min_context(Duration::from_secs(1), Some(32_768))
            .await
            .expect_err("undercut max_context must be rejected");
        assert!(
            err.to_string().contains("8192") && err.to_string().contains("32768"),
            "unexpected error: {err}"
        );
        assert!(!transport.is_ready());
        assert_eq!(transport.banner().max_context, Some(8_192));
    }

    // 3. `READY` meeting `min_context` marks transport ready and records `max_context`.
    {
        let (client_in, _server_in) = tokio::io::duplex(1024);
        let (mut server_out, client_out) = tokio::io::duplex(1024);
        let mut transport = StrataIpcTransport::new(client_in, client_out);
        server_out
            .write_all(b"READY 32768 stop hold holdb\n")
            .await
            .unwrap();
        let banner = transport
            .wait_ready_with_min_context(Duration::from_secs(1), Some(32_768))
            .await
            .expect("matching max_context must succeed");
        assert_eq!(banner.max_context, Some(32_768));
        assert!(transport.is_ready());
    }
}

#[test]
fn clamp_memory_to_cgroup_preserves_measured_host_avail_when_cgroup_usage_is_zero() {
    use crate::engine::hardware_probe::clamp_memory_to_cgroup;

    let gib = 1024u64 * 1024 * 1024;
    // Measured host (64 GiB total, 12 GiB free) inside a 16 GiB cgroup whose
    // free and rss counters both read 0: total clamps to 16 GiB, host free RAM
    // (12 GiB) and measured=true stay intact (never zeroed to 0 MiB free).
    assert_eq!(
        clamp_memory_to_cgroup(64 * gib, 12 * gib, 52 * gib, 16 * gib, 0, 0),
        (16_384, 12_288, true)
    );
    // Unmeasured host (avail=0, used=0) with cgroup limit and free=0, rss=0 stays unmeasured.
    assert_eq!(
        clamp_memory_to_cgroup(64 * gib, 0, 0, 16 * gib, 0, 0),
        (16_384, 0, false)
    );
    // 2 GiB container on 64 GiB host with 50 GiB free host RAM and zero cgroup free/rss counters
    // MUST clamp avail to total (2 GiB), never reporting (2 GiB, 50 GiB, true)!
    assert_eq!(
        clamp_memory_to_cgroup(64 * gib, 50 * gib, 14 * gib, 2 * gib, 0, 0),
        (2_048, 2_048, true)
    );
    assert_eq!(
        clamp_memory_to_cgroup(64 * gib, 0, 14 * gib, 2 * gib, 0, 0),
        (2_048, 2_048, true)
    );
}

#[test]
fn resolve_explicit_kv_context_with_provenance_enforces_measured_ram_and_preserves_unmeasured_escape(
) {
    use crate::engine::hardware_probe::HardwareProfile;
    use crate::engine::kv_cache::{
        resolve_explicit_kv_context_with_provenance, KvLayerSpec, KvPrecision,
    };

    let specs: Vec<KvLayerSpec> = (0..24)
        .map(|l| KvLayerSpec::full_attention(l, 8, 128))
        .collect();
    let weight_bytes = 2 * 1024 * 1024 * 1024; // 2 GiB

    let measured_tight = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":3072,"ram_available_measured":true,"gpus":[]}"#,
    )
    .unwrap();

    // 1. Measured tight RAM + explicit `--kv f16` + explicit `--ctx-size 262144` fails closed.
    let err = resolve_explicit_kv_context_with_provenance(
        &measured_tight,
        KvPrecision::F16,
        weight_bytes,
        true,
        &specs,
        262_144,
        true,
    )
    .expect_err("explicit F16 KV exceeding measured RAM with explicit ctx must fail");
    let msg = err.to_string();
    assert!(msg.contains("262144"), "{msg}");
    assert!(msg.contains("--ctx-size"), "{msg}");

    // 2. Measured tight RAM + explicit `--kv f16` + implicit context caps safely below OOM.
    let (capped, warn_reason) = resolve_explicit_kv_context_with_provenance(
        &measured_tight,
        KvPrecision::F16,
        weight_bytes,
        true,
        &specs,
        262_144,
        false,
    )
    .expect("implicit context with explicit KV should cap safely");
    assert!(capped > 0 && capped < 262_144, "capped={capped}");
    assert!(warn_reason.is_some());

    // 3. Unmeasured RAM or zero context fails closed (no unverified max_context escape hatch).
    let unmeasured = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":0,"ram_available_measured":false,"gpus":[]}"#,
    )
    .unwrap();
    for explicit_flag in [true, false] {
        let err = resolve_explicit_kv_context_with_provenance(
            &unmeasured,
            KvPrecision::Q8_0,
            weight_bytes,
            true,
            &specs,
            32_768,
            explicit_flag,
        );
        assert!(
            err.is_err(),
            "unmeasured RAM must fail closed for explicit --kv (context_explicit={explicit_flag}): {err:?}"
        );
    }

    let zero_ctx = resolve_explicit_kv_context_with_provenance(
        &measured_tight,
        KvPrecision::Q8_0,
        weight_bytes,
        true,
        &specs,
        0,
        true,
    );
    assert!(
        zero_ctx.is_err(),
        "requested_ctx == 0 must fail closed for explicit --kv: {zero_ctx:?}"
    );

    // 4. Native engine file-backed constructor also refuses `max_context == 0` fail-closed
    // instead of clamping `0 -> 1` before KV planning (G9-2).
    let gguf_bytes = build_synthetic_micro_gemma3_gguf();
    let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
    std::fs::write(tmp.path(), &gguf_bytes).unwrap();
    for (kv, explicit_flag) in [
        (Some(KvPrecision::Q8_0), true),
        (Some(KvPrecision::Q8_0), false),
        (None, true),
        (None, false),
    ] {
        let res = NativeGemma3Engine::load_with_kv_opts(tmp.path(), 0, kv, explicit_flag);
        assert!(
            res.is_err(),
            "NativeGemma3Engine::load_with_kv_opts must reject max_context == 0 (kv={kv:?}, explicit={explicit_flag})"
        );
    }
}

#[tokio::test]
async fn probe_local_engine_status_and_cli_rendering_reflect_live_health_cpu_simd_fallback() {
    use crate::cli::engine_cmd::render_engine_status_report;
    use crate::engine::kv_cache::{KvCacheStats, KvPrecision};
    use crate::engine::native_server::{
        spawn_native_openai_server, NativeCausalModel, NativeStreamResult,
    };
    use crate::engine::runtime_catalog::{
        parse_health_accelerator_backend, parse_health_compute_backend_kind,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // 1. Every `ComputeBackendKind` and `AcceleratorBackend` canonical string round-trips 1-to-1.
    for kind in [
        ComputeBackendKind::CpuSimd,
        ComputeBackendKind::AppleMetal,
        ComputeBackendKind::NvidiaCuda,
        ComputeBackendKind::AmdMlirHip,
    ] {
        assert_eq!(parse_health_compute_backend_kind(kind.as_str()), Some(kind));
    }
    for accel in [
        AcceleratorBackend::AppleMetal,
        AcceleratorBackend::NvidiaCuda,
        AcceleratorBackend::AmdRocmHip,
        AcceleratorBackend::Vulkan,
        AcceleratorBackend::CpuSimd,
        AcceleratorBackend::CpuArm64Neon,
        AcceleratorBackend::CpuX86Avx512,
        AcceleratorBackend::CpuX86Avx2,
        AcceleratorBackend::CpuPortable,
    ] {
        assert_eq!(
            parse_health_accelerator_backend(accel.as_str()),
            Some(accel)
        );
    }
    assert_eq!(
        parse_health_accelerator_backend("apple-metal"),
        Some(AcceleratorBackend::AppleMetal)
    );
    assert_eq!(
        parse_health_accelerator_backend("nvidia-cuda"),
        Some(AcceleratorBackend::NvidiaCuda)
    );
    assert_eq!(
        parse_health_accelerator_backend("amd-mlir-hip"),
        Some(AcceleratorBackend::AmdRocmHip)
    );
    assert_eq!(
        parse_health_accelerator_backend("vulkan-wgpu"),
        Some(AcceleratorBackend::Vulkan)
    );

    // 2. Live native server falling back from GPU (`apple-metal`) to `cpu-simd` on hosts whose
    //    `HardwareProfile::preferred_backend()` is `AppleMetal` or `NvidiaCuda`.
    struct StatusFallbackMock {
        fell_back: Arc<AtomicBool>,
    }

    impl NativeCausalModel for StatusFallbackMock {
        fn model_id(&self) -> &str {
            "status-fallback-model"
        }
        fn architecture(&self) -> &str {
            "gemma3"
        }
        fn cpu_isa(&self) -> CpuIsa {
            CpuIsa::Arm64NeonDotProd
        }
        fn compute_backend(&self) -> ComputeBackendKind {
            if self.fell_back.load(Ordering::Acquire) {
                ComputeBackendKind::CpuSimd
            } else {
                ComputeBackendKind::AppleMetal
            }
        }
        fn max_context(&self) -> usize {
            4096
        }
        fn kv_stats(&self) -> KvCacheStats {
            KvCacheStats {
                precision: KvPrecision::RotatedQ4_0,
                seq_len: 0,
                max_context: 4096,
                allocated_bytes: 0,
                logical_f32_bytes: 0,
                swa_saved_bytes: 0,
                compression_ratio: 1.0,
                pages_allocated: 0,
                recurrent_state_bytes: 0,
            }
        }
        fn generate_streaming(
            &mut self,
            _prompt: &str,
            _max_tokens: usize,
            _temperature: f32,
            _top_k: usize,
            _top_p: f32,
            _seed: u64,
            on_piece: &mut dyn FnMut(&str) -> bool,
        ) -> anyhow::Result<NativeStreamResult> {
            self.fell_back.store(true, Ordering::Release);
            let _ = on_piece("ok");
            Ok(NativeStreamResult {
                text: "ok".to_string(),
                token_ids: vec![1],
                prompt_tokens: 2,
                prefill_ms: 1.0,
                decode_ms: 1.0,
                prompt_tps: 2000.0,
                decode_tps: 1000.0,
                finish_reason: "stop".to_string(),
                kv_stats: self.kv_stats(),
            })
        }
        fn reset_kv(&mut self) {}
    }

    let fell_back = Arc::new(AtomicBool::new(false));
    let handle = spawn_native_openai_server(
        Box::new(StatusFallbackMock {
            fell_back: Arc::clone(&fell_back),
        }),
        "127.0.0.1",
        0,
    )
    .await
    .expect("spawn status fallback mock server");
    let port = handle.port();

    let hw_apple = HardwareProfile::from_json_str(
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"gpus":[{"vendor":"Apple","name":"Apple M3","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true}]}"#,
    )
    .unwrap();
    assert_eq!(hw_apple.preferred_backend(), AcceleratorBackend::AppleMetal);

    let hw_cuda = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD Ryzen","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"cuda_driver_version":[12,8],"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false}]}"#,
    )
    .unwrap();
    assert_eq!(hw_cuda.preferred_backend(), AcceleratorBackend::NvidiaCuda);

    // Pre-fallback: `/health` reports `apple-metal`, so live status reports `AppleMetal` even on `hw_cuda`.
    let hw_cuda_pre = hw_cuda.clone();
    let (pre_port_health, pre_status) = tokio::task::spawn_blocking(move || {
        let lp = probe_local_engine_port(port, Duration::from_secs(2)).expect("live port");
        let rep =
            probe_local_engine_status(&hw_cuda_pre, [port], None, None, Duration::from_secs(2));
        (lp, rep)
    })
    .await
    .unwrap();
    assert_eq!(
        pre_port_health.compute_backend,
        Some(ComputeBackendKind::AppleMetal)
    );
    assert_eq!(pre_status.backend, AcceleratorBackend::AppleMetal);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let pre_health_json: serde_json::Value = client
        .get(handle.health_url())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        pre_health_json.get("max_context").is_none(),
        "StatusFallbackMock using trait default must omit unmeasured max_context: {pre_health_json}"
    );

    // Trigger runtime GPU -> CPU SIMD fallback.
    let resp = client
        .post(format!("{}/chat/completions", handle.base_url()))
        .json(&serde_json::json!({
            "model": "status-fallback-model",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 4,
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    // Post-fallback: `/health` reports `"compute_backend": "cpu-simd"`, and BOTH `hw_apple` and
    // `hw_cuda` status probes + `engine status` rendering MUST report `cpu-simd`, never GPU!
    let hw_apple_post = hw_apple.clone();
    let hw_cuda_post = hw_cuda.clone();
    let (post_port_health, apple_rep, cuda_rep) = tokio::task::spawn_blocking(move || {
        let lp = probe_local_engine_port(port, Duration::from_secs(2)).expect("live port");
        let rep_apple =
            probe_local_engine_status(&hw_apple_post, [port], None, None, Duration::from_secs(2));
        let rep_cuda =
            probe_local_engine_status(&hw_cuda_post, [port], None, None, Duration::from_secs(2));
        (lp, rep_apple, rep_cuda)
    })
    .await
    .unwrap();

    assert_eq!(
        post_port_health.compute_backend,
        Some(ComputeBackendKind::CpuSimd)
    );
    assert_eq!(
        post_port_health.compute_backend.map(|k| k.as_str()),
        Some("cpu-simd")
    );
    for rep in [&apple_rep, &cuda_rep] {
        assert_eq!(rep.kind, EngineKind::InProcessRust);
        assert!(rep.neural_inference);
        assert!(rep.backend_measured);
        assert_eq!(rep.live_backend, Some(AcceleratorBackend::CpuSimd));
        assert_eq!(rep.backend, AcceleratorBackend::CpuSimd);
        assert_eq!(rep.backend.as_str(), "cpu-simd");
        assert!(!rep.backend.is_gpu());

        let rendered_text = render_engine_status_report(rep, false).unwrap();
        assert!(
            rendered_text.contains("  Backend          : cpu-simd"),
            "expected `Backend : cpu-simd` in status output, got:\n{rendered_text}"
        );
        let rendered_json = render_engine_status_report(rep, true).unwrap();
        let parsed_json: EngineStatusReport = serde_json::from_str(&rendered_json).unwrap();
        assert!(parsed_json.backend_measured);
        assert_eq!(parsed_json.live_backend, Some(AcceleratorBackend::CpuSimd));
        assert_eq!(parsed_json.backend, AcceleratorBackend::CpuSimd);
    }

    handle.shutdown().await;

    // 3. Verified-live server whose `/health` omits `compute_backend` or reports an
    //    unparseable `compute_backend` value MUST NOT copy `hw.preferred_backend()` (`AppleMetal` /
    //    `NvidiaCuda`); it reports `backend_measured == false`, `live_backend == None`, non-GPU
    //    `backend`, and CLI status prints `Backend : unknown (unreported by /health)`.
    for health_payload in [
        r#"{"status":"ok","slots_idle":1,"model":"boot-assistant"}"#,
        r#"{"status":"ok","slots_idle":1,"model":"boot-assistant","compute_backend":"bogus"}"#,
    ] {
        let unmeasured_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let unmeasured_port = unmeasured_listener.local_addr().unwrap().port();
        let health_owned = health_payload.to_string();
        let srv = std::thread::spawn(move || {
            for _ in 0..6 {
                let Ok((mut stream, _)) = unmeasured_listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let resp = if req.starts_with("GET /props") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#
                    } else {
                        health_owned.as_str()
                    };
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let hw_apple_u = hw_apple.clone();
        let hw_cuda_u = hw_cuda.clone();
        let (rep_a, rep_c) = tokio::task::spawn_blocking(move || {
            let a = probe_local_engine_status(
                &hw_apple_u,
                [unmeasured_port],
                None,
                None,
                Duration::from_secs(1),
            );
            let c = probe_local_engine_status(
                &hw_cuda_u,
                [unmeasured_port],
                None,
                None,
                Duration::from_secs(1),
            );
            (a, c)
        })
        .await
        .unwrap();
        srv.join().unwrap();

        for (rep, hw_pref) in [
            (&rep_a, hw_apple.preferred_backend()),
            (&rep_c, hw_cuda.preferred_backend()),
        ] {
            assert!(
                rep.neural_inference,
                "expected verified neural_inference for {health_payload}"
            );
            assert!(
                !rep.backend_measured,
                "backend_measured must be false when compute_backend is missing/bogus: {rep:?}"
            );
            assert_eq!(rep.live_backend, None);
            assert_ne!(
                rep.backend, hw_pref,
                "verified-live unmeasured backend must never copy hw.preferred_backend() ({hw_pref:?})"
            );
            assert!(!rep.backend.is_gpu());
            assert!(
                rep.detail.contains("compute_backend"),
                "detail should note missing/unparseable compute_backend, got: {}",
                rep.detail
            );
            let rendered = render_engine_status_report(rep, false).unwrap();
            assert!(
                rendered.contains("  Backend          : unknown (unreported by /health)"),
                "expected unknown backend line, got:\n{rendered}"
            );
            assert!(
                !rendered.contains(&format!("  Backend          : {}", hw_pref.as_str())),
                "rendered status must not print hardware preference `{}` as live backend:\n{rendered}",
                hw_pref.as_str()
            );
        }
    }
}
