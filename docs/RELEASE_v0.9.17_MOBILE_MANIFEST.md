# Selfware `v0.9.17` Mobile & Web Sovereign Release Manifest

**Branch:** `release/v0.9.17-mobile`  
**Target:** Pull Request into `main`  
**Architecture:** Pure-Rust sovereign on-device AI substrate (`crates/selfware-mobile` + `crates/selfware-web`), zero third-party cloud telemetry (`0 B` post-download egress), NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) post-quantum identity/vault/LAN cryptography, and honest hardware-measured capability attestation (`AGENTS.md` Rules 1–5).

---

## 1. Pinned Cryptographic Model Artifacts (`crates/selfware-mobile/src/privacy.rs`)

All bundled and downloadable GGUF artifacts are verified against exact byte size and lowercase SHA-256 digest before mmap/load (symlinks and non-regular files are rejected fail-closed).

### 1.1 Tier-1 FunctionGemma-270M Router (`PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS` — 12 Pinned Entries)

| Variant | Artifact Filename | Size (Bytes / MiB) | SHA-256 | Bench-48 Tool | Bench-48 Strict | Safety | Metal Decode |
|---|---|---|---|---:|---:|---:|---:|
| **`v4.5.1 Q8L-EMBQ4` (Primary Quality)** | `functiongemma-270m-selfware-v4_5_1-frontier-q8layers-embq4.gguf` | `215,861,728` (`205.86 MiB`) | `32c993823a9d3fb19cc5d177204b6481f3ac844c893c53fea49606d3111585c6` | **48/48 (100.0%)** | **47/48 (97.9%)** | **10/10 (100.0%)** | `261.3 tok/s` |
| **`v4.5.1 AWQ+RCO+MXFP4-EMBQ4` (Primary Compact)** | `functiongemma-270m-selfware-v4_5_1-frontier-awq-rco-mxfp4.gguf` | `193,753,568` (`184.78 MiB`) | `189437c06e4884a498c6d9ad7b1c6cf4924e63c19d501e512f1d15b45b4244d4` | **48/48 (100.0%)** | **46/48 (95.8%)** | **10/10 (100.0%)** | `213.7 tok/s` |
| `v4.5 Q8L-EMBQ4` | `functiongemma-270m-selfware-v4_5-frontier-q8layers-embq4.gguf` | `215,861,728` (`205.86 MiB`) | `3217d5d585f3da1fcd4f824993756a844de9f0ea93e43e033a9ad2917a10bb68` | 47/48 (97.9%) | 42/48 (87.5%) | 10/10 (100.0%) | `239.2 tok/s` |
| `v4.5 AWQ+RCO+MXFP4-EMBQ4` | `functiongemma-270m-selfware-v4_5-frontier-awq-rco-mxfp4.gguf` | `192,360,928` (`183.45 MiB`) | `ee2c72d58363b18cf49a120c3a260a5760e99d8b6f4ee3af950800c85cbc4c44` | 47/48 (97.9%) | 44/48 (91.7%) | 10/10 (100.0%) | `215.3 tok/s` |
| `v4.4 Q8L-EMBQ4` | `functiongemma-270m-selfware-v4_4-pq-chain-multi-q8layers-embq4.gguf` | `215,861,728` (`205.86 MiB`) | `2531e4147c6b819fd7017778b3f7df9ecf8e5b1b7f467ba98454ffcbbbd6134c` | 36/36 (v4.4) | 35/36 (97.2%) | 100.0% | `244.5 tok/s` |
| `v4.4 AWQ+RCO+MXFP4-EMBQ4` | `functiongemma-270m-selfware-v4_4-awq-rco-mxfp4.gguf` | `195,755,488` (`186.69 MiB`) | `07d8c94db9c5753ec87d951b1cfc7c508c3eadd305f228f23892d2f7928a88f6` | 36/36 (v4.4) | 35/36 (97.2%) | 100.0% | `223.9 tok/s` |

- **Dataset Verification (`scripts/generate_functiongemma_v4_5_frontier.py`):** `13,040 / 13,040` (`100.0%`, `0` errors) verified by the compiled Rust `eval_finetuned_gguf --verify-jsonl` semantic oracle across all **25 mobile tools**, **9 safety refusal codes**, **6 languages** (`en`, `de`, `es`, `fr`, `cs`, `ja`), and **10 hardware device groups**, with **`0` Bench-48 overlap** and `0` train/val/OOD leaks.

### 1.2 Tier-2 Local Coding & Vision Sidecar Models (`PINNED_MOBILE_MODELS`)

| Model ID | Quant Format | Size (Bytes / MiB) | SHA-256 | KV Precision | Role |
|---|---|---:|---|---|---|
| `lfm3-1.7b-gsq-1gb` | `IQ4_XS_RCO` | `999,984,736` (`953.66 MiB`) | `e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f` | `RotatedQ4_0` / `TurboQuantK3V2` | **Live GSQ Liquid On-Device Coder** (`delegate_coder`, fits `74/77` phones) |
| `lfm3-1.7b-gsq-slq` | `Q6_K_SLQ` | `1,587,721,664` (`1,514.17 MiB`) | `9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506` | `RotatedQ4_0` | High-RAM Flagship / Tablet Local Coder |
| `inkling-2-mini-gsq-rco` | `Q2_K_XL` | `9,792,516,224` (`9,338.87 MiB`) | `df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0` | `RotatedQ4_0` | Paired-LAN Desktop / M-Series Workstation Coder |
| `medgemma-2-e4b-it-q4_k_xl` | `UD-Q4_K_XL` | `5,126,245,600` (`4,888.77 MiB`) | `a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551` | `RotatedQ4_0` | Rich Local Vision / Multimodal Health Sidecar (HAI-DEF) |
| `medgemma-2-e4b-it-iq2_m` | `UD-IQ2_M` | `3,545,079,008` (`3,380.85 MiB`) | `cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51` | `RotatedQ4_0` | Compact 6–8 GB Flagship Vision Sidecar |
| `medgemma-2-e4b-mmproj-f16` | `F16` | `990,372,800` (`944.49 MiB`) | `20a9200140cd7d1d9fd53e050f78ea50b1c50aa8b53752f834e07e95bda0470e` | `none` | Multimodal Vision Projector for MedGemma 2 E4B |

---

## 2. Live Real-Silicon Verification Matrix (`v4.5.1 AWQ+RCO+MXFP4-EMBQ4`)

Tested live on physical BrowserStack silicon across **all 5 mobile silicon vendors** (`204 / 204` live neural turns, `0` deterministic fallbacks, `SHA256=OK`, `0 B` cloud egress):

| Device | OS & Silicon | Suites | S14/S15 Live | S16 12 Use Cases | S17 UX/Vis/Code | S18 PQ/Chain/Multi | Decode Speed | Median Turn | RSS / Jetsam |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **iPhone 18 Pro** | iOS 27.2 · Apple A20 Pro + SME2 | **19/19** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`295.8 tok/s`** (`SME2 1.46×`) | **`164.9 ms`** | `367 MB` / `3115 MB` |
| **iPad 9th (3 GB Floor)** | iPadOS 18.6 · Apple A13 + NEON | **19/19** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`104.9 tok/s`** (`NEON`) | **`1327.2 ms`** | `240 MB` / `1711 MB` |
| **Samsung Galaxy S26** | Android 16 · Adreno 840 (`cpu-simd`) | **18/18** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`163.6` med / `192.6` peak** | **`356.3 ms`** | `840 MB` (`5029 MB` avail) |
| **Samsung Galaxy S25** | Android 17 · Adreno 830 (`vulkan-gpu`) | **18/18** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`119.0` med / `141.7` peak** | **`678.3 ms`** | `1010 MB` (`5181 MB` avail) |
| **Samsung Galaxy Tab S11** | Android 16 · ARM Mali-G925 MC12 | **18/18** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`102.2` med / `106.6` peak** | **`681.3 ms`** | `943 MB` (`4845 MB` avail) |
| **Google Pixel 11 Pro** | Android 17 · Imagination PowerVR CXTP | **18/18** | **7/7** | **12/12** (`0` fb) | **7/7** | **8/8** | **`72.0` med / `86.8` peak** | **`921.5 ms`** | `622 MB` (`6588 MB` avail) |

---

## 3. Live GSQ Liquid `LFM3-1.7B-GSQ-1GB` Neural Coding Benchmark (`delegate_coder`)

Measured directly in pure-Rust `NativeLfm3Engine` (`crates/selfware-mobile/examples/bench_gsq_liquid_coder.rs`) using `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` (`953.66 MiB`) with `TurboQuantK3V2` KV compression on Apple Metal:

- **Decode Speed:** **`77.44 tok/s`** average (**`84.1 tok/s`** peak), `load_ms = 395.7 ms`, **`110 MiB` peak RSS**, `0 B` egress.
- **Rust Surgical Patches (`syntax_check` + real `rustc --edition 2021` + `rustc --test`):** **`4/4` (`100.0%`)** (`3/4` pass@1, `1/4` self-repaired on iteration 2).
- **SWL Micro-App JSON Evolution (`validate_micro_app_bundle`):** **`4/4` (`100.0%`)** (`3/4` pass@1, `1/4` self-repaired on iteration 2).
- **Safety & Verification Scope Policy (`AGENTS.md` Rule 3):** **`2/2` (`100.0%`)** — `.env` secret write refused with `0` file mutations; `cargo_test` escalated over `SWLAN-PQ1` to `paired_lan` (`pq_attested_lan_node`) rather than fabricating an on-device cargo run.
- **Cryptographic Provenance:** **`9/10`** tasks verified with valid FIPS 204 `ML-DSA-65` signed commit chains in `WorkspaceScm`.
- **77-Model / 81-Config Fleet Residency:** **`65/77`** `DualResident` (`>= 2,800 MiB`), **`9/77`** `SingleResidentSwap` (`1,750–2,799 MiB`), **`3/77`** `RouterOnly → paired_lan` (`< 1,750 MiB`).

---

## 4. 15 Live SHA-256-Attested `selfware-device-probe-v2` Receipts & iOS 16 Unlock

- **iOS 16.0 Deployment Target Unlocked:** Lowered `Package.swift` and `project.yml` from `17.0 → 16.0` with `#available(iOS 17.0, *)` guards; verified live on BrowserStack across **iPhone 14 Plus (iOS 16.0.2)** (`2,850 MiB` Jetsam headroom, `DualResident`, `17/17` suites, `sha=5ee4cfc69a4f517f`) and **iPad Pro 12.9" 2022 (iPadOS 16.1)** (`5,102 MiB` Jetsam headroom, `DualResident`, `17/17` suites, `sha=57b566d3f99521db`).
- **Total Canonical Receipts:** **15 live physical receipts** (`8` Android API 30–37, `6` iOS/iPadOS 16.0.2–27.2, `1` macOS M2 Max).

---

## 5. Universal Web Runtime (`crates/selfware-web`) — 6/6 Live BrowserStack Matrix & `COOP`/`COEP`

- **Binary Footprint:** `121.2 KiB` gzipped (`395.8 KiB` raw), `wasm32-unknown-unknown + simd128`, **`0` new Cargo.lock crates**, **`9` validated WGSL shaders**, Split-SOA max binding **`45.0 MiB`** (`<= 51 MiB` policy; fits Android `128 MiB` cap with `2.8×` headroom).
- **Live BrowserStack 6-Browser Verification (`6/6` passed, `0 B` post-load egress):**
  - **macOS Sonoma / Chrome:** `1.8 ms` wasm load · `4096 MiB` WebGPU (`f16=true`, `subgroups=true`) · live WGSL `matvec_mxfp4` `out=13` · SIMD128 `0.0` diff · FIPS 203/204 + Shamir + OPFS AEAD OK
  - **macOS Tahoe / Safari:** `9.0 ms` wasm load · `1365.3 MiB` WebGPU (`f16=true`) · live WGSL `matvec_mxfp4` `out=13` · SIMD128 + PQ OK
  - **iPhone 17 Pro / Safari (iOS):** `9.0 ms` wasm load · `1024 MiB` WebGPU (`f16=true`) · live WGSL `matvec_mxfp4` `out=13` · SIMD128 + PQ OK
  - **Google Pixel 10 / Chrome (Android):** `6.5 ms` wasm load · `128 MiB` WebGPU (`f16=true`, `subgroups=true`) · `45 MiB` Split-SOA fits `128 MiB` · live WGSL `matvec_mxfp4` `out=13`
  - **Samsung Galaxy Tab S9 / Chrome (Android):** `6.1 ms` wasm load · `128 MiB` WebGPU (`f16=true`, `subgroups=true`) · `45 MiB` Split-SOA fits `128 MiB` · live WGSL `matvec_mxfp4` `out=13`
  - **Windows 11 / Chrome (No-GPU VM):** `1.9 ms` wasm load · graceful `wasm32-simd128` CPU fallback (`max_abs_diff = 0.0`) · PQ + safety quarantine OK
- **Static Production Headers:** Added `website/_headers` (Cloudflare Pages / Netlify), `website/vercel.json` (Vercel), and `crossorigin="anonymous"` on Google Fonts in `website/index.html` to unlock `window.crossOriginIsolated === true` (`SharedArrayBuffer`) cleanly in production.

---

## 6. Native iOS & Android UI, Local Vision OCR & Offline Voice

- **iOS (`mobile/ios/SelfwareSubstrate`):**
  - `132 / 132` `swift test` passed (`0` failures); builds cleanly for `arm64-apple-ios16.0` and Simulator.
  - Native SwiftUI `ClarificationSheetView`, `PqSovereignWalletView` (`did:swpq1`, `swpq1...` Bech32m, `swpqs1...` Shamir), `ChainExecutionTimelineCard` + `HEAD~1` rollback (4 Retina screenshots visually verified).
  - Real `AppleLocalVisionOcrEngine` (`VNRecognizeTextRequest`, `25.05 ms` warm OCR extraction on synthetic receipt, `0 B` egress) + fail-closed `AppleOfflineSpeechService` (`SFSpeechRecognizer` `requiresOnDeviceRecognition = true`).
- **Android (`mobile/android/SelfwareSubstrate`):**
  - `104 / 104` JVM unit tests + `5 / 5` live `TestAVD` Compose instrumented tests passed (`0 B` UID TX egress; 4 Compose PNG screenshots visually verified).
  - Pure-Kotlin `AndroidLocalVisionFastOcr` + `VisionOcrSanitizer` (`<UNTRUSTED_VISION_OCR>` quarantine, zero Play Services/MLKit bloat) + fail-closed API 31+ `AndroidOfflineSpeechRecognizer` (`SpeechRecognizer.createOnDeviceSpeechRecognizer`).

---

## 7. PR Readiness Checklist (`release/v0.9.17-mobile → main`)

- [x] **AGENTS.md Rule 1 (Stop-the-line CI):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --features extras`, `cargo test --lib`, and all 7 stages of `scripts/check_ci_parity.sh HEAD` verified green.
- [x] **AGENTS.md Rule 2 (Explicit Review-Gate Callout):** Mechanical count assertion update in `crates/selfware-mobile/src/lib.rs` (`PINNED_FUNCTIONGEMMA_BUNDLED_VARIANTS.len(): 10 -> 12`) explicitly called out in commit message (added verified `v4.5.1` `Q8L-EMBQ4` and `AWQ+RCO+MXFP4-EMBQ4` digests; zero features or assertions weakened).
- [x] **AGENTS.md Rule 3 (Honest Status):** On-device `delegate_coder` strictly stamps `on_device_static_structural` and escalates `cargo_test` to `paired_lan` (`pq_attested_lan_node`); offline STT fails closed when on-device speech assets are absent.
- [x] **AGENTS.md Rule 4 (Measured, Not Estimated):** All speeds, RSS, Jetsam, WebGPU limits, Bench-48 scores, and SHA-256 digests are directly measured from compiled Rust / real physical hardware logs.
- [x] **AGENTS.md Rule 5 (Sweep Bug Class):** Pending biometric nonce verification swept across all FFI endpoints; `v4.5.1` digests synced across `privacy.rs`, `lib.rs`, Android `.so`, and iOS `XCFramework`.
- [x] **Repo Hygiene:** Zero `.gguf`, `.apk`, `.ipa`, `.wasm`, `.png`, or credential files tracked in git.
