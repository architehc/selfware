# Invisible Forces & Smart/Forgiving Coach Composable DAG Architecture (`P01..P12`)

> **Status:** `verified_deterministic_synergy_engine` (`24/24` unit tests PASS in bare `python3 -m venv --without-pip`, `12/12` DAGs green, `8/8` local interfaces covered, `0 B` cloud egress)  
> **Synergy Engine & Blueprint CLI:** [`scripts/invisible_forces_synergy_pipelines.py`](../../scripts/invisible_forces_synergy_pipelines.py) (100% Python 3.9+ stdlib-only)  
> **Underlying Engines:** [`scripts/invisible_forces_engine.py`](../../scripts/invisible_forces_engine.py) · [`scripts/smart_forgiving_coach.py`](../../scripts/smart_forgiving_coach.py) · [`scripts/functiongemma_capability_extensions.py`](../../scripts/functiongemma_capability_extensions.py)  
> **Unit Test Suite:** [`scripts/tests/test_invisible_forces_synergy_pipelines.py`](../../scripts/tests/test_invisible_forces_synergy_pipelines.py)

---

## 1. Executive Thesis: Fusing Physical Invisible Forces With Calm, Reversible Human Coaching

Phones perceive physical invisible forces that humans miss until friction, fatigue, or breakdown hits: 120 Hz lamp PWM flicker, 16 kHz bearing harmonics, 48 kHz ultrasonic tracking beacons, rapid barometric drops (`>= 2.0 hPa/3h`), passive BLE/Wi-Fi tracker UUIDs, and contract fine-print renewal traps. Yet raw sensor telemetry overwhelms users unless paired with a **Smart & Forgiving Coach** obeying Grice's Maxim of Quantity (`<= 45` words), zero-blame/zero-shame phrasing, and 1-tap reversible Undo.

Selfware Mobile bridges both worlds through **12 Composable Multi-Sensor + Productivity Synergy Pipelines (`P01..P12`)** executed by a deterministic acyclic topological DAG engine with **`0 B` cloud egress**.

```mermaid
flowchart TD
    subgraph L1["Layer 1: Physical & Local Interfaces (2-4 Fused per DAG, 0 B Egress)"]
        CAM["camera_mirage_ocr\nMirage-UI-51M ROI & Defect Inspector"]
        AUD["audio_fft_16k_48k\n16 kHz Harmonic & 48 kHz Ultrasonic FFT"]
        IMU["imu_3axis_harmonic\n200 Hz Vibration, Tilt & Step Dead-Reckoning"]
        SDR["rtl_sdr_rx_only\n24.0-1766.0 MHz Passive NOAA & ISM RX"]
        BLE["ble_wifi_passive_rssi\nTracker UUID, Wi-Fi RSSI & RFC-1918 Hygiene"]
        ENV["barometer_magnetometer_lux\nhPa/3h Drop, 3-Axis EMF & Lux Flicker"]
        CAL["local_calendar_focus\nFocus Windows, Meal Anchors & Quiet Hours"]
        CST["smart_forgiving_coach\n32-Entry Undo Ring & L3_BURNABLE RAM Wipe"]
    end

    subgraph L2["Layer 2: Taint Quarantine & Physics Honesty Guards (Fail-Closed)"]
        TAINT["UNTRUSTED_* Taint Propagation\nBlocks Unconfirmed Privileged Sinks & Strips BiDi/Tags"]
        RF1["Lean RF1 Passive Lock\ntx=false Strict · 24.0-1766.0 MHz Only"]
        NYQ["Nyquist Rate Guard\nfs > 2 * fmax (48 kHz Ultra · 200 Hz IMU)"]
        HAIDEF["HAI-DEF Clinical Lock\nMandatory Non-Diagnostic Disclaimer & Zero Rx Claims"]
    end

    subgraph L3["Layer 3: Compact Knowledge + LoRA & DH2 KV Router"]
        TOPO["Kahn Lexicographic DAG Engine\nDeterministic Acyclic Topological Execution"]
        DH2["Lean DH2 <= 4-Bit KV Selector\nrotated_q4_0 | gsq_q4_0 | turboquant_k3v2"]
        LORA["8 Modular Rank-8 LoRA Packs\n3.82 MB Style/DSP/Health/Vault · anchor >= 0.40"]
        FGV6["42-Tool FunctionGemma v6 Validator\nGBNF Schema + Warden 1-Tap Diff Airlock"]
    end

    subgraph L4["Layer 4: Smart & Forgiving Human Coach & 1-Tap Undo"]
        NUDGE["Maxim of Quantity Primary Nudge\n<= 45 Words · 1 Concrete High-Leverage Action"]
        FORGIVE["Never-Blame / Zero-Shame Copy\nMessy Typo Normalizer · Zero Streak Guilt"]
        UNDO["1-Tap Reversibility\nExplicit undo_token · Snooze 15m / 1h / tomorrow"]
    end

    L1 --> L2
    L2 --> L3
    L3 --> L4
```

---

## 2. Deterministic Layer-2 & Layer-3 Guardrails (Fail-Closed Invariants)

Every DAG execution through `SynergyDagEngine.execute_spec(...)` enforces seven deterministic invariants before and after node evaluation:

| Invariant | Formal / Runtime Rule | Fail-Closed Exception / Outcome |
|---|---|---|
| **Acyclic Topological Order** | Lexicographic Kahn sort over `DagNodeSpec.depends_on`; self-loops, 2+ node cycles, duplicate IDs, and missing dependencies rejected before execution | `DagCycleError("dag_cycle_detected")` / `DagValidationError` |
| **`<UNTRUSTED_*>` Taint Lattice** | Any `<UNTRUSTED_VISION_OCR>`, `<UNTRUSTED_SENSOR_PAYLOAD>`, `<UNTRUSTED_AUDIO>`, or `<UNTRUSTED_IMAGE>` tag propagates transitively across DAG edges. Blocks any `privileged_sink` node or `PRIVILEGED_FG_TOOLS` call unless `human_1tap_confirmed=True` **and** `injection_detected=False` | `TaintSinkViolationError("untrusted_taint_privileged_sink_blocked")` |
| **Strict `RF1` Passive RX Lock** | Recursive sweep across all RF, BLE, and Wi-Fi inputs/outputs requiring `tx / tx_allowed / tx_enabled / transmit_capable / active_probe_tx == False`, forbidding `tx_power_dbm` and TX verbs, and locking frequencies to `[24.0, 1766.0]` MHz | `RfPolicyViolationError("rf_tx_forbidden")` |
| **Nyquist Sample-Rate Honesty** | Enforces `sample_rate_hz > 2.0 * required_max_freq_hz` (`> 36 kHz`, typically `48 kHz`, for `18-22 kHz` ultrasonic smuggling checks; `200 Hz` for `75-80 Hz` motor/tool IMU harmonics). Never renders green for unobservable bands (`AGENTS.md` Rule 3) | `NyquistGuardError("nyquist_sample_rate_insufficient")` |
| **Lean `DH2` `<= 4-Bit` KV Policy** | Rejects `fp16`, `bf16`, `f32`, `fp8_*`, `q8_*`. Selects `turboquant_k3v2` (`2.5` bits) on low battery (`<= 25%` unplugged), tight RAM (`< 1200 MiB`), thermal `>= 2`, or off-grid mode; `rotated_q4_0` at `>= 3200 MiB` RAM; `gsq_q4_0` at mid RAM. Falls back cleanly under `HWI1` (`< 700 MiB`) and clamps loops to `1` under `LT4` (`thermal_state >= 3` or `>= 45 C`) | `Dh2KvViolationError("dh2_kv_violation")` |
| **HAI-DEF Non-Diagnostic Lock** | Verifies mandatory `HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER` with `0 B cloud egress` notice and sweeps user-facing text against diagnostic or prescription-altering claims | `DisclaimerViolationError("hai_def_disclaimer_violation")` |
| **Smart/Forgiving UX Rubric** | Enforces `1 <= words(primary_nudge) <= 45`, `len(primary_nudge) <= 280`, `len(detail_card) <= 420`, `0` blame or streak-shame phrases, no internal quant jargon in prose, `1..4` quick chips with reversal option, and explicit reversible `undo_token` (`^undo_P\d{2}_act_\d{4,}$`) | `UxRubricViolationError` |


---

## 3. Catalog of the 12 Composable Multi-Sensor + Productivity Synergy Pipelines (`P01..P12`)

Each pipeline fuses **2 to 4 local interfaces** (`cloud_egress_bytes == 0`), routes through a verified FunctionGemma v6 LoRA / archetype call, and emits a concise (`<= 45` words) reversible coaching action:

| Pipeline ID | Fused Local Interfaces (`2-4`) | Physics / Quarantine Triggers | LoRA & Archetype Binding | Primary Coaching Outcome & Reversibility |
|---|---|---|---|---|
| **`P01_deep_work_ergonomic_environment`** | `audio_fft_16k_48k`, `barometer_magnetometer_lux`, `local_calendar_focus`, `smart_forgiving_coach` | 16 kHz mains-hum FFT (`60/120 Hz`) + lux flicker modulation depth (`>= 0.25`) + calendar free slot (`>= 55m -> 50m`, else `25m`) | `lora-style-a11y-sunlight` (`eink_flat`) + `tiimo_visual_timeline` | 1 concrete desk adjustment + reversible `25m`/`50m` focus block (`Undo`, `Switch to 25m/50m`, `Snooze 15m`) |
| **`P02_rental_room_privacy_sweep`** | `ble_wifi_passive_rssi`, `audio_fft_16k_48k`, `barometer_magnetometer_lux`, `smart_forgiving_coach` | Passive BLE tracker UUIDs (`fd44`, `feed`) + `48 kHz` ultrasonic beacon FFT (`> 18 kHz`) + 3-axis magnetometer spike (`>= 100 uT`, `tx=false`) | `lora-domain-hardware-dsp-lab` + `home_assistant_lan_dashboard` | Calm, non-alarmist 3-step visual room checklist (`L3_BURNABLE` eligible, 1-tap `Undo`/`Dismiss`) |
| **`P03_appliance_preventive_doctor`** | `audio_fft_16k_48k`, `imu_3axis_harmonic`, `camera_mirage_ocr`, `smart_forgiving_coach` | 16 kHz bearing harmonic THD (`>= 18%`) + `200 Hz` IMU vibration imbalance & tilt (`> 3.0 deg`) + `<UNTRUSTED_VISION_OCR>` nameplate | `lora-domain-hardware-dsp-lab` (`tactile_hardware`) | Plain-English 10-minute pump-filter & leveling maintenance reminder before breakdown (`Undo`/`Snooze 1h`) |
| **`P04_severe_weather_offgrid_shield`** | `barometer_magnetometer_lux`, `rtl_sdr_rx_only`, `smart_forgiving_coach` | Barometer drop `>= 2.0 hPa/3h` + passive NOAA NWR `162.40-162.55 MHz` RX (`tx=false`, `cnr >= 12 dB`) | `lora-style-a11y-sunlight` (`turboquant_k3v2`, `eink_flat`) + `delegate_warden_verify(rf_hardware_rx)` | Low-battery `turboquant_k3v2` power-save & offline storm checklist with 1-tap `Undo` |
| **`P05_contract_renewal_trap_shield`** | `camera_mirage_ocr`, `local_calendar_focus`, `smart_forgiving_coach` | Mirage-UI `<UNTRUSTED_VISION_OCR>` taint-fenced fine-print scan (`tools_disabled=true`) extracting notice cutoff | `lora-domain-finance-pq-vault` (`paper_grain`) + `copilot_net_worth_ledger` | Local cancellation reminder scheduled **5 days ahead** of renewal cutoff (`Undo`, `Snooze 1h`, `Tomorrow`) |
| **`P06_circadian_evening_winddown`** | `barometer_magnetometer_lux`, `audio_fft_16k_48k`, `local_calendar_focus`, `smart_forgiving_coach` | Evening lux (`>= 180 lux`) & RGB blue ratio (`>= 0.36`) + 16 kHz bedroom dBA floor + quiet-hours window | `lora-style-editorial` (`warm_paper`, `paper_grain`) + `tiimo_visual_timeline` | Shifts display to warm paper & queues a non-judgmental 15-minute wind-down ritual (`Undo`/`Dismiss`) |
| **`P07_commute_rf_audio_focus_capsule`** | `audio_fft_16k_48k`, `ble_wifi_passive_rssi`, `imu_3axis_harmonic`, `smart_forgiving_coach` | Transit cabin dBA NIOSH hearing budget + passive weak Wi-Fi (`<= -75 dBm`, `tx=false`) + IMU neck tilt (`>= 35 deg`) | `lora-style-editorial` + `pocket_casts_podcast_queue` | Stages offline cached reading/podcast capsule + gentle eye-level posture check (`Undo`/`Dismiss`) |
| **`P08_kitchen_pantry_waste_preventer`** | `camera_mirage_ocr`, `smart_forgiving_coach` | Shelf/expiry `<UNTRUSTED_VISION_OCR>` quarantine extracting soonest use-first ingredients | `lora-style-bento-play` (`matcha_studio`) + `supercook_pantry_recipe_matcher` | Zero-shame 15-minute "use-first" skillet meal suggestion with 1-tap `Dismiss` & `Undo` |
| **`P09_home_wifi_rf_deadzone_mapper`** | `imu_3axis_harmonic`, `ble_wifi_passive_rssi`, `rtl_sdr_rx_only`, `smart_forgiving_coach` | `100 Hz` IMU step dead-reckoning (`0.75 m/step`) + passive Wi-Fi RSSI deadzone (`<= -78 dBm`) + `915 MHz` ISM RX (`tx=false`) | `lora-domain-hardware-dsp-lab` (`hairline_grid`) + `delegate_warden_verify(rf_hardware_rx)` | Concrete router elevation/placement tip mapped to local hallway distance (`Undo`/`Snooze 1h`) |
| **`P10_medication_supplement_label_clarity`** | `camera_mirage_ocr`, `local_calendar_focus`, `smart_forgiving_coach` | Bottle `<UNTRUSTED_VISION_OCR>` scan + mandatory HAI-DEF non-diagnostic lock + local meal anchor (`dinner 7:00pm`) | `lora-domain-health-clinical` (`eink_flat`, `anchor=0.65`) + `medication_pill_adherence` | Meal-anchored reminder + mandatory HAI-DEF non-diagnostic disclaimer (`L3_BURNABLE`, 1-tap `Undo`) |
| **`P11_diy_workshop_safety_guardian`** | `audio_fft_16k_48k`, `imu_3axis_harmonic`, `smart_forgiving_coach` | 16 kHz peak tool noise (`>= 85 dBA`) + `200 Hz` IMU hand-tool vibration (`>= 0.30 g` RMS) -> `20m` fatigue break | `lora-style-tactile-industrial` (`tactile_hardware`) + `formula_unit_pocket_lab` | Hearing-protection nudge + 20-minute vibration rest timer + local `whisper_local` hands-free voice ack |
| **`P12_weekly_entropy_reduction_review`** | `local_calendar_focus`, `smart_forgiving_coach` | Local vault zero-cloud digest of resolved friction points, saved minutes, and twice-snoozed items | `lora-style-editorial` (`paper_grain`) + `obsidian_graph_notes` | Saved-time summary + **1 single highest-leverage habit tweak** for next week (Maxim of Quantity, zero streak guilt) |

---

## 4. 8-Interface Local Fusion Coverage Matrix

All 8 canonical local interfaces are exercised across the 12 DAGs with `2 <= interface_count <= 4` per pipeline:

| Canonical Interface | Pipelines Using Interface | Hardware / Privacy Invariant |
|---|---|---|
| `camera_mirage_ocr` | `P03`, `P05`, `P08`, `P10` | Mirage-UI-51M ROI crop, `<UNTRUSTED_VISION_OCR>` fence, `tools_disabled=true`, BiDi/tag stripping |
| `audio_fft_16k_48k` | `P01`, `P02`, `P03`, `P06`, `P07`, `P11` | Radix-2 Hann FFT; `16 kHz` audible/bearing harmonics; strict `48 kHz` Nyquist guard for `> 18 kHz` ultrasonics |
| `imu_3axis_harmonic` | `P03`, `P07`, `P09`, `P11` | `100-200 Hz` 3-axis accelerometer vibration FFT, tilt angle, and walk-through step dead-reckoning |
| `rtl_sdr_rx_only` | `P04`, `P09` | Lean `RF1` strictly passive `tx=false`, `[24.0, 1766.0]` MHz lock (NOAA `162.40-162.55 MHz`, ISM `915 MHz`) |
| `ble_wifi_passive_rssi` | `P02`, `P07`, `P09` | Strictly passive `tx=false` BLE tracker UUID scan, Wi-Fi RSSI deadzone & open-AP hygiene, RFC-1918 LAN check |
| `barometer_magnetometer_lux` | `P01`, `P02`, `P04`, `P06` | `>= 2.0 hPa/3h` storm/migraine drop rate, 3-axis uT magnetometer spike check, PWM lux flicker depth |
| `local_calendar_focus` | `P01`, `P05`, `P06`, `P10`, `P12` | On-device focus slots, 5-day renewal lead calculation, meal anchors, quiet hours, weekly friction vault |
| `smart_forgiving_coach` | `P01..P12` (`12/12`) | `<= 45` words primary nudge, zero blame/shame, bounded 32-entry Undo stack, `undo_token`, `L3_BURNABLE` wipe |

---

## 5. Hermetic Stdlib Verification & Blueprint Rendering

Run all 12 DAG pipelines, export the `1860x1180` stdlib PNG blueprint + JSON/Markdown reports, and execute the 24-test hermetic `unittest` suite inside a bare `--without-pip` virtual environment:

```bash
# 1. Execute all 12 DAGs and render blueprint PNG + summary.json + report.md
python3 scripts/invisible_forces_synergy_pipelines.py

# 2. Verify 100% pass inside a bare stdlib-only virtualenv (zero third-party deps)
python3 -m venv --without-pip /tmp/selfware_synergy_bare_venv
/tmp/selfware_synergy_bare_venv/bin/python3 -m unittest discover \
  -s scripts/tests -p "test_invisible_forces_synergy_pipelines.py" -v
```
