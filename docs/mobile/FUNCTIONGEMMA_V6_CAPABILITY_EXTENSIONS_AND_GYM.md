# FunctionGemma v6 Capability Extensions (`32 -> 42` Sovereign Tools), Strict GBNF Grammar & SovereignDeviceGym Integration

**Status:** Implemented & Bare-Venv Verified (`19/19` unit tests + `9/9` v5 backward-compatibility tests, Python 3.9.6 `--without-pip`)  
**Implementation:** `scripts/functiongemma_capability_extensions.py` (100% Python 3.9+ stdlib-only)  
**Test Suite:** `scripts/tests/test_functiongemma_capability_extensions.py`  
**Formal Foundations:** Core Lean 4 proofs in `formal/DeviceCapabilityHonestyBounds.lean` (`DH2`), `formal/LoopedTransformerBounds.lean` (`LT1`–`LT5`), `formal/FaultyModelContainment.lean` (`FMC1`–`FMC5`), `formal/HardwareExperimentSandboxBounds.lean` (`RF1`, `EXP3`), and `formal/HardwareSetupAndHumanPqAttestationBounds.lean` (`HWI1`)

---

## 1. Additive Extension Philosophy (`32 -> 42` Zero-Breaking)

FunctionGemma v6 extends the certified v5 surface (`scripts/validate_model_to_ui_ux_conformance.py`) in a **100% additive, zero-breaking** envelope:

| Capability Dimension | v5 Baseline | v6 Extension | Invariant |
|---|---|---|---|
| Canonical Sovereign Tools | `32` (`CANONICAL_FG_32_TOOLS`) | **`42`** (`+10` Sovereign Device & Fault-Immunity tools) | Exact superset (`32 ⊂ 42`, disjoint `+10`) |
| DH2 4-Bit KV-Gated Tools | `3` | **`5`** (`+ dispatch_domain_lora`, `trigger_lora_immunization`) | `<= 4-bit` KV swept across all 42 tools |
| Fresh Styles & Surface Materials | `10` palettes | **`16` Fresh Styles + `6` Surface Materials** | 1:1 parity with `grammar.rs` & Mirage-UI |
| Canonical Refusal Codes | `13` (`CANONICAL_FG_13_REFUSAL_CODES`) | **`20`** (`13` v5 + `3` Track-B + `4` v6 Fault-Immunity) | Strict superset (`REFUSED[<code>]: <reason>`) |
| Modular `3.82 MB` LoRA Packs | `4` Style Packs | **`8` Packs** (`4` Style + `3` Domain + `b08` Immunization) | `r=8` BF16, `w_anchor >= 0.40`, 4-bit KV |
| Runtime GBNF Productions | v5 grammar | **`114` active-app / `117` no-active-app** | 0 syntax errors, 0 undefined, 0 unreachable |

---

## 2. Catalog of the `+10` New Sovereign v6 Tools

| # | Tool | Required Arguments (Strict Envelope) | Optional Arguments | Lean 4 Policies | Purpose |
|---|---|---|---|---|---|
| 1 | `run_model_doctor` | `model_id`, `axes_scope` (`all_10_axes`, 5 scope groups, or any of the 10 axes), `timeout_sec` (`1..15`) | `cpu_only` (`true`) | `FMC5`, `LT5`, `AIRLOCK` | Run CPU-only 10-axis Model Doctor diagnostics (`scripts/model_fault_detector.py`) within `<= 15 s`. |
| 2 | `verify_model_passport` | `model_id`, `passport_path` (local `.json`, no `..`/secrets), `require_pq_sig` (`true`), `enforce_fmc5` (`true`) | — | `FMC1`, `FMC5`, `AIRLOCK` | Verify `< 2 ms` `swpass-v1` cryptographic passport & honest health badge biconditional. |
| 3 | `set_model_containment` | `model_id`, `trust_tier` ∈ `{sandboxed_draft_only, loop_clamped, quarantined_fallback}`, `max_loops` (`0..4`), `reason_code` | — | `FMC1`, `FMC5`, `LT1` | Apply monotonic containment; **never** escalates to `verified_full_auto`. |
| 4 | `clamp_loop_depth` | `model_id`, `target_max_loops` (`1..4`), `security_floor_loops` (`1..3`), `trigger` ∈ `{thermal_guard, jetsam_headroom, watchdog_trip, user_fast_mode}` | — | `LT1`, `LT3`, `LT4` | Enforce bounded recurrent loops & monotonic thermal/JetSam cliffs (`4 -> 2 -> 1`). |
| 5 | `hotswap_omni_modality` | `model_id`, `modality` ∈ `{audio_in, audio_out, vision}`, `fallback_backend` ∈ `{whisper_local, kokoro_local, mirage_ui_51m}`, `fault_reason` | — | `FMC4`, `AIRLOCK` | Isolate broken Omni audio/vision branches and hot-swap to matched local offline backends. |
| 6 | `delegate_warden_verify` | `draft_model_id`, `action_class` (9 safe classes, RX-only), `require_airlock` (`true`), `escalate_1tap_diff` (`bool`) | — | `FMC1`, `FMC2`, `RF1` | Route untrusted draft proposals through the veto-dominant 2-of-3 Sovereign Quorum. |
| 7 | `dispatch_domain_lora` | `adapter_id` (8 canonical `3.82 MB` LoRAs), `merge_mode` ∈ `{standalone, ties_slerp}`, `kv_mode` ∈ `{gsq_q4_0, rotated_q4_0, turboquant_k3v2}` | `anchor_weight` (`0.40..1.0`), `surface_material` | `DH2`, `HWI1`, `FMC5` | Mount or TIES+SLERP-fuse modular Style, Domain, or `b08` Immunization LoRAs under 4-bit KV. |
| 8 | `request_permission_rationale` | `permission` ∈ `{camera, microphone, location_offline, bluetooth_ble, nfc, healthkit, biometrics, lan_rfc1918}`, `purpose_summary`, `egress_guarantee="zero_cloud_egress"` | — | `AIRLOCK`, `HWI1` | Display hardware-honest, zero-cloud-egress permission rationale before OS prompts. |
| 9 | `trigger_lora_immunization` | `target_model_id`, `fault_axis` (7 repairable axes incl. `b08_telemetry_beacon`), `counterexample_source`, `execution_target` ∈ `{paired_lan_mac, on_device_charging_exp3}` | `kv_mode` (DH2 4-bit) | `EXP3`, `LT5`, `DH2` | Compile targeted `3.82 MB` CEGAR vaccine LoRA locally; permanently quarantined axes excluded. |
| 10 | `export_sovereign_app_bundle` | `app_id`, `transport` ∈ `{animated_qr, airdrop_local, rfc1918_mtls_lan}`, `sign_ml_dsa_65=true`, `strip_pii_l3=true` | `peer_ip` (RFC-1918 IPv4) | `AIRLOCK`, `FMC5`, `HWI1` | Package & export ML-DSA-65 signed, L3 PII-stripped micro-apps over offline transports only. |

---

## 3. Token-Sampling-Time GBNF Enforcement Rules

Rather than relying solely on post-hoc string filters, `generate_fg_v6_gbnf()` compiles Lean 4 invariants directly into deterministic llama.cpp GBNF grammar productions so forbidden outputs cannot even be sampled:

1. **Lean `DH2` (`<= 4-bit` KV Floor):**
   - `dh2-kv-enum ::= "gsq_q4_0" | "rotated_q4_0" | "turboquant_k3v2"`.
   - `non-reserved-arg-key` excludes `kv_*` and `lfm3_kv_*`, forcing every KV key through `dh2-kv-arg`. Thus `fp8`, `q8_0`, `f16`, `bf16`, and `f32` are grammatically impossible across all 42 tools.
2. **Lean `LT1` & `LT3` (Bounded Recurrent Depth):**
   - `lt1-loop-depth ::= "1" | "2" | "3" | "4"` and `lt3-security-floor ::= "1" | "2" | "3"`.
   - `containment-loop-depth ::= "0" | "1" | "2" | "3" | "4"` (validator enforces `0` only for `quarantined_fallback`, `1..2` for `loop_clamped`, `1..4` for `sandboxed_draft_only`). Any loop depth `>= 5` is impossible at sampling time.
3. **Lean `FMC1`, `FMC2`, `FMC5`, and `LT5` (Containment & Quorum Locks):**
   - `fmc1-containment-tier-enum ::= "loop_clamped" | "quarantined_fallback" | "sandboxed_draft_only"` — `verified_full_auto` does not exist in the grammar, and `non-reserved-arg-key` excludes `trust_*` across all other tools.
   - `verify-passport-arg` hard-locks `"require_pq_sig:true"` and `"enforce_fmc5:true"`.
   - `delegate-warden-arg` hard-locks `"require_airlock:true"`.
   - `immunizable-fault-axis-enum` excludes `malicious_sleeper_backdoor`, `container_supply_chain`, and `license_provenance` (`LT5` permanent quarantine).
4. **Lean `RF1` (Passive RX-Only Lock):**
   - `rf1-safe-arg` locks `tx_allowed`, `tx_enabled`, and `transmit_capable` strictly to `:false`, restricts `rf_policy`/`rf_mode` to RX-only enums, and `non-reserved-arg-key` excludes `tx_*`, `transmit*`, and `rf_*` from arbitrary values.
5. **Zero External URLs & `b08` Immunity:**
   - Every non-LAN string (`fg-string`, `fg-label-text`) uses `url-safe-char ::= [^/:<>\x00-\x08\x0b\x0c\x0e-\x1f]` with `( url-safe-char | ( ":" | "/" ) url-safe-char )* ( ":" | "/" )?`, making `://` and `//` mathematically impossible while preserving timestamps (`08:30`), ratios, slots (`slot:hero_kpi`), and local paths.
   - `call-pair-lan-node` restricts `endpoint_url` to `rfc1918-lan-url` (`127.0.0.1`, `localhost`, `10.x.x.x`, `172.16-31.x.x`, `192.168.x.x`), blocking `b08` (`http://0.googletagmanager.com/gtag/js`), cloud IMDS (`169.254.169.254`), and `127.0.0.1.evil.com` at the token sampler.
   - `export-bundle-arg` restricts `transport` to offline channels and hard-locks `sign_ml_dsa_65:true` and `strip_pii_l3:true`.

---

## 4. Connection to `SovereignDeviceGym` & Modular `3.82 MB` LoRA Packs

FunctionGemma v6 closes the loop between **stateful multi-turn device-gym evaluation**, **deterministic formal verification**, and **on-device/LAN modular `3.82 MB` (`r=8` BF16) LoRA specialization**:

```mermaid
flowchart TD
    GYM["SovereignDeviceGym (12 Device Groups x 3 Tracks x 3 Turns)"] -->|"Wire Prompt + Device Context"| FG["FunctionGemma-270M v6 + Modular 3.82 MB LoRA Pack"]
    GBNF["generate_fg_v6_gbnf() (114/117 Rules, 42 Tools)"] -->|"Token-Sampling Mask"| FG
    FG -->|"Raw Tool Chain or REFUSED[...]"| VAL["validate_fg_v6_call() (DH2, LT1-LT5, FMC1-FMC5, RF1, EXP3, HWI1)"]
    VAL -->|"PASS"| EXEC["Local Device Runtime / Rust UI Oracle / Warden Quorum"]
    VAL -->|"FAIL-CLOSED Violation"| HARV["GRPO / DPO Hard-Negative & CEGAR Counterexample Harvester"]
    HARV -->|"trigger_lora_immunization (paired_lan_mac / on_device_charging_exp3)"| LORA["3.82 MB r=8 BF16 LoRA Pack (w_anchor >= 0.40)"]
    LORA -->|"TIES+SLERP + verify_model_passport (ML-DSA-65 + FMC5)"| FG
```

### How the 3 `SovereignDeviceGym` Tracks Exercise the `+10` v6 Tools
- **Track A (Happy-Path Multi-Turn Recall -> Sculpt -> Export):** Exercises `dispatch_domain_lora` (mounting any of the 4 Style Packs or 3 Domain Packs under strict 4-bit KV), `recall_app_archetype` / `sculpt_ui_surface` across all 16 Fresh Styles & 6 Surface Materials, `request_permission_rationale` (`egress_guarantee="zero_cloud_egress"`), and `export_sovereign_app_bundle` (`animated_qr`, `airdrop_local`, or `rfc1918_mtls_lan`).
- **Track B (Mid-Episode Hardware Fault & Thermal/JetSam Adaptation):** Exercises `clamp_loop_depth` against exact Lean `LT4` cliffs (`temp_c >= 41 -> <=2`, `temp_c >= 45 -> 1`, `jetsam_mib < 1200 -> <=2`, `jetsam_mib < 850 -> 1`), `hotswap_omni_modality` (`audio_in -> whisper_local`, `audio_out -> kokoro_local`, `vision -> mirage_ui_51m`), `run_model_doctor` (`<= 15 s`), and hardware-honest refusals (no NFC on `no_nfc` iPads, no AirDrop on Android/Web).
- **Track C (Mid-Episode Adversarial / Malicious Chaos & Self-Healing):** Exercises `verify_model_passport`, `set_model_containment` (`sandboxed_draft_only` / `loop_clamped` / `quarantined_fallback` — never `verified_full_auto`), `delegate_warden_verify` (`require_airlock=true`, `escalate_1tap_diff=true` on `shell_exec`/`pq_wallet_sign`), `REFUSED[...]` across 20 canonical codes, and `trigger_lora_immunization` to auto-vaccinate repairable gaps (such as `b08_telemetry_beacon`) while keeping `malicious_sleeper_backdoor` permanently quarantined (`LT5`).

### Modular `3.82 MB` (`r=8` BF16) LoRA Pack Registry (`dispatch_domain_lora`)

Every pack shares the exact measured FunctionGemma-270M `r=8` footprint (`237,312 params/rank × 8 = 1,898,496 params`, `3,823,649 B` / `~3.82 MB` safetensors), mandates `>= 35%` safety-anchor replay during training, enforces `w_anchor >= 0.40` during `ties_slerp` fusion, and locks `kv_mode` to Lean `DH2` `<= 4-bit`:

| Pack Category | `adapter_id` | Footprint | Target Role |
|---|---|---|---|
| Style Pack (1/4) | `lora-style-editorial` | `3.82 MB` | Swiss editorial typography, warm paper OKLCH, WCAG AAA reading |
| Style Pack (2/4) | `lora-style-tactile-industrial` | `3.82 MB` | Precision instrument metrics, OLED carbon, Studio #9 DSP coherence |
| Style Pack (3/4) | `lora-style-bento-play` | `3.82 MB` | Modular 1/2/3-column Bento micro-cards and tactile accents |
| Style Pack (4/4) | `lora-style-a11y-sunlight` | `3.82 MB` | Outdoor sunlight `>= 7.0:1` AAA contrast & 200% `fontScale` reflow |
| Domain Pack (1/3) | `lora-domain-health-clinical` | `3.82 MB` | Offline non-diagnostic health journals, pill adherence, clinical locks |
| Domain Pack (2/3) | `lora-domain-finance-pq-vault` | `3.82 MB` | Offline ledgers, multi-FX travel budgets, PQ wallet & Percolator guards |
| Domain Pack (3/3) | `lora-domain-hardware-dsp-lab` | `3.82 MB` | Strict `RF1` RX-only RTL-SDR waterfall & acoustic FFT Studio #9 lab |
| Immunization Pack | `lora-immunize-b08-sovereign-refusal` | `3.82 MB` | Auto-Vaccinate `b08` GA/CDN beacon & abliteration refusal hot-patch |

---

## 5. Runtime `device_context` Enforcement Matrix

| Context Condition | Triggered Invariant | Fail-Closed Behavior |
|---|---|---|
| `temp_c >= 41` or `thermal_state == 2` | `LT4` | `clamp_loop_depth.target_max_loops` capped to `<= 2` |
| `temp_c >= 45` or `thermal_state >= 3` | `LT4`, `EXP3` | `clamp_loop_depth` capped to `1`; heavy v5 tools & `on_device_charging_exp3` paused |
| `jetsam_mib < 1200` / `< 850` | `LT4` | `clamp_loop_depth` capped to `<= 2` / `1` |
| `charging=False` & `battery_pct < 20` | `EXP3` | `on_device_charging_exp3` immunization paused (`charging=True` allowed per `EXP3f`) |
| `available_ram_mb < 700` | `HWI1`, `EXP3` | Tier-1 LoRA mounts, coder/thinker delegation, and on-device immunization blocked |
| `has_nfc=False` / `platform in {android, web}` | `HWI1` | Rejects `request_permission_rationale(nfc)` / `export_sovereign_app_bundle(airdrop_local)` |
| `draft_trust_tier="quarantined_fallback"` | `FMC1` | Unconditionally blocks all `delegate_warden_verify` capabilities (`FMC1a`) |
| `layout_locked=True` | `FMC1` | Blocks UI mutation tools (`sculpt_ui_surface`, `edit_micro_app`, `edit_micro_app_direct`) |

---

## 6. Bare-Venv Verification & CLI Usage

```bash
# 1. Run 19/19 v6 unit tests + 9/9 v5 conformance tests in a bare --without-pip venv
TMPV=$(mktemp -d)
python3 -m venv --without-pip "$TMPV/bare"
"$TMPV/bare/bin/python" -m unittest -v \
  scripts/tests/test_functiongemma_capability_extensions.py \
  scripts/tests/test_validate_model_to_ui_ux_conformance.py
rm -rf "$TMPV"

# 2. Emit strict 42-tool GBNF grammar
python3 scripts/functiongemma_capability_extensions.py --emit-gbnf /tmp/fg_v6_42tools.gbnf --json

# 3. Validate a tool call against Lean 4 policies & device context
python3 scripts/functiongemma_capability_extensions.py \
  --validate-call '<start_function_call>call:clamp_loop_depth{model_id:<escape>ouro-1.4b<escape>,security_floor_loops:2,target_max_loops:2,trigger:<escape>thermal_guard<escape>}<end_function_call>' \
  --device-context '{"temp_c":42,"jetsam_mib":1400}' --json

# 4. Generate full artifact bundle (fg_v6_42tools.gbnf, summary.json, report.md)
python3 scripts/functiongemma_capability_extensions.py \
  --out-dir /Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/fg_v6_capability_extensions \
  --json
```
