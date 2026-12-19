# Apple App Store Connect Metadata — Selfware (iOS)

Ready-to-paste submission copy, Privacy Nutrition Label answers, Export Compliance guidance, and App Store Review Notes (specifically addressing **App Review Guideline 2.5.2**).

> **Bundle Identifier:** `design.selfware.substrate`  
> **Release Version:** `0.9.22` (`MARKETING_VERSION = "0.9.22"`, `CFBundleShortVersionString = "$(MARKETING_VERSION)"`)  
> **Minimum iOS:** `17.0` (`146` C99 exports via `SelfwareCore.xcframework` / `146` JNI exports parity on Android)  
> **Device Family Note:** `project.yml` currently sets `TARGETED_DEVICE_FAMILY: "1,2"` (iPhone + iPad). Either upload 13" iPad Pro screenshots (`2064x2752`) alongside iPhone screenshots, or switch `TARGETED_DEVICE_FAMILY` to `"1"` before archiving if shipping iPhone-first.

---

## 1. App Information & Localized Listing (English — U.S.)

### App Name (Max 30 characters — 8 used)
```text
Selfware
```

### Subtitle (Max 30 characters — 28 used)
```text
Private On-Device Micro-Apps
```

### Promotional Text (Max 170 characters — 165 used; editable without a new binary)
```text
Speak to build personal trackers, timers, and journals right on your iPhone. 100% on-device voice, AES-256 encrypted storage, instant rollback, and 0 B cloud egress.
```

### Keywords (Max 100 characters — 95 used; comma-separated, no spaces after commas)
```text
offline,private,micro-apps,voice,tracker,journal,habit,timer,encrypted,local,ai,sovereign,notes
```

### Primary & Secondary Categories
- **Primary Category:** `Productivity`
- **Secondary Category:** `Utilities`

### Age Rating
- **Rating:** `4+`
- **Questionnaire Answers:** Select **None** for all cartoon/realistic violence, profanity/crude humor, mature/suggestive themes, horror/fear, medical/treatment claims (personal wellness logging only, not clinical diagnosis), alcohol/tobacco/drugs, simulated gambling, sexual content, unrestricted web access, and gambling/contests.
- **Made for Kids:** `No`

### URLs & Contact Placeholders
- **Marketing URL:** `https://selfware.design`
- **Support URL:** `https://github.com/architehc/selfware/issues` *(or dedicated support page on `https://selfware.design/support`)*
- **Privacy Policy URL:** `https://selfware.design/privacy` *(must be publicly reachable over HTTPS before submitting)*
- **Copyright:** `© 2026 Selfware Contributors`

---

## 2. Full Description (Max 4,000 characters)

```text
Selfware turns your iPhone into a private, voice-guided workspace for building and using personal micro-apps entirely on your own device.

Describe a tracker, timer, checklist, budget log, or private journal with your voice or keyboard. Selfware translates your request into a native SwiftUI interface backed by an encrypted local vault — with zero accounts, zero ads, zero telemetry, and zero cloud inference.

HOW IT WORKS
• Speak or Type to Morph: Tap the Voice Morph Orb and say what you need — for example, "Become a private migraine tracker," "Become a Pomodoro focus timer," or "Become an encrypted expense log."
• 28 Pre-Compiled Native SwiftUI Widgets: Every micro-app renders with native 120 Hz SwiftUI components (cards, metrics, line and bar charts, sliders, checklists, timers, forms, numeric steppers, segmented controls, date pickers, search bars, suggestion chips, Kanban boards, flashcard decks, responsive grids, and multi-tab layouts).
• Safe Local Workflows & Guardrails: Micro-apps run a closed set of 10 strictly local actions (add, update, toggle, increment, delete, summarize, speak locally, set state, invoke approved local peripherals via InvokePeripheral, and export local CSV/JSON/Markdown files) protected by deterministic validation rules.
• One-Tap Atomic Rollback: Every edit saves an immutable encrypted snapshot first. If you change your mind after morphing a layout, revert cleanly in one tap.

BUILT FOR PRIVACY YOU CAN VERIFY
• Air-Gap Hard Lock (On by Default): Enforce Sovereign Device Only mode to block outbound model downloads and LAN pairing completely.
• Live Privacy Ledger: Inspect real-time cloud egress counters (0 B sent under Air-Gap Hard Lock), active encryption posture, and SHA-256 model integrity hashes at any time.
• Hardware-Isolated Encryption: All micro-app definitions, personal records, and version snapshots are encrypted at rest with AES-256-GCM using a 32-byte key stored strictly on-device in the iOS Keychain (never synced to iCloud Keychain and excluded from cloud backups).
• 100% On-Device Speech Recognition: Voice input requires Apple's on-device speech recognition and fails closed rather than uploading audio to external servers.

OPTIONAL ON-DEVICE AI MODELS
• Works immediately offline out of the box with no downloads required.
• When you choose to enable neural synthesis, the built-in Model Manager lets you download open-weight GGUF models (FunctionGemma 270M router and LFM3-1.7B GSQ-RCO builder) directly onto your phone using a 4-bit RotatedQ4_0 KV cache sized to your iPhone's memory tier.
• Every downloaded weight file is verified with a streaming SHA-256 digest check before loading, and you can also sideload models offline via Files or AirDrop while keeping Air-Gap Hard Lock enabled.

ZERO-TRUST PERIPHERALS (WHEN ENABLED)
• Hardware access is deny-by-default with explicit per-app grants, foreground-only enforcement for sensitive sensors, and an instant kill-switch to revoke grants at any time.

OPEN & HONEST
• No login required. No subscription walls. No tracking SDKs.
• Personal health or wellness trackers you build in Selfware are for personal organization and self-logging only and are not medical devices or clinical advice.
```

### What's New in This Version (Release Notes)
```text
Initial release of Selfware v0.9.22 for iOS (iOS 17.0+):
• Voice-guided declarative micro-app creation across 28 native SwiftUI widgets
• Local AES-256-GCM encrypted vault with Keychain-isolated keys and one-tap atomic version rollback
• Live Sovereign Privacy Ledger with Air-Gap Hard Lock (0 B cloud egress)
• Built-in Model Manager with SHA-256 verified on-device GGUF installs and 4-bit RotatedQ4_0 KV memory budgeting
• Animated native vector companion Phi (Φ) with local lip-sync
```

---

## 3. App Privacy Nutrition Label (App Store Connect)

| App Store Connect Prompt | Exact Selection | Engineering Verification |
|---|---|---|
| **Do you or your third-party partners collect data from this app?** | **No, we do not collect data from this app** (`Data Not Collected`) | Zero analytics, zero crash-reporting SDKs, zero ad SDKs, zero backend servers, zero user accounts. `PrivacyInfo.xcprivacy` declares `NSPrivacyTracking = false` and `NSPrivacyCollectedDataTypes = []`. |
| **Voice / Audio Data** | Not Collected | `VoiceGuideEngine.swift` enforces `requiresOnDeviceRecognition = true` on `SFSpeechRecognizer`; audio never leaves the device. |
| **User Content (Micro-Apps, Journals, Expenses, Health Logs)** | Not Collected | Encrypted locally in `<Application Support>/SelfwareSubstrate/vault` via AES-256-GCM with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`, and `isExcludedFromBackup = true`. |
| **Identifiers / Device ID / Diagnostics** | Not Collected | Zero IDFA/IDFV telemetry, zero crash uploaders. `PeripheralAuditEntry` stores only zero-PII structural codes in bounded local RAM. |
| **Optional User-Initiated Model Downloads** | Not Data Collection by Developer | Disabled by default under Air-Gap Hard Lock. If the user manually turns off Air-Gap Hard Lock and taps Download in Model Manager, `LocalModelInstaller` performs an ephemeral (`URLSessionConfiguration.ephemeral`) HTTPS GET to public Hugging Face GGUF URLs with zero account cookies, zero user identifiers, and streaming SHA-256 digest verification. |

---

## 4. Export Compliance (`ITSAppUsesNonExemptEncryption` — AES-256-GCM + ML-KEM-768 + ML-DSA-65)

Selfware uses standardized NIST cryptographic primitives across Apple OS frameworks and statically linked Rust crates inside `SelfwareCore.xcframework`:
1. **Apple OS Frameworks (`CryptoKit`, `Security.framework` Keychain & Secure Enclave, `URLSession` TLS):** SHA-256 integrity hashing of GGUF model weights, Secure Enclave P-256 hardware device attestation, Keychain storage of the 32-byte device master key, and OS-provided TLS 1.3 transport (standard Apple OS cryptography).
2. **Pure-Rust `AES-256-GCM` (`aes-gcm` crate — NIST FIPS 197 / SP 800-38D) in `crates/selfware-mobile/src/vault.rs` & `pq_identity.rs`:** Authenticated symmetric encryption used to protect local on-device micro-app vault files (`bundle.enc`, `data.enc`, `snapshots/v*.enc`, `prefs/user_prefs_v1.enc`) at rest and hybrid post-quantum key-wrapping envelopes.
3. **Pure-Rust `ML-KEM-768` (`ml-kem` crate — NIST FIPS 203 Module-Lattice-Based Key-Encapsulation Mechanism) in `crates/selfware-mobile/src/pq_identity.rs`:** Standardized post-quantum KEM used for sovereign local/mesh key encapsulation and hybrid symmetric key wrapping alongside `AES-256-GCM` and HKDF-SHA256.
4. **Pure-Rust `ML-DSA-65` (`ml-dsa` crate — NIST FIPS 204 Module-Lattice-Based Digital Signature Standard) + `Ed25519` (`ed25519-dalek`) in `crates/selfware-mobile/src/pq_identity.rs`:** Standardized post-quantum + classical digital signatures used strictly for sovereign device identity authentication, micro-app bundle provenance verification, and local peer pairing authentication.

### Export-Compliance Classification & Pre-Submission Verification
`mobile/ios/SelfwareSubstrateApp/Info.plist` currently sets `<key>ITSAppUsesNonExemptEncryption</key><false/>`. Because non-OS Rust implementations of **`AES-256-GCM`**, **`ML-KEM-768`**, and **`ML-DSA-65`** are statically linked into `SelfwareCore.xcframework`, confirm the applicable export-compliance path before releasing to external TestFlight or App Store territories:
- **Path A (Publicly Available Open-Source Notification — 15 CFR § 742.15(b) / EAR ECCN 5D002 TSU):** Because `selfware` is MIT-licensed open-source software publicly available at `https://github.com/architehc/selfware` with zero proprietary/unpublished algorithms (all ciphers implement published NIST FIPS 197, FIPS 203, and FIPS 204 standards), verify that the 15 CFR § 742.15(b) public source-code URL notification email to BIS (`crypt@bis.doc.gov`) and the ENC Encryption Request Coordinator (`enc@nsa.gov`) explicitly lists `AES-256-GCM`, `ML-KEM-768`, and `ML-DSA-65`. Publicly available open-source encryption software notified under 15 CFR § 742.15(b) is released from EAR encryption registration/reporting gates.
- **Path B (App Store Connect Export Compliance Documentation):** If distributing a proprietary/forked build without a § 742.15(b) open-source notification, set `ITSAppUsesNonExemptEncryption` according to Apple's App Store Connect Export Compliance questionnaire (note: `ML-DSA-65` / `Ed25519` digital signatures and authentication-only operations are exempt, while non-OS `AES-256-GCM` + `ML-KEM-768` confidentiality/key-encapsulation primitives require either the § 742.15(b) open-source filing or annual self-classification / CCATS documentation).
- **France ANSSI Declaration:** When distributing in France with statically linked non-OS `AES-256-GCM` and `ML-KEM-768`, confirm whether the French ANSSI declaration applies in App Store Connect.

---

## 5. App Store Review Notes (Copy-Paste into App Store Connect)

```text
APP REVIEW NOTES — SELFWARE (GUIDELINE 2.5.2 & PRIVACY VERIFICATION)

1. No Account Required & Works Fully Offline (Airplane Mode):
Selfware requires no sign-in, no account, and no internet connection. Every feature can be tested immediately on launch in Airplane Mode.

2. Strict Compliance with App Review Guideline 2.5.2 (No Downloaded or Interpreted Executable Code):
Selfware allows users to create personal "micro-apps" via voice or text, but micro-apps are 100% declarative JSON data bundles—never executable code:
• Closed Native Widget Catalog: Every micro-app UI is decoded into a closed Rust/Swift enum of 28 pre-compiled native SwiftUI widgets (VStack, HStack, Grid, Card, Text, Markdown, Metric, LineChart, List, Table, Form, TextInput, Toggle, Button, Timer, VoicePromptButton, TabGroup, Slider, ProgressBar, BarChart, Checklist, NumberInput, SegmentedControl, DatePicker, SearchBar, SuggestionChips, KanbanBoard, FlashcardDeck) bounded to max tree depth 12 and max 256 nodes.
• Closed Local Workflow Actions: Every interaction dispatches to a closed set of 10 strictly local data operations (AppendRecord, UpdateRecord, DeleteRecord, ToggleRecordField, IncrementField, SetStateValue, ComputeSummary, SpeakText, ExportLocalFile, InvokePeripheral) validated against deterministic guardrails (field length, numeric ranges, max collection size, ForbidNetworkEgress, RequireLocalStorageOnly).
• Zero Scripts, Zero WebViews, Zero JIT: The app binary contains zero WKWebView instances, zero JavaScriptCore / JS engines, zero eval/JIT compilers, and zero dynamic library loading. The built-in validator (crates/selfware-mobile/src/micro_app.rs::check_safe_text) actively rejects any <script>, <iframe>, javascript:, eval(, fetch(, shell command, or external URL payloads.
• Optional GGUF Files Are Inert Data Weights: In the Models tab, users may optionally download open-weight GGUF model files (FunctionGemma 270M and LFM3-1.7B GSQ-RCO) over HTTPS when Air-Gap Hard Lock is toggled off. These files are pure numerical tensor weights (not executable binaries or scripts) and are verified against hardcoded SHA-256 digests before loading into the pre-compiled Metal/CPU inference engine bundled in the app.

3. Privacy & Zero-Trust Permissions:
• Air-Gap Hard Lock is ON by default (PrivacyMode::SovereignDeviceOnly), verifiable live in the Privacy Ledger tab (Cloud Bytes Sent: 0 B).
• Microphone & Speech Recognition are requested only when the user taps the Voice Morph Orb, and Apple Speech is configured strictly with requiresOnDeviceRecognition = true (failing closed if unavailable; no cloud transcription).
• All user data is stored locally in the app sandbox, encrypted with AES-256-GCM using a Keychain key with kSecAttrSynchronizable = false and excluded from iCloud backup.

4. Quick Reviewer Test Walkthrough (~60 seconds):
Step 1: Launch Selfware (works in Airplane Mode). Tap any example chip on the home canvas (e.g., "Become a Pomodoro focus timer" or "Become a private migraine tracker"), or type a custom request in the input bar and submit.
Step 2: Interact with the generated native SwiftUI controls (sliders, forms, checklists, timers, charts). Tap "Undo / Rollback" after making an edit to verify atomic version snapshot restoration.
Step 3: Open the "Privacy" tab to inspect the live Privacy Ledger showing Cloud Bytes Sent: 0 B, Air-Gap Hard Lock: ON, and AES-256-GCM encrypted vault status.
Step 4: Open the "Models" tab to inspect the device Jetsam memory tier readout and SHA-256 pinned model catalog (downloads remain blocked while Air-Gap Hard Lock is ON).
```
