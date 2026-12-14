# BrowserStack Real-Device Hardware & Cross-Silicon Benchmarks

> **Status:** `live_real_device_measured` (8/8 physical devices PASS, 8/8 verified `0 B` cloud egress)  
> **Captured (UTC):** `2026-12-14T12:36:50Z`  
> **Runner:** `scripts/run_browserstack_real_device_benchmarks.py` (100% Python 3.9+ stdlib only)  
> **Unit Tests:** `scripts/tests/test_browserstack_real_device_benchmarks.py` (bare `--without-pip` venv verified)

## 1. Overview & Architecture

Selfware Mobile ships a single native Rust core (`libselfware_mobile.so` on Android `arm64-v8a` with 16 KB ELF `PT_LOAD` alignment; static `SelfwareCoreBridge` on iOS/iPadOS `arm64`) that executes on-device quantized MatVec inference, GPU compute kernels (Metal, Vulkan SPIR-V, OpenCL), ARMv9 SME2/NEON SIMD parity, compressed KV-cache pages (`TurboQuantK3V2` / `RotatedQ4_0`), NIST FIPS 203/204 Post-Quantum Cryptography (`ML-KEM-768` + `ML-DSA-65`), and zero-trust peripheral HAL codecs with **strict `0 B` ambient cloud egress**.

`scripts/run_browserstack_real_device_benchmarks.py` automates live cross-silicon benchmarking on BrowserStack App Automate (`Espresso v2` + `XCUITest v2`) with the following invariants:

1. **Zero external dependencies:** 100% Python 3.9+ standard library (`urllib`, `json`, `struct`, `zlib`, `zipfile`, `subprocess`). The PNG leaderboard renderer encodes RGB24 PNG images directly via `zlib` + `struct` without Pillow or matplotlib.
2. **Dynamic live device catalog resolution:** Queries `GET /app-automate/devices.json` before launching any live session so every chosen physical device is currently provisioned, non-beta, and meets platform OS floors (`Android >= 10`, `iOS >= 17`).
3. **Strict concurrency ceiling (`batch_size <= 2`):** Rejects `--batch-size > 2` and executes 2-device batches sequentially to stay strictly within BrowserStack's 2-slot account limit.
4. **Credential hygiene:** Reads `BROWSERSTACK_USERNAME` and `BROWSERSTACK_ACCESS_KEY` purely in-memory from environment variables or `/Users/ivo/.gemini/config/mcp_config.json`, passes `curl` auth via `-K -` stdin (never argv), and scrubs all secrets/tokens before writing logs or JSON/Markdown artifacts.
5. **Honest status reporting (`AGENTS.md` Rule 3):** Separates `dry_run_plan_only` from `live_real_device_measured`, preserves truncated logcat recovery metadata, and fails `zero_egress_verified` on any non-zero byte reading.

## 2. Instrumented Suites Executed

| Platform | Framework | Pre-Built Artifact | Test Targets | Telemetry Harvested |
|---|---|---|---|---|
| Android (`arm64-v8a`) | Espresso v2 | `app-debug.apk` + `app-debug-androidTest.apk` | `RealDeviceToolExecutionE2ETest`, `HardwareProbeInstrumentedTest` | `selfware-device-probe-v2`, Vulkan 10-kernel SPIR-V, OpenCL 1024f, Q4_0 MatVec, 4-format CPU SIMD, 6-mode KV-cache, PQ FIPS 203/204, 10-metric Rust HAL `ops/sec` + JNI µs, `0 B` Rust ledger + kernel `TrafficStats` UID TX delta |
| iOS / iPadOS (`arm64`) | XCUITest v2 | `SelfwareSubstrate-ios-arm64.ipa` + `SelfwareSubstrateRealDeviceUITests-Runner.zip` | `RealDeviceToolExecutionUITests`, `DeviceLibraryAndEndpointProbeUITests` | `selfware-device-probe-v2`, Metal 1024f GPU compute, ARMv9 SME2 vs NEON, Q4_0 MatVec, 4-format CPU SIMD, 6-mode KV-cache, Jetsam memory headroom, PQ FIPS 203/204, `0 B` PrivacyLedger |

## 3. Live BrowserStack Build & Session Manifest (2026-12-14)

All 4 sequential 2-device batches completed cleanly with **8/8 devices passing** and **8/8 devices verified at `0 B` cloud egress**:

| Batch | Platform | BrowserStack Build ID | Status | Devices & Session IDs |
|---:|---|---|---|---|
| 1 | Android | `11b4a67252bd95650405d9073ba3f30cc5acf414` | `passed` | `Samsung Galaxy S25 Ultra-15.0` (`ba88778aa95c7d8195b9910db04c2eaab9a1f8e9`), `Google Pixel 10 Pro-16.0` (`ad207051f96ef4f1ca163c3e82c6502161f15145`) |
| 2 | Android | `c99d945dc2241501194b0511f76f587ead646d7f` | `passed` | `Motorola Moto G71 5G-11.0` (`bfd4c9e7ca656a8bd2737a30a1097f8948389172`), `Samsung Galaxy Tab S10 Plus-15.0` (`6347c2ef25f7e5bef244cbf0e0c2ac69149c4e04`) |
| 1 | iOS | `4c8c717af3628348ca36d5298e31f771b0a218d9` | `passed` | `iPhone 16 Pro Max-18` (`001b32a4b9885de690c19d46eae026d88c00085b`), `iPhone 16e-18` (`6cfde7d8f2e257886a37f4a0c29f379559e64da0`) |
| 2 | iOS | `b35ee1f9cf5b3ca648938b20fa6b54d6f6e28594` | `passed` | `iPhone 15-17` (`643ee2765aa755e4369fe38dd17f06a2a6c13964`), `iPad Air 13 2025-18` (`09c05595bca9bf0817693f3c93447dc0b849e9c6`) |


## 4. Measured Cross-Silicon Hardware & Compute Leaderboard

Ranked by live Rust `Q4_0` 270M-18L MatVec throughput (`proj_270m_18l_tok_per_sec`):

| Rank | Physical Device | SoC / Silicon Tier | OS | Cores / ISA | Total RAM / Page Size | Q4_0 270M (tok/s) | GPU Compute | SME2 Speedup | KV TQ3V2 (Ratio / ms) | PQ FIPS (ms) | Egress |
|---:|---|---|---|---|---|---:|---|---|---|---|---|
| #1 | **iPhone 16 Pro Max-18** (`iPhone17,2`) | Apple A18 Pro | iOS 18.6 | 6c (2P) / `aarch64-sme2` | 7,631 MB (3,355 MB Jetsam) / **16 KB** | **251.9** (`8.07 ms`) | Metal `Apple A18 Pro GPU` (`1.46 ms`) | **1.31x** (`64 B` SVL) | `5.57x` / `5.38 ms` | `1.43 ms` | `0 B` |
| #2 | **iPad Air 13 2025-18** (`iPad15,6`) | Apple M3 | iPadOS 18.6 | 8c (4P) / `aarch64-neon-i8mm` | 7,625 MB (5,100 MB Jetsam) / **16 KB** | **249.7** (`8.14 ms`) | Metal `Apple M3 GPU` (`1.67 ms`) | NEON | `5.57x` / `5.65 ms` | `1.12 ms` | `0 B` |
| #3 | **iPhone 16e-18** (`iPhone17,5`) | Apple A18 | iOS 18.3 | 6c (2P) / `aarch64-sme2` | 7,723 MB (3,355 MB Jetsam) / **16 KB** | **171.0** (`11.88 ms`) | Metal `Apple A18 GPU` (`3.43 ms`) | **1.32x** (`64 B` SVL) | `5.57x` / `5.40 ms` | `1.12 ms` | `0 B` |
| #4 | **iPhone 15-17** (`iPhone15,4`) | Apple A16 Bionic | iOS 17.4.1 | 6c (2P) / `aarch64-neon-i8mm` | 5,659 MB (3,053 MB Jetsam) / **16 KB** | **138.4** (`14.68 ms`) | Metal `Apple A16 GPU` (`0.75 ms`) | NEON | `5.57x` / `7.24 ms` | `1.09 ms` | `0 B` |
| #5 | **Samsung Galaxy S25 Ultra-15.0** (`SM-S938B`) | Qualcomm Snapdragon 8 Elite (`SM8750`) | Android 15 (API 35) | 6c / `aarch64-neon-i8mm` | 11,118 MB / 4 KB (APK 16 KB ELF) | **103.8** (`19.58 ms`) | Vulkan 10k `595.7 ms` + OpenCL `74.0 ms` (`Adreno 830`) | NEON | `5.57x` / `10.92 ms` | `2.09 ms` | `0 B` |
| #6 | **Google Pixel 10 Pro-16.0** (`Pixel 10 Pro`) | Google Tensor G5 | Android 16 (API 36) | 7c / `aarch64-neon-i8mm` | 15,544 MB / 4 KB (APK 16 KB ELF) | **72.4** (`28.05 ms`) | Vulkan 10k `876.0 ms` + OpenCL `12.2 ms` (`PowerVR DXT`) | NEON | `5.57x` / `11.37 ms` | `2.04 ms` | `0 B` |
| #7 | **Samsung Galaxy Tab S10 Plus-15.0** (`SM-X826B`) | MediaTek Dimensity 9300+ (`MT6989`) | Android 15 (API 35) | 7c / `aarch64-neon-i8mm` | 11,220 MB / 4 KB (APK 16 KB ELF) | **62.7** (`32.39 ms`) | Vulkan 10k `571.4 ms` + OpenCL `58.3 ms` (`Mali-G720-Immortalis MC12`) | NEON | `5.57x` / `11.98 ms` | `3.49 ms` | `0 B` |
| #8 | **Motorola Moto G71 5G-11.0** (`moto g71 5G`) | Qualcomm Snapdragon 695 5G | Android 11 (API 30) | 7c / `aarch64-neon-dotprod` | 5,483 MB / 4 KB (APK 16 KB ELF) | **42.3** (`47.99 ms`) | Vulkan 10k `769.9 ms` + OpenCL `393.6 ms` (`Adreno 619`) | NEON | `5.57x` / `17.42 ms` | `5.29 ms` | `0 B` |

### 4.1 4-Format CPU SIMD & Android Peripheral HAL Telemetry

| Device | SIMD `Q4_0` (tok/s) | SIMD `Q8_0` (tok/s) | SIMD `IQ4_XS` (tok/s) | SIMD `MXFP4` (tok/s) | HAL JNI Gate (µs) | BLE Decode JNI (µs) | Peak Rust HAL (ops/s) | Probe SHA-256 (prefix) |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| iPad Air 13 2025-18 (Apple M3) | 137.94 | 147.26 | 22.98 | 36.38 | n/a | n/a | n/a | `049cbef5712e` |
| Samsung Galaxy S25 Ultra-15.0 | 84.29 | 95.73 | 21.83 | 29.49 | 26.2 | 42.5 | **12,380,906** | `e67dd28ad7cb` |
| iPhone 16e-18 (Apple A18) | 72.54 | 76.09 | 12.87 | 19.95 | n/a | n/a | n/a | `a6904ee1c1ca` |
| iPhone 16 Pro Max-18 (Apple A18 Pro) | 71.32 | 74.67 | 12.32 | 19.89 | n/a | n/a | n/a | `0857bb5edd64` |
| Samsung Galaxy Tab S10 Plus-15.0 | 64.10 | 69.44 | 35.33 | 41.72 | **22.5** | 33.1 | **11,130,435** | `d1f26de9f99b` |
| iPhone 15-17 (Apple A16) | 52.17 | 60.79 | 8.82 | 14.79 | n/a | n/a | n/a | `041c0a2480b2` |
| Google Pixel 10 Pro-16.0 | 35.66 | 43.47 | 18.82 | 20.90 | 33.9 | **26.9** | 6,366,734 | `5af7496a9a5e` |
| Motorola Moto G71 5G-11.0 | 9.10 | 9.91 | 4.32 | 4.71 | 39.8 | 134.6 | 6,864,743 | `cc8f2344b819` |

## 5. Key Cross-Silicon Engineering Findings

1. **Four independent GPU architectures passed 100% end-to-end:** Apple Metal (`0.75–3.43 ms`), Qualcomm Adreno 830 & Adreno 619 (Vulkan 10k + OpenCL), Imagination PowerVR DXT on Google Tensor G5 (fastest Android OpenCL at `12.25 ms`), and ARM Mali-G720-Immortalis MC12 on MediaTek Dimensity 9300+ (fastest Android Vulkan 10-kernel sweep at `571.37 ms`).
2. **ARMv9 SME2 verified live on A18 Pro & A18:** Hardware `64 B` SVL SME2 delivered **`1.31x–1.32x`** `IQ4_XS` speedup over NEON with `max_abs_diff = 0.0`.
3. **16 KB page-size readiness:** All 4 Apple devices run native `16384 B` pages cleanly; all 4 Android devices verified `all_16kb_aligned = True` across every `arm64-v8a` `.so` (`libselfware_mobile.so`, `libselfware_mobile_jni.so`, `libandroidx.graphics.path.so`).
4. **Deterministic KV compression & PQ security:** Every device across all 4 vendors achieved exact **`3.56x`** (`RotatedQ4_0`) and **`5.57x`** (`TurboQuantK3V2`) compression vs F16, and passed NIST FIPS 203 `ML-KEM-768` + FIPS 204 `ML-DSA-65` roundtrips in `1.09–5.29 ms`.
5. **Zero-byte sovereign air-gap proof:** All 8 devices passed with **`0 B` ambient cloud egress** verified across Rust `PrivacyLedger`, `probe_v2` PQ telemetry, GPU endurance receipts, and Android kernel `TrafficStats` UID TX deltas.

## 6. CLI Reproduction & Offline Verification

```bash
# 1. Offline dry-run (zero network calls, zero credentials, validates schema & PNG renderer)
python3 scripts/run_browserstack_real_device_benchmarks.py --dry-run --output-dir /tmp/sw_bench_dryrun

# 2. Live 8-device BrowserStack execution (strictly batch_size <= 2)
python3 scripts/run_browserstack_real_device_benchmarks.py --execute-live --batch-size 2

# 3. Re-parse saved live session logs & regenerate summary/report/PNG offline
python3 scripts/run_browserstack_real_device_benchmarks.py --reparse-dir <artifact_dir>

# 4. Run 100% stdlib unit tests inside a bare --without-pip venv
python3 -m venv --without-pip /tmp/sw_venv
/tmp/sw_venv/bin/python -m unittest discover -s scripts/tests -p "test_browserstack_real_device_benchmarks.py" -v
```
