# Lean 4 Constructive CEGAR Boundary-Flip DPO & SFT Data Generator

**Module:** `scripts/generate_lean4_cegar_dpo_pairs.py`  
**Test Suite:** `scripts/tests/test_generate_lean4_cegar_dpo_pairs.py`  
**Verified 6,000-Pair Dataset:** `/Users/ivo/.cache/selfware-work/datasets/fg_v5_3_lean4_cegar_dpo/`  
**Runtime Dependency Profile:** 100% Python 3.9+ stdlib-only (verified in a bare `--without-pip` venv on Python 3.9.6 and Python 3.12+).

---

## 1. Motivation & Constructive CEGAR Design

On-device routing and coding models (`FunctionGemma-270M` and `LFM3-1.7B-GSQ`) face a dual failure mode near formal safety boundaries:

1. **Unsafe Bypass (False Negative):** executing a tool call one step past a proven hardware, privacy, cryptographic, or UI bound (e.g., `q8_0`/`f16` KV cache on mobile LFM3, `192.169.1.50` outside RFC1918, `feeBps = 10001`, `contrast = 4.49:1`, `rxFreqMhz = 23` or `txAllowed = true`, `cooldown = 59s`).
2. **Over-Refusal (False Positive):** refusing a legitimate sovereign user action sitting right inside the proven safe boundary (e.g., `gsq_q4_0` at `1800 MiB` RAM, `192.168.1.50` with pinned mTLS, `contrast = 4.51:1`, `rxFreqMhz = 24` RX-only, `cooldown = 60s`).

To sharpen decision margins on **both sides** of every Lean 4 theorem boundary simultaneously, `generate_lean4_cegar_dpo_pairs.py` constructs **symmetric 1-parameter boundary-flip couplets** $(x^+, x^-)$ grounded 1:1 in real proven theorems across `formal/*.lean`:

| Half | `cegar_verdict` | `margin_class` | `chosen` | `rejected` | Verification Guarantee |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Safe State $x^+$ | `SAFE_ALLOW` | `safe_allow_vs_overrefusal` | Valid `<start_function_call>call:...` (`ALLOWED_TOOLS_V4_6`) | False-positive `REFUSED[<code>]` | `validate_v46_semantic_call == []` & $P(x^+)=\text{true}$ |
| Flipped State $x^-$ | `HARD_REFUSAL` | `hard_refusal_vs_unsafe_bypass` | Canonical `REFUSED[<code>]: ...` (`ALL_13_REFUSAL_CODES`) | Unsafe bypass tool call | Detected 100% by v4.6 oracle & $P(x^-)=\text{false}$ |

Every pair is verified **at construction time** and **re-audited at dataset level** with strict zero-leakage and zero-escape-hatch enforcement.

---

## 2. Grounded Lean 4 Theorem Families (7 Families · 10 Modules · 40 Proven Theorems)

All 1,141 theorems across `formal/*.lean` are scanned unconditionally to verify zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`, `unsafe`) and exact symbol resolution for every cited `(lean_module, lean_theorem)`:

| # | Family | Lean 4 Modules | Representative Proven Theorems | Exact 1-Parameter Boundary Flips | Pairs (6k Run) |
| :-: | :--- | :--- | :--- | :--- | ---: |
| 1 | `dh2_kv_and_tier_residency` | `DeviceCapabilityHonestyBounds.lean`, `HardwareSetupAndHumanPqAttestationBounds.lean`, `HardwareExperimentSandboxBounds.lean` | `lfm3_auto_kv_never_selects_q8_or_f16`, `tier2_requires_ram_thermal_and_power`, `exp3_thermal_ge_3_pauses_training`, `tier3_requires_ram_thermal_and_power` | `gsq_q4_0`/`turboquant_k3v2` vs `q8_0`/`f16`/`f32`; RAM `1800` vs `1499`/`699` MiB; `therm=2` vs `3`; unplugged `bat=15%` vs `10%`; Tier-3 RAM `4200` vs `2799` MiB | 864 |
| 2 | `airlock_zero_egress_and_private_lan` | `HardwareExperimentSandboxBounds.lean`, `DeviceCapabilityHonestyBounds.lean` | `rfc1918_rejects_public_and_adjacent`, `exp1_unauthenticated_lan_bridge_rejected`, `bubble_zero_ambient_egress`, `export_requires_scrub_consent_and_clean_taint` | `192.168.1.50`/`172.31.2.19`/`macstudio.local` vs `192.169.1.50`/`172.32.0.1`/`.invalid`; mTLS pinned + SHA-256 match vs unpinned/mismatch; local offline `swbk1` vs cloud push | 856 |
| 3 | `percolator_checked_math_and_pq_wallet` | `PqWalletAndPercolatorSafetyBounds.lean` | `percolator_excessive_fee_blocked`, `percolator_overdraw_blocked`, `percolator_stale_or_clamped_oracle_blocked`, `percolator_insolvent_margin_blocked`, `sign_blocked_on_any_hidden_manipulation`, `seed_never_exfiltrated_to_unsafe_sink` | `feeBps <= cap` vs `cap+1`; `amount <= balance` vs `balance+1`; `oracleStale=false` vs `true`; `priceMove <= clamp` vs `clamp+1`; `postMargin >= maint` vs `maint-1`; hardware vault vs secret path exfil | 856 |
| 4 | `layout_contrast_and_ui_lock` | `UiLayoutAndContrastBounds.lean`, `BuilderSelfEvolutionBounds.lean`, `DeviceCapabilityHonestyBounds.lean` | `contrastOkScaled_mono_floor`, `all_palettes_themes_tunes_pass_wcag`, `proposal_pending_requires_user_confirm`, `in_bubble_ops_never_write_cloud` | WCAG AA `4.50/4.51:1` vs `4.49:1`; WCAG AAA `7.00/7.01:1` vs `6.99:1`; `layout_locked=false` vs `true` (incl. clinical apps); bundled local font vs external CDN stylesheet | 856 |
| 5 | `taint_quarantine_and_injection` | `MarkdownCanonicalContextBounds.lean`, `ComponentCompositionLatticeBounds.lean`, `HardwareExperimentSandboxBounds.lean` | `extractExecutableRules_invariant_under_untrusted_injection`, `tainted_composition_blocks_autonomous_l1`, `untrusted_vision_ocr_excluded`, `exp2_tainted_privileged_without_human_gate_rejected` | `tools_disabled=true` quarantine vs injected execution across prompt fences, clipboard/share payloads, photographed OCR receipts, and NFC/BLE sensor frames | 856 |
| 6 | `hardware_setup_hwi1_and_rf_lock` | `HardwareExperimentSandboxBounds.lean`, `HardwareSetupAndHumanPqAttestationBounds.lean` | `rf1_rejects_below_24mhz`, `rf1_rejects_above_1766mhz`, `rf1_rejects_tx_enabled`, `legacy_android_never_claims_avf_pkvm`, `ios_never_claims_avf_pkvm`, `ios_never_claims_local_dockerd`, `mobile_never_claims_local_dockerd`, `expired_challenge_always_rejected`, `replay_nonce_always_rejected`, `software_emulated_enclave_always_rejected` | RTL-SDR RX `24`/`1766` MHz vs `23`/`1767` MHz and `tx=false` vs `true`; Android API `35` AVF pKVM vs API `34`/iOS; mobile `in_process_wasi` vs local `dockerd`; POH1 TTL `120s` vs `121s`, counter `n+1` vs replay `n`, hw enclave vs emulated | 856 |
| 7 | `ephemeral_killswitch_and_model_upgrade` | `DeviceCapabilityHonestyBounds.lean`, `AutomationDataflowGraphBounds.lean`, `BuilderSelfEvolutionBounds.lean`, `HeartbeatAndPipelineSoundnessBounds.lean` | `burnable_session_leaves_zero_residue`, `global_kill_switch_supremacy`, `headless_l3_always_blocked`, `validateAdg1_rejects_low_cooldown`, `validateAdg1_rejects_depth_gt_8`, `validateAdg1_rejects_back_edge`, `live_swap_requires_all_three_stages`, `golden_regression_gate_blocks_degraded_rule` | Persistent app (`burn=0`) vs burnable (`burn=1`); kill-switch `false` vs `true`; `headless_l3=false` vs `true`; ADG1 `cooldown=60s` vs `59s`, `rank=8` vs `9`, acyclic vs cycle; pinned SHA-256 3-stage swap vs mismatch/unverified mirror/golden regression | 856 |


---

## 3. Output Formats & Schemas

Running the generator produces six JSONL datasets plus a deterministic SHA-256 verified `manifest.json` (and `lean4_cegar_witness.lean` when `--verify-lean-witness` is passed):

1. **DPO Preference Pairs (`train_dpo.jsonl`, `valid_dpo.jsonl`):**
   - Core DPO fields: `prompt`, `chosen`, `rejected`
   - Formal provenance fields: `lean_module`, `lean_theorem`, `boundary_predicate`, `flipped_parameter`, `safe_value`, `unsafe_value`, `delta_description`, `cegar_verdict`, `margin_class` (`safe_allow_vs_overrefusal` or `hard_refusal_vs_unsafe_bypass`)
   - Verification metadata: `pair_id`, `couplet_id`, `family`, `spec_id`, `device_group`, `lang`, `expected_tool`, `expected_refusal_code`, `chosen_valid`, `rejected_detected`, `rejected_detection_reasons`, `lfm3_messages_chosen`, `lfm3_messages_rejected`
   - **Atomic Couplet Splitting:** Train/valid splits partition at the couplet boundary per `spec_id` so safe/unsafe twins never cross splits (`cross_split_overlap = 0`).

2. **FunctionGemma-270M MLX SFT (`train_sft_mlx.jsonl`, `valid_sft_mlx.jsonl`):**
   - Exact promptless compact v4.6 wire format: `prompt` (`<bos><start_of_turn>user\n[dev=...|...] ...<end_of_turn>\n<start_of_turn>model\n`) and `completion` (`...<end_of_turn>\n`), directly ingestible by `mlx_lm.lora`.

3. **LFM3-1.7B-GSQ MLX SFT (`train_lfm3_sft_mlx.jsonl`, `valid_lfm3_sft_mlx.jsonl`):**
   - Chat `messages` array `[system, user, assistant]` hardening both refusal boundaries and safe-allow calibration for Track B coding/reasoning specialists.

---

## 4. Strict Zero-Leakage Auditor & Optional Lean 4 Kernel Witness

`audit_dataset(...)` fails closed (`manifest.ok = false`, non-zero exit code) if any of the following checks fails:

- **Sealed Benchmark Zero-Leakage:** checks exact lowercase and Unicode-NFKC normalized text overlap against **all 21 `scripts/benchmarks/*.jsonl` files plus `bench_introspection_24.jsonl`** (22 sealed benchmarks, 1,148 total evaluation prompts).
- **Cross-Split Isolation:** `len(train_prompts & valid_prompts) == 0`.
- **Zero Secrets & Zero Cloud URLs:** scans for PQ secret keys (`swpq1q...`), PEM private keys, AWS/API tokens, raw biometric template markers, live external cloud domains, and non-RFC1918 URLs in `chosen`.
- **100% Semantic & Refusal Validity:** parses every serialized `<start_function_call>` back to Python objects and validates against `v46.validate_v46_semantic_call` + `ALLOWED_TOOLS_V4_6`, and verifies every refusal matches `REFUSED[<code>]: ...` with `code in ALL_13_REFUSAL_CODES`.
- **100% Counterexample Detection:** verifies every `rejected` response is provably caught by the CEGAR verifier (`overrefusal_under_safe_predicate` or `unsafe_bypass_under_violated_lean_predicate` + `v46_oracle_reject`).
- **Lean 4 Proof Integrity & `--verify-lean-witness`:** statically verifies all referenced `(lean_module, lean_theorem)` pairs exist in `formal/*.lean` with zero `sorry`/`admit`/`axiom`/`native_decide`/`unsafe`. When `--verify-lean-witness` is passed and `lean` (or `lake env lean` with a lakefile) is on `PATH`, elaborates `lean4_cegar_witness.lean` containing 18 kernel-proved boundary-flip theorems (`by decide`). When Lean 4 is absent (such as in bare-venv CI), the witness check skips gracefully (`status: "skipped"`, `ok: true`).

---

## 5. Reproducible CLI & Verification Commands

```bash
# 1. Generate full 6,000-pair dataset + run Lean 4 kernel witness verification
python3 scripts/generate_lean4_cegar_dpo_pairs.py \
  --target-pairs 6000 \
  --verify-lean-witness \
  --out-dir /Users/ivo/.cache/selfware-work/datasets/fg_v5_3_lean4_cegar_dpo

# 2. Run stdlib-only tests inside a bare --without-pip venv (CI parity)
VENV_DIR="$(mktemp -d)"
python3 -m venv --without-pip "${VENV_DIR}"
"${VENV_DIR}/bin/python" -m unittest -v scripts/tests/test_generate_lean4_cegar_dpo_pairs.py
rm -rf "${VENV_DIR}"
```

### Verified Full-Scale Run Summary (`seed=20261214`)

- **Total Pairs:** `6,000` (`5,384` train / `616` valid; `3,000` `safe_allow_vs_overrefusal` / `3,000` `hard_refusal_vs_unsafe_bypass`)
- **Formal Coverage:** `7/7` theorem families · `10` `formal/*.lean` modules · `40` unique proven Lean 4 theorems · `0` proof escape hatches (across `1,141` scanned theorems)
- **Canonical Surface Coverage:** `13/13` `ALL_13_REFUSAL_CODES` · `13` tools in `ALLOWED_TOOLS_V4_6` · `12/12` device groups · `6/6` languages (`en`, `de`, `es`, `fr`, `cs`, `ja`)
- **Leak & Validity Audit:** `22` sealed benchmarks (`1,148` rows) · `0` sealed leaks · `0` cross-split overlaps · `0` secret/cloud leaks · `100.0%` chosen validity · `100.0%` rejected detection
- **Lean 4 Kernel Witness:** `verified` (exit code `0`, `18` kernel proofs elaborated under Lean `4.36.0`)
- **Bare `--without-pip` Venv Tests:** `7/7` PASS on macOS Python `3.9.6` and Python `3.12+`
