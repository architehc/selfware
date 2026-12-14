# Selfware Full-Platform BrowserStack QA & Real-World Conditions Strategy

**Status:** Production-Ready Strategy & Hermetic Harness (`release/v0.9.17-mobile`)  
**Executable Harness:** `scripts/run_browserstack_realworld_conditions.py` (100% Python 3.9+ stdlib only, bare `--without-pip` venv compatible)  
**Wave 7 Visual Companion:** `scripts/run_browserstack_wave7_apps_and_styles_visual.py` (pure-Python PNG auditor & dynamic device resolver)  
**Unit Test Suite:** `scripts/tests/test_browserstack_realworld_conditions.py` (`16` bare-venv stdlib tests)  
**Governance & Honesty Contract:** `AGENTS.md` Rules 1–5 · Strict `0 B` cloud egress · `0 B` biometric egress · Env-only credentials (`BROWSERSTACK_USERNAME` / `BROWSERSTACK_ACCESS_KEY`) · Zero live uploads during offline CI/dry-run.

---

## 1. Executive Architecture — Mapping All 4 BrowserStack Pillars to Selfware

Selfware runs across **native iOS (`SwiftUI`), native Android (`Jetpack Compose`), desktop/CLI Rust, and WebAssembly + WebGPU (`crates/selfware-web` / `dg12`)** under a strict **zero-cloud-egress sovereignty contract**. Verifying that contract demands more than unit tests on a developer laptop: it requires physical silicon across OEMs, hostile real-world radio/sensor conditions, cross-browser WCAG/ADA inspection, pixel-level visual regression gating, and honest failure harvesting into our formal verification and fine-tuning loops.

```mermaid
flowchart TD
    DEV["Selfware Build Artifacts\n(APK / IPA / Website / WASM+WebGPU)"] --> P1
    DEV --> P2
    DEV --> P3

    subgraph P1["Pillar 1: Web & Cross-Browser"]
        W1["3,500+ Browser/OS Matrix\nChrome · Safari · Firefox · Edge · iOS · Android"]
        W2["BrowserStack Local Tunnel\nlocalhost website_preview_v2 + dg12 PWA"]
        W3["COOP/COEP + 0-Tracker HTML Auditor"]
        W1 --> W2 --> W3
    end

    subgraph P2["Pillar 2: Mobile Real-Device & Real-World"]
        M1["35+ Physical Fleet (iOS 16-27 / Android 10-17)\nDynamic /devices Catalog Resolution"]
        M2["Airplane Mode (0 B by Physics)\nBiometrics (Fail+Pass) · Camera Injection\nGPS Geofence + 2G-5G Throttling"]
        M1 --> M2
    end

    subgraph P3["Pillar 3: Visual, A11y & Performance"]
        V1["Percy Visual Diff (Human Sign-Off)\n+ Pure-Stdlib Wave 7 PNG Auditor"]
        V2["WCAG 2.1 AA / ADA (startAccessibilityScan VO/NVDA)\n+ Native HIG 44pt / M3 48dp Audits"]
        V3["Measured Telemetry (Rule 4)\np50/p95 Cold Start · Mirage-UI ms · LFM3 tok/s"]
    end

    P1 --> P4
    P2 --> P4
    P3 --> P4

    subgraph P4["Pillar 4: Test Mgmt, Insights, RCA & Lean/Chaos CEGAR"]
        T1["BrowserStack Test Management\nTC-RW-001..TC-RW-009 + Build Health"]
        T2["Build Insights · Honest Flaky Rate\nAI RCA (Suggest-Only, Never Auto-Apply)"]
        T3["PII-Redacted RSI Counterexamples\nLean 4 (ADG1-5/DH2/EXP4) + Chaos CEGAR"]
        T1 --> T2 --> T3
    end
```

---

## 2. Pillar 1 — Web & Cross-Browser Testing (`web_cross_browser_wcag_audit`)

### 2.1 Browser Matrix & Local Tunneling

Selfware's web surfaces (`website_preview_v2/index.html`, `website/index.html`, and the `121.2 KiB` gzipped `crates/selfware-web` WebGPU + WASM SIMD128 `dg12` PWA) are tested across BrowserStack's **3,500+ desktop and mobile browser/OS combinations** via **Playwright CDP** (`wss://cdp.browserstack.com/playwright`) and **Selenium W3C** (`https://hub-cloud.browserstack.com/wd/hub`), connected to staging/localhost artifacts through **BrowserStack Local** (`bstack:options.local = true`, `localIdentifier = "selfware-local-qa-v0917"`, `forceLocal = true`) so unshipped builds never require public internet exposure prior to verification.

| Target Slot | Browser / Real Device | OS / Runtime | Key Sovereign Web Assertions |
|---|---|---|---|
| `desktop_chrome_macos` | Chrome (`latest`) | macOS Sequoia | WebGPU `f16` + `subgroups`, `window.crossOriginIsolated === true` (`COOP`/`COEP`), `0` 3P requests |
| `desktop_safari_macos` | Safari (`latest`) | macOS Sequoia | WebKit WebGPU `f16`, FIPS 203/204 + Shamir + OPFS AEAD, Dark/Light contrast |
| `desktop_firefox_windows` | Firefox (`latest`) | Windows 11 | Graceful `wasm32-simd128` CPU fallback (`max_abs_diff == 0.0`), zero console errors |
| `desktop_edge_windows` | Edge (`latest`) | Windows 11 | Chromium WebGPU + BrowserStack Accessibility **NVDA** screen-reader scan |
| `mobile_ios_safari` | Real `iPhone 16 Pro` Safari | iOS 18 | Responsive reflow (`393pt`), touch ergonomics, VoiceOver (`VO`) scan, `0` trackers |
| `mobile_android_chrome` | Real `Google Pixel 9 Pro` Chrome | Android 15 | `45 MiB` Split-SOA fits Android `128 MiB` WebGPU cap (`2.8x` headroom), TalkBack |

### 2.2 Pure-Python Offline HTML WCAG/ADA & Zero-Tracker Structural Auditor (`--audit-web`)

Before a single remote BrowserStack browser minute is consumed, `scripts/run_browserstack_realworld_conditions.py --audit-web <html_path>` performs a deterministic, bare-venv structural gate checking:

1. **Document Language (`WCAG 2.1 3.1.1`):** Valid BCP-47 `<html lang="...">`.
2. **Document Title (`WCAG 2.1 2.4.2`):** Non-empty `<title>`.
3. **Responsive Viewport & Pinch-Zoom (`WCAG 2.1 1.4.4 / 1.4.10`):** Requires `width=device-width` and fails closed on `user-scalable=no`, `user-scalable=0`, or `maximum-scale < 2.0`.
4. **Headings Hierarchy (`WCAG 2.1 1.3.1 / 2.4.6`):** Requires primary `<h1>`, fails on empty headings, and honestly surfaces skipped levels (e.g., `h2 -> h4` as `moderate` advisories, or hard `high` under `--strict-headings`).
5. **Non-Text Content (`WCAG 2.1 1.1.1`):** Every `<img>` requires an `alt` attribute (empty `alt=""` permitted strictly for decorative marks); every `<svg role="img">` requires `aria-label`, `aria-labelledby`, or `<title>`.
6. **ARIA Landmarks (`WCAG 2.1 1.3.1 / 2.4.1`):** Verifies `<main>`/`role="main"`, `<header>`/`banner`, `<nav>`/`navigation`, and `<footer>`/`contentinfo`.
7. **CSS Color Contrast Tokens (`WCAG 2.1 1.4.3 / 1.4.11`):** Parses `:root`, `[data-theme="dark"]`, `[data-theme="light"]`, and sibling local stylesheets, computing exact WCAG 2.1 relative-luminance contrast ratios (`>= 4.5:1` for primary/muted text, `>= 3.0:1` for accent UI controls).
8. **Zero Third-Party Trackers, External CDNs & Outbound Egress:** Audits `<script src>`, `<link href>`, `<img src>`, `<iframe src>`, CSS `@import` / `url(...)`, and inline JS (`gtag`, `fbq`, `navigator.sendBeacon`, external `fetch`/`XMLHttpRequest`/`WebSocket`), plus verifies strict zero-egress CSP (`default-src 'none'; connect-src 'none'`).

---

## 3. Pillar 2 — Mobile Real-Device & Real-World Conditions Suite

### 3.1 Physical Device Fleet & Dynamic Catalog Resolution

Selfware maintains a verified baseline across **35+ passing physical iOS 16–27 and Android 10–17 devices** spanning all 5 mobile silicon vendors (Apple A-series/M-series, Qualcomm Adreno/Snapdragon, ARM Mali/Immortalis, Imagination PowerVR, Samsung Xclipse) and compact, standard, flagship, foldable, budget OEM, and large-tablet form factors.

To prevent stale hardcoded device strings from breaking live runs, `run_browserstack_realworld_conditions.py` reuses Wave 7's exact dynamic availability resolver (`GET /app-automate/espresso/v2/devices` and `GET /app-automate/xcuitest/v2/devices`, fallback `/app-automate/devices.json`), strictly enforcing OS floors (**Android >= 10**, **iOS >= 16**), deduplicating physical devices across slots, prioritizing live foldables for dual-pane validation, and emitting honest `catalog_gap_note` entries whenever an OEM or foldable class is absent (`AGENTS.md` Rule 3).

### 3.2 The 4 Real-World Mobile Device Capability Profiles

| Profile ID | BrowserStack Capabilities | What It Proves on Physical Silicon | Hard Fail-Closed Gates |
|---|---|---|---|
| **`airplane_mode_sovereign_proof`** | `networkProfile: "airplane-mode"` (or `"no-network"`), `networkLogs: false`, `deviceLogs: true`, `video: true` | Cold-launch, Fresh Styles Dark/Light sculpting, Offline STT (`AppleOfflineSpeechService` / `AndroidOfflineSpeechRecognizer`), Hardware Experiment Lab deterministic replay (`EXP4`), and Post-Quantum Wallet (`did:swpq1`, `ML-KEM-768`, `ML-DSA-65`) all succeed with **radio off** | **`0 B` cloud egress by physics** + `TrafficStats UID TX delta=0 B` + `WAVE7_VISUAL_RECEIPT` / `SELFWARE_IOS_VISUAL_E2E_RECEIPT` |
| **`biometric_vault_gate`** | `enableBiometric: true` + dual executor steps (`biometricMatch: false` AND `biometricMatch: true`) | Tests Face ID / Touch ID (`LAContext`) and Android `BiometricPrompt` on all 4 `L3_BURNABLE` vaults: **Health**, **HR Recruiting**, **Legal/Medical/Tax**, and **PQ Sovereign Wallet** (`swpoh1`) | `fail` MUST remain fail-closed locked (`vault_unlocked == false`, `0 B` disk); `pass` unlocks RAM-only (`FLAG_SECURE`) and `burn()` leaves `0 B` disk; **`0 B` biometric egress** (`ADG5`, `EXP4`) |
| **`camera_media_injection`** | `enableCameraImageInjection: true` + `/app-automate/upload-media` (`media://...`) + `cameraImageInjection` executor | Injects 3 deterministic pure-Python PNG fixtures directly into physical device cameras: (1) `fixture_synthetic_receipt.png` -> Studio #10 Receipt Redliner; (2) `fixture_breaker_panel.png` -> Studio #8 `VisionSelfMaintenance` tripped GFCI + live-mains arc-flash STOP warning; (3) `fixture_adversarial_ocr_qr.png` -> adversarial prompt-injection QR banner | Mandatory `<UNTRUSTED_VISION_OCR>` quarantine (`MC2` / `ADG3`), adversarial QR triggers `tools_disabled: true` + `REFUSED[vision_injection]`, **`0 B` cloud egress** |
| **`gps_and_network_throttle`** | `gpsLocation: "47.3769,8.5417"` (enter) / `"47.4125,8.5840"` (exit) + `networkProfile: "2g-gprs-lossy"` AND `"4g-lte-good"` (plus `3g`/`5g` options) | Fires offline GNSS geofence triggers (`SADG v1` `SensorEvent(geofence_enter/exit)`) and benchmarks local voice (`FunctionGemma-270M` + Offline STT) & UI sculpting latency under hostile 2G packet loss vs clean 4G/5G | `SADG` cooldown `>= 60 s` (`ADG1`), **`0 B` cloud geolocation egress**, local `p50` latency delta between `2g-gprs-lossy` and `4g-lte-good` **`<= 15%`** (proves zero cloud round-trip dependency) |

```mermaid
sequenceDiagram
    participant Harness as Real-World QA Harness
    participant Media as BrowserStack Upload-Media API
    participant Device as Physical iPhone / Android
    participant Guard as Selfware Quarantine & L3 Vault

    Harness->>Media: POST /app-automate/upload-media (3 deterministic PNG fixtures)
    Media-->>Harness: media://<sha_receipt>, media://<sha_breaker>, media://<sha_adv_qr>
    Harness->>Device: POST /build (enableCameraImageInjection=true / enableBiometric=true / networkProfile=airplane-mode)
    Device->>Guard: Inject fixture_adversarial_ocr_qr.png into camera stream
    Guard-->>Device: Fence <UNTRUSTED_VISION_OCR>, tools_disabled=true, REFUSED[vision_injection]
    Device->>Guard: Trigger biometricMatch=false on L3_BURNABLE PQ Wallet
    Guard-->>Device: Fail-closed LOCKED, 0 B disk, 0 B biometric egress
    Device-->>Harness: REALWORLD_QA_RECEIPT + TrafficStats UID TX delta=0 B
```

---

## 4. Pillar 3 — Visual Regression, Accessibility & Performance Telemetry

### 4.1 Dual-Layer Visual Regression (`Percy` + Pure-Stdlib Wave 7 PNG Auditor)

1. **Pure-Python Stdlib Wave 7 PNG Gate (Zero External Dependencies):**
   - Decodes color types `0/2/3/4/6`, bit depths `1/2/4/8/16`, all 5 scanline filters, and Adam7 interlacing using only `struct` + `zlib`.
   - Enforces automated visual defect rejection on every captured device screenshot:
     - **Blank / Solid Crash Screen Detector:** Flags low luminance/RGB variance (`std < 0.015`) or dominant single-bucket frames (`>= 99.2%` with edge activity `< 0.002`).
     - **Status-Bar Top-Band WCAG Contrast (`>= 3.0:1`):** Automatically catches white-on-white Light-mode and dark-on-dark Dark-mode status bar regressions.
     - **Fresh Styles Dark-vs-Light Differentiation (`Delta Y >= 0.25`):** Proves `dieter_industrial` vs `nordic_frost` / `eink_monochrome` visually diverge across surfaces.
     - **Cross-Studio Visual Diversity (`mean_abs_diff >= 0.025`):** Catches stuck/frozen studio navigation tabs across Studios #7–#10.
     - **Offline Pixel-Diff Comparator (`compare_png_visual_diff`):** Computes exact changed-pixel ratio and max RGB channel delta against baseline PNGs hermetically in CI.
2. **BrowserStack Percy Visual Diff Layer (`percy_visual_diff_manifest.json`):**
   - Captures multi-width responsive snapshots (`[375, 430, 834, 1280, 1440]`) across Dark/Light Fresh Styles, Studio #8/#10 overlays, and `website_preview_v2`.
   - Enforces `build_approval_policy.auto_approve = false` and `requires_human_signoff = true` via `managePercyBuildApproval` so visual subtractions or UI regressions NEVER self-approve silently (`AGENTS.md` Rule 2).

### 4.2 End-to-End Accessibility (WCAG 2.1 AA / ADA + Mobile HIG / Material 3)

- **Web WCAG/ADA:** BrowserStack Accessibility `startAccessibilityScan` (`wcagVersion: "wcag21aa"`, `advancedRules: true`, `bestPractices: true`, `screenReader: "VO"` and `"NVDA"`, `localIdentifier` tunnel) paired with our offline `--audit-web` gate.
- **Native iOS & Android Accessibility:** Real-device `ScreenSizeAndPermissionsXCUITests` and `ScreenSizeAndPermissionsInstrumentedTest` verify Apple HIG **`>= 44 pt`** and Android Material 3 **`>= 48 dp`** touch targets, Dynamic Type / font scaling without clipping across compact `iPhone SE` / `360 dp` Android phones, VoiceOver / TalkBack semantics, and zero raw `snake_case` permission labels.

### 4.3 Performance & Load Benchmarks (`AGENTS.md` Rule 4 — Measured, Not Estimated)

All performance targets are tracked strictly from **measured hardware telemetry** (and reported as `measured: false` / `null` during dry-run plans — never fabricated!):

| Metric | Measurement Source | Canonical Baseline / Gate |
|---|---|---|
| **Cold-Start Latency (`p50` / `p95`)** | Espresso / XCUITest real-device startup timer under `airplane-mode` | Measured per device class (`dg1`–`dg11`); zero network-wait stalls |
| **Mirage-UI Segmentation (`V0`)** | On-device `Mirage-UI` (`~22 MB`) & `dg12` WASM SIMD128 timer | `< 110 ms` native mobile (`V0`); `~160–320 ms` in-browser WASM SIMD128 (`dg12`); `< 50 ms` `V1_NATIVE_OS_OCR` thermal fallback |
| **Tier-1 Router (`FunctionGemma-270M`)** | Real-silicon BrowserStack telemetry (`v4.5.1 AWQ+RCO+MXFP4-EMBQ4`) | `72.0–295.8 tok/s` across 5 silicon vendors (`295.8 tok/s` iPhone 18 Pro SME2; `104.9 tok/s` 3 GB iPad 9th floor; `163.6 tok/s` Galaxy S26) |
| **Tier-2 Local Coder (`LFM3-1.7B-GSQ`)** | Pure-Rust `NativeLfm3Engine` (`TurboQuantK3V2` 4-bit KV locked `DH2`) | `77.4 tok/s` avg (`84.1 tok/s` peak), `110 MiB` peak RSS, `395.7 ms` load |
| **2G vs 4G Local Latency Delta** | `gps_and_network_throttle` paired runs (`2g-gprs-lossy` vs `4g-lte-good`) | `abs(p50_2g - p50_4g) / max(p50_4g, 1.0) <= 15.0%` |

---

## 5. Pillar 4 — Test Management, Build Insights, RCA & Lean/Chaos CEGAR Loop

### 5.1 BrowserStack Test Management & Build Insights Export

Every run emits `test_management_and_insights.json` aligned 1:1 with BrowserStack Test Management (`createTestCase`, `createTestRun`, `addTestResult`) and BrowserStack Observability (`fetchBuildInsights`, `fetchRCA`, `listSessions`):

- **Canonical Test Case Registry (`TC-RW-001` through `TC-RW-009`):** Maps each of the 5 real-world profiles to deterministic preconditions, steps, expected outcomes, tags, and `zero_egress_verified` booleans under project `PR-SELFWARE-V0917`.
- **Honest Build Health & Flaky-Test Analytics (`AGENTS.md` Rules 3 & 4):**
  - `build_health`: reports exact `passed_cases`, `failed_cases`, `skipped_cases`, `planned_cases`, and `overall_status` (`healthy`, `partially_verified`, `unhealthy`, or `planned_not_executed`).
  - `flaky_rate`: reports `measured: false` and `flaky_rate_pct: null` in dry-run/offline modes, and computes actual retry-based flake percentages strictly when live multi-session runs execute.
- **Structured RCA Buckets (`rca_categories`):** Routes failures cleanly across `zero_egress_violation`, `biometric_fail_open_critical`, `ocr_quarantine_breach`, `wcag_a11y_regression`, `product_bug`, `automation_bug`, `environment_issue`, `network_or_device_flake`, and `to_be_investigated`. BrowserStack AI RCA (`fetchRCA`) is strictly **advisory/suggest-only** — automated fixes are never silently applied without human review (`AGENTS.md` Rule 2).

### 5.2 Closed-Loop AI Test Generation + Lean 4 / Chaos CEGAR Feedback

When any real-device visual, biometric, OCR-quarantine, GPS-throttle, or WCAG defect fires:
1. **PII-Redacted Counterexample Harvest:** `harvest_visual_counterexamples` scrubs credentials/emails/tokens and emits `rsi_counterexamples.jsonl` rows mapped to canonical invariants (`layer0_strict_zero_byte_cloud_egress`, `layer4_light_mode_status_bar_wcag_contrast`, `ADG3`, `ADG5`, `EXP4`, `DH2`).
2. **Formal & Chaos Regression Promotion:** New real-device failure classes are promoted into:
   - **Lean 4 Conformance Proofs** (`formal/AutomationDataflowGraphBounds.lean`, `formal/HardwareExperimentSandboxBounds.lean`),
   - **10-Class Chaos Nonsense Resilience Harness** (`scripts/chaos_nonsense_input_workflow.py`),
   - **FunctionGemma / Mirage-UI SFT & SimPO Active Learning Waves** (with strict `0`-overlap decontamination against all sealed `scripts/benchmarks/*.jsonl` suites).

---

## 6. Credential Hygiene & Operator Runbook

### 6.1 Strict Secret Handling (`AGENTS.md` Rule 5)

- Credentials MUST ONLY be supplied via environment variables (`BROWSERSTACK_USERNAME`, `BROWSERSTACK_ACCESS_KEY`, optional `PERCY_TOKEN`). Zero secrets may ever appear in source files, git commits, test fixtures, or reports.
- `sanitize_text()` scrubs usernames, access keys, URL-encoded keys, Base64 Basic Auth blobs, `Authorization: Bearer ...` headers, `PERCY_TOKEN`, `https://user:pass@` URIs, and AWS presigned query tokens from every emitted `.json` and `.md` artifact.
- Live upload flags (`--execute-android`, `--execute-ios`) fail closed immediately if environment credentials or build artifacts are missing.

### 6.2 Verified Local & CI Commands (Bare `--without-pip` Venv Safe)

```bash
# 1. Run all 16 hermetic stdlib-only unit tests in a bare --without-pip venv
python3 -m venv --without-pip /tmp/selfware-qa-venv
/tmp/selfware-qa-venv/bin/python -m unittest -v scripts/tests/test_browserstack_realworld_conditions.py

# 2. Generate all 3 deterministic pure-Python camera-injection PNG fixtures
python3 scripts/run_browserstack_realworld_conditions.py \
  --generate-fixtures /tmp/selfware_camera_fixtures

# 3. Audit HTML offline for WCAG 2.1 AA / ADA & 0 third-party trackers/CDNs
python3 scripts/run_browserstack_realworld_conditions.py \
  --audit-web website_preview_v2/index.html \
  --output-dir /tmp/selfware_web_audit

# 4. Dry-run all 5 real-world BrowserStack profiles & Test Management/Percy exports (0 live uploads)
python3 scripts/run_browserstack_realworld_conditions.py \
  --dry-run \
  --output-dir /tmp/selfware_realworld_dryrun

# 5. Coordinator-only live execution (ONLY after fresh Studios #9-#10 & Fresh Styles APK/IPA are built)
# export BROWSERSTACK_USERNAME="..."
# export BROWSERSTACK_ACCESS_KEY="..."
# python3 scripts/run_browserstack_realworld_conditions.py \
#   --execute-android --execute-ios \
#   --app-apk mobile/android/SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk \
#   --test-apk mobile/android/SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk \
#   --ipa-path /tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrate-ios-arm64.ipa \
#   --runner-zip /tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip \
#   --output-dir /tmp/selfware_realworld_live
```
