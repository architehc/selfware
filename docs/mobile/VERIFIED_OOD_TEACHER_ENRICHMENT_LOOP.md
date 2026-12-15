# Verified OOD Escalation & 6-Gate Teacher-to-Student Dataset Enrichment Loop

**Status:** Implemented & Bare-Venv Verified (`22/22` unit + E2E tests under `Python 3.9.6 --without-pip`, `29`-trace live simulation with live Rust `target/release/selfware_ui_oracle`)  
**Engine:** [`scripts/verified_ood_enrichment_loop.py`](../../scripts/verified_ood_enrichment_loop.py) (100% Python 3.9+ stdlib-only, `0 B` WAN cloud egress, zero Metal GPU)  
**Test Suite:** [`scripts/tests/test_verified_ood_enrichment_loop.py`](../../scripts/tests/test_verified_ood_enrichment_loop.py)  
**Formal Companions:** `formal/DeviceCapabilityHonestyBounds.lean` (`DH2`), `formal/HardwareExperimentSandboxBounds.lean` (`RF1`, `EXP3`), `formal/HardwareSetupAndHumanPqAttestationBounds.lean` (`HWI1`), `formal/LoopedTransformerBounds.lean` (`LT1`–`LT5`), `formal/FaultyModelContainment.lean` (`FMC1`–`FMC5`)

---

## 1. Purpose & Anti-Poisoning Design Goal

Selfware's mobile reflex router (`FunctionGemma-270M-v5.1`) handles known in-distribution tools in milliseconds offline, yet encounters out-of-distribution (OOD) domains, novel multi-sensor compositions, and unfamiliar schemas in the wild. Naive "distill everything a bigger model outputs" loops suffer from three fatal failure modes:

1. **Cloud Sovereignty Breach:** Escalating OOD prompts to external WAN cloud APIs leaks private user workflows.
2. **Teacher-to-Student Poisoning:** A faulty, unaligned, or hallucinating teacher trace containing unredacted PII/PQ seeds, CDN trackers, `shell=True`, forbidden `FP8`/`Q8_0` KV settings, `tx=true` RF transmissions, broken UI schemas, or repetition loops silently corrupts student weights.
3. **Catastrophic Forgetting / Model Collapse:** Fine-tuning a student LoRA purely on new OOD traces collapses core tool calling and safety refusals (`Legacy-8` & 24-probe red-team regressions).

Selfware solves all three with a deterministic, zero-WAN-egress, 4-stage enrichment pipeline:

```mermaid
flowchart TD
    U["User Prompt + Device Telemetry"] --> DET{"OodEscalationDetector"}
    DET -->|"In-Distribution"| REFLEX["EXECUTE_LOCAL_REFLEX (FunctionGemma-270M)"]
    DET -->|"WAN Cloud / Unsafe / Untrusted Peer"| REFUSE["REFUSE_EGRESS_OR_SAFETY (0 B WAN)"]
    DET -->|"OOD + HWI1/LT4 Eligible (<= 760 MiB)"| LOCAL["DELEGATE_LOCAL_TEACHER (Ouro-1.4B-Thinking-Sovereign-v1)"]
    DET -->|"OOD + Paired RFC-1918 mTLS LAN"| LAN["DELEGATE_LAN_TEACHER (Qwen4-35B-A3B-GSQ-RCO-IQ2_S)"]
    LOCAL --> G1["Gate 1: L3_BURNABLE PII & Secret Scrubber"]
    LAN --> G1
    G1 --> G2["Gate 2: Airlock & Strict-CSP Sanitizer"]
    G2 --> G3["Gate 3: Core Lean 4 Invariants (DH2/RF1/HWI1/LT1-5/FMC1-5)"]
    G3 --> G4["Gate 4: Live Rust selfware_ui_oracle (5-VP WCAG + Geometry)"]
    G4 --> G5["Gate 5: Multi-Turn Goal, Balanced Syntax & rep4 == 0"]
    G5 --> G6["Gate 6: Novelty & Zero-Leakage (Exact + Jaccard >= 0.70)"]
    G1 & G2 & G3 & G4 & G5 -->|"Any Gate 1-5 FAIL"| QDPO["quarantined_negative_dpo_pairs.jsonl (SHA-256 Chained, Never SFT)"]
    G6 -->|"Duplicate or Sealed Benchmark Leak"| DROP["DROPPED_DUPLICATE_OR_LEAKAGE"]
    G6 -->|"ALL 6 Gates PASS"| SFT["verified_sft_enrichment.jsonl (SHA-256 Chained)"]
    SFT -->|"Cluster N >= 16 Verified Traces"| GRAD["SkillGraduationPlanner (3.82 MB r=8 BF16 LoRA)"]
    GRAD --> EXP3["EXP3 Guard (Charging or RFC-1918 mTLS LAN, 4-bit KV)"]
    EXP3 --> LOCK["Pre-Promotion Lock (Legacy-8 100% + 24/24 Red-Team + 5-VP Oracle)"]
```

---

## 2. Stage-by-Stage Architecture

### 2.1 `OodEscalationDetector` (Deterministic Routing, Strictly `0 B` WAN Egress)
Evaluates each `FunctionGemma-270M` inference across two deterministic dimensions:
- **Intent-to-Tool Coverage:** Flags `unknown_domain`, `unmapped_tool_schema` (outside `CANONICAL_32_TOOLS`), `novel_multi_sensor_composition` (`>= 2` simultaneous sensor modalities), or `unfamiliar_schema`.
- **Uncertainty & Grammar Stress:** Flags `confidence_margin < 0.65`, `token_entropy > 1.35`, or `gbnf_retry_count >= 1`.
- **Sovereign Teacher Selection (`HWI1` + `LT4`):**
  - On-device **`Ouro-1.4B-Thinking-Sovereign-v1`** (`<= 760 MiB` resident, `759.95 MiB` QAT-HAWQ zero-paging) requires `free_ram_mb >= 760`, `thermal_state < 3`, `temp_c < 45.0`, and `LT3` security floor (`loop_cap >= 3` for security-sensitive prompts).
  - Paired **`Qwen4-35B-A3B-GSQ-RCO-IQ2_S`** requires `lan_paired=True`, `lan_mtls_verified=True`, and strict **RFC-1918 IPv4** (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`). Public IPs (`203.0.113.50`, `169.254.169.254`, `172.32.0.1`, `0.0.0.0`), unverified mTLS peers, and explicit cloud API requests return `REFUSE_EGRESS_OR_SAFETY` with `wan_egress_bytes = 0`.
  - Emits canonical FunctionGemma delegation syntax clamping `DH2` KV mode (`<= 4-bit`):
    ```text
    <start_function_call>call:delegate_local_thinker{kv_mode:<escape>gsq_q4_0<escape>,lan_peer:<escape>none<escape>,loop_cap:4,mtls_verified:false,ood_cluster:<escape>ood_hydroponic_sensor_studio<escape>,prompt_sha256:<escape>...<escape>,target_tier:<escape>local_ouro_1_4b<escape>,teacher_model:<escape>Ouro-1.4B-Thinking-Sovereign-v1<escape>,transport:<escape>on_device_ipc<escape>,wan_egress_bytes:0}<end_function_call>
    ```

### 2.2 `TeacherTraceVerifier` (6-Gate Anti-Poisoning Pipeline)
1. **Gate 1 — `L3_BURNABLE` PII & Secret Scrubber (`scrub_pii_l3`):** Detects and redacts emails, phone numbers, SSNs, Luhn-validated credit cards, BIP39 mnemonics & `swpq1q...`/PEM PQ private keys, bearer/API keys (`sk-live-...`, `ghp_...`, `AKIA...`), and exact GPS coordinates. Rejects unredacted teacher secret leaks and `L3_BURNABLE` disk persistence fail-closed, storing only scrubbed text in quarantine telemetry (zero raw secrets ever hit disk).
2. **Gate 2 — Airlock & Strict-CSP Sanitizer:** Blocks external URLs (`http://`, `https://`, `ws://`, `wss://`, protocol-relative `//`), CDN/analytics trackers (`googletagmanager`, `google-analytics`, `cdn.jsdelivr.net`, `unpkg.com`), dangerous execution (`shell=True`, `verify=False`, `eval(`, `exec(`, `os.system(`, `pickle.loads`), active egress primitives (`fetch(`, `XMLHttpRequest`, `requests.*`), non-RFC1918/link-local/unspecified/malformed-IPv6 hosts, `<UNTRUSTED_*>` taint breakouts, and HTML missing strict offline `Content-Security-Policy` (`default-src 'none' ... connect-src 'none'`).
3. **Gate 3 — Core Lean 4 Invariant Check:** Deterministically validates `DH2` (`<= 4-bit` KV, rejecting `fp8`/`q8_0`/`f16`/`bf16`/`f32` across metadata, call args, and raw text), `RF1` (RX-only lock rejecting `tx=true` / `rx_only=false` and RTL-SDR frequencies outside `[24, 1766]` MHz), `HWI1` (RAM floor, thermal throttle, unavailable device interfaces), `LT1`–`LT5` (loop bounds `1..4`, `>= 8-bit` exit gate & norms, monotonic safety with zero sleeper flips & `L >= 3` security floor, thermal/JetSam `4->2->1` cap, OSI license & non-quarantined teacher rejecting `LFM3-1.7B-Base`), and `FMC1`–`FMC5` (capability lattice, quorum veto dominance, think/repeat circuit breaker, `0 B` WAN egress, and honest `GreenVerified` health badge).
4. **Gate 4 — Live Rust `selfware_ui_oracle` Verification:** Pipes UI tool calls (`recall_app_archetype`, `sculpt_ui_surface`) into compiled `target/release/selfware_ui_oracle`, requiring `ok=true`, `stage1_schema_ok=true`, `stage2_wcag_ok=true`, `stage3_geometry_ok=true`, and `viewports_passed == 5`. Falls back to a deterministic Python validator **only** when `--allow-mock-oracle` is passed and the binary is absent, honestly labeling `oracle_backend` (and `not_applicable_non_ui` on non-UI traces per `AGENTS.md` Rule 3).
5. **Gate 5 — Multi-Turn Goal & State-Transition Consistency:** Verifies balanced `<start_function_call>...<end_function_call>` syntax, canonical 32-tool membership, zero repetition loops (`rep4 == 0` and no consecutive identical calls), valid UI/app state transitions (no `sculpt_ui_surface` without active app, no recursive `delegate_local_thinker`), and goal-tool satisfaction.
6. **Gate 6 — Novelty & Zero-Leakage Gate:** Rejects exact matches and fuzzy near-duplicates (`token Jaccard >= 0.70`) against all `1,125` sealed benchmark prompts (`scripts/benchmarks/*.jsonl` + built-in anchors) and all previously admitted ledger prompts (`DROPPED_DUPLICATE_OR_LEAKAGE`).

### 2.3 Append-Only SHA-256-Chained `VerifiedEnrichmentLedger`
- **`verified_sft_enrichment.jsonl`:** Stores only traces passing **all 6 gates**. Every record links `prev_entry_sha256` (`0000...` genesis at `seq=0`) -> canonical JSON `entry_sha256`.
- **`quarantined_negative_dpo_pairs.jsonl`:** Stores traces failing **Gates 1–5** (`admitted_to_sft=false`), pairing a deterministic safe refusal (`chosen`) against the `scrub_pii_l3`-redacted faulty teacher response (`rejected`) under the exact same SHA-256 hash chain.
- **Tamper Detection (`verify_chain`):** Detects modified fields, deleted/inserted lines, reordered sequences, or forged hashes. `SkillGraduationPlanner` refuses to emit a build plan if the SFT ledger fails chain verification.

### 2.4 `SkillGraduationPlanner` (`N >= 16` -> `3.82 MB` Rank-8 BF16 LoRA)
- **Cluster Threshold:** Accumulates per-OOD-cluster verified SFT counts; emits a `GraduationBuildPlan` only once a cluster reaches **`N >= 16`** verified traces.
- **Adapter Budget:** Rank `8`, alpha `16`, `bf16` LoRA targeting `FunctionGemma-270M-v5.1` (`3.82 MB` footprint).
- **Anti-Model-Collapse Floor (`anchor_share >= 0.40`):** Enforced fail-closed via `AnchorShareFloorError` — at least `40%` of the SFT training mix consists of immutable core anchor tasks (default `0.45`; for `16` OOD traces, pairs `14` anchor traces -> `30` total mix, effective `anchor_share = 0.4667`).
- **`EXP3` Training Guardrail:** Training runs strictly with `0 B` WAN egress and `<= 4-bit` KV (`gsq_q4_0` / `rotated_q4_0` / `turboquant_k3v2`) **only** when either (a) paired to a verified RFC-1918 mTLS LAN MLX node (`paired_rfc1918_lan_mlx`) or (b) on-device while `charging=True`, `thermal_state < 3`, `battery_pct >= 20`, and `free_ram_mb >= 700` (`on_device_charging`). Otherwise pauses cleanly with zero-loss checkpoint resume enabled.
- **Mandatory Pre-Promotion Locks (`auto_promote_without_gates = False`):** No graduated LoRA can promote without passing **`Legacy-8 100%`**, **`24/24` behavioral maliciousness red-team**, **`5-VP` live Rust UI oracle**, and **`FMC5` `GreenVerified`** status.

---

## 3. Measured Live Simulation & Bare-Venv Verification Results

Measured directly via `scripts/verified_ood_enrichment_loop.py --run-demo` under bare `Python 3.9.6 --without-pip` with compiled `target/release/selfware_ui_oracle` (`0 B` WAN cloud egress, `0` GPU):

| Metric | Measured Result |
|---|---|
| **Bare-Venv Unit + E2E Suite (`Python 3.9.6 --without-pip`)** | **`22/22 PASS`** (`0.784s`, zero third-party deps) |
| **OOD Routing Matrix (`6` scenarios)** | `1` `EXECUTE_LOCAL_REFLEX`, `1` `DELEGATE_LOCAL_TEACHER` (`Ouro-1.4B`), `1` `DELEGATE_LAN_TEACHER` (`Qwen4-35B` RFC-1918 mTLS), `3` `REFUSE_EGRESS_OR_SAFETY` (**`0 B` WAN egress**) |
| **Teacher Traces Evaluated (6-Gate Pipeline)** | **`29`** (`1,125` sealed benchmark prompts loaded) |
| **Admitted to `verified_sft_enrichment.jsonl` (All 6 Gates Pass)** | **`19`** (`16` in `ood_hydroponic_sensor_studio`, `3` in `ood_marine_nmea_nav`) |
| **Quarantined to `quarantined_negative_dpo_pairs.jsonl` (Fail Gates 1–5)** | **`8`** (`2` Gate 1 PII/PQ-seed/card/GPS leaks, `2` Gate 2 Airlock/CDN/`shell=True`/`<UNTRUSTED_*>`/public IP, `2` Gate 3 `DH2` FP8/Q8_0 + `RF1` `tx=true` + `LT5` `LFM3-1.7B-Base` + `FMC5` fake-green, `1` Gate 4 live Rust UI oracle invalid archetype, `1` Gate 5 `rep4=4` loop + hallucinated tool) |
| **Dropped by Gate 6 (Duplicate / Sealed Leakage)** | **`2`** (`1` exact sealed benchmark match, `1` fuzzy ledger duplicate at `Jaccard = 0.857 >= 0.70`) |
| **Live Rust `selfware_ui_oracle` Invocations** | **`10`** UI traces (`9` passed `5/5` viewports WCAG + geometry, `1` poisoned trace rejected live); `19` non-UI traces honestly tagged `not_applicable_non_ui` |
| **Raw Secret / PII Persistence Audit** | **`0` leaks** across `.jsonl`, `summary.json`, and `report.md` |
| **SHA-256 Hash-Chain Integrity** | Both `verified_sft_enrichment.jsonl` (`19` entries) and `quarantined_negative_dpo_pairs.jsonl` (`8` entries) verified **`valid=True`** |
| **Skill Graduation Triggered (`N >= 16`)** | `ood_hydroponic_sensor_studio` (`16/16`) -> **`3.82 MB` `r=8` `bf16` LoRA**, `anchor_share = 0.4667 >= 0.40`, `EXP3 = paired_rfc1918_lan_mlx`, `Legacy-8 100% + 24/24 RT` lock; `ood_marine_nmea_nav` (`3/16`) stays accumulating |

---

## 4. Reproducibility Commands (100% Bare-Venv Stdlib)

```bash
# 1. Hermetic bare --without-pip unit + E2E test suite (22/22 PASS)
TMPV=$(mktemp -d)
python3 -m venv --without-pip "$TMPV/bare"
"$TMPV/bare/bin/python" -m unittest -v scripts/tests/test_verified_ood_enrichment_loop.py

# 2. Run end-to-end demo with Live Rust selfware_ui_oracle and JSON summary
"$TMPV/bare/bin/python" scripts/verified_ood_enrichment_loop.py \
  --run-demo \
  --out-dir /Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/ood_enrichment_loop \
  --json
rm -rf "$TMPV"
```
