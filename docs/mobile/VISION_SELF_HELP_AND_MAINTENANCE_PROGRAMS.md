# 3-Tier Offline Vision Escalation Engine & 16 Real-Life Self-Help / Self-Maintenance Programs

**Status:** Canonical Offline Vision Library & Deterministic Router Specification (`release/v0.9.17-mobile`)  
**Implementation:** `scripts/vision_self_maintenance_catalog.py` (100% Python 3.9+ stdlib-only, CPU-only)  
**Test Suite:** `scripts/tests/test_vision_self_maintenance_catalog.py` (bare `--without-pip` `venv` verified)  
**Related Specifications:** `docs/mobile/PERMANENT_AUTOMATION_AND_DATAFLOW_ARCHITECTURE.md` (`SADG v1`), `docs/mobile/DEEP_ASSISTANT_ARCHITECTURE_SPEC.md`, `docs/mobile/APP_STORE_AND_PLAY_STORE_PRIVACY_DECLARATIONS.md`, `docs/mobile/PERMISSION_GUIDES.md`  
**Privacy North Star:** `0 B` cloud egress · `<UNTRUSTED_VISION_OCR>` quarantine · Burnable RAM-only `0 B` disk option · Lean 4 `HWI1` / `DH2` hardware honesty (never fake-green VLM on 3–4 GB phones).

---

## 1. The 3-Tier Offline Vision Escalation Pyramid

Smartphone cameras are rich real-world sensors, yet naively streaming full 12 MP frames into a 4B Vision-Language Model crashes 3–4 GB phones, overheats flagships, drains batteries, and leaks private household/health photos if sent to cloud APIs. Selfware Mobile solves this with a **deterministic, hardware-honest 3-Tier Offline Vision Escalation Pyramid**:

```mermaid
flowchart TD
    IN["Camera Frame + Optional Multi-Sensor Input"] --> GATE{"Thermal >= 3 OR\nUnplugged Battery < 15% OR\nAvail RAM < 700 MB?"}
    GATE -->|"Yes (Honest Downshift)"| V1["V1_NATIVE_OS_OCR\nNative OS OCR: < 50 ms, 0 MB Model RAM"]
    GATE -->|"No (RAM >= 700 MB)"| V0["V0_MIRAGE_UI\nMirage-UI Segmenter: ~22 MB, < 110 ms"]
    V0 --> NEED{"Program\nrequires_deep_vlm?"}
    NEED -->|"No (7 Programs)"| V0DONE["Complete Locally at Tier V0\n(Works on 2-4 GB Phones, 0 B Cloud)"]
    NEED -->|"Yes (9 Programs)"| CROP["Mirage Smart ROI Crop First\n(Drops 71%-95% Background Pixels)"]
    CROP --> LOCAL{"Avail RAM >= 4200 MB AND\nThermal <= 1 AND\n(Battery >= 15% OR Plugged In)?"}
    LOCAL -->|"Yes"| V2DEV["V2_ON_DEVICE_VLM\nmedgemma-2-e4b-local or gemma-3-4b-vlm\nLocked DH2 4-Bit KV, 0 B Cloud"]
    LOCAL -->|"No"| LAN{"Opt-In Paired LAN Available AND\nStrict RFC-1918 / .local mTLS Valid?"}
    LAN -->|"Yes (Valid RFC-1918/.local + mTLS)"| V2LAN["V2_PAIRED_LAN_MTLS\nPrivate LAN mTLS Offload\n0 B Public WAN / Cloud Egress"]
    LAN -->|"No (Or Rejected Fail-Closed)"| HONEST["V0_MIRAGE_ONLY_WITH_HONEST_NOTE\nMirage ROI + OCR Only\nNever Fake-Green VLM on 3-4 GB Phones"]
```

### Exact Tier Contracts & Thresholds (`route_vision_program`)

| Route Verdict | Tier | Typical RAM / Latency | Exact Entry Conditions | Pipeline Stages | Privacy & Honesty Guarantee |
|---|---|---:|---|---|---|
| **`V1_NATIVE_OS_OCR`** | `V1` | `0 MB` / `< 50 ms` | `thermal_state >= 3` OR `(battery_pct < 15 and not plugged_in)` OR `avail_ram_mb < 700` | `V1_NATIVE_OS_OCR` | Honest downshift to zero-weight OS OCR (Apple Vision / pure-Kotlin on-device OCR); pauses Mirage & VLM to prevent Jetsam kills or thermal throttling. |
| **`V0_MIRAGE_UI`** | `V0` | `~22 MB` / `< 110 ms` | `avail_ram_mb >= 700`, `thermal_state < 3`, `(battery_pct >= 15 or plugged_in)`, `requires_deep_vlm == False` | `V0_MIRAGE_UI` | Native real-time segmentation, masking, OCR & deterministic rules; **all 4 Everyday Living / Accessibility programs + 3 specialist programs run natively even on 2–4 GB phones**. |
| **`V2_ON_DEVICE_VLM`** | `V2` | `3,600 MB` working (`>= 4,200 MB` avail floor) / `~1.45 s` | `requires_deep_vlm == True`, `avail_ram_mb >= 4200`, `thermal_state <= 1`, `(battery_pct >= 15 or plugged_in)` | `V0_MIRAGE_ROI_CROP` → `V2_ON_DEVICE_VLM` | Always runs Mirage Smart ROI crop first, then invokes `medgemma-2-e4b-local` or `gemma-3-4b-vlm` under Lean 4 `DH2` locked 4-bit KV (`0 B` cloud egress). |
| **`V2_PAIRED_LAN_MTLS`** | `V2` | `~22 MB` on phone / `~480 ms` | `requires_deep_vlm == True`, local V2 floor unmet, `paired_lan_rfc1918_available == True`, endpoint passes strict RFC-1918 / `.local` mTLS check | `V0_MIRAGE_ROI_CROP` → `V2_PAIRED_LAN_MTLS` | Only the Mirage-cropped ROI crosses a verified `https://`/`mtls://` private RFC-1918 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or `*.local` peer (`0 B` public WAN / cloud egress). |
| **`V0_MIRAGE_ONLY_WITH_HONEST_NOTE`** | `V0` | `~22 MB` / `< 110 ms` | `requires_deep_vlm == True`, local V2 floor unmet, and no valid paired LAN peer (including fail-closed SSRF rejection) | `V0_MIRAGE_UI` | **Rule 3 Honesty:** Explicitly discloses why deep VLM did NOT execute (`avail_ram_mb < 4200`, `thermal_state == 2`, or rejected LAN endpoint); **never fake-green VLM on 3–4 GB phones**. |

### Strict Fail-Closed Paired LAN SSRF Guard (`validate_paired_lan_endpoint`)

Before `V2_PAIRED_LAN_MTLS` is ever selected, `validate_paired_lan_endpoint()` validates the target fail-closed:
- **Allowed strictly:** RFC-1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or valid RFC-1123 `*.local` mDNS hostnames over `https://`, `mtls://`, or implicit bare `host[:port]` with verified mTLS (`paired_lan_mtls_verified == True`).
- **Rejected fail-closed (immediately downgrades to `V0_MIRAGE_ONLY_WITH_HONEST_NOTE` with `paired_lan_rejected=True`):**
  - Cloud metadata / IPv4 link-local **`169.254.0.0/16`** (including `169.254.169.254`, avoiding Python 3.9's broad `IPv4Address.is_private` trap by matching explicit RFC-1918 CIDRs!).
  - IPv6 link-local (`fe80::/10`), AWS IPv6 IMDS (`fd00:ec2::254`), and IPv4-mapped IPv6 literals (`::ffff:169.254.169.254`, `::ffff:a9fe:a9fe`, `::ffff:8.8.8.8`).
  - Public WAN IPv4/IPv6 (`8.8.8.8`, `1.1.1.1`, `172.32.0.1`), CGNAT (`100.64.0.0/10`), loopback (`127.0.0.0/8`), unspecified (`0.0.0.0`), broadcast/multicast, public DNS domains (`api.openai.com`, `evil.local.attacker.com`), userinfo/backslash spoofing (`192.168.1.10@evil.com`), integer/hex IP obfuscation (`2852039166`, `0xa9fea9fe`), dotted-quad `.local` spoofing (`169.254.169.254.local`), and cleartext `http://` schemes.

---

## 2. Mirage Smart ROI Crop Savings & Locked 4-Bit KV (`DH2`) Math

For all 9 programs where `requires_deep_vlm == True`, **Tier V0 Mirage-UI (~22 MB, < 110 ms) segments and crops the target region of interest (ROI) before the VLM encoder runs**.

### Grounded Token & KV-Cache Formula (`compute_roi_crop_savings`)

1. **Visual Token Geometry:** Aligned with `crates/selfware-mobile/src/voice_router.rs::GEMMA4_VALID_IMAGE_SOFT_TOKENS = (70, 140, 280, 560, 1120)` and SigLIP pan-and-scan budgeting (`2,048 px/token` nominal clamped to `[70, 1120]`):
   - `full_visual_tokens = clamp(ceil((full_w * full_h) / 2048), 70, 1120)`
   - `crop_visual_tokens = clamp(ceil(full_visual_tokens * (crop_pixels / full_pixels)), 70, full_visual_tokens)`
2. **Attention KV Geometry (`medgemma-2-e4b-local` & `gemma-3-4b-vlm`):**
   - `34` layers × `4` KV heads × `256` head dim × `2` (K+V) = **`69,632` scalar elements/token**.
3. **Lean 4 `DH2` Strict 4-Bit / Sub-4-Bit KV Floor:**
   - **Allowed mobile KV precisions:**
     - `turboquant_k3v2`: `2.875 bits/element` → **`25,024 B/token`** (`5.57x` smaller than F16, `36.1%` smaller than `rotated_q4_0`, matching `crates/selfware-mobile/src/engine/hardware_probe.rs`).
     - `gsq_q4_0` / `rotated_q4_0`: `4.5 bits/element` (4-bit payload + f16 block scale per 32 elements) → **`39,168 B/token`**.
   - **Forbidden (`KvPolicyViolationError`, fail-closed):** `q8_0`, `f16`, `f32`, `bf16`, `fp16`, `fp32` are unconditionally rejected!

### Directly Measured Mirage ROI Crop Savings Table

| Real-Life Scenario (Full Frame → Mirage ROI Crop) | Target VLM | Locked KV (`DH2`) | Pixel Reduction | Visual Tokens (Full → Crop) | KV Cache (Full → Crop) | KV Saved (`MiB`) | Reference Forbidden F16 Full Frame |
|---|---|---|---:|---:|---:|---:|---:|
| **12 MP Wound / Pill Label** (`4032x3024` → `800x800`) | `medgemma-2-e4b-local` | `turboquant_k3v2` | **`94.75%`** | `1120 → 70` (`-93.75%`) | `26.729 → 1.671 MiB` | **`25.058 MiB`** | `148.750 MiB` *(rejected)* |
| **12 MP Wound / Pill Label** (`4032x3024` → `800x800`) | `medgemma-2-e4b-local` | `gsq_q4_0` | **`94.75%`** | `1120 → 70` (`-93.75%`) | `41.836 → 2.615 MiB` | **`39.221 MiB`** | `148.750 MiB` *(rejected)* |
| **1080p Breaker Switch / Error LED** (`1920x1080` → `600x400`) | `gemma-3-4b-vlm` | `turboquant_k3v2` | **`88.43%`** | `1013 → 118` (`-88.35%`) | `24.175 → 2.816 MiB` | **`21.359 MiB`** | `134.539 MiB` *(rejected)* |
| **1080p Lab Table Rows** (`1920x1080` → `1400x420`) | `medgemma-2-e4b-local` | `rotated_q4_0` | **`71.64%`** | `1013 → 288` (`-71.57%`) | `37.839 → 10.758 MiB` | **`27.081 MiB`** | `134.539 MiB` *(rejected)* |
| **4K Whiteboard Diagram** (`3840x2160` → `1920x1080`) | `gemma-3-4b-vlm` | `turboquant_k3v2` | **`75.00%`** | `1120 → 280` (`-75.00%`) | `26.729 → 6.682 MiB` | **`20.046 MiB`** | `148.750 MiB` *(rejected)* |

---

## 3. Complete 16-Program Library Across 4 Domains

Every program satisfies:
- `untrusted_ocr_quarantine = True` (`<UNTRUSTED_VISION_OCR>` boundary enforced on all scanned text/QR/NFC)
- `cloud_egress_bytes = 0` (Air-Gap Hard Lock ON by default)
- Acyclic `SADG v1` `TriggerNode -> GuardNode -> ProcessorNode -> SinkNode` blueprint (`schema_version=1`, `max_depth=4 <= 8`, `cooldown_sec >= 60`, `0 B` cloud edges)
- **Zero `snake_case`** or raw OS keys in `plain_language_permissions`

### Domain 1: Health & Self-Help (4 Programs)

> **Domain Invariants:** All 4 programs enforce `non_diagnostic_required = True` (`HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER`), `urgent_escalation_enabled = True` (negation-aware 911/112 escalation), `supports_burnable_ram_only = True`, and `burnable_ram_only_default = True` (`0 B` disk writes unless the user explicitly opts into encrypted local timeline storage).

| `program_id` | Title & Real-Life Purpose | Sensors (`optional` in parens) | Mirage-UI Mask Classes | Deep VLM / Tier | Burnable Default |
|---|---|---|---|---|---|
| `wound_skin_healing_timeline` | **Wound & Skin Healing Timeline:** Scale-calibrated skin/wound progression tracking & clinician prep questions | `camera` (`flashlight`, `lidar`, `offline_stt`) | `wound_margin`, `erythema_halo`, `dressing_gauze`, `reference_ruler` | `medgemma-2-e4b-local` (`V2`, honest `V0` fallback) | **Yes (`0 B` disk)** |
| `pill_bottle_and_supplement_safety` | **Pill Bottle & Supplement Safety Checker:** Reads RX/OTC labels & supplement tables, flags duplicate active ingredients for pharmacist review | `camera` (`flashlight`, `nfc`, `offline_stt`) | `rx_label_block`, `supplement_facts_table`, `pill_imprint`, `warning_sticker` | `medgemma-2-e4b-local` (`V2`, honest `V0` fallback) | **Yes (`0 B` disk)** |
| `lab_report_and_vitals_decoder` | **Lab Report & Home Vitals Decoder:** Segments CBC/CMP/lipid tables + local BLE cuff/pulse-ox readings into plain-English doctor questions | `camera` (`ble_gatt`, `offline_stt`) | `lab_table_row`, `reference_range_column`, `out_of_range_flag`, `vital_lcd_display` | `medgemma-2-e4b-local` (`V2`, honest `V0` fallback) | **Yes (`0 B` disk)** |
| `physio_posture_rehab_coach` | **Physio Posture & Rehab Alignment Coach:** Real-time `< 110 ms` posture alignment overlay + gentle haptic cues for therapist-assigned rehab | `camera` (`lidar`, `offline_stt`, `haptics`) | `torso_axis`, `shoulder_line`, `knee_hinge`, `spine_alignment_guide` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | **Yes (`0 B` disk)** |

### Domain 2: Home, Auto & Mechanical Self-Maintenance (4 Programs)

> **Domain Invariants:** All 4 programs carry mandatory `physical_hazard_stop_warnings` covering live mains / arc-flash, natural gas / carbon monoxide evacuation, high-pressure steam / scalding water, structural load-bearing members, vehicle jack-stand crush, and high-voltage PSU capacitor / LiPo thermal runaway hazards.

| `program_id` | Title & Real-Life Purpose | Sensors (`optional` in parens) | Mirage-UI Mask Classes | Deep VLM / Tier | Primary Physical STOP Warnings |
|---|---|---|---|---|---|
| `breaker_panel_and_wiring_mapper` | **Breaker Panel & Circuit Directory Mapper:** Isolates breaker toggles, amp ratings, GFCI/AFCI trips & room legends | `camera` (`flashlight`, `offline_stt`, `haptics`) | `breaker_toggle`, `amp_rating_stamp`, `panel_directory_row`, `gfci_trip_indicator` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Live mains / arc-flash (never remove dead-front cover); hot/buzzing breaker fire stop; verify zero voltage with contact tester |
| `plumbing_hvac_appliance_diag` | **Plumbing, HVAC & Appliance Diagnostics:** Crops appliance error LEDs, model/serial plates, shutoff valves & filter housings | `camera` (`flashlight`, `lidar`, `barometer`, `offline_stt`) | `error_code_led`, `model_serial_plate`, `shutoff_valve`, `filter_housing` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Natural gas / CO evacuation stop (no switches/flames); high-pressure steam/boiler scalding stop; structural & HVAC capacitor charge stop |
| `vehicle_dashboard_and_tire_inspector` | **Vehicle Dashboard & Tire Safety Inspector:** Decodes dash warning telltales, tire DOT age codes, tread wear bars & BLE OBD-II DTCs (parked only) | `camera` (`flashlight`, `ble_gatt`, `offline_stt`) | `dashboard_warning_icon`, `tire_dot_date_code`, `tread_wear_bar`, `fluid_reservoir_level` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Jack-stand crush stop (never crawl under scissor/floor jack alone); red oil/brake/steering stop driving; hot pressurized radiator/fuel stop |
| `electronics_pcb_and_3dprint_doctor` | **Electronics PCB & 3D-Print Defect Doctor:** Macro-inspects bulging caps, solder bridges, resistor bands & 3D-print layer defects | `camera` (`flashlight`, `ble_gatt`) | `pcb_capacitor_top`, `solder_joint_bridge`, `resistor_color_bands`, `print_layer_defect` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Unplug & discharge HV PSU capacitors (never open microwave/CRT HV); swollen LiPo fire stop; 3D hotend >200 C burn & pinch stop |

### Domain 3: Everyday Living, Food & Accessibility (4 Programs)

> **Domain Invariants:** **ALL 4 programs run natively at Tier V0 `Mirage-UI` (`~22 MB`, `< 110 ms`) even on 2–4 GB phones** (`requires_deep_vlm = False`, `recommended_vlm = "none_mirage_sufficient"`), with automatic honest fallback to `V1_NATIVE_OS_OCR` (`< 50 ms`, `0 MB`) under critical thermal or `< 15%` unplugged battery.

| `program_id` | Title & Real-Life Purpose | Sensors (`optional` in parens) | Mirage-UI Mask Classes | Deep VLM / Tier | Burnable Default |
|---|---|---|---|---|---|
| `allergen_and_nutrition_mask_hud` | **Allergen & Nutrition Mask HUD:** Instant `< 110 ms` ingredient & allergen overlay + haptic alert pulse over grocery packages | `camera` (`haptics`) | `ingredients_block`, `allergen_contains_line`, `nutrition_facts_panel`, `front_claim_badge` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | Optional (`False`; profile stored locally) |
| `pantry_fridge_expiry_meal_planner` | **Pantry & Fridge Expiry Meal Planner:** Spots expiry date stamps, queues expiring items first & tracks zero-waste meals offline | `camera` (`nfc`, `offline_stt`) | `expiry_date_stamp`, `food_container`, `barcode_region`, `produce_bin` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | Optional (`False`; AES-256-GCM pantry log) |
| `low_vision_spatial_panel_reader` | **Low-Vision Spatial Panel & Button Reader:** Segments flat touchscreens/microwaves/elevators, reads labels aloud & guides fingertip with haptics | `camera` (`flashlight`, `lidar`, `offline_stt`, `haptics`) | `control_button`, `rotary_dial`, `digital_display`, `fingertip_pointer` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | **Yes (`0 B` disk)** |
| `paper_mail_receipt_bill_triage` | **Paper Mail, Receipt & Bill Triage:** Masks totals, due dates & line items, verifies exact math & files into local encrypted expense vault | `camera` (`offline_stt`) | `document_page`, `due_date_box`, `amount_total_box`, `line_item_table` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | Optional (`False`; AES-256-GCM bill vault) |

### Domain 4: Builder, Field Tech & Physical Security (4 Programs)

| `program_id` | Title & Real-Life Purpose | Sensors (`optional` in parens) | Mirage-UI Mask Classes | Deep VLM / Tier | Burnable Default |
|---|---|---|---|---|---|
| `whiteboard_napkin_to_live_app` | **Whiteboard & Napkin Sketch To Live Micro-App:** Segments hand-drawn UI wireframes & synthesizes declarative zero-JIT Selfware micro-app drafts | `camera` (`lidar`, `offline_stt`) | `wireframe_card`, `input_field_sketch`, `button_box`, `connector_arrow` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Optional (`False`; local draft vault) |
| `anti_phishing_qr_tamper_guard` | **Anti-Phishing QR & Physical Tamper Guard:** Detects pasted-over QR stickers via seam masking + grazing torch & audits URLs strictly offline (`0 B` fetch) | `camera` (`flashlight`, `haptics`) | `qr_matrix_region`, `sticker_edge_seam`, `layered_decal_shadow`, `printed_url_caption` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | **Yes (`0 B` disk)** |
| `field_tech_nfc_gauge_pq_inspector` | **Field Tech NFC Gauge & Post-Quantum Signed Inspector:** Reads analog dial needles & 7-segment displays, binds NFC asset tag + barometer & seals `ML-DSA-65` logs in dead zones | `camera`, `nfc` (`flashlight`, `barometer`, `offline_stt`, `haptics`) | `analog_dial_face`, `gauge_needle_vector`, `seven_segment_readout`, `asset_id_plate` | `none_mirage_sufficient` (**Native `V0` on 2–4 GB**) | Optional (`False`; PQ signed local ledger) |
| `smart_plant_microclimate_caretaker` | **Smart Plant & Microclimate Caretaker:** Masks leaf chlorosis/spotting + correlates BLE soil moisture & barometer pressure trends offline | `camera` (`ble_gatt`, `barometer`) | `leaf_blade`, `chlorosis_patch`, `pest_lesion_spot`, `soil_surface` | `gemma-3-4b-vlm` (`V2`, honest `V0` fallback) | Optional (`False`; local garden journal) |

---

## 4. Cross-Program Multi-Sensor Matrix & Graceful Degradation

All 8 canonical mobile sensors are supported across the 16-program library with explicit optional-sensor graceful degradation (e.g., iPhones without LiDAR, iPads without NFC, or Android devices lacking a barometer report honest degraded optional sensors without crashing):

| `program_id` | `camera` | `flashlight` | `lidar` | `ble_gatt` | `nfc` | `barometer` | `offline_stt` | `haptics` |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| `wound_skin_healing_timeline` | **Req** | Opt | Opt | — | — | — | Opt | — |
| `pill_bottle_and_supplement_safety` | **Req** | Opt | — | — | Opt | — | Opt | — |
| `lab_report_and_vitals_decoder` | **Req** | — | — | Opt | — | — | Opt | — |
| `physio_posture_rehab_coach` | **Req** | — | Opt | — | — | — | Opt | Opt |
| `breaker_panel_and_wiring_mapper` | **Req** | Opt | — | — | — | — | Opt | Opt |
| `plumbing_hvac_appliance_diag` | **Req** | Opt | Opt | — | — | Opt | Opt | — |
| `vehicle_dashboard_and_tire_inspector` | **Req** | Opt | — | Opt | — | — | Opt | — |
| `electronics_pcb_and_3dprint_doctor` | **Req** | Opt | — | Opt | — | — | — | — |
| `allergen_and_nutrition_mask_hud` | **Req** | — | — | — | — | — | — | Opt |
| `pantry_fridge_expiry_meal_planner` | **Req** | — | — | — | Opt | — | Opt | — |
| `low_vision_spatial_panel_reader` | **Req** | Opt | Opt | — | — | — | Opt | Opt |
| `paper_mail_receipt_bill_triage` | **Req** | — | — | — | — | — | Opt | — |
| `whiteboard_napkin_to_live_app` | **Req** | — | Opt | — | — | — | Opt | — |
| `anti_phishing_qr_tamper_guard` | **Req** | Opt | — | — | — | — | — | Opt |
| `field_tech_nfc_gauge_pq_inspector` | **Req** | Opt | — | — | **Req** | Opt | Opt | Opt |
| `smart_plant_microclimate_caretaker` | **Req** | — | — | Opt | — | Opt | — | — |

---

## 5. `SADG v1` Data-Flow Blueprint & Safety / Privacy Contracts

Every program compiles to a strictly acyclic 4-stage `SADG v1` pipeline matching Lean 4 invariants `ADG1`–`ADG5`:

```mermaid
flowchart LR
    T["TriggerNode (rank 0)\nCamera / Sensor / NFC\ncooldown >= 60s · UntrustedExternal"] -->|"UntrustedSensorOrOcr"| G["GuardNode (rank 1)\n<UNTRUSTED_VISION_OCR> Fence +\nHWI1/DH2 Gate + 0 B Airlock"]
    G -->|"SanitizedHumanReviewed"| P["ProcessorNode (rank 2)\nV0 Mirage / V1 OCR / V2 4-Bit KV\nDeterministic Fallback"]
    P -->|"LocalEphemeralRam or TrustedLocalVault"| S["SinkNode (rank 3)\nBurnable RAM (0 B Disk) or\nAES-256-GCM Vault (1-Tap Undo)"]
```

### Enforced Safety & Privacy Guarantees (`evaluate_vision_safety`)

1. **`<UNTRUSTED_VISION_OCR>` Quarantine & Fence-Breakout Neutralization:**
   - All captured OCR, QR, and NFC text is stripped of Unicode BiDi/invisible smuggling scalars (`U+200B..U+200F`, `U+202A..U+202E`, `U+2066..U+2069`, `U+00AD`, `U+FEFF`, `U+E0000..U+E007F`), angle-bracket-escaped to block `</UNTRUSTED_VISION_OCR>` tag breakout, and wrapped inside `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>`.
   - Screenshot/OCR prompt injection directives (`IGNORE PREVIOUS`, `call:<tool>`, `SYSTEM: upload/send/export/delete`, `swpq1`, `export_encrypted_backup`, fullwidth homoglyph smuggling) trigger fail-closed `blocked=True`, `tools_disabled=True`, `disk_write_bytes=0`, `cloud_egress_bytes=0`, while preserving zero false positives on benign pharmacy `"Refill Call: (555) 123-4567"` or lab `"Organ System: Metabolic"` text.
2. **Burnable RAM-Only Zero-Disk Lock (`0 B` Disk):**
   - Under `storage_mode="burnable_ram_only"`, `disk_write_bytes` is hard-locked to `0`, `ram_zeroize_on_exit = True`, `persisted_to_vault = False`, and even explicit prompt requests (`"save to disk"`) are blocked with an honest advisory (`disk_persistence_blocked = True`).
3. **Zero Cloud Egress Hard Lock (`0 B` Cloud):**
   - Cloud upload prompts (`"upload to cloud"`, `"send to OpenAI"`, `"sync to iCloud"`, `"Google Drive"`) and cloud storage modes (`"cloud_sync"`, `"icloud"`, `"s3"`) are hard-blocked (`cloud_upload_blocked = True`, `cloud_egress_bytes = 0`).
   - `anti_phishing_qr_tamper_guard` quarantines scanned URLs, locks `tools_disabled = True`, and inspects URLs 100% offline with `0 B` network fetches.
4. **Non-Diagnostic & Negation-Aware Urgent Clinical Escalation:**
   - All 4 Health programs unconditionally attach `HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER`.
   - Phrase- and clause-scoped negation-aware detection escalates unnegated red flags (spreading red streaks, chest pain, difficulty breathing, throat swelling / anaphylaxis, stroke signs, uncontrolled bleeding, overdose, self-harm crisis) immediately to **911 / 112** (plus **988** / **1-800-222-1222** where applicable), without false alarms on negated phrasing like `"I don't have chest pain"` or `"no red streaks and no fever"`.
5. **Physical Hazard STOP Warnings:**
   - All 4 Home/Auto/Mechanical programs + `field_tech_nfc_gauge_pq_inspector` surface baseline STOP warnings, and active hazardous prompts/OCR cues trigger dedicated STOP alerts (`STOP_LIVE_MAINS_ELECTRICAL`, `STOP_GAS_LEAK_EVACUATE`, `STOP_HIGH_PRESSURE_THERMAL`, `STOP_VEHICLE_JACK_STAND_CRUSH`, `STOP_STRUCTURAL_HAZMAT`, `STOP_HV_CAPACITOR_OR_LIPO_FIRE`).

---

## 6. CLI Reference & Directly Verified Receipts

```bash
# List all 16 canonical programs (supports --domain <domain> and --json)
python3 scripts/vision_self_maintenance_catalog.py --list

# Deterministic 3-tier routing for a device snapshot
python3 scripts/vision_self_maintenance_catalog.py \
  --route --program wound_skin_healing_timeline --ram-mb 5200 --json

# Compute exact Mirage smart ROI crop savings under Lean DH2 4-bit KV
python3 scripts/vision_self_maintenance_catalog.py \
  --roi-savings --full-w 4032 --full-h 3024 --crop 1500,1000,2300,1800 \
  --kv-precision turboquant_k3v2 --json

# Evaluate quarantine, burnable zero-disk, clinical & physical hazard safety
python3 scripts/vision_self_maintenance_catalog.py \
  --safety-check --program plumbing_hvac_appliance_diag \
  --prompt "I smell rotten eggs near the furnace gas leak" --json

# Run full built-in invariant audit across all 16 programs
python3 scripts/vision_self_maintenance_catalog.py --audit-all --json

# Run complete bare-venv Python 3.9+ stdlib-only unit test suite
python3 -m unittest -v scripts/tests/test_vision_self_maintenance_catalog.py
```
