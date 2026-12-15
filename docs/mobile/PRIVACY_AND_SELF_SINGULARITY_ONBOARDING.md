# Privacy & Self-Singularity Onboarding Architecture (`Lv.1 .. Lv.7`)

> **Status:** Production Architecture & Deterministic Reference Engine (`v0.9.15-mobile`)
> **Reference Engine:** `scripts/singularity_onboarding_engine.py` (100% Python 3.9+ stdlib)
> **Verification Suite:** `scripts/tests/test_singularity_onboarding_engine.py` (20 bare-venv unit tests)
> **Formal & Safety Alignment:** Lean #28 Dual-Axis Progression & `AGENTS.md` Rule 3 (*Honest Status Over Optimistic Success*)

---

## 1. Product Philosophy & Anti-Dark-Pattern Covenant

Conventional consumer apps weaponize onboarding through forced account signups, silent tracker handshakes, streak-loss anxiety, cloud leaderboards, and overwhelming settings walls. Selfware inverts every one of those dark patterns:

1. **Zero Cloud Egress (`0 B`):** Onboarding, speech disfluency parsing, rank scoring, Fox Wax Seal snapshots, and quest recommendations execute 100% locally on-device. Zero bytes are sent to analytics or cloud leaderboards.
2. **Zero Streak Decay (`0` Penalty Across Idle Days):** Stepping offline for 7, 30, or 365 days incurs **zero** score or rank decay. Resting offline in nature is a sovereign human victory, never an engagement failure.
3. **Grice's Maxim of Quantity (`1..3` Unlocks, `<= 280` Chars, Zero Jargon):** The Quest Compass surfaces strictly 1 to 3 context-aware next unlocks at a time, each `<= 280` characters in plain English with an explicit privacy rationale.
4. **Universal 1-Tap Undo & 1-Tap Skip:** Every action is backed by a local Selfware Fox Wax Seal snapshot (`1-Tap Undo`) and every suggested unlock carries guilt-free `1-Tap Skip`.
5. **Fail-Closed Honest Status (`AGENTS.md` Rule 3):** Sovereignty badges are never decorative. Any unconsented network byte (`unconsented_egress_bytes > 0`) or unboxed/unverified model (`unboxed_quarantined_model == True`) immediately engages a fail-closed cap (`Privacy <= 40`, `Rank <= Lv.3`, green badge suppressed) until contained.

---

## 2. Dual-Axis Deterministic Scorer (100 × 100)

Progression is governed by a conjunctive dual-axis lattice so neither passive privacy without agency nor reckless capability without privacy can masquerade as Self-Singularity.

### 2.1 Privacy Sovereignty Axis (`0..100`)

| Milestone Key | Weight | Plain-English User Value |
| :--- | :---: | :--- |
| `airgap_zero_egress` | `+20` | Hardware-backed `0 B` default outbound cloud airlock |
| `tracker_detox_app` | `+15` | Replace an ad/tracker-heavy daily app with a clean local tool |
| `pq_human_key_sealed` | `+15` | Seal post-quantum `swpoh1` hardware human attestation key |
| `burnable_vault_verified` | `+15` | Isolate sensitive records in a 1-tap instant-wipe encrypted vault |
| `model_passports_verified` | `+15` | Cryptographically verify local GGUF/LoRA model safety passports |
| `sensor_taint_airlock` | `+10` | Gate camera, mic, and GPS behind per-task push-to-grant airlocks |
| `local_encrypted_backup` | `+10` | Seal an encrypted local backup snapshot to user-owned storage |
| **Total** | **`100`** | **Capped at `<= 40` whenever any egress or unboxed-model breach exists** |

### 2.2 Capability & Builder Agency Axis (`0..100`)

| Milestone Key | Weight | Plain-English Builder Value |
| :--- | :---: | :--- |
| `first_voice_app_sculpted` | `+15` | Speak & sculpt first custom local app from 100 proven archetypes |
| `fresh_style_personalized` | `+10` | Personalize typography, palette, and ergonomics sealed by Fox Wax |
| `local_automation_dag_active` | `+15` | Wire deterministic local multi-tool dataflow automations |
| `offline_knowledge_vault_mounted` | `+15` | Mount zero-egress offline maps, medical, or family knowledge vaults |
| `dual_model_warden_looped_active` | `+15` | Run shared-weight `L=4` looped reasoning paired with local Warden referee |
| `hardware_sensor_lab_used` | `+15` | Harness on-device barometer, IMU, magnetometer, or acoustic DSP lab |
| `personal_skill_lora_graduated_or_signed_bundle` | `+15` | Graduate an orthogonal personal LoRA or signed reusable skill bundle |
| **Total** | **`100`** | **Measures true authorship and full-silicon agency** |

---

## 3. Seven Self-Singularity Ranks & Three-Pillar `Lv.7` Definition

| Rank | Title | Theme / Subtitle | Min Privacy | Min Capability | Gate Policy |
| :---: | :--- | :--- | :---: | :---: | :--- |
| `Lv.1` | **Awakened Guest** | *Stepping Out of the Feed* | `0` | `0` | Reached in 60s First Breath (`P=20, C=15`) |
| `Lv.2` | **Bubble Keeper** | *Zero-Tracker Sanctuary* | `30` | `15` | First tracker detox + airlocked daily tool |
| `Lv.3` | **Sovereign Keyholder** | *Cryptographically Human — swpoh1* | `40` | `15` | **Fail-Closed Honest Breach Ceiling (`P<=40, Max Lv.3`)** |
| `Lv.4` | **Interface Sculptor** | *Author, Not Passive Consumer* | `55` | `40` | Custom voice UI + Fresh Style + local DAG |
| `Lv.5` | **Full-Silicon Navigator** | *Zero Wasted Phone — Offline Superpower* | `70` | `55` | Offline vaults + verified model passports |
| `Lv.6` | **Hardware & Skill Alchemist** | *Self-Evolving Bubble* | `85` | `80` | Live sensor DSP + looped Warden + taint airlock |
| `Lv.7` | **Defining Self-Singularity** | *Sovereign Origin Node — Verified Compute Speed & Latent Mechanistic Mastery* | `95` | `95` | **Requires all 3 Defining Self-Singularity Pillars below** |

### 3.1 Grounding `Lv.7 Defining Self-Singularity` in Compute Speed & Latent Mechanistic Mastery

Attaining `Lv.7 Defining Self-Singularity` is never awarded on checklist points alone. `evaluate_singularity_state` enforces **three conjunctive mechanistic pillars** (holding honestly at `Lv.6` with `trust_state = "compute_or_latent_gate_pending"` if any pillar is unverified):

1. **Pillar 1 — Verified Achieved Capability Unlocks:**
   - All `7/7` Privacy Sovereignty unlocks (`100/100`) and `7/7` Capability & Builder Agency unlocks (`100/100`) cryptographically verified on-device with `0 B` unconsented egress.
2. **Pillar 2 — Compute & Speed of Compute:**
   - **Decode Throughput:** `>= 35.0 tok/s` sustained local generation (reference profile: **`64.8 tok/s`**).
   - **Time-To-First-Token (`TTFT`):** `<= 120.0 ms` hot radix-cached responsiveness (reference profile: **`61.9 ms`**).
   - **4-Plane Silicon Residency (`4/4` Planes):** Concurrent utilization of `CPU_NEON_SME`, `GPU_METAL_VULKAN`, `NPU_ANE_WARDEN`, and `FLASH_DMA_STREAMER`.
   - **Looped Depth-per-Byte Amplification:** `>= 3.0x` effective transformer depth per weight byte (reference: **`3.60x`** at `L=4` recurrent passes without extra DRAM bloat).
3. **Pillar 3 — Multidimensional Latent-Space Mechanistic Compute:**
   - **Latent Loop Trajectory Convergence (`L=1..4`):** Monotonically decreasing relative hidden-state residuals `||h_l - h_{l-1}||_2 / ||h_{l-1}||_2` converging to `<= 0.08` (reference trajectory: **`(0.62, 0.28, 0.11, 0.038)`**; spikes to `0.61` and fails halting if an unboxed faulty GGUF is mounted).
   - **LoRA Subspace Orthogonality:** Principal-angle orthogonality `>= 0.90` (reference: **`0.972`**) across personal skill/style adapters so personalization never erodes safety Warden directions.
   - **Glass-Box Halting & Safety Margin:** Verified positive latent safety margin `>= 0.50` (reference: **`0.86`**) with transparent glass-box halting telemetry.

---

## 4. 60-Second "First Breath" 3-Step Onboarding Flow

New users reach a working, zero-egress custom personal app in **60 seconds** without creating an account:

```mermaid
flowchart LR
    S1["Step 1 (0-12s): Seal Your Bubble\n0 B Cloud Airlock (+20 Privacy)"] --> S2["Step 2 (12-45s): Pick & Speak First App\n100 Archetypes + Voice Forgiveness (+15 Agency)"]
    S2 --> S3["Step 3 (45-60s): Stamp Fox Wax Seal\nLocal Snapshot + 1-Tap Undo Safety Net"]
    S3 --> R1["Lv.1 Awakened Guest\nP=20, C=15 | 0 B Egress"]
```

- **Step 1 — Seal Your Bubble (`12s`, `+20` Privacy):** Engages the default `0 B` Cloud Airlock immediately on launch. Zero account wall, zero email/phone collection, zero background pings.
- **Step 2 — Pick & Speak Your First App (`33s`, `+15` Capability):** Offers **100 deterministic local app archetypes** across 10 everyday domains (`calm_habits`, `private_finance`, `family_home`, `offline_travel`, `health_body`, `indie_maker`, `field_science`, `creative_studio`, `civic_privacy`, `local_learning`). Spoken disfluencies (*"um"*, *"uh wait"*, *"actually dark warm gold"*) are normalized locally on-device with `0 B` cloud ASR.
- **Step 3 — Stamp Your Selfware Fox Wax Seal (`15s`):** Commits an immutable local snapshot and introduces the **1-Tap Undo Safety Net** so users feel safe experimenting freely.

---

## 5. Smart & Forgiving "Next-Best-Unlock" Quest Compass

`recommend_next_unlocks(state)` guides progression from `Lv.1` to `Lv.7` under strict human-factors invariants:

- **Strict Cardinality (`1..3` Cards):** Never dumps a 14-item checklist. Prioritizes:
  1. **Fail-Closed Breach Recovery** (`quest_contain_unboxed_model` or `quest_reseal_outbound_airlock`) whenever a shield breach is active,
  2. **Next-Rank Axis Bottleneck** (bridging whichever of `min_privacy` or `min_capability` gates `Lv.(k+1)`),
  3. **Persona Affinity** (`minimalist`, `builder`, `traveler`, `tinkerer`) and **Mechanistic/Compute Convergence** when approaching `Lv.7`.
- **Briefness & Plain English (`<= 280` Chars, Zero Jargon):** Every card's complete copy (`title + action + privacy_rationale`) is verified `<= 280` characters and scrubbed of cryptic academic jargon.
- **Agency & Forgiveness:** Every card provides `1-Tap Undo via Fox Wax Snapshot` and `1-Tap Skip (No Guilt, No Nag)`. Skipped quests are immediately suppressed from active recommendations.

---

## 6. Five Multi-Week User Journey Simulations

| Journey Persona | Trajectory (`Day 0 .. Day 28`) | Final Scores | Offline Rest / Fault Behavior | Egress |
| :--- | :--- | :---: | :--- | :---: |
| **1. Privacy-First Minimalist** | `Lv.1 -> Lv.2 -> Lv.3 -> Lv.4` | `P=100, C=40` | 14-day offline sabbath incurs `0` decay; never forced into heavy dev features | `0 B` |
| **2. Indie Builder** | `Lv.1 -> Lv.3 -> Lv.4 -> Lv.5 -> Lv.6 -> Lv.7` | `P=100, C=100` | Graduates orthogonal personal LoRA (`0.972`) + `64.8 tok/s` 4-plane Singularity | `0 B` |
| **3. Offline Traveler / Parent** | `Lv.1 -> Lv.2 -> Lv.4 -> Lv.5` | `P=100, C=70` | 10-day backcountry airgap with offline medical/map vaults & sensor airlock | `0 B` |
| **4. Hardware Tinkerer** | `Lv.1 -> Lv.3 -> Lv.5 -> Lv.6 -> Lv.7` | `P=100, C=100` | Unlocks live sensor DSP lab, 4-plane silicon, and `L=4` latent convergence (`0.038`) | `0 B` |
| **5. Honest Fault-Drill** | `Lv.1 -> Lv.4 -> Lv.6 -> Lv.3 (Fault!) -> Lv.6 -> Lv.7` | `P=100, C=100` | Day 18 unboxed faulty GGUF drops shield honestly to `Lv.3` (`P=40`); Day 19 **1-Tap Warden Sandbox** restores `Lv.6`, graduating to `Lv.7` on Day 25 | `0 B` |

---

## 7. CLI Reproduction & Bare-Venv Verification

```bash
# Run all 5 journey simulations, emit JSON/Markdown, and render pure-stdlib PNG journey map:
python3 scripts/singularity_onboarding_engine.py \
  --simulate-journeys \
  --render-png \
  --out-dir /tmp/singularity_onboarding_engine

# Verify 100% stdlib-only operation inside a bare --without-pip virtual environment:
python3 -m venv --without-pip /tmp/bare_soe_venv
/tmp/bare_soe_venv/bin/python -m unittest discover -s scripts/tests -p "test_singularity_onboarding_engine.py" -v
```
