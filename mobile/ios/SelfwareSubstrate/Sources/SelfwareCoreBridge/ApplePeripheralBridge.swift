import CryptoKit
import Foundation

#if canImport(AVFoundation)
import AVFoundation
#endif

#if canImport(CoreMedia)
import CoreMedia
#endif

#if canImport(Speech)
import Speech
#endif

#if canImport(CoreBluetooth)
import CoreBluetooth
#endif

#if canImport(CoreLocation)
import CoreLocation
#endif

#if canImport(LocalAuthentication)
import LocalAuthentication
#endif

#if canImport(Metal)
import Metal
#endif

#if os(iOS)
import Darwin
#if canImport(UIKit)
import UIKit
#endif
#if canImport(CoreMotion)
import CoreMotion
#endif
#if canImport(CoreHaptics)
import CoreHaptics
#endif
#if canImport(CoreNFC)
import CoreNFC
#endif
#elseif canImport(AppKit)
import AppKit
#endif

/// Sovereign Apple (iOS / macOS) Universal Phone Peripheral & Hardware Interface Bridge.
///
/// Native Apple HAL counterpart to `crates/selfware-mobile/src/peripherals.rs` and
/// `AndroidPeripheralBridge.kt`:
/// - Probes all 12 canonical peripheral interfaces passively (never triggering unsolicited OS
///   permission sheets) and serializes `DevicePeripheralInventory` JSON for Rust FFI.
/// - Reads strictly local host telemetry (thermal state, physical RAM, battery state on iOS,
///   local volume free/total storage) with `airgap_verified = false` by default (since peripheral
///   telemetry does not measure post-lock OS socket egress) and `0 B` cloud network egress.
/// - Fires local tactile haptics on physical iOS devices via `UIImpactFeedbackGenerator` /
///   `UINotificationFeedbackGenerator` (safe no-op with honest diagnostic note on iOS Simulator
///   and macOS host builds).
/// - Enforces zero-trust command execution in `executeAuthorizedCommand`: Rust
///   `sw_mobile_peripherals_authorize_command` is ALWAYS evaluated first, and OS hardware
///   APIs are dispatched ONLY when `ok == true && allowed == true`.
public enum ApplePeripheralBridge {
    /// Standard Bluetooth SIG 128-bit Base UUID suffix matching Rust & Android bridges.
    public static let bluetoothBaseUuidSuffix = "-0000-1000-8000-00805F9B34FB"

    /// Maximum allowed age (`0 <= age <= 30s`) for live camera capture samples and GNSS `CLLocation.timestamp` fixes (`P1 #8`).
    public static let maxSensorSampleAgeSeconds: TimeInterval = 30.0

    public enum PeripheralSampleFreshnessError: Error, LocalizedError, Equatable, Sendable {
        case missingTimestamp(interface: String)
        case futureSampleTimestamp(interface: String, ageSeconds: Double)
        case staleSampleTimestamp(interface: String, ageSeconds: Double, maxAgeSeconds: Double)
        case invalidGnssFix(String)

        public var errorDescription: String? {
            switch self {
            case .missingTimestamp(let iface):
                return "missing_sample_timestamp (\(iface))"
            case .futureSampleTimestamp(let iface, let age):
                return String(format: "future_sample_timestamp_rejected (%@, age=%.3fs < 0s)", iface, age)
            case .staleSampleTimestamp(let iface, let age, let maxAge):
                return String(format: "stale_sample_timestamp_rejected (%@, age=%.3fs > %.1fs)", iface, age, maxAge)
            case .invalidGnssFix(let reason):
                return "invalid_gnss_fix: \(reason)"
            }
        }
    }

    /// Validates an actual camera sample/capture timestamp against `[0s, maxAgeSeconds]` (`P1 #8`).
    public static func validateCameraCaptureTimestamp(
        captureTimestamp: Date,
        now: Date = Date(),
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds
    ) throws -> Double {
        let age = now.timeIntervalSince(captureTimestamp)
        guard age.isFinite else {
            throw PeripheralSampleFreshnessError.missingTimestamp(interface: "camera_optical")
        }
        guard age >= 0.0 else {
            throw PeripheralSampleFreshnessError.futureSampleTimestamp(interface: "camera_optical", ageSeconds: age)
        }
        guard age <= maxAgeSeconds else {
            throw PeripheralSampleFreshnessError.staleSampleTimestamp(
                interface: "camera_optical",
                ageSeconds: age,
                maxAgeSeconds: maxAgeSeconds
            )
        }
        return age
    }

    /// Validates a host-clock camera sample timestamp (e.g. `CMSampleBuffer` / `AVCapturePhoto.timestamp` seconds) against `[0s, maxAgeSeconds]`.
    public static func validateCameraSampleHostClockAge(
        sampleHostTimeSeconds: Double,
        nowHostTimeSeconds: Double,
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds
    ) throws -> Double {
        guard sampleHostTimeSeconds.isFinite, nowHostTimeSeconds.isFinite, sampleHostTimeSeconds > 0 else {
            throw PeripheralSampleFreshnessError.missingTimestamp(interface: "camera_optical")
        }
        let age = nowHostTimeSeconds - sampleHostTimeSeconds
        guard age >= 0.0 else {
            throw PeripheralSampleFreshnessError.futureSampleTimestamp(interface: "camera_optical", ageSeconds: age)
        }
        guard age <= maxAgeSeconds else {
            throw PeripheralSampleFreshnessError.staleSampleTimestamp(
                interface: "camera_optical",
                ageSeconds: age,
                maxAgeSeconds: maxAgeSeconds
            )
        }
        return age
    }

    #if canImport(CoreMedia)
    /// Validates `CMSampleBufferGetPresentationTimeStamp` against `CMClockGetHostTimeClock()` (`0 <= age <= 30s`).
    public static func validateCameraSampleBufferFreshness(
        _ sampleBuffer: CMSampleBuffer,
        nowHostTimeSeconds: Double? = nil,
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds
    ) throws -> Double {
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        guard pts.isValid, pts.isNumeric, !pts.isIndefinite else {
            throw PeripheralSampleFreshnessError.missingTimestamp(interface: "camera_optical")
        }
        let sampleSeconds = CMTimeGetSeconds(pts)
        let hostNow = nowHostTimeSeconds ?? CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()))
        return try validateCameraSampleHostClockAge(
            sampleHostTimeSeconds: sampleSeconds,
            nowHostTimeSeconds: hostNow,
            maxAgeSeconds: maxAgeSeconds
        )
    }
    #endif

    #if canImport(AVFoundation) && canImport(CoreMedia)
    /// Validates `AVCapturePhoto.timestamp` against `CMClockGetHostTimeClock()` (`0 <= age <= 30s`).
    @available(iOS 11.0, macOS 10.15, *)
    public static func validateCapturedPhotoFreshness(
        _ photo: AVCapturePhoto,
        nowHostTimeSeconds: Double? = nil,
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds
    ) throws -> Double {
        let ts = photo.timestamp
        guard ts.isValid, ts.isNumeric, !ts.isIndefinite else {
            throw PeripheralSampleFreshnessError.missingTimestamp(interface: "camera_optical")
        }
        let sampleSeconds = CMTimeGetSeconds(ts)
        let hostNow = nowHostTimeSeconds ?? CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()))
        return try validateCameraSampleHostClockAge(
            sampleHostTimeSeconds: sampleSeconds,
            nowHostTimeSeconds: hostNow,
            maxAgeSeconds: maxAgeSeconds
        )
    }
    #endif

    /// Builds a verified `camera_optical` capture JSON envelope after enforcing `0 <= age <= 30s` on the actual capture timestamp.
    public static func buildVerifiedCameraCaptureResultJson(
        captureTimestamp: Date?,
        width: Int = 0,
        height: Int = 0,
        now: Date = Date(),
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds,
        latencyUs: UInt64 = 0
    ) -> String {
        guard let captureTimestamp else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "camera_optical",
                latencyUs: latencyUs,
                error: PeripheralSampleFreshnessError.missingTimestamp(interface: "camera_optical").localizedDescription
            )
        }
        do {
            let age = try validateCameraCaptureTimestamp(
                captureTimestamp: captureTimestamp,
                now: now,
                maxAgeSeconds: maxAgeSeconds
            )
            return buildPeripheralResultJson(
                ok: true,
                interface: "camera_optical",
                payload: [
                    "capture_timestamp_unix_ms": UInt64(max(0.0, captureTimestamp.timeIntervalSince1970 * 1000.0)),
                    "sample_age_seconds": sanitizeDouble(age),
                    "width": max(0, width),
                    "height": max(0, height),
                    "freshness_verified": true,
                ],
                latencyUs: latencyUs
            )
        } catch {
            return buildPeripheralResultJson(
                ok: false,
                interface: "camera_optical",
                latencyUs: latencyUs,
                error: error.localizedDescription
            )
        }
    }

    #if canImport(CoreLocation)
    /// Validates `CLLocation` coordinate bounds, non-negative `horizontalAccuracy`, and actual `location.timestamp` age (`0 <= age <= 30s`, rejecting stale cached GNSS fixes).
    public static func validateGnssLocationFreshness(
        _ location: CLLocation,
        now: Date = Date(),
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds
    ) throws -> Double {
        let lat = location.coordinate.latitude
        let lon = location.coordinate.longitude
        guard lat.isFinite, lon.isFinite, (-90.0...90.0).contains(lat), (-180.0...180.0).contains(lon) else {
            throw PeripheralSampleFreshnessError.invalidGnssFix("coordinates out of [-90..90, -180..180] bounds")
        }
        guard location.horizontalAccuracy.isFinite, location.horizontalAccuracy >= 0.0 else {
            throw PeripheralSampleFreshnessError.invalidGnssFix("negative horizontalAccuracy indicates invalid fix")
        }
        let age = now.timeIntervalSince(location.timestamp)
        guard age.isFinite else {
            throw PeripheralSampleFreshnessError.missingTimestamp(interface: "local_gnss")
        }
        guard age >= 0.0 else {
            throw PeripheralSampleFreshnessError.futureSampleTimestamp(interface: "local_gnss", ageSeconds: age)
        }
        guard age <= maxAgeSeconds else {
            throw PeripheralSampleFreshnessError.staleSampleTimestamp(
                interface: "local_gnss",
                ageSeconds: age,
                maxAgeSeconds: maxAgeSeconds
            )
        }
        return age
    }

    /// Builds a `local_gnss` result envelope using actual `location.timestamp` and rejecting stale cached fixes (`age > 30s`) or future timestamps (`age < 0s`).
    public static func buildVerifiedGnssFixResultJson(
        from location: CLLocation?,
        now: Date = Date(),
        maxAgeSeconds: TimeInterval = maxSensorSampleAgeSeconds,
        latencyUs: UInt64 = 0
    ) -> String {
        guard let location else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "local_gnss",
                latencyUs: latencyUs,
                error: "missing_gnss_fix"
            )
        }
        do {
            let age = try validateGnssLocationFreshness(location, now: now, maxAgeSeconds: maxAgeSeconds)
            return buildPeripheralResultJson(
                ok: true,
                interface: "local_gnss",
                payload: [
                    "latitude": sanitizeDouble(location.coordinate.latitude),
                    "longitude": sanitizeDouble(location.coordinate.longitude),
                    "horizontal_accuracy_m": sanitizeDouble(location.horizontalAccuracy),
                    "altitude_m": sanitizeDouble(location.altitude),
                    "fix_timestamp_unix_ms": UInt64(max(0.0, location.timestamp.timeIntervalSince1970 * 1000.0)),
                    "fix_age_seconds": sanitizeDouble(age),
                    "freshness_verified": true,
                ],
                latencyUs: latencyUs
            )
        } catch {
            return buildPeripheralResultJson(
                ok: false,
                interface: "local_gnss",
                latencyUs: latencyUs,
                error: error.localizedDescription
            )
        }
    }
    #endif

    /// Minimum bounded haptic duration hint in milliseconds.
    public static let minHapticDurationMs: UInt32 = 10
    /// Maximum bounded haptic duration hint in milliseconds.
    public static let maxHapticDurationMs: UInt32 = 10_000

    /// Complete ordered list of all 12 canonical `PeripheralInterface` snake_case identifiers.
    public static let allInterfaces: [String] = [
        "audio_mic",
        "audio_speaker",
        "haptics",
        "camera_optical",
        "imu_motion",
        "environment_sensors",
        "ble_gatt",
        "nfc_ndef",
        "usb_host",
        "biometric_hsm",
        "local_gnss",
        "system_telemetry",
    ]

    /// Supported Rust `HapticPattern` wire identifiers.
    public static let supportedHapticPatterns: Set<String> = [
        "click",
        "double_click",
        "heavy_thud",
        "success_pulse",
        "warning_double",
        "error_buzz",
        "breathing_wave",
    ]

    // MARK: - 1. 12-Interface Native Hardware Inventory Probe

    /// Probes exact Apple OS type (`"iOS"`, `"iPadOS"`, `"iOS Simulator"`, `"macOS"`),
    /// exact OS version string, and hardware model identifier (`hw.machine` / `SIMULATOR_MODEL_IDENTIFIER`).
    public static func probeOsVersionMetadata() -> (osType: String, osVersion: String, deviceModel: String) {
        let modelId = probeHardwareModelIdentifier()
        let osVer = ProcessInfo.processInfo.operatingSystemVersion
        let semanticVersion = "\(osVer.majorVersion).\(osVer.minorVersion).\(osVer.patchVersion)"

        #if os(iOS)
        #if targetEnvironment(simulator)
        let isSimulator = true
        #else
        let isSimulator = false
        #endif

        #if canImport(UIKit)
        let (uiVer, isPad) = onMainSync {
            (UIDevice.current.systemVersion, UIDevice.current.userInterfaceIdiom == .pad)
        }
        let versionNumber = uiVer.isEmpty ? semanticVersion : uiVer
        #else
        let isPad = false
        let versionNumber = semanticVersion
        #endif

        let family = isPad ? "iPadOS" : "iOS"
        let osType = isSimulator ? "iOS Simulator" : family
        let osVersion = isSimulator ? "\(family) \(versionNumber) (Simulator)" : "\(family) \(versionNumber)"
        return (osType: osType, osVersion: osVersion, deviceModel: modelId)
        #else
        let fullStr = ProcessInfo.processInfo.operatingSystemVersionString
        let osVersion = fullStr.isEmpty ? "macOS \(semanticVersion)" : "macOS \(semanticVersion) (\(fullStr))"
        return (osType: "macOS", osVersion: osVersion, deviceModel: modelId)
        #endif
    }

    /// Probes live Apple hardware capabilities and passive OS permission states across all 12
    /// canonical peripheral interfaces, returning JSON matching Rust `DevicePeripheralInventory`.
    public static func probeInventoryJson() -> String {
        let nowMs = currentEpochMs()
        let osMeta = probeOsVersionMetadata()

        #if os(iOS)
        let platform = "ios"
        #if targetEnvironment(simulator)
        let isSimulator = true
        #else
        let isSimulator = false
        #endif
        #else
        let platform = "macos"
        let isSimulator = false
        #endif
        let osVersion = osMeta.osVersion

        // 1. Microphone & Audio Output
        let micPermission = probeMicrophonePermission()
        let hasMicHardware = probeHasMicrophoneHardware(isSimulator: isSimulator)

        // 2. Haptics
        let (hasHapticsHardware, hapticsDetail) = probeHapticsCapability(isSimulator: isSimulator)

        // 3. Cameras & LED Torch
        let cameraProbe = probeCameras()

        // 4. IMU Motion & Environmental Sensors (Barometer)
        let (hasImuHardware, hasBarometer, sensorNames, imuDetail, envDetail) = probeMotionAndEnvironment(
            isSimulator: isSimulator
        )

        // 5. Bluetooth LE GATT (passive authorization check — never triggers a system popup)
        let (bleState, blePermission, bleAvailability) = probeBleStatus(isSimulator: isSimulator)

        // 6. NFC NDEF
        let (nfcState, nfcAvailability) = probeNfcStatus(isSimulator: isSimulator)

        // 7. Wired USB Host
        #if os(iOS)
        let usbHostSupported = false
        let usbAvailability = "hardware_absent"
        let usbDetail = "ios_sandbox_standard_classes_only"
        #else
        let usbHostSupported = true
        let usbAvailability = "available"
        let usbDetail = "macos_usb_host_capable"
        #endif

        // 8. Secure Enclave HSM & Local Biometrics (passive check — never prompts Face ID / Touch ID)
        let hasSecureEnclave = SecureEnclave.isAvailable
        let (biometricEnrolled, biometricDetail) = probeBiometricStatus()
        let biometricAvailability = (hasSecureEnclave || biometricEnrolled) ? "available" : "hardware_absent"

        // 9. Local GNSS
        let (gnssAvailability, gnssPermission, gnssDetail) = probeGnssStatus(isSimulator: isSimulator)

        // 10. Local System Telemetry
        let thermalStatus = currentThermalStateLabel()
        let (batteryPercent, _) = probeBatterySnapshot()

        let interfaces: [[String: Any]] = [
            makeInterfaceStatus(
                interface: "audio_mic",
                availability: resolveAvailability(hardwarePresent: hasMicHardware, permission: micPermission),
                permission: micPermission,
                detail: hasMicHardware ? "on_device_avfoundation_pcm" : "no_audio_input_device"
            ),
            makeInterfaceStatus(
                interface: "audio_speaker",
                availability: "available",
                permission: "not_applicable",
                detail: "local_avfoundation_output"
            ),
            makeInterfaceStatus(
                interface: "haptics",
                availability: hasHapticsHardware ? "available" : "hardware_absent",
                permission: "not_applicable",
                detail: hapticsDetail
            ),
            makeInterfaceStatus(
                interface: "camera_optical",
                availability: resolveAvailability(
                    hardwarePresent: cameraProbe.cameraCount > 0,
                    permission: cameraProbe.permission
                ),
                permission: cameraProbe.permission,
                detail: "cameras=\(cameraProbe.cameraCount),torch=\(cameraProbe.hasTorch)"
            ),
            makeInterfaceStatus(
                interface: "imu_motion",
                availability: hasImuHardware ? "available" : "hardware_absent",
                permission: "not_applicable",
                detail: imuDetail
            ),
            makeInterfaceStatus(
                interface: "environment_sensors",
                availability: hasBarometer ? "available" : "hardware_absent",
                permission: "not_applicable",
                detail: envDetail
            ),
            makeInterfaceStatus(
                interface: "ble_gatt",
                availability: bleAvailability,
                permission: blePermission,
                detail: "state=\(bleState)"
            ),
            makeInterfaceStatus(
                interface: "nfc_ndef",
                availability: nfcAvailability,
                permission: "not_applicable",
                detail: "state=\(nfcState)"
            ),
            makeInterfaceStatus(
                interface: "usb_host",
                availability: usbAvailability,
                permission: "not_applicable",
                detail: usbDetail
            ),
            makeInterfaceStatus(
                interface: "biometric_hsm",
                availability: biometricAvailability,
                permission: "not_applicable",
                detail: "secure_enclave=\(hasSecureEnclave),\(biometricDetail)"
            ),
            makeInterfaceStatus(
                interface: "local_gnss",
                availability: gnssAvailability,
                permission: gnssPermission,
                detail: gnssDetail
            ),
            makeInterfaceStatus(
                interface: "system_telemetry",
                availability: "available",
                permission: "not_applicable",
                detail: "thermal=\(thermalStatus),battery_pct=\(batteryPercent)"
            ),
        ]

        let camerasObj: [String: Any] = [
            "camera_count": cameraProbe.cameraCount,
            "has_back_camera": cameraProbe.hasBackCamera,
            "has_front_camera": cameraProbe.hasFrontCamera,
            "has_torch": cameraProbe.hasTorch,
        ]

        let inventory: [String: Any] = [
            "platform": platform,
            "os_type": osMeta.osType,
            "os_version": osVersion,
            "device_model": osMeta.deviceModel,
            "probed_at_ms": nowMs,
            "interfaces": interfaces,
            "sensor_names": sensorNames,
            "ble_state": bleState,
            "nfc_state": nfcState,
            "usb_host_supported": usbHostSupported,
            "attached_usb_count": 0,
            "strongbox_or_secure_enclave": hasSecureEnclave,
            "hardware_biometric_enrolled": biometricEnrolled,
            "cameras": camerasObj,
            "airgap_verified": false,
        ]

        return encodeJsonString(inventory)
    }

    // MARK: - 1b. Cross-Device Visual Metrics, Jetsam Headroom, Voice & Service Map

    /// Physical and logical display/screen-fit metrics probed on Apple devices.
    public struct DisplayCapabilitySnapshot: Equatable, Sendable {
        public let screenWidthPx: Int
        public let screenHeightPx: Int
        public let densityDpi: Int
        public let logicalWidth: Double
        public let logicalHeight: Double
        public let viewportClass: String
        public let safeAreaTopDp: Double
        public let safeAreaBottomDp: Double
        public let refreshRateHz: Double

        public init(
            screenWidthPx: Int,
            screenHeightPx: Int,
            densityDpi: Int,
            logicalWidth: Double,
            logicalHeight: Double,
            viewportClass: String,
            safeAreaTopDp: Double,
            safeAreaBottomDp: Double,
            refreshRateHz: Double
        ) {
            self.screenWidthPx = screenWidthPx
            self.screenHeightPx = screenHeightPx
            self.densityDpi = densityDpi
            self.logicalWidth = logicalWidth
            self.logicalHeight = logicalHeight
            self.viewportClass = viewportClass
            self.safeAreaTopDp = safeAreaTopDp
            self.safeAreaBottomDp = safeAreaBottomDp
            self.refreshRateHz = refreshRateHz
        }
    }

    /// Probes active screen dimensions, pixel density, `ViewportClass`, safe-area insets,
    /// and maximum refresh rate on iOS (`UIWindowScene`) or macOS (`NSScreen`).
    public static func probeDisplayMetrics() -> DisplayCapabilitySnapshot {
        #if os(iOS) && canImport(UIKit)
        return onMainSync {
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            let windowScene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
            let screen = windowScene?.screen
            let bounds = screen?.bounds ?? CGRect(x: 0, y: 0, width: 390, height: 844)
            let nativeBounds = screen?.nativeBounds ?? CGRect(x: 0, y: 0, width: 1170, height: 2532)
            let scale = Double((screen?.scale ?? 3.0) > 0 ? (screen?.scale ?? 3.0) : 1.0)
            let widthPx = Int(nativeBounds.width > 0 ? nativeBounds.width.rounded() : (bounds.width * scale).rounded())
            let heightPx = Int(nativeBounds.height > 0 ? nativeBounds.height.rounded() : (bounds.height * scale).rounded())
            let logicalW = Double(bounds.width)
            let logicalH = Double(bounds.height)
            let densityDpi = Int((scale * 160.0).rounded())
            let keyWindow = windowScene?.windows.first(where: { $0.isKeyWindow }) ?? windowScene?.windows.first
            let insets = keyWindow?.safeAreaInsets ?? .zero
            let refreshHz = Double(screen?.maximumFramesPerSecond ?? 60)
            return DisplayCapabilitySnapshot(
                screenWidthPx: widthPx,
                screenHeightPx: heightPx,
                densityDpi: max(densityDpi, 160),
                logicalWidth: logicalW,
                logicalHeight: logicalH,
                viewportClass: ViewportClass.fromWidth(logicalW).wireName,
                safeAreaTopDp: Double(insets.top),
                safeAreaBottomDp: Double(insets.bottom),
                refreshRateHz: refreshHz > 0 ? refreshHz : 60.0
            )
        }
        #elseif canImport(AppKit)
        if let screen = NSScreen.main ?? NSScreen.screens.first {
            let scale = Double(screen.backingScaleFactor > 0 ? screen.backingScaleFactor : 2.0)
            let frame = screen.frame
            let logicalW = Double(frame.width)
            let logicalH = Double(frame.height)
            let widthPx = Int((logicalW * scale).rounded())
            let heightPx = Int((logicalH * scale).rounded())
            let densityDpi = Int((scale * 160.0).rounded())
            let refreshHz = Double(screen.maximumFramesPerSecond)
            return DisplayCapabilitySnapshot(
                screenWidthPx: widthPx,
                screenHeightPx: heightPx,
                densityDpi: max(densityDpi, 160),
                logicalWidth: logicalW,
                logicalHeight: logicalH,
                viewportClass: ViewportClass.fromWidth(logicalW).wireName,
                safeAreaTopDp: 0.0,
                safeAreaBottomDp: 0.0,
                refreshRateHz: refreshHz > 0 ? refreshHz : 60.0
            )
        }
        return DisplayCapabilitySnapshot(
            screenWidthPx: 0,
            screenHeightPx: 0,
            densityDpi: 160,
            logicalWidth: 0,
            logicalHeight: 0,
            viewportClass: ViewportClass.compact.wireName,
            safeAreaTopDp: 0,
            safeAreaBottomDp: 0,
            refreshRateHz: 60.0
        )
        #else
        return DisplayCapabilitySnapshot(
            screenWidthPx: 0,
            screenHeightPx: 0,
            densityDpi: 160,
            logicalWidth: 0,
            logicalHeight: 0,
            viewportClass: ViewportClass.compact.wireName,
            safeAreaTopDp: 0,
            safeAreaBottomDp: 0,
            refreshRateHz: 60.0
        )
        #endif
    }

    /// Returns exact hardware model identifier (`SIMULATOR_MODEL_IDENTIFIER` on Simulator,
    /// `utsname.machine` on physical devices / macOS).
    public static func probeHardwareModelIdentifier() -> String {
        #if targetEnvironment(simulator)
        if let simModel = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"],
           !simModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        {
            return simModel
        }
        #endif
        var systemInfo = utsname()
        uname(&systemInfo)
        let mirror = Mirror(reflecting: systemInfo.machine)
        let bytes = mirror.children.compactMap { child -> UInt8? in
            guard let val = child.value as? Int8, val != 0 else { return nil }
            return UInt8(bitPattern: val)
        }
        return String(bytes: bytes, encoding: .utf8) ?? "Apple"
    }

    /// Queries iOS Jetsam per-process dirty-RAM headroom via `os_proc_available_memory()`.
    /// Strictly gated to physical iOS/iPadOS devices; returns `nil` on iOS Simulator and macOS.
    public static func probeJetsamAvailableMemoryMb() -> UInt64? {
        #if os(iOS) && !targetEnvironment(simulator)
        let bytes = os_proc_available_memory()
        if bytes > 0 {
            return UInt64(bytes) / (1024 * 1024)
        }
        return nil
        #else
        return nil
        #endif
    }

    /// Passively inspects on-device `SFSpeechRecognizer` support and offline `AVSpeechSynthesizer`
    /// voice count without triggering microphone or speech permission dialogs.
    public static func probeVoiceReadinessJson() -> String {
        #if canImport(Speech)
        let onDeviceStt = SFSpeechRecognizer(locale: Locale.current)?.supportsOnDeviceRecognition ?? false
        #else
        let onDeviceStt = false
        #endif

        #if canImport(AVFoundation)
        let allVoices = AVSpeechSynthesisVoice.speechVoices()
        let langPrefix = Locale.current.language.languageCode?.identifier ?? "en"
        let matchingVoices = allVoices.filter { $0.language.hasPrefix(langPrefix) }
        let sampleVoices = Array(matchingVoices.prefix(5)).map { "\($0.name) (\($0.language))" }
        let voiceCount = allVoices.count
        #else
        let sampleVoices: [String] = []
        let voiceCount = 0
        #endif

        let payload: [String: Any] = [
            "on_device_stt_available": onDeviceStt,
            "stt_fallback_mode": onDeviceStt ? "on_device_sfspeech" : "local_16khz_pcm_fallback",
            "offline_tts_voice_count": voiceCount,
            "offline_tts_status": voiceCount > 0 ? "available" : "unavailable_no_voices",
            "offline_tts_sample_voices": sampleVoices,
            "airgap_verified": false,
        ]
        return encodeJsonString(payload)
    }

    /// Returns explicit Apple iOS / iOS Simulator platform restrictions for an interface.
    public static func platformRestrictionForApple(interface: String, platform: String) -> String? {
        let lower = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isIosSim = (lower == "ios_simulator")
        let isAppleMobile = (lower == "ios" || isIosSim)
        guard isAppleMobile else { return nil }

        switch interface {
        case "nfc_ndef":
            return "CoreNFC requires an interactive modal bottom sheet for each scan/write; silent background NDEF polling is blocked, and NFC hardware is absent on iPad and iOS Simulator."
        case "usb_host":
            return "iOS sandbox blocks raw USB Host transfers (CDC-ACM serial, HID, vendor-specific 0xFF) without Apple MFi or DriverKit entitlements; only standard Audio/MIDI/Storage/UVC classes via system frameworks."
        case "environment_sensors":
            return "iOS CoreMotion CMAltimeter exposes barometer/relative-altitude only; raw ambient light, ambient temperature, and humidity APIs are unavailable to third-party apps."
        case "ble_gatt":
            return "CoreBluetooth exposes opaque per-app CBPeripheral UUIDs only; raw Bluetooth MAC addresses are hidden by iOS."
        case "system_telemetry":
            return "iOS Jetsam enforces a hard per-process dirty-RAM ceiling; instantaneous battery current (uA), energy counter (nWh), and battery temperature (C) are private on stock iOS."
        case "biometric_hsm":
            return "Face ID / Touch ID + Secure Enclave require NSFaceIDUsageDescription; Simulator uses virtualized enrollment without physical Secure Enclave hardware."
        case "audio_mic" where isIosSim:
            return "iOS Simulator typically lacks on-device SFSpeechRecognizer offline packs; VoiceGuide falls back to local 16 kHz PCM capture."
        case "haptics" where isIosSim,
             "imu_motion" where isIosSim,
             "local_gnss" where isIosSim:
            return "Physical sensor/actuator absent on iOS Simulator host."
        default:
            return nil
        }
    }

    /// Cross-platform `mapToolsForInterface` alias delegating to `mappedToolsForApple`.
    public static func mapToolsForInterface(
        interface: String,
        status: String,
        platform: String = "ios"
    ) -> [[String: Any]] {
        mappedToolsForApple(interface: interface, status: status, platform: platform)
    }

    /// Maps an Apple interface & availability state to concrete Micro-App tools.
    public static func mappedToolsForApple(
        interface: String,
        status: String,
        platform: String
    ) -> [[String: Any]] {
        let normalizedStatus = status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if normalizedStatus == "unmeasured"
            || normalizedStatus == "hardware_absent"
            || normalizedStatus == "restricted_by_airgap"
            || normalizedStatus == "restricted_by_air_gap"
        {
            return []
        }
        let isAppleMobile = (platform == "ios" || platform == "ios_simulator")
        switch interface {
        case "audio_mic":
            let perm = isAppleMobile
                ? "NSMicrophoneUsageDescription+NSSpeechRecognitionUsageDescription"
                : "NSMicrophoneUsageDescription"
            return [
                [
                    "tool_name": "mic_dictate_local",
                    "category": "voice",
                    "requires_foreground": true,
                    "permission_key": perm,
                    "app_builder_hint": "Bind to on-device SFSpeechRecognizer or 16 kHz PCM fallback; never stream audio off-device.",
                ],
                [
                    "tool_name": "audio_decibel_meter",
                    "category": "audio",
                    "requires_foreground": true,
                    "permission_key": perm,
                    "app_builder_hint": "Compute local RMS/dBFS acoustic levels from PCM frames in foreground.",
                ],
            ]
        case "audio_speaker":
            return [[
                "tool_name": "tts_speak_offline",
                "category": "voice",
                "requires_foreground": false,
                "permission_key": "none",
                "app_builder_hint": "Synthesize short progress cues or explicit readouts via offline AVSpeechSynthesizer voices.",
            ]]
        case "haptics":
            return [[
                "tool_name": "haptic_pulse",
                "category": "feedback",
                "requires_foreground": false,
                "permission_key": "none",
                "app_builder_hint": "Trigger CoreHaptics / UIFeedbackGenerator tactile feedback.",
            ]]
        case "camera_optical":
            return [
                [
                    "tool_name": "camera_qr_ocr",
                    "category": "vision",
                    "requires_foreground": true,
                    "permission_key": "NSCameraUsageDescription",
                    "app_builder_hint": "Capture local barcode/QR or document OCR text inside the foreground vault.",
                ],
                [
                    "tool_name": "camera_torch_toggle",
                    "category": "vision",
                    "requires_foreground": true,
                    "permission_key": "NSCameraUsageDescription",
                    "app_builder_hint": "Toggle local rear LED flashlight when torch hardware is available.",
                ],
            ]
        case "imu_motion":
            return [[
                "tool_name": "imu_motion_sample",
                "category": "sensors",
                "requires_foreground": false,
                "permission_key": "none",
                "app_builder_hint": "Read CoreMotion accelerometer, gyroscope, and magnetometer vectors locally.",
            ]]
        case "environment_sensors":
            return [[
                "tool_name": "environment_sensor_read",
                "category": "sensors",
                "requires_foreground": false,
                "permission_key": "none",
                "app_builder_hint": "Read barometric pressure / relative altitude via CMAltimeter only.",
            ]]
        case "ble_gatt":
            return [[
                "tool_name": "ble_gatt_scan_decode",
                "category": "wireless",
                "requires_foreground": false,
                "permission_key": "NSBluetoothAlwaysUsageDescription",
                "app_builder_hint": "Scan allowlisted 16/128-bit GATT service UUIDs using opaque CBPeripheral UUIDs.",
            ]]
        case "nfc_ndef":
            return [[
                "tool_name": "nfc_ndef_read_write",
                "category": "wireless",
                "requires_foreground": true,
                "permission_key": "NFCReaderUsageDescription",
                "app_builder_hint": "Present modal CoreNFC sheet for foreground NDEF read/write.",
            ]]
        case "usb_host":
            return [[
                "tool_name": "usb_host_enumerate_transfer",
                "category": "wired",
                "requires_foreground": true,
                "permission_key": isAppleMobile ? "MFi/DriverKit" : "macos_usb_host",
                "app_builder_hint": "Enumerate allowlisted USB accessories within Apple sandbox rules.",
            ]]
        case "biometric_hsm":
            return [[
                "tool_name": "biometric_vault_gate",
                "category": "security",
                "requires_foreground": true,
                "permission_key": "NSFaceIDUsageDescription",
                "app_builder_hint": "Gate sensitive vault actions behind Secure Enclave Face ID / Touch ID.",
            ]]
        case "local_gnss":
            return [[
                "tool_name": "gnss_local_fix",
                "category": "location",
                "requires_foreground": true,
                "permission_key": "NSLocationWhenInUseUsageDescription",
                "app_builder_hint": "Acquire offline satellite GNSS coordinates without cloud transmission.",
            ]]
        case "system_telemetry":
            return [[
                "tool_name": "system_telemetry_read",
                "category": "diagnostics",
                "requires_foreground": false,
                "permission_key": "none",
                "app_builder_hint": "Read local RAM, Jetsam headroom, thermal state, storage capacity, and coarse battery state.",
            ]]
        default:
            return []
        }
    }

    /// Pure-Swift builder for Rust-compatible `DeviceServiceMap` JSON.
    public static func buildDeviceServiceMapJson(
        deviceId: String,
        platform: String,
        osVersion: String,
        totalRamMb: UInt64,
        jetsamAvailableRamMb: UInt64?,
        deviceModel: String,
        manufacturer: String,
        socOrPlatform: String?,
        display: DisplayCapabilitySnapshot,
        interfaceAvailabilities: [String: String],
        observedSource: String,
        voiceProbe: [String: Any]? = nil,
        osType: String? = nil,
        computeBackend: String? = nil
    ) -> String {
        let entries: [[String: Any]] = allInterfaces.map { iface in
            let status = interfaceAvailabilities[iface] ?? "unmeasured"
            var entry: [String: Any] = [
                "interface": iface,
                "status": status,
                "observed_source": observedSource,
                "mapped_tools": mappedToolsForApple(interface: iface, status: status, platform: platform),
            ]
            if let restriction = platformRestrictionForApple(interface: iface, platform: platform) {
                entry["platform_restriction"] = restriction
            }
            return entry
        }

        var root: [String: Any] = [
            "device_id": deviceId,
            "platform": platform,
            "os_version": osVersion,
            "total_ram_mb": totalRamMb,
            "screen_width_px": max(0, display.screenWidthPx),
            "screen_height_px": max(0, display.screenHeightPx),
            "density_dpi": max(1, display.densityDpi),
            "interfaces": entries,
            "saga_specific": [] as [[String: Any]],
            "device_model": deviceModel,
            "manufacturer": manufacturer,
            "logical_width": sanitizeDouble(display.logicalWidth),
            "logical_height": sanitizeDouble(display.logicalHeight),
            "viewport_class": display.viewportClass,
            "safe_area_top_dp": sanitizeDouble(display.safeAreaTopDp),
            "safe_area_bottom_dp": sanitizeDouble(display.safeAreaBottomDp),
            "refresh_rate_hz": sanitizeDouble(display.refreshRateHz),
            "airgap_verified": false,
        ]
        if let osType, !osType.isEmpty {
            root["os_type"] = osType
        }
        if let computeBackend, !computeBackend.isEmpty {
            root["compute_backend"] = computeBackend
        }
        if let socOrPlatform, !socOrPlatform.isEmpty {
            root["soc_or_platform"] = socOrPlatform
        }
        if let jetsamAvailableRamMb {
            root["jetsam_available_ram_mb"] = jetsamAvailableRamMb
            root["jetsam_ceiling_mb"] = jetsamAvailableRamMb
        }
        if let voiceProbe {
            root["voice_probe"] = voiceProbe
        }
        return encodeJsonString(root)
    }

    /// Passively probes whether an Apple Metal GPU device is available on this host/device.
    /// Returns `"cpu-simd"` on iOS Simulator or when `MTLCreateSystemDefaultDevice()` is nil.
    public static func probeComputeBackend() -> String {
        #if targetEnvironment(simulator)
        return "cpu-simd"
        #elseif canImport(Metal)
        return MTLCreateSystemDefaultDevice() != nil ? "apple-metal" : "cpu-simd"
        #else
        return "cpu-simd"
        #endif
    }

    /// Probes live Apple hardware, display metrics, Jetsam ceiling, and STT/TTS readiness,
    /// returning a complete Rust-compatible `DeviceServiceMap` JSON string.
    public static func probeDeviceServiceMapJson() -> String {
        let invJson = probeInventoryJson()
        let invObj = (try? JSONSerialization.jsonObject(with: Data(invJson.utf8)) as? [String: Any]) ?? [:]
        let rawPlatform = (invObj["platform"] as? String) ?? "ios"
        let osMeta = probeOsVersionMetadata()
        let computeBackend = probeComputeBackend()
        #if targetEnvironment(simulator)
        let platform = "ios_simulator"
        let observedSource = "live_ios_simulator"
        #elseif os(iOS)
        let platform = rawPlatform
        let observedSource = "live_ios_device"
        #else
        let platform = "macos"
        let observedSource = "live_macos_host"
        #endif

        let osVersion = (invObj["os_version"] as? String) ?? osMeta.osVersion
        let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
        let jetsamMb = probeJetsamAvailableMemoryMb()
        let display = probeDisplayMetrics()
        let modelId = osMeta.deviceModel

        var availMap: [String: String] = [:]
        if let ifaces = invObj["interfaces"] as? [[String: Any]] {
            for item in ifaces {
                if let name = item["interface"] as? String,
                   let avail = item["availability"] as? String
                {
                    availMap[name] = avail
                }
            }
        }

        let voiceJson = probeVoiceReadinessJson()
        let voiceObj = try? JSONSerialization.jsonObject(with: Data(voiceJson.utf8)) as? [String: Any]
        #if targetEnvironment(simulator)
        let simDeviceName = ProcessInfo.processInfo.environment["SIMULATOR_DEVICE_NAME"]
        let deviceName: String
        if let simDeviceName, !simDeviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, simDeviceName != modelId {
            deviceName = "\(simDeviceName) (\(modelId))"
        } else {
            deviceName = modelId
        }
        let deviceId = "sim-\(modelId.lowercased().replacingOccurrences(of: " ", with: "-"))"
        let soc = "apple-simulator-arm64"
        #else
        let deviceName = modelId
        let deviceId = "\(platform)-\(modelId.lowercased())"
        let soc = modelId
        #endif

        return buildDeviceServiceMapJson(
            deviceId: deviceId,
            platform: platform,
            osVersion: osVersion,
            totalRamMb: totalRamMb,
            jetsamAvailableRamMb: jetsamMb,
            deviceModel: deviceName,
            manufacturer: "Apple",
            socOrPlatform: soc,
            display: display,
            interfaceAvailabilities: availMap,
            observedSource: observedSource,
            voiceProbe: voiceObj,
            osType: osMeta.osType,
            computeBackend: computeBackend
        )
    }

    /// Probes live Apple hardware metrics formatted for Rust's `CompatibilityProbeOverride`
    /// (`sw_mobile_evaluate_model_compatibility_json`), strictly failing closed on iOS Simulator.
    public static func probeCompatibilityProbeOverrideJson(verifySha256: Bool = true) -> String {
        let osMeta = probeOsVersionMetadata()
        let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
        let storage = probeLocalStorageCapacityMb()
        let thermal = currentThermalStateLabel()

        var payload: [String: Any] = [
            "os_type": osMeta.osType,
            "os_version": osMeta.osVersion,
            "device_model": osMeta.deviceModel,
            "total_ram_mb": totalRamMb,
            "free_storage_mb": storage.availableMb,
            "thermal_state": thermal,
            "thermal_measured": thermal != "unmeasured",
            "verify_sha256": verifySha256,
        ]

        let detectedAccelerators: [String] = (probeComputeBackend() == "apple-metal")
            ? ["apple_metal"]
            : []
        #if targetEnvironment(simulator)
        payload["platform"] = "ios_simulator"
        payload["is_simulator"] = true
        payload["soc"] = "apple-simulator-arm64"
        payload["accelerators"] = [String]()
        #elseif os(iOS)
        payload["platform"] = "ios"
        payload["is_simulator"] = false
        payload["soc"] = osMeta.deviceModel
        payload["accelerators"] = detectedAccelerators
        if let jetsamMb = probeJetsamAvailableMemoryMb() {
            payload["jetsam_ceiling_mb"] = jetsamMb
            payload["available_ram_mb"] = jetsamMb
            payload["ram_available_measured"] = true
        } else {
            payload["ram_available_measured"] = false
        }
        #else
        payload["platform"] = "macos"
        payload["is_simulator"] = false
        payload["soc"] = osMeta.deviceModel
        payload["accelerators"] = detectedAccelerators
        #endif

        return encodeJsonString(payload)
    }

    // MARK: - 2. Strictly Local System Telemetry (`0 B` Egress)

    /// Reads local thermal state, physical RAM, CPU counts, iOS battery state, and local disk
    /// free/total capacity, returning a Rust-compatible `PeripheralResult` JSON envelope with
    /// `airgap_verified = false` (no OS socket egress witness measured here) and `0 B` cloud egress.
    public static func readSystemTelemetryJson() -> String {
        let startNs = DispatchTime.now().uptimeNanoseconds
        let processInfo = ProcessInfo.processInfo

        let thermalStatus = currentThermalStateLabel()
        let physicalMemoryBytes = processInfo.physicalMemory
        let totalRamMb = physicalMemoryBytes / (1024 * 1024)
        let (batteryPercent, batteryState) = probeBatterySnapshot()
        let isCharging = (batteryState == "charging" || batteryState == "full")
        let (availableStorageMb, totalStorageMb) = probeLocalDiskCapacityMb()

        #if os(iOS)
        let platform = "ios"
        #else
        let platform = "macos"
        #endif
        #if targetEnvironment(simulator)
        let isSimulator = true
        let jetsamAvailableRamMb: UInt64? = nil
        #else
        let isSimulator = false
        let jetsamAvailableRamMb = probeJetsamAvailableMemoryMb()
        #endif

        return buildSystemTelemetryJson(
            platform: platform,
            isSimulator: isSimulator,
            thermalStatus: thermalStatus,
            lowPowerMode: processInfo.isLowPowerModeEnabled,
            physicalMemoryBytes: physicalMemoryBytes,
            totalRamMb: totalRamMb,
            processorCount: processInfo.processorCount,
            activeProcessorCount: processInfo.activeProcessorCount,
            batteryPercent: batteryPercent,
            batteryState: batteryState,
            isCharging: isCharging,
            availableStorageMb: availableStorageMb,
            totalStorageMb: totalStorageMb,
            jetsamAvailableRamMb: jetsamAvailableRamMb,
            latencyUs: elapsedUs(since: startNs)
        )
    }

    internal static func buildSystemTelemetryJson(
        platform: String,
        isSimulator: Bool,
        thermalStatus: String,
        lowPowerMode: Bool,
        physicalMemoryBytes: UInt64,
        totalRamMb: UInt64,
        processorCount: Int,
        activeProcessorCount: Int,
        batteryPercent: Int,
        batteryState: String,
        isCharging: Bool,
        availableStorageMb: UInt64,
        totalStorageMb: UInt64,
        jetsamAvailableRamMb: UInt64?,
        latencyUs: UInt64
    ) -> String {
        let runtimeEnvironment = isSimulator ? "ios_simulator" : platform
        let jetsamGateEligible = !isSimulator
        let normalizedThermal = thermalStatus
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let thermalMeasured = !isSimulator &&
            (normalizedThermal == "nominal" ||
                normalizedThermal == "fair" ||
                normalizedThermal == "serious" ||
                normalizedThermal == "critical")

        var payload: [String: Any] = [
            "platform": platform,
            "is_simulator": isSimulator,
            "runtime_environment": runtimeEnvironment,
            "jetsam_gate_eligible": jetsamGateEligible,
            "thermal_status": thermalStatus,
            "thermal_measured": thermalMeasured,
            "low_power_mode": lowPowerMode,
            "physical_memory_bytes": physicalMemoryBytes,
            "total_ram_mb": totalRamMb,
            "processor_count": processorCount,
            "active_processor_count": activeProcessorCount,
            "battery_percent": batteryPercent,
            "battery_state": batteryState,
            "is_charging": isCharging,
            "available_storage_mb": availableStorageMb,
            "total_storage_mb": totalStorageMb,
            "network_egress_bytes": 0,
            "cloud_egress_bytes": 0,
            "telemetry_limits_note": "Stock iOS restricts instantaneous battery current (uA), charge counter (uAh), energy counter (nWh), and battery temperature (C) to private kernel entitlements.",
        ]
        if !isSimulator, let jetsamMb = jetsamAvailableRamMb {
            payload["jetsam_available_ram_mb"] = jetsamMb
            payload["available_ram_mb"] = jetsamMb
            payload["ram_available_measured"] = true
            payload["jetsam_available_measured"] = true
        } else {
            payload["ram_available_measured"] = false
            payload["jetsam_available_measured"] = false
            if isSimulator {
                payload["jetsam_note"] = "ios_simulator reports host macOS RAM; Jetsam feasibility checks are gated on platform != ios_simulator"
            }
        }
        if isCharging {
            payload["energy_measurement_note"] = "External power connected (is_charging=true); batteryLevel reflects charger-connected state."
        }

        return buildPeripheralResultJson(
            ok: true,
            interface: "system_telemetry",
            payload: payload,
            latencyUs: latencyUs
        )
    }

    // MARK: - 3. Tactile Haptics (`UIImpactFeedbackGenerator` / `UINotificationFeedbackGenerator`)

    /// Triggers a tactile haptic pattern on iOS via `UIImpactFeedbackGenerator` /
    /// `UINotificationFeedbackGenerator`, or returns a crash-safe honest no-op result on
    /// iOS Simulator and macOS hosts.
    public static func triggerHapticJson(
        pattern: String,
        intensity: Float = 0.8,
        durationMs: UInt32 = 40
    ) -> String {
        let startNs = DispatchTime.now().uptimeNanoseconds
        let normalized = pattern.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let resolvedPattern = supportedHapticPatterns.contains(normalized) ? normalized : "click"
        let clampedIntensity: Float = intensity.isFinite
            ? min(max(intensity, 0.05), 1.0)
            : 0.5
        let clampedDuration = min(max(durationMs, minHapticDurationMs), maxHapticDurationMs)

        #if os(iOS) && canImport(UIKit)
        let cgIntensity = CGFloat(clampedIntensity)
        let generatorKind = onMainSync { () -> String in
            switch resolvedPattern {
            case "success_pulse":
                let gen = UINotificationFeedbackGenerator()
                gen.prepare()
                gen.notificationOccurred(.success)
                return "ui_notification_success"
            case "warning_double":
                let gen = UINotificationFeedbackGenerator()
                gen.prepare()
                gen.notificationOccurred(.warning)
                return "ui_notification_warning"
            case "error_buzz":
                let gen = UINotificationFeedbackGenerator()
                gen.prepare()
                gen.notificationOccurred(.error)
                return "ui_notification_error"
            case "heavy_thud":
                let gen = UIImpactFeedbackGenerator(style: .heavy)
                gen.prepare()
                gen.impactOccurred(intensity: cgIntensity)
                return "ui_impact_heavy"
            case "double_click":
                let gen = UIImpactFeedbackGenerator(style: .rigid)
                gen.prepare()
                gen.impactOccurred(intensity: cgIntensity)
                gen.impactOccurred(intensity: cgIntensity)
                return "ui_impact_rigid_double"
            case "breathing_wave":
                let gen = UIImpactFeedbackGenerator(style: .soft)
                gen.prepare()
                gen.impactOccurred(intensity: cgIntensity)
                return "ui_impact_soft"
            default:
                let gen = UIImpactFeedbackGenerator(style: .medium)
                gen.prepare()
                gen.impactOccurred(intensity: cgIntensity)
                return "ui_impact_medium"
            }
        }

        #if targetEnvironment(simulator)
        let payload: [String: Any] = [
            "pattern": resolvedPattern,
            "intensity": Double(clampedIntensity),
            "duration_ms": clampedDuration,
            "generator": generatorKind,
            "executed_on_hardware": false,
            "simulated_noop": true,
            "note": "iOS Simulator has no physical Taptic Engine; UIKit feedback generator invoked as safe no-op.",
        ]
        #else
        let payload: [String: Any] = [
            "pattern": resolvedPattern,
            "intensity": Double(clampedIntensity),
            "duration_ms": clampedDuration,
            "generator": generatorKind,
            "executed_on_hardware": true,
            "simulated_noop": false,
        ]
        #endif

        return buildPeripheralResultJson(
            ok: true,
            interface: "haptics",
            payload: payload,
            latencyUs: elapsedUs(since: startNs)
        )
        #else
        let payload: [String: Any] = [
            "pattern": resolvedPattern,
            "intensity": Double(clampedIntensity),
            "duration_ms": clampedDuration,
            "generator": "macos_noop",
            "executed_on_hardware": false,
            "simulated_noop": true,
            "note": "macOS host target has no mobile Taptic Engine; haptic request completed as honest safe no-op.",
        ]
        return buildPeripheralResultJson(
            ok: true,
            interface: "haptics",
            payload: payload,
            latencyUs: elapsedUs(since: startNs)
        )
        #endif
    }

    // MARK: - 4. Cross-Platform BLE UUID & Zero-PII Device ID Parity Helpers

    /// Canonicalizes a 16-bit (`0x180D` / `180d`), 32-bit, or full 128-bit BLE UUID into
    /// uppercase RFC-4122 format matching Rust `BleUuidCatalog::canonicalize` and Android.
    public static func canonicalizeBleUuid(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let stripped: String
        if trimmed.hasPrefix("0x") || trimmed.hasPrefix("0X") {
            stripped = String(trimmed.dropFirst(2))
        } else {
            stripped = trimmed
        }

        if stripped.count == 4, stripped.utf8.allSatisfy(isAsciiHexByte) {
            return "0000\(stripped.uppercased())\(bluetoothBaseUuidSuffix)"
        }
        if stripped.count == 8, stripped.utf8.allSatisfy(isAsciiHexByte) {
            return "\(stripped.uppercased())\(bluetoothBaseUuidSuffix)"
        }
        if trimmed.count == 36 {
            let bytes = Array(trimmed.utf8)
            for (idx, b) in bytes.enumerated() {
                let expectHyphen = (idx == 8 || idx == 13 || idx == 18 || idx == 23)
                if expectHyphen {
                    if b != UInt8(ascii: "-") { return nil }
                } else if !isAsciiHexByte(b) {
                    return nil
                }
            }
            return trimmed.uppercased()
        }
        return nil
    }

    /// Hashes a raw Bluetooth device address or CoreBluetooth peripheral UUID into a non-reversible
    /// local opaque handle (`ble_<16 lowercase hex>`) using `CryptoKit.SHA256`, matching Android & Rust.
    public static func hashOpaqueDeviceId(_ raw: String) -> String {
        let normalized = raw.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        let digest = SHA256.hash(data: Data(normalized.utf8))
        var hex = ""
        hex.reserveCapacity(16)
        for byte in digest.prefix(8) {
            hex.append(String(format: "%02x", byte))
        }
        return "ble_\(hex)"
    }

    // MARK: - 5. Typed Command Dispatch & Zero-Trust Policy Gate

    /// Dispatches a serialized Rust `PeripheralCommand` JSON envelope directly onto Apple HAL handlers.
    ///
    /// Production Micro-App callers MUST call `executeAuthorizedCommand(...)` instead so Rust's
    /// deny-by-default zero-trust policy engine is strictly enforced before touching hardware.
    public static func dispatchCommandJson(_ commandJson: String) -> String {
        let startNs = DispatchTime.now().uptimeNanoseconds
        guard let data = commandJson.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = parsed["cmd"] as? String
        else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "system_telemetry",
                latencyUs: elapsedUs(since: startNs),
                error: "Invalid PeripheralCommand JSON envelope"
            )
        }

        switch cmd {
        case "probe_inventory":
            let invJson = probeInventoryJson()
            let invObj = (invJson.data(using: .utf8)
                .flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? [:]
            return buildPeripheralResultJson(
                ok: true,
                interface: "system_telemetry",
                payload: invObj,
                latencyUs: elapsedUs(since: startNs)
            )

        case "read_system_telemetry":
            return readSystemTelemetryJson()

        case "trigger_haptic":
            let pattern = (parsed["pattern"] as? String) ?? "click"
            let intensity = (parsed["intensity"] as? NSNumber)?.floatValue ?? 0.8
            let durationMs = UInt32(max(0, (parsed["duration_ms"] as? NSNumber)?.intValue ?? 40))
            return triggerHapticJson(pattern: pattern, intensity: intensity, durationMs: durationMs)

        case "camera_torch":
            let enabled = (parsed["enabled"] as? Bool) ?? false
            return toggleCameraTorchJson(enabled: enabled, startNs: startNs)

        case "read_imu":
            return readImuSnapshotJson(
                includeBarometer: (parsed["include_barometer"] as? Bool) ?? true,
                includeMagnetometer: (parsed["include_magnetometer"] as? Bool) ?? true,
                startNs: startNs
            )

        case "ble_scan":
            let rawUuids = (parsed["service_uuids"] as? [String]) ?? []
            var canonicalUuids: [String] = []
            for raw in rawUuids {
                guard let canon = canonicalizeBleUuid(raw) else {
                    return buildPeripheralResultJson(
                        ok: false,
                        interface: "ble_gatt",
                        latencyUs: elapsedUs(since: startNs),
                        error: "Malformed BLE service UUID filter: '\(raw)'"
                    )
                }
                if !canonicalUuids.contains(canon) {
                    canonicalUuids.append(canon)
                }
            }
            return buildPeripheralResultJson(
                ok: false,
                interface: "ble_gatt",
                payload: ["filtered_services": canonicalUuids],
                latencyUs: elapsedUs(since: startNs),
                error: "BLE GATT scan requires active foreground CoreBluetooth central session on physical hardware"
            )

        case "ble_read_characteristic", "ble_write_characteristic":
            return buildPeripheralResultJson(
                ok: false,
                interface: "ble_gatt",
                latencyUs: elapsedUs(since: startNs),
                error: "Command '\(cmd)' requires an active connected CoreBluetooth peripheral session"
            )

        case "nfc_read_tag", "nfc_write_ndef":
            return buildPeripheralResultJson(
                ok: false,
                interface: "nfc_ndef",
                latencyUs: elapsedUs(since: startNs),
                error: "Command '\(cmd)' requires interactive CoreNFC reader sheet on physical NFC-capable iPhone"
            )

        case "usb_enumerate", "usb_transfer":
            return buildPeripheralResultJson(
                ok: false,
                interface: "usb_host",
                latencyUs: elapsedUs(since: startNs),
                error: "Raw USB Host transfers are restricted by iOS app sandbox (use standard Audio/MIDI/Storage APIs)"
            )

        case "camera_local_capture":
            let evalNow = (parsed["now_ms"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue / 1000.0) } ?? Date()
            if let sampleMs = (parsed["sample_timestamp_ms"] as? NSNumber) ?? (parsed["capture_timestamp_ms"] as? NSNumber) {
                let sampleDate = Date(timeIntervalSince1970: sampleMs.doubleValue / 1000.0)
                do {
                    _ = try validateCameraCaptureTimestamp(captureTimestamp: sampleDate, now: evalNow)
                } catch {
                    return buildPeripheralResultJson(
                        ok: false,
                        interface: "camera_optical",
                        latencyUs: elapsedUs(since: startNs),
                        error: error.localizedDescription
                    )
                }
            }
            return buildPeripheralResultJson(
                ok: false,
                interface: "camera_optical",
                latencyUs: elapsedUs(since: startNs),
                error: "Command 'camera_local_capture' requires interactive foreground camera capture view"
            )

        case "biometric_challenge":
            return buildPeripheralResultJson(
                ok: false,
                interface: "biometric_hsm",
                latencyUs: elapsedUs(since: startNs),
                error: "Command 'biometric_challenge' requires interactive LocalAuthentication sheet on foreground UI"
            )

        case "read_local_gnss":
            #if canImport(CoreLocation)
            let evalNow = (parsed["now_ms"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue / 1000.0) } ?? Date()
            if let fixMs = (parsed["fix_timestamp_ms"] as? NSNumber) ?? (parsed["location_timestamp_ms"] as? NSNumber) {
                let lat = (parsed["latitude"] as? NSNumber)?.doubleValue ?? 0.0
                let lon = (parsed["longitude"] as? NSNumber)?.doubleValue ?? 0.0
                let acc = (parsed["horizontal_accuracy_m"] as? NSNumber)?.doubleValue ?? 5.0
                let candidateFix = CLLocation(
                    coordinate: CLLocationCoordinate2D(latitude: lat, longitude: lon),
                    altitude: 0.0,
                    horizontalAccuracy: acc,
                    verticalAccuracy: 5.0,
                    timestamp: Date(timeIntervalSince1970: fixMs.doubleValue / 1000.0)
                )
                do {
                    _ = try validateGnssLocationFreshness(candidateFix, now: evalNow)
                } catch {
                    return buildPeripheralResultJson(
                        ok: false,
                        interface: "local_gnss",
                        latencyUs: elapsedUs(since: startNs),
                        error: error.localizedDescription
                    )
                }
            }
            #if os(iOS) && !targetEnvironment(simulator)
            let (authStatus, liveFix): (CLAuthorizationStatus, CLLocation?) = onMainSync {
                let mgr = CLLocationManager()
                return (mgr.authorizationStatus, mgr.location)
            }
            if authStatus == .authorizedWhenInUse || authStatus == .authorizedAlways {
                return buildVerifiedGnssFixResultJson(
                    from: liveFix,
                    now: evalNow,
                    latencyUs: elapsedUs(since: startNs)
                )
            }
            #endif
            #endif
            return buildPeripheralResultJson(
                ok: false,
                interface: "local_gnss",
                latencyUs: elapsedUs(since: startNs),
                error: "Command 'read_local_gnss' requires active CoreLocation foreground authorization on physical hardware"
            )

        default:
            return buildPeripheralResultJson(
                ok: false,
                interface: "system_telemetry",
                latencyUs: elapsedUs(since: startNs),
                error: "Unsupported PeripheralCommand '\(cmd)'"
            )
        }
    }

    /// Evaluates `commandJson` against Rust's zero-trust `sw_mobile_peripherals_authorize_command`
    /// FIRST, and ONLY dispatches to native Apple hardware APIs when `ok == true && allowed == true`.
    public static func executeAuthorizedCommand(
        client: SelfwareSubstrateClient,
        appId: String,
        commandJson: String,
        nowMs: UInt64 = currentEpochMs(),
        isForeground: Bool = true,
        usbVid: Int32 = -1
    ) -> String {
        let startNs = DispatchTime.now().uptimeNanoseconds
        let gateJson: String
        do {
            gateJson = try client.authorizePeripheralCommand(
                appId: appId,
                commandJson: commandJson,
                nowMs: nowMs,
                isForeground: isForeground,
                usbVid: usbVid
            )
        } catch {
            return buildPeripheralResultJson(
                ok: false,
                interface: "system_telemetry",
                latencyUs: elapsedUs(since: startNs),
                error: "policy_gate_ffi_error: \(error.localizedDescription)"
            )
        }

        guard let gateData = gateJson.data(using: .utf8),
              let gateObj = try? JSONSerialization.jsonObject(with: gateData) as? [String: Any]
        else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "system_telemetry",
                latencyUs: elapsedUs(since: startNs),
                error: "policy_gate_invalid_json"
            )
        }

        let gateOk = (gateObj["ok"] as? Bool) ?? false
        let allowed = (gateObj["allowed"] as? Bool) ?? false
        let iface = (gateObj["interface"] as? String) ?? "system_telemetry"

        guard gateOk && allowed else {
            let reason = (gateObj["reason"] as? String)
                ?? (gateObj["error"] as? String)
                ?? "policy_denied"
            return buildPeripheralResultJson(
                ok: false,
                interface: iface,
                payload: ["allowed": false, "reason": reason],
                latencyUs: elapsedUs(since: startNs),
                error: reason
            )
        }

        return dispatchCommandJson(commandJson)
    }

    // MARK: - Internal Platform Probing & Encoding Helpers

    private struct CameraProbeSummary {
        let cameraCount: Int
        let hasBackCamera: Bool
        let hasFrontCamera: Bool
        let hasTorch: Bool
        let permission: String
    }

    private static func probeMicrophonePermission() -> String {
        #if os(iOS) && canImport(AVFoundation)
        if #available(iOS 17.0, *) {
            switch AVAudioApplication.shared.recordPermission {
            case .granted: return "granted"
            case .denied: return "denied"
            case .undetermined: return "not_determined"
            @unknown default: return "not_determined"
            }
        } else {
            switch AVAudioSession.sharedInstance().recordPermission {
            case .granted: return "granted"
            case .denied: return "denied"
            case .undetermined: return "not_determined"
            @unknown default: return "not_determined"
            }
        }
        #elseif canImport(AVFoundation)
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return "granted"
        case .denied: return "denied"
        case .restricted: return "restricted"
        case .notDetermined: return "not_determined"
        @unknown default: return "not_determined"
        }
        #else
        return "not_applicable"
        #endif
    }

    private static func probeHasMicrophoneHardware(isSimulator: Bool) -> Bool {
        #if os(iOS)
        return !isSimulator
        #elseif canImport(AVFoundation)
        let session = AVCaptureDevice.DiscoverySession(
            deviceTypes: [.microphone],
            mediaType: .audio,
            position: .unspecified
        )
        return !session.devices.isEmpty
        #else
        return false
        #endif
    }

    private static func probeHapticsCapability(isSimulator: Bool) -> (Bool, String) {
        #if os(iOS) && canImport(CoreHaptics)
        let supportsCoreHaptics = CHHapticEngine.capabilitiesForHardware().supportsHaptics
        if isSimulator {
            return (false, "simulator_no_taptic_engine,core_haptics=\(supportsCoreHaptics)")
        }
        if !supportsCoreHaptics {
            return (false, "device_no_taptic_engine,core_haptics=false")
        }
        return (true, "core_haptics=true")
        #else
        return (false, "macos_no_mobile_taptic_engine")
        #endif
    }

    private static func probeCameras() -> CameraProbeSummary {
        #if canImport(AVFoundation)
        let permission: String
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: permission = "granted"
        case .denied: permission = "denied"
        case .restricted: permission = "restricted"
        case .notDetermined: permission = "not_determined"
        @unknown default: permission = "not_determined"
        }

        #if os(iOS)
        let deviceTypes: [AVCaptureDevice.DeviceType] = [
            .builtInWideAngleCamera,
            .builtInUltraWideCamera,
            .builtInTelephotoCamera,
        ]
        #else
        let deviceTypes: [AVCaptureDevice.DeviceType] = [
            .builtInWideAngleCamera,
            .external,
        ]
        #endif

        let devices = AVCaptureDevice.DiscoverySession(
            deviceTypes: deviceTypes,
            mediaType: .video,
            position: .unspecified
        ).devices

        var hasBack = false
        var hasFront = false
        var hasTorch = false
        for device in devices {
            if device.position == .back { hasBack = true }
            if device.position == .front { hasFront = true }
            if device.hasTorch { hasTorch = true }
        }

        return CameraProbeSummary(
            cameraCount: min(devices.count, 255),
            hasBackCamera: hasBack,
            hasFrontCamera: hasFront,
            hasTorch: hasTorch,
            permission: permission
        )
        #else
        return CameraProbeSummary(
            cameraCount: 0,
            hasBackCamera: false,
            hasFrontCamera: false,
            hasTorch: false,
            permission: "not_applicable"
        )
        #endif
    }

    private static func probeMotionAndEnvironment(
        isSimulator: Bool
    ) -> (hasImu: Bool, hasBarometer: Bool, sensorNames: [String], imuDetail: String, envDetail: String) {
        #if os(iOS) && canImport(CoreMotion)
        if isSimulator {
            return (false, false, [], "simulator_no_hardware_imu", "simulator_no_barometer")
        }
        let motion = CMMotionManager()
        let hasAccel = motion.isAccelerometerAvailable
        let hasGyro = motion.isGyroAvailable
        let hasMag = motion.isMagnetometerAvailable
        let hasBaro = CMAltimeter.isRelativeAltitudeAvailable()
        var names: [String] = []
        if hasAccel { names.append("accelerometer") }
        if hasGyro { names.append("gyroscope") }
        if hasMag { names.append("magnetometer") }
        if hasBaro { names.append("barometer") }
        let hasImu = hasAccel || hasGyro || hasMag
        return (
            hasImu,
            hasBaro,
            names,
            "accel=\(hasAccel),gyro=\(hasGyro),mag=\(hasMag)",
            "barometer=\(hasBaro)"
        )
        #else
        return (false, false, [], "macos_no_mobile_imu", "macos_no_barometer")
        #endif
    }

    private static func probeBleStatus(isSimulator: Bool) -> (state: String, permission: String, availability: String) {
        #if os(iOS)
        if isSimulator {
            return ("unsupported", "not_determined", "hardware_absent")
        }
        #endif
        #if canImport(CoreBluetooth)
        let auth = CBManager.authorization
        switch auth {
        case .allowedAlways:
            return ("unknown", "granted", "available")
        case .denied:
            return ("unauthorized", "denied", "permission_required")
        case .restricted:
            return ("unauthorized", "restricted", "permission_required")
        case .notDetermined:
            return ("unknown", "not_determined", "permission_required")
        @unknown default:
            return ("unknown", "not_determined", "permission_required")
        }
        #else
        return ("unsupported", "not_applicable", "hardware_absent")
        #endif
    }

    private static func probeNfcStatus(isSimulator: Bool) -> (state: String, availability: String) {
        #if os(iOS) && canImport(CoreNFC)
        if isSimulator {
            return ("unsupported", "hardware_absent")
        }
        if NFCNDEFReaderSession.readingAvailable {
            return ("on", "available")
        }
        return ("unsupported", "hardware_absent")
        #else
        return ("unsupported", "hardware_absent")
        #endif
    }

    private static func probeBiometricStatus() -> (enrolled: Bool, detail: String) {
        #if canImport(LocalAuthentication)
        let context = LAContext()
        var authError: NSError?
        let canEval = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &authError)
        let biometryLabel: String
        switch context.biometryType {
        case .faceID: biometryLabel = "face_id"
        case .touchID: biometryLabel = "touch_id"
        case .opticID: biometryLabel = "optic_id"
        case .none: biometryLabel = "none"
        @unknown default: biometryLabel = "unknown"
        }
        return (canEval, "biometry=\(biometryLabel),enrolled=\(canEval)")
        #else
        return (false, "biometry=unavailable,enrolled=false")
        #endif
    }

    private static func probeGnssStatus(isSimulator: Bool) -> (availability: String, permission: String, detail: String) {
        #if os(iOS) && canImport(CoreLocation)
        let status = onMainSync {
            CLLocationManager().authorizationStatus
        }
        let permission: String
        switch status {
        case .authorizedAlways, .authorizedWhenInUse:
            permission = "granted"
        case .denied:
            permission = "denied"
        case .restricted:
            permission = "restricted"
        case .notDetermined:
            permission = "not_determined"
        @unknown default:
            permission = "not_determined"
        }
        if isSimulator {
            return ("hardware_absent", permission, "simulator_no_physical_gnss")
        }
        let availability = resolveAvailability(hardwarePresent: true, permission: permission)
        return (availability, permission, "apple_gnss_receiver")
        #else
        return ("hardware_absent", "not_applicable", "macos_no_satellite_gnss")
        #endif
    }

    private static func probeBatterySnapshot() -> (percent: Int, state: String) {
        #if os(iOS) && canImport(UIKit)
        return onMainSync {
            let device = UIDevice.current
            let prev = device.isBatteryMonitoringEnabled
            if !prev {
                device.isBatteryMonitoringEnabled = true
            }
            let level = device.batteryLevel
            let pct = level >= 0.0 ? min(max(Int((level * 100.0).rounded()), 0), 100) : -1
            let state: String
            switch device.batteryState {
            case .unplugged: state = "unplugged"
            case .charging: state = "charging"
            case .full: state = "full"
            case .unknown: state = "unknown"
            @unknown default: state = "unknown"
            }
            return (pct, state)
        }
        #else
        return (-1, "unknown")
        #endif
    }

    /// Queries local filesystem capacity in MiB, preferring Apple's purgeable-aware
    /// `.volumeAvailableCapacityForImportantUsageKey` with fallback to `.volumeAvailableCapacityKey`.
    public static func probeLocalStorageCapacityMb() -> (availableMb: UInt64, totalMb: UInt64) {
        let homeURL = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        do {
            let values = try homeURL.resourceValues(forKeys: [
                .volumeAvailableCapacityForImportantUsageKey,
                .volumeAvailableCapacityKey,
                .volumeTotalCapacityKey,
            ])
            let importantBytes = values.volumeAvailableCapacityForImportantUsage ?? 0
            let fallbackBytes = Int64(values.volumeAvailableCapacity ?? 0)
            let availBytes = max(Int64(0), importantBytes > 0 ? importantBytes : fallbackBytes)
            let totalBytes = max(Int64(0), Int64(values.volumeTotalCapacity ?? 0))
            return (UInt64(availBytes) / (1024 * 1024), UInt64(totalBytes) / (1024 * 1024))
        } catch {
            return (0, 0)
        }
    }

    private static func probeLocalDiskCapacityMb() -> (availableMb: UInt64, totalMb: UInt64) {
        probeLocalStorageCapacityMb()
    }

    private static func toggleCameraTorchJson(enabled: Bool, startNs: UInt64) -> String {
        #if os(iOS) && canImport(AVFoundation)
        guard let device = AVCaptureDevice.default(for: .video), device.hasTorch else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "camera_optical",
                latencyUs: elapsedUs(since: startNs),
                error: "No camera with LED torch hardware available on this device"
            )
        }
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            if enabled {
                try device.setTorchModeOn(level: AVCaptureDevice.maxAvailableTorchLevel)
            } else {
                device.torchMode = .off
            }
            return buildPeripheralResultJson(
                ok: true,
                interface: "camera_optical",
                payload: ["torch_enabled": enabled, "device_id": device.uniqueID],
                latencyUs: elapsedUs(since: startNs)
            )
        } catch {
            return buildPeripheralResultJson(
                ok: false,
                interface: "camera_optical",
                latencyUs: elapsedUs(since: startNs),
                error: "Torch toggle failed: \(error.localizedDescription)"
            )
        }
        #else
        return buildPeripheralResultJson(
            ok: false,
            interface: "camera_optical",
            latencyUs: elapsedUs(since: startNs),
            error: "LED torch hardware is unavailable on macOS host"
        )
        #endif
    }

    private static func readImuSnapshotJson(
        includeBarometer: Bool,
        includeMagnetometer: Bool,
        startNs: UInt64
    ) -> String {
        #if os(iOS) && canImport(CoreMotion) && !targetEnvironment(simulator)
        let motion = CMMotionManager()
        guard motion.isAccelerometerAvailable || motion.isGyroAvailable else {
            return buildPeripheralResultJson(
                ok: false,
                interface: "imu_motion",
                latencyUs: elapsedUs(since: startNs),
                error: "No CoreMotion IMU hardware sensors available"
            )
        }
        var payload: [String: Any] = [
            "include_barometer": includeBarometer,
            "include_magnetometer": includeMagnetometer,
        ]
        if let accel = motion.accelerometerData {
            payload["accelerometer_g"] = [
                "x": sanitizeDouble(accel.acceleration.x),
                "y": sanitizeDouble(accel.acceleration.y),
                "z": sanitizeDouble(accel.acceleration.z),
            ]
        }
        if let gyro = motion.gyroData {
            payload["gyroscope_rads"] = [
                "x": sanitizeDouble(gyro.rotationRate.x),
                "y": sanitizeDouble(gyro.rotationRate.y),
                "z": sanitizeDouble(gyro.rotationRate.z),
            ]
        }
        return buildPeripheralResultJson(
            ok: true,
            interface: "imu_motion",
            payload: payload,
            latencyUs: elapsedUs(since: startNs)
        )
        #else
        return buildPeripheralResultJson(
            ok: false,
            interface: "imu_motion",
            payload: [
                "include_barometer": includeBarometer,
                "include_magnetometer": includeMagnetometer,
            ],
            latencyUs: elapsedUs(since: startNs),
            error: "No physical CoreMotion IMU hardware present on simulator or macOS host"
        )
        #endif
    }

    /// Returns normalized thermal state label (`"nominal"`, `"fair"`, `"serious"`, `"critical"`, or `"unmeasured"`).
    public static func currentThermalStateLabel() -> String {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: return "nominal"
        case .fair: return "fair"
        case .serious: return "serious"
        case .critical: return "critical"
        @unknown default: return "unmeasured"
        }
    }

    private static func resolveAvailability(hardwarePresent: Bool, permission: String) -> String {
        guard hardwarePresent else { return "hardware_absent" }
        if permission == "granted" || permission == "not_applicable" {
            return "available"
        }
        return "permission_required"
    }

    private static func makeInterfaceStatus(
        interface: String,
        availability: String,
        permission: String,
        detail: String? = nil
    ) -> [String: Any] {
        var obj: [String: Any] = [
            "interface": interface,
            "availability": availability,
            "permission": permission,
        ]
        if let detail, !detail.isEmpty {
            obj["detail"] = detail
        }
        return obj
    }

    /// Constructs a Rust-compatible `PeripheralResult` JSON envelope.
    public static func buildPeripheralResultJson(
        ok: Bool,
        interface: String,
        payload: [String: Any] = [:],
        latencyUs: UInt64 = 0,
        error: String? = nil,
        airgapVerified: Bool = false
    ) -> String {
        var root: [String: Any] = [
            "ok": ok,
            "interface": interface,
            "payload": payload,
            "latency_us": latencyUs,
            "airgap_verified": airgapVerified,
        ]
        if let error, !error.isEmpty {
            root["error"] = error
        }
        return encodeJsonString(root)
    }

    private static func encodeJsonString(_ object: [String: Any]) -> String {
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]),
              let text = String(data: data, encoding: .utf8)
        else {
            return "{\"airgap_verified\":false,\"error\":\"json_serialization_failed\",\"interface\":\"system_telemetry\",\"latency_us\":0,\"ok\":false,\"payload\":{}}"
        }
        return text
    }

    public static func currentEpochMs() -> UInt64 {
        let secs = Date().timeIntervalSince1970
        return secs > 0 ? UInt64(secs * 1000.0) : 0
    }

    private static func elapsedUs(since startNs: UInt64) -> UInt64 {
        let nowNs = DispatchTime.now().uptimeNanoseconds
        return nowNs >= startNs ? (nowNs - startNs) / 1_000 : 0
    }

    private static func isAsciiHexByte(_ byte: UInt8) -> Bool {
        (byte >= UInt8(ascii: "0") && byte <= UInt8(ascii: "9"))
            || (byte >= UInt8(ascii: "a") && byte <= UInt8(ascii: "f"))
            || (byte >= UInt8(ascii: "A") && byte <= UInt8(ascii: "F"))
    }

    private static func sanitizeDouble(_ value: Double) -> Double {
        value.isFinite ? value : 0.0
    }

    #if os(iOS) && canImport(UIKit)
    private static func onMainSync<T: Sendable>(_ work: @MainActor @Sendable () -> T) -> T {
        if Thread.isMainThread {
            return MainActor.assumeIsolated(work)
        }
        return DispatchQueue.main.sync {
            MainActor.assumeIsolated(work)
        }
    }
    #endif
}
