# Artistic Flowy Waiting & Loading Screens (`SovereignFlowyLoadingKit`)

Selfware replaces generic progress spinners across **iOS SwiftUI**, **Android Jetpack Compose**, and **Sovereign Web** with **six calm, mathematically deterministic generative waiting canvases** tailored to each local-first waiting state.

## 1. Six Generative Waiting Canvases

| # | Style Identifier | Wire ID | Visual Signature | Waiting Context | Telemetry Budget |
|---|---|---|---|---|---|
| 1 | `auroraSilkRibbon` | `model_cold_load_hawq` | Three layered flowing OKLCH silk ribbons with luminous spines | QAT-HAWQ quantized tensor hydration | `RAM <= 800 MiB · QAT-HAWQ` |
| 2 | `inkSumiBloom` | `voice_thinking_morph` | Six translucent sumi-e ink petals blooming radially around a calligraphy ink core | FunctionGemma sculpting a micro-app from voice | `FunctionGemma · Local Voice` |
| 3 | `moltenWaxPour` | `pq_signing_attestation` | Three molten crimson/emerald/gold sealing-wax spirals converging into the concentric brass ring around the Selfware Fox silhouette | Local `ML-DSA-65` hardware enclave attestation | `ML-DSA-65 · Local Enclave` |
| 4 | `celestialOrrery` | `lean4_formal_verification` | Brass astrolabe outer & golden-ratio (`φ = 1.618...`) rings framing Fibonacci Lissajous filaments (`2:3`, `3:5`, `5:8`) with gliding orbital nodes | Lean 4 + Rust UI Oracle formal proof alignment | `Lean 4 + Rust Oracle` |
| 5 | `prismCausticWave` | `vision_ocr_sensor_dsp` | Four shimmering refractive liquid-glass light caustics sweeping across a frosted glass plane | Local Vision OCR, audio DSP, and RTL-SDR buffers | `Vision OCR / Sensor DSP` |
| 6 | `kineticPaperFold` | `app_builder_migration` | Four tactile Dieter Rams translucent vellum origami quads with diagonal fold creases unfolding smoothly into a 2×2 Bento grid | Vault migration and workspace assembly | `Vault Migration · Local FS` |

## 2. Bit-Exact Cross-Platform Architecture

All three platforms implement identical pure-value contracts and deterministic mathematical evaluators (`SovereignFlowyMath`) producing coordinates strictly bounded inside `[0.0, 1.0]`:

- **iOS SwiftUI**: `mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SovereignFlowyLoadingKit.swift`
  - Unit tests: `mobile/ios/SelfwareSubstrate/Tests/SelfwareSubstrateUITests/SovereignFlowyLoadingTests.swift`
  - Renders via 120 Hz ProMotion-capable `TimelineView(.animation(minimumInterval: 1.0 / 120.0, paused: reduceMotion))` + SwiftUI `Canvas`.
  - Adapts cleanly to `375pt` compact screens, iPad wide viewports, and `AX4` Dynamic Type (`ScrollView` wrapping, non-truncating headers/subtitles, stacked badges, `>= 44pt` Cancel target).
  - Radial canvases (`inkSumiBloom`, `moltenWaxPour`, `celestialOrrery`) project isotropically inside a centered `min(width, height)` frame so circles and petals never distort on wide displays.
- **Android Jetpack Compose**: `mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/SovereignFlowyLoadingKit.kt`
  - Unit tests: `mobile/android/SelfwareSubstrate/app/src/test/java/design/selfware/substrate/SovereignFlowyLoadingUnitTest.kt`
  - Renders via Compose `Canvas` + `rememberInfiniteTransition` (completely bypassed when `reduceMotion = true`), `FlowRow` telemetry chips, TalkBack `LiveRegionMode.Polite` progress announcements, and `>= 48.dp` Cancel touch target.
- **Sovereign Web Gallery & Pure-Python Storyboard**: `scripts/build_artistic_loading_screens_showcase.py`
  - Unit tests: `scripts/tests/test_artistic_loading_screens_showcase.py` (100% Python 3.9+ stdlib-only; verified in a bare `--without-pip` venv).
  - Generates a self-contained single-file `index.html` (`connect-src 'none'` strict CSP, zero `url(...)` references, Dark / Light / AAA theme switcher, interactive Reduce Motion toggle, honest telemetry toggle) and a pure-Python `960x640` 3×2 PNG storyboard (`loading_screens_storyboard.png`) encoded directly with `zlib` + `struct`.

## 3. Honest Telemetry & Accessibility Contracts

### Honest Progress Only (AGENTS.md Rule 3)
- `SovereignWaitingContext` NEVER fabricates `0% -> 99%` progress timers.
- A proportional progress bar is rendered **only** when finite non-negative `loadedMiB` and positive `totalMiB` are explicitly measured (`hasMeasuredByteProgress == true`).
- Otherwise, the waiting screen honestly reports `In progress · indeterminate` (optionally with real measured elapsed seconds).
- If `zeroEgressVerified == false`, the badge explicitly reports `Egress Status Unverified` rather than claiming `0 B Cloud Egress`.

### Reduce Motion & WCAG AA/AAA
- Every evaluator runs through `effectivePhase(_:reduceMotion:)`:
  - When Reduce Motion is active (`@Environment(\.accessibilityReduceMotion)` on iOS, `reduceMotion: Boolean` on Android, or `@media (prefers-reduced-motion: reduce)` / interactive toggle on Web), phase freezes deterministically at `0.25` (`reducedMotionFrozenPhase`), rendering a serene static generative artwork with **zero oscillation** and pausing animation loops.
- All six dark canvas palettes clear **WCAG AAA (`>= 7.0:1`)** for primary titles, **WCAG AA (`>= 4.5:1`)** for subtitles, and **WCAG 1.4.11 (`>= 3.0:1`)** for primary accents (verified automatically in iOS XCTest, Android JUnit, and offline Web WCAG audit).
- Web gallery passes `scripts/run_browserstack_realworld_conditions.py --audit-web ... --strict-headings` with **0 critical, 0 high, 0 moderate advisories**, **27/27 CSS contrast pairs passing across Dark/Light/AAA**, and **0 external trackers/CDNs**.

## 4. Verification Commands

```bash
# iOS SwiftUI unit tests
cd mobile/ios/SelfwareSubstrate
SELFWARE_MOBILE_LIB_DIR="$(pwd)/../../../target/release" \
  DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer \
  swift test --filter SovereignFlowyLoadingTests

# Android Jetpack Compose unit tests
cd mobile/android/SelfwareSubstrate
ANDROID_HOME=/opt/homebrew/share/android-commandlinetools \
  JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
  gradle --no-daemon testDebugUnitTest \
  --tests "design.selfware.substrate.SovereignFlowyLoadingUnitTest" \
  -Pkotlin.compiler.execution.strategy=in-process

# Sovereign Web gallery, 3x2 PNG storyboard, strict WCAG audit & bare-venv Python tests
python3 scripts/build_artistic_loading_screens_showcase.py
python3 scripts/run_browserstack_realworld_conditions.py \
  --audit-web /Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/artistic_loading_screens_showcase/index.html \
  --strict-headings \
  --output-dir /Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/artistic_loading_screens_showcase/audit
python3 -m venv --without-pip /tmp/selfware-bare-flowy-venv
/tmp/selfware-bare-flowy-venv/bin/python -m unittest discover -s scripts/tests -p "test_artistic_loading_screens_showcase.py" -v
```
