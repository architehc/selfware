# Selfware Mobile Substrate (iOS & Android)

**Selfware Substrate** is a strictly local-first, voice-guided mobile substrate that lets you create, iterate, and use personal micro-apps entirely on your own phone — with **zero cloud inference**, **zero cloud speech recognition**, **AES-256 hardware-key encrypted storage**, and **one-tap atomic version rollback**.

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
                            │  Stable C99 ABI (selfware_mobile.h) / JNI
                            ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ Rust Core (`crates/selfware-mobile`)                                       │
│  • Voice Intent Router: FunctionGemma 270M (`UD-Q6_K_XL`, 18L 5:1 SWA)     │
│  • Micro-App Builder:   LFM3-1.7B GSQ-RCO (`IQ4_XS_RCO`, 24L Hybrid)       │
│  • Live Voice Morph Loop (`sw_mobile_load_models`, `sw_mobile_voice_command`│
│    -> streaming token morph -> `sw_mobile_dispatch_action` RenderedAppState)│
│  • 4-bit `RotatedQ4_0` GPU KV Cache (normalized Sylvester FWHT, 18B/32-el) │
│  • AES-256-GCM Encrypted Micro-App Vault (Keychain / StrongBox 32B key)    │
│  • Atomic Versioned Snapshots (`sw_mobile_rollback_micro_app`)             │
│  • Sovereign Privacy Ledger (`SovereignDeviceOnly` Air-Gap Hard Lock)      │
└────────────────────────────────────────────────────────────────────────────┘
```

### C-ABI Surface (`crates/selfware-mobile/include/selfware_mobile.h`)

Both native apps bind to the exact same 14-symbol C99 ABI contract:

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

### Directory Layout

- `mobile/ios/SelfwareSubstrate/` — Swift 5.9+ / SwiftUI iOS 17+ Swift Package (`CSelfwareMobile`, `SelfwareCoreBridge`, `SelfwareSubstrateUI`, `SelfwareSubstrateUITests`).
- `mobile/android/SelfwareSubstrate/` — Gradle KTS / Kotlin / Material 3 Jetpack Compose Android app (`minSdk = 31`, `targetSdk = 35`, `arm64-v8a`) + CMake C99 JNI shim (`app/src/main/cpp/selfware_jni.c` -> `libselfware_mobile_jni.so`).
- `.github/workflows/mobile-ci.yml` — Automated Rust host tests, iOS `SelfwareCore.xcframework` packaging, and Android `arm64-v8a` `libselfware_mobile.so` + `libselfware_mobile_jni.so` ELF & JNI symbol verification.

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

# 4. Open or link inside Xcode
#    Add `mobile/ios/SelfwareSubstrate` as a local Swift Package, link
#    `build/SelfwareCore.xcframework`, and define `SELFWARE_IOS_APP_ENTRY` in
#    Swift Compiler Active Compilation Conditions for the iOS App target.
cd mobile/ios/SelfwareSubstrate
swift build
```

### 2.2 Android (`cargo-ndk` + Gradle `arm64-v8a`)

Prerequisites: Rust stable, `cargo-ndk`, Android SDK 35 + NDK r26+, JDK 17.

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

# 4. Build the Jetpack Compose APK (Gradle CMake also compiles libselfware_mobile_jni.so) / run JVM unit tests
cd mobile/android/SelfwareSubstrate
gradle :app:testDebugUnitTest :app:assembleDebug
```

### 2.3 Runnable Host Voice Morph Harness (macOS / Linux)

Test the full FunctionGemma 270M + LFM3-1.7B GSQ-RCO Voice Morph loop, action dispatch (`RenderedAppState`), and encrypted rollback directly from the command line without an emulator:

```bash
cargo run --release -p selfware-mobile --example voice_morph_harness
```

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
