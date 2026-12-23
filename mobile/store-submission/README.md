# Selfware Mobile — App Store & Google Play Submission Pack

Complete release-engineering pack for publishing **Selfware** (`design.selfware.substrate`) to **Apple App Store Connect (TestFlight + Production)** and **Google Play Console (Internal Testing + Production)**.

## Directory Contents

| File | Purpose |
|---|---|
| [`README.md`](README.md) | Master release checklist, read-only compliance audit findings, signed `.ipa` / `.aab` build commands, and screenshot slot map |
| [`ios/app_store_connect_metadata.md`](ios/app_store_connect_metadata.md) | Ready-to-paste App Store listing, `Data Not Collected` Privacy Nutrition Label, Export Compliance notes, and Guideline 2.5.2 Review Notes |
| [`ios/PrivacyInfo.xcprivacy`](ios/PrivacyInfo.xcprivacy) | Apple Required-Reason API Privacy Manifest (`NSPrivacyTracking = false`, `C617.1`, `35F9.1`) ready to bundle into `SelfwareSubstrate.app` |
| [`ios/ExportOptions.plist.template`](ios/ExportOptions.plist.template) | App Store Connect distribution template (`method = app-store-connect`, `YOUR_APPLE_TEAM_ID` placeholder) |
| [`android/play_store_metadata.md`](android/play_store_metadata.md) | Ready-to-paste Play Store listing, Data Safety Form answers, IARC content rating, and permission justifications |
| [`android/play_store_manifest_checklist.md`](android/play_store_manifest_checklist.md) | Audited `AndroidManifest.xml`, `build.gradle.kts`, `CMakeLists.txt` (16 KB alignment), and `uses-feature required="false"` release checklist |
| [`SUBSTRATE_EXAMPLE_APPS.md`](SUBSTRATE_EXAMPLE_APPS.md) | 10-App Showcase Catalog exercising all 25 declarative widgets, 10 local SWL actions, and 12 zero-trust phone peripheral interfaces |
| [`compose_store_assets.py`](compose_store_assets.py) | Opaque-RGB marketing screenshot & Google Play Feature Graphic (`1024x500`) composer |

---

## 1. Pre-Release Compliance Audit Summary (Must Patch Before Final Archive)

Read-only audit of `mobile/ios/SelfwareSubstrateApp/`, `mobile/android/SelfwareSubstrate/`, and `crates/selfware-mobile/` identified the following concrete gaps to resolve before uploading release binaries:

### iOS (`mobile/ios/SelfwareSubstrateApp/`, iOS / iPadOS `17.0+`)
1. **Verify Minimum Deployment Target (`iOS 17.0+`):** `project.yml` and `Package.swift` target **iOS / iPadOS `17.0+`** (`IPHONEOS_DEPLOYMENT_TARGET = "17.0"`, iPhone XS / A12 Bionic and newer). Never pass `IPHONEOS_DEPLOYMENT_TARGET=16.0` or target iOS 16-only hardware (such as iPhone X) during archive or device deployment.
2. **Verify Bundled `PrivacyInfo.xcprivacy` (Apple ITMS-91053):** `mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy` is wired into `project.yml` (`buildPhase: resources`) and declares `NSPrivacyTracking = false`, `NSPrivacyCollectedDataTypes = []`, `NSPrivacyAccessedAPICategoryUserDefaults` (`CA92.1`), `NSPrivacyAccessedAPICategoryDiskSpace` (`E174.1`, `85F4.1`), `NSPrivacyAccessedAPICategoryFileTimestamp` (`C617.1`), and `NSPrivacyAccessedAPICategorySystemBootTime` (`35F9.1`).
3. **Verify `Assets.xcassets/AppIcon.appiconset` (ITMS-90022):** Confirm the 1024×1024 opaque RGB PNG `AppIcon` and `ObsidianLaunch` (`#0A0C0E`) launch color asset are bundled in `SelfwareSubstrateApp/Resources/Assets.xcassets`.
4. **Verify `ITSAppUsesNonExemptEncryption` Export Compliance Dossier Before Upload (Blocker):** `Info.plist` (`:28–29`) and `project.yml` (`:64`) currently set `ITSAppUsesNonExemptEncryption = false`, while `SelfwareCore.xcframework` statically links non-OS pure-Rust `aes-gcm 0.10`, `ml-kem 0.3.4`, and `ml-dsa 0.1.2` (`docs/mobile/APP_STORE_AND_PLAY_STORE_PRIVACY_DECLARATIONS.md` §5), and **no BIS/NSA filing receipt is checked into git**. Before uploading any release `.ipa` with `ITSAppUsesNonExemptEncryption = false`, release engineering **must** record an audited **15 CFR § 742.15(b)** public open-source notification email receipt to BIS (`crypt@bis.doc.gov`) & NSA (`enc@nsa.gov`) (or **15 CFR § 740.17(b)(1)** ECCN `5D992.c` self-classification + France ANSSI import check) in the external release compliance dossier; closed-source or unnotified builds **must** remove `ITSAppUsesNonExemptEncryption = false` (or set `true`) and complete App Store Connect Export Compliance documentation upload.
5. **Verify Version Alignment (`0.9.24` / `924`):** `Info.plist` binds `CFBundleShortVersionString = $(MARKETING_VERSION)` and `CFBundleVersion = $(CURRENT_PROJECT_VERSION)`; verify `MARKETING_VERSION = "0.9.24"` in `project.yml` matches `Cargo.toml` (`0.9.24`), `crates/selfware-mobile/Cargo.toml` (`0.9.24`), and Android `app/build.gradle.kts` (`versionName = "0.9.24"`, `versionCode = 924`) via `python3 scripts/verify_mobile_artifact_bound_evidence.py`.
6. **Verify `NSLocalNetworkUsageDescription` & Foreground Peripheral `NS*UsageDescription` Keys:** `Info.plist` and `project.yml` declare `NSMicrophoneUsageDescription`, `NSSpeechRecognitionUsageDescription`, `NSLocalNetworkUsageDescription`, `NSFaceIDUsageDescription`, `NSCameraUsageDescription`, `NSBluetoothAlwaysUsageDescription`, `NSMotionUsageDescription`, `NFCReaderUsageDescription`, and foreground-only `NSLocationWhenInUseUsageDescription` (**never** `Always`).
7. **iPad Device Family Decision:** `project.yml` sets `TARGETED_DEVICE_FAMILY: "1,2"`. Either upload 13" iPad Pro screenshots (`2064x2752`) in App Store Connect or switch to `"1"` (iPhone-only) for initial release.

### Android (`mobile/android/SelfwareSubstrate/`)
1. **Add `<uses-feature android:required="false" />` Block:** Prevent Google Play from excluding devices lacking NFC, USB Host, barometer, camera flash, or StrongBox (full XML block in `android/play_store_manifest_checklist.md` §2 Gap A).
2. **Add `VIBRATE` Permission (and Optional Peripheral Permissions Only When Wired):** `AndroidPeripheralBridge.triggerHaptic()` requires `<uses-permission android:name="android.permission.VIBRATE" />` immediately; add `BLUETOOTH_SCAN` (with `usesPermissionFlags="neverForLocation"`), `BLUETOOTH_CONNECT`, `NFC`, `CAMERA`, `USE_BIOMETRIC`, and foreground-only `ACCESS_FINE_LOCATION` only for active user-facing flows (never `ACCESS_BACKGROUND_LOCATION`).
3. **Add Env-Var Release `signingConfigs` + `debugSymbolLevel = "SYMBOL_TABLE"` in `app/build.gradle.kts`:** Required for signed `.aab` upload and native crash symbolication (`android/play_store_manifest_checklist.md` §2 Gap C).
4. **16 KB Page-Size Alignment for Android 15+ (Mandatory on Google Play):** Link both `libselfware_mobile.so` (`RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"`) and `libselfware_mobile_jni.so` (`CMakeLists.txt` `target_link_options`) for 16 KB `LOAD` alignment (`android/play_store_manifest_checklist.md` §2 Gap D).
5. **Upgrade Launcher Icon to `<adaptive-icon>`:** Add `mipmap-anydpi-v26/ic_launcher.xml` alongside `drawable/ic_launcher.xml` for clean Android 12–15 launcher masking.

---

## 2. Apple App Store Connect Master Checklist (TestFlight + Production)

### Pre-Flight Gates
- [ ] Run local CI validation suite (`./scripts/mobile_simulator_validation.sh --rust --macos --ios`).
- [ ] Verify all iOS `17.0+` compliance gates above (`PrivacyInfo.xcprivacy`, 1024×1024 `AppIcon`, external BIS/NSA § 742.15(b) or § 740.17(b)(1) export-compliance dossier before retaining `ITSAppUsesNonExemptEncryption = false`, `NSLocalNetworkUsageDescription`, aligned `0.9.24` version/build numbers).
- [ ] Publish public HTTPS Privacy Policy at `https://selfware.design/privacy`.
- [ ] Create App Record in App Store Connect (`Bundle ID: design.selfware.substrate`, SKU: `selfware-substrate-ios`).

### Exact Signed iOS `.ipa` Archive & Export Commands

```bash
# 1. Build universal iOS Rust static libraries & SelfwareCore.xcframework
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release -p selfware-mobile --target aarch64-apple-ios
cargo build --release -p selfware-mobile --target aarch64-apple-ios-sim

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

mkdir -p mobile/ios/SelfwareSubstrateApp/Frameworks
rm -rf mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework
cp -R build/SelfwareCore.xcframework mobile/ios/SelfwareSubstrateApp/Frameworks/

# 2. Regenerate Xcode project from project.yml
xcodegen generate \
  --spec mobile/ios/SelfwareSubstrateApp/project.yml \
  --project mobile/ios/SelfwareSubstrateApp

# 3. Archive signed Release .xcarchive (replace YOUR_APPLE_TEAM_ID)
export APPLE_TEAM_ID="YOUR_APPLE_TEAM_ID"
xcodebuild archive \
  -project mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj \
  -scheme SelfwareSubstrate \
  -configuration Release \
  -destination "generic/platform=iOS" \
  -archivePath build/SelfwareSubstrate.xcarchive \
  DEVELOPMENT_TEAM="${APPLE_TEAM_ID}" \
  -allowProvisioningUpdates

# 4. Prepare local ExportOptions.plist outside git and export signed .ipa
sed "s/YOUR_APPLE_TEAM_ID/${APPLE_TEAM_ID}/g" \
  mobile/store-submission/ios/ExportOptions.plist.template \
  > /tmp/ExportOptions.plist

xcodebuild -exportArchive \
  -archivePath build/SelfwareSubstrate.xcarchive \
  -exportPath build/ipa-export \
  -exportOptionsPlist /tmp/ExportOptions.plist \
  -allowProvisioningUpdates

# 5. Inspect embedded PrivacyInfo.xcprivacy & upload to App Store Connect / TestFlight
#    Upload build/ipa-export/SelfwareSubstrate.ipa via Apple Transporter app OR:
xcrun altool --upload-app \
  --type ios \
  --file build/ipa-export/SelfwareSubstrate.ipa \
  --apiKey "${APP_STORE_CONNECT_API_KEY_ID}" \
  --apiIssuer "${APP_STORE_CONNECT_API_ISSUER_ID}"
```

### TestFlight -> Production Promotion
- [ ] Verify build finishes processing in App Store Connect with **zero ITMS-91053 / ITMS-90022 emails**.
- [ ] Run Internal TestFlight smoke test on physical iPhone (Air-Gap Hard Lock ON, Airplane Mode voice/text morph, rollback, Privacy Ledger `0 B`).
- [ ] Complete App Privacy Nutrition Label (`Data Not Collected`), Export Compliance, Age Rating (`4+`), and paste Review Notes from [`ios/app_store_connect_metadata.md`](ios/app_store_connect_metadata.md).
- [ ] Upload opaque-RGB framed screenshots (`6.9"` and `6.7"`, plus `13"` iPad if universal) and submit for App Review.

---

## 3. Google Play Console Master Checklist (Internal Testing + Production)

### Pre-Flight Gates
- [ ] Run local Android validation suite (`./scripts/mobile_simulator_validation.sh --rust --android`).
- [ ] Apply `AndroidManifest.xml`, `build.gradle.kts`, and `CMakeLists.txt` items from [`android/play_store_manifest_checklist.md`](android/play_store_manifest_checklist.md).
- [ ] Create Play Upload Keystore outside git (see `play_store_manifest_checklist.md` §3) and opt in to **Google Play App Signing**.
- [ ] Publish public HTTPS Privacy Policy at `https://selfware.design/privacy`.

### Exact Signed Android `.aab` Build & Verification Commands

```bash
# 1. Build 16 KB page-size-aligned arm64-v8a Rust core shared library
rustup target add aarch64-linux-android
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
  cargo ndk \
    -t arm64-v8a \
    -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs \
    build --release -p selfware-mobile

# 2. Verify ELF64 AArch64 + 16 KB LOAD alignment (Align >= 0x4000)
llvm-readelf -l mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so \
  | grep -E "LOAD"

# 3. Export upload keystore env vars (never commit secrets)
export SELFWARE_UPLOAD_STORE_FILE="$HOME/.selfware-secrets/selfware-play-upload.jks"
export SELFWARE_UPLOAD_KEY_ALIAS="selfware-upload"
read -rs -p "Store password: " SELFWARE_UPLOAD_STORE_PASSWORD; echo
read -rs -p "Key password: " SELFWARE_UPLOAD_KEY_PASSWORD; echo
export SELFWARE_UPLOAD_STORE_PASSWORD SELFWARE_UPLOAD_KEY_PASSWORD

# 4. Run JVM tests and build signed Play App Bundle (.aab)
cd mobile/android/SelfwareSubstrate
./gradlew :app:testReleaseUnitTest :app:bundleRelease

# 5. Verify bundle signature and inspect contents
jarsigner -verify -verbose -certs app/build/outputs/bundle/release/app-release.aab | tail -n 10
# Output AAB:
# mobile/android/SelfwareSubstrate/app/build/outputs/bundle/release/app-release.aab
```

### Internal Testing -> Production Promotion
- [ ] Upload `app-release.aab` to **Internal testing** track; confirm zero Play Console Pre-launch / 16 KB alignment / missing symbol warnings.
- [ ] Verify install & Airplane Mode launch on a physical Android 12–15 `arm64-v8a` device (including `PrivacyLedgerScreen` verifying `post_lock_uid_tx_delta == 0` via `TrafficStats`, failing closed to `UNMEASURED` on unsupported/wrapped/ambiguous counters).
- [ ] Complete **App Content** declarations (Data Safety = `No data collected / No data shared`, Ads = `No`, IARC rating, App Access = `No special access`, Permission Justifications) from [`android/play_store_metadata.md`](android/play_store_metadata.md).
- [ ] Upload `512x512` hi-res icon, `1024x500` Feature Graphic, and `1080x1920` phone screenshots, then promote to Production.

---

## 4. Store Screenshot & Graphic Slot Mapping

Generate all store-compliant opaque-RGB PNGs directly from raw simulator/device captures using [`compose_store_assets.py`](compose_store_assets.py):

```bash
# Example: compose a directory of 5 raw captures into all iOS & Android store slots
python3 mobile/store-submission/compose_store_assets.py \
  --input-dir /path/to/raw_screenshots \
  --output-dir build/store-assets \
  --targets all

# Or render only the 1024x500 Google Play Feature Graphic
python3 mobile/store-submission/compose_store_assets.py \
  --feature-only \
  --output-dir build/store-assets
```

### Required Asset Dimensions

| Store Surface | Target Key (`compose_store_assets.py`) | Exact Pixel Size | Format Requirements |
|---|---|---|---|
| **Apple App Store — 6.9" iPhone** *(Required)* | `ios_6_9` | `1320 × 2868` | Opaque RGB PNG (zero alpha) |
| **Apple App Store — 6.7" iPhone** *(Recommended)* | `ios_6_7` | `1290 × 2796` | Opaque RGB PNG (zero alpha) |
| **Apple App Store — 13" iPad** *(If Universal `"1,2"`)* | `ios_ipad_13` | `2064 × 2752` | Opaque RGB PNG (zero alpha) |
| **Google Play — Phone Screenshots** *(Min 2, Rec 5)* | `android_phone` | `1080 × 1920` | Opaque RGB PNG (9:16 portrait) |
| **Google Play — Feature Graphic** *(Required)* | `android_feature` | `1024 × 500` | Opaque RGB PNG (`<= 15 MB`) |
| **Google Play — Hi-Res App Icon** *(Required)* | *(export from `ic_launcher.xml`)* | `512 × 512` | 32-bit PNG (`<= 1 MB`) |

### Recommended 5-Slot Screenshot Storyboard

| Slot | Raw Capture Source | Caption Badge | Headline |
|---|---|---|---|
| **01** | Home Voice Morph Canvas + Phi Orb (`ios_simulator_phi.png` / `android_emulator_phi.png`) | `100% ON-DEVICE VOICE MORPH` | *Speak to Become Any App* |
| **02** | Generated Micro-App showing live Charts, Sliders, Checklist, Timer (e.g., Migraine or Expense app) | `25 NATIVE 120 HZ WIDGETS` | *Real Native UI. Zero WebViews.* |
| **03** | Privacy Ledger tab showing `Cloud Bytes Sent: 0 B` + honest OS witness badge (`AIR-GAP VERIFIED` on Android when `post_lock_uid_tx_delta == 0`; `HARD-LOCKED (UNMEASURED)` on iOS sandbox) | `0 B CLOUD · HONEST WITNESS` | *Privacy You Can Audit Live* |
| **04** | Model Manager tab showing Device RAM Tier + SHA-256 verified FunctionGemma 270M & LFM3-1.7B | `SHA-256 PINNED GGUF WEIGHTS` | *Optional Local AI, Your Rules* |
| **05** | Post-morph screen with dynamic `accent_hex` theme + 1-tap `Undo / Rollback` snapshot confirmation | `ATOMIC ENCRYPTED SNAPSHOTS` | *Iterate Freely. Undo in One Tap.* |
