# Small BERT-Style Discrete Masked Diffusion Exploration (`selfware-mobile`)

Date: 2026-12-06 · Crate: `crates/selfware-mobile` · Module: `masked_diffusion` (`d = 128`, `<= 512 KiB`) · Privacy Mode: `PrivacyMode::SovereignDeviceOnly` (`0 B` cloud egress)

---

## 1. Scope Banner — What Was Measured, and What Was Not

**Status: Pure-Rust architectural prototype & host CPU micro-benchmark only.**

**What was measured and verified in this exploration:**
- Implementation of a pure-Rust, zero-new-crate (`serde`, `once_cell`, `thiserror` already in `crates/selfware-mobile/Cargo.toml`) 2-layer bidirectional `i8` quantized BERT-style discrete masked-diffusion transformer in `crates/selfware-mobile/src/masked_diffusion.rs` (`#![deny(missing_docs)]` compliant, `9/9` unit tests passing).
- Exact dynamic weight footprint (`388,416 B` / `379.31 KiB <= 512 KiB`) and transient activation scratchpad sizes (`86,072`–`104,516 B` for `seq_len = 14..17`), with `0 B` persistent KV cache and `0 B` cloud egress (`PrivacyLedger::is_airgapped() == true`).
- Host CPU micro-benchmark (`crates/selfware-mobile/examples/masked_diffusion_bench.rs`) executed on `macos / aarch64` (`CPU ISA: Arm64NeonI8mm`, `RAM: 98,304 MiB`, `8 P-cores + 4 E-cores`) in both `--release` (`iters = 100`, `warmup = 10`) and `debug` (`iters = 20`, `warmup = 2`) profiles across `K in {1, 2, 4, 8}` and compared side-by-side on host CPU against `JepaNextStepPredictor` (`crates/selfware-mobile/src/jepa_predictor.rs`).
- Code-verified weight byte sizes and KV policies for pinned autoregressive GGUF artifacts from `crates/selfware-mobile/src/privacy.rs:110-143` (`PINNED_MOBILE_MODELS`) and `crates/selfware-mobile/src/voice_router.rs:31-53`.

**Not done, and therefore not claimed:**
- **Mobile phone `tok/s`, NPU/GPU/Metal/Vulkan latency, thermal throttling, and battery/energy draw were NOT measured in M3** (no iPhone, Solana Seeker, or Android device runs were executed for `masked_diffusion` or autoregressive GGUFs here; AR `device_tok_per_s` is explicitly `null` / `"not_measured_on_mobile_device"`).
- **No D3PM/MDLM training or teacher distillation was executed yet**; the prototype uses `deterministic_seeded_subspace_prior_i8` weights to validate architecture, byte budget, cosine scheduling, confidence top-k unmasking, and host throughput without external checkpoints.

---

## 2. Why Small BERT-Style Masked Diffusion for a Mobile Speech-IDE

In `selfware-mobile`, voice interactions require sub-second responsiveness without leaking user transcripts or app schemas (`0 B` post-download cloud egress). Today the stack pairs an ultra-small fixed-target encoder (`JepaNextStepPredictor`, `102,336 B`, `0` generated tokens) with large autoregressive (AR) GGUF decoders (`FunctionGemma-270M`, `LFM3-1.7B`). A compact (`<= 512 KiB`) bidirectional discrete masked-diffusion model bridges the gap between fixed-label classification and multi-hundred-MiB sequential decoding across three Speech-IDE workloads:

1. **Voice Slot Filling (`task_kind = "slot_filling"`)**:
   - Partial voice transcripts (e.g., *"Build me a private migraine tracker with pain slider and trend chart"*) map cleanly to a structured token template with `[MASK]` holes for widgets, actions, and guardrails.
   - Bidirectional self-attention sees both the preceding clause marker (`[CLAUSE_UI]`, `[CLAUSE_SWL]`, `[CLAUSE_GUARD]`) and global domain/tool intent (`dom:migraine`, `tool:create_micro_app`), resolving all masked slots in `K = 2–4` parallel passes without causal prefix re-prefill.
2. **Micro-App AST Synthesis (`task_kind = "ast_synthesis"`)**:
   - Instead of emitting a full JSON syntax tree token-by-token (`~150–300` AR decode steps), a fixed `MicroAppBundle` scaffold (`ui_tree` + `swl_workflow` + mandatory `guard:ForbidNetworkEgress` / `guard:RequireLocalStorageOnly` guardrails) leaves bounded `[MASK]` slots over the closed `V = 128` vocabulary grounded directly in `grammar::ALLOWED_UI_NODE_TYPES` (25 widgets), `ALLOWED_SWL_ACTION_TYPES` (9), `ALLOWED_SWL_TRIGGER_TYPES` (3), `SummaryOp` (8), `ExportFormat` (3), `GuardrailCheck` (6), and `ALLOWED_LAYOUT_TEMPLATES` (6).
3. **Parallel Clause Drafting (`task_kind = "clause_drafting"`)**:
   - Short structured response slots can be drafted in constant `K` passes (`<= 8` steps regardless of sequence length `L <= 64`) and fed into `plan_natural_voice_clauses` (`crates/selfware-mobile/src/jepa_predictor.rs:1332`) for low Time-To-First-Audio (TTFA) speech acknowledgments while larger background edits run.

---

## 3. Architecture & Memory / Bandwidth Budget (`<= 512 KiB` vs `273 MiB – 1.59 GiB`)

### 3.1 `MaskedDiffusionModel` Architecture (`crates/selfware-mobile/src/masked_diffusion.rs`)

- **Dimensions**: `DIFFUSION_HIDDEN_DIM = 128`, `DIFFUSION_NUM_LAYERS = 2` (Pre-LN), `DIFFUSION_NUM_HEADS = 4` (`DIFFUSION_HEAD_DIM = 32`), `DIFFUSION_FFN_DIM = 384` (GELU), `DIFFUSION_VOCAB_SIZE = 128`, `DIFFUSION_MAX_SEQ_LEN = 64`, `DIFFUSION_TIME_BUCKETS = 16`.
- **Reverse-Diffusion Schedule**: Absorbing `[MASK]` (`ID = 0`) discrete process with cosine target mask ratio:
  $$\gamma(s, K) = \cos\left(\frac{\pi}{2} \cdot \frac{s}{K}\right), \quad s \in \{0, \dots, K\}$$
  implemented in `cosine_mask_ratio(step, total_steps)`.
- **Confidence-Based Top-k Unmasking**: At step `s`, `forward_logits` runs the quantized `i8` bidirectional transformer over the active sequence length `seq_len` (no causal mask), suppresses non-content tokens `0..8`, computes softmax probabilities + Shannon entropy over `8..128`, sorts currently masked positions by top-1 confidence descending, and commits `unmask_count = masked_before - target_masked` positions.
- **Anti-Duplicate Multi-Step Feedback**: Head 0 broadcasts global domain/tool intent (`dims 0..24`), Head 1 attends to preceding `[CLAUSE_*]` markers (`dims 64..70`), Head 2 attends to already-unmasked content tokens (`ROLE_IS_UNMASKED_CONTENT`) to subtract already-present capability activations (`dims 32..59`), and Head 3 performs `SplitMix64` orthogonal mixing (`dims 96..128`).

### 3.2 Exact Byte Budget Breakdown

| Component | Shape & Storage | Scalar Params | Measured Bytes |
|---|---|---:|---:|
| `tok_emb_q8` + `tok_emb_scales` | `[[i8; 128]; 128]` + `[f32; 128]` | `16,384` | `16,896` |
| `pos_emb_q8` + `pos_emb_scales` | `[[i8; 128]; 64]` + `[f32; 64]` | `8,192` | `8,448` |
| `time_emb_q8` + `time_emb_scales` | `[[i8; 128]; 16]` + `[f32; 16]` | `2,048` | `2,112` |
| 2× Transformer Blocks (Attn `W_q,W_k,W_v,W_o` + FFN `W_1,b_1,W_2` + Pre-LN) | `i8` rows + `f32` row scales/LN/b1 | `329,472` | `343,040` |
| `final_ln` (`gamma, beta`) + `lm_head_q8` + `lm_head_scales` | `2×[f32; 128]` + `[[i8; 128]; 128]` + `[f32; 128]` | `16,640` | `17,920` |
| **Total Static Weights (`weight_footprint_bytes()`)** |Measured via `std::mem::size_of_val` | **`372,736`** | **`388,416` B (`379.31 KiB`)** |
| **Budget Headroom vs `512 KiB` (`524,288 B`)** | `524,288 - 388,416` | — | **`135,872` B (`132.69 KiB`)** |
| **Persistent KV Cache** | Bidirectional full-sequence recompute | `0` | **`0` B** |
| **Transient Activation Scratchpad (`L = 14 / 15 / 17`)** | `O(L·d + L·FFN + L·V)` (`ForwardScratchpad`) | — | **`86,072` / `92,220` / `104,516` B** |

### 3.3 Cache Residency & DRAM Bandwidth Contrast vs Pinned AR GGUFs

From `crates/selfware-mobile/src/privacy.rs:110-143`:

| Model ID | Quant Format | Weight Footprint | Ratio vs Diffusion (`388,416 B`) | KV Policy (Code) | Sequential Steps for 32 Tokens |
|---|---|---:|---:|---|---:|
| `masked_diffusion` (M3 prototype) | `i8` per-row + `f32` scales | **`388,416 B` (`0.37 MiB`)** | `1×` | `None (0 B)` | `K in {1, 2, 4, 8}` |
| `functiongemma-270m-it` | `UD-Q6_K_XL` | `286,162,144 B` (`272.9 MiB`) | `737×` (`736.7×`) | `Q8_0` runtime (`neural.rs:65`; `RotatedQ4_0` pinned) | `32` |
| `lfm3-1.7b-gsq-1gb` | `IQ4_XS_RCO` | `999,984,736 B` (`953.7 MiB`) | `2,575×` (`2,574.5×`) | `RotatedQ4_0` | `32` |
| `lfm3-1.7b-gsq-slq` | `Q6_K_SLQ` | `1,587,721,664 B` (`1,514.2 MiB`) | `4,088×` (`4,087.7×`) | `RotatedQ4_0` | `32` |
| `ternary-bonsai-2.5-27b-ptq1` | `PTQ1_0` | `5,993,834,848 B` (`5,716.2 MiB`) | `15,432×` | `RotatedQ4_0` | `32` |

Because `379.31 KiB` of weights + `~84–102 KiB` of activations (`474–493 KiB` combined) fits within typical modern mobile CPU L2/SLC caches, bidirectional diffusion avoids streaming hundreds of MiB from LPDDR5 per token (`AI ~ 1–2 FLOP/B` in AR batch-1 decode vs `AI ~ L FLOP/B` across `L` parallel tokens per diffusion step).

---

## 4. Three-Way Comparison: `jepa_predictor.rs` vs `masked_diffusion.rs` vs Autoregressive GGUFs

| Dimension | `JepaNextStepPredictor` (`jepa_predictor.rs`) | `MaskedDiffusionModel` (`masked_diffusion.rs`) | AR GGUFs (`FunctionGemma-270M` / `LFM3-1.7B`) |
|---|---|---|---|
| **Weight Footprint** | `102,336 B` (`99.94 KiB`) | `388,416 B` (`379.31 KiB`) | `272.9 MiB` / `953.7 MiB` / `1,514.2 MiB` |
| **KV Cache Footprint** | `0 B` | `0 B` | `~11 MiB` (`Q8_0` at 4K ctx, `neural.rs:60`) to tens of MiB (`RotatedQ4_0`) |
| **Steps for `L = 16..32` Outputs** | `1` pass (`0` decode tokens; ranks fixed bank) | `K in {1, 2, 4, 8}` parallel passes | `16..32` sequential decode steps + prefill |
| **Output Expressivity** | Fixed `24`-target chip ranking (`JEPA_TARGET_BANK_SIZE = 24`) | Arbitrary `L <= 64` discrete sequence over `V = 128` grounded tokens | Unbounded UTF-8 / JSON constrained by `MicroAppGrammarMask` |
| **`<= 4 GiB` `SingleResidentSwap` & `ThermalState::Critical` Eligibility** | Always resident | Always eligible (`< 0.5 MiB` total RAM) | `Tier2` (`LFM3-1.7B`) disabled on `<= 4 GiB` / `ThermalState::Critical` (`voice_router.rs:1532, 1577`) |
| **Cloud Egress** | `0 B` (`SovereignDeviceOnly`) | `0 B` (`SovereignDeviceOnly`) | `0 B` (`SovereignDeviceOnly`) |
| **Measured Host CPU Latency (`--release`)** | `28.83–29.29 µs` (`p50`) | `5.23 ms` (`K=1`) to `58.31 ms` (`K=8`) mean `p50` | Not measured in M3 (mobile `tok/s`: **Not measured in M3 — see M4/M5**) |

### Complementary Composition in `selfware-mobile`

```
Voice Transcript + Active MicroAppBundle
   ├──► JepaNextStepPredictor (ffi.rs:1142, ~29 us host, 0 tok) ──► Instant UI suggestion chips + breath-clause ack
   ├──► MaskedDiffusionModel (K=2..4, 379 KiB, 0 B KV)          ──► Parallel slot filling / AST scaffold / short clauses
   └──► MobileNeuralRuntime (FunctionGemma-270M + LFM3-1.7B)    ──► Open-ended schema JSON when RAM & thermals permit
```

---

## 5. Measured Host Micro-Benchmark Results & Reproduction

### 5.1 Reproduction Commands

```bash
cd /Users/ivo/.cache/selfware-work/release-v0915-mobile

# Unit tests (9 tests in masked_diffusion::tests)
CARGO_TARGET_DIR=/Users/ivo/.cache/selfware-work/target-mobile \
  cargo test -p selfware-mobile --lib masked_diffusion -- --nocapture

# Clippy & strict doc checks (#![deny(missing_docs)])
CARGO_TARGET_DIR=/Users/ivo/.cache/selfware-work/target-mobile \
  cargo clippy -p selfware-mobile --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" CARGO_TARGET_DIR=/Users/ivo/.cache/selfware-work/target-mobile \
  cargo doc --no-deps -p selfware-mobile

# Debug & Release host micro-benchmarks
CARGO_TARGET_DIR=/Users/ivo/.cache/selfware-work/target-mobile \
  cargo run --example masked_diffusion_bench -p selfware-mobile
CARGO_TARGET_DIR=/Users/ivo/.cache/selfware-work/target-mobile \
  cargo run --release --example masked_diffusion_bench -p selfware-mobile -- \
  --json-out /Users/ivo/.gemini/antigravity-cli/brain/65002671-5f94-4022-891e-cf015d201475/scratch/.agents/teamwork/sub_orch_m3/m3_masked_diffusion_bench.json
```

### 5.2 Host Environment & Measurement Conditions

- **Host**: `macos / aarch64`, `CPU ISA: Arm64NeonI8mm`, `98,304 MiB` RAM, `8` P-cores + `4` E-cores.
- **Contention Caveat**: During the `--release` benchmark execution, `uptime` recorded `load averages: 72.82 77.89 72.31` from concurrent multi-track builds/simulators on the shared host, elevating `p95` tail latencies and creating variance across scenarios. All numbers below are verbatim measured outputs from `m3_masked_diffusion_bench.json` (`--release`, `iters = 100`, `warmup = 10`) and the debug stdout run (`iters = 20`, `warmup = 2`).

### 5.3 Release `K = 1, 2, 4, 8` Scaling & Quality Summary (5-Scenario Mean)

| `K` | Mean `p50` (`µs`) | Mean `p95` (`µs`) | Mean `p50` (`ms`) | Per-Step `µs` | `µs / mask_tok` | Parallel `tok/s` (masked) | Seq `tok/s` | Slot Exact Acc | Slot Set Recall | Mean Conf | `ΔH` (nats) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `1` | `5,226.44` | `20,126.28` | `5.226` | `5,226.44` | `702.99` | `1,471` (`1,471.3`) | `3,037.4` | `0.279` | `0.524` | `0.617` | `0.000` |
| `2` | `10,149.92` | `31,842.77` | `10.150` | `5,074.96` | `1,384.28` | `761` (`761.3`) | `1,562.4` | `0.273` | `0.581` | `0.595` | `-0.008` |
| `4` | `38,405.17` | `119,784.93` | `38.405` | `9,601.29` | `4,972.53` | `261` (`260.6`) | `540.5` | `0.308` | `0.711` | `0.585` | `-0.109` |
| `8` | `58,305.41` | `132,559.86` | `58.305` | `7,288.18` | `7,818.04` | `134` (`134.3`) | `277.5` | `0.337` | `0.733` | `0.591` | `-0.123` |

*(Debug profile baseline, `iters = 20`: `K=1` `128.579 ms` / `72 par_tok/s`; `K=2` `245.502 ms` / `35 par_tok/s`; `K=4` `535.806 ms` / `16 par_tok/s`; `K=8` `1087.104 ms` / `9 par_tok/s`, with identical deterministic accuracy, recall, confidence, and entropy deltas.)*

**Key observed convergence behavior (genuine transformer dynamics, zero post-hoc overrides):**
- Every scenario achieved `unmask_fraction = 1.0` (0 remaining `[MASK]` tokens) across all `K`.
- Increasing `K` from `1 -> 2 -> 4 -> 8` raised 5-scenario **slot set recall** monotonically from **`0.524 -> 0.581 -> 0.711 -> 0.733`** (`+20.9` percentage points) and exact slot accuracy from `0.279 -> 0.337`.
- On `migraine_slot_fill`, `K = 1` collapsed all 3 UI slots to `"ui:Checklist"` (`recall = 0.571`, `acc = 0.429`), whereas `K = 4` and `K = 8` unmasked `["ui:Slider", "ui:LineChart", "ui:Checklist"]` cleanly via Head 2 anti-duplicate suppression (`recall = 0.857`, `acc = 0.714`, `ΔH = +0.367` nats at `K = 8`).
- Mean `ΔH` is slightly negative (`-0.008` to `-0.123` nats) on aggregate because high-confidence anchor positions unmask at step 1 (lowering step-1 average entropy), leaving more ambiguous sibling/clause-boundary slots to be evaluated at later steps while Head 2 suppresses duplicate top-1 peaks.

### 5.4 Release Side-by-Side Host Timing vs `JepaNextStepPredictor` (`102,336 B`, `0` decode tokens)

| Scenario (`seq_len`, `masks`) | JEPA `p50` (`µs`) | JEPA `p95` (`µs`) | Diff `K=4` `p50` (`µs`) | `K=4 / JEPA` Latency Ratio | Weight Ratio | Top JEPA Chip |
|---|---:|---:|---:|---:|---:|---|
| `migraine_slot_fill` (`14`, `7`) | `29.29` | `4,692.08` | `16,264.25` | `555.25×` | `3.80×` | `7-day trend chart (0.57)` |
| `pomodoro_ast_draft` (`15`, `7`) | `28.83` | `28.96` | `24,203.25` | `839.43×` | `3.80×` | `Streak KPI badge (0.48)` |
| `budget_expense_slots` (`15`, `7`) | `28.88` | `82.42` | `21,166.92` | `733.05×` | `3.80×` | `Search & filter log (0.56)` |
| `hydration_habit_edit` (`15`, `7`) | `29.12` | `29.38` | `49,448.79` | `1,697.81×` | `3.80×` | `Daily local reminder (0.49)` |
| `voice_clause_parallel` (`17`, `9`) | `29.21` | `29.46` | `80,942.62` | `2,771.15×` | `3.80×` | `Search & filter log (0.44)` |

---

## 6. Future Training, Distillation & Grammar-Constrained Unmasking Path

1. **D3PM / MDLM Absorbing-Mask Objective**:
   - Train with absorbing `[MASK]` forward corruption under the cosine schedule $\alpha(t) = \cos^2(\frac{\pi}{2} t)$ and continuous-time MDLM weighted cross-entropy ELBO loss computed strictly over masked token positions.
2. **Offline Teacher Distillation (Air-Gapped Build Pipeline)**:
   - Harvest schema-valid `(voice_transcript, context) -> MicroAppBundle` and slot-fill traces offline from `LFM3-1.7B` + `FunctionGemma-270M` filtered by `MicroAppGrammarMask` (`crates/selfware-mobile/src/grammar.rs:1690`) and `validate_micro_app_bundle` (`micro_app.rs`), then distill teacher distributions and step-wise unmasking order into the `d = 128` student.
3. **Quantization-Aware Training (QAT)**:
   - Apply Straight-Through Estimator (STE) symmetric per-row `i8` quantization (`scale = max(|w|) / 127.0`), matching `jepa_predictor.rs:1966` (`quantize_rows_i8`) and `masked_diffusion.rs:1522`, preserving the `<= 512 KiB` footprint without post-training collapse.
4. **Grammar-Constrained Unmasking with `grammar.rs` (Read-Only Integration)**:
   - `MicroAppGrammarMask::apply_logits` (`grammar.rs:1784`) advances a left-to-right `JsonSchemaState` pushdown automaton and cannot be applied directly to non-monotonic out-of-order unmasking (`t = 18` before `t = 5`). Three safe integration strategies require **zero edits to `grammar.rs`**:
     1. *Position-Typed Slot Masking*: Fix structural scaffold tokens and restrict each `[MASK]` position's candidate logits to the closed vocabulary partition matching its slot type (`grammar::ALLOWED_UI_NODE_TYPES`, `ALLOWED_SWL_ACTION_TYPES`, `ALLOWED_SWL_TRIGGER_TYPES`, `ALLOWED_GUARDRAIL_CHECK_TYPES`, `ALLOWED_SUMMARY_OPS`, `ALLOWED_EXPORT_FORMATS`, `ALLOWED_LAYOUT_TEMPLATES` in `grammar.rs:37-108`).
     2. *Semi-Autoregressive Prefix Commit*: Denoise in short left-to-right token blocks (`B = 4..8`), feeding committed prefix bytes into `MicroAppGrammarMask::advance_bytes` / `mask_logits_for_current_state` (`grammar.rs:1768, 1793`) for the active block.
     3. *Post-Denoise Normalization & Validation*: Always run `normalize_lfm3_bundle_json` (`grammar.rs`) and `validate_micro_app_bundle` (`micro_app.rs`) before committing any synthesized bundle to the encrypted AES-256-GCM vault (`ForbidNetworkEgress` + `RequireLocalStorageOnly` mandatory).

---

## 7. Known Limitations & Honest Caveats

- **Untrained Prototype Weights**: `deterministic_seeded_subspace_prior_i8` validates architecture, quantized math, cosine scheduling, top-k confidence unmasking, and host throughput; it does **not** generalize to arbitrary unseen open-ended natural language without D3PM/MDLM training.
- **Fixed Window & Quadratic Attention**: `DIFFUSION_MAX_SEQ_LEN = 64` bounds sequence length and incurs $O(L^2)$ bidirectional attention per denoising step (well-suited to `L <= 64` structured slots/clauses, not long-document generation).
- **Host Contention & Non-Transferability to Mobile Silicon**: Host `macos / aarch64` timings measured under heavy host load (`load avg ~73`) do not measure mobile LPDDR5 bandwidth, ARM big.LITTLE thermal throttling, Metal/Vulkan shader launch overhead, or battery energy draw on physical phones (`iPhone`, `Solana Seeker`, Android).
- **Pre-existing Sibling Uncommitted Changes**: Other tracks (`M1`, `M2`, `E2E`) operate concurrently in the shared worktree; M3's scope is isolated strictly to `lib.rs` (`pub mod masked_diffusion;`), `masked_diffusion.rs`, `masked_diffusion_bench.rs`, and this document.
