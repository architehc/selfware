# Sovereign Local Hardware & On-Device AI Experiment Lab Architecture

**Status:** Canonical Permanent Substrate Architecture (`release/v0.9.17-mobile`)  
**Formal Verification:** Core Lean 4 Model #11 (`formal/HardwareExperimentSandboxBounds.lean`, invariants `RF1` + `EXP1`–`EXP4`, `0` proof escape hatches, `50` conformance table rows)  
**Runtime Engine:** Pure-Rust `crates/selfware-mobile/src/experiment_lab.rs` (zero new Cargo dependencies)  
**Privacy & Safety North Star:** `tx_allowed = false` RX-only RF hardware lock · `0 B` ambient cloud egress · `<UNTRUSTED_SENSOR_PAYLOAD>` taint quarantine · strict 4-bit KV cache (`DH2`) · `L3_BURNABLE` biometric isolation · guaranteed deterministic replay fallback even with zero physical hardware attached.

---

## 1. Why a Sovereign Hardware & AI Experiment Lab?

Building real-world sensor + AI workflows on mobile phones usually breaks in five predictable ways:
1. **Hardware flakiness & "works only when the dongle is plugged in":** An RTL-SDR USB dongle, BLE peripheral, or industrial accelerometer isn't attached during CI or while iterating on the couch, stalling development.
2. **Accidental RF / regulatory / actuator hazards:** Unconstrained SDR wrappers risk accidental RF transmission outside amateur/ISM bands, or letting a spoofed radio packet trigger a physical actuator or wallet action.
3. **Silent cloud leakage of raw captures:** Raw IQ buffers, camera macro photos, microphone audio, and LoRA checkpoints leak personal/RF environments to third-party telemetry endpoints.
4. **Mobile OOMs, thermal throttling & lost training progress:** Running an on-device classifier or micro-adapter with `q8_0`/`f16` KV cache or through a thermal spike crashes the app and discards training epochs.
5. **Unreproducible scratchpads:** Ad-hoc notebooks lack versioned fixtures, structured metrics ledgers, 1-tap rollback, or clean shareable experiment bundles.

The **Sovereign Hardware & AI Experiment Lab** solves all five by uniting **8 local hardware sensor modalities** (`RTL-SDR USB/LAN 24–1766 MHz`, `3-Axis Accelerometer/IMU`, `Microphone/Audio DSP`, `Camera Image ROI`, `Video Kinematics Stream`, `BLE Peripheral`, `NFC Tag`, `Barometer/Magnetometer`) with a **formally verified 5-pillar execution architecture** so every experiment runs safely, reproducibly, and completely offline.

```mermaid
flowchart LR
    subgraph SENSORS["Pillar 1: Unified Sensor HAL + Replay Fixtures"]
        HW["Live Local Hardware\n(RTL-SDR USB/mTLS LAN, IMU,\nMic, Camera, Video, BLE, NFC, Baro)"]
        FIX["Deterministic Replay Fixtures\n(experiments/<id>/FIXTURES/)"]
        SYN["Pure-Rust Synthetic Generators\n(Bearing Fault, 433 OOK, ADS-B, PCM)"]
        HW --> RB["Typed SensorFrameRingBuffer<T>\n(Bounded RAM · SHA-256 Digest · Burnable)"]
        FIX --> RB
        SYN --> RB
    end

    subgraph AIRLOCK["Pillar 2: Lean 4 Safety & Privacy Airlocks (Model #11)"]
        RF1["RF1: RX-Only Lock\ntx_allowed=false · 24-1766 MHz"]
        EXP1["EXP1: Zero Cloud Egress\n0 B Cloud · RFC-1918 mTLS Only"]
        EXP2["EXP2: Taint Quarantine\n<UNTRUSTED_SENSOR_PAYLOAD>\nHuman Gate for Privileged Sinks"]
        EXP3["EXP3: Training Guardrail\n4-Bit KV · Thermal<3 · Bat>=20% · RAM"]
        EXP4["EXP4: Replay Totality +\nL3_BURNABLE Isolation"]
    end

    subgraph LOOP["Pillar 3-5: Closed-Loop DSP / AI & Reproducible Workspace"]
        DSP["Pure-Rust DSP / Real DFT /\nZ-Score Anomaly / Micro-Adapter"]
        EVAL["Honest Scorecard\n(accuracy_bps, latency_ms, ram_mb, 0 B egress)"]
        WS["Permanent Workspace\nEXPERIMENT.json · PIPELINE.md\nMETRICS.jsonl · CHECKPOINTS/ · .zip"]
        DSP --> EVAL --> WS
    end

    RB --> RF1 --> EXP1 --> EXP2 --> EXP4 --> EXP3 --> DSP
```

---

## 2. The 5-Pillar Architecture

### Pillar 1: Unified Local Sensor HAL & Deterministic Replay Fixtures (`Live | Recorded | Synthetic`)

Every hardware modality implements the exact same bounded, typed ring-buffer contract (`SensorFrameRingBuffer<T>`):
- **Fixed-capacity RAM ring buffer** with monotonic sequence numbers, microsecond timestamps, and deterministic SHA-256 window digests — preventing unbounded memory growth during high-rate RF/IMU/audio capture.
- **Three seamless source modes (`SensorSourceMode`):**
  1. **`LiveHardware`:** Direct USB-OTG / CoreMotion / AVFoundation / Android Camera2 / CoreBluetooth / NFC / private-LAN mTLS RTL-SDR stream.
  2. **`DeterministicReplayFixture`:** Bit-exact local fixture recorded under `experiments/<exp_id>/FIXTURES/`.
  3. **`SyntheticSignalGenerator`:** Pure-Rust deterministic mathematical signal generator built directly into `selfware-mobile` (zero external files required).
- **Totality guarantee (`EXP4`):** Whenever `hardware_attached == false` (such as CI, desktop simulation, or a phone without an attached RTL-SDR USB dongle), the lab deterministically downshifts `LiveHardware -> DeterministicReplayFixture -> SyntheticSignalGenerator`. Every experiment **always executes end-to-end** without stubbed fake-green shortcuts.

| Modality (`SensorModality`) | Typical Sampling / Band | Untrusted External Taint? | Default Health/Bio Tier | Built-In Deterministic Fixture |
| :--- | :--- | :--- | :--- | :--- |
| `RtlSdrRadio` | `24–1766 MHz` RX-only, IQ magnitude / envelope | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `StandardEncryptedVault` | 1090 MHz ADS-B Mode-S & 433 MHz ISM OOK |
| `AccelerometerImu` | `200–1000 Hz` 3-axis `(ax, ay, az)` | No (local inertial) | `L3_BURNABLE` if health/bio | 3-axis bearing-fault fundamental + harmonic |
| `AudioMicrophoneDsp` | `8–48 kHz` mono PCM frames | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `L3_BURNABLE` if health/bio | Multi-tone acoustic hum + transient impulse |
| `CameraImageRoi` | Cropped grayscale/RGB ROI tiles | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `L3_BURNABLE` if health/bio | Macro surface defect contrast / edge ROI |
| `VideoKinematicsStream` | `30–60 fps` 2D joint / object keypoints | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `L3_BURNABLE` if health/bio | Oscillating joint-angle ROM trajectory |
| `BlePeripheral` | GATT notifications & advertisements | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `StandardEncryptedVault` | Heart-rate / environmental GATT packets |
| `NfcTag` | NDEF records | **Yes** (`<UNTRUSTED_SENSOR_PAYLOAD>`) | `StandardEncryptedVault` | Bounded NDEF text/URI fixtures |
| `BarometerMagnetometer` | `1–50 Hz` hPa / µT readings | No (local ambient) | `StandardEncryptedVault` | Pressure-drop & heading sweep |

---

### Pillar 2: Hardware Safety & Privacy Airlocks (Formally Proven in Lean 4 Model #11)

All five hardware and AI safety laws are formally mechanized in Core Lean 4 (`formal/HardwareExperimentSandboxBounds.lean`, zero `sorry`/`admit`/`axiom`/`native_decide`/`unsafe`) and locked row-for-row against Rust conformance tests (`formal/hardware_experiment_sandbox_table.json`):

| Invariant | Formal Safety Law | Failure Mode Prevented |
| :--- | :--- | :--- |
| **`RF1`** | **RF Receive-Only Lock & Band Bounds:** `tx_allowed = false` unconditionally across all modalities; for `RtlSdrRadio`, `24 <= rx_freq_mhz <= 1766`. | Accidental RF transmission violating FCC/CE/ITU rules or tuning hardware outside R820T2/R828D bounds. |
| **`EXP1`** | **Zero Cloud Egress & RFC-1918 mTLS Bridge:** `cloud_egress_bytes == 0` strictly. Optional network sensor bridge (e.g., home Raspberry Pi `rtl_tcp`) is allowed ONLY on verified RFC-1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) with `mtls_verified == true`. Public endpoints are unconditionally blocked. | Silent cloud upload of raw RF spectrum, home audio, camera frames, or LoRA checkpoints; SSRF/MITM against unauthenticated LAN bridges. |
| **`EXP2`** | **Untrusted Sensor Payload Taint Quarantine:** Decoded RF packets (ADS-B, ISM 433, POCSAG), camera OCR, audio transcripts, video frames, BLE, and NFC payloads carry `tainted = true` and MUST be wrapped in `<UNTRUSTED_SENSOR_PAYLOAD>...</UNTRUSTED_SENSOR_PAYLOAD>` (with closing-tag smuggling neutralized) before entering any LLM/tool planner. Direct reach to any `PrivilegedActuatorOrWallet` sink is blocked unless `quarantine_wrapped == true && human_gate_approved == true`. | Over-the-air RF / QR / audio prompt injection hijacking a local agent to trigger an actuator or sign a wallet transaction. |
| **`EXP3`** | **Thermal / Battery / RAM / 4-Bit KV Training Guardrail:** On-device AI training & evaluation enforces Lean `DH2` strict 4-bit KV cache (`kv_bits == 4`: `gsq_q4_0` or `rotated_q4_0`; **never** `q8_0`/`f16`/`f32`), and automatically pauses with zero-loss deterministic checkpointing (`saved_step == completed_step`) whenever `thermal_state >= 3`, `battery_pct < 20 && !charging`, or `ram_headroom_mb < tier_min_ram_mb`. | Thermal shutdowns, iOS jetsam/Android LMK kills, battery drain, or losing hours of on-device fine-tuning epochs. |
| **`EXP4`** | **Deterministic Replay Fallback + `L3_BURNABLE` Isolation:** (a) Every experiment remains executable when `hardware_attached == false` via deterministic fallback (`Live -> Replay -> Synthetic`); (b) Camera, Audio, Video, and IMU health/biometric experiments default to `L3_BURNABLE` (`FLAG_SECURE`, biometric lock, `disk_persistence_allowed == false`), and calling `burn()` wipes RAM ring buffers and leaves `0 B` persisted on disk. | Broken experiments without physical dongles; sensitive health/biometric camera/audio recordings persisting on flash storage or leaking via screenshots. |

---

### Pillar 3: Closed-Loop Reproducible Experiment Lifecycle

Every experiment follows a deterministic six-stage loop where every transition is recorded honestly and reversible with 1 tap:

```mermaid
flowchart LR
    S1["1. Capture\n(Live / Replay / Synthetic\nRing Buffer)"] --> S2["2. Replay Fixture\n(Bit-Exact Snapshot\n+ SHA-256 Digest)"]
    S2 --> S3["3. Label & Slice\n(Windowed Features\n+ Quarantine Tagging)"]
    S3 --> S4["4. Train Micro-Adapter\n(4-Bit KV · EXP3 Guard\nZero-Loss Checkpoints)"]
    S4 --> S5["5. Evaluate Scorecard\n(accuracy_bps · latency_ms\nram_mb · 0 B Egress)"]
    S5 --> S6["6. Promote or\n1-Tap Rollback\n(CHECKPOINTS/ + .zip Export)"]
```

#### Permanent On-Disk Workspace Layout

Standard (non-burnable) experiments live under a reproducible directory tree encrypted at rest inside the Selfware workspace:

```text
<workspace_root>/experiments/<exp_id>/
├── EXPERIMENT.json          # Canonical manifest (modality, AI task, RF1/EXP1-4 policy, active checkpoint, SHA-256)
├── PIPELINE.md              # Human-readable experiment contract, parameters, and safety posture
├── FIXTURES/                # Deterministic replay fixtures (bit-exact JSON/binary windows with SHA-256)
│   └── baseline_window.json
├── METRICS.jsonl            # Append-only structured run scorecards (accuracy_bps, latency_ms, ram_mb, egress_bytes=0)
└── CHECKPOINTS/             # Versioned deterministic model/classifier checkpoints enabling Promote & 1-Tap Rollback
    ├── ckpt_0001_<sha8>.json
    └── ckpt_0002_<sha8>.json
```

- **Atomic Writes & Path Confinement:** All writes use `atomic_write_file_confined` (temp file + `fsync` + atomic rename + symlink/traversal confinement).
- **1-Tap Checkpoint Promotion & Rollback:** Promoting a verified checkpoint updates `EXPERIMENT.json`'s `active_checkpoint_id` while retaining previous checkpoints immutably so 1-tap rollback restores the exact prior weights and digest without deleting `METRICS.jsonl`.
- **Clean `.zip` Bundle Export:** Exporting an experiment packages `EXPERIMENT.json`, `PIPELINE.md`, `FIXTURES/`, `METRICS.jsonl`, and `CHECKPOINTS/` through `crate::workspace_bundle::package_entries_zip` with automatic secret/DLP scanning, `SELFWARE_MANIFEST.sig.json` SHA-256/CRC-32 verification, and **`0 B` cloud egress**.
- **`L3_BURNABLE` Ephemeral Mode:** When `isolation_tier == L3Burnable`, raw captures and temporary checkpoints remain strictly in zeroizable RAM (`disk_persistence_allowed == false`). Calling `burn()` immediately zeroes all RAM buffers and guarantees `persisted_disk_bytes == 0`.

---

### Pillar 4: Pure-Rust Deterministic DSP, Anomaly Detection & On-Device Micro-Adapters

To ensure *everything just works* on every target (iOS ARM64, Android ARM64, macOS, Linux CI) with zero native C/Python dependency fragility, `crates/selfware-mobile/src/experiment_lab.rs` ships complete pure-Rust DSP and micro-learning kernels:

1. **Exact Real DFT Spectral Engine (`compute_real_dft_spectrum`):** Computes exact frequency bins, per-bin magnitude, total spectral energy, dominant peak frequency (`peak_freq_hz`), and spectral centroid on real sensor windows (`N = 16..=512`).
2. **Z-Score Anomaly Detector (`detect_zscore_anomalies`):** Computes baseline mean/standard deviation and flags energy/harmonic spikes exceeding configurable `z_threshold`, outputting honest basis-point classification metrics (`accuracy_bps`, `precision_bps`, `recall_bps`).
3. **EXP3-Guarded Tiny Classifier Trainer (`train_tiny_classifier_with_guardrails`):** Runs deterministic feature-normalized binary/multi-class linear/prototype updates step-by-step. Before **every epoch**, the engine evaluates `EXP3` (`kv_bits == 4`, `thermal_state < 3`, `charging || battery_pct >= 20`, `ram_headroom_mb >= tier_min_ram_mb`). If thermal/battery/RAM trips mid-training, the trainer halts cleanly, writes an atomic zero-loss checkpoint (`saved_step == completed_step`), and resumes seamlessly from `saved_step` once conditions recover.
4. **Deterministic Protocol Decoders:**
   - **433 MHz ISM OOK Pulse-Width Demodulator:** Extracts preamble, sensor channel, temperature/humidity telemetry, checksum verification, and wraps decoded output in `<UNTRUSTED_SENSOR_PAYLOAD>`.
   - **1090 MHz ADS-B Mode-S Envelope Digest:** Validates DF17 preamble energy, extracts ICAO 24-bit hex + barometric altitude + CRC-24 verification digest, and wraps output in `<UNTRUSTED_SENSOR_PAYLOAD>`.

---

### Pillar 5: Six Canonical Starter Experiment Templates

Every installation ships with **6 formally verified starter templates** ready for 1-tap launch (live when hardware is present, bit-exact replay/synthetic fallback when unplugged):

| # | Template ID | Modality | AI / DSP Task | Safety & Isolation Posture |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `rtl_sdr_adsb_radar` | `RtlSdrRadio` (`1090 MHz`) | `DspDemodulator` | `RF1` RX-only (`tx=false`), `EXP1` `0 B` cloud, `EXP2` `<UNTRUSTED_SENSOR_PAYLOAD>` quarantine |
| 2 | `rtl_sdr_ism433_sensors` | `RtlSdrRadio` (`433 MHz`) | `DspDemodulator` | `RF1` RX-only (`tx=false`), `EXP1` optional RFC-1918 mTLS LAN bridge (`192.168.1.42`), `EXP2` quarantine |
| 3 | `imu_bearing_vibration_ai` | `AccelerometerImu` (`512 Hz`) | `FftAnomalyDetector` + `TinyClassifierTrain` | `EXP1` local-only, `EXP3` 4-bit KV (`320 MB` tier floor), synthetic 30 Hz + 120 Hz bearing-fault fixture |
| 4 | `audio_acoustic_anomaly_dsp` | `AudioMicrophoneDsp` (`8 kHz` PCM) | `FftAnomalyDetector` | `EXP2` `<UNTRUSTED_SENSOR_PAYLOAD>` quarantine, `EXP3` 4-bit KV (`384 MB`), synthetic 440 Hz + 1760 Hz impulse |
| 5 | `camera_macro_fewshot_inspector` | `CameraImageRoi` | `FewShotVisionHead` | `EXP2` `<UNTRUSTED_SENSOR_PAYLOAD>` quarantine, `EXP3` 4-bit KV (`768 MB`), deterministic defect contrast ROI |
| 6 | `video_kinematics_motion_lab` | `VideoKinematicsStream` | `KinematicsTracker` | **`EXP4` `L3_BURNABLE`** (`FLAG_SECURE`, biometric lock, `0 B` disk persistence after burn), `EXP3` 4-bit KV (`1024 MB`) |

---

## 3. Formal Verification & Conformance Cross-Reference

- **Lean 4 Model #11:** `formal/HardwareExperimentSandboxBounds.lean` (`0` `sorry`, `0` `admit`, `0` `axiom`, `0` `native_decide`, `0` `unsafe`)
- **Exported Conformance Table:** `formal/hardware_experiment_sandbox_table.json` (`50` verified rows covering `RF1`, `EXP1`, `EXP2`, `EXP3`, `EXP4` replay fallback, `EXP4` `L3_BURNABLE` isolation, and all 6 starter templates)
- **CI Enforcement:** `CHECK_FORMAL_REQUIRE_LEAN=1 bash scripts/check_formal.sh` checks all 22 formal models and diffs every `#eval` table; `cargo test -p selfware-mobile --lib experiment_lab` verifies 100% of conformance rows against the pure-Rust engine.
