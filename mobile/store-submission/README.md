# Selfware Mobile — App Store & Google Play Submission Pack

Complete release-engineering pack for publishing **Selfware** (`design.selfware.substrate`) to **Apple App Store Connect (TestFlight + Production)** and **Google Play Console (Internal Testing + Production)**.

## Directory Contents

| File | Purpose |
|---|---|
| [`README.md`](README.md) | Master release checklist, read-only compliance audit findings, signed `.ipa` / `.aab` build commands, and screenshot slot map |
| [`ios/app_store_connect_metadata.md`](ios/app_store_connect_metadata.md) | Ready-to-paste App Store listing, `Data Not Collected` Privacy Nutrition Label, Export Compliance notes, and Guideline 2.5.2 Review Notes |
| [`ios/PrivacyInfo.xcprivacy`](ios/PrivacyInfo.xcprivacy) | Apple Required-Reason API Privacy Manifest (`NSPrivacyTracking = false`, `CA92.1`, `E174.1`, `85F4.1`, `C617.1`, `35F9.1`) synced 1:1 with `mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy` |
| [`ios/ExportOptions.plist.template`](ios/ExportOptions.plist.template) | App Store Connect distribution template (`method = app-store-connect`, `YOUR_APPLE_TEAM_ID` placeholder) |
| [`android/play_store_metadata.md`](android/play_store_metadata.md) | Ready-to-paste Play Store listing, Data Safety Form answers, IARC content rating, and permission justifications |
| [`android/play_store_manifest_checklist.md`](android/play_store_manifest_checklist.md) | Audited `AndroidManifest.xml`, `build.gradle.kts`, `CMakeLists.txt` (16 KB alignment), and `uses-feature required="false"` release checklist |
| [`SUBSTRATE_EXAMPLE_APPS.md`](SUBSTRATE_EXAMPLE_APPS.md) | 10-App Showcase Catalog exercising all 28 declarative widgets, 10 local SWL actions, and 12 zero-trust phone peripheral interfaces |
| [`compose_store_assets.py`](compose_store_assets.py) | Opaque-RGB marketing screenshot & Google Play Feature Graphic (`1024x500`) composer |

---

## 1. Pre-Release Compliance Verification Summary

Audit of `mobile/ios/SelfwareSubstrateApp/`, `mobile/android/SelfwareSubstrate/`, and `crates/selfware-mobile/` for release `0.9.22` (`versionCode = 922`) — verify every item below stays green in the exported archive/bundle before uploading:

### iOS (`mobile/ios/SelfwareSubstrateApp/`)
1. **Verify Bundled `PrivacyInfo.xcprivacy` (Present & Synced 1:1 in Repo ✅ — Apple ITMS-91053):** `mobile/ios/SelfwareSubstrateApp/Resources/PrivacyInfo.xcprivacy` and `mobile/store-submission/ios/PrivacyInfo.xcprivacy` are synced 1:1 and wired into `project.yml` so `SelfwareSubstrate.app/PrivacyInfo.xcprivacy` is bundled automatically. Confirm in the exported `.xcarchive` that it declares `NSPrivacyTracking = false`, `NSPrivacyTrackingDomains = []`, `NSPrivacyCollectedDataTypes = []`, `NSPrivacyAccessedAPICategoryUserDefaults` (`CA92.1`), `NSPrivacyAccessedAPICategoryDiskSpace` (`E174.1`, `85F4.1`), `NSPrivacyAccessedAPICategoryFileTimestamp` (`C617.1`), and `NSPrivacyAccessedAPICategorySystemBootTime` (`35F9.1`), enforced automatically by `scripts/verify_mobile_artifact_bound_evidence.py --check-repo-contracts`.
2. **Verify `Assets.xcassets/AppIcon.appiconset` (Present in Repo ✅ — ITMS-90022):** `mobile/ios/SelfwareSubstrateApp/Resources/Assets.xcassets/AppIcon.appiconset` (`AppIcon-1024.png` 1024×1024 opaque PNG) and `ObsidianLaunch.colorset` (`#0A0C0E` launch background) are present in `SelfwareSubstrateApp/` and wired via `ASSETCATALOG_COMPILER_APPICON_NAME: AppIcon` in `project.yml`. Verify the compiled asset catalog (`Assets.car`) is present inside `SelfwareSubstrate.xcarchive` before upload.
3. **Non-Destructive XcodeGen / XCFramework / JNI Backup Hygiene:** `SelfwareSubstrate.xcodeproj` is generated on demand from `project.yml` and intentionally untracked in git. Both `scripts/mobile_simulator_validation.sh` (honoring `--keep-xcodeproj` when requested) and `.github/workflows/mobile-ci.yml` (`RUNNER_TEMP` backup/restore) automatically back up and restore any pre-existing `SelfwareSubstrate.xcodeproj`, `Frameworks/SelfwareCore.xcframework`, `libselfware_mobile.so`, and `libselfware_mobile_jni.so` so local developer workspaces and CI trees stay clean.
4. **Verify `ITSAppUsesNonExemptEncryption` + NIST / Post-Quantum Export Compliance Gate (`Info.plist` Local/Internal-TestFlight Posture Only ⚠️ -> Gate Before Public Release):** `mobile/ios/SelfwareSubstrateApp/Info.plist` and `project.yml` currently carry `ITSAppUsesNonExemptEncryption = false` **strictly for local simulator validation (`ScreenSizeAndPermissionsXCUITests.swift`) and internal TestFlight testing** under EAR `15 CFR § 740.17(b)(1)` / `§ 742.15(b)` self-classification preparation. Before external TestFlight or public App Store submission, record the BIS/NSA `15 CFR § 742.15(b)` public open-source notification receipt ID or `15 CFR § 740.17(e)` annual ECCN `5D992.c` self-classification report receipt ID (covering `AES-256-GCM`, `ML-KEM-768`, and `ML-DSA-65` in `SelfwareCore.xcframework`, plus French ANSSI declaration if enabling France) in `mobile/store-submission/` — **or** remove `ITSAppUsesNonExemptEncryption = false` so App Store Connect prompts for encryption documentation (`docs/mobile/APP_STORE_AND_PLAY_STORE_PRIVACY_DECLARATIONS.md` §5.3, `ios/app_store_connect_metadata.md` §4).
5. **Verify Unified Version (`0.9.22` / `versionCode = 922`), ABI Surface (`146` C99 exports / `146` JNI exports) & Minimum OS Targets (`iOS 17.0+`, `Android API 29+`):** `Info.plist` uses `CFBundleShortVersionString = $(MARKETING_VERSION)` and `CFBundleVersion = $(CURRENT_PROJECT_VERSION)`, `project.yml` and `mobile/ios/deploy_iphone_x.sh` set `MARKETING_VERSION = "0.9.22"` and `IPHONEOS_DEPLOYMENT_TARGET = "17.0"`, root `Cargo.toml` and `crates/selfware-mobile/Cargo.toml` set `version = "0.9.22"`, and Android `app/build.gradle.kts` sets `versionName = "0.9.22"`, `versionCode = 922`, `minSdk = 29` (Android 10+, with API 31+ guard on `SpeechRecognizer.createOnDeviceSpeechRecognizer` and 16 kHz local PCM fallback on API 29–30), and `targetSdk = 35` over the `146`-symbol C99 ABI (`146` JNI exports). Enforce fail-closed parity via `python3 scripts/verify_mobile_artifact_bound_evidence.py --check-repo-contracts`.
6. **Verify `NSLocalNetworkUsageDescription` & HTTPS-Default LAN Pairing (Present in Repo ✅):** `Info.plist` declares `NSLocalNetworkUsageDescription` for optional RFC-1918 / Tailscale LAN pairing (`PrivacyMode.allowPrivateLanPairing`), and desktop `selfware mobile pair` defaults to `https://` (`DEFAULT_MESH_PAIR_ENDPOINT` over `https://<host>:7777`) so QR pairing URIs satisfy iOS App Transport Security and Android `cleartextTrafficPermitted=false`.
7. **Verify Peripheral `NS*UsageDescription` Keys & Entitlements (Present in `Info.plist` ✅):** `Info.plist` already declares `NSMicrophoneUsageDescription`, `NSSpeechRecognitionUsageDescription`, `NSBluetoothAlwaysUsageDescription`, `NFCReaderUsageDescription`, `NSCameraUsageDescription`, `NSMotionUsageDescription`, `NSFaceIDUsageDescription`, and `NSLocationWhenInUseUsageDescription` (**never** Always), paired with `SelfwareSubstrate.release.entitlements`. Verify `plutil -lint` passes on both plists before archiving.
8. **iPad Device Family Decision:** `project.yml` sets `TARGETED_DEVICE_FAMILY: "1,2"`. Either upload 13" iPad Pro screenshots (`2064x2752`) in App Store Connect or switch to `"1"` (iPhone-only) for initial release.

### Android (`mobile/android/SelfwareSubstrate/`)
1. **Verify `<uses-feature android:required="false" />` Hardware Optionality (Present in `AndroidManifest.xml` ✅):** `app/src/main/AndroidManifest.xml` declares optional hardware `<uses-feature android:required="false" />` entries so phones and tablets lacking NFC, USB Host, barometer, camera flash, biometrics, or StrongBox are never filtered out of Google Play (`android/play_store_manifest_checklist.md` §2).
2. **Verify Manifest Permissions & Zero-Tracking Guards (Present in `AndroidManifest.xml` ✅):** `AndroidManifest.xml` declares `RECORD_AUDIO`, `VIBRATE`, `BLUETOOTH_SCAN` (`usesPermissionFlags="neverForLocation"`), `BLUETOOTH_CONNECT`, `NFC`, `CAMERA`, `USE_BIOMETRIC`, foreground-only `ACCESS_COARSE_LOCATION` / `ACCESS_FINE_LOCATION`, `ACCESS_NETWORK_STATE`, `POST_NOTIFICATIONS`, and `INTERNET`, strips `com.google.android.gms.permission.AD_ID` (`tools:node="remove"`), and never declares `ACCESS_BACKGROUND_LOCATION`.
3. **Verify Env-Var Release `signingConfigs` + `debugSymbolLevel = "SYMBOL_TABLE"` (Present in `app/build.gradle.kts` ✅):** `app/build.gradle.kts` wires `signingConfigs.create("release")` from `SELFWARE_RELEASE_STORE_FILE`, `SELFWARE_RELEASE_STORE_PASSWORD`, `SELFWARE_RELEASE_KEY_ALIAS`, and `SELFWARE_RELEASE_KEY_PASSWORD` (with zero committed secrets) plus `ndk.debugSymbolLevel = "SYMBOL_TABLE"`. Note that when `SELFWARE_RELEASE_STORE_FILE` is unset, `bundleRelease` produces an unsigned bundle — always verify a non-debug release signature with `jarsigner -verify -verbose -certs` before Play Console upload (`android/play_store_manifest_checklist.md` §2–§3).
4. **Verify 16 KB Page-Size Alignment for Android 15+ (Configured in Repo ✅):** `CMakeLists.txt` and `app/build.gradle.kts` enforce `-Wl,-z,max-page-size=16384`, `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON`, and `jniLibs.useLegacyPackaging = false`; build `libselfware_mobile.so` with `RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"` and confirm `Align >= 0x4000` via `llvm-readelf -l`.
5. **Verify Adaptive Launcher Icon (Present in Repo ✅):** `res/mipmap-anydpi-v26/ic_launcher.xml` and `ic_launcher_round.xml` configure `<adaptive-icon>` (`#0A0C0E` background + vector foreground + monochrome layer) for Android 10–15 launcher masking.

---

## 2. Apple App Store Connect Master Checklist (TestFlight + Production)

### Pre-Flight Gates
- [ ] Run local CI validation suite (`./scripts/mobile_simulator_validation.sh --rust --macos --ios`).
- [ ] Verify all iOS compliance patches above (`PrivacyInfo.xcprivacy`, 1024×1024 `AppIcon`, `NSLocalNetworkUsageDescription`, aligned version/build numbers).
- [ ] **Pre-App-Store-Public-Release Export-Compliance Gate:** Record the BIS/NSA `15 CFR § 742.15(b)` or `§ 740.17(e)` self-classification receipt ID in `mobile/store-submission/` (or remove `ITSAppUsesNonExemptEncryption = false` so App Store Connect prompts for encryption documentation) per `docs/mobile/APP_STORE_AND_PLAY_STORE_PRIVACY_DECLARATIONS.md` §5.3.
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
- [ ] Run Internal TestFlight smoke test on physical iPhone (Air-Gap Hard Lock ON, Airplane Mode voice/text morph, rollback, Privacy Ledger `Cloud Bytes Sent: 0 B` + honest iOS OS badge `HARD-LOCKED (UNMEASURED)` / `UNMEASURED (No iOS UID API)`).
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

# 3. Export release upload keystore env vars matching app/build.gradle.kts (never commit secrets)
export SELFWARE_RELEASE_STORE_FILE="$HOME/.selfware-secrets/selfware-play-upload.jks"
export SELFWARE_RELEASE_KEY_ALIAS="selfware-upload"
read -rs -p "Store password: " SELFWARE_RELEASE_STORE_PASSWORD; echo
read -rs -p "Key password: " SELFWARE_RELEASE_KEY_PASSWORD; echo
export SELFWARE_RELEASE_STORE_PASSWORD SELFWARE_RELEASE_KEY_PASSWORD

# 4. Run JVM tests and build signed Play App Bundle (.aab)
cd mobile/android/SelfwareSubstrate
./gradlew :app:testReleaseUnitTest :app:bundleRelease

# 5. Verify non-debug release signature fail-closed and inspect bundle contents
JARSIGNER_OUT="$(jarsigner -verify -verbose -certs app/build/outputs/bundle/release/app-release.aab)"
grep -q "jar verified." <<< "$JARSIGNER_OUT"
if grep -qi "CN=Android Debug" <<< "$JARSIGNER_OUT"; then
  echo "ERROR: app-release.aab is signed with Android Debug certificate!" >&2
  exit 1
fi
tail -n 10 <<< "$JARSIGNER_OUT"
# Output AAB:
# mobile/android/SelfwareSubstrate/app/build/outputs/bundle/release/app-release.aab
```

### Internal Testing -> Production Promotion
- [ ] Upload `app-release.aab` to **Internal testing** track; confirm zero Play Console Pre-launch / 16 KB alignment / missing symbol warnings.
- [ ] Verify install & Airplane Mode launch on a physical Android 10–15 (`API 29–35`, `arm64-v8a`) device (including `PrivacyLedgerScreen` showing `TrafficStats` UID TX = `0 B` with `AIR-GAP 0 B OK` / `AIR-GAP VERIFIED`, vs `OS TX UNSUPPORTED` if kernel UID stats are unavailable).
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
| **02** | Generated Micro-App showing live Charts, Sliders, Checklist, Timer (e.g., Migraine or Expense app) | `28 NATIVE 120 HZ WIDGETS` | *Real Native UI. Zero WebViews.* |
| **03** | Privacy Ledger tab showing `Cloud Bytes Sent: 0 B` + honest platform badge (Android `TrafficStats`: `AIR-GAP 0 B OK` / `AIR-GAP VERIFIED`; iOS: `HARD-LOCKED (UNMEASURED)` / `UNMEASURED (No iOS UID API)`) | `AIR-GAP VERIFIED · 0 B CLOUD` | *Privacy You Can Audit Live* |
| **04** | Model Manager tab showing Device RAM Tier + SHA-256 verified FunctionGemma 270M & LFM3-1.7B | `SHA-256 PINNED GGUF WEIGHTS` | *Optional Local AI, Your Rules* |
| **05** | Post-morph screen with dynamic `accent_hex` theme + 1-tap `Undo / Rollback` snapshot confirmation | `ATOMIC ENCRYPTED SNAPSHOTS` | *Iterate Freely. Undo in One Tap.* |
