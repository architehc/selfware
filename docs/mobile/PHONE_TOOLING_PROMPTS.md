# Universal Phone-Tooling Agent Prompts & Voice UX Specification (F4 + F5)

**Crate / Native Ownership**:
- Rust Core: `crates/selfware-mobile/src/voice_router.rs`
- Android Native Voice: `mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/voice/VoiceGuideManager.kt`
- iOS/macOS Native Voice: `mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/VoiceGuideEngine.swift`

---

## 1. Universal Phone-Tooling Prompt (`build_phone_tooling_prompt`)

### 1.1 `DeviceServiceMap` Contract & Adapter
`DeviceServiceMap` represents the probed capabilities and platform constraints of any mobile target:
- Metadata: `device_id`, `device_model`, `platform` (`"android"`, `"ios"`, `"android_emulator"`, `"ios_simulator"`), `os_version`, `total_ram_mb`, `screen_width_px`, `screen_height_px`, `density_dpi`.
- `interfaces: Vec<InterfaceServiceEntry>` covering the 12 canonical `PeripheralInterface` capabilities:
  `audio_mic`, `audio_speaker`, `haptics`, `camera_optical`, `imu_motion`, `environment_sensors`, `ble_gatt`, `nfc_ndef`, `usb_host`, `biometric_hsm`, `local_gnss`, `system_telemetry`.
- `seeker_specific: Vec<SeekerCapabilityEntry>` (accepts `"saga_specific"` and `"solana_mobile_specific"` as JSON input aliases, and `SeekerCapabilityEntry` accepts M1's `"service_id"` / `"display_name"` / `"observed_package"` aliases, while all prompt output accurately labels **Solana Seeker** — Solana Mobile 2nd-generation hardware with Seed Vault / TEEPIN / dApp Store).
- Adapters:
  - `DeviceServiceMap::from_inventory(...)`: converts `peripherals::DevicePeripheralInventory` across all 12 `PeripheralInterface::ALL` entries with honest platform restrictions and `default_mapped_tools_for_interface`.
  - `DeviceServiceMap::from_json_value(&Value)`: parses either a `DeviceServiceMap` JSON (including `"availability"` / `"saga_specific"` / `"solana_mobile_specific"` aliases) or a `DevicePeripheralInventory` JSON (including when `"device_id"` is present).

### 1.2 Prompt Structure & Invariants
`build_phone_tooling_prompt(&DeviceServiceMap)` emits four explicit sections plus a strict **`0 B post-download cloud egress`** header:
1. **`[AVAILABLE TOOLS — READY NOW]`**: `Available` interfaces and Seeker services with `tool_name`, `category`, `foreground_only`/`session` gate, `permission_key`, `app_builder_hint`, and any active platform restriction (e.g. CoreNFC modal scan sheet on physical iPhones).
2. **`[PERMISSION-REQUIRED TOOLS — ASK USER FIRST]`**: `PermissionRequired` interfaces (e.g. `RECORD_AUDIO`, `CAMERA`, `NFC`, `ACCESS_FINE_LOCATION`, or Solana Seeker `com.solanamobile.seedvaultimpl` biometric signing gate) that must never be invoked silently.
3. **`[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]`**: `HardwareAbsent`, `DisabledByUser`, and `RestrictedByAirGap` interfaces, plus explicit platform/simulator baselines:
   - **iOS (`ios` / `ios_simulator`)**: CoreNFC requires the foreground modal scan sheet (NDEF read/write only; no background tag reading or HCE); wired USB accessories are restricted to MFi / `ExternalAccessory` or iPadOS DriverKit (no generic USB-OTG bulk transfers); CoreMotion does not expose ambient light, ambient temperature, or relative humidity (barometer only).
   - **iOS Simulator (`ios_simulator`)**: lacks offline `SFSpeechRecognizer` dictation assets (falls back to 16 kHz local PCM + quick chips), and lacks physical BLE, NFC, camera, and USB hardware.
   - **Android Emulator (`android_emulator`)**: may lack downloaded offline `SpeechRecognizer` language packs (falls back to 16 kHz local PCM + quick chips) and physical BLE/NFC/USB-OTG hardware.
   - **Unprobed / Empty `interfaces`**: conservatively warns that all hardware tools must be treated as unavailable until probed.
4. **`[VOICE & MICRO-APP CORE TOOLS]`**: lists all 7 FunctionGemma tools (`create_micro_app`, `edit_micro_app`, `run_micro_app_action`, `rollback_micro_app`, `check_privacy_ledger`, `switch_model_tier`, `pair_lan_node`).

---

## 2. Measured Native STT/TTS Capabilities & Platform Limits

| Target | Observed Device / Runtime | STT Capability & Limits | TTS Capability & Offline Verification |
|---|---|---|---|
| **Physical Solana Seeker** (`SM02G4061995835`) | `Seeker` (`Solana Mobile Inc.`, `mt6878`, Android 16 / SDK 36); Solana packages: `com.solanamobile.seedvaultimpl`, `com.solanamobile.dappstore`, `com.solanamobile.wallet`, `com.solanamobile.rewards` | `voice_recognition_service`: `GoogleTTSRecognitionService` (`com.google.android.tts`, `versionCode=210698265`, `split_config.en.apk`, `targetSdkVersion=36`); `AiAiSpeechRecognitionService` (`com.google.android.as`, `targetSdkVersion=36`) also present. `VoiceGuideManager` uses strictly `SpeechRecognizer.createOnDeviceSpeechRecognizer` + `EXTRA_PREFER_OFFLINE = true` (never cloud `createSpeechRecognizer`). | `GoogleTtsService` (`com.google.android.tts`, `googletts.google-speech-apk_20261026.00_p0.1007071969`, `split_config.en.apk`) active; `VoiceGuideManager` enforces `KEY_FEATURE_NETWORK_SYNTHESIS = "false"`, filters `!isNetworkConnectionRequired && !KEY_FEATURE_NOT_INSTALLED`, and exposes `verifyOfflineTtsToFile(...)`. |
| **Android Emulator** (`emulator-5554`) | `sdk_gphone64_arm64` (Google, Android 14 / SDK 34, `arm64-v8a`) | `AiAiSpeechRecognitionService` and `GoogleTTSRecognitionService` (`versionCode=210411861`) installed, but AOSP/Play emulators commonly lack downloaded offline speech packs (`ERROR_LANGUAGE_NOT_SUPPORTED` / `ERROR_LANGUAGE_UNAVAILABLE` / `14`). `VoiceGuideManager` transitions automatically to `local_pcm_16k_only` (16 kHz mono `AudioRecord` + 16-band FFT + quick chips). | `GoogleTtsService` present (`tts_default_synth = null`). If zero non-network voices are installed for the locale, `initOfflineTts` fails closed (`ttsStatus = "unavailable_no_offline_voice"`) rather than ever allowing network synthesis. |
| **macOS Host** (`arm64-apple-macosx26.0`) | Xcode 26.5 (`17F42`), Swift 6.3.2 | `SFSpeechRecognizer(en_US)`: `present=true`, `available=true`, `supportsOnDevice=true`. `VoiceGuideEngine` enforces `request.requiresOnDeviceRecognition = true`. | `41` local `en*` `AVSpeechSynthesisVoice` voices observed; `AVSpeechSynthesizer.write("Phi ready.")` rendered `15,392` PCM frames (`buffer_verified`) without network egress. |
| **iOS Simulator** (`iPhone 17 Pro`, `3022F57B-1D74-4F1D-9C58-29E193CEDBFC`) | iOS 26.5 (`23F77`) Simulator Runtime | Runtime includes `Speech.framework` & `CoreEmbeddedSpeechRecognition.framework`. On `iPhone 17 Pro` (`iOS 26.5`) Simulator, `ApplePeripheralBridge.probeVoiceReadinessJson()` measured `"on_device_stt_available": true` while `audio_mic` is `hardware_absent` (0 audio input channels by default unless `I/O -> Audio Input` is routed); `VoiceGuideEngine` enforces `local_pcm_16k_only` / `composer_and_chips_fallback` whenever `audio_mic` has 0 channels or `supportsOnDeviceRecognition == false` — never Apple cloud STT. | Runtime includes `TextToSpeech.framework`, `SiriTTS.framework`, `Kona`, and `Maui` support (`68` offline TTS voices observed via `ApplePeripheralBridge`). `VoiceGuideEngine.verifyOfflineTtsSynthesis()` probes `AVSpeechSynthesizer.write` on a dedicated synthesizer instance. |

---

## 3. Short-Sentence Voice-Response UX Prompt (F5)

- **Modes (`VoiceResponseMode`)**:
  - `BackgroundProgress { short_sentence_max_words }` (default `DEFAULT_BACKGROUND_VOICE_MAX_WORDS = 12`): enforced whenever background work is running or the user has not explicitly asked Phi to read aloud. `build_voice_response_prompt` constrains Phi to **at most ONE short sentence of `<= 12` words**, plain spoken prose only (no markdown, bullets, code, JSON, or unsolicited recitation).
  - `ExplicitUserReadRequest`: unlocked **only** when `is_explicit_user_read_request(transcript)` detects explicit read/recite intent (e.g., `"read aloud"`, `"read it to me"`, `"read the full summary"`, `"recite"`, `"read the disclaimer"`), while rejecting false positives (`"already"`, `"thread"`, `"spread"`, `"ready"`, `"read-only"`, `"I already read that"`).
- **Budget Enforcement**:
  - Rust: `enforce_voice_response_budget(text, mode)`
  - Kotlin: `VoiceGuideManager.shapeReplyForMode(reply, mode)` + `speakBackgroundProgress(status, maxWords)` + `speakLocalReply(reply, mode)`
  - Swift: `VoiceGuideEngine.shapeReply(_:for:)` + `speakBackgroundProgress(_:maxWords:)` + `speakLocalReply(_:mode:)`
- **Multi-Clause TTS Lifecycle Fixes**:
  - `VoiceGuideEngine.swift` tracks `activeSpeechBatchIds: Set<ObjectIdentifier>` and `finalUtteranceId` so `didFinish` / `didCancel` only clear visemes and transition `.speaking -> .idle` when the final clause completes.
  - `VoiceGuideManager.kt` tracks `activeFirstUtteranceId` and `activeFinalUtteranceId` so `UtteranceProgressListener.onStart` no longer restarts the full-text viseme clock on the final clause, and `onDone` stops visemes only when `activeFinalUtteranceId` completes.
- **Heuristic Classifier Boundary**: `is_explicit_user_read_request` (mirrored 1:1 across `voice_router.rs`, `VoiceGuideManager.kt`, and `VoiceGuideEngine.swift`) is a bounded grammatical heuristic rather than a full semantic English parser, defaulting conservatively to `BackgroundProgress` (`<= 12` words); see `docs/mobile/SACRED_SPACE_SAFE_POLICY.md` § 4 for how hard runtime/HAL boundaries enforce isolation independently of phrasing heuristics.

---

## 4. Tier-1 Zero-Download Female Voice Casting & Prosody

To prevent blind fallback to `localVoices.first` (e.g., robotic/novelty voices such as `Albert`, `Daniel`, or `Zarvox`), both `VoiceGuideEngine` and `VoiceGuideManager` enforce a **"Transatlantic / Refined British-Irish warmth"** voice-casting hierarchy using strictly zero-download on-device voices:

- **Strict Novelty/Robotic Exclusion (iOS & Android)**:
  `Albert`, `Bad News`, `Bahh`, `Bells`, `Boing`, `Bubbles`, `Cellos`, `Eddy`, `Flo`, `Fred`, `Good News`, `Grandma`, `Grandpa`, `Jester`, `Junior`, `Organ`, `Ralph`, `Reed`, `Rocko`, `Sandy`, `Shelley`, `Superstar`, `Trinoids`, `Whisper`, `Wobble`, `Zarvox` are unconditionally excluded (never selected even as a fallback).
- **iOS Ranking (`VoiceGuideEngine.rankOfflineVoices` / `selectLocalVoice`)** — preferring `.premium` > `.enhanced` > `.default` within each named tier:
  1. `Serena` (`en-GB`), `Stephanie` (`en-GB`), `Kate` (`en-GB`), `Martha` (`en-GB`)
  2. `Moira` (`en-IE`)
  3. `Zoe` (`en-US`), `Ava` (`en-US`), `Allison` (`en-US`), `Samantha` (`en-US`)
  4. `Tessa` (`en-ZA`), `Karen` (`en-AU`), `Matilda` (`en-AU`)
  5. Remaining non-novelty `en-GB` / `en-IE` / `en-US` voices (`gender == .female` prioritized on iOS 17+ / macOS 14+).
  - **iOS Prosody**: base rate `0.52` (final clause `0.51`), opening pitch `1.05`, witty mid-clause pause `60 ms` (`0.06` s), warm settling finish pitch `0.98`.
- **Android Ranking (`VoiceGuideManager.rankOfflineVoices` / `initOfflineTts`)** — strictly `!isNetworkConnectionRequired && !KEY_FEATURE_NOT_INSTALLED`:
  1. `en-gb-x-gba-local`, `en-gb-x-gbc-local`, `en-gb-x-rjs-local`
  2. `en-ie` female local
  3. `en-us-x-tpf-local`, `en-us-x-iob-local`, `en-us-x-sfg-local`
  4. `en-au-x-aua-local`, `en-au-x-auc-local`
  5. Highest-quality remaining non-novelty offline `en-GB` / `en-IE` / `en-US` voice.
  - **Android Prosody**: `speechRate = 1.05f` (final clause `1.02f`), opening pitch `1.06f`, mid-clause pause `60 ms`, warm landing pitch `0.98f`.

---

## 5. Capability-Tiered Device Prompt Matrix (`build_capability_tiered_prompt`)

To keep first-token latency low and prevent RAM/thermal OOMs across 2.5 GB emulators through 12–16 GB+ flagships, `voice_router::build_capability_tiered_prompt` (exported via C-ABI `sw_mobile_build_capability_prompt_json`) classifies every device into three deterministic tiers using real OS-measured headroom (`os_proc_available_memory()` on iOS, `/proc/meminfo` `MemAvailable` on Android/Linux, Mach `host_statistics64(HOST_VM_INFO64)` on macOS):

| Tier | Trigger Thresholds | Target Devices | KV Precision | Max Context | Router / Builder Output Cap | Max UI Widgets | Chained SWL / MedGemma E4B |
|---|---|---|---|---|---|---|---|
| **`tier0_constrained_4gb`** | `<= 4 GiB` RAM, `< 2,048 MiB` avail, or `Critical` thermal | iPhone 13 (4 GB), Android Emulator (2.5 GB), budget 4 GB Android | **`TurboQuantK3V2`** (`5.57x` vs F16) | `4,096` (`2,048` Critical) | `128` / `256` tok | `6` (`4` hot) | No / Blocked (fail-closed) |
| **`tier1_balanced_8gb`** | `6–10 GiB` RAM, `2,048–5,631 MiB` avail, `Low Power`, or `Serious` thermal | iPhone 14 (6 GB), iPhone 16 Pro (8 GB), iPhone 17 Pro (`3.3 GiB` Jetsam), Solana Seeker (8 GB) | **`TurboQuantK3V2`** (`<=6 GB`/tight/hot) or **`RotatedQ4_0`** | `8,192–32,768` | `192` / `640` tok | `14` | Yes / `SingleResidentSwap` (`>= 7 GiB` total & `>= 3.5 GiB` avail) |
| **`tier2_flagship_12gb_plus`** | `> 10 GiB` RAM AND `>= 5,632 MiB` avail under `Nominal`/`Fair` thermal | Galaxy S25/S26 (12 GB), Galaxy Tab S12+ (12 GB), Pixel 11 Pro (12 GB), Apple Silicon macOS | **`RotatedQ4_0`** (overrideable to `TurboQuantK3V2` via `sw_mobile_set_kv_precision_json`) | `32,768–65,536` | `192` / `1,280` tok | `32` | Yes / `FullResident` (`16K–32K` ctx, multimodal allowed) |

### 5.1 Prompt Templates by Tier

- **Tier 0 (`tier0_constrained_4gb`)**:
  - *Router (`FunctionGemma-270M`, `Q8_0` KV)*: Ultra-terse tool-only directive (`< 80` prompt tokens) emitting strictly one `<start_function_call>call:NAME{...}<end_function_call>` with zero preamble.
  - *Builder (`LFM3-1.7B` single-resident swap, `TurboQuantK3V2` KV)*: Compact single-line schema (`< 160` prompt tokens), capped to `1 Metric + 1 Form (<= 2 inputs) + 1 primary Button` (`<= 6` widgets, `<= 256` output tokens).
  - *Clinical*: Disabled (fail-closed; never loads 4.8 GB weights under `<= 6 GB` RAM).
- **Tier 1 (`tier1_balanced_8gb`)**:
  - *Router*: Includes probed hardware ready/permission interface counts (`<= 192` output tokens).
  - *Builder*: Balanced `<= 14` widgets, full widget palette + chained SWL actions (`AppendRecord -> ComputeSummary -> SpeakText`), top-28-line compact peripheral availability matrix.
  - *Clinical (`MedGemma-2-E4B` on 8 GB `>= 3.5 GiB` avail)*: `SingleResidentSwap` with `TurboQuantK3V2` KV (36% less KV RAM than `RotatedQ4_0`), text-only non-diagnostic triage, automatic red-flag escalation + ephemeral zeroize-on-burn.
- **Tier 2 (`tier2_flagship_12gb_plus`)**:
  - *Router*: Full device capability + peripheral availability context.
  - *Builder*: Full `build_phone_tooling_prompt` peripheral matrix (including Solana Seeker Seed Vault biometric signing gates or iOS CoreNFC modal rules), multi-tab layouts, `Chart`/`Table`, local JSON/CSV export, `ambient_curve` backdrops, up to `32` widgets / `1,280` output tokens.
  - *Clinical (`MedGemma-2-E4B`)*: `FullResident` (`16K–32K` ctx, multimodal encoders permitted under `Nominal`/`Fair`, automatically steps down to `TurboQuantK3V2` + halved context + text-only under `Serious` thermal pressure).

