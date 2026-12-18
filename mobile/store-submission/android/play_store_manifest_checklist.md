# Android Release Manifest & Gradle Checklist — Selfware Substrate

Actionable compliance audit for `mobile/android/SelfwareSubstrate/` before building the production `.aab` (`./gradlew :app:bundleRelease`) for Google Play Console.

> **Audit Scope (Read-Only):** Audited `app/src/main/AndroidManifest.xml`, `app/build.gradle.kts`, `app/src/main/cpp/CMakeLists.txt`, `app/proguard-rules.pro`, `app/src/main/res/drawable/ic_launcher.xml`, and `AndroidPeripheralBridge.kt`.

---

## 1. Current Baseline Status (Verified Present)

| Check | Current Value | Play Store Status |
|---|---|---|
| `compileSdk` / `targetSdk` | `35` / `35` | **PASS** — meets Google Play Android 15 target API mandate |
| `minSdk` | `29` (Android 10) | **PASS** — on-device `SpeechRecognizer.createOnDeviceSpeechRecognizer` guarded at API 31+ with 16 kHz local PCM fallback on API 29–30 |
| `versionName` / `versionCode` | `"0.9.21"` / `921` | **PASS** — aligned across root `Cargo.toml`, `crates/selfware-mobile/Cargo.toml`, and iOS `MARKETING_VERSION = "0.9.21"` (`iOS 17.0+`) |
| 64-bit native ABI | `abiFilters += "arm64-v8a"` | **PASS** — 64-bit compliant (`146` C99 exports in `libselfware_mobile.so` / `146` JNI exports in `libselfware_mobile_jni.so`) |
| `AD_ID` stripped | `tools:node="remove"` | **PASS** — enforces zero advertising ID collection |
| Backup & Transfer Lockout | `allowBackup="false"`, `fullBackupContent="false"`, `data_extraction_rules.xml` | **PASS** — excludes all domains from cloud backup & device transfer |
| Cleartext Traffic Disabled | `usesCleartextTraffic="false"` + `network_security_config.xml` | **PASS** |
| Release R8 Minification | `isMinifyEnabled = true`, `isShrinkResources = true`, JNI keep rules in `proguard-rules.pro` | **PASS** |

---

## 2. Required Pre-Release Gaps Found in Audit

### Gap A — Missing `<uses-feature android:required="false" />` Declarations (Device Filtering Risk)
Google Play automatically infers `android:required="true"` for hardware features implied by permissions (e.g., `RECORD_AUDIO` implies `microphone`; adding `CAMERA`, `BLUETOOTH_SCAN`, `NFC`, or `ACCESS_FINE_LOCATION` implies `camera`, `camera.autofocus`, `bluetooth_le`, `nfc`, `location.gps`). Without explicit `required="false"` tags, tablets and budget phones lacking NFC, USB-OTG, barometer, flash, or StrongBox are silently filtered out of the Play Store.

**Recommended block to add inside `<manifest>` in `app/src/main/AndroidManifest.xml`:**
```xml
    <!--
        Declare all optional hardware capabilities with android:required="false"
        so phones and tablets lacking NFC, USB Host, barometer, camera flash,
        or StrongBox are never excluded from Google Play distribution.
        AndroidPeripheralBridge.probeInventory() gracefully reports "hardware_absent".
    -->
    <uses-feature android:name="android.hardware.microphone" android:required="false" />
    <uses-feature android:name="android.hardware.audio.output" android:required="false" />
    <uses-feature android:name="android.hardware.camera" android:required="false" />
    <uses-feature android:name="android.hardware.camera.any" android:required="false" />
    <uses-feature android:name="android.hardware.camera.autofocus" android:required="false" />
    <uses-feature android:name="android.hardware.camera.flash" android:required="false" />
    <uses-feature android:name="android.hardware.bluetooth" android:required="false" />
    <uses-feature android:name="android.hardware.bluetooth_le" android:required="false" />
    <uses-feature android:name="android.hardware.nfc" android:required="false" />
    <uses-feature android:name="android.hardware.usb.host" android:required="false" />
    <uses-feature android:name="android.hardware.location" android:required="false" />
    <uses-feature android:name="android.hardware.location.gps" android:required="false" />
    <uses-feature android:name="android.hardware.location.network" android:required="false" />
    <uses-feature android:name="android.hardware.sensor.accelerometer" android:required="false" />
    <uses-feature android:name="android.hardware.sensor.gyroscope" android:required="false" />
    <uses-feature android:name="android.hardware.sensor.compass" android:required="false" />
    <uses-feature android:name="android.hardware.sensor.barometer" android:required="false" />
    <uses-feature android:name="android.hardware.sensor.light" android:required="false" />
    <uses-feature android:name="android.hardware.fingerprint" android:required="false" />
    <uses-feature android:name="android.hardware.biometrics.face" android:required="false" />
    <uses-feature android:name="android.hardware.strongbox_keystore" android:required="false" />
```

### Gap B — Missing `VIBRATE` and Optional Peripheral Permissions Used by `AndroidPeripheralBridge.kt`
`AndroidPeripheralBridge.kt` already implements `triggerHaptic()`, `scanBleOnce()`, `toggleTorch()`, `enumerateUsbDevices()`, and probes NFC/Camera/GPS/Biometrics, yet `AndroidManifest.xml` currently declares only `RECORD_AUDIO` and `INTERNET`.

- **Immediate fix for `triggerHaptic()` (otherwise `vibrator.vibrate()` throws `SecurityException` on physical devices):**
  ```xml
  <uses-permission android:name="android.permission.VIBRATE" />
  ```
- **Add the following ONLY for peripheral interfaces wired to user-facing Micro-App prompts in the shipped release** *(principle of least privilege — never declare unused dangerous permissions)*:
  ```xml
  <!-- BLE GATT central (API 31+): neverForLocation avoids Location permission requirement for BLE health sensors -->
  <uses-permission
      android:name="android.permission.BLUETOOTH_SCAN"
      android:usesPermissionFlags="neverForLocation"
      tools:targetApi="s" />
  <uses-permission android:name="android.permission.BLUETOOTH_CONNECT" />

  <!-- NFC Forum NDEF foreground tag reader/writer -->
  <uses-permission android:name="android.permission.NFC" />

  <!-- Local optical QR/OCR & torch control -->
  <uses-permission android:name="android.permission.CAMERA" />

  <!-- Hardware biometric vault gating (BiometricPrompt) -->
  <uses-permission android:name="android.permission.USE_BIOMETRIC" />

  <!-- Purely foreground local GNSS (NEVER request ACCESS_BACKGROUND_LOCATION) -->
  <uses-permission android:name="android.permission.ACCESS_COARSE_LOCATION" />
  <uses-permission android:name="android.permission.ACCESS_FINE_LOCATION" />
  ```
  > **Rule:** Never add `ACCESS_BACKGROUND_LOCATION`, `QUERY_ALL_PACKAGES`, `MANAGE_EXTERNAL_STORAGE`, or `REQUEST_INSTALL_PACKAGES`. Every sensitive peripheral in `crates/selfware-mobile/src/peripherals.rs` enforces `requires_foreground() == true`.

### Gap C — Missing Release `signingConfigs` & Native Debug Symbols in `app/build.gradle.kts`
`app/build.gradle.kts` currently has **no `signingConfigs`** block, so `./gradlew :app:bundleRelease` produces an unsigned bundle that Google Play Console rejects. It also omits `ndk.debugSymbolLevel`, which triggers a Play Console native symbol warning.

**Recommended addition inside `android { ... }` in `app/build.gradle.kts` (env-var driven, zero committed secrets):**
```kotlin
    signingConfigs {
        create("release") {
            val storeFilePath = System.getenv("SELFWARE_UPLOAD_STORE_FILE")
            if (!storeFilePath.isNullOrBlank()) {
                storeFile = file(storeFilePath)
                storePassword = System.getenv("SELFWARE_UPLOAD_STORE_PASSWORD")
                keyAlias = System.getenv("SELFWARE_UPLOAD_KEY_ALIAS")
                keyPassword = System.getenv("SELFWARE_UPLOAD_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = signingConfigs.getByName("release").takeIf { it.storeFile != null }
            ndk {
                debugSymbolLevel = "SYMBOL_TABLE"
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }
```

### Gap D — Android 15+ 16 KB Memory Page-Size Alignment (Google Play Mandatory Policy)
Google Play enforces **16 KB ELF `LOAD` segment alignment** for all apps targeting Android 15 (API 35+) shipping native `.so` libraries (`libselfware_mobile.so` and `libselfware_mobile_jni.so`).

1. **Rust `libselfware_mobile.so` (`cargo-ndk`):**
   ```bash
   RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
     cargo ndk -t arm64-v8a -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs \
     build --release -p selfware-mobile
   ```
2. **CMake `libselfware_mobile_jni.so` (`app/src/main/cpp/CMakeLists.txt`):**
   Add after `target_link_libraries(selfware_mobile_jni selfware_mobile)`:
   ```cmake
   target_link_options(selfware_mobile_jni PRIVATE "-Wl,-z,max-page-size=16384")
   ```
3. **Verify both `.so` binaries before bundling:**
   ```bash
   llvm-readelf -l mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so \
     | grep -E "LOAD"
   # Every LOAD segment Align column must read `0x4000` (16384) or higher (e.g., 0x10000).
   ```

### Gap E — Adaptive Launcher Icon & Version Parity
- **Adaptive Icon:** `res/drawable/ic_launcher.xml` is currently a flat `<vector>` drawable rather than a `res/mipmap-anydpi-v26/ic_launcher.xml` `<adaptive-icon>` (foreground + `#0A0C0E` background + monochrome layer for Android 13+ themed icons). Upgrading prevents mask cropping on Pixel / Samsung launchers.
- **Version & SDK Envelope Alignment (`0.9.21` / `versionCode = 921` / `146` C99 exports / `146` JNI exports):** `app/build.gradle.kts` sets `versionName = "0.9.21"`, `versionCode = 921`, `minSdk = 29` (Android 10+, with API 31+ guard on `SpeechRecognizer.createOnDeviceSpeechRecognizer` and 16 kHz local PCM fallback on API 29–30), and `targetSdk = 35`, aligned with root `Cargo.toml` (`"0.9.21"`), `crates/selfware-mobile/Cargo.toml` (`"0.9.21"`), iOS `project.yml` (`MARKETING_VERSION = "0.9.21"`, `CFBundleShortVersionString = "$(MARKETING_VERSION)"`, `iOS 17.0+`), and the `146`-symbol C99 ABI (`146` JNI exports). Keep `python3 scripts/verify_mobile_artifact_bound_evidence.py --check-repo-contracts` green before every archive.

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
