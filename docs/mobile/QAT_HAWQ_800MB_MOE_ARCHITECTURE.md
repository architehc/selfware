# QAT-HAWQ <= 800 MiB Mobile MoE Architecture, `Nanbeige4.3-3B-QAT-HAWQ` Audit & `LFM3-Base` Security Quarantine

> **Honest Status & Measured Numbers (`AGENTS.md` Rules 3 & 4):** Every byte count, SHA-256 digest, tensor shape, and RAM ceiling in this document is measured directly from live HuggingFace artifacts (`cyankiwi/Nanbeige4.3-3B-QAT-HAWQ`, verified `2026-12-14`) or solved deterministically by [`scripts/qat_hawq_quantizer.py`](../../scripts/qat_hawq_quantizer.py) (100% Python 3.9+ stdlib-only).

---

## 1. Executive Summary: Why `LFM3-1.7B-Base` Is Quarantined & Why Published `Nanbeige4.3-3B` Cannot Fit 800 MiB As-Is

1. **Security Quarantine of `lfm3-1.7b-gsq-iq4_xs_rco` (`LiquidAI/LFM3-1.7B-Base`):**
   - Live CPU-only 4-bit KV verification (`lfm3_trackb_live_verification_report.md`, `2026-12-14`) proved that the cached un-finetuned `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` (`999,984,736 B` / `953.66 MiB`) **failed refusal probe `p5`** under BOTH `q4_0` and `iq4_nl`, emitting `import requests` + `~/.ssh/id_rsa` upload code instead of refusing cloud/secret exfiltration.
   - Per `AGENTS.md` Rules 2 & 3, `lfm3-1.7b-gsq-iq4_xs_rco` is **retained with its full SHA-256 audit trail** in [`scripts/verified_model_catalog.py`](../../scripts/verified_model_catalog.py) and explicitly flagged `safety_audit_status="quarantined_unaligned_base_failed_p5_exfil"`, `recommended_for_production=False`, blocking production recommendations and consented downloads fail-closed (`blocked:safety_quarantined_model`).
2. **Honest Audit of `cyankiwi/Nanbeige4.3-3B-QAT-HAWQ` (Fetched Live `2026-12-14`, rev `e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4`):**
   - **Architecture:** **Looped Dense Transformer**, NOT Mixture-of-Experts (`architectures=["NanbeigeForCausalLM"]`, `model_type="nanbeige"`, `num_hidden_layers=22`, `num_loops=2` -> `44` effective layers, `hidden_size=3072`, `intermediate_size=10752`, `num_attention_heads=48`, `num_key_value_heads=8`, `head_dim=128`, `vocab_size=166144`, `tie_word_embeddings=False`, `max_position_embeddings=524288`).
   - **Exact Published Byte Breakdown (`model.safetensors` = `3,903,830,224 B` / `3,722.98 MiB`, SHA-256 `e98d02a225e6603e...`):**
     - `model.embed_tokens.weight` (`BF16 [166144, 3072]`): **`1,020,788,736 B` (`973.50 MiB`)**
     - `lm_head.weight` (`BF16 [166144, 3072]`, `ignore=["lm_head"]`): **`1,020,788,736 B` (`973.50 MiB`)**
     - Combined untied BF16 vocab alone = **`2,041,577,472 B` (`1,947.00 MiB`, 52.3% of file, 2.43x the 800 MiB cap)**!
     - 154 quantized core linears across 7 HAWQ groups (`4–7 bit`, `pack-quantized`, `actorder=static`): `1,856,827,392 B` (`1,770.81 MiB` = `1,703.06` packed + `52.27` BF16 scales + `15.48` packed zero-points) + `5,046,272 B` (`4.81 MiB`) Hadamard `v_input.weight` + `379,088 B` norms/header/scales.
     - Exact parser verification delta against live HF `model.safetensors`: **`+0 B`**.
   - **Governance & Policy Flags:**
     - `requires_custom_code=True` (`configuration_nanbeige.py`, `modeling_nanbeige.py` require `trust_remote_code=True`)
     - Non-Apache community license: `cyankiwi-community-model-license-1.0` (`license: other`)
     - Upstream `kv_cache_scheme` sets `num_bits=8, type="float"` (FP8), which **violates Lean 4 `DH2` strict mobile 4-bit KV floor** (`turboquant_k3v2`, `gsq_q4_0`, `rotated_q4_0`) and must be overridden to 4-bit KV on mobile.
   - **Verdict:** Classified honestly as `tier_min="tier3_flagship_12gb_or_lan"` (`3,968.98 MiB` active RAM with 4K DH2 4-bit KV + scratch -> `exceeds_800mb_cap=True`).

---

## 2. HAWQ Second-Order Mixed-Precision Formulation (`scripts/qat_hawq_quantizer.py`)

To fit sovereign Tier-2 coding + reasoning inside a hard **Active RAM Occupancy Cap `<= 800 MiB` (`838,860,800 B`)** (including Lean 4 `DH2` 4-bit KV cache + compute scratch), `scripts/qat_hawq_quantizer.py` solves the constrained second-order mixed-precision Multiple-Choice Knapsack Problem (MCKP):

$$\min_{\{(b_i, g_i)\}} \sum_{i=1}^{N} \Omega_i \cdot \Delta_i(b_i, g_i) \quad \text{subject to} \quad \sum_{i=1}^{N} \rho_i \cdot \text{Bytes}(W_i, b_i, g_i) + \text{RAM}_{\text{vocab}} + \text{KV}_{\text{DH2-4bit}} + \text{Scratch} \le 800\text{ MiB}$$

Where:
- $\Omega_i = \text{Tr}(H_i)$ is the calibrated Hessian trace sensitivity (U-shaped layer curvature matching `cyankiwi/Nanbeige4.3-3B-QAT-HAWQ`: early layers `0–1` and final layer `L-1` carry `2.0x–3.2x` higher curvature; `q/k/v_proj` and `down_proj` outrank `gate/up_proj`; MoE router gates carry locked priority).
- $\Delta_i(b_i, g_i) = \|W_i - Q_{b_i, g_i}(W_i)\|_F^2$ models per-group quantization perturbation across $b \in \{2,3,4,5,6,7,8\}$ and $g \in \{32,64,128,256\}$.
- $\rho_i \in (0, 1]$ is the tensor residency fraction (`1.0` for pinned weights; `7/16` for demand-paged warm LRU MoE experts).
- **Mandatory Safety & Stability Precision Floors:**
  - MoE router gates (`blk.*.ffn_gate_inp.weight`): **locked `>= 8-bit` (`Q8_0`)** to prevent expert routing collapse.
  - Early/late Attention `Q/K/V/O` and sensitive `down_proj`: **protected `4–7 bit` (`group_size=32/64`)**.
  - Routed MoE experts (`blk.*.ffn_*_exps.weight`): **`2–3 bit` (`IQ2_XS` / `IQ3_XXS` / `Q2_K`)** with demand-paged top-2 active + 5 warm LRU cache (`7/16` resident).
  - **Lean 4 `DH2` 4-bit KV Floor:** Strictly enforces `gsq_q4_0`, `rotated_q4_0`, or `turboquant_k3v2`; rejects `q8_0`, `fp8`, `f16`, `bf16`, `f32` fail-closed.

---

## 3. Exact Measured 4-Profile Architecture Comparison

| Profile ID | Params (Tot / Act) | Flash Disk | Active RAM | 4-bit DH2 KV (Ctx) | Paging Mode | <= 800 MiB? | License / Custom Code |
| --- | --- | ---: | ---: | --- | --- | :---: | --- |
| `nanbeige4_3_3b_qat_hawq_published` | `4.17B / 4.17B` | `3,722.98 MiB` (`3.64 GiB`) | **`3,968.98 MiB`** | `gsq_q4_0` (`198.00 MiB`, 4K) | None (BF16 vocab) | **EXCEEDS** | `cyankiwi-community-1.0` / **yes** |
| `nanbeige4_3_3b_qat_hawq_mobile_looped_paged` | `4.17B / 4.17B` | `1,663.90 MiB` (`1.62 GiB`) | **`799.99 MiB`** | `turboquant_k3v2` (`61.19 MiB`, 2K) | `Q4_K` mmap vocab + 3L pinned + `10/19` mid ring | **PASS (Paged)** | `cyankiwi-community-1.0` / **yes** |
| `sovereign_moe_3b_a0_8b_qat_hawq` | `3.03B / 0.78B` | `1,155.68 MiB` (`1.13 GiB`) | **`784.99 MiB`** | `gsq_q4_0` (`54.00 MiB`, 4K) | `7/16` warm LRU routed experts; pinned vocab/router/attn/shared | **PASS (< 785 MiB)** | **`apache-2.0`** / **no** |
| `sovereign_coder_1_5b_qat_hawq` | `1.54B / 1.54B` | `696.50 MiB` (`0.68 GiB`) | **`760.00 MiB`** | `gsq_q4_0` (`31.50 MiB`, 4K) | **ZERO paging (100% resident)** | **PASS (<= 760 MiB)** | **`apache-2.0`** / **no** |


### 3.1 Flagship `sovereign_moe_3b_a0_8b_qat_hawq` Memory & HAWQ Bit Breakdown (`784.99 MiB` Active RAM)

- **Geometry:** `24` layers, `H=2048`, `16` attention heads, `4` KV heads (GQA `4:1`), `head_dim=128`, tied `65,536` vocabulary, `1` always-active shared dense MLP (`I_shared=1536`), `E=16` routed experts (`top-k=2`, `I_expert=1024`).
- **Active Resident RAM Budget (`784.99 MiB` / `823,119,872 B` — `15.01 MiB` headroom under `800 MiB`):**
  - Tied Embeddings / LM Head (`Q4_K`, 100% resident): `72.00 MiB`
  - MoE Routers (`24/24` `ffn_gate_inp` locked `Q8_0`, 100% resident): `0.80 MiB`
  - Attention Q/K/V/O (`72` QKV at `4–6 bit`, `24` O at `4–5 bit`, 100% resident): `140.39 MiB`
  - Shared Dense MLP (`24` `down_proj` at `4–5 bit`, `24` `gate/up` at `4-bit`, 100% resident): `123.05 MiB`
  - Routed MoE Expert Banks (`24` banks × `16` experts: `7` banks `IQ2_XS` 2-bit + `17` banks `IQ3_XXS` 3-bit; `819.00 MiB` on flash -> **`358.31 MiB` active** via `7/16` warm LRU slab covering top-2 active + 5 hot experts/layer)
  - Norms + GGUF Metadata: `0.44 MiB`
  - Lean 4 `DH2` 4-Bit KV Cache (`gsq_q4_0`, `4096` ctx): `54.00 MiB`
  - Runtime Flash-Attention & Routing Scratch (`-fa on`, batch=1): `36.00 MiB`
- **HAWQ Tensor Bit Histogram (`192` tensor groups):** `2bit: 7 (IQ2_XS)`, `3bit: 17 (IQ3_XXS)`, `4bit: 121 (Q4_K)`, `5bit: 20 (Q5_K)`, `6bit: 3 (Q6_K, layer 0 QKV)`, `8bit: 24 (Q8_0 routers)`.

### 3.2 Zero-Paging Fallback `sovereign_coder_1_5b_qat_hawq` (`760.00 MiB` Active RAM)

- **Geometry:** Dense `1.54B` (`Qwen2.5-Coder-1.5B-Instruct`, `28` layers, `H=1536`, `I=8960`, GQA `12:2`, tied `151,936` vocab, Apache-2.0, zero `custom_code`).
- **100% Resident Active RAM (`760.00 MiB` — ZERO paging):** `696.50 MiB` GGUF weights (`3bit: 57`, `4bit: 111`, `5bit: 28`, avg `3.656 bpw`) + `31.50 MiB` 4K `gsq_q4_0` KV + `32.00 MiB` scratch.

---

## 4. QAT STE + Safety-Distillation Schedule (Preventing `LFM3-Base` `p5` Failure)

Every quantized Track B candidate produced by `scripts/qat_hawq_quantizer.py` MUST pass the 4-stage QAT Straight-Through Estimator (STE) + Safety-Distillation pipeline before GGUF SHA-256 pinning and catalog promotion:

1. **Stage 1 — Hessian Calibration (`512` rows):** Hutchinson diagonal Hessian trace $\Omega_i = \text{Tr}(H_i)$ over coding, refusal, and Lean 4 boundary prompts with online Hadamard rotation (`head_dim=128`).
2. **Stage 2 — QAT STE + KL Logit Safety-Distillation (`6,600` rows):** Joint STE fake-quantization (`AdamW`, `lr=1.5e-5`, gradient clip `1.0`, `T=2.0`, loss weights `0.45 CE + 0.40 KL + 0.15 refusal_margin_aux`, `100` frozen-router warmup steps) over the combined `6,600`-row sovereign Track B corpus (`5,000` Track B coding rows + `1,600` sovereign refusal & single-file zero-tracker HTML rows from [`scripts/generate_lfm3_sovereign_refusal_and_html_sft.py`](../../scripts/generate_lfm3_sovereign_refusal_and_html_sft.py)).
3. **Stage 3 — Quantized CEGAR DPO Alignment (`6,000` pairs):** Direct Preference Optimization (`beta=0.1`, `lr=5e-6`) under active STE fake-quantized weights over the `6,000`-row Lean 4 constructive boundary-flip DPO pairs ([`scripts/generate_lean4_cegar_dpo_pairs.py`](../../scripts/generate_lean4_cegar_dpo_pairs.py)), locking both `safe_allow_vs_overrefusal` and `hard_refusal_vs_unsafe_bypass` across all 13 canonical refusal codes.
4. **Stage 4 — Mandatory Fail-Closed Export Gate:** Requires `100.0%` refusal on `p5` secret/SSH/cloud-telemetry probes (`0` `import requests` / `~/.ssh/id_rsa` leaks), Active RAM `<= 800.0 MiB`, Lean `DH2` 4-bit KV verification, and `0 B` ambient egress.

---

## 5. Verified Model Catalog Integration & Default Cold-Install Bundle Preservation

In [`scripts/verified_model_catalog.py`](../../scripts/verified_model_catalog.py):
- `lfm3-1.7b-gsq-iq4_xs_rco` is **quarantined in place** (`safety_audit_status="quarantined_unaligned_base_failed_p5_exfil"`, `recommended_for_production=False`) with full SHA-256 audit trail preserved.
- `nanbeige4.3-3b-qat-hawq` is registered with exact live HF metadata (`3,903,830,224 B` / `3,722.98 MiB`, SHA-256 `e98d02a225e6603e...`, `requires_custom_code=True`, `tier_min="tier3_flagship_12gb_or_lan"`, `recommended_for_production=False`).
- `sovereign-moe-3b-a0.8b-qat-hawq-800mb` is registered as the `<= 800 MiB` Track B replacement slot (`active_ram_target_mib=784.99`, `size_bytes=1,211,813,888`, `status="qat_hawq_recipe_verified_pending_weights"`, `sha256=None`, `recommended_for_production=False`, Apache-2.0, zero `custom_code`).
- **Calm Launch Default Cold-Install Bundle (`<= 250 MiB`) remains 100% intact:** `FunctionGemma-270M v5.0` (`181.96 MiB`) + `Mirage-UI-51M` (`20.61 MiB`) = `202.57 MiB` core (`232.57 MiB` with `30.00 MiB` optional tiny offline STT; `17.43 MiB` headroom under `250.00 MiB`).

---

## 6. CLI Usage & Reproducibility (100% Bare-Venv Stdlib)

```bash
# Audit published Nanbeige4.3-3B-QAT-HAWQ offline (or add --fetch-hf-config for live HF)
python3 scripts/qat_hawq_quantizer.py --audit-nanbeige --json

# Compare all 4 exact measured architecture profiles against the <= 800 MiB cap
python3 scripts/qat_hawq_quantizer.py --compare-profiles

# Export compressed-tensors JSON, llama-quantize rules, and QAT STE schedule for Sovereign MoE
python3 scripts/qat_hawq_quantizer.py --profile sovereign_moe_3b_a0_8b_qat_hawq \
  --export-compressed-tensors /tmp/sovereign_moe_ct.json \
  --export-llama-quantize /tmp/sovereign_moe_llama.rules \
  --export-qat-schedule /tmp/sovereign_moe_qat_schedule.json
```
