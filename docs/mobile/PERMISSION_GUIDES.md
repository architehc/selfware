# Task-Dependent Device Permission Guides Specification (F6)

**Implementation**: `crates/selfware-mobile/src/privacy.rs` (`permission_guide_for_task`)
**Input Contract**: `DeviceServiceMap` (`crates/selfware-mobile/src/voice_router.rs`)

---

## 1. Design Goals

1. **Least-Privilege & Task-Dependent**: Purely declarative tasks (e.g., `"Build a minimalist poetry notebook"`) return `steps = []` and run immediately inside the encrypted sandbox with zero OS permission prompts.
2. **Honest Platform Keys & Restrictions**: Every `PermissionGuideStep` names the exact Android (`android.permission.*`), Solana Seeker (`Seed Vault / TEEPIN`), iOS (`NS*UsageDescription` / `CoreNFC` / `MFi`), or Simulator/Emulator constraint, paired with its measured `InterfaceAvailability`.
3. **Never Dead-End Creative Flow**: Every step supplies a concrete `sandbox_fallback` (such as 16 kHz PCM quick chips, manual observation forms, or simulated sensor streams) so declined permissions or simulator hardware limits never block user creativity.
4. **0 B Cloud Egress Invariant**: `airgap_note` and every step's `privacy_boundary` enforce foreground-only gating for sensitive sensors and `0 B` post-download cloud egress.

---

## 2. Complete 12-Interface + Solana Seeker Permission Matrix

| `PeripheralInterface` | Android / Solana Seeker Key & Steps | iOS / Simulator Key & Platform Constraint | Privacy Boundary & Sandbox Fallback |
|---|---|---|---|
| `audio_mic` | `android.permission.RECORD_AUDIO`; on-device `SpeechRecognizer` (`EXTRA_PREFER_OFFLINE`), or automatic 16 kHz mono `AudioRecord` PCM + quick chips on emulators lacking offline packs. | `NSMicrophoneUsageDescription` + `NSSpeechRecognitionUsageDescription` (`requiresOnDeviceRecognition=true`). **iOS Simulator**: lacks offline dictation assets (`I/O -> Audio Input` for raw 16 kHz PCM, or quick chips). | Foreground-only; `0 B` cloud egress. Fallback: Quick Voice Morph chips or local text composer. |
| `audio_speaker` | `android.speech.tts.TextToSpeech` (no runtime prompt; `KEY_FEATURE_NETWORK_SYNTHESIS="false"`, local voices only). | `AVAudioSession` + offline `AVSpeechSynthesizer` (no runtime prompt). | Local synthesis only; `0 B` egress. Fallback: animated Phi caption & markdown card. |
| `haptics` | `android.permission.VIBRATE` (normal permission). | `CoreHaptics` (no runtime prompt; Taptic Engine on physical iPhone). | Local actuation; `0 B` egress. Fallback: crisp visual pulse confirmation. |
| `camera_optical` | `android.permission.CAMERA` (Allow only while using app). | `NSCameraUsageDescription` (physical iPhone required; absent on iOS Simulator). | Foreground-only; frames never uploaded (`0 B` egress). Fallback: manual QR/code string entry. |
| `imu_motion` | `android.permission.HIGH_SAMPLING_RATE_SENSORS` (standard `SensorManager` IMU available in-app). | `NSMotionUsageDescription` (`CMMotionManager`). | Session-local reads; `0 B` egress. Fallback: simulated IMU curves in sandbox. |
| `environment_sensors` | `SensorManager` (no runtime prompt; exposes only sensors reported by hardware). | `NSMotionUsageDescription` (`CMAltimeter` barometer only; **iOS does not expose ambient light, temperature, or humidity**). | Local read-only; `0 B` egress. Fallback: manual reading log or simulated environmental curve. |
| `ble_gatt` | `android.permission.BLUETOOTH_SCAN` + `BLUETOOTH_CONNECT` (Nearby devices + Bluetooth On). | `NSBluetoothAlwaysUsageDescription` (physical iPhone required; absent on iOS Simulator). | Foreground/session; `0 B` egress. Fallback: manual entry or simulated BLE heart-rate/scale stream. |
| `nfc_ndef` | `android.permission.NFC` (foreground dispatch only). | `NFCReaderUsageDescription` + CoreNFC entitlement (**mandatory foreground modal scan sheet; NDEF only, no background tag reading or HCE**). | Foreground-only; `0 B` egress. Fallback: manual button or simulated NDEF tag payload. |
| `usb_host` | `android.hardware.usb.host` (`UsbManager` single-device dialog). | `UISupportedExternalAccessoryProtocols` / DriverKit (**MFi or iPadOS DriverKit only; generic USB-OTG bulk transfers unavailable**). | Foreground-only; `0 B` egress. Fallback: import local sample frames in sandbox. |
| `biometric_hsm` | `android.permission.USE_BIOMETRIC` + StrongBox; on **Solana Seeker**, explicit Seed Vault (`com.solanamobile.seedvaultimpl`) / TEEPIN hardware confirmation (raw seed never leaves TEE). | `NSFaceIDUsageDescription` + Secure Enclave (`LocalAuthentication`). | Foreground biometric gate; `0 B` egress. Fallback: local device passphrase key derivation in sandbox. |
| `local_gnss` | `android.permission.ACCESS_FINE_LOCATION` (Allow only while using app; no network A-GPS exfil). | `NSLocationWhenInUseUsageDescription` (While Using the App only). | Foreground-only; `0 B` egress. Fallback: manual place labels without enabling GPS. |
| `system_telemetry` | `BatteryManager` / `PowerManager` (no runtime prompt). | `UIDevice` / `ProcessInfo` (no runtime prompt). | Local read-only; `0 B` egress. Fallback: static capability tier presets. |
