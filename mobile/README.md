# Selfware Mobile Substrate v0.9.17 (iOS 17.0+ & Android 10+ / API 29+)

**Selfware Substrate (`v0.9.17`)** is a strictly local-first, voice-guided mobile substrate that lets you create, iterate, and use personal micro-apps entirely on your own phone — with **zero cloud inference**, **zero cloud speech recognition**, **AES-256-GCM hardware-key encrypted storage**, and **one-tap atomic version rollback**.

---

## Quick-Start Testing & Sideloading

Try the full 24-widget Voice Morph loop immediately on Apple Silicon, in your terminal, on any ARM64 Android phone, or on an iPhone via Xcode / TestFlight:

### 1. Live macOS SwiftUI Preview App (Apple Silicon Metal)

Runs the real SwiftUI 24-widget Voice Morph Canvas linked directly against `libselfware_mobile.a` — executing on-device **FunctionGemma 270M + LFM3-1.7B GSQ-RCO** on Apple Metal with zero Xcode project setup:

```bash
./mobile/ios/run_macos_preview.sh
```

- Uses `SELFWARE_MODELS_DIR` (defaults to `~/Library/Application Support/selfware/boot`) for SHA-256 verified GGUF weights and `SELFWARE_VAULT_DIR` (defaults to `~/Library/Application Support/SelfwareSubstrate/vault`) for the AES-256-GCM encrypted vault.
- Pass `--build-only` to verify compilation and linking without launching the GUI, or `--release` for an optimized SwiftUI build.

### 2. Interactive Terminal Voice-Morph REPL (macOS / Linux)

Test live voice routing, streaming LFM3 micro-app synthesis, reactive `sw_mobile_dispatch_action` state updates, atomic rollback, and the Sovereign Privacy Ledger interactively in your terminal:

```bash
cargo run --release -p selfware-mobile --example voice_morph_harness -- --interactive
```

*(Omit `-- --interactive` to run the automated 3-turn end-to-end verification session.)*

### 3. 1-Command Android APK Sideload (ARM64 Android 12+ / API 31+)

Every CI run of `.github/workflows/mobile-ci.yml` compiles both `libselfware_mobile.so` and `libselfware_mobile_jni.so`, runs JVM unit tests, and publishes a ready-to-install APK artifact (`android-arm64-v8a-apk`):

```bash
# Download the latest sideloadable arm64-v8a debug APK from GitHub Actions
RUN_ID=$(gh run list --workflow mobile-ci.yml --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download "$RUN_ID" -n android-arm64-v8a-apk

# Sideload directly onto a USB-connected Android 12+ (arm64-v8a) phone
adb install -r selfware-substrate-arm64-debug.apk
```

Optional — sideload offline GGUF weights over USB while keeping **Air-Gap Hard Lock** turned ON (then tap **Scan & Load Local GGUF Weights** in the **Models** tab):

```bash
adb push functiongemma-270m-it-UD-Q6_K_XL.gguf /data/local/tmp/
adb push LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf /data/local/tmp/
adb shell 'run-as design.selfware.substrate mkdir -p no_backup/models && \
  run-as design.selfware.substrate cp /data/local/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf no_backup/models/ && \
  run-as design.selfware.substrate cp /data/local/tmp/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf no_backup/models/ && \
  rm -f /data/local/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf /data/local/tmp/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf'
```

### 4. 1-Click iPhone Xcode / TestFlight Build (iOS 17.0+)

`mobile/ios/SelfwareSubstrateApp/project.yml` (`MARKETING_VERSION = "0.9.17"`, `IPHONEOS_DEPLOYMENT_TARGET = "17.0"`) generates a ready-to-sign Xcode project linking `SelfwareCore.xcframework` and the `SelfwareSubstrate` Swift package:

```bash
# Option A: Download pre-built SelfwareCore.xcframework + SelfwareSubstrate.xcodeproj from CI
RUN_ID=$(gh run list --workflow mobile-ci.yml --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download "$RUN_ID" -n SelfwareCore-xcframework -D /tmp/selfware-ios
mkdir -p mobile/ios/SelfwareSubstrateApp/Frameworks
cp -R /tmp/selfware-ios/build/SelfwareCore.xcframework mobile/ios/SelfwareSubstrateApp/Frameworks/

# Option B: Generate locally after building build/SelfwareCore.xcframework (Section 2.1)
brew list xcodegen >/dev/null 2>&1 || brew install xcodegen
xcodegen generate \
  --spec mobile/ios/SelfwareSubstrateApp/project.yml \
  --project mobile/ios/SelfwareSubstrateApp

# Open in Xcode -> pick your Apple Team under Signing & Capabilities -> ⌘R (iPhone) or Product > Archive (TestFlight)
open mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj
```

---

## 1. Architecture of the Self-Building Voice-Guided Substrate

```
┌────────────────────────────────────────────────────────────────────────────┐
│ Native UI Shell (120 Hz SwiftUI on iOS 17+ / Jetpack Compose on Android 12+)│
│  • Hero Voice Morph Canvas ("Speak to become any app") + Voice Morph Orb   │
│  • 100% On-Device Speech (Apple Speech requiresOnDeviceRecognition=true /  │
│    Android API 31+ createOnDeviceSpeechRecognizer) — fails CLOSED if absent│
│  • Native 24-Widget Declarative Renderer (15 base + 9 interactive:         │
│    TabGroup, Slider, ProgressBar, BarChart, Checklist, NumberInput,        │
│    SegmentedControl, DatePicker, SearchBar) + dynamic accent_hex morphing  │
│    — ZERO WebView, ZERO JIT/eval                                           │
│  • Live Privacy Ledger (Cloud Bytes Sent: 0 B + OS TrafficStats check)     │
│  • OS Lifecycle Hooks (ScenePhase / MemoryWarning / Thermal / onTrimMemory)│
└───────────────────────────┬────────────────────────────────────────────────┘
                            │  Stable C99 ABI (137 exports in selfware_mobile.h) / JNI (99 exports)
                            ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ Rust Core (`crates/selfware-mobile`, release `v0.9.17`)                    │
│  • Voice Intent Router: FunctionGemma 270M (`UD-Q6_K_XL`, 18L 5:1 SWA)     │
│  • Micro-App Builder:   LFM3-1.7B GSQ-RCO (`IQ4_XS_RCO`, 24L Hybrid)       │
│  • Live Voice Morph Loop (`sw_mobile_load_models`, `sw_mobile_voice_command`│
│    -> streaming token morph -> `sw_mobile_dispatch_action` RenderedAppState)│
│  • Lock-Free `Arc` FFI Handle Registry + Cooperative Cancellation (`MS1`)  │
│  • FD-Bound `O_NOFOLLOW` SHA-256 Model Verify-and-Load (`MS6`)             │
│  • 4-bit `RotatedQ4_0` GPU KV Cache (normalized Sylvester FWHT, 18B/32-el) │
│  • AES-256-GCM Vault + OS `flock` (`LOCK_SH`/`LOCK_EX`) & CAS Fencing (`MS7`)│
│  • Atomic Versioned Snapshots (`sw_mobile_rollback_micro_app`)             │
│  • `AirGapPolicyController` Quiescence + Pinned-IP PQ LAN Airlock (`MS2-4`)│
└────────────────────────────────────────────────────────────────────────────┘
```

### C-ABI & JNI Surface (`crates/selfware-mobile/include/selfware_mobile.h` & `selfware_jni.c`)

Both native shells bind to the verified **`137`-symbol C99 ABI (`sw_mobile_*`)** declared in `crates/selfware-mobile/include/selfware_mobile.h` (mirrored byte-for-byte in `mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h` and exported 1:1 by `crates/selfware-mobile/src/ffi.rs`), with **`99` `JNIEXPORT` bridge functions (`Java_design_selfware_substrate_bridge_SelfwareCoreJni_*`)** in `mobile/android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c`. Core lifecycle and Voice Morph entrypoints include:

| Symbol | Role |
|---|---|
| `sw_mobile_init(vault_dir_utf8, device_key_32, device_key_len, privacy_mode)` | Initializes a `SwMobileHandle*` runtime with the sandbox vault directory, 32-byte Keychain/StrongBox AES-256-GCM key (`SW_MOBILE_KEY_LEN = 32`), and `privacy_mode` (`0 = SovereignDeviceOnly`, `1 = AllowPrivateLanPairing`). |
| `sw_mobile_probe_device_json(SwMobileHandle*)` | Reports measured device RAM, recommended mobile model tier, 4-bit `RotatedQ4_0` KV context cap, compute backend, and lifecycle posture as JSON. |
| `sw_mobile_load_models(SwMobileHandle*, models_dir_utf8)` | Discovers, SHA-256 verifies, and loads on-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO GGUF weights from `models_dir_utf8`, returning `{ ok, models_dir, router_ready, builder_ready, backend, kv_precision, verified_models, memory_mode }`. Auto-invoked on launch and immediately after any weight finishes downloading. |
| `sw_mobile_voice_command(handle, transcript_utf8, active_app_id_utf8, on_token, user_data)` | End-to-end on-device Voice Morph loop: routes `transcript_utf8` with FunctionGemma 270M, streams LFM3-1.7B GSQ-RCO synthesis tokens via `SwMobileTokenCallback`, updates the encrypted vault, and returns `{ ok, inference_mode, tool_name, spoken_reply, active_app_id, bundle?, rendered_state?, privacy_ledger?, timings_ms? }`. Reports `inference_mode` honestly as `"neural_live"` or `"offline_deterministic"`. |
| `sw_mobile_dispatch_action(handle, app_id_utf8, action_payload_json_utf8)` | Executes native interactive widget actions (`{ action_id, inputs, search_query?, active_tab? }`) against the encrypted micro-app store and returns `{ ok, app_id, action_id, rendered_state, spoken_reply?, export_path? }` for instant 120 Hz UI state refresh and offline TTS feedback. |
| `sw_mobile_route_voice_intent(SwMobileHandle*, transcript_utf8)` | Routes a local speech transcript via FunctionGemma 270M (`tool_choice = "required"`) into one of the 7 mobile tools and returns the routed command JSON. |
| `sw_mobile_build_or_edit_micro_app(handle, prompt_utf8, target_app_id_utf8, neural_bundle_json_utf8, on_token, user_data)` | Streams UTF-8 token chunks via `SwMobileTokenCallback` to synthesize or update a validated declarative `MicroAppBundle` stored atomically in the encrypted vault with pre-mutation rollback snapshots. |
| `sw_mobile_list_micro_apps_json(SwMobileHandle*)` / `sw_mobile_get_micro_app_json(SwMobileHandle*, app_id_utf8)` | Reads encrypted micro-app summaries, `manifest.swl`, private `data.enc`, live `rendered_state`, and declarative 24-widget trees (`ui_tree`). |
| `sw_mobile_rollback_micro_app(SwMobileHandle*, app_id_utf8, target_version)` | Atomically reverts a micro-app to its previous snapshot (`target_version == 0`) or a specific immutable snapshot version (`target_version > 0`). |
| `sw_mobile_privacy_ledger_json(SwMobileHandle*)` | Returns real-time egress counters (`cloud_bytes_sent`, `lan_bytes_sent`, `egress_blocks`), `on_device_voice_only`, and SHA-256 verified weights (`verified_models`). |
| `sw_mobile_on_lifecycle_event(SwMobileHandle*, uint32_t event_code)` | Handles `0=Foreground`, `1=Background` (pauses Metal GPU submission / flushes KV), `2=MemoryWarning` (trims KV cache & unloads heavy builder weights before Jetsam/LMK kill), and `3=ThermalChange`. Returns `0` on success, `-1` on error. |
| `sw_mobile_free_string(char*)` / `sw_mobile_destroy(SwMobileHandle*)` | Deterministic ownership cleanup for all Rust-allocated UTF-8 strings and zeroized engine handles. |

### 24 Pre-Compiled Native Interactive Widgets & Live Morphing Loop

Both SwiftUI (`SubstrateRendererView.swift`) and Material 3 Jetpack Compose (`SubstrateRenderer.kt`) render **24 strictly declarative, pre-compiled native widgets** at 120 Hz:

- **15 Base Widgets**: `VStack`, `HStack`, `Card`, `Text`, `Markdown`, `Metric`, `LineChart`, `List`, `Table`, `Form`, `TextInput`, `Toggle`, `Button`, `Timer`, `VoicePromptButton`.
- **9 Phase 4 Interactive Widgets**: `TabGroup` (multi-tab switcher), `Slider` (min/max/step + live unit readout), `ProgressBar` (goal & custom `accent_hex`), `BarChart` (collection-backed native Path/Canvas bars), `Checklist` (tap-to-toggle + inline quick-add), `NumberInput` (numeric field + `-`/`+` steppers), `SegmentedControl` (iOS `.segmented` Picker / Compose `SingleChoiceSegmentedButtonRow`), `DatePicker` (date or date+time ISO-8601), and `SearchBar` (live collection filtering + search action dispatch).
- **Dynamic Accent Morphing**: Each `MicroAppBundle` and `RenderedAppState` can carry an optional `accent_hex` (`#RRGGBB`, safely falling back to Selfware Amber `#E07A24`) so the app's accent color morphs immediately on voice command.
- **Voice Morph Loop**:
  1. Launch (or post-download) calls `sw_mobile_load_models(handle, models_dir)` to verify and load FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights.
  2. Tapping the floating **Voice Morph Orb** (or any example chip on the *"Speak to become any app"* canvas) invokes `sw_mobile_voice_command`, streaming LFM3 tokens into the live morph banner, rendering the resulting 24-widget app + `RenderedAppState`, displaying an honest **`Neural Live`** vs **`Offline Deterministic`** badge, speaking `spoken_reply` via offline TTS, and offering 1-tap **Undo / Rollback**.
  3. Every interactive control (`Button`, `Form`, `Checklist`, `Slider`, `SegmentedControl`, `Timer`, `SearchBar`, `TabGroup`) dispatches directly to `sw_mobile_dispatch_action`, updating `RenderedAppState` in place with zero cloud egress.

### Animated Mascot Phi (Φ) — Parametric Fox, 12 Moods & 10-Viseme Lip-Sync

Both native apps embed **Phi (Φ) the Fox** as a 100% native vector companion rendered at 120 Hz — [`PhiMascotView.swift`](ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/PhiMascotView.swift) (SwiftUI `Canvas`/`Path` on iOS 17+ and macOS 14+) and [`PhiMascot.kt`](android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/PhiMascot.kt) (Jetpack Compose `Canvas` on Android 12+) — with **zero WebView, zero video assets, and zero network calls**:

- **Parametric Fox Geometry (ported verbatim from [`src/evolve/web/phi/phi_fox.js`](../src/evolve/web/phi/phi_fox.js))**:
  - **Body**: seated superellipse `|x/a|^n + |(y - 0.55)/b|^n = 1` (`softness` `n ∈ [2.0, 3.2]`, rest `2.4`).
  - **Head**: symmetric tapered oval with mirrored Gaussian ear peaks (`ears ∈ [0.62, 1.04]`, rest `0.82`) plus peak-anchored inner-ear patches.
  - **Tail**: inward golden spiral whose centerline radius shrinks by `φ = (1 + √5) / 2` every quarter turn (`curl ∈ [0.78, 1.18]`, rest `1.0`) with a cream tip (`u ∈ [0.70, 1.0]`).
  - **Canonical Palette**: fur `#D4A373`, shade `#B98A5E`, tail `#B87333`, cream `#FFF2DF`, ink `#241B16`, sage `#8F9779`, and spark `#E8C468`.
- **12 Canonical Moods (aligned with [`src/evolve/web/phi/phi_expression.js`](../src/evolve/web/phi/phi_expression.js))**:
  - `greeting` (*Hello*), `thinking` (*Thinking*), `working` (*Working*), `success` (*Bloom*), `error` (*Concerned*), `idle` (*Resting*), `curious` (*Inspect*), `evolve` (*Evolve*), `flow` (*Flow*), `guard` (*Guarded*), `spark` (*Eureka*), and `sleep` (*Dormant*).
  - Each mood smoothly interpolates facial parameters (brow angle/lift/asymmetry, eyelid openness, happy eye arcs, pupil scale, ear tilt, smile curve, tail sway energy, accent color, and head-space accessories such as thought bubbles, sprout, reticle, `Φ` glyph, speedlines, air-gap shield, sparkles, or `Z`s).
- **10 Preston Blair Lip-Sync Visemes Synced to On-Device TTS (aligned with [`phi_rig.js`](../src/evolve/web/phi/phi_rig.js) & [`phi_viseme.js`](../src/evolve/web/phi/phi_viseme.js))**:
  - `rest` (closed neutral), `mbp` (M/B/P bilabial closure), `fv` (F/V labiodental), `l_th` (L/TH/DH lingual-dental), `wq` (W/Q tight pucker), `ai` (A/I/AY/AW open jaw), `e` (E/EE/EH/IH wide smile), `o` (O/OH/OW/AO open round), `u` (U/OO/UW pursed round), and `etc` (alveolar/velar consonants).
  - Driven locally in real time by on-device speech synthesis (`AVSpeechSynthesizer` on iOS/macOS SwiftUI and Android `TextToSpeech` `UtteranceProgressListener` on Jetpack Compose) using the shared 9-parameter continuous mouth topology (lip outline, cavity, teeth, and tongue) so interrupted utterances never snap or pop.

### P0 / P1 Hardened Mobile Security & Artifact-Bound Evidence Guarantees (`v0.9.17`)

Every `v0.9.17` mobile build enforces the formally verified `MS1..MS8` invariants (`formal/MobileSubstrateP0P1SafetyInvariants.lean`):

- **Lock-Free `Arc` FFI Handles & Cooperative Cancellation (`MS1`)**: `LIVE_HANDLES` manages reference-counted `Arc<SwMobileHandleInner>` instances paired with `Arc<AtomicBool>` cancellation flags so concurrent UI actions, token-stream callbacks, OS memory/background hooks, and `sw_mobile_destroy` never contend on a global handle mutex or dereference freed pointers.
- **`AirGapPolicyController` Transfer Quiescence & Honest Telemetry (`MS2`)**: Engaging Air-Gap Hard Lock (`PrivacyMode::SovereignDeviceOnly`) synchronously cancels and quiesces in-flight weight downloads and clears LAN pairing state before sealing; iOS privacy badges report OS per-UID TX bytes honestly as `UNMEASURED (No iOS UID API)` (never an unverified green badge), and simulator biometric hooks report `Simulated (matched)` rather than hardware `Face ID`.
- **Transactional Nonce + Hardware-Enclave Signed Remote Approvals (`MS3`)**: Control-plane diff and shell approvals bind single-use monotonic nonces, canonical payload SHA-256 digests, and Secure Enclave / Android StrongBox signatures, rejecting remote YOLO mode switches (`HTTP 403`) and unsigned or replayed approvals fail-closed.
- **Resolved-IP Pinned Authenticated LAN Channel (`MS4`)**: Private RFC-1918 LAN pairing pins the validated resolved peer IP + port alongside mutual TLS / PQ SAS session identity (`ML-KEM-768` + `X25519` / `ML-DSA-65`), eliminating DNS-rebinding TOCTOU windows, cloud IMDS link-local probes (`169.254.169.254`), and cleartext fallbacks.
- **FD-Bound `O_NOFOLLOW` Model Verify-and-Load (`MS6`)**: On-device GGUF/ONNX weights are opened with `O_NOFOLLOW`, SHA-256 verified directly over the open file descriptor (`open_and_verify_pinned_model_fd`), and mapped without path re-resolution (`Neural Live` mode is blocked unless FD-bound digest verification succeeds).
- **Vault OS `flock` & CAS Version Fencing (`MS7`)**: Encrypted `SWMV` AES-256-GCM vault operations coordinate through advisory OS file locks (`<vault_root>/.vault.lock` via `VaultFlockGuard` `LOCK_SH` / `LOCK_EX`), `O_NOFOLLOW` file opens, and compare-and-swap (`CAS`) version fencing across concurrent mutations and rollbacks.
- **Artifact-Hash-Bound Release & CI Evidence (`MS8` / `P1 #9`)**: [`scripts/verify_mobile_artifact_bound_evidence.py`](../scripts/verify_mobile_artifact_bound_evidence.py) verifies byte-identical C99 headers, `137` C99 / `99` JNI export parity, `v0.9.17` version alignment, `iOS 17.0+` deployment targets, and fail-closed SHA-256 receipt binding across `.apk`, `androidTest.apk`, `.ipa`, and `.xcframework` artifacts.

### Directory Layout

- `mobile/ios/SelfwareSubstrate/` — Swift 5.9+ / SwiftUI iOS 17.0+ & macOS 14+ Swift Package (`CSelfwareMobile`, `SelfwareCoreBridge`, `SelfwareSubstrateUI` including `PhiMascotView.swift`, `SelfwareSubstrateMacApp`, `SelfwareSubstrateUITests`).
- `mobile/ios/SelfwareSubstrateApp/` — XcodeGen iOS 17.0+ App wrapper (`project.yml` @ `MARKETING_VERSION = "0.9.17"`, `Info.plist`, `Sources/AppEntry.swift`, `SelfwareSubstrateTests`, `UITests/SelfwareSubstrateUITests.swift`) linking `SelfwareCore.xcframework` for 1-click Xcode, iOS Simulator XCTest/XCUITest, & TestFlight builds.
- `mobile/ios/run_macos_preview.sh` — One-command Apple Silicon Metal live preview launcher.
- `mobile/android/SelfwareSubstrate/` — Gradle KTS / Kotlin / Material 3 Jetpack Compose Android app (`versionName = "0.9.17"`, `minSdk = 29`, `targetSdk = 35`, `arm64-v8a`, including `PhiMascot.kt`) + CMake C99 JNI shim (`app/src/main/cpp/selfware_jni.c` -> `99`-symbol `libselfware_mobile_jni.so`, auto-skipped when a prebuilt `.so` is already staged in `jniLibs/arm64-v8a/`).
- `scripts/mobile_simulator_validation.sh` — Standard 5-Stage Simulator & Physical-Device Validation Suite (Rust Core, macOS SwiftUI Preview, iOS Simulator/iPhone S1–S3, Android Emulator/Device S1–S3, and structured JSON/Markdown reporting).
- `scripts/verify_mobile_artifact_bound_evidence.py` — Pure-stdlib repo contract & `MS8` artifact-hash-bound CI/release receipt verifier (`137` C99 exports, `99` JNI exports, `v0.9.17` version parity, `iOS 17.0+` target check, and `.apk` / `androidTest.apk` / `.ipa` / `.xcframework` SHA-256 receipt binding).
- `.github/workflows/mobile-ci.yml` — Automated repo contract & ABI parity gate, Rust host tests + validation script syntax check, iOS `SelfwareCore.xcframework` + SwiftPM `swift test` + XcodeGen `.xcodeproj` + `SelfwareSubstrateTests`, and Android `arm64-v8a` `libselfware_mobile.so` + `99`-symbol `libselfware_mobile_jni.so` + JVM unit tests + connected Android emulator instrumentation job bound to SHA-256 digests of the built `.apk`, `androidTest.apk`, and `.xcframework`.

---

## 2. Exact Build Commands

### 2.1 iOS (`SelfwareCore.xcframework` + SwiftPM / Xcode)

Prerequisites: macOS 14+, Xcode 15+, Rust stable with iOS targets.

```bash
# 1. Install Apple Silicon iOS device & simulator Rust targets
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

# 2. Build the Rust static libraries
cargo build --release -p selfware-mobile --target aarch64-apple-ios
cargo build --release -p selfware-mobile --target aarch64-apple-ios-sim

# 3. Stage the C header + modulemap and create SelfwareCore.xcframework
mkdir -p build/ios-headers
cp crates/selfware-mobile/include/selfware_mobile.h build/ios-headers/selfware_mobile.h
cat <<'EOF' > build/ios-headers/module.modulemap
module CSelfwareMobile {
    header "selfware_mobile.h"
    export *
}
EOF

rm -rf build/SelfwareCore.xcframework
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libselfware_mobile.a \
  -headers build/ios-headers \
  -library target/aarch64-apple-ios-sim/release/libselfware_mobile.a \
  -headers build/ios-headers \
  -output build/SelfwareCore.xcframework

# 4. Build the SwiftPM package and generate the Xcode iOS App project via XcodeGen
(cd mobile/ios/SelfwareSubstrate && swift build)
mkdir -p mobile/ios/SelfwareSubstrateApp/Frameworks
cp -R build/SelfwareCore.xcframework mobile/ios/SelfwareSubstrateApp/Frameworks/
xcodegen generate \
  --spec mobile/ios/SelfwareSubstrateApp/project.yml \
  --project mobile/ios/SelfwareSubstrateApp
open mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj
```

### 2.2 Android (`cargo-ndk` + Gradle `arm64-v8a`)

Prerequisites: Rust stable, `cargo-ndk`, Android SDK 35 + NDK r26+, JDK 17, Gradle 8.10.2.

```bash
# 1. Install Android arm64 target and cargo-ndk
rustup target add aarch64-linux-android
cargo install cargo-ndk --locked

# 2. Compile libselfware_mobile.so directly into jniLibs/arm64-v8a
cargo ndk \
  -t arm64-v8a \
  -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs \
  build --release -p selfware-mobile

# 3. Verify ELF64 AArch64 binary header
readelf -h mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so \
  | grep -E "Class:|Machine:"

# 4. Run JVM unit tests and build the sideloadable arm64-v8a debug APK
#    (Gradle runs CMake to build libselfware_mobile_jni.so automatically unless a prebuilt
#    libselfware_mobile_jni.so is already staged in jniLibs/arm64-v8a/ or -PskipCmakeJni=true is passed.)
cd mobile/android/SelfwareSubstrate
gradle :app:testDebugUnitTest :app:assembleDebug
# Output APK: app/build/outputs/apk/debug/app-debug.apk
```

### 2.3 Runnable Host Voice Morph Harness (macOS / Linux)

Test the full FunctionGemma 270M + LFM3-1.7B GSQ-RCO Voice Morph loop, action dispatch (`RenderedAppState`), and encrypted rollback directly from the command line without an emulator:

```bash
# Automated 3-turn verification session
cargo run --release -p selfware-mobile --example voice_morph_harness

# Interactive voice-morph REPL
cargo run --release -p selfware-mobile --example voice_morph_harness -- --interactive
```

### 2.4 Standard Simulator & Physical-Device Validation Suite

[`scripts/mobile_simulator_validation.sh`](../scripts/mobile_simulator_validation.sh) runs the repeatable **5-Stage Mobile Validation Suite (S1–S5)** across Rust Core, macOS SwiftUI Preview, iOS Simulator / Physical iPhone, and Android Emulator / Physical Android Phone. It auto-discovers `DEVELOPER_DIR` (`/Applications/Xcode.app/Contents/Developer`) and `ANDROID_HOME` (`/opt/homebrew/share/android-commandlinetools` or `~/Library/Android/sdk`), cleans up any temporary XcodeGen/SwiftPM outputs and emulators it started (unless `--keep-emulators` is passed), and reports every stage honestly as `PASS`, `FAIL`, or `SKIP (tool/device absent)` in both `mobile_validation_report.json` and `mobile_validation_report.md`:

| Stage | Flag | What Is Verified |
|---|---|---|
| **Stage 1 — Rust Core** | `--rust` | `cargo test -p selfware-mobile` with exact pass/fail count and measured latency. |
| **Stage 2 — macOS SwiftUI Preview** | `--macos` | `mobile/ios/run_macos_preview.sh --build-only` static link against `libselfware_mobile.a` + `Metal.framework` (cleans `.build/`). |
| **Stage 3 — iOS Simulator / Device (S1–S3)** | `--ios` | **S1:** Build/stage `SelfwareCore.xcframework` + XcodeGen. **S2:** Boot target simulator (prefers booted simulator, then `iPhone 17 Pro`, then newest iPhone) and run `xcodebuild test` (`SelfwareSubstrateTests`). **S3:** Install & launch `design.selfware.substrate`, confirm 4s zero-crash PID liveness, capture `ios_simulator_phi.png`. |
| **Stage 4 — Android Emulator / Device (S1–S3)** | `--android` | **S1:** `gradle :app:testDebugUnitTest` (if SDK 35 present) and verify `lib/arm64-v8a/libselfware_mobile.so` + `libselfware_mobile_jni.so` in APK. **S2:** Attach USB device or boot `TestAVD` until `sys.boot_completed=1`. **S3:** `adb install -r`, run `connectedDebugAndroidTest` (when available) + launch `.MainActivity`, confirm 5s zero-crash PID + zero `FATAL EXCEPTION`/`UnsatisfiedLinkError` in logcat, capture `android_emulator_phi.png`, and audit zero plaintext vault leaks (`SWMV` AES-256-GCM). |
| **Stage 5 — Structured Report** | *(always)* | Emits `mobile_validation_report.json` and `mobile_validation_report.md` inside `--artifacts-dir` (default `./target/mobile-validation-artifacts`) and exits non-zero if any executed stage fails. |

#### Run on Simulators Right Now

```bash
# Full 5-stage suite on local macOS + iOS Simulator + Android AVD
./scripts/mobile_simulator_validation.sh --all

# Pass a CI-downloaded Android APK and keep simulators open for visual inspection
./scripts/mobile_simulator_validation.sh --all \
  --apk selfware-substrate-arm64-debug.apk \
  --keep-emulators
```

#### Run on Physical USB iPhone & Android Devices

```bash
# 1. Real USB-connected iPhone (discover UDID via `xcrun xctrace list devices`)
./scripts/mobile_simulator_validation.sh --ios --ios-udid <udid>

# 2. Real USB-connected Android 12+ (arm64-v8a) phone (discover serial via `adb devices`)
./scripts/mobile_simulator_validation.sh --android \
  --android-serial <serial> \
  --apk selfware-substrate-arm64-debug.apk
```

Artifacts (`ios_simulator_phi.png`, `android_emulator_phi.png`, `mobile_validation_report.json`, `mobile_validation_report.md`, and stage logs) are written strictly under `--artifacts-dir` (default `./target/mobile-validation-artifacts`) so tracked source directories stay clean.

---

## 3. Memory Budgets: GSQ-RCO (`IQ4_XS_RCO`) + 4-Bit `RotatedQ4_0` KV + FunctionGemma 270M

Selfware's mobile cohort pairs two ultra-compact architectures defined in [`src/engine/gguf_preflight.rs`](../src/engine/gguf_preflight.rs) and accelerated with 4-bit `RotatedQ4_0` GPU KV kernels in [`src/engine/gpu_metal.rs`](../src/engine/gpu_metal.rs):

1. **Tier 1 Router — `functiongemma-270m-it-UD-Q6_K_XL.gguf`** (`286,162,144` bytes / ~273 MiB, pinned SHA-256 `906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759`)
   - 18 layers, 5:1 sliding-window attention (15 SWA + 3 Full layers).
   - Classifies voice transcripts into the 7 bounded mobile tools (`tool_choice = "required"`) in milliseconds.
2. **Tier 2 Micro-App Builder — `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`** (`999,984,736` bytes / ~954 MiB, pinned SHA-256 `e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f`)
   - 24-layer LiquidAI LFM3 hybrid split: 6 Full GQA + 5 SWA (`w = 256`) + 13 ShortConv layers (ShortConv layers allocate **0** attention KV bytes!).
   - Flagship 8 GB+ phones can optionally upgrade to `LFM3-1.7B-GSQ-Q6_K_SLQ.gguf` (`1,587,721,664` bytes / ~1.48 GiB, pinned SHA-256 `9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506`).
3. **4-Bit `RotatedQ4_0` GPU KV Cache**
   - Uses a normalized Sylvester Fast Walsh-Hadamard Transform (FWHT) before symmetric Q4_0 block packing (`ceil(head_dim / 32) * 18` bytes per head vector vs `head_dim * 2` bytes for F16 — **3.56x smaller KV footprint**).

### Measured RAM Envelopes by Device Class

| Phone RAM | Typical OS App Ceiling (iOS Jetsam / Android LMK) | Resident Cohort Mode | KV Precision & Context | Estimated Peak RSS |
|---|---|---|---|---|
| **4 GB** | ~1.8–2.1 GiB | Single-resident swap (FunctionGemma routes, unloads -> LFM3-1.7B builds) | `RotatedQ4_0` @ **2,048 tokens** (~18 MiB KV) | ~1.35 GiB |
| **6 GB** | ~3.0–3.5 GiB | Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO | `RotatedQ4_0` @ **4,096 tokens** (~36 MiB KV) | ~1.75 GiB |
| **8 GB** | ~4.5–5.5 GiB | Co-resident + full Metal/Vulkan scratch headroom | `RotatedQ4_0` @ **8,192 tokens** (~72 MiB KV) | ~1.95 GiB |
| **16 GB** | ~9.0+ GiB | Co-resident + extended multi-app context | `RotatedQ4_0` @ **16,384 tokens** (~144 MiB KV) | ~2.20 GiB |

When iOS fires `UIApplication.didReceiveMemoryWarningNotification` or Android invokes `ComponentCallbacks2.onTrimMemory(TRIM_MEMORY_RUNNING_LOW+)`, the native shell immediately calls `sw_mobile_on_lifecycle_event(h, 2)` (`SW_MOBILE_EVENT_MEMORY_WARNING`) so Rust evicts inactive KV slots and releases transient buffers before the OS can terminate the process. On `.background` / `onStop()`, `sw_mobile_on_lifecycle_event(h, 1)` (`SW_MOBILE_EVENT_BACKGROUND`) drains and pauses GPU command queues cleanly.

---

## 4. App Store Guideline 2.5.2 & Google Play Policy Compliance

Both Apple App Store Review Guideline **2.5.2** (prohibiting downloading or executing unreviewed native code/interpreters that alter app behavior outside WebKit) and Google Play's **Device and Network Abuse / Malicious Behavior** policies strictly forbid apps from dynamically compiling or executing downloaded executable code.

Selfware Substrate is architected to comply by construction:

1. **Zero Executable Code Generation or JIT**: Micro-apps are **pure declarative JSON data** (`ui.json` containing only the 24 static `UiNodeKind` enum variants) plus an AES-256 encrypted key-value state dictionary. No Swift, Kotlin, WebAssembly, JavaScript, Python, or native machine code is ever generated, downloaded, or `eval()`'d.
2. **Pre-Compiled Native Widget Set**: Every widget (`VStack`, `HStack`, `Card`, `Text`, `Markdown`, `Metric`, `LineChart`, `List`, `Table`, `Form`, `TextInput`, `Toggle`, `Button`, `Timer`, `VoicePromptButton`, `TabGroup`, `Slider`, `ProgressBar`, `BarChart`, `Checklist`, `NumberInput`, `SegmentedControl`, `DatePicker`, `SearchBar`) is statically compiled into the signed iOS/Android binary at submission time and bounded by a hard recursion depth limit (`MAX_RENDER_DEPTH = 24`).
3. **No Remote Micro-App Store**: Micro-apps are created strictly by the device owner on their own hardware and stored locally inside the backup-excluded encrypted vault (`isExcludedFromBackup = true` on iOS; `allowBackup="false"` + `data_extraction_rules.xml` on Android).
4. **Honest Permission Minimization**:
   - iOS: Microphone + On-Device Speech Recognition (`requiresOnDeviceRecognition = true`) only. No ATT, no IDFA, no background location, no analytics SDKs.
   - Android: `RECORD_AUDIO` (+ `INTERNET` strictly gated behind explicit user opt-in for GGUF model download or local RFC-1918 LAN pairing, with `com.google.android.gms.permission.AD_ID` explicitly stripped via `tools:node="remove"`).

---

## 5. Airplane-Mode 0-Byte Egress Privacy Verification Protocol

You can independently audit Selfware's zero-egress claim without trusting any marketing badge:

### Step 1 — Install & Verify Weights
1. Install `functiongemma-270m-it-UD-Q6_K_XL.gguf` and `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` via the **Models** tab (or sideload via Finder/Files/AirDrop on iOS or `adb push` into `noBackupFilesDir/models` on Android).
2. Confirm both weights display `SHA-256 VERIFIED` in the **Privacy** tab.

### Step 2 — Lock Air-Gap & Enable Airplane Mode
1. Enable **Air-Gap Hard Lock** (`PrivacyMode = SovereignDeviceOnly (0)`) in the **Privacy** tab.
2. Turn on **Airplane Mode** (Wi-Fi OFF, Cellular OFF, Bluetooth OFF).
3. Force-quit and relaunch **Selfware Substrate** so OS per-UID counters start cleanly.

### Step 3 — Run End-to-End Voice Build & Rollback Offline
1. Tap the microphone and speak: *"Create a daily hydration tracker with a metric card, a 7-day line chart, and a 25-minute reminder timer."*
2. Confirm:
   - On-device speech transcribes locally (or fails closed with an explicit privacy message if offline dictation assets are not installed — never silently contacting Apple/Google servers).
   - FunctionGemma 270M routes the intent and LFM3-1.7B builds `v1` of the declarative `ui.json` bundle.
   - Speak a second edit (*"Add a toggle for evening reminders"*) -> upgrades to `v2`.
   - Tap **Undo / Rollback Version** -> atomically restores `v1`.

### Step 4 — Verify 0-Byte Egress at Both Rust and OS Layers
- **In-App Privacy Ledger**: Verify `Cloud Bytes Sent: 0 B`, `Private LAN Bytes Sent: 0 B`, and status `AIR-GAP VERIFIED`.
- **Android OS Kernel Verification**:
  - In **Privacy** tab, confirm `OS UID TX Bytes (TrafficStats): 0 B`.
  - From host machine over USB:
    ```bash
    APP_UID=$(adb shell dumpsys package design.selfware.substrate | grep userId= | head -n1 | cut -d= -f2)
    adb shell dumpsys netstats detail | grep -A 4 "uid=$APP_UID"
    ```
    Confirm `tb=0` (total transmitted bytes = 0) across the entire offline session.
- **iOS OS Verification**:
  - Open **iOS Settings -> Privacy & Security -> App Privacy Report -> App Network Activity** and confirm **0 domains contacted** by Selfware Substrate while Air-Gap Hard Lock is enabled.
