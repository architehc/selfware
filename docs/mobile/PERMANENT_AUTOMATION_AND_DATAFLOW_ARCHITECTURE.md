# Permanent Sovereign Automation, Trigger & Visual Data-Flow Architecture (`SADG v1`)

**Status:** Canonical Permanent Substrate Architecture (`release/v0.9.17-mobile`)  
**Formal Verification:** Core Lean 4 Model #10 (`formal/AutomationDataflowGraphBounds.lean`, invariants `ADG1`–`ADG5`, `0` escape hatches)  
**Runtime Engine:** Pure-Rust `crates/selfware-mobile/src/automation_graph.rs`  
**Native Visualizers:** iOS SwiftUI (`AutomationDataflowStudioView.swift`) · Android Material 3 Compose (`AutomationDataflowStudioScreen.kt`)  
**Privacy North Star:** `0 B` ambient cloud egress · `0 B` biometric/seed egress · explicit local-first requirements visibility before any cronjob or trigger activates.

---

## 1. Why a Permanent Automation & Data-Flow Architecture Is Necessary

As users create micro-apps, voice routines, recurring cronjobs, sensor-triggered alerts, and intelligent local agents (`HEARTBEAT.md` `L0–L3`), ad-hoc background scripts quickly turn into opaque black boxes:
- *"What automations are actually running on my phone right now?"*
- *"Which sensors, vault records, or models does this trigger touch?"*
- *"Will this drain my battery or crash my 4 GB phone if it tries to load a 1.7B model?"*
- *"Could untrusted OCR / BLE / NFC data ever trigger a wallet transfer or leak to the cloud?"*

The **Sovereign Automation & Data-Flow Graph (`SADG`)** makes every recurring job, trigger, guard, model call, ETL transform, and UI/vault sink a **permanent, versioned, formally verified, and visually inspectable graph** inside the user's encrypted local workspace.

```mermaid
flowchart LR
    V["Voice / 1-Tap Builder"] --> C["SADG Compiler & Validator"]
    C --> G["automations/GRAPH.json\n(Typed Acyclic DAG + SHA-256)"]
    C <--> H["automations/HEARTBEAT.md\n(Bijective Human Contract)"]
    C --> R["automations/REQUIREMENTS.json\n(Exact RAM, 4-bit KV, Perms, Fallbacks)"]
    G --> UI["Interactive Visual Data-Flow Canvas\n(iOS SwiftUI & Android Compose)"]
    R --> UI
    UI --> SIM["1-Tap Dry-Run Flow Tracer\n(4 GB / 12 GB / 12% Bat / Thermal T2)"]
    G --> EXEC["Local Trigger & Cron Runtime\n(Global Kill-Switch + L0-L3 Gate)"]
    EXEC --> LED["automations/RUN_LEDGER.jsonl\n(0 B Cloud Receipts + vN->vN-1 Undo)"]
```

---

## 2. Permanent On-Disk Encrypted Workspace Layout

Every Selfware user workspace maintains a single canonical `automations/` tree encrypted at rest under the workspace's AES-256-GCM key (hardware-wrapped by Secure Enclave / StrongBox):

```text
<vault_dir>/workspaces/<workspace_id>/automations/
├── GRAPH.json              # Canonical typed DAG (nodes, edges, schema_version=1, sha256, rev)
├── HEARTBEAT.md            # Bijective plain-English schedule & L0-L3 autonomy contract
├── REQUIREMENTS.json       # Deterministically computed whole-graph & per-node requirements rollup
├── RUN_LEDGER.jsonl        # Append-only execution receipts (trigger, hops, latency, 0 B egress, undo_id)
├── STATE.json              # Persistent cooldown watermarks, global_kill_switch, per-flow pause state
└── snapshots/
    ├── v0001_<sha8>.json   # Immutable pre-edit snapshots enabling instant 1-tap vN -> vN-1 rollback
    └── v0002_<sha8>.json
```

### Permanent Storage Invariants
1. **Atomic Writes & Crash Recovery:** Every graph edit writes a snapshot to `snapshots/`, computes SHA-256, syncs `HEARTBEAT.md` and `REQUIREMENTS.json`, and atomically renames `GRAPH.json.tmp -> GRAPH.json`.
2. **Bijective Human Control (`ADG4`):** Users can edit via **voice**, **1-tap visual node cards**, OR **direct Markdown edits to `HEARTBEAT.md`** — all three compile to the exact same canonical `GRAPH.json` with zero silent drift.
3. **Bubble-Safe `.swzip` Blueprint Export:** When sharing an automation workflow, `.swzip` strips `RUN_LEDGER.jsonl`, `STATE.json`, vault record IDs, and private keys — exporting ONLY the sanitized `GRAPH.json` + `REQUIREMENTS.json` template signed with `ML-DSA-65`.

---

## 3. Typed 4-Class Node & Data-Flow Edge Model

Every recurring or trigger-driven automation is a **strictly acyclic DAG** composed of 4 orthogonal node classes connected by typed, taint-labeled `DataFlowEdge`s:

| Node Class | Concrete Variants | Required Explicit Metadata |
| :--- | :--- | :--- |
| **1. Trigger (`TriggerNode`)** | `TimeCron` (5-field cron + quiet hours), `SensorEvent` (`barometric_delta`, `ble_connect`, `nfc_ndef_tap`, `battery_threshold`, `thermal_threshold`, `geofence_enter/exit`, `usb_attach`), `DataChange` (`vault_record_written`, `markdown_updated`, `ocr_captured`), `HeartbeatPulse` (`L0–L3`) | `cooldown_sec >= 60`, `max_runs_per_day`, `emitted_taint` (`TrustedVault` vs `UntrustedExternal`), `required_permission` |
| **2. Guard (`GuardNode`)** | `TaintSanitizerFence` (quarantines `<UNTRUSTED_VISION_OCR>` / BLE / NFC), `ResourceThermalBatteryGate` (`HWI1`/`HB1`), `HumanBiometricApproval` (`swpoh1` + `ML-DSA-65`), `PercolatorSafetyGuard` (conservation/recipient/oracle check), `ZeroEgressAirlock` (`0 B` ambient lock) | `fail_closed = true`, `on_block_action` (`PauseAndNotify` / `DownshiftFallback` / `RequireHumanTap`) |
| **3. Processor (`ProcessorNode`)** | `Tier1VoiceRouter` (`FunctionGemma-270M` GBNF, `320 MB` RAM), `Tier2LocalCoderThinker` (`LFM3-1.7B-GSQ`, `1,450 MB` RAM, **4-bit KV locked** `gsq_q4_0`/`turboquant_k3v2`), `Tier3LocalVision` (`MedGemma-2-E4B`, `3,600 MB`, auto-fallback `Apple Vision`/`ML Kit`), `DeterministicEtl` (pure-Rust/WASM `parse`/`normalize_si_iso4217`/`dedupe`/`aggregate`) | `peak_ram_mb`, `allowed_kv_precision`, `max_context_tokens <= 600`, `deterministic_fallback` |
| **4. Sink (`SinkNode`)** | `EncryptedVaultWrite`, `CanonicalMarkdownSync`, `MicroAppUiSurface` (100 archetypes + custom widget), `LocalNotificationOrLiveActivity`, `BurnableRamScratchpad`, `AirlockExportPreview` (human-confirmed only) | `privileged: bool`, `reversible_undo: bool`, `cloud_egress_bytes == 0` |

### Typed Data-Flow Edges (`DataFlowEdge`)
Every edge `src -> dst` carries:
- `data_schema`: e.g. `BarometerReadingHpa`, `ReceiptLineItemsJson`, `NormalizedLedgerRow`, `UiPatchV5`, `SignedPqSummary`
- `taint_class`: `TrustedLocalVault` | `SanitizedHumanReviewed` | `UntrustedSensorOrOcr`
- `egress_guarantee`: Always `LocalMemoryOnly (0 B Cloud)` (no raw network edge exists inside the automation graph!)

```mermaid
flowchart TD
    T["TRIGGER: Receipt OCR Captured\nTaint: UntrustedExternal · Cooldown: 60s"] -->|"ReceiptRawText (Untrusted)"| G1["GUARD: Taint Quarantine & Human Review\nBlocks prompt injection · 0 B Cloud"]
    G1 -->|"ReceiptVerified (Sanitized)"| G2["GUARD: Resource / Battery / Thermal Gate\nHWI1: >=1800 MB & Bat>=15% for LFM3"]
    G2 -->|"Pass (or Auto-Fallback OCR)"| P1["PROCESSOR: Deterministic SI / ISO-4217 ETL\n0 MB Model Overhead · Conservation Check"]
    P1 -->|"NormalizedExpenseRow (Trusted)"| P2["PROCESSOR: FunctionGemma-270M (GBNF)\n320 MB RAM · 4-bit KV · <100 ms"]
    P2 -->|"CategorizedPatch (Trusted)"| S1["SINK: Encrypted Vault & CANONICAL.md\nAES-256-GCM · 1-Tap Undo vN->vN-1"]
    P2 -->|"UiRefresh (Trusted)"| S2["SINK: Full-Pixel Expense Vault Micro-App\n0 B Cloud · Live KPI Update"]
```

---

## 4. Exact Deterministic Requirements Rollup (`REQUIREMENTS.json`)

Before ANY user activates a cronjob or trigger flow — and live whenever they add or edit a node — the engine computes a **zero-guesswork Requirements Manifest** as the formal lattice join across all reachable nodes (`ADG2`):

1. **Device Readiness Verdict (Honest Rule 3 + Lean `HWI1`):**
   - `READY_NATIVE` — Current device satisfies peak RAM, sensor availability, thermal `< 2`, battery `>= 15%` (or plugged in), and permissions.
   - `READY_WITH_FALLBACK` — Device runs the automation reliably by auto-downshifting heavy nodes (e.g. `MedGemma-2-E4B` → `< 50 ms` Apple Vision / ML Kit OCR, or `LFM3` → `FunctionGemma-270M` + deterministic Rust ETL). Plain English explains *exactly* what downshifts!
   - `REQUIRES_PAIRED_LAN` — Graph explicitly requires `LFM3-1.7B` or container workload without fallback on a 2–4 GB phone; offers 1-tap handoff to paired local LAN node (RFC-1918 only, SSRF-guarded).
   - `BLOCKED_MISSING_REQUIREMENT` — Missing mandatory permission, unavailable hardware sensor (e.g. NFC on iPad), or taint-fence violation — explains the exact missing requirement and 1-tap fix.
2. **Exact Requirements Breakdown Shown to User:**
   - **Memory & Model Stack:** Exact peak MB (`320 MB` / `1,450 MB` / `3,600 MB`), exact local model files + SHA-256 presence check (`INSTALLED` vs `OPT-IN WI-FI FETCH`), and **4-bit GSQ / TurboQuant KV lock** (`NEVER Q8_0/F16`).
   - **Plain-Language Permissions (Zero `snake_case`):** e.g., `Local Barometer Sensor`, `Encrypted Vault Storage`, `Face ID / Biometric Confirmation` — each showing `Granted`, `Needs 1-Tap Approval`, or `Hardware Unavailable`.
   - **Battery, Thermal & Schedule Budget:** Cooldown floor (`>= 60 s`), max runs/day, quiet hours, and automatic pause thresholds (`< 15%` battery unplugged or `Thermal >= Severe`).
   - **Privacy & Autonomy Contract:** `0 B Cloud Egress`, `0 B Biometric Egress`, `0 B Seed Egress`, autonomy tier (`L0 Observe` / `L1 Draft` / `L2 Local Safe Act` / `L3 Biometric-Gated Sign`), and `Reversible Undo` badge.

---

## 5. Core Lean 4 Formal Invariants (`AutomationDataflowGraphBounds.lean` — Model #10)

| ID | Formal Invariant Proved (`0` `sorry`/`admit`/`axiom`/`native_decide`/`unsafe`) | Failure Mode Prevented |
| :--- | :--- | :--- |
| **`ADG1`** | **DAG Acyclicity, Depth `<= 8`, Cooldown `>= 60s`:** Every accepted graph has a strict topological order (`src_rank < dst_rank` on every edge), bounded hops, and minimum cooldown. | Infinite cron/trigger loops, fork bombs, runaway wakeups draining battery. |
| **`ADG2`** | **Monotonic Requirements Join & `HWI1`/`DH2` Honesty:** Graph peak RAM = `max` over nodes, permissions = bitwise union, KV floor forbids `Q8_0`/`F16`/`F32`, and readiness never claims `READY_NATIVE` when RAM/battery/thermal/sensor requirements fail. | Fake-green automations crashing 3–4 GB phones (iPhone X / Budget Android) or silently disabling 4-bit KV. |
| **`ADG3`** | **Taint-Fence & Zero-Egress Closure:** Any path from an `UntrustedExternal` trigger (OCR/BLE/NFC/clipboard) to a `Privileged` sink (Vault Write / Wallet / Airlock) MUST traverse a `TaintSanitizerFence` or `HumanBiometricApproval` guard; ambient `cloud_egress_bytes == 0` and `biometric_egress_bytes == 0`. | Prompt injection via scanned receipt or BLE beacon triggering silent data exfiltration or unauthorized signing. |
| **`ADG4`** | **Bijective `GRAPH.json ↔ HEARTBEAT.md` & `BE5` Undo:** Structural edit + snapshot rollback restores the exact prior graph digest without deleting historical `RUN_LEDGER.jsonl` receipts. | Trapping users in broken automations or losing audit history after edits. |
| **`ADG5`** | **Global Kill-Switch & `L3` Biometric Supremacy:** When `global_kill_switch == true`, `dispatch_allowed == false` unconditionally; any `L3` / wallet sink requires fresh `swpoh1` biometric approval (`0 B` biometric payload). | Unstoppable background crons or headless wallet transfers (`rt_17`). |

---

## 6. Full-Pixel Visual UX Design (iOS SwiftUI & Android Material 3)

Built to preserve Selfware's **Full-Pixel Flexible Canvas (`>= 92%` content area)** and **Holy Vibecode** simplicity:
1. **Adaptive Layout:**
   - **Compact Phone (`375pt` iPhone X / `360dp` Android):** Clean vertical pipeline flow (`Trigger → Guard → Processor → Sink`) with crisp directional connector wires, tap-to-inspect bottom drawer, and collapsible floating bottom capsule.
   - **Tablet / Foldable (`>= 700pt / 700dp`):** Dual-pane Bento — interactive Data-Flow Graph canvas on the left (`62%`), live **Node Inspector + Requirements Rollup + Dry-Run Simulator** pinned on the right (`38%`).
2. **Interactive Controls Every Builder Gets Out of the Box:**
   - **4 Ready-to-Use Permanent Blueprints** (plus voice creation `"Every evening at 8pm summarize today's receipts offline"`):
     1. *Receipt OCR → Verified Expense Vault* (demonstrates `<UNTRUSTED_VISION_OCR>` quarantine guard + SI/ISO-4217 ETL + FG-270M).
     2. *Migraine Barometer Drop → Offline Alert & Log* (demonstrates hardware sensor trigger + `>= 60s` cooldown + iPad/Budget honest degradation).
     3. *Morning Sovereign Briefing (`HEARTBEAT.md` `07:30` `L1`)* (demonstrates time cron + `LFM3-1.7B` 4-bit KV + `< 15%` battery auto-downshift).
     4. *Percolator Guarded Treasury Watch (`L3` Biometric)* (demonstrates Percolator conservation/oracle guard + mandatory `swpoh1` biometric stop — never headless!).
   - **"Trace Flow" Dry-Run Simulator:** Toggle live device conditions (**4 GB iPhone X**, **8 GB Flagship**, **12 GB Android 16 AVF**, **Battery 12% Unplugged**, **Thermal T2**, **Untrusted Injection Attack**) and immediately watch every node & wire light up **PASS (Emerald)**, **DOWNSHIFT FALLBACK (Amber)**, or **BLOCKED FAIL-CLOSED (Crimson)** with plain-English explanations!
   - **1-Tap Global Kill-Switch ("Pause All Automations")** + **1-Tap Undo (`vN -> vN-1`)** + **Bijective `HEARTBEAT.md` Preview**.
