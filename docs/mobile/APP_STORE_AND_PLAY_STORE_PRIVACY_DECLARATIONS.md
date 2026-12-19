# App Store & Google Play Privacy, Security & Compliance Declarations — Selfware Substrate

> **Application / Bundle Identifier:** `design.selfware.substrate`  
> **Platforms:** iOS / iPadOS `16.0+` (`arm64`) · Android `10+` (`minSdk = 29`, `targetSdk = 35`, `arm64-v8a`, Android 15/16 16 KB page-size compliant)  
> **Privacy Posture:** **Air-Gap Hard Lock ON by default** (`PrivacyMode::SovereignDeviceOnly`, **`0 B` ambient cloud egress**, zero analytics/crash/ad SDKs, zero accounts)  
> **Evidence Standard:** Every claim below is anchored to checked-in source files, Core Lean 4 theorems (`formal/*.lean`), and directly measured verification receipts (`AGENTS.md` Rules 3 & 4).

---

## 1. Executive Summary & Verifiable Zero-Egress Architecture

Selfware Substrate is a 100% on-device voice-guided micro-app substrate backed by a statically linked pure-Rust core (`crates/selfware-mobile`).

| Guarantee | Measured / Verified Evidence | Source Artifact |
|---|---|---|
| **Ambient Cloud Egress (Idle & In-Bubble)** | **`0 B`** (`PrivacyMode::SovereignDeviceOnly`, `ambient_egress_bytes == 0`) | `crates/selfware-mobile/src/privacy.rs`, `formal/DeviceCapabilityHonestyBounds.lean::bubble_zero_ambient_egress`, live Android `TrafficStats` UID TX = `0 B` |
| **Third-Party Tracking / Ad / Crash SDKs** | **0 SDKs** (`AD_ID` stripped with `tools:node="remove"`, `NSPrivacyTracking = false`) | `mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy`, `mobile/android/SelfwareSubstrate/app/src/main/AndroidManifest.xml`, `scripts/audit_privacy_preservation_redteam.py` (Layer 1) |
| **At-Rest Vault Encryption** | **AES-256-GCM** (`aes-gcm 0.10`, NIST SP 800-38D) with hardware-isolated 32 B master key | iOS: Apple **Secure Enclave / Keychain** (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`, `isExcludedFromBackup = true`); Android: **Android Keystore StrongBox** (`setIsStrongBoxBacked(true)` + hardware TEE fallback in `StrongBoxKeystoreManager.kt`), `allowBackup="false"`, `data_extraction_rules.xml` |
| **Post-Quantum Sovereign Identity** | **NIST FIPS 203 `ML-KEM-768`** (`ml-kem 0.3.4`) + **NIST FIPS 204 `ML-DSA-65`** (`ml-dsa 0.1.2`), `0 B` seed/biometric egress | `crates/selfware-mobile/src/pq_identity.rs`, `formal/PqWalletAndPercolatorSafetyBounds.lean::seed_never_exfiltrated_to_unsafe_sink`, `formal/HardwareSetupAndHumanPqAttestationBounds.lean::biometric_template_zero_egress` |
| **Android 15/16 16 KB ELF Page Alignment** | **`3 / 3` `.so` PASS (`p_align = 0x4000`, `16,384 B`)**, uncompressed 16 KB ZIP-aligned | `scripts/verify_android_16kb_elf.py` on `app-debug.apk` (Section 4 below) |
| **Optional On-Demand Model Downloads** | Blocked by default under Air-Gap Hard Lock; requires explicit user **Wi-Fi opt-in consent**, Lean `HWI1` RAM/disk preflight, strict Lean `DH2` 4-bit KV floor, and streaming **SHA-256** verification with **tamper quarantine** | `scripts/verified_model_catalog.py`, `mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ModelManagerView.swift`, `crates/selfware-mobile/src/privacy.rs` |

---

## 2. Apple App Store Connect — "App Privacy" Nutrition Label (All 14 Categories)

### 2.1 Top-Level App Store Connect Questionnaire Selection

- **Question:** *"Do you or your third-party partners collect data from this app?"*
- **Exact Answer:** **`No, we do not collect data from this app`** -> Displays Apple's **`Data Not Collected`** privacy nutrition badge.
- **Tracking Declaration:** **`No`** (`NSPrivacyTracking = false`, `NSPrivacyTrackingDomains = []`, `NSPrivacyCollectedDataTypes = []`).

### 2.2 Exhaustive Audit Across All 14 Apple App Privacy Categories

| # | Apple App Privacy Category | Apple Sub-Types Covered | App Store Selection | On-Device Processing & Codebase Proof |
|---:|---|---|---|---|
| 1 | **Contact Info** | Name, Email Address, Phone Number, Physical Address, Other User Contact Info | **Not Collected** | Zero user accounts, zero sign-up flows, zero forms transmitted off-device. |
| 2 | **Health & Fitness** | Health, Fitness | **Not Collected** | User-built migraine/sleep/medication trackers and optional on-device MedGemma 2 E4B clinical discussion prep (`HAI-DEF` non-diagnostic framing) remain strictly in the local AES-256-GCM vault (`0 B` cloud upload). `crates/selfware-mobile/src/social_airlock.rs` (`detect_medgemma_clinical_leaks`) actively blocks PHI, ICD-10 codes, lab transcripts, and medication dosages from outbound shares. |
| 3 | **Financial Info** | Payment Info, Credit Info, Other Financial Info | **Not Collected** | Free app with zero StoreKit IAP, zero payment processors, and zero banking APIs. Local budget/expense trackers and post-quantum wallet keys stay strictly in local encrypted storage (`seed_never_exfiltrated_to_unsafe_sink`). |
| 4 | **Location** | Precise Location, Coarse Location | **Not Collected** | Zero location telemetry or third-party map/ad SDKs. Any optional local GNSS/waypoint log stays exclusively in the encrypted local sandbox; background location is never requested. |
| 5 | **Sensitive Info** | Biometric Data, Racial/Ethnic, Political, Religious, Genetic, Disability, Pregnancy/Childbirth, Sexual Orientation, Trade Union | **Not Collected** | Face ID / Touch ID / Secure Enclave authentication runs strictly via Apple `LocalAuthentication.framework` and `CryptoKit.SecureEnclave` (`PqIdentityBridge.swift`); `0 B` biometric template bytes ever leave silicon (`biometric_template_zero_egress`). |
| 6 | **Contacts** | Contacts | **Not Collected** | No `NSContactsUsageDescription` in `Info.plist`; Contacts / AddressBook frameworks are not linked or accessed. |
| 7 | **User Content** | Emails/Text Messages, Photos/Videos, Audio Data, Gameplay Content, Customer Support, Other User Content | **Not Collected** | Voice commands enforce `SFSpeechRecognizer` `requiresOnDeviceRecognition = true` (fails closed instead of uploading audio); OCR uses Apple on-device `Vision.framework` (`VNRecognizeTextRequest`); micro-app JSON bundles, records, and version snapshots are encrypted locally with AES-256-GCM and marked `isExcludedFromBackup = true`. |
| 8 | **Browsing History** | Browsing History | **Not Collected** | Zero `WKWebView` instances, zero embedded browsers, zero URL history collection. |
| 9 | **Search History** | Search History | **Not Collected** | Local vault search (`crates/selfware-mobile/src/vault_query.rs`) executes strictly against local encrypted files in RAM (`0 B` egress). |
| 10 | **Identifiers** | User ID, Device ID | **Not Collected** | Zero IDFA (`AppTrackingTransparency` not needed because tracking is strictly `false`), zero IDFV analytics, zero account IDs. Local `did:swpq1...` identity is derived locally from CSPRNG entropy; BLE MAC addresses are one-way SHA-256 hashed locally (`ble_<16 hex>`). |
| 11 | **Purchases** | Purchase History | **Not Collected** | No StoreKit purchases, subscriptions, or receipt validation servers. |
| 12 | **Usage Data** | Product Interaction, Advertising Data, Other Usage Data | **Not Collected** | Zero analytics SDKs (no Firebase, Amplitude, Mixpanel, Segment, AppsFlyer, Adjust, Datadog, Flurry, Facebook SDK). |
| 13 | **Diagnostics** | Crash Data, Performance Data, Other Diagnostic Data | **Not Collected** | Zero crash-reporting SDKs (no Sentry, Crashlytics, Bugsnag). `PeripheralAuditEntry` stores zero-PII structural codes in bounded local RAM only. |
| 14 | **Other Data** | Any Other Data Types | **Not Collected** | Optional user-initiated GGUF weight downloads are blocked by default under Air-Gap Hard Lock. When explicitly unlocked by the user with Wi-Fi opt-in consent, `LocalModelInstaller` uses `URLSessionConfiguration.ephemeral` (zero cookies, zero user/device headers) to fetch public pinned open-weight GGUF files verified by streaming SHA-256. |

### 2.3 Apple `PrivacyInfo.xcprivacy` (ITMS-91053 Required Reason APIs)

Bundled into `SelfwareSubstrate.app/PrivacyInfo.xcprivacy` via `mobile/ios/SelfwareSubstrateApp/project.yml` (lines 30–31) and verified with `plutil -lint mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy` (`OK`) and Python `plistlib`:

| `PrivacyInfo.xcprivacy` Key / Category | Declared Value / Reason Code(s) | Exact Codebase Call Sites & Justification |
|---|---|---|
| `NSPrivacyTracking` | `false` | Zero tracking across apps/websites. |
| `NSPrivacyTrackingDomains` | `[]` | Zero tracking domains. |
| `NSPrivacyCollectedDataTypes` | `[]` | Zero developer or third-party data collection (`0 B` ambient cloud egress). |
| `NSPrivacyAccessedAPICategoryUserDefaults` | **`CA92.1`** | Strictly app-private non-secret UI/onboarding/consent state accessible only to Selfware Substrate (`UserDefaults.standard` / SwiftUI). Sensitive preferences live encrypted in `<vault>/prefs/user_prefs_v1.enc` (AES-256-GCM). |
| `NSPrivacyAccessedAPICategoryDiskSpace` | **`E174.1`**, **`85F4.1`** | `ApplePeripheralBridge.probeLocalStorageCapacityMb()` (`volumeAvailableCapacityForImportantUsageKey`, `volumeAvailableCapacityKey`, `volumeTotalCapacityKey`) and Rust `model_compatibility.rs` (`statvfs`) display free local storage to the user (`E174.1`) and enforce `512 MiB` storage safety headroom before writing vault snapshots or GGUF weights (`85F4.1`). |
| `NSPrivacyAccessedAPICategoryFileTimestamp` | **`C617.1`** | Rust `std::fs::symlink_metadata` / `File::metadata` (`privacy.rs`, `neural.rs`, `vault.rs`) and Swift `FileManager` call Darwin `lstat`/`fstat`/`stat` strictly inside the app sandbox container for symlink rejection (`O_NOFOLLOW`) and crash-atomic vault snapshots. |
| `NSPrivacyAccessedAPICategorySystemBootTime` | **`35F9.1`** | Rust `std::time::Instant::now()` and Swift `DispatchTime.now().uptimeNanoseconds` (`ApplePeripheralBridge.swift`, `LocalVisionAndVoiceService.swift`) measure elapsed in-app operation latency and timers only. |

### 2.4 iOS `Info.plist` / `project.yml` Usage Rationales & Release Entitlements

- **Usage Descriptions (`mobile/ios/SelfwareSubstrateApp/project.yml` & `Info.plist`):** `NSMicrophoneUsageDescription`, `NSSpeechRecognitionUsageDescription`, `NSLocalNetworkUsageDescription`, `NSFaceIDUsageDescription`, `NSCameraUsageDescription`, `NSBluetoothAlwaysUsageDescription`, `NSMotionUsageDescription`, `NFCReaderUsageDescription`, and `NSLocationWhenInUseUsageDescription` — all explicitly enforce foreground/on-device processing with `0 B` cloud egress.
- **Export Compliance Key (`project.yml` & `Info.plist` — Local / Internal TestFlight Posture Only):** `ITSAppUsesNonExemptEncryption: false` is currently checked into `project.yml` / `Info.plist` **strictly for local simulator validation (`ScreenSizeAndPermissionsXCUITests.swift`) and internal TestFlight testing** during EAR `15 CFR § 740.17(b)(1)` / `§ 742.15(b)` self-classification preparation. **Honest status (`AGENTS.md` Rule 3):** external TestFlight or public App Store submission is gated on the **Pre-App-Store-Public-Release Gate Checklist** in Section 5.3 (recording the filed BIS/NSA `15 CFR § 742.15(b)` / `§ 740.17(e)` receipt ID in `mobile/store-submission/`, or removing `ITSAppUsesNonExemptEncryption = false` so App Store Connect prompts for encryption documentation).
- **Entitlements (`mobile/ios/SelfwareSubstrateApp/Resources/SelfwareSubstrate.release.entitlements`):**
  - `com.apple.developer.kernel.increased-memory-limit = true` (raises iOS Jetsam headroom on 8–12 GB iPhones for Tier 3 MedGemma 2 E4B local weights).
  - `com.apple.developer.nfc.readersession.formats = ["NDEF", "TAG"]` (foreground-only CoreNFC tag check-ins).

---

## 3. Google Play Console — "Data Safety" Questionnaire

### 3.1 Top-Level Questionnaire Responses

| Google Play Data Safety Prompt | Exact Selection | Engineering Proof |
|---|---|---|
| **Does your app collect or share any of the required user data types?** | **No** | Zero analytics/crash/ad SDKs; zero backend servers; `com.google.android.gms.permission.AD_ID` stripped via `tools:node="remove"` in `AndroidManifest.xml`. |
| **Data Collected** | **No data collected** | All voice transcripts, micro-app bundles, records, PQ keys, and peripheral logs remain strictly inside app-private storage (`no_backup` / files dir). |
| **Data Shared with Third Parties** | **No data shared** | Under default `PrivacyMode.SOVEREIGN_DEVICE_ONLY` (Air-Gap Hard Lock ON), kernel-level `TrafficStats.getUidTxBytes(Process.myUid()) == 0 B` (verified on physical Android devices and in `SelfwareSubstrateInstrumentedTest.kt`). |
| **Encryption at Rest & Hardware Key Isolation** | **AES-256-GCM + Android Keystore StrongBox (Hardware TEE fallback)** | All micro-app vaults, records, preferences, and snapshots are encrypted at rest with FIPS-197 / NIST SP 800-38D **AES-256-GCM** (`crates/selfware-mobile/src/vault.rs`) wrapped by a 32-byte key protected by **Android Keystore StrongBox** (`StrongBoxKeystoreManager.kt`, `setIsStrongBoxBacked(true)` with hardware TEE fallback) — mirroring **Apple Secure Enclave / Keychain** on iOS. |
| **Cloud Backup & Device Transfer Exclusion** | **Disabled & Excluded** | `android:allowBackup="false"`, `android:fullBackupContent="false"`, and `res/xml/data_extraction_rules.xml` exclude `root`, `file`, `database`, and `sharedpref` from both `<cloud-backup>` and `<device-transfer>`. |
| **Encryption in Transit** | **N/A (No user data collected)**; TLS enforced for opt-in model downloads | `android:usesCleartextTraffic="false"` + `res/xml/network_security_config.xml` (`cleartextTrafficPermitted="false"`). Optional user-initiated GGUF downloads use pinned HTTPS URLs with zero cookies/accounts and streaming SHA-256 verification. |
| **User Data Deletion Mechanism** | **On-device 1-tap Cryptographic Panic-Wipe & Identity Shred** | Zero cloud accounts or server-side records exist. In-app Panic-Wipe overwrites/deletes all encrypted local files, clears active RAM/KV caches, and destroys the StrongBox/Keystore wrapping key (`burnWallet_leaves_zero_residue`). |
| **Independent Security Review (MASA) Badge** | **No** | Honest status only (`AGENTS.md` Rule 3): never claim external MASA audit until formally completed. |

### 3.2 Complete 14-Category Google Play Data Safety Matrix

| # | Google Play Data Safety Category | Collected? | Shared? | On-Device Processing & Codebase Verification |
|---:|---|---|---|---|
| 1 | **Location** (Approximate / Precise) | **No** | **No** | `BLUETOOTH_SCAN` declares `android:usesPermissionFlags="neverForLocation"` so BLE sensor discovery never accesses GPS; `ACCESS_BACKGROUND_LOCATION` is strictly forbidden. |
| 2 | **Personal info** (Name, Email, User IDs, Address, Phone, Race/Ethnicity, Political/Religious, Sexual Orientation, Other) | **No** | **No** | Zero accounts, zero sign-in, zero personal info transmission. |
| 3 | **Financial info** (User Payment Info, Purchase History, Credit Score, Other Financial Info) | **No** | **No** | Free app, no Play Billing, no banking APIs; local budget/PQ wallet vaults stay encrypted on-device. |
| 4 | **Health and fitness** (Health info, Fitness info) | **No** | **No** | Personal self-logging micro-apps & local MedGemma 2 E4B clinical prep stay encrypted at rest via AES-256-GCM + StrongBox; zero cloud upload; non-diagnostic HAI-DEF disclaimer displayed. |
| 5 | **Messages** (Emails, SMS/MMS, Other In-App Messages) | **No** | **No** | Zero messaging servers, zero SMS permissions. |
| 6 | **Photos and videos** (Photos, Videos) | **No** | **No** | `CAMERA` permission used strictly in foreground for local QR pairing, on-device OCR (`AndroidLocalVisionFastOcr`, zero Play Services/MLKit upload), and air-gapped recovery shard scanning. |
| 7 | **Audio** (Voice/Sound Recordings, Music Files, Other Audio) | **No** | **No** | `RECORD_AUDIO` processed strictly on-device via API 31+ `SpeechRecognizer.createOnDeviceSpeechRecognizer` (16 kHz local PCM fallback on API 29–30); fails closed rather than streaming audio to cloud servers. |
| 8 | **Files and docs** | **No** | **No** | Local micro-app files and encrypted `.swzip` exports remain inside app-private storage or user-initiated scoped `FileProvider` (`/exports/` only). |
| 9 | **Calendar** | **No** | **No** | No calendar permissions declared. |
| 10 | **Contacts** | **No** | **No** | No contacts permissions declared. |
| 11 | **App activity** (App Interactions, In-App Search History, Installed Apps, Other User-Generated Content, Other Actions) | **No** | **No** | Zero telemetry. `USE_BIOMETRIC`, `POST_NOTIFICATIONS`, `BLUETOOTH_CONNECT`, and `NFC` are strictly local on-device permissions. Explicit `<queries>` in `AndroidManifest.xml` are strictly scoped to Solana Seeker hardware attestation / Seed Vault / TEEPIN / ZIP share intents (`QUERY_ALL_PACKAGES` is NEVER requested). |
| 12 | **Web browsing** | **No** | **No** | Zero WebViews and zero browser history access. |
| 13 | **App info and performance** (Crash Logs, Diagnostics, Other Performance Data) | **No** | **No** | Zero crash-reporting or APM SDKs; `TrafficStats` and thermal/RAM diagnostics stay strictly on-device. |
| 14 | **Device or other IDs** | **No** | **No** | `com.google.android.gms.permission.AD_ID` explicitly stripped (`tools:node="remove"`); zero Firebase Instance ID / Android ID collection. |

---

## 4. Android 15 / 16 — 16 KB ELF Page-Size Compliance Proof (`3/3` `.so` `p_align=0x4000`)

Google Play mandates 16 KB ELF `PT_LOAD` page alignment (`p_align >= 0x4000` / `16,384 B`) and uncompressed 16 KB-aligned APK packaging for all 64-bit native `.so` libraries targeting Android 15/16 (`API 35+`).

### 4.1 Build & Packaging Configuration (`mobile/android/SelfwareSubstrate/app/build.gradle.kts`)

- **ABI Filter:** `abiFilters += "arm64-v8a"` (64-bit AArch64 only).
- **Rust `libselfware_mobile.so`:** Built with `RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"`.
- **C99 JNI `libselfware_mobile_jni.so`:** Built with `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON` and `-Wl,-z,max-page-size=16384`.
- **AndroidX `libandroidx.graphics.path.so`:** Explicitly pinned to `androidx.graphics:graphics-path:1.1.0` (NDK r27+ 16 KB-aligned build, overriding Compose BOM's older LLD 14 `1.0.1` binary).
- **APK/AAB Packaging:** `packaging.jniLibs.useLegacyPackaging = false` (stores `.so` uncompressed `ZIP_STORED` at 16 KB-aligned local-header offsets for direct bionic `mmap()`) and `androidResources.noCompress += listOf("gguf", "onnx", "onnx_data")`.

### 4.2 Directly Measured Verification Receipt (`scripts/verify_android_16kb_elf.py`)

Command executed directly against the compiled Android APK:

```bash
python3 scripts/verify_android_16kb_elf.py \
  mobile/android/SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk
```

Exact measured output (**`3/3` PASS, `0` failed, `0` skipped**):

```text
Android 16 KB ELF Alignment Check: PASS (min_align=0x4000 / 16384 B, passed=3, failed=0, skipped_32bit=0)
```

| Native Library (Inside APK) | ELF Class | Arch | `PT_LOAD` Segments | `p_align` | APK ZIP Align (`ZIP_STORED`) | `GNU_RELRO` | Verdict |
|---|---|---|---:|---|---|---|---|
| `lib/arm64-v8a/libandroidx.graphics.path.so` | `ELF64` | `AArch64` | `3` | **`0x4000`** | `OK (0x2aa0000)` | `in-LOAD` | **PASS** |
| `lib/arm64-v8a/libselfware_mobile.so` | `ELF64` | `AArch64` | `4` | **`0x4000`** | `OK (0x40e0000)` | `in-LOAD,16KB-end` | **PASS** |
| `lib/arm64-v8a/libselfware_mobile_jni.so` | `ELF64` | `AArch64` | `4` | **`0x4000`** | `OK (0x2aa8000)` | `in-LOAD,16KB-end` | **PASS** |

- Every `PT_LOAD` segment satisfies `p_align == 0x4000` (`16,384 B`), `(p_vaddr % 0x4000) == (p_offset % 0x4000)`, zero cross-permission 16 KB page overlap, and exact `data_offset % 0x4000 == 0` inside the APK.
- Re-run this exact check on `app-release.aab` / `app-release.apk` prior to every Play Console upload; unit tests live in `scripts/tests/test_verify_android_16kb_elf.py`.

---

## 5. U.S. Export Compliance (EAR 15 CFR § 740.17(b) / § 742.15(b)) & Post-Quantum Cryptography Notes

> *Engineering compliance documentation only — not legal advice. Confirm final export filings with legal counsel if distributing closed-source or commercial derivatives.*

### 5.1 Complete Cryptographic Inventory Shipped in Mobile Binaries

Audited directly from `crates/selfware-mobile/Cargo.toml`, `crates/selfware-mobile/src/pq_identity.rs`, `crates/selfware-mobile/src/vault.rs`, `mobile/ios/`, and `mobile/android/`:

| Algorithm / Primitive | Standard | Implementation Source | Purpose in Selfware Substrate | EAR Category 5 Part 2 Role |
|---|---|---|---|---|
| **AES-256-GCM** | FIPS 197 / NIST SP 800-38D | Pure-Rust `aes-gcm 0.10` (`crates/selfware-mobile/src/vault.rs`, `pq_identity.rs`) | Confidentiality & integrity at rest for local micro-app vaults, records, `user_prefs_v1.enc`, and portable `SWMV` v2 / `SWPQ2:` encrypted backups | Standard symmetric confidentiality encryption (non-OS linked) |
| **ML-KEM-768** | **NIST FIPS 203** | Pure-Rust `ml-kem 0.3.4` (`ek=1,184 B`, `ct=1,088 B`, `seed=64 B`) | Post-quantum key encapsulation for offline `SWMV` v2 portable backup sealing and optional local RFC-1918 private LAN pairing (`SWLAN-PQ1`) | Standard NIST post-quantum key encapsulation / confidentiality (non-OS linked) |
| **ML-DSA-65** | **NIST FIPS 204** | Pure-Rust `ml-dsa 0.1.2` (`vk=1,952 B`, `sig=3,309 B`, `seed=32 B`) | Post-quantum digital signatures for `WorkspaceScm` commit chains, signed `.swzip` workspace bundles, and `swpoh1` Proof-of-Human attestations | **Authentication / digital signature only** (generally excluded from confidentiality encryption controls under EAR Cat. 5 Part 2 Note 3 / authentication carve-out) |
| **SHA-256 / HKDF-SHA256** | FIPS 180-4 / RFC 5869 | Rust `sha2 0.10` + Apple `CryptoKit.SHA256` | Streaming GGUF integrity verification, domain-separated PQ key derivation, zero-PII BLE MAC hashing, Bech32m checksums | Integrity / key derivation (non-confidentiality hashing) |
| **Hardware Key Wrapping** | Apple Secure Enclave / Android StrongBox Keystore | OS frameworks (`Security.framework`, `LocalAuthentication.framework`, `StrongBoxKeystoreManager.kt`) | Wraps local 32 B vault master key in device silicon | OS-provided standard platform cryptography |
| **TLS 1.2 / 1.3** | RFC 8446 | OS `URLSession` (iOS) / Android platform TLS (`network_security_config.xml`) | Optional user-initiated pinned GGUF HTTPS downloads and optional RFC-1918 private LAN mTLS | OS-provided standard transport security |

### 5.2 Current Plist Posture & Regulatory Compliance Paths (EAR 15 CFR § 740.17(b)/(e) & § 742.15(b))

> **Honest Current Repo Status (`AGENTS.md` Rule 3):** `mobile/ios/SelfwareSubstrateApp/Info.plist` and `mobile/ios/SelfwareSubstrateApp/project.yml` currently set `ITSAppUsesNonExemptEncryption = false` **ONLY for local simulator builds (`ScreenSizeAndPermissionsXCUITests.swift`) and internal TestFlight testing** under EAR `15 CFR § 740.17(b)(1)` self-classification preparation. No external BIS/NSA filing receipt is claimed in-repo yet.

Because `aes-gcm 0.10`, `ml-kem 0.3.4`, and `ml-dsa 0.1.2` are statically linked pure-Rust crates inside `SelfwareCore.xcframework` / `libselfware_mobile.so` (i.e., **not** exclusively calling Apple/Android OS cryptography APIs), shipping with `ITSAppUsesNonExemptEncryption = false` to **external TestFlight or public App Store distribution** requires completing **one** of the two regulatory paths below (or removing `ITSAppUsesNonExemptEncryption = false` so App Store Connect explicitly prompts for encryption documentation):

1. **Path A — Publicly Available Open-Source Notification (15 CFR § 742.15(b)) [Recommended for Open-Source MIT Releases]:**
   - `selfware` is MIT-licensed open-source software publicly published at `https://github.com/architehc/selfware`.
   - Under **15 CFR § 742.15(b)**, publicly available encryption source code (and object code compiled directly from that public source code) is **not subject to the EAR** once the developer sends the required public URL notification email to BIS (`crypt@bis.doc.gov`) and NSA (`enc@nsa.gov`) referencing the public repository URL whenever cryptographic functionality is first posted or materially updated (specifically noting standard **AES-256-GCM**, **NIST FIPS 203 `ML-KEM-768`**, and **NIST FIPS 204 `ML-DSA-65`**).
   - Record the sent notification timestamp and BIS/NSA submission receipt ID in `mobile/store-submission/` before retaining `<key>ITSAppUsesNonExemptEncryption</key><false/>` (exempt / not subject to EAR) for public App Store distribution.

2. **Path B — License Exception ENC / Mass-Market Standard Encryption (15 CFR § 740.17(b)(1) & § 740.17(e), ECCN `5D992.c`):**
   - For retail mass-market mobile app store binaries using published, NIST-standardized cryptographic algorithms (`AES-256-GCM`, `FIPS 203 ML-KEM-768`, `FIPS 204 ML-DSA-65`) distributed to the general public without restriction, **15 CFR § 740.17(b)(1)** authorizes export via self-classification under **ECCN `5D992.c`** (mass-market encryption software), subject to the annual BIS/NSA self-classification report under **15 CFR § 740.17(e)** filed by **February 1** (`crypt-supp8@bis.doc.gov` and `enc@nsa.gov`) covering the prior calendar year (unless already excluded from EAR under Path A `§ 742.15(b)`).
   - **ML-DSA-65 vs. ML-KEM-768 Note:** `ML-DSA-65` (FIPS 204) is strictly a digital signature / authentication primitive (not confidentiality encryption), whereas `ML-KEM-768` (FIPS 203) + `AES-256-GCM` provide confidentiality encryption for local vault storage, portable `SWMV` v2 encrypted backups, and optional `SWLAN-PQ1` private LAN transport. Both `ML-KEM-768` and `ML-DSA-65` are published NIST FIPS standards (no proprietary or custom ciphers).
   - **App Store Connect Prompt Alignment:** Under Path B (without a Path A `§ 742.15(b)` open-source exclusion), Non-OS standard cryptography is *authorized* under License Exception ENC rather than *exempt* from App Store Connect's encryption questionnaire — either upload Apple's annual self-classification / Export Compliance documentation in App Store Connect (removing `ITSAppUsesNonExemptEncryption = false` if no `§ 742.15(b)` exclusion or pre-approved App Store Connect encryption record is on file) and **complete France ANSSI encryption import declaration requirements** before enabling distribution in the France storefront while linking non-OS `aes-gcm` / `ml-kem`.

### 5.3 Pre-App-Store-Public-Release Gate Checklist (Mandatory Before External TestFlight / Public Submission)

Do **not** submit `SelfwareSubstrate.ipa` to external TestFlight or public App Store Review until every gate below is checked off:

- [ ] **Gate 1 — Record BIS / NSA Filing Receipt ID in `mobile/store-submission/` (or Remove `ITSAppUsesNonExemptEncryption = false`):**
  - **Option 1A (Open-Source Exclusion — `15 CFR § 742.15(b)`):** Send the public source-code URL notification covering `aes-gcm 0.10` (`AES-256-GCM`), `ml-kem 0.3.4` (`FIPS 203 ML-KEM-768`), and `ml-dsa 0.1.2` (`FIPS 204 ML-DSA-65`) to `crypt@bis.doc.gov` and `enc@nsa.gov`, and record the UTC timestamp + message/receipt ID in `mobile/store-submission/` before shipping with `ITSAppUsesNonExemptEncryption = false`; **OR**
  - **Option 1B (Mass-Market ENC Self-Classification — `15 CFR § 740.17(b)(1)` / `§ 740.17(e)`):** File / schedule the annual `15 CFR § 740.17(e)` ECCN `5D992.c` self-classification report with BIS (`crypt-supp8@bis.doc.gov`) and NSA (`enc@nsa.gov`), record the receipt ID in `mobile/store-submission/`, and if App Store Connect does not yet hold approved annual encryption documentation for `design.selfware.substrate`, **remove `<key>ITSAppUsesNonExemptEncryption</key><false/>`** from the release archive (and update `ScreenSizeAndPermissionsXCUITests.swift` in lockstep) so App Store Connect prompts for encryption documentation rather than bypassing the questionnaire.
- [ ] **Gate 2 — Verify Cryptographic Crate Inventory Against Lockfile:** Confirm `Cargo.lock` / `crates/selfware-mobile/Cargo.toml` introduces no unreviewed non-OS confidentiality ciphers beyond the declared NIST FIPS primitives (`AES-256-GCM`, `ML-KEM-768`, `ML-DSA-65`, `SHA-256`/`HKDF-SHA256`).
- [ ] **Gate 3 — Territory & Storefront Check (France ANSSI / Sanctioned Destinations):** Confirm France ANSSI declaration status before enabling the France App Store territory while linking non-OS `aes-gcm` / `ml-kem`, and verify App Store Connect territory settings comply with U.S. EAR Country Group E:1/E:2 restrictions.

---

## 6. Verified On-Demand Model Catalog & Apple Guideline 2.5.2 Compliance

To keep the initial App Store / Play Store download small while guaranteeing cryptographic integrity and zero ambient egress, Selfware distributes optional on-device GGUF weights via `scripts/verified_model_catalog.py` (verified in `scripts/tests/test_verified_model_catalog.py`):

| Canonical Model ID | Tier (`HWI1`) | Exact Measured Size | Pinned SHA-256 | Min RAM (`HWI1`) | Disk Req (+512 MiB Reserve) | KV Policy (`DH2`) |
|---|---|---:|---|---:|---:|---|
| `functiongemma-270m-v4.9-sovereign` | `tier1_router_270m` | `190,271,968 B` (`181.46 MiB`) | `1ca5e7b5260d303df049436457ac6e6bb72dd0cabdf798fe2476cb1bc7aa9d6a` | `700 MiB` | `694 MiB` | `gsq_q4_0` / `turboquant_k3v2` |
| `functiongemma-270m-v5.0-master` | `tier1_router_270m` | `190,794,208 B` (`181.96 MiB`) | `bb7a275603d52ade3ef86a4158ce762b14d8354f436707efcf1b2a8628c52202` | `700 MiB` | `694 MiB` | `gsq_q4_0` / `turboquant_k3v2` |
| `lfm3-1.7b-gsq-iq4_xs_rco` | `tier2_coder_lfm3_gsq` | `999,984,736 B` (`953.66 MiB`) | `e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f` | **`1,800 MiB`** | `1,466 MiB` | `turboquant_k3v2` / `gsq_q4_0` / `rotated_q4_0` |
| `medgemma-2-e4b-local` | `tier3_vision_sidecar` | `5,126,245,600 B` (`4,888.77 MiB`) | `a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551` | **`4,200 MiB`** | `5,401 MiB` | `turboquant_k3v2` / `rotated_q4_0` |

### Enforced Store-Safe Distribution Invariants

1. **Inert Tensor Data Only (Apple Guideline 2.5.2):** Downloaded `.gguf` artifacts are pure numerical weights loaded into the pre-compiled native inference engine; Selfware ships zero JIT compilers, zero WebViews, zero JS runtimes, and zero downloadable executable binaries.
2. **Strict `DH2` 4-Bit KV-Cache Floor:** Mobile preflight strictly restricts KV precision to `{turboquant_k3v2, gsq_q4_0, rotated_q4_0}` and **fails closed** on `q8_0`, `f16`, or `f32`.
3. **Explicit User Wi-Fi Opt-In Consent Gate:** Air-Gap Hard Lock is ON by default (`ambient_egress_bytes == 0` while idle); downloads require explicit Air-Gap unlock, explicit user opt-in, and Wi-Fi (cellular denied by default).
4. **Resumable Partial Downloads & SHA-256 Tamper Quarantine:** Interrupted `.part` transfers resume via HTTP `Range`; any file failing streaming SHA-256 or exact byte-size verification is immediately moved to `.quarantine/` with an audit receipt and is **never** promoted or loaded. Symlinks are rejected fail-closed.

---

## 7. Pre-Submission Verification Commands

```bash
# 1. Lint Apple Privacy Manifest (must report OK)
plutil -lint mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy

# 2. Verify Android 15/16 16 KB ELF alignment across all bundled .so libraries (must report 3/3 PASS)
python3 scripts/verify_android_16kb_elf.py \
  mobile/android/SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk

# 3. Run verified on-demand model catalog unit tests in a clean bare venv (must be 100% PASS)
python3 -m unittest -v scripts/tests/test_verified_model_catalog.py

# 4. Run 7-layer privacy & zero-tracker supply-chain audit
python3 scripts/audit_privacy_preservation_redteam.py --skip-live-redteam
```
