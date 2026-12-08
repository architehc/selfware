# Cross-Device Visual & Peripheral Capability Matrix

> **Honest Status Notice (`AGENTS.md` Rule 3):** Every hardware specification, display metric, memory measurement, STT/TTS probe result, and Solana Mobile package entry in this document comes strictly from live execution (`live_adb`, `live_android_instrumented`, `live_browserstack_espresso`, or `live_ios_simulator`). Physical iOS BrowserStack XCUITest runs were not executed in M1 because the `aarch64-apple-ios` Rust target is not installed locally (`aarch64-apple-ios-sim` only), and no iOS device measurements are extrapolated.

---

## 1. Solana Seeker Hardware Profile (`SM02G4061995835`)

The attached physical Android phone over USB (`SM02G4061995835`) is a **Solana Seeker** (Solana Mobile 2nd-generation phone), **not** a Solana Saga. Live read-only ADB interrogation (`scripts/probe_solana_seeker_adb.py`) and on-device `HardwareProbeInstrumentedTest` (`AndroidPeripheralBridge.probeDeviceServiceMap`) recorded:

| Field | Live Observed Value | Source |
|---|---|---|
| `ro.product.manufacturer` | `Solana Mobile Inc.` | `live_adb` (`getprop`) |
| `ro.product.model` | `Seeker` | `live_adb` (`getprop`) |
| `ro.product.device` / `ro.product.board` | `seeker` / `lotus` | `live_adb` (`getprop`) |
| `ro.soc.model` / `ro.board.platform` / `ro.hardware` | `MT6878` (MediaTek Dimensity 7300) / `mt6878` | `live_adb` (`getprop`) |
| `ro.build.version.release` / `sdk` | `Android 16` (`API 36`, `sdk_full=36.0`) | `live_adb` (`getprop`) |
| `ro.build.custom.version` | `Seeker.260327.001` | `live_adb` (`getprop`) |
| `ro.product.cpu.pagesize.max` | `16384` (16 KiB page size) | `live_adb` (`getprop`) |
| Total RAM / Available RAM | `7478 MiB` / `3330 MiB` (`MemTotal=7657788 kB`) | `live_adb` (`/proc/meminfo`) |
| Display / Density / Refresh | `1200x2670 px` @ `480 dpi` (`400x890 dp`, `flagship`, `120.0 Hz`) | `live_adb` + `live_android_instrumented` |
| Safe-Area Insets (`top` / `bottom`) | `36.67 dp` / `24.0 dp` | `live_android_instrumented` |
| StrongBox KeyMint & App Attest | `android.hardware.strongbox_keystore=300`, `app_attest_key`, `IKeyMintDevice/strongbox`, `IRemotelyProvisionedComponent/strongbox` | `live_adb` (`pm list features`, `service list`) |
| Physical Sensors | `bmi2xy_acc`, `bmi2xy_gyro`, `af6133e`, `spl07` (barometer), `hx9031as_a/b`, step counter/detector | `live_adb` (`dumpsys sensorservice`) |
| Vulkan / GPU | `mali`, `vulkan.version=4206592`, `vulkan.level=1`, `vulkan.compute` | `live_adb` (`getprop`, `pm list features`) |
| On-Device STT & Offline TTS | `on_device_stt_available=true`, `16 kHz PCM min=1280 B`, `9` offline TTS voices (`en-us-x-tpf-local`, etc.) | `live_android_instrumented` |

### Solana Seeker Specific Services (`saga_specific` / `solana_mobile_specific`)

| `service_id` | Status (`live_adb`) | Status (`live_android_instrumented`) | Observed Package / Binder Service | Notes |
|---|---|---|---|---|
| `solana_seed_vault` | `available` | `available` | `com.solanamobile.seedvaultimpl` + binder `seedvault: [android.os.ISeedVaultService]` | Exposes `ACTION_AUTHORIZE_SEED_ACCESS`, `ACTION_GET_PUBLIC_KEY`, `seedvaultui://`. |
| `solana_teepin` | `available` | `available` | `com.google.android.rkpdapp` + `android.hardware.strongbox_keystore` + `app_attest_key` | Hardware-rooted StrongBox/KeyMint + RKP attestation foundation on Seeker. |
| `solana_dapp_store` | `available` | `hardware_absent`* | `com.solanamobile.dappstore`, `.updater`, `com.solanamobile.rewards` | \*Hidden from `PackageManager.getPackageInfo` inside unprivileged apps lacking `<queries>` in `AndroidManifest.xml` (API 30+ package visibility). |
| `solana_mobile_wallet_adapter` | `available` | `hardware_absent`* | `com.solanamobile.wallet` (`MWABottomSheetActivity` for `solana-wallet://v1`) | \*Same API 30+ `<queries>` package visibility note; `adb` confirms `solana-wallet://v1` handler installed. |

---

## 2. Cross-Device Visual, Memory & Voice Matrix

| Device | `measurement_source` | Platform & OS | SoC / Arch | RAM (MB) | Physical Px @ DPI | Logical (`dp`/`pt`) & `ViewportClass` | Safe Area (`top`/`bot`) | Refresh | On-Device STT | Offline TTS |
|---|---|---|---|---:|---|---|---|---|---|---|
| **Solana Seeker (`SM02G4061995835`)** | `live_adb` + `live_android_instrumented` | `android` · Android 16 (API 36) | `MT6878` (`arm64-v8a`) | `7478` | `1200x2670` @ `480` | `400.0 x 890.0 dp` · **`flagship`** | `36.7 / 24.0 dp` | `120 Hz` | `true` (`1280 B` PCM) | `available` (`9` voices) |
| **Google Pixel 11 Pro** | `live_browserstack_espresso` | `android` · Android 17 (API 37) | `Tensor G6` | `11647` | `1080x2410` @ `420` | `411.4 x 918.1 dp` · **`flagship`** | `65.5 / 24.0 dp` | `60 Hz` | `true` (`3840 B` PCM) | `available` (`9` voices) |
| **Samsung Galaxy S25 (`SM-S931B`)** | `live_browserstack_espresso` | `android` · Android 15 (API 35) | `SM8750` | `11118` | `1080x2340` @ `480` | `360.0 x 780.0 dp` · **`compact`** | `30.3 / 48.0 dp` | `30 Hz`* | `true` (`1280 B` PCM) | `unavailable_no_offline_voices` (`0` voices) |
| **Samsung Galaxy Tab S12 Plus (`SM-X846B`)** | `live_browserstack_espresso` | `android` · Android 17 (API 37) | `MT6993` | `11226` | `1752x2800` @ `320` | `876.0 x 1400.0 dp` · **`tablet`** | `34.0 / 48.0 dp` | `120 Hz` | `true` (`1280 B` PCM) | `available` (`19` voices) |
| **Android Emulator (`emulator-5554`)** | `live_adb` + `live_android_instrumented` | `android_emulator` · Android 14 (API 34) | `ranchu` (`arm64`) | `2478` | `320x640` @ `160` | `320.0 x 640.0 dp` · **`compact`** | `24.0 / 0.0 dp` | `60 Hz` | `true` (`1024 B` PCM) | `available` (`14` voices) |
| **iPhone 17 Pro (Simulator)** | `live_ios_simulator` | `ios_simulator` · iOS 26.5 | `apple-simulator-arm64` | `98304` (host) | `1206x2622` @ `480` (`3x`) | `402.0 x 874.0 pt` · **`flagship`** | `62.0 / 34.0 pt` | `60 Hz` | `true` (`on_device_sfspeech`) | `available` (`68` voices) |

> \*Note: BrowserStack `Samsung Galaxy S25-15.0` reported `display.refreshRate = 30.0 Hz` in idle headless instrumentation; `Samsung Galaxy S25` TTS returned `0` offline voices (`unavailable_no_offline_voices`), demonstrating why probing TTS availability live per device matters instead of assuming all Android flagships ship offline voice packs.

### BrowserStack iOS Fleet Catalog & Target Gap

Local `rustup target list --installed` provides `aarch64-apple-darwin`, `aarch64-apple-ios-sim`, and `aarch64-linux-android`, but **not** `aarch64-apple-ios`. Consequently `SelfwareCore.xcframework` contains only `ios-arm64-simulator`, and physical BrowserStack XCUITest v2 iOS runs were not executed in M1. Verified available targets in BrowserStack `/app-automate/devices.json` for M5 once `aarch64-apple-ios` is built:
- Phones: `iPhone 17 Pro-26`, `iPhone 17 Pro Max-26`, `iPhone 17-26`, `iPhone 16 Pro Max-27`, `iPhone 16 Pro-18`, `iPhone 15 Pro-27`, `iPhone 15 Pro-17`.
- Tablets: `iPad Pro 13 2025-26`, `iPad Pro 11 2025-26`, `iPad Pro 13 2024-27`.

---

## 3. 12-Interface Peripheral Capability Comparison

| `PeripheralInterface` | Solana Seeker (ADB / App) | Pixel 11 Pro (API 37) | Galaxy S25 (API 35) | Galaxy Tab S12+ (API 37) | Emulator (`emu-5554`) | iPhone 17 Pro (Sim) |
|---|---|---|---|---|---|---|
| `audio_mic` | `available` / `permission_required` | `permission_required` | `permission_required` | `permission_required` | `available` / `permission_required` | `hardware_absent` (sim) |
| `audio_speaker` | `available` | `available` | `available` | `available` | `available` | `available` |
| `haptics` | `available` | `available` | `available` | **`hardware_absent`** | `available` | `hardware_absent` (sim) |
| `camera_optical` | `available` / `permission_required` | `permission_required` | `permission_required` | `permission_required` | `available` / `permission_required` | `hardware_absent` (sim) |
| `imu_motion` | `available` | `available` | `available` | `available` | `available` | `hardware_absent` (sim) |
| `environment_sensors` | `available` (`spl07` baro+) | `available` | `available` | `available` | `available` | `hardware_absent` (sim) |
| `ble_gatt` | `available` / `permission_required` | `permission_required` | `permission_required` | `permission_required` | `available` / `permission_required` | `hardware_absent` (sim) |
| `nfc_ndef` | **`available`** | `disabled_by_user` | `disabled_by_user` | **`hardware_absent`** | `hardware_absent` | `hardware_absent` (sim) |
| `usb_host` | **`available`** | **`available`** | **`available`** | **`available`** | `hardware_absent` | **`hardware_absent`** (iOS) |
| `biometric_hsm` | `available` (StrongBox) | `available` | `available` | `available` | `available` | `available` (virtual) |
| `local_gnss` | `available` / `permission_required` | `permission_required` | `permission_required` | `permission_required` | `available` / `permission_required` | `hardware_absent` (sim) |
| `system_telemetry` | `available` | `available` | `available` | `available` | `available` | `available` |

> Note: `permission_required` in `live_android_instrumented` reflects Android's honest runtime state before the user grants `RECORD_AUDIO`, `CAMERA`, `BLUETOOTH_SCAN`/`BLUETOOTH_CONNECT`, or `ACCESS_FINE_LOCATION`; `live_adb` reflects physical hardware feature presence (`pm list features`).

---

## 4. Platform Restrictions: iOS vs. Android / Solana Seeker

1. **NFC (`nfc_ndef`)**:
   - **iOS**: CoreNFC requires an interactive modal system bottom sheet per scan/write; silent background NDEF polling is blocked; NFC hardware is absent on iPad and iOS Simulator.
   - **Android / Solana Seeker**: Direct foreground `NfcAdapter.enableReaderMode` / NDEF dispatch without a forced modal system sheet when NFC hardware is present (`ro.hardware.nfc_nci=SNxxx` on Seeker). Absent on tablets like Galaxy Tab S12 Plus and emulators.
2. **USB Host (`usb_host`)**:
   - **iOS**: App sandbox blocks raw USB Host transfers (`CDC-ACM` serial, `HID`, vendor-specific `0xFF`) without Apple MFi or DriverKit entitlements; only standard Audio/MIDI/Storage/UVC classes are accessible via system frameworks.
   - **Android / Solana Seeker**: Open `android.hardware.usb.host` (`UsbManager`) supports `CDC-ACM`, `HID`, `MIDI`, and vendor-specific bulk/interrupt transfers after per-device user confirmation.
3. **Environmental Sensors (`environment_sensors`)**:
   - **iOS**: CoreMotion `CMAltimeter` exposes barometer / relative-altitude only; ambient light, ambient temperature, and humidity APIs are unavailable to third-party apps.
   - **Android / Solana Seeker**: Direct `SensorManager` access to device-present barometer (`spl07` on Seeker), ambient light, proximity, temperature, and humidity sensors.
4. **Bluetooth LE (`ble_gatt`)**:
   - **iOS**: CoreBluetooth exposes opaque per-app `CBPeripheral` UUIDs only; raw Bluetooth MAC addresses are hidden by the OS.
   - **Android**: Requires `BLUETOOTH_SCAN` + `BLUETOOTH_CONNECT` on API 31+; Selfware's `PeripheralPolicyEngine` & `AndroidPeripheralBridge.hashOpaqueDeviceId` redact raw MACs into opaque `ble_<hash>` handles before reaching Micro-Apps.
5. **Memory & Battery Telemetry (`system_telemetry`)**:
   - **iOS**: Jetsam enforces a hard per-process dirty-RAM ceiling (`os_proc_available_memory()`); instantaneous battery current (`uA`), energy counter (`nWh`), and battery temperature (`C`) are private on stock iOS.
   - **Android**: Uses LMK / `ActivityManager.MemoryInfo` and exposes `PowerManager.getCurrentThermalStatus()` plus `BatteryManager` properties.
6. **Android 17 (`API 37`) Test Isolation (`R5` / `F3`)**:
   - Hardware, JNI, peripheral, `DeviceServiceMap`, and STT/TTS instrumented tests live in `HardwareProbeInstrumentedTest.kt` (`@RunWith(AndroidJUnit4::class)`, **zero** `createAndroidComposeRule`), while Compose UI tests live separately in `SelfwareSubstrateInstrumentedTest.kt`. This passed 4/4 cleanly on both `Google Pixel 11 Pro-17.0` and `Samsung Galaxy Tab S12 Plus-17.0`.

---

## 5. Mapped Agent Tools (Consumed by M2 `voice_router.rs`)

| Interface / Service | Mapped Tool Name(s) | Foreground? | Permission Key (Android / iOS) |
|---|---|---|---|
| `audio_mic` | `mic_dictate_local`, `audio_decibel_meter` | Yes | `RECORD_AUDIO` / `NSMicrophoneUsageDescription+NSSpeechRecognitionUsageDescription` |
| `audio_speaker` | `tts_speak_offline` | No | `none` |
| `haptics` | `haptic_pulse` | No | `none` |
| `camera_optical` | `camera_qr_ocr`, `camera_torch_toggle` | Yes | `CAMERA` / `NSCameraUsageDescription` |
| `imu_motion` | `imu_motion_sample` | No | `none` |
| `environment_sensors` | `environment_sensor_read` | No | `none` (`CMAltimeter` barometer-only on iOS) |
| `ble_gatt` | `ble_gatt_scan_decode` | No | `BLUETOOTH_SCAN+CONNECT` / `NSBluetoothAlwaysUsageDescription` |
| `nfc_ndef` | `nfc_ndef_read_write` | Yes | `NFC` / `NFCReaderUsageDescription` |
| `usb_host` | `usb_host_enumerate_transfer` | Yes | `android.hardware.usb.host` / `MFi/DriverKit` |
| `biometric_hsm` | `biometric_vault_gate` | Yes | `USE_BIOMETRIC` / `NSFaceIDUsageDescription` |
| `local_gnss` | `gnss_local_fix` | Yes | `ACCESS_FINE_LOCATION` / `NSLocationWhenInUseUsageDescription` |
| `system_telemetry` | `system_telemetry_read` | No | `none` |
| `solana_seed_vault` | `solana_seed_vault_sign` | Yes | `com.solanamobile.seedvault.ACCESS_SEED_VAULT` (Solana Seeker only) |
| `solana_teepin` | `solana_teepin_attest` | Yes | `android.hardware.keystore.app_attest_key` (Solana Seeker only) |
| `solana_mobile_wallet_adapter` | `solana_mwa_connect` | Yes | `none` (`solana-wallet://v1`, Solana Seeker) |

---

## 6. Machine-Readable Capability Map Artifacts

All JSON artifacts in `benchmarks/mobile/capability_maps/` match the `DeviceServiceMap` schema in `crates/selfware-mobile/src/peripherals.rs`:

- `benchmarks/mobile/capability_maps/solana_seeker_SM02G4061995835_adb.json` (`live_adb`)
- `benchmarks/mobile/capability_maps/solana_seeker_SM02G4061995835_instrumented.json` (`live_android_instrumented`)
- `benchmarks/mobile/capability_maps/browserstack_google_pixel_11_pro_17_0.json` (`live_browserstack_espresso`, API 37)
- `benchmarks/mobile/capability_maps/browserstack_samsung_galaxy_s25_15_0.json` (`live_browserstack_espresso`, API 35)
- `benchmarks/mobile/capability_maps/browserstack_samsung_galaxy_tab_s12_plus_17_0.json` (`live_browserstack_espresso`, API 37)
- `benchmarks/mobile/capability_maps/android_emulator-5554_adb.json` (`live_adb`)
- `benchmarks/mobile/capability_maps/android_emulator-5554_instrumented.json` (`live_android_instrumented`)
- `benchmarks/mobile/capability_maps/ios_simulator_iphone_17_pro.json` (`live_ios_simulator`)
