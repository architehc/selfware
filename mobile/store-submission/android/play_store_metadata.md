# Google Play Console Metadata — Selfware (Android)

Ready-to-paste Play Store listing copy, **Google Play Data Safety Form** exact answers, Content Rating (IARC) guidance, and Play Console Permission Justifications.

> **Application ID:** `design.selfware.substrate`  
> **ABI:** `arm64-v8a` (64-bit native Rust `libselfware_mobile.so` + C99 JNI `libselfware_mobile_jni.so`)  
> **SDK Envelope:** `minSdk = 29` (Android 10+, with API 31+ `SpeechRecognizer.createOnDeviceSpeechRecognizer` and 16 kHz local PCM fallback on API 29–30), `targetSdk = 35` (Android 15)

---

## 1. Main Store Listing (English — United States, `en-US`)

### App Name (Max 30 characters — 8 used)
```text
Selfware
```
*(Optional display variant: `Selfware Substrate` — 18 characters.)*

### Short Description (Max 80 characters — 72 used)
```text
Build private micro-apps by voice on-device. Encrypted vault, 0 B cloud.
```

### Full Description (Max 4,000 characters)
```text
Selfware turns your Android phone into a private, voice-guided workspace that creates and runs personal micro-apps entirely on your own device.

Describe a tracker, timer, checklist, budget log, or private journal using your voice or keyboard. Selfware translates your intent into a native Material 3 Jetpack Compose interface stored in a hardware-backed encrypted vault — with zero user accounts, zero ads, zero tracking SDKs, and zero cloud inference.

CREATE PERSONAL MICRO-APPS ON-DEVICE
• Voice or Text Morphing: Tap the Voice Morph Orb and describe what you want — such as "Become a Pomodoro focus timer," "Become a private migraine tracker," or "Become an encrypted expense log."
• 25 Pre-Compiled Native Material 3 Widgets: Every micro-app renders using native 120 Hz Jetpack Compose components (cards, KPI metrics, line and bar charts, sliders, progress bars, checklists, numeric steppers, segmented buttons, date pickers, search bars, forms, tables, timers, responsive grids, and multi-tab layouts) — with zero WebViews and zero downloaded executable scripts.
• Safe Local Workflows & Guardrails: Micro-apps run 9 strictly local actions (append, update, delete, toggle, increment, set state, compute summary, speak locally, and export local CSV/JSON/Markdown) bounded by deterministic validation guardrails.
• One-Tap Atomic Rollback: Every edit stores an immutable encrypted snapshot first so you can undo any change cleanly in one tap.

PRIVACY VERIFIED AT THE OS KERNEL LEVEL
• Air-Gap Hard Lock (On by Default): Runs in Sovereign Device Only mode, blocking outbound downloads and LAN pairing completely.
• Live Privacy Ledger + Android Post-Lock TrafficStats Delta: Inspect both the Rust egress ledger and Android's post-lock per-UID TrafficStats TX byte delta directly inside the app (`post_lock_uid_tx_delta == 0` under Air-Gap Hard Lock, failing closed to `UNMEASURED` on unsupported, wrapped, or ambiguous counters).
• Honest Android Keystore Encryption: Every micro-app bundle, record store, and version snapshot is encrypted at rest with AES-256-GCM using a 32-byte key wrapped by Android Keystore StrongBox or Hardware TEE when hardware-attested, while explicitly reporting software/unverified keystore fallback (and blocking hardware-required remote approval signing) when hardware attestation is absent. Cloud backup and device transfer extraction are explicitly disabled.
• 100% On-Device Speech Recognition: Uses Android's local createOnDeviceSpeechRecognizer API (Android 12+) and fails closed rather than streaming microphone audio to cloud servers.

OPTIONAL ON-DEVICE AI MODELS
• Works immediately offline out of the box with no model downloads required.
• When you opt in via the Model Manager, download SHA-256 verified open-weight GGUF models (FunctionGemma 270M router and LFM3-1.7B GSQ-RCO builder) directly onto your phone using a compact 4-bit RotatedQ4_0 KV cache — or sideload weights locally over USB while Air-Gap Hard Lock stays ON.

ZERO-TRUST PERIPHERAL GOVERNANCE
• Optional hardware peripheral access (haptics, motion/barometer sensors, BLE health monitors, NFC tags, USB-C OTG devices, local optical QR/OCR) is deny-by-default with per-app consent, foreground-only checks for sensitive hardware, zero-PII audit logs, and an instant kill-switch.

OPEN & HONEST
• No login. No ads. Advertising ID permission explicitly stripped.
• Personal health or wellness trackers created in Selfware are for personal logging and organization only and are not medical devices or clinical advice.
```

### Release Notes (`<en-US>`, Max 500 characters — 492 used)
```text
Initial release of Selfware for Android (arm64-v8a, Android 12+):
• Speak or type to create declarative personal micro-apps with 25 native Material 3 Compose widgets
• AES-256-GCM encrypted local vault (StrongBox/TEE hardware key wrapping when attested; software fallback reported honestly) + 1-tap rollback
• Live Privacy Ledger verifying post-lock TrafficStats UID TX delta == 0 B (fail-closed UNMEASURED if unsupported)
• Optional SHA-256 verified on-device GGUF models + Phi (Φ) companion
```

### Category, Tags & Store Metadata
- **App Type:** `App` (Free, No Ads, No In-App Purchases)
- **Category:** `Productivity`
- **Tags (up to 5):** `Productivity`, `Tools`, `Offline`, `Personalization`, `Utilities`
- **Website:** `https://selfware.design`
- **Privacy Policy URL:** `https://selfware.design/privacy` *(must be live over HTTPS prior to submission)*
- **Support Email:** `support@selfware.design` *(replace with monitored release contact before upload)*

---

## 2. Google Play Data Safety Form — Exact Answers

| Data Safety Section / Question | Exact Answer | Codebase Proof |
|---|---|---|
| **Does your app collect or share any of the required user data types?** | **No** | Zero analytics, zero crash-reporting SDKs, zero ad SDKs, zero backend servers. `AD_ID` permission explicitly stripped (`tools:node="remove"` in `AndroidManifest.xml`). |
| **Data Collected** | **No data collected** | All voice transcripts, micro-app bundles, records, and peripheral readings remain strictly inside app-private storage (`no_backup` / files dir). |
| **Data Shared with Third Parties** | **No data shared** | Under default `PrivacyMode.SOVEREIGN_DEVICE_ONLY` (Air-Gap Hard Lock ON), the ledger baselines `TrafficStats.getUidTxBytes(Process.myUid())` at lock engagement and verifies the post-lock UID TX delta (`post_lock_uid_tx_delta == 0`, failing closed to `UNMEASURED` on unsupported `-1`, wrapped, or ambiguous counters; verified in `SelfwareSubstrateInstrumentedTest.kt` and `PrivacyLedgerScreen.kt`). |
| **At-Rest Security & Backup Posture** | AES-256-GCM encrypted vault with a 32-byte key wrapped by Android Keystore **StrongBox** or **Hardware TEE** when hardware-attested, while explicitly reporting software/unverified keystore fallback (and blocking hardware-required remote approval signing) when hardware attestation is absent; `allowBackup="false"`, `fullBackupContent="false"`, `data_extraction_rules.xml` excludes `root`, `file`, `database`, and `sharedpref` from both `cloud-backup` and `device-transfer`. | `StrongBoxKeystoreManager.kt`, `crates/selfware-mobile/src/vault.rs`, `data_extraction_rules.xml`. |
| **Optional User-Initiated Downloads / LAN Sync** | Not developer data collection | `INTERNET` is disabled by default under Air-Gap Hard Lock. If the user explicitly disables Air-Gap Hard Lock to download open-weight GGUF models from Hugging Face, transfers use TLS (`usesCleartextTraffic="false"`, `network_security_config.xml`) with zero user accounts, cookies, or telemetry, and SHA-256 verification. Optional LAN pairing connects only to user-specified local RFC-1918 addresses. |
| **Independent Security Review Badge** | **No** *(do not claim MASA unless formally audited)* | Honest status only (`AGENTS.md` Rule 3). |

---

## 3. Content Rating (IARC) & App Content Declarations

| Play Console Declaration | Exact Selection | Notes |
|---|---|---|
| **IARC Content Rating Category** | **Utility, Productivity, Communication, or Other** | Answer **No** to violence, sexuality, language, controlled substances, user-to-user sharing/chat, location sharing with others, digital purchases, and unrestricted web browsing. Expected ratings: **ESRB Everyone (E)**, **PEGI 3**, **USK 0**, **ACB G**. |
| **Target Audience** | **13–15, 16–17, 18 and over** *(Not primarily directed at children under 13)* | Avoids Families Policy extra review unless intentionally targeting kids. |
| **Ads** | **No, my app does not contain ads** | Verified zero ad SDKs + `AD_ID` removed. |
| **App Access** | **All functionality is available without special access** | Works immediately out of the box with no sign-in and no internet required. |
| **News App** | **No** | — |
| **COVID-19 Contact Tracing / Status** | **No** | — |
| **Government Apps** | **No** | — |
| **Financial Features** | **My app doesn't provide any financial features** | Personal offline expense tracking/budgeting notebooks do not move money, offer loans, or connect to financial institutions. |
| **Health Apps Declaration** | Select **Activity and Fitness** / **Personal Wellness Tracking** ONLY if positioning wellness templates prominently; otherwise **My app does not have any health features** *(Note: because Selfware is a general-purpose micro-app workspace where users may build personal migraine/sleep/heart-rate trackers, include the honest non-medical disclaimer in the listing and verify Play Console's current Health Apps questionnaire during upload — never claim medical diagnosis, treatment, or FDA clearance).* | Strictly personal self-logging; not a medical device. |
| **AI-Generated Content Policy** | Declare on-device local generative AI (optional open-weight GGUF models) with deterministic structural guardrails (`validate_micro_app_bundle`, `check_safe_text`, closed 25-widget schema, zero open-ended web content publishing or sharing to other users). | All outputs stay private on the user's own device; includes one-tap Undo/Rollback and built-in deterministic validation. |

---

## 4. Play Console Permission Declaration & Justification Notes

Use these exact statements if Google Play Console prompts for permission justifications during App Content review:

### Currently Declared in `AndroidManifest.xml`
- **`android.permission.RECORD_AUDIO`**:
  > Requested at runtime only when the user taps the Voice Morph button to speak a micro-app instruction. Processed 100% on-device via Android's `SpeechRecognizer.createOnDeviceSpeechRecognizer` (API 31+) and local 16 kHz PCM capture (`VoiceGuideManager.kt`). Fails closed if on-device speech recognition is unavailable; zero audio is uploaded or shared.
- **`android.permission.INTERNET`**:
  > Strictly idle under default Air-Gap Hard Lock (`post_lock_uid_tx_delta == 0` verified via `TrafficStats`, failing closed to `UNMEASURED` on unsupported, wrapped, or ambiguous counters). Activated only when the user explicitly toggles off Air-Gap Hard Lock to (1) download SHA-256 verified open-weight GGUF models for local on-device inference, or (2) pair over local RFC-1918 LAN mTLS with a user-owned workstation. `usesCleartextTraffic="false"` is enforced app-wide.

### Optional Peripheral Permissions (Only If Enabled in Release Manifest)
*(See [`play_store_manifest_checklist.md`](play_store_manifest_checklist.md) — only declare permissions whose interactive user-facing triggers are enabled in the shipped build.)*
- **`android.permission.VIBRATE`** *(Normal permission — no runtime prompt)*:
  > Drives local tactile haptic feedback (`AndroidPeripheralBridge.triggerHaptic`) for timers, breathing pacers, and micro-app interactions.
- **`android.permission.BLUETOOTH_SCAN` (with `android:usesPermissionFlags="neverForLocation"`) + `android.permission.BLUETOOTH_CONNECT`**:
  > Requested at runtime only when a user creates or opens a local BLE micro-app (e.g., Bluetooth SIG Heart Rate `0x180D`, Weight Scale `0x181D`, Health Thermometer `0x1809`, or ESP32 Nordic UART). Never used for physical location inference; MAC addresses are one-way SHA-256 hashed (`ble_<16 hex>`) locally and never transmitted off-device.
- **`android.permission.NFC`** *(Normal permission — foreground-only)*:
  > Used strictly in the foreground when the user taps an NFC NDEF tag (e.g., medication bottle or cabinet inventory check-in) inside an NFC-enabled micro-app.
- **`android.permission.CAMERA`**:
  > Requested at runtime only when the user invokes a local optical scan (QR/barcode, receipt/label OCR) or LED torch toggle. Images remain encrypted inside the local sandbox and are never uploaded.
- **`android.permission.ACCESS_FINE_LOCATION` / `ACCESS_COARSE_LOCATION`** *(Only if Local GNSS micro-apps are enabled)*:
  > Foreground-only (`requires_foreground = true`, **NEVER** `ACCESS_BACKGROUND_LOCATION`), requested strictly when the user creates an offline trail/waypoint logger. Coordinates stay strictly in the encrypted local vault.
- **`android.permission.USE_BIOMETRIC`**:
  > Allows the user to optionally gate sensitive micro-apps (e.g., private voice journals or medication logs) behind Android `BiometricPrompt` + hardware-attested StrongBox/TEE authentication (explicitly reporting software/unverified keystore fallback and blocking hardware-required remote approval signing when hardware attestation is absent).
