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
    assert_eq!(grouped[128], src[3 * 128]);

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
        vulkan_available: true,
        metal_tensor_disable_quirk: false,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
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
        vulkan_available: true,
        metal_tensor_disable_quirk: false,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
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
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"KVM","cpu_cores":1,"cpu_isa":"X86Avx2Fma","ram_total_mb":512,"ram_available_mb":380,"gpus":[]}"#,
            "openrouter-free",
            AcceleratorBackend::CpuX86Avx2,
        ),
        (
            r#"{"os":"linux","arch":"aarch64","cpu_brand":"Neoverse-N1","cpu_cores":2,"cpu_isa":"Arm64Neon","ram_total_mb":2048,"ram_available_mb":1700,"gpus":[]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::CpuArm64Neon,
        ),
        (
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Core i5","cpu_cores":6,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10500,"gpus":[{"vendor":"Nvidia","name":"RTX 3050","vram_total_mb":6144,"vram_free_mb":5600,"unified_memory":false,"arch_tag":"sm_86"}],"vulkan_available":true}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M1","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":8192,"ram_available_mb":5400,"gpus":[{"vendor":"Apple","name":"Apple M1","vram_total_mb":8192,"vram_free_mb":5400,"unified_memory":true,"arch_tag":"apple-m1"}]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::AppleMetal,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 5 5600X","cpu_cores":12,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":7168,"gpus":[{"vendor":"Nvidia","name":"RTX 3060","vram_total_mb":12288,"vram_free_mb":11400,"unified_memory":false,"arch_tag":"sm_86"}],"vulkan_available":true}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"ThinkPad i7","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10500,"gpus":[]}"#,
            "lfm3-1.7b-gsq-1gb",
            AcceleratorBackend::CpuX86Avx2,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":32768,"ram_available_mb":24000,"gpus":[{"vendor":"Amd","name":"RX 9070 XT","vram_total_mb":16384,"vram_free_mb":15600,"unified_memory":false,"arch_tag":"gfx1201"}],"vulkan_available":true}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::AmdRocmHip,
        ),
        (
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":98304,"ram_available_mb":76000,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":98304,"vram_free_mb":73728,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::AppleMetal,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":32,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"gpus":[{"vendor":"Nvidia","name":"RTX 3090 #0","vram_total_mb":24576,"vram_free_mb":23500,"unified_memory":false},{"vendor":"Nvidia","name":"RTX 3090 #1","vram_total_mb":24576,"vram_free_mb":23500,"unified_memory":false}]}"#,
            INKLING_2_MINI_MODEL_ID,
            AcceleratorBackend::NvidiaCuda,
        ),
        (
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen AI Max+ 395","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":131072,"ram_available_mb":110000,"gpus":[{"vendor":"Amd","name":"Radeon 8060S","vram_total_mb":98304,"vram_free_mb":96000,"unified_memory":true,"arch_tag":"gfx1151"}]}"#,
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
        vulkan_available: false,
        metal_tensor_disable_quirk: true,
        metal_working_set_mb: None,
        disk_available_mb: None,
        simulated: false,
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
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"i5","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"gpus":[{"vendor":"Nvidia","name":"MX150","vram_total_mb":2048,"vram_free_mb":1800,"unified_memory":false}]}"#,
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
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC","cpu_cores":32,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"unified_memory":false}]}"#,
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
    let hw = HardwareProfile::from_json_str(
        r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"gpus":[]}"#,
    )
    .unwrap();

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
    let fake_bin = tmp.path().join("llama-server");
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
        Duration::from_millis(250),
    );
    stub_handle.join().unwrap();
    assert_eq!(stub_report.kind, EngineKind::StubHarness);
    assert!(!stub_report.neural_inference);
    assert_eq!(
        stub_report.endpoint.as_deref(),
        Some(format!("http://127.0.0.1:{stub_port}/v1").as_str())
    );

    // 4. Live neural server (`"status": "ok"` + `/v1/models`) -> neural_inference=true!
    let live_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let live_port = live_listener.local_addr().unwrap().port();
    let live_handle = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = live_listener.accept() {
                let mut req_buf = [0u8; 512];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"ternary-bonsai-2.5-27b-ptq1"}]}"#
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
    let live_report = probe_local_engine_status(
        &hw,
        [live_port],
        None,
        Some(&fake_bin),
        Duration::from_millis(250),
    );
    live_handle.join().unwrap();
    assert_eq!(live_report.kind, EngineKind::ManagedLlamaPrism);
    assert!(live_report.neural_inference);
    assert_eq!(
        live_report.model_id.as_deref(),
        Some("ternary-bonsai-2.5-27b-ptq1")
    );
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
        r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":48000,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":65536,"vram_free_mb":48000,"unified_memory":true}]}"#,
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

    use crate::tools::process_guard::tests::{all_gone, wait_for_pidfile};

    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Immediate startup ERR (mirrors live `strata-inkling` missing model path).
    let err_bin = tmp.path().join("mock-strata-err");
    std::fs::write(
        &err_bin,
        "#!/bin/sh\necho 'stderr diagnostic note' >&2\necho 'ERR open: Failed to open .strata file: /missing.gguf'\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&err_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let err = match StrataServeClient::spawn(&err_bin, &[], &[], Duration::from_secs(5)).await {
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

    let timeout_err =
        match StrataServeClient::spawn(&hang_bin, &[], &[], Duration::from_millis(1500)).await {
            Ok(_) => panic!("hung startup must time out"),
            Err(e) => e,
        };
    assert!(
        timeout_err.to_string().contains("timed out"),
        "got: {timeout_err:#}"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let child_p = wait_for_pidfile(&hang_pid, deadline)
        .await
        .expect("child pid");
    let gc_p = wait_for_pidfile(&hang_gc_pid, deadline)
        .await
        .expect("grandchild pid");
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

    let client = StrataServeClient::spawn(&drop_bin, &[], &[], Duration::from_secs(5))
        .await
        .expect("spawn drop mock");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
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
