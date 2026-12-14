# Studio #9: Sovereign Hardware Experiment Lab — Live Pure-Python DSP Playground

**Status:** Verified Live DSP Reference Playground (`release/v0.9.15-mobile` · Studio #9)  
**Executable:** `scripts/run_hardware_dsp_playground.py` (100% Python 3.9+ stdlib-only — zero `numpy`, `matplotlib`, or `PIL`)  
**Unit Test Suite:** `scripts/tests/test_hardware_dsp_playground.py` (18 hermetic tests, including bare `python3 -m venv --without-pip` verification)  
**Formal Verification Alignment:** Core Lean 4 Model #11 (`formal/HardwareExperimentSandboxBounds.lean`, `RF1` + `EXP1`–`EXP4` / `EXP1–EXP5` safety posture) · Companion Architecture: `docs/mobile/SOVEREIGN_HARDWARE_AND_AI_EXPERIMENT_LAB.md`

---

## 1. Overview & Design Principles

The **Hardware DSP Live Playground** provides a zero-dependency, deterministic reference harness for **Studio #9 (Hardware Experiment Lab)** that runs identically on developer machines, hermetic CI runners (`python3 -m venv --without-pip`), and mobile replay test benches without requiring physical USB dongles or third-party numerical/plotting libraries.

Every DSP kernel, PNG rasterizer, CRC-32 validator, and perceptual OKLCH theme solver is implemented strictly in Python 3.9+ standard library (`math`, `cmath`, `struct`, `zlib`, `hashlib`, `json`):

```mermaid
flowchart LR
    subgraph INPUTS["EXP4 Unified Sources (Live | Recorded | Synthetic)"]
        S1["16 kHz PCM16 Buffer\n(HVAC 60 Hz vs Bearing 180 Hz)"]
        S2["100 Hz 3-Axis IMU\n(Balanced vs 12.5 Hz + Impact)"]
        S3["Complex Baseband IQ\n(NOAA 162.550 MHz + ADS-B 1090 MHz)"]
        S4["Any Valid PNG Frame\n(Wave 7 Screenshot / Color Card)"]
    end

    subgraph AIRLOCK["Lean 4 Model #11 Safety Airlocks"]
        RF1["RF1 / EXP1 RX-Only Lock\n24.0-1766.0 MHz · tx_power_dbm=None"]
        EXP1["EXP1 Zero Cloud Egress\n0 B Cloud · RFC-1918 mTLS Only"]
        EXP2["EXP2 Taint Quarantine\n<UNTRUSTED_SENSOR_PAYLOAD>"]
        EXP3["EXP3 Guardrail\n4-Bit KV · Thermal<3 · Bat>=20%"]
        EXP45["EXP4 Replay Parity +\nEXP5 L3_BURNABLE 0 B Burn"]
    end

    subgraph ENGINES["4 Pure-Python DSP & Optical Engines"]
        E1["Engine 1: Radix-2 Cooley-Tukey FFT\nAcoustic Anomaly Detector"]
        E2["Engine 2: 3-Axis IMU Vibration\n& Harmonic Analyzer"]
        E3["Engine 3: Passive RX-Only RTL-SDR\nIQ Waterfall Sandbox"]
        E4["Engine 4: Optical Colorimeter\n& OKLCH Palette Thief (16 x 6)"]
    end

    subgraph OUTPUTS["CRC-32 Checked Artifacts (0 B Egress)"]
        OUT1["audio_fft_spectrum.png"]
        OUT2["imu_vibration_plot.png"]
        OUT3["rf_rx_waterfall.png"]
        OUT4["summary.json + report.md"]
    end

    S1 --> EXP2 --> E1 --> OUT1
    S2 --> EXP45 --> E2 --> OUT2
    S3 --> RF1 --> EXP1 --> E3 --> OUT3
    S4 --> EXP2 --> E4 --> OUT4
    E1 --> OUT4
    E2 --> OUT4
    E3 --> OUT4
```

---

## 2. Lean 4 Model #11 (`HardwareExperimentSandboxBounds.lean`) Enforcement Matrix

The playground enforces every safety boundary formalized in `formal/HardwareExperimentSandboxBounds.lean` (`RF1` + `EXP1`–`EXP4`, including `L3_BURNABLE` zero-persistence burn as `EXP5` in operational audits):

| Invariant | Formal Contract Enforced in `run_hardware_dsp_playground.py` | Fail-Closed Error / Verification Check |
| :--- | :--- | :--- |
| **`RF1` / `EXP1` RX-Only RF Lock** | Strictly passive RX-only (`tx_enabled == False`, `tx_power_dbm is None`) and hardware band lock `24.0 <= freq_mhz <= 1766.0` for `rtl_sdr_radio`. Non-finite frequencies (`NaN`, `±Inf`) are rejected immediately. | Raises `RfSandboxError` (`RF1_EXP1_TX_FORBIDDEN`, `RF1_EXP1_TX_POWER_FORBIDDEN`, `RF1_EXP1_OUT_OF_BAND`, `RF1_EXP1_NON_FINITE_FREQ`). 7 adversarial TX & out-of-band cases verified every run. |
| **`EXP1` Zero Cloud Egress** | `cloud_egress_bytes == 0` strictly. Zero network sockets opened. Optional `private_lan_bridge` requires strict RFC-1918 IPv4 (`10/8`, `172.16/12`, `192.168/16`) AND `mtls_verified == True`; `public_cloud_endpoint` is unconditionally rejected. | Raises `EgressSandboxError` (`EXP1_NONZERO_CLOUD_EGRESS`, `EXP1_NON_RFC1918_BRIDGE`, `EXP1_UNAUTHENTICATED_LAN_BRIDGE`, `EXP1_PUBLIC_CLOUD_FORBIDDEN`). |
| **`EXP2` Taint Quarantine** | External RF, microphone audio, and optical camera payloads are marked `tainted = True` and wrapped inside `<UNTRUSTED_SENSOR_PAYLOAD modality="...">...</UNTRUSTED_SENSOR_PAYLOAD>` with case-insensitive closing-tag smuggling neutralized (`[/UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]`). Privileged sinks require `quarantine_wrapped && human_gate_approved`. | `quarantine_sensor_payload()` + `validate_exp2_payload_flow()`. |
| **`EXP3` On-Device Guardrail** | Enforces Lean `DH2` strict 4-bit KV cache (`gsq_q4_0` or `rotated_q4_0`; blocks `q8_0`/`f16`/`f32`) plus thermal (`< 3`), unplugged battery (`>= 20%` or charging), and RAM headroom (`>= tier_min_ram_mb`). | `evaluate_exp3_guardrail()` returning typed pause/block/proceed states. |
| **`EXP4` Replay Parity** | Implements `resolve_source_mode()` (`Live -> Recorded -> Synthetic` totality when `hardware_attached == False`) and verifies bit-exact SHA-256 + DSP metric identity between `Recorded` fixture round-trip and `Synthetic` signal generation. | `exp4_deterministic_replay_parity` check in `--verify-all`. |
| **`EXP4`/`EXP5` `L3_BURNABLE`** | Health/biometric sensor sessions default to `L3_BURNABLE` (`FLAG_SECURE`, biometric lock, `disk_persistence_allowed == False`). `BurnableSession.burn()` overwrites RAM sample slots with `0.0` and leaves `persisted_disk_bytes == 0`. | `exp5_l3_burnable_zero_persistence` check in `--verify-all`. |

---

## 3. The Four Pure-Python DSP & Optical Engines

### Engine 1: Radix-2 Cooley-Tukey FFT Acoustic Anomaly Detector (`audio_fft_spectrum.png`)
- **Algorithm:** Iterative in-place `O(N log N)` Radix-2 Cooley-Tukey FFT (`radix2_fft`) with bit-reversal permutation, periodic Hann window (`CG = 0.5`), coherent-gain single-sided dBFS scaling, and parabolic sub-bin peak interpolation (`parabolic_peak_hz`).
- **Signal Scenarios (`16,000 Hz`, signed 16-bit PCM16, `N = 8192`, `1.953125 Hz/bin`):**
  - **Healthy HVAC (`healthy_hvac_60hz`):** 60 Hz fundamental + minor 120/180 Hz harmonics + deterministic SplitMix64 Gaussian floor -> detects peak within 1 bin of `60.0 Hz` (`60.55 Hz`, interpolated `~60.0 Hz`), high SNR (`~34.8 dB`), low THD (`~5.0%`), verdict `NORMAL_HVAC_BASELINE`.
  - **Faulty Bearing Whine (`faulty_bearing_180hz`):** Residual 60 Hz motor hum + dominant 180 Hz bearing inner-race whine + strong 2x–5x harmonics (`360`, `540`, `720`, `900 Hz`) + elevated rattle floor -> detects peak within 1 bin of `180.0 Hz` (`179.69 Hz`, interpolated `~180.0 Hz`), high THD (`~58.2%`), verdict `ANOMALY_BEARING_WHINE_FAULT`.
- **Plot (`1240×760` dark-mode PNG):** Dual-panel time-domain 50 ms PCM16 overlay + `0–1200 Hz` FFT magnitude spectrum with labeled bearing harmonics and KPI telemetry strip.

### Engine 2: 3-Axis IMU Accelerometer Vibration & Harmonic Analyzer (`imu_vibration_plot.png`)
- **Algorithm:** Computes 3-axis vector magnitude `|a(t)| = sqrt(ax² + ay² + az²)`, gravity-removed dynamic acceleration `a_dyn(t) = |a(t)| - mean(|a|)`, dynamic & total RMS g-force, transient impact peak detection, and Radix-2 FFT harmonic analysis.
- **Signal Scenarios (`100 Hz`, `N = 512`, `0.1953125 Hz/bin` -> `12.50 Hz` falls on exact bin 64):**
  - **Balanced Washing Machine (`balanced_washing_machine`):** `+1.0 g` gravity + quiet 2.5 Hz ripple -> dynamic RMS `~0.016 g`, verdict `BALANCED_NOMINAL`.
  - **Imbalanced Drum / Wheel Hop + Impact (`imbalanced_drum_12_5hz_impact`):** `12.50 Hz` fundamental + `25.00 Hz` (2x) + `37.50 Hz` (3x) harmonics plus a sharp transient impact spike at `t = 2.60 s` (`peak |a| ≈ 3.38 g`) -> verdict `IMBALANCE_AND_IMPACT_FAULT`.
- **Plot (`1240×820` dark-mode PNG):** Three stacked panels (3-axis `(ax, ay, az)` waveforms, gravity-removed magnitude comparison with `+1.80 g` shock threshold, and `0–50 Hz` harmonic FFT spectrum) plus telemetry cards.

### Engine 3: Strictly Passive RX-Only RTL-SDR IQ Waterfall Sandbox (`rf_rx_waterfall.png`)
- **Algorithm:** Complex baseband IQ `I(t) + j Q(t)` synthesis gated fail-closed by `validate_rf_rx_request()` and `validate_egress_policy()`. Computes `N = 256` Hann-windowed complex FFTs with `fftshift` across `72` time frames to form 2D dBFS waterfalls, mean & peak-hold PSDs, carrier-to-noise ratio (CNR dB), and burst-frame detectors.
- **Passive RX Captures:**
  - **NOAA Weather Radio (`162.550 MHz`, `fs = 256 kHz`):** Narrowband FM carrier at `+15 kHz` baseband offset (`1050 Hz` SAME alert + voice-band FM deviation `±5 kHz`) plus adjacent `-45 kHz` NOAA beacon.
  - **ADS-B Mode-S (`1090.000 MHz`, `fs = 2.0 MHz`):** 6 deterministic 120 µs Mode-S DF17 transponder bursts (8 µs 4-pulse preamble + 112-bit Manchester PPM payload) cleanly resolved in both the waterfall burst bands and peak-hold PSD.
- **Adversarial Rejection Proof:** Proves fail-closed `RfSandboxError` rejection on all 7 attack vectors (`tx_enabled=True`, `tx_power_dbm=1.0`, `tx_power_dbm=0.0`, `10.0 MHz`, `23.9 MHz`, `1766.1 MHz`, `2400.0 MHz`).
- **Plot (`1280×820` dark-mode PNG):** Dual side-by-side Inferno-colormap waterfalls + Peak-Hold/Mean PSD traces + dBFS colorbar + bottom Lean 4 Model #11 security proof banner.

### Engine 4: Optical Colorimeter & OKLCH Palette Thief (16 `PalettePreset`s × 6 `SurfaceMaterial`s)
- **Pure-Python Validating PNG Decoder (`decode_png_rgb_sampled`):** Verifies every chunk's IEEE CRC-32, reconstructs all 5 PNG scanline filter types (`0` None, `1` Sub, `2` Up, `3` Average, `4` Paeth), and supports color types `0` (Grayscale), `2` (RGB), `3` (Indexed `PLTE`), `4` (Grayscale+Alpha), and `6` (RGBA).
- **Color Science & 1-Tap Theme Recommendation (1:1 with `crates/selfware-mobile/src/app_archetype_catalog.rs`):**
  - Runs deterministic Oklab K-means clustering (`k = 5`, zero randomness) to extract dominant RGB clusters, perceptual OKLCH `(L, C, H)`, and WCAG 2.1 relative luminance.
  - Scores all **16 canonical `PalettePreset`s** (`midnight_emerald`, `warm_paper`, `tactile_play`, `swiss_finance`, `calm_timeline`, `brutalist_ink`, `oled_focus`, `solar_amber`, `high_legibility`, `material_you_seed`, `nordic_frost`, `matcha_studio`, `terracotta_clay`, `dieter_industrial`, `cyber_acid`, `eink_monochrome`) and selects an orthogonal **`SurfaceMaterial`** from all **6 canonical materials** (`matte_flat`, `frosted_glass`, `hairline_grid`, `tactile_hardware`, `paper_grain`, `eink_flat`).
  - Runs hue-preserving chroma-gamut-mapped OKLCH contrast solving (`solve_oklch_for_contrast`) to guarantee WCAG 2.1 **AA (`>= 4.5:1` body, `>= 3.0:1` accent)** or **AAA (`>= 7.0:1`)** 1-tap theme tokens.

---

## 4. Usage & Verification Commands

### Run Full Verification & Generate All Plots

```bash
python3 scripts/run_hardware_dsp_playground.py \
  --verify-all \
  --out-dir ./hardware_dsp_playground_out
```

Optional real PNG inspection (e.g. a Wave 7 mobile screenshot):

```bash
python3 scripts/run_hardware_dsp_playground.py \
  --verify-all \
  --out-dir ./hardware_dsp_playground_out \
  --colorimeter-png /path/to/screenshot.png
```

Emitted files in `--out-dir`:
- `summary.json` — Structured telemetry, SHA-256 digests, PNG CRC-32 proofs, adversarial RF rejection ledger, and 1-tap OKLCH theme recommendations.
- `report.md` — Concise Markdown scorecard summarizing all 4 engines and safety checks.
- `audio_fft_spectrum.png` — CRC-checked dark-mode acoustic waveform + Radix-2 FFT spectrum plot.
- `imu_vibration_plot.png` — CRC-checked 3-axis IMU vibration + harmonic FFT plot.
- `rf_rx_waterfall.png` — CRC-checked passive RX-only NOAA + ADS-B IQ waterfall + security proof plot.

### Run Hermetic Bare-Venv Verification (`--without-pip`)

```bash
python3 -m venv --without-pip /tmp/selfware-bare-venv
/tmp/selfware-bare-venv/bin/python -m unittest discover -s scripts/tests -p "test_hardware_dsp_playground.py" -v
/tmp/selfware-bare-venv/bin/python scripts/run_hardware_dsp_playground.py --verify-all --out-dir /tmp/selfware-bare-dsp-out
```
