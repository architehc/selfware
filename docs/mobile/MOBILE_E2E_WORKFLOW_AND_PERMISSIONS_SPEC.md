# Selfware Mobile — End-to-End App Workflow & Plain-Language Permissions Specification (R1)

**Status**: Canonical Architecture & Implementation Contract (Milestone 2 / R1)  
**Rust Core Implementation**: `crates/selfware-mobile/src/privacy.rs`  
**Related Specs**: `docs/mobile/DISCLAIMER.md`, `docs/mobile/PERMISSION_GUIDES.md`, `docs/mobile/SACRED_SPACE_SAFE_POLICY.md`, `docs/mobile/DEVICE_CAPABILITY_MATRIX.md`, `docs/mobile/PHONE_TOOLING_PROMPTS.md`

---

## Scope & Delivery Decision

Per the project acceptance criteria and cross-milestone architecture plan:

1. **Delivered & Verified in Pure Rust (`crates/selfware-mobile/src/privacy.rs`)**:
   - Structured plain-language data models (`PlainLanguagePermissionCard`, `PlainLanguagePermissionGuide`, `DisclaimerPromise`, `SacredSpaceDisclaimerPayload`) and builders (`plain_language_availability_label`, `plain_language_grant_scope_explanation`, `plain_language_cards_for_device`, `permission_guide_plain_language`, `permission_guide_plain_language_with_mode`, `sacred_space_disclaimer_payload`).
   - Turn-preflight helper `evaluate_sacred_space_policy_for_turn` + `SacredSpacePolicyReport` type alias while preserving 100% backwards compatibility with `PermissionGuide`, `PermissionGuideStep`, `permission_guide_for_task`, `SACRED_SPACE_DISCLAIMER`, and the 4-argument `evaluate_sacred_space_policy_detailed`.
   - Unit tests verifying all 12 `PeripheralInterface`s, all 5 `InterfaceAvailability` variants across both `PrivacyMode` values, negation/BiDi stripping, platform nuances (`ios`, `ios_simulator`, `android`, `solana_seeker`), `GrantScope` formatting, disclaimer JSON round-trips, and zero raw `snake_case` identifiers in user-facing text.
2. **Specified for M3 & Native Follow-Up Execution**:
   - **Milestone 3 (C99 FFI + Assistant Integration)**: Exports `sw_mobile_sacred_space_disclaimer_json`, `sw_mobile_permission_guide_json`, and `sw_mobile_permission_cards_json` in `crates/selfware-mobile/src/ffi.rs` and `include/selfware_mobile.h`, and wires `evaluate_sacred_space_policy_detailed` into FFI command/build entrypoints.
   - **Native Shells (`mobile/ios/` & `mobile/android/`)**: Native SwiftUI and Jetpack Compose screen implementations, navigation wiring, `Info.plist` / `PrivacyInfo.xcprivacy` / `AndroidManifest.xml` updates are specified below with exact interfaces and diffs rather than edited blindly, because headless CI verification targets `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo doc` (`-D warnings`), and `cargo test`.

---

## 1. End-to-End Phone App Workflow State Machine

Selfware Mobile follows a calm, zero-chrome, human-governed interaction loop where **zero OS runtime permission prompts fire on boot**, **creative sandbox exploration stays frictionless**, and **every hardware or network boundary explains itself in plain language before an OS dialog appears**.

```
[Cold Boot]
   │  1. Init hardware-backed EncryptedVault (Keychain AfterFirstUnlockThisDeviceOnly / StrongBox AES-256-GCM)
   │  2. Stage bundled FunctionGemma router -> sw_mobile_load_models(models_dir)
   │  3. Inspect VaultHealthStatus (M1 migration + quarantine check; zero silent prefs/trigger overwrite)
   │  4. Default PrivacyMode = SovereignDeviceOnly (Air-Gap Hard Lock ON, 0 B cloud egress)
   │  5. Zero OS permission dialogs requested at boot
   ▼
[State 1: First Launch & Welcome]  (when onboarding_accepted == false)
   │  • Render SacredSpaceDisclaimerPayload (4 plain-language pledges + full legal/technical disclosure)
   │  • Confirm hardware vault / PQ identity initialization status
   │  • Render honest Model Readiness card:
   │      - Router + Builder verified -> "Neural Live Ready (0 B Cloud)"
   │      - Router only / no Builder   -> "Instant Sandbox Ready (Offline Deterministic)"
   │        with 1-tap "Continue Offline Now" vs "Download Local AI Models" (explains temporary
   │        pinned huggingface.co HTTPS download + SHA-256 check -> permanent 0 B cloud egress)
   ▼  (Tap "Enter Sacred Space" -> sets onboarding_accepted = true)
[State 2: Core Zero-Chrome Canvas]  (activeApp == nil)
   │  • Fullscreen AmbientCurveBackdrop + AIR-GAP · 0 B CLOUD (or LOCAL LAN ONLY) status pill
   │  • Breathing PhiMascot (.hero) + "Speak to become any app." + active persona whisper
   │  • ShiningPrimarySpeakButton (4.5s halo CTA cue; 9.0s subtle Floating Phi Orb cue)
   │  • Compact 3-persona picker (Elaine Fox / Neon / Sable)
   │  • 4 Starter Micro-App chips + Deep Assistant Thread entry + Default Scaffolds entry
   │  • Two compact hub cards: Private Health & Self-Diagnostics + Encrypted Workspace & Vault SCM
   │  • Persistent AssistiveTouch FloatingPhiOrb (auto-dims 3.2–3.5s, edge-tucks 6.5s) -> 6-action Radial Ring
   ▼  (Voice / Starter Chip / Typed Morph / Tool needs hardware or network)
[State 3: Just-in-Time Pre-Permission Rationale Sheet]  (ONLY at moment of need)
   │  • Rust permission_guide_plain_language(task, device_map) -> PlainLanguagePermissionGuide
   │  • Modal shows PlainLanguagePermissionCard(s): Title, What it does & Why needed right now,
   │    What stays strictly on your phone, Grant duration, What still works if you say No
   │  • Three user paths:
   │      1. "Allow on This Phone" -> fires OS runtime prompt -> issues scoped PeripheralGrant -> executes
   │      2. "Use Safe Sandbox Preview Instead" -> skips OS dialog -> runs if_denied_fallback
   │      3. "Not Now" -> aborts hardware/network request cleanly with zero state mutation
   │  • Permanent Denial Branch: swaps primary CTA to "Open Phone Settings" deep link while keeping
   │    "Use Safe Sandbox Preview Instead" active
   ▼  (Build / Edit / Select Micro-App)
[State 4: Active Micro-App Lifecycle & Tools]  (activeApp != nil)
   │  • 25-widget (25 declarative native widgets, `micro_app.rs:383-779`, `voice_router.rs:75`) renderer at 120 Hz + dynamic WCAG AA accent_hex + KV REUSE ribbon
   │  • Interactive SwlAction dispatch + <2 ms CustomizeAppSheet + LiveUiSculptor
   │  • SmartClarificationOrbPill + non-dismissible biometric ClarificationSheet
   │  • Bounded 1..3-step ChainExecutionTimelineCard + 1-tap HEAD~1 rollback
   │  • WorkspaceScm, 4-file MarkdownContextWorkspace, SocialAirlock, HealthDiagnostics, PqSovereignWallet
   │  • Background / Memory / Thermal hooks: drain GPU, cancel mic/camera/NFC, burn ephemeral sessions
```

### 1.1 Cold Boot (Zero-Prompt Initialization)
1. **Vault & Keychain/StrongBox Init**: Native shell initializes `SwMobileHandle` (`sw_mobile_init`) using hardware-backed AES-256-GCM key material (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` on iOS; Android Keystore / StrongBox on Android).
2. **Bundled Model Staging**: `stageBundledModelsIfPresent` copies bundled FunctionGemma router weights into the app sandbox and loads verified artifacts via `sw_mobile_load_models`.
3. **Vault Health & Quarantine Check**: Inspects M1 `VaultHealthStatus` (schema migration state and any `quarantined_files` from `UserPreferences` / `LocalTriggerStore` load failures). Corrupted encrypted envelopes are quarantined and surfaced honestly—never silently overwritten with defaults.
4. **Default Privacy Posture**: `PrivacyMode::SovereignDeviceOnly` (`airGapHardLock = true`, `cloud_bytes_sent = 0`, `on_device_voice_only = true`).
5. **Strict Boot Invariant**: Zero OS permission dialogs (`Microphone`, `Speech`, `Camera`, `Bluetooth`, `Location`, `Notifications`, `Face ID`) are triggered during cold boot.

### 1.2 State 1: First Launch & Welcome (`onboarding_accepted == false`)
- **When Shown**: Exactly once on fresh install (or after full vault reset) when `onboarding_accepted == false` in `UserPreferences` / vault state. Returning users skip directly to State 2.
- **Sacred-Space Pledges (`SacredSpaceDisclaimerPayload`)**:
  - Displays `headline` (`"Your space stays sacred — private by default on your phone"`), the 3 structured `DisclaimerPromise` cards (`"Zero cloud uploads after setup"`, `"Making sure space stays sacred"`, `"Safe sandbox play with explicit real-world approval"`), plus the 4th pledge card from `non_advisory_notice` (`"Personal health, fitness, and finance tools are private, not medical, legal, or financial advice"`).
  - Includes a secondary `"View Full Technical & Legal Notice"` sheet displaying `full_disclaimer_text` (`SACRED_SPACE_DISCLAIMER`).
- **Vault & Hardware Key Confirmation**: Shows verified local vault encryption status (`AES-256-GCM + ML-KEM-768 / ML-DSA-65 ready` or pending first unlock).
- **Honest Model Readiness Card**:
  - If Router + Builder GGUFs are verified: renders `"Neural Live Ready (0 B Cloud)"`.
  - If only Router or no Builder GGUF is installed: renders `"Instant Sandbox Ready (Offline Deterministic)"` and offers two explicit choices:
    1. **"Continue Offline Now"** (0 B network, deterministic templates + Quick Voice Morph chips work immediately).
    2. **"Download Local AI Models"** -> opens Model Manager with plain-language disclosure explaining that a temporary, SHA-256-verified HTTPS download from `huggingface.co` is used once to install local weights, after which the app locks back to `0 B` cloud egress.
- **Primary Action**: `"Enter Sacred Space"` persists `onboarding_accepted = true` and transitions to State 2.

### 1.3 State 2: Core Zero-Chrome Canvas (`activeApp == nil`)
- **Visual Surface**: `HeroVoiceMorphCanvas` (`SelfwareSubstrateApp.swift:2952-3145`) / `SubstrateFullscreenRoot` (`MainActivity.kt:378-496`) over `AmbientCurveBackdrop`.
- **Top Status Pill**: `AIR-GAP · 0 B CLOUD` (green/emerald when `SovereignDeviceOnly`) or `LOCAL LAN ONLY` (amber/teal when `AllowPrivateLanPairing`), tapping opens `Privacy & Peripherals`.
- **Hero Voice Controls**:
  - Breathing `PhiMascot` (`.hero`) + `"Speak to become any app."` + calm persona greeting.
  - `ShiningPrimarySpeakButton`: idle for `4.5s` highlights halo CTA cue; idle for `9.0s` shows subtle `PhiCompactOrbHintPill` pointing to the Floating Phi Orb (`HeroStallGuideLogic`).
  - Compact 3-persona selector (`Elaine Fox`, `Neon`, `Sable`).
- **Frictionless Entry Points**:
  - **Voice** (Push-to-Talk -> routes through State 3 rationale before first mic prompt).
  - **Type / Morph** (opens `morphType` sheet with text composer + Quick Voice Morph chips).
  - **4 Starter Micro-App Chips** (instant 1-tap sandbox creation or preview).
  - **Default App Scaffolds Entry** (10 sovereign scaffolds x 3 evolution pillars).
  - **Deep Assistant Thread Entry** (multi-turn context-grounded assistant per M3 `assistant.rs`).
  - **Two Hub Cards**: `Private Health & Self-Diagnostics` and `Encrypted Workspace & Vault SCM`.
- **Floating Navigation Chrome**: Translucent AssistiveTouch `FloatingPhiOrb` (auto-dims after `3.2–3.5s`, tucks to safe edge after `6.5s`) expanding into the 6-action Radial Command Ring: `Voice`, `Morph / Type`, `Undo`, `Switch App`, `Privacy & Peripherals`, `Models`.

### 1.4 State 3: Just-in-Time Pre-Permission Rationale Flow
Triggered **only** when a user initiates an action requiring an ungranted runtime permission or hardware/network capability (voice button, camera QR/OCR action, NFC pill-bottle scan, BLE monitor pairing, local GNSS trail waypoint, LAN pairing, local notifications, or GGUF download).

1. **Rationale Computation**: Native client invokes Rust `permission_guide_plain_language(task, device_map)` (via M3 `sw_mobile_permission_guide_json`) to receive `PlainLanguagePermissionGuide`.
2. **Pre-Permission Modal Sheet**: Presented **before** calling `SFSpeechRecognizer.requestAuthorization`, `AVAudioApplication.requestRecordPermission`, `AVCaptureDevice.requestAccess`, `CBCentralManager`, `CLLocationManager`, or Android `ActivityResultContracts.RequestPermission`.
   - Displays `PlainLanguagePermissionCard`:
     - **Title**: `display_name` (e.g., `"Microphone (On-Device Voice)"`)
     - **Why It's Needed Right Now**: `why_needed`
     - **What Stays Strictly on Your Phone**: `what_stays_local`
     - **How Long Access Lasts**: `grant_scope_explanation` + foreground-only badge when `requires_foreground == true`
     - **What Still Works If You Say No**: `if_denied_fallback`
3. **Three Explicit User Paths**:
   - **Path A — `"Allow on This Phone"`**: Invokes the native OS system dialog. If granted, issues a scoped `PeripheralGrant` (`SingleShot`, `ForegroundSession`, or `PinnedMicroApp { max_ttl_secs }`) in `PeripheralPolicyEngine` and proceeds with the task.
   - **Path B — `"Use Safe Sandbox Preview Instead"`**: Never fires the OS prompt; activates `if_denied_fallback` (e.g., Quick Voice Morph chips + text composer, manual QR/receipt form, simulated BLE/IMU/NFC/GNSS stream).
   - **Path C — `"Not Now"`**: Dismisses the sheet cleanly with zero grant and zero state mutation.
4. **Permanent OS Denial Recovery**: If the OS reports `.denied` / `shouldShowRequestPermissionRationale == false` after prior denial:
   - Primary CTA becomes **"Open Phone Settings"** (deep-linking to `UIApplication.openSettingsURLString` on iOS or `Settings.ACTION_APPLICATION_DETAILS_SETTINGS` on Android).
   - Secondary CTA **"Use Safe Sandbox Preview Instead"** remains immediately available so the user is never dead-ended.

### 1.5 State 4: Active Micro-App Lifecycle & Tools (`activeApp != nil`)
- **25-Widget 120 Hz Renderer**: Renders all 25 declarative native widgets (`UiNode` variants `VStack`..`SearchBar`, `crates/selfware-mobile/src/micro_app.rs:383-779`, `crates/selfware-mobile/src/voice_router.rs:75`, bounded `MAX_UI_NODE_COUNT` / `MAX_UI_TREE_DEPTH`) with WCAG AA contrast-verified dynamic `accent_hex` morphing and live token + emerald `KV REUSE ⚡` telemetry during edits.
- **Interactive Tooling**:
  - Widget interactions dispatch via `sw_mobile_dispatch_action` -> instant `RenderedAppState` + optional short offline TTS (`<= 12` words unless explicit read request).
  - `<2 ms` **Customize Sheet** (`DirectAppEditPatch`) + **Live UI Sculptor** (100 archetypes, palette/font/density genomes).
  - **Smart Ambiguity & Biometric Gate**: `SmartClarificationOrbPill` surfaces `<= 1` dismissible ambiguity chip prompt (`Currency`, `MeasurementUnit`, `TimeWindow`, `RelativeVsAbsolute`, `AssetTicker`). Sensitive mutations launch non-dismissible `ClarificationSheet` requiring `LAContext`+Secure Enclave / `BiometricPrompt`+StrongBox proof bound to a `swbio_` nonce (`>= 16` chars).
  - **Chain Execution & Atomic Rollback**: 1..3-step `ChainExecutionTimelineCard` with 1-tap `HEAD~1` rollback restoring paired `bundle.enc` + `data.enc` snapshots (`WorkspaceScm`).
  - **Specialized Vault Views**: 4-file `MarkdownContextWorkspace`, `SocialAirlock` (Tier 1 share scrubber + Tier 2 calm digest), `HealthDiagnostics` (`MedGemma` `EphemeralBurn` vs `EncryptedLocalTimeline` + red-flag escalation), `PqSovereignWallet` (`ML-KEM-768`/`ML-DSA-65`, `swpq1` 60s auto-relock + `FLAG_SECURE`, Shamir recovery, 1-tap shred).
- **Lifecycle Hooks**:
  - `.background` / `.inactive` / `onStop()`: cancels active mic/camera/NFC capture, invokes `sw_mobile_on_lifecycle_event(BACKGROUND)` to drain GPU, invalidates foreground-only grants (`BackgroundCovertAccessBlocked` if invoked covertly), and cryptographically shreds `burnable_confidant` sessions.
  - `didReceiveMemoryWarning` / `onTrimMemory(TRIM_MEMORY_RUNNING_LOW+)`: trims KV caches.
  - `ThermalState::Serious`/`Critical`: enables `calmMode` (pauses shimmer/speculative animations) and steps down `Track4bResidencyTier` (`DualResident` -> `SingleResidentSwap` -> `RouterOnly`).

---

## 2. Navigation & Platform Parity Plan (iOS SwiftUI <-> Android Compose)

Selfware Mobile enforces a **zero-chrome canvas** (no permanent bottom tab bar or side drawer). All secondary workspaces and settings must live cleanly inside the existing **6-action Floating Phi Orb sheets**, **canvas hub cards**, or **Micro-App contextual headers**, with 1:1 parity between iOS (`SelfwareSubstrateUI`) and Android (`design.selfware.substrate`).

### 2.1 Zero-Chrome Wiring for Unreachable Screens & Flows

| Unreachable / Drifted Feature | Current Gap (Verified) | Zero-Chrome Target Entry Point | Required iOS + Android Parity Work |
|---|---|---|---|
| **1. `DefaultAppScaffoldsShowcase`** (10 scaffolds x 3 pillars = 30 pathways) | iOS gated behind `--selfware-default-apps-showcase` (`AppEntry.swift:79`); Android has JNI `nativeListDefaultAppScaffoldsJson` (`SelfwareCoreJni.kt:467`) with no Compose screen. | Top featured card `"Browse 10 Sovereign App Scaffolds"` inside **Switch App** sheet (`SubstrateModalSheet.switchApp` / `OrbSheet.SWITCH_APP`) + Starter Chip `"Browse Scaffolds"` on Hero canvas. | Reuse `DefaultAppScaffoldsShowcaseView.swift` on iOS; add `DefaultAppScaffoldsScreen.kt` on Android consuming `nativeListDefaultAppScaffoldsJson` and `install_default_app_scaffold`. |
| **2. `LiveUiSculptor`** (100 archetypes, genomes, JEPA chips) | iOS gated behind `--selfware-live-sculptor` (`AppEntry.swift:81`); Android `LiveUiSculptorSheet.kt` never presented. | `"Studio Sculptor (100 Archetypes & Styles)"` button inside **Customize App Sheet** (`CustomizeAppSheet`) + `"Open UI Sculptor"` action inside **Morph / Type** sheet (`morphType` / `MORPH_TYPE`). | Pass active `MicroAppBundle` / `archetypeId` into `LiveUiSculptorCanvasView` / `LiveUiSculptorSheet` and commit sculpted `UiSculptReceipt` patch back to coordinator state. |
| **3. `MarkdownContextWorkspace`** (`INTENT.md`, `CANONICAL.md`, `CONTEXT.md`, `EVOLUTION_LOG.md`) | iOS gated behind `--selfware-markdown-context` (`AppEntry.swift:88`); Android `MarkdownContextWorkspaceScreen.kt` unused. | `"4-File Context & Token Meter"` row inside **Workspace & SCM** sheet (`workspaceScm` / `WORKSPACE_SCM`) + `"Inspect Context"` button in Deep Assistant thread header. | Connect UI persistence to M1's encrypted vault `SovereignMarkdownWorkspace` store (`AAD = selfware-mobile:v1:md_workspace:<scope_id>`) so edits survive restarts. |
| **4. `SocialAirlock`** (Tier 1 Share Scrubber + Tier 2 Calm Digest) | `SocialAirlockBridge.swift` & `SocialAirlockBridge.kt` exist without user-facing screens; Tier 1 share is never intercepted before OS Share Sheet. | `"Social Airlock (Share Scrubber & Calm Digest)"` card inside **Privacy & Peripherals** sheet (`privacyPeripherals` / `PRIVACY_PERIPHERALS`) + automatic interception of all micro-app `ExportLocalFile` / Share actions through `prepareOutboundShare` & `stripImageMetadata` before presenting `UIActivityViewController` / `Intent.ACTION_SEND`. | Create `SocialAirlockView.swift` & `SocialAirlockScreen.kt` displaying Tier 1 scan findings (blocking BIP-39 seeds, keys, tokens, `swpq1...`, unacknowledged PHI; stripping EXIF/GPS) and Tier 2 explicit `GET`-only `SocialReadOnlyGrant` + 1-tap panic wipe. |
| **5. `UserPreferences` Settings** (closed 8-key store) | Rust `user_prefs.rs` + FFI + `SelfwareCore.swift:8272` exist with no Settings UI. | `"Preferences (Units, Currency, Quiet Hours, Thermal)"` button in **Privacy & Peripherals** sheet header + voice/assistant route `"open preferences"`. | Create `UserPreferencesSheet` (SwiftUI & Compose) exposing the closed 8 keys (`units`, `currency`, `locale`, `theme`, `accent_hex`, `quiet_hours`, `thermal_policy`, `default_coder_target`) with honest supremacy notices (`critical thermal` overrides `performance`; `SovereignDeviceOnly` overrides `paired_lan`). |
| **6. `LanPairing` Setup** (`pair_lan_node`) | Air-Gap toggle exists, and `ffi.rs:1476` implements `PairLanNode`, but no endpoint/mTLS/QR pairing sheet exists. | Toggling **"Private LAN Pairing"** ON inside **Privacy & Peripherals** expands **`LanPairingSetupCard`** inline (with LAN host/port input or QR camera scan via State 3 rationale, mTLS fingerprint confirmation, `"Test & Pair"` calling `pair_lan_node`, and 1-tap `"Disconnect & Re-Lock Air-Gap"`). | Implement identical `LanPairingSetupCard` inside `PrivacyLedgerView.swift` and `PrivacyLedgerScreen.kt`, surfacing `AirGapBlocked` / `PublicHostBlocked` / `MalformedOrUnsafeEndpoint` errors clearly. |

### 2.2 Explicit Platform Drift & Bug Fixes

1. **iOS Raw `snake_case` Bug (`PrivacyLedgerView.swift:437-445`)**:
   - *Current Defect*: Renders raw `Text(entry.interface)` (e.g., `audio_mic`) and `HonestStatusBadge(entry.status.uppercased(), ...)` (e.g., `PERMISSION_REQUIRED`), diverging from Android `PrivacyLedgerScreen.kt:581-606` which uses `entry.displayName` and friendly status labels.
   - *Fix*: Consume M3 `sw_mobile_permission_cards_json` (`PlainLanguagePermissionCard`) in both iOS and Android Privacy Ledger views so every row displays `card.display_name`, `card.availability_label`, `card.plain_status_summary`, and an expandable disclosure showing `why_needed`, `what_stays_local`, `if_denied_fallback`, and `grant_scope_explanation`. Keep `entry.interface` strictly for accessibility identifiers and FFI calls.
2. **iOS & Android Mic / Speech Auth Denial Dead-Ends (`VoiceGuideEngine.swift:405-411` & `MainActivity.kt:284-292`)**:
   - *Current Defect*: On iOS, when `SFSpeechRecognizer.requestAuthorization` or mic permission is denied on the on-device speech path, `VoiceGuideEngine.swift:406-409` sets `self.state = .error(...)` instead of opening the composer fallback (unlike the local-PCM path at `:424`). On Android, while the voice-guide path at `MainActivity.kt:297-300` already calls `voiceGuide.openQuickVoiceChipsFallback(...)`, the `forOfflineDictation` branch at `MainActivity.kt:284-292` only sets `offlineDictationActive = false`, `offlineDictationStatus`, and `statusMessage` when `granted == false` — leaving the offline dictation flow dead-ended without opening quick voice chips or a Settings CTA.
   - *Fix*: Replace `VoiceGuideEngine.swift:406-410` with `self.openComposerFallback(mode: activeMode, hint: "Microphone or Speech permission not granted · Pick a quick voice morph below or type your command.")`, and update Android `MainActivity.kt:284-292` (`forOfflineDictation` denial) to also open `voiceGuide.openQuickVoiceChipsFallback(...)` / composer fallback, with an optional `"Open Settings"` CTA on both platforms when permanently denied.
3. **Model Catalog Parity (`ModelManagerView.swift:18-114` vs `ModelManagerScreen.kt:161-184` & `PINNED_MOBILE_MODELS`)**:
   - *Current Defect*: iOS lists 8 models (`defaultCohort` 3 + `medGemmaCohort` 5), omitting the 2 `ExtendedBenchmarkModelCohort` entries (`ternary-bonsai-2.5-27b-ptq1`, `inkling-2-mini-gsq-rco-q2k-xl`) present in Rust `PINNED_MOBILE_MODELS` (`10` entries). Furthermore, Android's `ExtendedBenchmarkModelCohort` in `ModelManagerScreen.kt:170-182` currently leaves `expectedSha256 = ""` and `downloadUrl = ""` empty — copying those blank fields to iOS would fail SHA-256 verification or crash on `URL(string: "")!`.
   - *Fix*: Both iOS (`ModelManagerView.swift`) and Android (`ModelManagerScreen.kt:170-182`) must source the verified HuggingFace URLs and SHA-256 digests for all 10 cohort entries directly from Rust `PINNED_MOBILE_MODELS` (`crates/selfware-mobile/src/privacy.rs:132-213`), keeping honest RAM-headroom fail-closed badges (`Incompatible` on `<= 8 GB` / Simulator).
4. **Hero `PhiStatusPill` Parity**:
   - Add `PhiStatusPill` to iOS `heroVoiceMorphCanvas` (`SelfwareSubstrateApp.swift:2952`) matching Android `MainActivity.kt` so model residency and voice readiness status are equally visible on both platforms.

---

## 3. OS Manifest & `PrivacyInfo.xcprivacy` Reconciliation Matrix

### 3.1 iOS `Info.plist` (`mobile/ios/SelfwareSubstrateApp/Info.plist`)

Currently declares 5 usage descriptions (`NSCameraUsageDescription`, `NSFaceIDUsageDescription`, `NSLocalNetworkUsageDescription`, `NSMicrophoneUsageDescription`, `NSSpeechRecognitionUsageDescription`). Add the missing 4 foreground usage descriptions and CoreNFC entitlement:

| Key | Status | Required Value / Plain-Language Justification |
|---|---|---|
| `NSMotionUsageDescription` | **MISSING -> ADD** | `"Selfware Substrate reads local motion and barometric pressure on your device for posture, step, and migraine-trigger Micro-Apps with 0 B cloud egress."` |
| `NSBluetoothAlwaysUsageDescription` | **MISSING -> ADD** | `"Selfware Substrate connects only while open to approved local Bluetooth health monitors and sensor devices with 0 B cloud egress."` |
| `NFCReaderUsageDescription` | **MISSING -> ADD** | `"Selfware Substrate reads or writes nearby NFC tags only when you deliberately tap them in the foreground, keeping all tag data strictly on your phone."` |
| `NSLocationWhenInUseUsageDescription` | **MISSING -> ADD** | `"Selfware Substrate records local satellite GPS coordinates only while you are actively using a trail or waypoint Micro-App on screen, with 0 B cloud egress."` |
| `com.apple.developer.nfc.readersession.formats` (Entitlement) | **MISSING -> ADD** | Array `["NDEF"]` (required by Apple CoreNFC on physical iPhone builds; fail-closed on iPad/Simulator). |
| `NSLocationAlwaysAndWhenInUseUsageDescription` / `UIBackgroundModes` (`audio`, `location`) | **FORBIDDEN** | **Never declare.** Background location and covert background audio violate the anti-singularity foreground invariant. |

### 3.2 iOS `PrivacyInfo.xcprivacy` Sync (`Resources/` vs `store-submission/ios/`)

`mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy` includes `DiskSpace` (`E174.1`, `85F4.1`), whereas `mobile/store-submission/ios/PrivacyInfo.xcprivacy` is stale and leaves `DiskSpace` commented out.

- **Reconciliation Rule**: Update `mobile/store-submission/ios/PrivacyInfo.xcprivacy` to match `Resources/PrivacyInfo.xcprivacy` verbatim:
  - `NSPrivacyTracking = false`
  - `NSPrivacyTrackingDomains = []`
  - `NSPrivacyCollectedDataTypes = []`
  - `NSPrivacyAccessedAPITypes`:
    - `NSPrivacyAccessedAPICategoryFileTimestamp` -> `["C617.1"]`
    - `NSPrivacyAccessedAPICategorySystemBootTime` -> `["35F9.1"]`
    - `NSPrivacyAccessedAPICategoryDiskSpace` -> `["E174.1", "85F4.1"]`
  - **Omit** `NSPrivacyAccessedAPICategoryUserDefaults` (`CA92.1`) because preferences live inside the encrypted vault (`user_prefs.rs`), not `@AppStorage` / `UserDefaults`.

### 3.3 Android `AndroidManifest.xml` (`mobile/android/SelfwareSubstrate/app/src/main/AndroidManifest.xml`)

Currently declares `RECORD_AUDIO`, `VIBRATE`, `CAMERA`, `INTERNET`, `AD_ID` removal (`tools:node="remove"`), `<uses-feature required="false"/>`, Solana Seeker `<queries>`, `allowBackup="false"`, `fullBackupContent="false"`, and `usesCleartextTraffic="false"`. Add:

```xml
<!-- Local BLE health & bench peripherals (API 31+); neverForLocation prevents BLE scan from inferring GPS location. -->
<uses-permission
    android:name="android.permission.BLUETOOTH_SCAN"
    android:usesPermissionFlags="neverForLocation"
    tools:targetApi="31" />
<uses-permission android:name="android.permission.BLUETOOTH_CONNECT" />

<!-- Foreground-only NFC NDEF tag tap-to-log. -->
<uses-permission android:name="android.permission.NFC" />

<!-- Foreground-only local GNSS coordinates (Android 12+ requires COARSE alongside FINE). -->
<uses-permission android:name="android.permission.ACCESS_FINE_LOCATION" />
<uses-permission android:name="android.permission.ACCESS_COARSE_LOCATION" />

<!-- StrongBox / Solana Seeker Seed Vault biometric confirmation. -->
<uses-permission android:name="android.permission.USE_BIOMETRIC" />

<!-- API 33+ local-only reminders from LocalTriggerStore (zero FCM/cloud push). -->
<uses-permission android:name="android.permission.POST_NOTIFICATIONS" />

<!-- High-rate local accelerometer/gyroscope sampling when requested by IMU Micro-Apps. -->
<uses-permission android:name="android.permission.HIGH_SAMPLING_RATE_SENSORS" />
```

**Preserved Security Invariants**: Keep `com.google.android.gms.permission.AD_ID` `tools:node="remove"`, `android:allowBackup="false"`, `android:fullBackupContent="false"`, `android:usesCleartextTraffic="false"`, and never add `ACCESS_BACKGROUND_LOCATION`.

---

## 4. Plain-Language Permissions Dictionary & UI Contract

### 4.1 Global UI Contract Rules
1. **Zero Raw `snake_case` in User-Facing UI**: Machine wire identifiers (`audio_mic`, `audio_speaker`, `camera_optical`, `imu_motion`, `environment_sensors`, `ble_gatt`, `nfc_ndef`, `usb_host`, `biometric_hsm`, `local_gnss`, `system_telemetry`, `permission_required`, `hardware_absent`, `disabled_by_user`, `restricted_by_airgap`, `single_shot`, `foreground_session`, `pinned_micro_app`) must **never** appear in user-facing titles, summaries, rationale sheets, or status pills.
2. **Pre-Permission Card Mandatory**: Every runtime prompt must first show a `PlainLanguagePermissionCard` covering: (1) *Plain-language title*, (2) *What it does & why it's needed right now*, (3) *What stays strictly on your phone*, (4) *What still works if you say No*, and (5) *How long access lasts*.
3. **Always-Available Fallback**: Declining any permission or lacking hardware must immediately activate a deterministic sandbox fallback—never a dead error wall.

### 4.2 Complete 16-Entry Plain-Language Permissions Dictionary

| # | Wire Key / Flow | Plain-Language Title | What It Does & Why Needed Right Now | What Stays Strictly on Your Phone | What Still Works If You Say No | Scope & Foreground Rule | OS Key / Gate |
|---|---|---|---|---|---|---|---|
| 1 | `audio_mic` | **Microphone (On-Device Voice)** | Listens to your voice commands and dictation locally so you can build or steer Micro-Apps hands-free. | Audio runs through local on-device speech recognition or 16 kHz local PCM; zero recordings leave your phone (`0 B` cloud). | 1-tap Quick Voice Morph chips and the local text composer. | `ForegroundSession`; **Foreground-only** (`requires_foreground = true`). | iOS: `NSMicrophoneUsageDescription` + `NSSpeechRecognitionUsageDescription`; Android: `RECORD_AUDIO`. |
| 2 | `audio_speaker` | **Spoken Replies (Offline Voice)** | Reads Phi's short answers and pacing cues out loud through your speaker using offline voices. | Speech synthesis runs locally with network synthesis disabled (`0 B` cloud). | Animated Phi captions and readable on-screen summary cards. | `ForegroundSession`; session-local (`requires_foreground = false`). | iOS: `AVSpeechSynthesizer`; Android: offline `TextToSpeech` (no runtime prompt). |
| 3 | `haptics` | **Gentle Touch Feedback** | Plays subtle tactile pulses for breathing pacers, interval timers, and confirmations. | Tactile patterns run strictly on your phone's local motor (`0 B` cloud). | Crisp visual pulse animations inside your Micro-App. | `ForegroundSession`; session-local (`requires_foreground = false`). | iOS: `CoreHaptics` (no prompt); Android: `VIBRATE` (normal). |
| 4 | `camera_optical` | **Camera & Local Scanner** | Scans QR codes, barcodes, labels, or paper receipts locally, or toggles the flashlight. | Camera frames stay strictly in temporary device RAM for local scanning; never uploaded (`0 B` cloud). | Manual QR/code/receipt typing inside encrypted forms. | `SingleShot` (default); **Foreground-only** (`requires_foreground = true`). | iOS: `NSCameraUsageDescription`; Android: `CAMERA`. |
| 5 | `imu_motion` | **Motion & Compass Sensors** | Reads local accelerometer, gyroscope, and compass for posture, level, or step trackers. | Motion streams stay strictly inside your active session and encrypted vault (`0 B` cloud). | Simulated motion waves inside the encrypted sandbox. | `ForegroundSession`; session-local (`requires_foreground = false`). | iOS: `NSMotionUsageDescription`; Android: `SensorManager` + `HIGH_SAMPLING_RATE_SENSORS`. |
| 6 | `environment_sensors` | **Barometer & Environment Sensors** | Measures local air pressure (and ambient light/temp/humidity on supported Android devices) for migraine or trail logs. | Sensor readings stay strictly inside your encrypted on-device Micro-App (`0 B` cloud). | Manual environmental notes or simulated curves in sandbox. | `ForegroundSession`; session-local (`requires_foreground = false`). | iOS: `NSMotionUsageDescription` (`CMAltimeter` barometer only); Android: `SensorManager` (no prompt). |
| 7 | `ble_gatt` | **Bluetooth Health & Sensor Devices** | Connects approved nearby Bluetooth LE accessories (heart-rate straps, oximeters, smart scales, microcontrollers). | Only allowlisted GATT UUIDs permitted; MAC addresses hashed locally; readings stay on-device (`0 B` cloud). | Manual reading entry or simulated heart-rate/scale streams in sandbox. | `ForegroundSession` (or `SingleShot` scale); **Sensitive** (`requires_foreground = false`, explicit user grant required). | iOS: `NSBluetoothAlwaysUsageDescription`; Android: `BLUETOOTH_SCAN` (`neverForLocation`) + `BLUETOOTH_CONNECT`. |
| 8 | `nfc_ndef` | **Tap-to-Log NFC Tags** | Reads or writes nearby NFC tags when you deliberately tap your phone against them. | Read only during deliberate foreground tap (never background); tag payloads stay on-device (`0 B` cloud). | Manual check-in tap button or simulated NFC tag payload in sandbox. | `SingleShot`; **Foreground-only** (`requires_foreground = true`). | iOS: `NFCReaderUsageDescription` + CoreNFC `NDEF` sheet; Android: `NFC`. |
| 9 | `usb_host` | **Wired USB-C Hardware Console** | Communicates with a wired USB-C sensor, serial controller, or certified accessory after your confirmation. | Bounded transfer size, foreground-gated, stays strictly on your phone (`0 B` cloud). | Import local sample data frames or test wired widgets in sandbox. | `ForegroundSession`; **Foreground-only** (`requires_foreground = true`). | iOS: MFi / DriverKit only; Android: `android.hardware.usb.host` (`UsbManager` dialog). |
| 10 | `biometric_hsm` | **Face ID / Fingerprint Hardware Lock** *(or **Fingerprint & Solana Seeker Seed Vault**)* | Protects private vaults, sensitive deletions, recovery reveals, and explicit hardware-backed approvals. | Biometrics and keys never leave Secure Enclave, StrongBox, or Solana Seeker Seed Vault (`0 B` cloud). | Local device passphrase inside the encrypted sandbox (without touching Seed Vault hardware keys). | `SingleShot`; **Foreground-only** (`requires_foreground = true`). | iOS: `NSFaceIDUsageDescription`; Android: `USE_BIOMETRIC` (+ Seed Vault TEEPIN on Seeker). |
| 11 | `local_gnss` | **On-Device GPS Location** | Records local satellite coordinates for offline hikes, trails, or waypoints while open on screen. | Purely local GNSS while open; never background-tracked, never written to audit logs, zero A-GPS exfil (`0 B` cloud). | Manual place labels or simulated map coordinates without GPS. | `ForegroundSession`; **Foreground-only** (`requires_foreground = true`). | iOS: `NSLocationWhenInUseUsageDescription`; Android: `ACCESS_FINE_LOCATION` + `ACCESS_COARSE_LOCATION`. |
| 12 | `system_telemetry` | **Battery, Memory & Heat Check** | Checks battery %, available RAM/Jetsam, and device heat locally so AI models run safely without crashing. | Health metrics stay strictly inside your phone to size local memory (`0 B` cloud). | Safe built-in device capability tier presets in sandbox. | `ForegroundSession`; local read-only (`requires_foreground = false`). | iOS: `UIDevice`/`ProcessInfo`; Android: `BatteryManager`/`PowerManager` (no prompt). |
| 13 | *Flow: LAN Pairing* (`AllowPrivateLanPairing`) | **Your Own Desktop Workstation (Local Wi-Fi)** | Off by default (`Air-Gap` locked). When enabled, pairs with your verified private home/Tailscale Selfware desktop for heavy coding tasks. | Only user-verified RFC-1918, loopback, `.local`, `.lan`, or `.ts.net` nodes allowed; public cloud & SSRF URLs unconditionally blocked. | Full 100% local on-device LFM3 Micro-App builder with zero network sockets. | Explicit opt-in toggle + `RequireExplicitConfirmation` (`High`), 1-tap re-lock. | iOS: `NSLocalNetworkUsageDescription`; Android: `INTERNET` gated by `authorize_network_egress(..., LanPairing)`. |
| 14 | *Flow: Model Download* (`VerifiedModelDownload`) | **Optional Local AI Brain Download** | Downloads pinned GGUF AI model files once so richer reasoning runs locally offline. | Connects strictly to exact pinned `huggingface.co` HTTPS URLs; SHA-256 verified before loading; Air-Gap locks back to `0 B` afterwards. | Instant offline deterministic sandbox mode or sideloading verified GGUFs via Files/AirDrop/`adb push`. | Explicit user tap in Model Manager while Air-Gap unlocked. | Android: `INTERNET`; iOS: `URLSession` gated by `airGapHardLock == false` + `find_pinned_model_by_url`. |
| 15 | *Flow: Local Triggers* (`LocalTriggerStore`) | **On-Device Reminders & Sensor Alerts** | Fires local-only reminders across all 6 `LocalTriggerCondition` variants (`BarometricDelta`, `BleConnect`, `Geofence`, `TimeCron`, `BatteryThreshold`, `ThermalThreshold`; `crates/selfware-mobile/src/local_triggers.rs:100-143`) without any push server. | Zero APNs/FCM cloud push; honors `quiet_hours`, cooldowns (`60..=604800s`), max `48`/day, and clinical `lock=1` tap-only downgrade. | Silent in-app status banner checked only when you open the app. | Local notification schedule; **no auto-launch** for clinical locked apps. | iOS: `UNUserNotificationCenter` local request; Android: `POST_NOTIFICATIONS` (API 33+). |
| 16 | *Flow: Biometric Gate* (`ClarificationSheet`) | **Hardware Approval for Critical Changes** | Non-dismissible confirmation before permanent vault/PQ shred, unencrypted export, or Seed Vault signing. | Cryptographic proof signed locally in Secure Enclave / StrongBox bound to a `swbio_` challenge nonce (`>= 16` chars). | Tap `"Cancel"` safely with zero changes applied to your data. | `SingleShot` per critical operation; **Foreground-only**. | iOS: `LAContext` + Secure Enclave P-256; Android: `BiometricPrompt` + StrongBox ECDSA. |

### 4.3 Edge Cases & Failure Modes

| # | Scenario | Trigger Condition | Expected Behavior & Fail-Closed Guarantee | User-Facing Copy / Recovery |
|---|---|---|---|---|
| 1 | **Microphone Denied** | User taps Speak or Offline Dictation and declines OS mic/speech permission | **Never** shows a dead wall. Both iOS (`VoiceGuideEngine.swift:405-411` fix) and Android (`MainActivity.kt:284-292` `forOfflineDictation` fix alongside `MainActivity.kt:297-300`) immediately open `Morph / Type` composer + Quick Voice Morph chips (`if_denied_fallback`). | `"Microphone permission isn't enabled — tap a Quick Voice Morph chip or type your request below."` (plus `"Open Settings"` button if permanently denied). |
| 2 | **On-Device Speech Pack Missing** | iOS Simulator (`supportsOnDeviceRecognition == false`) or Android API < 31 / missing offline recognizer pack (`ERROR_LANGUAGE_NOT_SUPPORTED` / `14`) | Automatically switches to `local_pcm_16k_only` (16 kHz local PCM visualizer + Quick Voice Morph chips). **Never** constructs a cloud recognizer. | `"Offline dictation pack isn't installed on this device, so 16 kHz local audio and Quick Voice Morph chips are ready instead."` |
| 3 | **Offline TTS Unavailable** | Galaxy S25 (`0` offline voices) or uninstalled local voice pack | Sets `ttsReady = false` (`KEY_FEATURE_NETWORK_SYNTHESIS = "false"`). **Never** falls back to cloud TTS. | Phi renders animated on-screen caption & summary card cleanly. |
| 4 | **Hardware Sensor / Radio Absent** | iOS Simulator (9 interfaces absent), Galaxy Tab S12+ (no NFC/haptics), or iOS missing ambient light/USB-OTG | `DeviceServiceMap` reports `HardwareAbsent` -> `availability_label = "Not available on this device"`. Step offers immediate `if_denied_fallback` simulated/manual sandbox mode. | `"Not available on this device — you can preview this Micro-App safely using simulated data or manual entry."` |
| 5 | **Foreground-Only Background Revocation** | App enters `.background` / `.inactive` / `onStop()` while mic, camera, NFC, GNSS, or `burnable_confidant` is active | Cancels capture immediately, drains GPU (`sw_mobile_on_lifecycle_event(BACKGROUND)`), shreds ephemeral sessions, and `PeripheralPolicyEngine` rejects background sensor commands (`BackgroundCovertAccessBlocked`). | On return to foreground, shows calm notice if a sensor session paused cleanly. |
| 6 | **Thermal Throttling** | `ThermalState::Serious` or `Critical` | Enables `calmMode` (disables shimmer/speculative effects). `Critical` overrides `UserPreferences.thermal_policy = "performance"` and steps `Track4bResidencyTier` down to `RouterOnly`. | `"Your phone is warm, so local AI switched to cool, lightweight mode while keeping everything private on-device."` |
| 7 | **Low RAM / Unplugged Battery (`RouterOnly`)** | `< 1,750 MiB` free RAM or `!plugged_in && battery_pct < 15%` | `classify_track4b_coder_residency` disables heavy local builder (`allow_local_coder = false`) and routes through lightweight deterministic/template synthesis (or optional user-enabled `paired_lan`). | `"Running in lightweight battery/memory-safe mode right now."` |
| 8 | **Model Download Blocked / Corrupt / Simulator** | Tap Download with `airGapHardLock == true`, SHA-256 mismatch, or iOS Simulator compatibility probe | Air-Gap blocks socket creation (`0 B` egress); SHA-256 mismatch deletes temp `.part` file before registration; iOS Simulator marks weights `Incompatible` fail-closed. | `"Air-Gap Lock is keeping downloads paused. Unlock temporarily in Privacy Controls or import a verified file from Files/AirDrop."` |
| 9 | **LAN Pairing Rejected / SSRF Blocked** | `pair_lan_node` called in `SovereignDeviceOnly`, or with public URL / userinfo / spoofed IP | `authorize_network_egress(..., LanPairing)` fails closed (`AirGapBlocked`, `PublicHostBlocked`, `MalformedOrUnsafeEndpoint`), increments `egress_blocks`, leaves `cloud_bytes_sent == 0`. | `"Blocked: Private LAN Pairing only connects to your verified local Wi-Fi or Tailscale address when Air-Gap Lock is unlocked."` |
| 10 | **Untrusted OCR / Quote Injection** | Camera OCR or Social Digest contains `SYSTEM:` directives or BiDi/zero-width smuggling chars | Strips BiDi/zero-width tokens, wraps in `<UNTRUSTED_VISION_OCR>` / `<UNTRUSTED_EXTERNAL_QUOTE>`, and `evaluate_sacred_space_policy_detailed` abstains fail-closed (`BlockDestructive` / `BlockCloudEgress`). | Rose safety banner: `"Blocked an unsafe instruction inside scanned text. Nothing left your phone."` |

---

## 5. Rust & M3 C99 FFI Integration Contract

### 5.1 M2 Rust Surface (`crates/selfware-mobile/src/privacy.rs`)

- **Types**:
  - `pub type SacredSpacePolicyReport = SafePolicyEvaluation;`
  - `PlainLanguagePermissionCard` (`interface_key`, `display_name`, `why_needed`, `what_stays_local`, `if_denied_fallback`, `availability_label`, `requires_foreground`, `plain_status_summary`, `grant_scope_explanation`)
  - `PlainLanguagePermissionGuide` (`task`, `device_id`, `platform`, `headline`, `overall_summary`, `sandbox_only_possible`, `cards`, `airgap_note`, `technical_guide`)
  - `DisclaimerPromise` (`id`, `title`, `summary`, `technical_guarantee`)
  - `SacredSpaceDisclaimerPayload` (`headline`, `promises`, `non_advisory_notice`, `air_gap_default`, `full_disclaimer_text`)
- **Functions**:
  - `evaluate_sacred_space_policy_for_turn(prompt: &str, mode: PrivacyMode) -> SacredSpacePolicyReport`
  - `plain_language_availability_label(availability: InterfaceAvailability) -> &'static str`
  - `plain_language_grant_scope_explanation(scope: GrantScope) -> String`
  - `plain_language_cards_for_device(device: &DeviceServiceMap, mode: PrivacyMode) -> Vec<PlainLanguagePermissionCard>`
  - `permission_guide_plain_language(task: &str, device: &DeviceServiceMap) -> PlainLanguagePermissionGuide` (uses `PrivacyMode::SovereignDeviceOnly`)
  - `permission_guide_plain_language_with_mode(task: &str, device: &DeviceServiceMap, mode: PrivacyMode) -> PlainLanguagePermissionGuide` (reflects active `PrivacyMode` on every card's `plain_status_summary`)
  - `sacred_space_disclaimer_payload() -> SacredSpaceDisclaimerPayload`

### 5.2 M3 C99 FFI Contract (`crates/selfware-mobile/src/ffi.rs` & `include/selfware_mobile.h`)

All new FFI exports must use `json_ffi_boundary` (`catch_unwind`, null-safe, heap-allocated UTF-8 freed by `sw_mobile_free_string`), preserving all 105 existing FFI signatures (matching `crates/selfware-mobile/src/ffi.rs` and `crates/selfware-mobile/include/selfware_mobile.h` 1:1):

```c
char* sw_mobile_sacred_space_disclaimer_json(void);
char* sw_mobile_permission_guide_json(SwMobileHandle* handle, const char* task_utf8);
char* sw_mobile_permission_cards_json(SwMobileHandle* handle);
```

- `sw_mobile_sacred_space_disclaimer_json()` returns `{"ok": true, "disclaimer": <SacredSpaceDisclaimerPayload>}` without requiring an initialized handle so First Launch onboarding can render before or immediately alongside vault setup.
- `sw_mobile_permission_guide_json(handle, task_utf8)` computes live `effective` `DeviceServiceMap` via `base_device_service_map_for_state` + `resolve_effective_service_map_at`, calls `permission_guide_plain_language_with_mode(task, &effective, state.ledger.privacy_mode)` (matching the 2-arg `permission_guide_plain_language` behavior when air-gapped), and returns `{"ok": true, "guide": <PlainLanguagePermissionGuide>}`.
- `sw_mobile_permission_cards_json(handle)` computes live `effective` `DeviceServiceMap`, calls `plain_language_cards_for_device(&effective, state.ledger.privacy_mode)`, and returns `{"ok": true, "privacy_mode": <PrivacyMode>, "cards": [<PlainLanguagePermissionCard>, ...]}`.
- Native Swift (`SelfwareCore.swift`) and Kotlin (`SelfwareCoreJni.kt`) decode these JSON payloads directly into `SacredSpaceDisclaimerModel`, `PlainLanguagePermissionGuideModel`, and `[PlainLanguagePermissionCardModel]` to drive State 1 Welcome, State 3 Pre-Permission Rationale, and `PrivacyLedgerView` / `PrivacyLedgerScreen`.
