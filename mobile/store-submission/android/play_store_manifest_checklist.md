# Android Release Manifest & Gradle Checklist — Selfware Substrate

Actionable compliance audit for `mobile/android/SelfwareSubstrate/` before building the production `.aab` (`./gradlew :app:bundleRelease`) for Google Play Console.

> **Audit Scope (Read-Only):** Audited `app/src/main/AndroidManifest.xml`, `app/build.gradle.kts`, `app/src/main/cpp/CMakeLists.txt`, `app/proguard-rules.pro`, `app/src/main/res/drawable/ic_launcher.xml`, and `AndroidPeripheralBridge.kt`.

---

## 1. Current Baseline Status (Verified Present)

| Check | Current Value | Play Store Status |
|---|---|---|
| `compileSdk` / `targetSdk` | `35` / `35` | **PASS** — meets Google Play Android 15 target API mandate |
| `minSdk` | `29` (Android 10) | **PASS** — on-device `SpeechRecognizer.createOnDeviceSpeechRecognizer` guarded at API 31+ with 16 kHz local PCM fallback on API 29–30 |
| `versionName` / `versionCode` | `"0.9.22"` / `922` | **PASS** — aligned across root `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, and iOS `MARKETING_VERSION = "0.9.22"` (`iOS 17.0+`) |
| 64-bit native ABI | `abiFilters += "arm64-v8a"` | **PASS** — 64-bit compliant (`146` C99 exports in `libselfware_mobile.so` / `146` JNI exports in `libselfware_mobile_jni.so`) |
| `AD_ID` stripped | `tools:node="remove"` | **PASS** — enforces zero advertising ID collection |
| Backup & Transfer Lockout | `allowBackup="false"`, `fullBackupContent="false"`, `data_extraction_rules.xml` | **PASS** — excludes all domains from cloud backup & device transfer |
| Cleartext Traffic Disabled | `usesCleartextTraffic="false"` + `network_security_config.xml` | **PASS** |
| Release R8 Minification & Symbols | `isMinifyEnabled = true`, `isShrinkResources = true`, `ndk.debugSymbolLevel = "SYMBOL_TABLE"`, JNI keep rules in `proguard-rules.pro` | **PASS** |
| Env-Var Release `signingConfigs` | `signingConfigs.create("release")` reading `SELFWARE_RELEASE_STORE_FILE`, `SELFWARE_RELEASE_STORE_PASSWORD`, `SELFWARE_RELEASE_KEY_ALIAS`, `SELFWARE_RELEASE_KEY_PASSWORD` | **PASS** — verify non-debug signature via `jarsigner -verify` before upload |
| 16 KB ELF Page-Size Alignment | `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON`, `-Wl,-z,max-page-size=16384`, `jniLibs.useLegacyPackaging = false` | **PASS** — verify `LOAD` `Align >= 0x4000` on `libselfware_mobile.so` & `libselfware_mobile_jni.so` |
| Adaptive Icon (`API 26+`) | `res/mipmap-anydpi-v26/ic_launcher.xml` & `ic_launcher_round.xml` (`<adaptive-icon>` + monochrome layer) | **PASS** |

---

## 2. Pre-Archive Verification Checks (`0.9.22` / `versionCode = 922`)

### Check A — `<uses-feature android:required="false" />` Hardware Optionality (Present in `AndroidManifest.xml` ✅)
Google Play infers `android:required="true"` for hardware features implied by permissions unless explicit `android:required="false"` tags are declared. `app/src/main/AndroidManifest.xml` already declares optional `<uses-feature android:required="false" />` entries for microphone, camera (`camera`, `camera.any`, `camera.autofocus`, `camera.flash`), Bluetooth/BLE, NFC, USB Host, location/GPS, accelerometer, gyroscope, barometer, light sensor, fingerprint, and `strongbox_keystore` so tablets and phones lacking optional sensors are never excluded from Play Store distribution (`AndroidPeripheralBridge.probeInventory()` reports `"hardware_absent"`).

**Verify before building `app-release.aab`:**
```bash
grep -c 'android:required="false"' mobile/android/SelfwareSubstrate/app/src/main/AndroidManifest.xml
# Expected: >= 16 optional hardware feature declarations (zero required="true" sensor gates)
```

### Check B — Audited `AndroidManifest.xml` Permissions & Zero-Tracking Enforcement (Present in `AndroidManifest.xml` ✅)
`app/src/main/AndroidManifest.xml` currently declares the exact foreground/local permission set wired to `AndroidPeripheralBridge.kt`, `VoiceGuideManager.kt`, and `PrivacyLedgerScreen.kt`:
- `android.permission.RECORD_AUDIO` (on-device voice morphing; API 31+ `SpeechRecognizer.createOnDeviceSpeechRecognizer` + API 29–30 16 kHz local PCM fallback)
- `android.permission.VIBRATE` (local tactile haptics via `AndroidPeripheralBridge.triggerHaptic()`)
- `android.permission.BLUETOOTH_SCAN` (`android:usesPermissionFlags="neverForLocation"`) & `android.permission.BLUETOOTH_CONNECT` (local BLE GATT sensors)
- `android.permission.NFC` (foreground NFC Forum NDEF tag reading/writing)
- `android.permission.CAMERA` (local optical QR/OCR & torch control)
- `android.permission.USE_BIOMETRIC` (`BiometricPrompt` + StrongBox/TEE hardware vault gating)
- `android.permission.ACCESS_COARSE_LOCATION` & `android.permission.ACCESS_FINE_LOCATION` (foreground-only local GNSS; **never** `ACCESS_BACKGROUND_LOCATION`)
- `android.permission.ACCESS_NETWORK_STATE` & `android.permission.POST_NOTIFICATIONS` (local connectivity state readout & user-scheduled local timer/reminder notifications)
- `android.permission.INTERNET` (idle `0 B` under default Air-Gap Hard Lock; TLS-only `usesCleartextTraffic="false"` when user explicitly enables model downloads or `https://` LAN pairing)
- `com.google.android.gms.permission.AD_ID` stripped via `tools:node="remove"`

> **Rule:** Never add `ACCESS_BACKGROUND_LOCATION`, `QUERY_ALL_PACKAGES`, `MANAGE_EXTERNAL_STORAGE`, or `REQUEST_INSTALL_PACKAGES`. Every sensitive peripheral in `crates/selfware-mobile/src/peripherals.rs` enforces `requires_foreground() == true`.

### Check C — Release `signingConfigs` & Non-Debug Bundle Signature Verification (`app/build.gradle.kts` ✅)
`app/build.gradle.kts` defines `signingConfigs.create("release")` driven strictly by environment variables (`SELFWARE_RELEASE_STORE_FILE`, `SELFWARE_RELEASE_STORE_PASSWORD`, `SELFWARE_RELEASE_KEY_ALIAS`, `SELFWARE_RELEASE_KEY_PASSWORD`) and sets `ndk.debugSymbolLevel = "SYMBOL_TABLE"`:

```kotlin
    signingConfigs {
        create("release") {
            val keystorePath = System.getenv("SELFWARE_RELEASE_STORE_FILE")
            if (!keystorePath.isNullOrBlank()) {
                storeFile = file(keystorePath)
                storePassword = System.getenv("SELFWARE_RELEASE_STORE_PASSWORD")
                keyAlias = System.getenv("SELFWARE_RELEASE_KEY_ALIAS")
                keyPassword = System.getenv("SELFWARE_RELEASE_KEY_PASSWORD")
            }
        }
    }
```

> **Fail-Closed Signing Verification:** When `SELFWARE_RELEASE_STORE_FILE` is unset (e.g., in unsigned CI compile checks), `signingConfig` is `null` and `:app:bundleRelease` emits an unsigned `.aab`. Before uploading to Google Play Console, always assert that `SELFWARE_RELEASE_STORE_FILE` is set and verify `jarsigner -verify -verbose -certs app/build/outputs/bundle/release/app-release.aab` reports `jar verified.` with your upload certificate (never unsigned and never `CN=Android Debug`).

### Check D — Android 15+ 16 KB Memory Page-Size Alignment (Configured in Repo ✅)
Google Play enforces **16 KB ELF `LOAD` segment alignment** for all apps targeting Android 15 (`targetSdk = 35`) shipping native `.so` libraries (`libselfware_mobile.so` and `libselfware_mobile_jni.so`):

1. **Rust `libselfware_mobile.so` (`cargo-ndk`):**
   ```bash
   RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
     cargo ndk -t arm64-v8a -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs \
     build --release -p selfware-mobile
   ```
2. **CMake & Gradle (`app/src/main/cpp/CMakeLists.txt` & `app/build.gradle.kts`):** Already configured with `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON`, `target_link_options(selfware_mobile_jni PRIVATE "-Wl,-z,max-page-size=16384")`, and `packaging.jniLibs.useLegacyPackaging = false`.
3. **Verify both `.so` binaries before bundling:**
   ```bash
   llvm-readelf -l mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so \
     | grep -E "LOAD"
   # Every LOAD segment Align column must read `0x4000` (16384) or higher (e.g., 0x10000).
   ```

### Check E — Adaptive Launcher Icon & Version Parity (`0.9.22` / `versionCode = 922` ✅)
- **Adaptive Icon:** `res/mipmap-anydpi-v26/ic_launcher.xml` and `res/mipmap-anydpi-v26/ic_launcher_round.xml` configure `<adaptive-icon>` (`@color/ic_launcher_background` `#0A0C0E` + `@drawable/ic_launcher_foreground` + `@drawable/ic_launcher_monochrome` for Android 13+ themed icons).
- **Version & SDK Envelope Alignment (`0.9.22` / `versionCode = 922` / `146` C99 exports / `146` JNI exports):** `app/build.gradle.kts` sets `versionName = "0.9.22"`, `versionCode = 922`, `minSdk = 29` (Android 10+, with API 31+ guard on `SpeechRecognizer.createOnDeviceSpeechRecognizer` and 16 kHz local PCM fallback on API 29–30), and `targetSdk = 35`, aligned with root `Cargo.toml` (`"0.9.22"`), `crates/selfware-mobile/Cargo.toml` (`"0.9.22"`), iOS `project.yml` (`MARKETING_VERSION = "0.9.22"`, `CFBundleShortVersionString = "$(MARKETING_VERSION)"`, `iOS 17.0+`), and the `146`-symbol C99 ABI (`146` JNI exports). Keep `python3 scripts/verify_mobile_artifact_bound_evidence.py --check-repo-contracts` green before every archive.

---

## 3. Upload Keystore Creation & Play App Signing

Use **Google Play App Signing** (recommended default): generate a dedicated **upload keystore** once, store it securely outside the git repository (e.g., encrypted password manager + hardware backup), and enroll it in Play Console:

```bash
keytool -genkeypair \
  -v \
  -storetype PKCS12 \
  -keystore ~/.selfware-secrets/selfware-play-upload.jks \
  -alias selfware-upload \
  -keyalg RSA \
  -keysize 4096 \
  -validity 10000 \
  -dname "CN=Selfware Release, OU=Mobile, O=Selfware, L=San Francisco, ST=CA, C=US"
```

> **Security Rule:** NEVER commit `.jks`, `.keystore`, `.p12`, or `keystore.properties` files to git, and verify `.gitignore` excludes `*.jks`, `*.keystore`, and `keystore.properties`.
