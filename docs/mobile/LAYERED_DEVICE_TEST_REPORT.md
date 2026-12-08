# Layered Multi-Device Test Report — Selfware Mobile Substrate (M5 / F9)

**Milestone:** M5 (`layered-device-tests` — Feature F9 / R2)  
**Runner:** `scripts/run_layered_mobile_suite.py`  
**Results Artifacts:** `benchmarks/mobile/layered_results/*.json` (`12` device/host reports + `summary.json`)  
**Cloud Egress Invariant:** `0 B` (`cloud_egress_bytes = 0`, Android `os_uid_tx_delta_bytes = 0`, iOS `airgap_verified = true`)  
**Credential Hygiene:** Zero BrowserStack credentials stored in scripts, JSONs, logs, or docs (`curl -K -` stdin auth only).

---

## 1. 7-Layer Test Architecture

1. **Layer 1 (`unit`)**: Rust `cargo test -p selfware-mobile --lib`, SwiftPM `swift test`, Android `:app:testDebugUnitTest`, and on-device DTO parser (`SelfwareJsonParser.parseEnergyThermalSnapshot` / `parseModelBenchmarkRecord`) + JNI lifecycle checks.
2. **Layer 2 (`visual`)**: Rust `e2e_substrate_suite`, SwiftPM `ResponsiveGridLayoutTests`, iOS Simulator & XCUITest screen-fit/zero-chrome/floating-orb/6-action radial ring checks, and Android Compose `SelfwareSubstrateInstrumentedTest` + `ResponsiveViewportComposeTest`.
3. **Layer 3 (`text`)**: Rust `prompt_policy_rubric` + `masked_diffusion_bench`, and on-device JNI voice-command synthesis + F5 short-sentence response-mode shaping.
4. **Layer 4 (`audio`)**: Rust `voice_context_benchmark` (16-band 512-point 16 kHz PCM FFT, `SELFWARE_BOOT_DIR=<empty>`), SwiftPM `VoiceAndAnimationTests`, Android offline TTS WAV (`KEY_FEATURE_NETWORK_SYNTHESIS="false"`, WAV header + `> 44` bytes check) & STT readiness, and iOS `AVSpeechSynthesizer` / `SFSpeechRecognizer` airgap probe.
5. **Layer 5 (`performance`)**: Rust `model_energy_benchmark`, SwiftPM `ApplePeripheralBridgeTests`, on-device `benchmarkPeripherals`, `recordEnergySnapshot`, `benchmarkModel` preflight (including `ios_simulator` & Jetsam/OOM refusal gates), and `TrafficStats.getUidTxBytes` UID delta (`0 B`).
6. **Layer 6 (`integration`)**: Rust `e2e_substrate_suite`, SwiftPM `UiNodeDecodingTests`, Android non-Compose `HardwareProbeInstrumentedTest` + `SelfwareNeuralBenchmarkTest` (isolated from Compose per API 37 R5), `probe_solana_seeker_adb.py` on Seeker, and iOS XCUITest FFI probe.
7. **Layer 7 (`e2e`)**: Full lifecycle voice command (`v1`) -> interactive action dispatch (`data.enc` ciphertext check) -> `v2` morph -> atomic `v2 -> v1` rollback -> Privacy Ledger `0 B` egress -> live UI shell/radial-ring verification.

---

## 2. Cross-Device Execution Matrix (12 Live Targets + `summary.json`)

| Target | OS / SDK | Unit (L1) | Visual (L2) | Text (L3) | Audio (L4) | Perf (L5) | Integration (L6) | E2E (L7) | Cloud / UID Egress |
|---|---|---|---|---|---|---|---|---|---|
| `local_macos_host` | macOS `arm64` | PASS (`442`: `282` Rust, `96` Swift, `64` Gradle) | PASS (`61`: `56` Rust, `5` Swift) | PASS (`8`: `7+1`) | PASS (`13`: `1+12`) | PASS (`11`: `6+5`) | PASS (`68`: `56+12`) | PASS (`15` Swift) | `0 B` |
| `emulator-5554` (`sdk_gphone64_arm64`) | Android 14 (SDK `34`) | PASS (`64` Gradle) | PASS (`4` Compose) | PASS (`1`) | PASS (`1`: `9` voices, `46,604 B` WAV, STT `true`) | PASS (`1`: `10` HAL, `3` preflight, `1,119 MiB` avail) | PASS (`6` non-Compose) | PASS (`10`, `v2->v1`) | `0 B` (`uid_tx_delta=0`) |
| `iPhone 17 Pro` Simulator (`3022F57B...`) | iOS 26.5 Simulator | PASS (`96` Swift) | PASS (`6` XCTest) | PASS (`1` XCTest) | PASS (`1` XCTest) | PASS (`1` XCTest, Jetsam gated) | PASS (`3` XCTest) | PASS (`2` XCTest) | `0 B` |
| `SM02G4061995835` (Physical Solana Seeker) | Android 16 (SDK `36`) | PASS (`346`: `282` Rust, `64` Gradle) | `SKIPPED` (`SKIPPED_LOCKED_SCREEN`) | PASS (`8`: `7+1`) | PASS (`2`: `9` voices, `47,334 B` WAV, STT `true`, FFT) | PASS (`7`: `10` HAL, `3` preflight, `3,314 MiB` avail, `6` Rust) | PASS (`7`: `6` non-Compose + ADB probe) | `SKIPPED` (`SKIPPED_LOCKED_SCREEN`; JNI E2E `v2->v1` ok) | `0 B` (`uid_tx_delta=0`) |
| BrowserStack `Google Pixel 11 Pro-17.0` | Android 17 (SDK `37`) | PASS (`1`) | `SKIPPED` (`SKIPPED_API37_UPSTREAM_ESPRESSO`) | PASS (`1`) | PASS (`1`: `9` voices, `46,844 B` WAV, STT `true`) | PASS (`1`: `10` HAL, `3` preflight, `6,409 MiB` avail) | PASS (`6` non-Compose) | PASS (`6`, JNI E2E `v2->v1`) | `0 B` (`uid_tx_delta=0`) |
| BrowserStack `Samsung Galaxy Tab S12 Plus-17.0` | Android 17 (SDK `37`) | PASS (`1`) | `SKIPPED` (`SKIPPED_API37_UPSTREAM_ESPRESSO`) | PASS (`1`) | PASS (`1`: `19` voices, `47,246 B` WAV, STT `true`) | PASS (`1`: `10` HAL, `3` preflight, `5,802 MiB` avail) | PASS (`6` non-Compose) | PASS (`6`, JNI E2E `v2->v1`) | `0 B` (`uid_tx_delta=0`) |
| BrowserStack `Samsung Galaxy S25-15.0` (`SM-S931B`) | Android 15 (SDK `35`) | PASS (`1`) | PASS (`4` Compose) | PASS (`1`) | PASS (`1`: `16` voices, `49,642 B` WAV, STT `true`) | PASS (`1`: `10` HAL, `3` preflight, `5,692 MiB` avail) | PASS (`6` non-Compose) | PASS (`10`, `v2->v1`) | `0 B` (`uid_tx_delta=0`) |
| BrowserStack `Samsung Galaxy S26-16.0` (`SM-S942B`) | Android 16 (SDK `36`) | PASS (`1`) | PASS (`4` Compose) | PASS (`1`) | PASS (`1`: `9` voices, `46,844 B` WAV, STT `true`) | PASS (`1`: `10` HAL, `3` preflight, `5,516 MiB` avail) | PASS (`6` non-Compose) | PASS (`10`, `v2->v1`) | `0 B` (`uid_tx_delta=0`) |
| BrowserStack `iPhone 13` (`iPhone14,5`) | iOS `18.0` (`22A3354`) | PASS (`1`) | PASS (`1`) | PASS (`1`) | PASS (`1`: `190` TTS voices, STT `true`) | PASS (`1`: `2,066 MiB` Jetsam / `3,665 MiB` RAM) | PASS (`1`) | PASS (`1`) | `0 B` (`airgap_verified`) |
| BrowserStack `iPhone 14` (`iPhone14,7`) | iOS `18.3.1` (`22D72`) | PASS (`1`) | PASS (`1`) | PASS (`1`) | PASS (`1`: `190` TTS voices, STT `true`) | PASS (`1`: `3,039 MiB` Jetsam / `5,713 MiB` RAM) | PASS (`1`) | PASS (`1`) | `0 B` (`airgap_verified`) |
| BrowserStack `iPhone 16 Pro` (`iPhone17,1`) | iOS `18.6` (`22G86`) | PASS (`1`) | PASS (`1`) | PASS (`1`) | PASS (`1`: `191` TTS voices, STT `true`) | PASS (`1`: `3,309 MiB` Jetsam / `7,654 MiB` RAM) | PASS (`1`) | PASS (`1`) | `0 B` (`airgap_verified`) |
| BrowserStack `iPhone 17 Pro` (`iPhone18,1`) | iOS `26.6.1` (`23G83`) | PASS (`1`) | PASS (`1`) | PASS (`1`) | PASS (`1`: `180` TTS voices, `local_16khz_pcm_fallback`) | PASS (`1`: `3,311 MiB` Jetsam / `11,721 MiB` RAM) | PASS (`1`) | PASS (`1`) | `0 B` (`airgap_verified`) |
| **`summary.json` (`all_persisted_devices`)** | **12 Targets** | **PASS (`956`, `failed=0`)** | **PASS (`83`, `failed=0`, `3` skipped)** | **PASS (`26`, `failed=0`)** | **PASS (`25`, `failed=0`)** | **PASS (`28`, `failed=0`)** | **PASS (`112`, `failed=0`)** | **PASS (`63`, `failed=0`, `1` skipped)** | **`0 B`** |

---

## 3. BrowserStack Build & Session Provenance

All BrowserStack sessions ran with `"video": false, "networkLogs": false, "deviceLogs": true` and at most `2` parallel devices per wave:

| Device | Platform | Non-Compose / XCUITest Build ID | Session ID | Compose Build ID | Compose Session ID | `session_status` |
|---|---|---|---|---|---|---|
| `Google Pixel 11 Pro-17.0` | Android `37` | `2f8faa5488478b218eb3028d772c172804f0ca85` | `3c81f5a30ab11da716896900a204e4753632aaf5` | *Skipped on API 37* | *Skipped on API 37* | `passed` |
| `Samsung Galaxy S25-15.0` | Android `35` | `2f8faa5488478b218eb3028d772c172804f0ca85` | `b388e169d1ec8a7fed5164349b4bee4b62438acd` | `9816bfa82856f91ccb2b100d1d75b9022998674d` | `38439888b76d2c4b41f61e679892d10e2ab1791d` | `passed` |
| `Samsung Galaxy S26-16.0` | Android `36` | `cf910e534e1369394af9746e1594f52963f13994` | `4f5da0b21c6a1e3ee37a23df4ce18933bbd36ef6` | `9816bfa82856f91ccb2b100d1d75b9022998674d` | `fb17011c65ba83b27aad74fc0de0e19823fa32df` | `passed` |
| `Samsung Galaxy Tab S12 Plus-17.0` | Android `37` | `cf910e534e1369394af9746e1594f52963f13994` | `5b2d31140549e33f5d4bdfde6257ffd6db8c0dac` | *Skipped on API 37* | *Skipped on API 37* | `passed` |
| `iPhone 13` | iOS `18.0` (`22A3354`) | `4849c7bd889f28a82bfc60fec5342817a7beeef8` | `e446b2510a1dc888362081bf465e5c4c2c715db8` | N/A | N/A | `passed` |
| `iPhone 14` | iOS `18.3.1` (`22D72`) | `4849c7bd889f28a82bfc60fec5342817a7beeef8` | `3b33218f0aab0170e4d3057563eb1727e1aef5d4` | N/A | N/A | `passed` |
| `iPhone 16 Pro` | iOS `18.6` (`22G86`) | `028c6d2e5802523425ff4b19ce877b256e95da9a` | `94fb450652853fe6c9dcd30a14f6561247a3c1ce` | N/A | N/A | `passed` |
| `iPhone 17 Pro` | iOS `26.6.1` (`23G83`) | `028c6d2e5802523425ff4b19ce877b256e95da9a` | `2609d37167e3c231f17dfe937ac5719f6c04c819` | N/A | N/A | `passed` |

---

## 4. Honest Hardware & Upstream Platform Observations

1. **Physical Solana Seeker (`SM02G4061995835`) Locked-Screen Boundary (`AGENTS.md` Rule 3):**
   - Throughout the run, `SM02G4061995835` remained asleep and keyguard-locked (`mWakefulness=Asleep,keyguard_showing=true,deviceLocked=1`). Per personal-phone safety rules, no lockscreen bypass was attempted.
   - All non-Compose on-device tests (`HardwareProbeInstrumentedTest` + `SelfwareNeuralBenchmarkTest`, `6/6` tests) and `probe_solana_seeker_adb.py` executed and passed live (`unit`, `text`, `audio`, `performance`, `integration` = `PASS`; `os_uid_tx_delta_bytes = 0`).
   - Live Compose UI rendering cannot occur behind keyguard; `visual` and the Compose half of `e2e` emit schema-compatible `"status": "SKIPPED"` with `"reason": "SKIPPED_LOCKED_SCREEN"` (`"skip_reason": "SKIPPED_LOCKED_SCREEN"`, `core_jni_morph_rollback_ok: true`, `passed: 0, failed: 0`), never fabricated as `PASS`, and `--target seeker` exits `1`. Live Android Compose UI is verified on `emulator-5554` (API 34), `Samsung Galaxy S25` (API 35), and `Samsung Galaxy S26` (API 36).
2. **Solana Seeker KeyMint Ephemeral Fallback:**
   - `StrongBoxKeystoreManager.loadOrCreateVaultKey32` on `SM02G4061995835` throws `android.security.KeyStoreException: Error::Km(UNIMPLEMENTED)` under hardware KeyMint, cleanly falling back to an ephemeral AES-256 vault key (`keystore_mode` explicitly logged).
3. **Android 17 (API 37) Compose Test Rule Upstream Incompatibility (`R5`):**
   - Earlier live BrowserStack Compose attempts on `Google Pixel 11 Pro-17.0` (build `92e6ed2df5630fd392e0ad323dbbfeef6a43f740`, session `d373690a2785818e1d33de02702cab634dd7f28e`) and `Samsung Galaxy Tab S12 Plus-17.0` (build `303730a2b72c8fb78251cd18fde9523ff545dfbf`, session `7165106c6b8aee53e43ea9d2a5820902c2c58294`) proved `0/4` failure inside `androidx.compose.ui.test.AndroidComposeUiTestEnvironment.runTest` -> `androidx.test.espresso.base.InputManagerEventInjectionStrategy.initialize`: `java.lang.NoSuchMethodException: android.hardware.input.InputManager.getInstance []` (Android 17 removed the hidden method used by `espresso-core:3.6.1`).
   - Isolating non-Compose probes (`HardwareProbeInstrumentedTest` + `SelfwareNeuralBenchmarkTest`, zero Compose/Espresso imports) enabled `6/6 PASS` on both API 37 devices (`session_status: "passed"`, `sdk_int: 37`), while API 37 `visual` emits `"status": "SKIPPED"` with `"reason": "SKIPPED_API37_UPSTREAM_ESPRESSO"` (`"skip_reason": "SKIPPED_API37_UPSTREAM_ESPRESSO"`, `passed: 0, failed: 0`).
4. **Native Binary Rebuilds (`R4` & Symbol Parity):**
   - Rebuilt macOS host release library, NDK 27 `aarch64-linux-android` `libselfware_mobile.so` + `libselfware_mobile_jni.so` (`38` `sw_mobile_*` symbols exported), and dual-slice `SelfwareCore.xcframework` (`ios-arm64` + `ios-arm64-simulator`) built with `CARGO_PROFILE_RELEASE_LTO=false` so Apple `nm -gU` verifies all `38` `_sw_mobile_*` symbols without LLVM 22 bitcode object errors (`t4_08_m4_binary_header_symbol_parity_and_r4_clean_cargo_manifests` PASS). Note: `xcrun nm -gU` emits all `38/38` `_sw_mobile_*` symbols while exiting `1` on prebuilt `rustc 1.96.0` `std`/`compiler_builtins` bitcode object attributes (`Unknown attribute kind (105)`).
