# Remote Model Feasibility & Energy Benchmark Report (Milestone M4)

This document summarizes empirical on-device feasibility, memory headroom, prefill/decode throughput, battery/thermal telemetry, and zero-egress privacy verification across five GGUF model tiers on **12 test targets** (9 physical smartphones/tablets, 1 Android emulator, 1 iOS Simulator, and 1 macOS Apple Silicon host).

All raw device measurements are archived in `benchmarks/mobile/model_benchmarks/*.json` and aggregated in `benchmarks/mobile/model_benchmarks/summary.json`, produced by `scripts/bench_mobile_models.py`.

---

## 1. Evaluated Model Catalog

| Catalog ID | Architecture / Engine | GGUF Artifact | Exact Size | KV Precision | Typical Preflight Budget (`~MiB`) |
|---|---|---|---:|---|---:|
| `functiongemma-270m-it` | `native_gemma3` (FunctionGemma 270M IT) | `functiongemma-270m-it-UD-Q6_K_XL.gguf` | `286,162,144` B (`272.9 MiB`) | `Q8_0` (Android) / `F16` (Apple Metal) | `755 MiB` |
| `lfm3-1.7b-gsq-1gb` | `native_lfm3` (`IQ4_XS_RCO`) | `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` | `999,984,736` B (`953.7 MiB`) | `RotatedQ4_0` | `1,250–1,510 MiB` |
| `lfm3-1.7b-gsq-slq` | `native_lfm3` (`Q6_K_SLQ`) | `LFM3-1.7B-GSQ-Q6_K_SLQ.gguf` | `1,587,721,664` B (`1.48 GiB`) | `RotatedQ4_0` | `1,820–2,070 MiB` |
| `ternary-bonsai-2.5-27b-ptq1` | `native_bonsai` (`qwen35`, `PTQ1_0`) | `Ternary-Bonsai-2.5-27B-PTQ1_0.gguf` | `5,993,834,848` B (`5.58 GiB`) | `RotatedQ4_0` | `6,200–6,584 MiB` |
| `inkling-2-mini-gsq-rco-q2k-xl` | `native_inkling2` (`inkling2_loop` + `moe_residency`) | `Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf` | `9,792,516,224` B (`9.12 GiB`) | `RotatedQ4_0` | `10,000 MiB` |

> **Zero-fabrication rule**: Whenever preflight refuses a model (`oom_preflight_refused`) or runtime execution is gated (`unsupported`), `prefill_tps` and `decode_tps` are strictly `null`. Measured throughput is reported only for genuinely downloaded, SHA-256-verified, locally executed GGUF inferences.

---

## 2. Device Fleet & Measured Throughput / Memory Matrix

### 2.1 Physical Android Devices (Local ADB & BrowserStack Espresso v2)

| Device (SoC, OS, Total RAM) | Model | Status | Backend | Prefill `tok/s` | Decode `tok/s` | Peak RSS (`MiB`) | Avail / Req (`MiB`) | `UID TX Delta` |
|---|---|---|---:|---:|---:|---:|---:|---:|
| **Solana Seeker** (`MT6878`, Android 16, `7,494 MiB`) | `functiongemma-270m-it` | `measured` | `vulkan-gpu` | `10.99` | `3.25` | `941` | `4,135 / 755` | `0 B` |
| Solana Seeker | `lfm3-1.7b-gsq-1gb` | `measured` | `vulkan-gpu` | `1.31` | `1.22` | `2,305` | `4,165 / 1,510` | `0 B` |
| Solana Seeker | `lfm3-1.7b-gsq-slq` | `measured` | `vulkan-gpu` | `1.01` | `0.71` | `3,415` | `4,186 / 2,070` | `0 B` |
| Solana Seeker | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `3,415` | `4,188 / 6,200` | `—` |
| Solana Seeker | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `3,415` | `4,201 / 10,000` | `—` |
| **Google Pixel 11 Pro** (`Tensor G6`, Android 17, `11,647 MiB`) | `functiongemma-270m-it` | `measured` | `vulkan-gpu` | `53.51` | `13.68` | `692` | `6,248 / 755` | `0 B` |
| Google Pixel 11 Pro | `lfm3-1.7b-gsq-1gb` | `measured` | `vulkan-gpu` | `5.55` | `4.44` | `1,426` | `5,970 / 1,510` | `0 B` |
| Google Pixel 11 Pro | `lfm3-1.7b-gsq-slq` | `measured` | `vulkan-gpu` | `3.88` | `2.24` | `1,988` | `6,101 / 2,070` | `0 B` |
| Google Pixel 11 Pro | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `1,426` | `5,888 / 6,200` | `—` |
| Google Pixel 11 Pro | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `1,426` | `5,890 / 10,000` | `—` |
| **Samsung Galaxy S25** (`SM8750`, Android 15, `11,118 MiB`) | `functiongemma-270m-it` | `measured` | `vulkan-gpu` | `256.98` | `45.71` | `939` | `5,620 / 755` | `0 B` |
| Samsung Galaxy S25 | `lfm3-1.7b-gsq-1gb` | `measured` | `vulkan-gpu` | `23.60` | `17.43` | `2,310` | `5,657 / 1,510` | `0 B` |
| Samsung Galaxy S25 | `lfm3-1.7b-gsq-slq` | `measured` | `vulkan-gpu` | `10.37` | `17.46` | `3,416` | `5,637 / 2,070` | `0 B` |
| Samsung Galaxy S25 | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `2,310` | `5,632 / 6,200` | `—` |
| Samsung Galaxy S25 | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `2,310` | `5,632 / 10,000` | `—` |
| **Samsung Galaxy S26** (`SM8850`, Android 16, `11,122 MiB`) | `functiongemma-270m-it` | `measured` | `cpu-simd` | `399.63` | `86.70` | `678` | `4,718 / 755` | `0 B` |
| Samsung Galaxy S26 | `lfm3-1.7b-gsq-1gb` | `measured` | `cpu-simd` | `126.27` | `28.48` | `1,380` | `4,763 / 1,510` | `0 B` |
| Samsung Galaxy S26 | `lfm3-1.7b-gsq-slq` | `measured` | `cpu-simd` | `48.05` | `23.32` | `1,949` | `5,590 / 2,070` | `0 B` |
| Samsung Galaxy S26 | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `1,380` | `4,756 / 6,200` | `—` |
| Samsung Galaxy S26 | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `1,380` | `4,756 / 10,000` | `—` |
| **Samsung Galaxy Tab S12 Plus** (`MT6993`, Android 17, `11,226 MiB`) | `functiongemma-270m-it` | `measured` | `cpu-simd` | `114.44` | `65.03` | `688` | `6,575 / 755` | `0 B` |
| Samsung Galaxy Tab S12 Plus | `lfm3-1.7b-gsq-1gb` | `measured` | `cpu-simd` | `69.98` | `20.15` | `1,393` | `6,633 / 1,510` | `0 B` |
| Samsung Galaxy Tab S12 Plus | `lfm3-1.7b-gsq-slq` | `measured` | `vulkan-gpu` | `14.93` | `4.16` | `3,452` | `6,623 / 2,070` | `0 B` |
| **Samsung Galaxy Tab S12 Plus** | **`ternary-bonsai-2.5-27b-ptq1`** | **`measured`** | **`cpu-simd`** | **`1.07`** | **`0.60`** | **`5,991`** | **`6,780 / 6,584`** | **`0 B`** |
| Samsung Galaxy Tab S12 Plus | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `5,991` | `7,681 / 10,000` | `—` |

### 2.2 Physical iPhones (BrowserStack XCUITest v2, `apple-metal`)

| Device (`Identifier`, OS, Total RAM) | Model | Status | Backend | Prefill `tok/s` | Decode `tok/s` | Peak RSS (`MiB`) | Jetsam Avail / Req (`MiB`) | `Cloud Egress` |
|---|---|---|---:|---:|---:|---:|---:|---:|
| **iPhone 13** (`iPhone14,5`, iOS 18.0/18.0.1, `3,665 MiB`) | `functiongemma-270m-it` | `measured` | `apple-metal` | `105.20` | `79.86` | `163` | `2,063 / 755` | `0 B` |
| iPhone 13 | `lfm3-1.7b-gsq-1gb` | `measured` | `apple-metal` | `8.65` | `17.24` | `167` | `2,058 / 1,510` | `0 B` |
| iPhone 13 | `lfm3-1.7b-gsq-slq` | `oom_preflight_refused` | `—` | `null` | `null` | `105` | `2,064 / 2,070` | `0 B` |
| iPhone 13 | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `167` | `2,055 / 6,200` | `0 B` |
| iPhone 13 | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `167` | `2,055 / 10,000` | `0 B` |
| **iPhone 14** (`iPhone14,7`, iOS 18.3.1/18.1, `5,713 MiB`) | `functiongemma-270m-it` | `measured` | `apple-metal` | `158.01` | `81.64` | `162` | `3,037 / 755` | `0 B` |
| iPhone 14 | `lfm3-1.7b-gsq-1gb` | `measured` | `apple-metal` | `29.61` | `20.43` | `175` | `3,037 / 1,510` | `0 B` |
| iPhone 14 | `lfm3-1.7b-gsq-slq` | `measured` | `apple-metal` | `7.49` | `16.58` | `163` | `3,039 / 2,070` | `0 B` |
| iPhone 14 | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `175` | `3,030 / 6,200` | `0 B` |
| iPhone 14 | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `175` | `3,030 / 10,000` | `0 B` |
| **iPhone 16 Pro** (`iPhone17,1`, iOS 18.0/18.6, `7,669 / 7,654 MiB`) | `functiongemma-270m-it` | `measured` | `apple-metal` | `258.67` | `149.58` | `161` | `3,283 / 755` | `0 B` |
| iPhone 16 Pro | `lfm3-1.7b-gsq-1gb` | `measured` | `apple-metal` | `48.61` | `39.40` | `175` | `3,280 / 1,510` | `0 B` |
| iPhone 16 Pro | `lfm3-1.7b-gsq-slq` | `measured` | `apple-metal` | `34.00` | `28.41` | `177` | `3,306 / 2,070` | `0 B` |
| iPhone 16 Pro | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `175` | `3,277 / 6,200` | `0 B` |
| iPhone 16 Pro | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `175` | `3,277 / 10,000` | `0 B` |
| **iPhone 17 Pro** (`iPhone18,1`, iOS 26.0/26.6.1, `11,721 MiB`) | `functiongemma-270m-it` | `measured` | `apple-metal` | `403.35` | `193.75` | `182` | `3,310 / 755` | `0 B` |
| iPhone 17 Pro | `lfm3-1.7b-gsq-1gb` | `measured` | `apple-metal` | `76.79` | `54.28` | `217` | `3,275 / 1,510` | `0 B` |
| iPhone 17 Pro | `lfm3-1.7b-gsq-slq` | `measured` | `apple-metal` | `51.65` | `35.67` | `200` | `3,318 / 2,070` | `0 B` |
| iPhone 17 Pro | `ternary-bonsai-2.5-27b-ptq1` | `oom_preflight_refused` | `—` | `null` | `null` | `217` | `3,235 / 6,200` | `0 B` |
| iPhone 17 Pro | `inkling-2-mini-gsq-rco-q2k-xl` | `oom_preflight_refused` | `—` | `null` | `null` | `217` | `3,235 / 10,000` | `0 B` |

*(Note: Pass 2 `--merge` runs on BrowserStack iOS were scheduled on the same device model tier with slightly newer minor iOS builds: `iPhone 13` 18.0.1, `iPhone 14` 18.1, `iPhone 16 Pro` 18.6, `iPhone 17 Pro` 26.6.1.)*

### 2.3 Local Emulator, iOS Simulator & macOS Host Targets

| Target | Measured Result | Jetsam / Preflight Behavior | Cloud Egress |
|---|---|---|---:|
| **`emulator-5554`** (`sdk_gphone64_arm64`, `ranchu`, Android 14, `2,478 MiB`) | `functiongemma-270m-it` `measured` (`cpu-simd`, `10.53` prefill / `6.37` decode `tok/s`, `580 MiB` RSS) | `lfm3-1.7b-gsq-1gb` (`1,250 > 1,094 MiB`), `lfm3-1.7b-gsq-slq` (`1,820 > 1,113 MiB`), `ternary-bonsai` (`6,200 > 1,113 MiB`), and `inkling-2-mini` (`10,000 > 1,113 MiB`) all cleanly `oom_preflight_refused` | `0 B` |
| **`iPhone 17 Pro` Simulator** (`3022F57B-1D74-4F1D-9C58-29E193CEDBFC`) | `xcodebuild test` passed (`23/23` suite tests) | **`jetsam_feasibility_status: "unsupported"`** — `ApplePeripheralBridge.swift` omits `jetsam_available_ram_mb` on `ios_simulator` (`jetsam_gate_eligible = false`), and Rust strictly refuses Jetsam extrapolation on `platform == "ios_simulator"` | `0 B` |
| **macOS Host Metal** (`arm64`) | `cargo test --release --test model_energy_benchmark` (`6/6` passed) + SwiftPM `swift test` (`73/73` passed) | Host-class unified memory + `ApplePeripheralBridge` (`platform: "macos"`) verified; no artificial mobile Jetsam cap | `0 B` |

---

## 3. Key Empirical Findings

### 3.1 Physical RAM vs. OS Headroom (`MemAvailable` & iOS Jetsam)

1. **Why 11–12 GiB phones still refuse a 5.58 GiB (`~6.2–6.58 GiB` budget) 27B model**:
   - On Android, Linux `/proc/meminfo` `MemAvailable` dictates safe non-LMKD allocation. On `Google Pixel 11 Pro` (`11,647 MiB` total -> `5,888 MiB` available), `Samsung Galaxy S25` (`11,118 MiB` -> `5,632 MiB`), and `Samsung Galaxy S26` (`11,122 MiB` -> `4,756 MiB`), system services and background buffers hold ~`5–6.3 GiB`, leaving `< 6,200 MiB` free. Pre-download preflight therefore rejects `Ternary-Bonsai-2.5-27B` cleanly before any `5.58 GiB` download or LMKD kill.
   - **Samsung Galaxy Tab S12 Plus (`11,226 MiB` total -> `6,780 MiB` available)** crossed the exact threshold (`6,584 MiB <= 6,780 MiB`): it downloaded, mmap-loaded, and ran `Ternary-Bonsai-2.5-27B-PTQ1_0` at **`1.07` prefill / `0.60` decode `tok/s`** with **`5,991 MiB` peak RSS**.
2. **Stock iOS Jetsam caps foreground memory near ~3.3 GiB even on 12 GiB iPhones**:
   - Real `os_proc_available_memory()` probes across BrowserStack iPhones revealed:
     - `iPhone 13` (`3,665 MiB` total): `2,055–2,073 MiB`
     - `iPhone 14` (`5,713 MiB` total): `3,030–3,047 MiB`
     - `iPhone 16 Pro` (`7,669 MiB` total): `3,277–3,306 MiB`
     - `iPhone 17 Pro` (`11,721 MiB` total): `3,235–3,321 MiB`
   - Consequently, `iPhone 13` sits right on the `LFM3-1.7B-Q6_K_SLQ` boundary (`2,070 MiB` required vs `2,064 MiB` Jetsam headroom -> safely `oom_preflight_refused` by `6 MiB`), while `iPhone 14`, `16 Pro`, and `17 Pro` all run `SLQ` cleanly (`7.49 / 34.00 / 51.65` prefill and `16.58 / 28.41 / 35.67` decode `tok/s`).
   - Neither `Ternary-Bonsai-2.5-27B` (`6,200+ MiB`) nor `Inkling-2-Mini` (`10,000+ MiB`) can fit inside stock un-entitled iOS Jetsam limits without Apple's `com.apple.developer.kernel.increased-memory-limit` entitlement and/or disk-streamed `moe_residency` expert paging.
3. **Why `Inkling-2-Mini-GSQ-RCO-Q2_K_XL` (`9.12 GiB`) requires `>= 16 GiB` class devices**:
   - Every phone/tablet (`3.6–11.7 GiB` RAM, `2.0–7.68 GiB` available) rejected `Inkling-2-Mini` at preflight (`10,000 MiB` resident budget). In the current `selfware-mobile` catalog, `Inkling-2-Mini` targets `16 GiB+` unified-memory desktop/tablet hosts (macOS Metal, upcoming 16 GiB mobile devices) or future disk-backed `MoeResidencyPlanner` streaming.

### 3.2 Compute Backend Behavior (`apple-metal` vs `vulkan-gpu` vs `cpu-simd`)

- **Apple Metal (`bs_ios_*`)**: Scales monotonically across Apple Silicon generations on `LFM3-1.7B-1GB` (`8.65 -> 29.61 -> 48.61 -> 76.79` prefill `tok/s`; `17.24 -> 20.43 -> 39.40 -> 54.28` decode `tok/s`) and `FunctionGemma-270M` (`79.86 -> 193.75` decode `tok/s` on iPhone 13 -> iPhone 17 Pro).
- **Android GPU vs CPU-SIMD**:
  - `Samsung Galaxy S25` (`SM8750` Adreno Vulkan) achieved `256.98` prefill / `45.71` decode `tok/s` on 270M and `23.60 / 17.43` on LFM3-1GB.
  - `Samsung Galaxy S26` (`SM8850`) selected `cpu-simd` across all three runs and reached the highest Android throughput observed (`399.63` prefill / `86.70` decode `tok/s` on 270M; `126.27 / 28.48` on LFM3-1GB; `48.05 / 23.32` on SLQ), indicating high-bandwidth Oryon P-core NEON/SIMD paths outpacing the mobile Vulkan fallback on small-to-medium models.
  - `Samsung Galaxy Tab S12 Plus` (`MT6993`) routed 270M (`114.44 / 65.03`), 1GB (`69.98 / 20.15`), and Bonsai-27B (`1.07 / 0.60`) to `cpu-simd`, while `SLQ` selected `vulkan-gpu` (`14.93 / 4.16`).
  - `Google Pixel 11 Pro` (`Tensor G6`) and `Solana Seeker` (`MT6878`) ran `vulkan-gpu` (`Pixel 11 Pro`: `53.51 / 13.68` on 270M, `5.55 / 4.44` on 1GB; `Seeker`: `10.99 / 3.25` on 270M, `1.31 / 1.22` on 1GB, `1.01 / 0.71` on SLQ).

---

## 4. Energy, Current Draw & Thermal Telemetry (With Charger Caveats)

All telemetry captures explicitly record `is_charging` and `charging_source` because USB/AC-tethered measurements reflect net charger + load current rather than isolated battery discharge.

### 4.1 Discharging (`is_charging = false`) Real-Battery Android Observations

- **Samsung Galaxy S26 (`cpu-simd`, `is_charging: false`, `74%`, `4.06–4.15 V`)**:
  - `functiongemma-270m-it`: instantaneous battery draw moved from `+7.81 mA` pre to **`-1,183.59 mA` (`-1.18 A`)** post (`20.1°C`).
  - `lfm3-1.7b-gsq-1gb`: instantaneous draw spiked from `-2.34 mA` pre to **`-3,850.00 mA` (`-3.85 A`)** post; average draw deepened from `-392.19 mA` to `-604.69 mA` (`20.8°C`).
  - `lfm3-1.7b-gsq-slq`: instantaneous draw reached **`-4,061.72 mA` (`-4.06 A`)** post (`current_avg_ua`: `+1.56 mA -> -494.53 mA`), temperature `21.5°C`.
- **Samsung Galaxy S25 (`vulkan-gpu`, `is_charging: false`, `89%`, `4.23–4.24 V`)**:
  - `functiongemma-270m-it`: `current_now_ua` `5.47 mA -> -252.34 mA` (`21.5°C`).
  - `lfm3-1.7b-gsq-1gb`: `current_now_ua` `0 mA -> -779.69 mA`, `current_avg_ua` `1.56 mA -> -156.25 mA` (`22.6°C`).
  - `lfm3-1.7b-gsq-slq`: battery dropped `89% -> 88%`, `charge_counter_uah` dropped `3,640,100 -> 3,636,010 uAh` (`-4,090 uAh` net), and charging resumed mid-run (`is_charging: false -> true`, `voltage_mv: 4,232 -> 4,117 mV`, `battery_temp_c: 25.0 -> 24.5°C`).
- **Google Pixel 11 Pro (`vulkan-gpu`, `is_charging: false` for 1GB & SLQ, `80%`, `4.26 V`)**:
  - `lfm3-1.7b-gsq-slq`: instantaneous draw moved from `+4.69 mA` to `-229.69 mA` (`current_avg_ua`: `-6.25 mA -> -19.53 mA`, `20.1°C`).

### 4.2 USB/AC-Tethered (`is_charging = true`) Observations

- **Samsung Galaxy Tab S12 Plus (`is_charging: true`, `usb`)**: Even with USB power connected (`4.29–4.37 V`), peak compute draw exceeded charger input:
  - `lfm3-1.7b-gsq-1gb`: `current_now_ua` swung from `+502 mA` to **`-4,167 mA`** (`current_avg_ua`: `+437 mA -> -2,755 mA`), `battery_temp_c` `20.1 -> 20.4°C`.
  - **`ternary-bonsai-2.5-27b-ptq1` (`5,991 MiB` RSS)**: `current_now_ua` swung from `+372 mA` to `-452 mA` (`current_avg_ua`: `+282 mA -> -1,107 mA`), and `charge_counter_uah` **decreased by `10,090 uAh`** (`9,363,520 -> 9,353,430 uAh`) while plugged into USB (`battery_percent: 92%`).
- **Solana Seeker (`SM02G4061995835`, `is_charging: true`, `usb`)**:
  - Net positive USB charge remained (`+225.8 mA` to `+259.2 mA` post; `charge_counter_uah` rose `1,296,240 -> 1,325,700 uAh`, `44% -> 45%`, `battery_temp_c` `32 -> 31°C`).
  - ADB `dumpsys thermalservice` showed SoC HAL CPU/GPU/NPU thermal sensors at `52.002°C` (`mStatus=0`, nominal) on the USB-tethered device.
- **BrowserStack Physical iPhones (`is_charging: true`)**:
  - As documented in `ApplePeripheralBridge.swift` (`telemetry_limits_note`), stock iOS reserves `current_now_ua`, `charge_counter_uah`, `energy_counter_nwh`, and `battery_temp_c` to private kernel entitlements. Public `ProcessInfo.thermalState` remained `"nominal"` and `isLowPowerModeEnabled` remained `false` across all 4 iPhones (`battery_percent`: `100%` on iPhone 13/14, `80%` on iPhone 16 Pro/17 Pro).

---

## 5. Sovereign Privacy & Hardware Keystore Observations

- **Zero Cloud Inference Egress**: Every test target reported `cloud_egress_bytes = 0` under `PrivacyMode.sovereignDeviceOnly`. Every measured Android inference reported `os_uid_tx_delta_bytes = 0` (`TrafficStats.getUidTxBytes(Process.myUid())` post minus pre during model prefill + decode). GGUF weights are downloaded only during explicit model provisioning, SHA-256 verified before load, and cleaned up after benchmark runs.
- **Solana Seeker Hardware Keystore Note**: Live testing on `SM02G4061995835` (Android 16) recorded `StrongBoxKeystoreManager` throwing `InvalidKeyException: Keystore operation failed` (`KeyMint Error::Km(r#UNIMPLEMENTED)` on `upgrade_keyblob_if_required_with`) during benchmark initialization. The benchmark runner transparently logged `ephemeral_bench_key` fallback while keeping production vault hardening strict.

---

## 6. Deployment & `selfware.design` Recommendations

| Device Tier | Recommended Default Models | Optional High-Quality Tier | Gated Out (Preflight `oom_preflight_refused`) |
|---|---|---|---|
| **Entry Android / 4 GiB iPhone** (`iPhone 13`, `<= 4–6 GiB` devices) | `functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb` | `—` | `lfm3-1.7b-gsq-slq` (`iPhone 13` `2,064 < 2,070 MiB`), `ternary-bonsai-2.5-27b`, `inkling-2-mini` |
| **Mid / Flagship Phones** (`Solana Seeker`, `iPhone 14/16 Pro/17 Pro`, `Pixel 11 Pro`, `Galaxy S25/S26`) | `functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb` | `lfm3-1.7b-gsq-slq` (`>= 2.1 GiB` free RAM / Jetsam) | `ternary-bonsai-2.5-27b` (`< 6.2 GiB` free or iOS Jetsam ~`3.3 GiB`), `inkling-2-mini` |
| **12 GiB High-Headroom Tablets** (`Galaxy Tab S12 Plus`, `MemAvailable >= 6.6 GiB`) | `functiongemma-270m-it`, `lfm3-1.7b-gsq-1gb`, `lfm3-1.7b-gsq-slq` | `ternary-bonsai-2.5-27b-ptq1` (slow `0.60 tok/s`, high battery draw) | `inkling-2-mini-gsq-rco-q2k-xl` (`10,000 MiB` budget) |
| **16 GiB+ Unified RAM Hosts / Future Paged MoE** (`macOS Apple Silicon`) | All catalog models (`270M` .. `Bonsai-27B`) | `inkling-2-mini-gsq-rco-q2k-xl` (`9.12 GiB`) | `—` (desktop/host Metal; iOS Simulator gated `unsupported` for mobile Jetsam) |

**Next Engineering Steps to Unlock 27B / Looped-MoE on Mobile**:
1. Enable Apple's `com.apple.developer.kernel.increased-memory-limit` entitlement in signed App Store / TestFlight builds and measure post-entitlement `os_proc_available_memory()` on 8 GiB+ iPhones (`iPhone 16 Pro`, `iPhone 17 Pro`).
2. Wire disk-backed `MoeResidencyPlanner` (`crates/selfware-mobile/src/engine/moe_residency.rs`) expert streaming / LRU page eviction for `Inkling-2-Mini` so only hot experts reside in RSS rather than the full `9.12 GiB` file footprint.
3. Prefer `cpu-simd` routing on high-bandwidth mobile P-core SoCs (`SM8850`, `MT6993`) for sub-2B models where CPU SIMD outperforms mobile Vulkan dispatch overhead, while monitoring thermal/current draw under sustained battery operation.
