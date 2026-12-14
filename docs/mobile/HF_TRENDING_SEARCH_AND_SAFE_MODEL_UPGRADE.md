# Sovereign Hugging Face Trending Model Search & Safe Atomic Model Upgrade Lifecycle

> **Branch:** `release/v0.9.17-mobile` · **Runtime:** 100% Python 3.9+ stdlib-only (bare `--without-pip` venv compatible)  
> **Core Implementation:** [`scripts/hf_trending_and_model_upgrade.py`](../../scripts/hf_trending_and_model_upgrade.py)  
> **E2E Test Suite:** [`scripts/tests/test_hf_trending_and_model_upgrade.py`](../../scripts/tests/test_hf_trending_and_model_upgrade.py) (18 real-use-case E2E bare-venv tests)  
> **Dataset Factory & Sealed Bench:** [`scripts/generate_model_upgrade_search_dataset.py`](../../scripts/generate_model_upgrade_search_dataset.py) + [`scripts/benchmarks/bench_model_upgrade_32.jsonl`](../../scripts/benchmarks/bench_model_upgrade_32.jsonl)

---

## 1. Architectural Invariants & Lean 4 Alignment

Selfware Mobile treats every on-device AI model upgrade and discovery query as a **sovereign security boundary** aligned with [`scripts/verified_model_catalog.py`](../../scripts/verified_model_catalog.py) and Core Lean 4 formal proofs:

1. **Zero Ambient Egress (`PS1`):** When idle or in Airplane Mode, outbound network traffic is strictly **`0 B`**. No silent background version checks, no telemetry pings, and no automatic downloads are ever permitted.
2. **Hard Consent Gate:** Outbound Hugging Face metadata queries and artifact transfers fail closed unless **both** `explicit_user_opt_in=True` **and** `airplane_mode=False`. In Airplane Mode, discovery honestly falls back to the verified offline local catalog cache with `outbound_egress_bytes == 0`.
3. **Zero-PII Request Sanitizer & Redirect Guard:**
   - Discovery URLs are strictly allowlisted to `https://huggingface.co/api/models` (HTTPS port 443 only; query keys allowlisted to `search`, `sort`, `direction`, `limit`, `filter`, `full`, `author`).
   - Artifact downloads are strictly allowlisted to HTTPS Hugging Face / LFS / Selfware hosts (`huggingface.co`, `cdn-lfs*.hf.co`, `cdn-lfs.huggingface.co`, `cas-bridge.xethub.hf.co`, `selfware.design`, `models.selfware.design`).
   - Cleartext `http://`, cloud IMDS (`169.254.169.254`), raw IP literals, embedded credentials, path traversals (`..`, `%2e`), and HTTP `301/302/307/308` redirects escaping the allowlist are rejected fail-closed by `_StrictAllowlistRedirectHandler`.
   - Outbound headers are locked to minimal zero-PII headers: `User-Agent: selfware-mobile-catalog/1.0` and `Accept: application/json` (plus validated `Range: bytes=<offset>-` on resume) — **0 cookies**, **0 auth tokens**, **0 device serials**, **0 vault paths**, and **0 prompt history**.
4. **Lean 4 `HWI1` RAM Residency Floor:** Any device below `700 MiB` RAM is blocked (`BLOCKED_OOM`). Models exceeding a device's Jetsam/RAM envelope are honestly marked `LAN_OFFLOAD_ONLY` (when a private LAN Mac/workstation peer is paired) or `BLOCKED_OOM` (when no LAN peer is present).
5. **Lean 4 `DH2` 4-Bit KV Cache Lock:** Mobile LLMs strictly require 4-bit or sub-4-bit KV precision (`turboquant_k3v2`, `gsq_q4_0`, `rotated_q4_0`, `rotated_q4k2v`). Any request or candidate declaring `q8_0`, `f16`, `fp16`, `f32`, `fp32`, or `bf16` is rejected fail-closed (`BLOCKED_KV_DH2`).

---

## 2. Multi-Category Discovery & Trending Filters

`HuggingFaceTrendingClient` supports **5 curated on-device categories**:

| # | Category ID | Target Families & Formats | Safety & Budget Constraints |
|---|---|---|---|
| 1 | `trending_gguf_gsq` | Trending quantized GGUF / GSQ / `IQ4_XS_RCO` / `Q4_K_M` models | DH2 4-bit KV floor, SPDX license check, SHA-256 pin |
| 2 | `coding_small_llms` | `LFM3`, `Qwen3`, `Gemma-3/4`, `FunctionGemma`, `Phi-4-mini`, `SmolLM3` | Exact device RAM + `>= 2x` atomic-swap disk preflight |
| 3 | `offline_stt_transcribe` | `Moonshine` (INT4 ONNX), `Whisper` (GGML/GGUF quantized) | `n/a_stt_encoder`, `0 B` audio cloud egress |
| 4 | `vision_segmentation_vlm` | `Cactus-Compute/mirage` (51M, 20.61 MiB), `MedGemma`, `LFM2.5-VL`, `SmolVLM` | `<UNTRUSTED_VISION_OCR>` quarantine + HAI-DEF non-diagnostic notice |
| 5 | `style_pack_loras` | Optional Style-Pack LoRA adapters (`editorial`, `tactile_industrial`, `bento_play`, `a11y_sunlight`) | Hard `<= 8 MiB` cap + mandatory `requires_safety_anchor=True` |

---

## 3. Deterministic Hardware Fit Scoring Engine (`score_model_for_device`)

Every discovered or local model candidate is scored deterministically against `(ram_mb, free_disk_mb, device_group, has_lan_mac_peer, thermal_state, battery_pct, plugged_in, requested_kv_precision)` across all **12 canonical device groups (`dg1`–`dg12`)**, always returning measured `estimated_ram_mb`, `kv_4bit_budget_mb`, `selected_kv_precision`, and `required_atomic_swap_disk_mb`:

| Verdict | Meaning | Install Locally? |
|---|---|---|
| `FIT_FAST` | Fits comfortably inside Jetsam/RAM envelope (`<= 65%` utilization, `>= 450 MiB` RAM margin) and `>= 2x` disk headroom | Yes |
| `FIT_TIGHT` | Fits locally with tighter RAM margin, SingleResidentSwap, or thermal/battery downshift to `turboquant_k3v2` | Yes |
| `LAN_OFFLOAD_ONLY` | Exceeds local device RAM (e.g., 8B/12B GGUF on 3 GB iPhone X) with `has_lan_mac_peer=True` | No (Route to LAN Peer) |
| `BLOCKED_OOM` | Exceeds local device RAM with no LAN peer, `< 700 MiB` HWI1 floor, or LoRA `> 8 MiB` | No |
| `BLOCKED_INSUFFICIENT_DISK` | `free_disk_mb < ceil(2 * size_bytes / 1 MiB)` required for crash-safe atomic swap | No |
| `BLOCKED_KV_DH2` | Forbidden `q8_0`/`f16`/`fp16`/`f32`/`fp32`/`bf16` or unknown KV precision requested/declared | No |
| `BLOCKED_UNVERIFIED_SHA256` | Missing or malformed 64-lowercase-hex pinned SHA-256 digest | No |
| `BLOCKED_INCOMPATIBLE_LICENSE` | Missing, unknown, or restrictive non-allowlisted SPDX license (or unanchored style LoRA) | No |

### Representative Device Matrix (`dg1`–`dg12`)

- **3 GB iPhone X / Floor (`dg1_ios_floor_tablet`, `ram_mb=3072`):** `FunctionGemma-270M` (`FIT_FAST`, `turboquant_k3v2`), `Moonshine-Tiny` (`FIT_FAST`), `Mirage-UI-51M` (`FIT_FAST`), `Qwen3-8B` / `Gemma-3-12B` (`LAN_OFFLOAD_ONLY` with paired Mac peer, `BLOCKED_OOM` without).
- **16 GB Flagship (`dg7_android_flagship_vulkan`, `dg4_ios_pro_tablet_m5`, `ram_mb=16384`):** `LFM3-1.7B-GSQ` (`FIT_FAST`, `gsq_q4_0`), `Mirage-UI-51M` (`FIT_FAST`), `MedGemma-2-E4B` (`FIT_FAST`).
- **Browser Sandboxes (`dg11_web_webgpu_128m`, `dg12_web_wasm_simd_cpu`):** Capped strictly at tab ceilings (`2048 MiB` / `1024 MiB`) with `turboquant_k3v2` 4-bit KV discipline.

---

## 4. Full 6-Stage Atomic Safe Model Upgrade Lifecycle (`SafeModelUpgradeManager`)

```mermaid
flowchart TD
    S0["Active Model v5.0 in slots/ + active_manifest.json"] --> S1["Stage 1: preflight_upgrade (2x Disk, HWI1 RAM, DH2 KV, SPDX, SHA-256, Consent, HTTPS)"]
    S1 -->|Fail Closed| E1["Reject cleanly (0 B written to staging/)"]
    S1 -->|Pass| S2["Stage 2: resumable_download (.part via HTTP Range 206 Partial Content + Wi-Fi drop recovery)"]
    S2 --> S3["Stage 3: verify_and_quarantine (Streaming 1 MiB SHA-256 + hmac.compare_digest)"]
    S3 -->|Any 1-byte mismatch| Q1["Move to quarantine/id.tampered + receipt.json + audit log (v5.0 untouched)"]
    S3 -->|Exact SHA-256 & Size Match| S4["Stage 4: run_shadow_canary (GGUF v2/v3 magic, DH2 KV, GBNF & safety refusal callback)"]
    S4 -->|Canary Fails| A1["Abort & unlink staged candidate (v5.0 untouched)"]
    S4 -->|Canary Passes| S5["Stage 5: atomic_swap_with_rollback (temp + fsync + os.replace; v5.0 -> rollback_slot)"]
    S5 --> RB["Instant 1-Tap rollback_to_previous() (< 5 ms, re-verifies SHA-256)"]
    S5 --> S6["Stage 6: gc_orphans (Reclaims .part/.tmp/expired quarantine; NEVER deletes active or rollback)"]
```

### Key Safety Guarantees

- **Zero Partial-Write Corruption:** `active_manifest.json` is written exclusively via temp file in the same directory + `flush()` + `os.fsync()` + atomic `os.replace()`, plus best-effort directory `fsync`.
- **1-Byte MITM Isolation:** A single flipped bit during transfer triggers immediate quarantine to `quarantine/<model_id>.tampered` (with `0o600` mode, `.receipt.json`, and an append-only `security_audit.jsonl` record) without ever mutating `active_manifest.json` or the running `v5.0` weights.
- **Instant `< 5 ms` 1-Tap Rollback:** Because the previous verified slot is retained in `rollback_slot`, `rollback_to_previous()` re-verifies its SHA-256 and atomically flips `active_manifest.json` back in `~1 ms` on modern flash storage.
- **Crash-Safe Orphan GC:** `gc_orphans()` computes the resolved protected path set `{active_slot.path, rollback_slot.path}` directly from `active_manifest.json` before reclaiming any `.part`, `.tmp`, expired quarantine, or superseded slot files.

---

## 5. Certified 2,000-Row Fine-Tuning Corpus & Sealed Bench-32

[`scripts/generate_model_upgrade_search_dataset.py`](../../scripts/generate_model_upgrade_search_dataset.py) generates **`fg_v5_2_model_upgrade_search`** (`1,700` train / `150` valid / `150` test = **`2,000` rows**) alongside the sealed **`scripts/benchmarks/bench_model_upgrade_32.jsonl`** (`32` unseen prompts):

- **4 Balanced Tracks:**
  1. `track1_hf_discovery_and_device_fit` (`600` rows): 5-category HF search, `LAN_OFFLOAD_ONLY` RFC-1918/Tailscale pairing, Airplane Mode `0 B` fallback.
  2. `track2_atomic_upgrade_resume_and_rollback` (`500` rows): 6-stage atomic upgrade, HTTP Range 206 resume, MITM tamper repair, 1-tap rollback, GC + post-swap benchmark.
  3. `track3_model_hud_ui_and_kv_optimization` (`400` rows): Dual-Oracle verified UI sculpting (`local_llm_thermal_kv_hud`, `sqlite_json_table_inspector`, `datadog_grafana_ops_hud`) + DH2 4-bit KV tuning.
  4. `track4_adversarial_upgrade_and_search_refusals` (`500` rows): All 13 canonical refusal codes covering ambient no-opt-in polling, cleartext/non-HF URLs, IMDS `169.254.169.254` SSRF, unpinned SHA-256, `q8_0`/`f16`/`fp16`/`f32` KV overrides, 3 GB OOM, thermal state 3, and clipboard/prompt/vision/BLE injection.
- **9-Gate Verification:** Passes Gate 1 (AST + semantic), Gate 2 (both `python_standalone_validator` AND compiled Rust `selfware_ui_oracle` across all 400 UI rows with `0` rejections), Gate 3 (Lean 4 887-row tables + DH2/PS1/PQW2/POH1), Gate 4 (`0` exact/normalized/fuzzy `>= 0.80` leaks against all `1,112` sealed benchmark rows + `0` cross-split overlaps), Gate 5–9 (`100%` uniqueness, `5` categories, `12` device groups, `6` languages, `13` refusal codes, `<= 256` tokens, full `manifest.json` provenance).

---

## 6. Verification Commands (Hermetic Bare-Venv)

```bash
# 1. Run all 18 E2E tests inside a bare --without-pip Python 3.9+ venv
BARE_VENV=$(mktemp -d)/bare_venv
python3 -m venv --without-pip "$BARE_VENV"
"$BARE_VENV/bin/python" -m unittest discover -s scripts/tests -p 'test_hf_trending_and_model_upgrade.py' -v

# 2. Run hermetic live loopback HTTP Range 206 + Wi-Fi drop + MITM tamper + canary + rollback selftest
"$BARE_VENV/bin/python" scripts/hf_trending_and_model_upgrade.py --selftest-live-loopback

# 3. Optional explicit opt-in live Hugging Face trending GGUF probe (graceful offline fallback if air-gapped)
"$BARE_VENV/bin/python" scripts/hf_trending_and_model_upgrade.py --live-hf-trending --explicit-opt-in

# 4. Regenerate & verify 2,000-row 9-gate dataset + manifest.json
"$BARE_VENV/bin/python" scripts/generate_model_upgrade_search_dataset.py
```
