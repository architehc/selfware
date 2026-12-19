import AVFoundation
import CoreLocation
import Foundation
import LocalAuthentication
import Network
import SelfwareCoreBridge
#if canImport(UIKit) && !os(macOS)
import UIKit
#endif

/// Honest availability status for an on-device hardware/OS condition sensor.
public enum DeviceConditionAvailability: String, Codable, Sendable, Equatable {
    case verified
    case available
    case unavailable
    case permissionRequired
    case denied
    case simulated

    public var badgeLabel: String {
        switch self {
        case .verified: return "VERIFIED"
        case .available: return "CONNECTED"
        case .unavailable: return "UNAVAILABLE"
        case .permissionRequired: return "PERMISSION NEEDED"
        case .denied: return "DENIED"
        case .simulated: return "SIMULATED"
        }
    }
}

public struct BiometricConditionSnapshot: Sendable, Equatable {
    public let biometryTypeLabel: String
    public let availability: DeviceConditionAvailability
    public let lastOutcome: String
    public let detail: String

    public init(
        biometryTypeLabel: String,
        availability: DeviceConditionAvailability,
        lastOutcome: String,
        detail: String
    ) {
        self.biometryTypeLabel = biometryTypeLabel
        self.availability = availability
        self.lastOutcome = lastOutcome
        self.detail = detail
    }
}

public struct CameraConditionSnapshot: Sendable, Equatable {
    public let deviceCount: Int
    public let hasFrontCamera: Bool
    public let hasBackCamera: Bool
    public let authorizationLabel: String
    public let availability: DeviceConditionAvailability
    public let detail: String

    public init(
        deviceCount: Int,
        hasFrontCamera: Bool,
        hasBackCamera: Bool,
        authorizationLabel: String,
        availability: DeviceConditionAvailability,
        detail: String
    ) {
        self.deviceCount = deviceCount
        self.hasFrontCamera = hasFrontCamera
        self.hasBackCamera = hasBackCamera
        self.authorizationLabel = authorizationLabel
        self.availability = availability
        self.detail = detail
    }
}

public struct LocationConditionSnapshot: Sendable, Equatable {
    public let authorizationLabel: String
    public let latitude: Double?
    public let longitude: Double?
    public let horizontalAccuracyMeters: Double?
    public let capturedAtIso: String?
    public let availability: DeviceConditionAvailability
    public let detail: String

    public init(
        authorizationLabel: String,
        latitude: Double?,
        longitude: Double?,
        horizontalAccuracyMeters: Double?,
        capturedAtIso: String?,
        availability: DeviceConditionAvailability,
        detail: String
    ) {
        self.authorizationLabel = authorizationLabel
        self.latitude = latitude
        self.longitude = longitude
        self.horizontalAccuracyMeters = horizontalAccuracyMeters
        self.capturedAtIso = capturedAtIso
        self.availability = availability
        self.detail = detail
    }

    public var formattedCoordinates: String {
        guard let lat = latitude, let lon = longitude else {
            return "Not sampled"
        }
        return String(format: "%.4f, %.4f", lat, lon)
    }
}

public struct BatteryThermalConditionSnapshot: Sendable, Equatable {
    public let batteryPercent: Int?
    public let batteryStateLabel: String
    public let thermalLevel: MobileThermalLevel
    public let availability: DeviceConditionAvailability
    public let isThermalMeasured: Bool

    public init(
        batteryPercent: Int?,
        batteryStateLabel: String,
        thermalLevel: MobileThermalLevel,
        availability: DeviceConditionAvailability,
        isThermalMeasured: Bool = true
    ) {
        self.batteryPercent = batteryPercent
        self.batteryStateLabel = batteryStateLabel
        self.thermalLevel = thermalLevel
        self.availability = availability
        self.isThermalMeasured = isThermalMeasured
    }

    public var formattedSummary: String {
        let batt = batteryPercent.map { "\($0)% (\(batteryStateLabel))" } ?? batteryStateLabel
        let thermalText = isThermalMeasured ? thermalLevel.label : "Unmeasured"
        return "\(batt) · Thermal: \(thermalText)"
    }
}

public struct NetworkConditionSnapshot: Sendable, Equatable {
    public let statusLabel: String
    public let interfaceLabel: String
    public let radioProfile: String
    public let isExpensive: Bool
    public let isConstrained: Bool
    public let availability: DeviceConditionAvailability

    public init(
        statusLabel: String,
        interfaceLabel: String,
        radioProfile: String,
        isExpensive: Bool,
        isConstrained: Bool,
        availability: DeviceConditionAvailability
    ) {
        self.statusLabel = statusLabel
        self.interfaceLabel = interfaceLabel
        self.radioProfile = radioProfile
        self.isExpensive = isExpensive
        self.isConstrained = isConstrained
        self.availability = availability
    }

    public var formattedSummary: String {
        var parts = [radioProfile, statusLabel]
        if isExpensive { parts.append("Expensive") }
        if isConstrained { parts.append("Constrained") }
        return parts.joined(separator: " · ")
    }
}

public struct DeviceConditionSnapshot: Sendable, Equatable {
    public let biometrics: BiometricConditionSnapshot
    public let camera: CameraConditionSnapshot
    public let location: LocationConditionSnapshot
    public let batteryThermal: BatteryThermalConditionSnapshot
    public let network: NetworkConditionSnapshot
    /// Per-UID OS TX byte count if exposed by the host platform.
    /// Darwin/iOS provides no public per-UID kernel TX counter, so this remains `nil` rather than fabricating `0`.
    public let uidTxBytes: Int64?

    public init(
        biometrics: BiometricConditionSnapshot,
        camera: CameraConditionSnapshot,
        location: LocationConditionSnapshot,
        batteryThermal: BatteryThermalConditionSnapshot,
        network: NetworkConditionSnapshot,
        uidTxBytes: Int64? = nil
    ) {
        self.biometrics = biometrics
        self.camera = camera
        self.location = location
        self.batteryThermal = batteryThermal
        self.network = network
        self.uidTxBytes = uidTxBytes
    }

    public static let initial = DeviceConditionSnapshot(
        biometrics: BiometricConditionSnapshot(
            biometryTypeLabel: "Checking",
            availability: .unavailable,
            lastOutcome: "Not challenged",
            detail: "Passive probe"
        ),
        camera: CameraConditionSnapshot(
            deviceCount: 0,
            hasFrontCamera: false,
            hasBackCamera: false,
            authorizationLabel: "NotDetermined",
            availability: .permissionRequired,
            detail: "Passive probe"
        ),
        location: LocationConditionSnapshot(
            authorizationLabel: "NotDetermined",
            latitude: nil,
            longitude: nil,
            horizontalAccuracyMeters: nil,
            capturedAtIso: nil,
            availability: .permissionRequired,
            detail: "Strictly on-device"
        ),
        batteryThermal: BatteryThermalConditionSnapshot(
            batteryPercent: nil,
            batteryStateLabel: "Unknown",
            thermalLevel: .nominal,
            availability: .unavailable,
            isThermalMeasured: false
        ),
        network: NetworkConditionSnapshot(
            statusLabel: "Monitoring",
            interfaceLabel: "Unknown",
            radioProfile: "Unknown",
            isExpensive: false,
            isConstrained: false,
            availability: .unavailable
        ),
        uidTxBytes: nil
    )
}

/// Deterministic launch-argument overrides for Simulator / XCUITest / BrowserStack App Automate runs.
public struct DeviceConditionOverrides: Sendable, Equatable {
    public let uiTestSeed: Bool
    public let thermal: MobileThermalLevel?
    public let networkProfile: String?
    public let biometricMode: String?
    public let locationCoords: (lat: Double, lon: Double)?
    public let batteryPercent: Int?

    public static func == (lhs: DeviceConditionOverrides, rhs: DeviceConditionOverrides) -> Bool {
        lhs.uiTestSeed == rhs.uiTestSeed
            && lhs.thermal == rhs.thermal
            && lhs.networkProfile == rhs.networkProfile
            && lhs.biometricMode == rhs.biometricMode
            && lhs.locationCoords?.lat == rhs.locationCoords?.lat
            && lhs.locationCoords?.lon == rhs.locationCoords?.lon
            && lhs.batteryPercent == rhs.batteryPercent
    }

    public static func parse(arguments: [String] = ProcessInfo.processInfo.arguments) -> DeviceConditionOverrides {
        var uiTestSeed = false
        var thermal: MobileThermalLevel?
        var networkProfile: String?
        var biometricMode: String?
        var locationCoords: (Double, Double)?
        var batteryPercent: Int?

        func value(after index: Int) -> String? {
            let next = index + 1
            guard next < arguments.count else { return nil }
            let candidate = arguments[next].trimmingCharacters(in: .whitespacesAndNewlines)
            guard !candidate.isEmpty, !candidate.hasPrefix("-SELFWARE_") else { return nil }
            return candidate
        }

        for idx in arguments.indices {
            switch arguments[idx] {
            case "-SELFWARE_UI_TEST_SEED":
                uiTestSeed = true
            case "-SELFWARE_SIMULATE_THERMAL":
                if let val = value(after: idx)?.lowercased() {
                    switch val {
                    case "nominal": thermal = .nominal
                    case "fair": thermal = .fair
                    case "serious": thermal = .serious
                    case "critical": thermal = .critical
                    default: break
                    }
                }
            case "-SELFWARE_SIMULATE_NETWORK":
                if let val = value(after: idx) {
                    if val.lowercased() == "reset" {
                        networkProfile = nil
                    } else {
                        networkProfile = val
                    }
                }
            case "-SELFWARE_SIMULATE_BIOMETRIC":
                if let val = value(after: idx)?.lowercased() {
                    biometricMode = val
                }
            case "-SELFWARE_SIMULATE_LOCATION":
                if let val = value(after: idx) {
                    let parts = val.split(separator: ",", omittingEmptySubsequences: false)
                        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                    if parts.count == 2,
                       let lat = Double(parts[0]),
                       let lon = Double(parts[1]),
                       lat.isFinite,
                       lon.isFinite,
                       (-90.0...90.0).contains(lat),
                       (-180.0...180.0).contains(lon) {
                        locationCoords = (lat, lon)
                    }
                }
            case "-SELFWARE_SIMULATE_BATTERY":
                if let val = value(after: idx), let pct = Int(val) {
                    batteryPercent = min(max(pct, 0), 100)
                }
            default:
                break
            }
        }

        return DeviceConditionOverrides(
            uiTestSeed: uiTestSeed,
            thermal: thermal,
            networkProfile: networkProfile,
            biometricMode: biometricMode,
            locationCoords: locationCoords,
            batteryPercent: batteryPercent
        )
    }
}

private struct RawNetworkUpdate: Sendable {
    let statusLabel: String
    let interfaceLabel: String
    let radioProfile: String
    let isExpensive: Bool
    let isConstrained: Bool
    let availability: DeviceConditionAvailability
}

private final class LocationDelegateProxy: NSObject, CLLocationManagerDelegate, @unchecked Sendable {
    var onAuthChange: (@Sendable (CLAuthorizationStatus) -> Void)?
    var onLocation: (@Sendable (Double, Double, Double, Date) -> Void)?
    var onError: (@Sendable (String) -> Void)?

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        onAuthChange?(manager.authorizationStatus)
    }

    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard let latest = locations.last else { return }
        // P1 #8: Enforce valid coordinates, non-negative horizontalAccuracy, and actual CLLocation.timestamp age (0 <= age <= 30s).
        guard (try? ApplePeripheralBridge.validateGnssLocationFreshness(latest)) != nil else {
            return
        }
        onLocation?(
            latest.coordinate.latitude,
            latest.coordinate.longitude,
            latest.horizontalAccuracy,
            latest.timestamp
        )
    }

    func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        onError?(error.localizedDescription)
    }
}

private final class PassiveNetworkBox: @unchecked Sendable {
    let monitor = NWPathMonitor()
    let queue = DispatchQueue(label: "design.selfware.substrate.network-monitor", qos: .utility)

    func start(onUpdate: @escaping @Sendable (RawNetworkUpdate) -> Void) {
        monitor.pathUpdateHandler = { path in
            let (statusLabel, availability) = DeviceConditionMonitor.classifyNetworkPathStatus(path.status)

            let interfaceLabel: String
            let radioProfile: String
            if path.status == .unsatisfied {
                interfaceLabel = "None"
                radioProfile = "Offline"
            } else if path.usesInterfaceType(.wifi) {
                interfaceLabel = "Wi-Fi"
                radioProfile = "Wi-Fi"
            } else if path.usesInterfaceType(.cellular) {
                interfaceLabel = "Cellular"
                radioProfile = path.isConstrained ? "Cellular (Constrained)" : "Cellular"
            } else if path.usesInterfaceType(.wiredEthernet) {
                interfaceLabel = "Ethernet"
                radioProfile = "Wired"
            } else if path.usesInterfaceType(.loopback) {
                interfaceLabel = "Loopback"
                radioProfile = "Loopback"
            } else {
                interfaceLabel = "Other"
                radioProfile = "Other"
            }

            onUpdate(
                RawNetworkUpdate(
                    statusLabel: statusLabel,
                    interfaceLabel: interfaceLabel,
                    radioProfile: radioProfile,
                    isExpensive: path.isExpensive,
                    isConstrained: path.isConstrained,
                    availability: availability
                )
            )
        }
        monitor.start(queue: queue)
    }

    func cancel() {
        monitor.cancel()
    }
}

/// Passive, zero-egress on-device hardware & OS condition monitor covering Biometrics, Camera,
/// GPS/Location, Battery/Thermal, and Network Path. Never triggers unsolicited OS permission popups on `init()`.
@MainActor
public final class DeviceConditionMonitor: ObservableObject {
    @Published public private(set) var snapshot: DeviceConditionSnapshot = .initial
    public let overrides: DeviceConditionOverrides

    private let locationManager: CLLocationManager?
    private let locationProxy: LocationDelegateProxy
    private let networkBox: PassiveNetworkBox
    private var latestRawNetwork: RawNetworkUpdate?
    private var lastBiometricOutcome: String?
    private var hasVerifiedHardwareBiometrics: Bool = false
    private var lastLocationSample: (lat: Double, lon: Double, accuracy: Double, iso: String)?
    private var lastLocationError: String?

    public init(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        enableHardwareMonitors: Bool = true
    ) {
        self.overrides = DeviceConditionOverrides.parse(arguments: arguments)
        self.locationProxy = LocationDelegateProxy()
        self.networkBox = PassiveNetworkBox()
        self.locationManager = enableHardwareMonitors ? CLLocationManager() : nil

        if let manager = self.locationManager {
            locationProxy.onAuthChange = { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.refresh()
                }
            }
            locationProxy.onLocation = { [weak self] lat, lon, acc, ts in
                let iso = ISO8601DateFormatter().string(from: ts)
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.lastLocationError = nil
                    self.lastLocationSample = (lat, lon, acc, iso)
                    self.refresh()
                }
            }
            locationProxy.onError = { [weak self] message in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.lastLocationError = message
                    self.refresh()
                }
            }
            manager.delegate = locationProxy
            manager.desiredAccuracy = kCLLocationAccuracyHundredMeters
        }

        if enableHardwareMonitors {
            #if canImport(UIKit) && !os(macOS)
            UIDevice.current.isBatteryMonitoringEnabled = true
            NotificationCenter.default.addObserver(
                forName: UIDevice.batteryLevelDidChangeNotification,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.refresh()
                }
            }
            NotificationCenter.default.addObserver(
                forName: UIDevice.batteryStateDidChangeNotification,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.refresh()
                }
            }
            #endif

            networkBox.start { [weak self] raw in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.latestRawNetwork = raw
                    self.refresh()
                }
            }
        }

        refresh()
    }

    deinit {
        networkBox.cancel()
    }

    public func refresh() {
        snapshot = DeviceConditionSnapshot(
            biometrics: probeBiometrics(),
            camera: probeCamera(),
            location: probeLocation(),
            batteryThermal: probeBatteryThermal(),
            network: probeNetwork(),
            uidTxBytes: nil
        )
    }

    // MARK: - Fail-Closed Condition Helpers

    nonisolated public static func classifyNetworkPathStatus(
        _ status: NWPath.Status,
        routeValidated: Bool = false
    ) -> (statusLabel: String, availability: DeviceConditionAvailability) {
        switch status {
        case .satisfied:
            return ("Satisfied", routeValidated ? .verified : .available)
        case .unsatisfied:
            return ("Unsatisfied", .unavailable)
        case .requiresConnection:
            return ("Requires Connection", .unavailable)
        @unknown default:
            return ("Unknown", .unavailable)
        }
    }

    nonisolated public static func resolveLocationStatus(
        _ status: CLAuthorizationStatus,
        hasSample: Bool
    ) -> (authLabel: String, availability: DeviceConditionAvailability) {
        switch status {
        case .authorizedAlways:
            return ("AuthorizedAlways", hasSample ? .verified : .unavailable)
        #if os(iOS)
        case .authorizedWhenInUse:
            return ("AuthorizedWhenInUse", hasSample ? .verified : .unavailable)
        #endif
        case .notDetermined:
            return ("NotDetermined", .permissionRequired)
        case .denied:
            return ("Denied", .denied)
        case .restricted:
            return ("Restricted", .denied)
        @unknown default:
            return ("Unknown", .unavailable)
        }
    }

    nonisolated public static func resolveBatteryThermalAvailability(
        batteryPercent: Int?,
        hasThermalOverride: Bool,
        hasBatteryOverride: Bool
    ) -> DeviceConditionAvailability {
        if hasBatteryOverride || hasThermalOverride {
            return .simulated
        }
        return batteryPercent != nil ? .verified : .unavailable
    }

    nonisolated public static func resolveBiometricCondition(
        biometryType: LABiometryType,
        canEvaluate: Bool,
        biometricAuthenticated: Bool,
        isSimulator: Bool,
        lastOutcome: String? = nil,
        errorDescription: String? = nil
    ) -> BiometricConditionSnapshot {
        if isSimulator {
            let simOutcome = lastOutcome ?? (canEvaluate ? "Simulated Enrolled" : "Simulated Unavailable")
            let simDetail = canEvaluate
                ? "iOS Simulator virtual biometry (no Secure Enclave hardware verification)"
                : (errorDescription ?? "iOS Simulator biometry not enrolled")
            return BiometricConditionSnapshot(
                biometryTypeLabel: "Simulated Biometrics",
                availability: .simulated,
                lastOutcome: simOutcome,
                detail: simDetail
            )
        }

        let hardwareName: String
        switch biometryType {
        case .faceID: hardwareName = "Face ID"
        case .touchID: hardwareName = "Touch ID"
        case .opticID: hardwareName = "Optic ID"
        case .none: hardwareName = "None"
        @unknown default: hardwareName = "Unknown"
        }

        let isEnrolled = canEvaluate && biometryType != .none
        guard isEnrolled else {
            return BiometricConditionSnapshot(
                biometryTypeLabel: hardwareName,
                availability: .unavailable,
                lastOutcome: lastOutcome ?? "Unavailable",
                detail: errorDescription ?? "Biometric hardware not enrolled"
            )
        }

        if biometricAuthenticated {
            return BiometricConditionSnapshot(
                biometryTypeLabel: hardwareName,
                availability: .verified,
                lastOutcome: lastOutcome ?? "Verified",
                detail: "\(hardwareName) verified via completed Secure Enclave evaluation"
            )
        }

        return BiometricConditionSnapshot(
            biometryTypeLabel: "\(hardwareName) Enrolled",
            availability: .available,
            lastOutcome: lastOutcome ?? "Ready",
            detail: "\(hardwareName) enrolled on-device (awaiting evaluatePolicy verification)"
        )
    }

    nonisolated private static var isSimulatorEnvironment: Bool {
        #if targetEnvironment(simulator)
        return true
        #else
        return false
        #endif
    }

    /// Explicitly evaluates biometric authentication when tapped by the user or driven by UI tests.
    public func authenticateBiometrics(reason: String = "Verify local vault identity on-device") {
        if let mode = overrides.biometricMode {
            hasVerifiedHardwareBiometrics = false
            switch mode {
            case "matched", "pass", "available":
                lastBiometricOutcome = "Simulated Matched"
            case "failed", "fail":
                lastBiometricOutcome = "Simulated Failed"
            case "unavailable":
                lastBiometricOutcome = "Simulated Unavailable"
            default:
                lastBiometricOutcome = "Unknown/Unsupported (\(mode))"
            }
            refresh()
            return
        }

        let isSimulatorRuntime = Self.isSimulatorEnvironment
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &authError) else {
            hasVerifiedHardwareBiometrics = false
            if isSimulatorRuntime {
                lastBiometricOutcome = "Simulated Unavailable"
            } else {
                lastBiometricOutcome = "Unavailable: \(authError?.localizedDescription ?? "Not enrolled")"
            }
            refresh()
            return
        }

        context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason) { [weak self] success, error in
            let outcome: String
            if success {
                if isSimulatorRuntime {
                    outcome = "Simulated Matched"
                } else {
                    outcome = "Verified"
                }
            } else {
                outcome = "Failed: \(error?.localizedDescription ?? "Cancelled")"
            }
            Task { @MainActor [weak self] in
                self?.hasVerifiedHardwareBiometrics = success && !isSimulatorRuntime
                self?.lastBiometricOutcome = outcome
                self?.refresh()
            }
        }
    }

    /// Explicitly requests camera authorization when tapped by the user.
    public func requestCameraProbe() {
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        if status == .notDetermined {
            AVCaptureDevice.requestAccess(for: .video) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.refresh()
                }
            }
        } else {
            refresh()
        }
    }

    /// Explicitly requests a single on-device location fix when tapped by the user (zero network egress).
    public func requestSingleLocation() {
        if let coords = overrides.locationCoords {
            lastLocationSample = (coords.lat, coords.lon, 5.0, ISO8601DateFormatter().string(from: Date()))
            lastLocationError = nil
            refresh()
            return
        }
        guard let manager = locationManager else { return }
        let status = manager.authorizationStatus
        switch status {
        case .notDetermined:
            manager.requestWhenInUseAuthorization()
        case .denied, .restricted:
            lastLocationError = "Location permission denied"
            refresh()
        default:
            manager.requestLocation()
        }
    }

    // MARK: - Passive Condition Probes

    private func probeBiometrics() -> BiometricConditionSnapshot {
        if let mode = overrides.biometricMode {
            switch mode {
            case "matched", "pass":
                return BiometricConditionSnapshot(
                    biometryTypeLabel: "Simulated (\(mode))",
                    availability: .simulated,
                    lastOutcome: lastBiometricOutcome ?? "Simulated Matched",
                    detail: "Launch-arg override (-SELFWARE_SIMULATE_BIOMETRIC \(mode))"
                )
            case "available":
                return BiometricConditionSnapshot(
                    biometryTypeLabel: "Simulated (\(mode))",
                    availability: .simulated,
                    lastOutcome: lastBiometricOutcome ?? "Ready (Simulated)",
                    detail: "Launch-arg override (-SELFWARE_SIMULATE_BIOMETRIC available)"
                )
            case "failed", "fail":
                return BiometricConditionSnapshot(
                    biometryTypeLabel: "Simulated (\(mode))",
                    availability: .simulated,
                    lastOutcome: lastBiometricOutcome ?? "Simulated Failed",
                    detail: "Launch-arg override (-SELFWARE_SIMULATE_BIOMETRIC \(mode))"
                )
            case "unavailable":
                return BiometricConditionSnapshot(
                    biometryTypeLabel: "None",
                    availability: .simulated,
                    lastOutcome: lastBiometricOutcome ?? "Simulated Unavailable",
                    detail: "Launch-arg override (-SELFWARE_SIMULATE_BIOMETRIC unavailable)"
                )
            default:
                return BiometricConditionSnapshot(
                    biometryTypeLabel: "None",
                    availability: .unavailable,
                    lastOutcome: lastBiometricOutcome ?? "Unknown/Unsupported (\(mode))",
                    detail: "Unsupported override (-SELFWARE_SIMULATE_BIOMETRIC \(mode))"
                )
            }
        }

        #if targetEnvironment(simulator)
        let simContext = LAContext()
        var simErr: NSError?
        let simCanEval = simContext.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &simErr)
        return Self.resolveBiometricCondition(
            biometryType: simContext.biometryType,
            canEvaluate: simCanEval,
            biometricAuthenticated: false,
            isSimulator: true,
            lastOutcome: lastBiometricOutcome,
            errorDescription: simErr?.localizedDescription
        )
        #else
        let context = LAContext()
        var err: NSError?
        let canEval = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err)
        if !canEval || context.biometryType == .none {
            hasVerifiedHardwareBiometrics = false
        }
        return Self.resolveBiometricCondition(
            biometryType: context.biometryType,
            canEvaluate: canEval,
            biometricAuthenticated: hasVerifiedHardwareBiometrics,
            isSimulator: false,
            lastOutcome: lastBiometricOutcome,
            errorDescription: err?.localizedDescription
        )
        #endif
    }

    private func probeCamera() -> CameraConditionSnapshot {
        #if os(iOS)
        let deviceTypes: [AVCaptureDevice.DeviceType] = [
            .builtInWideAngleCamera,
            .builtInUltraWideCamera,
            .builtInTelephotoCamera,
        ]
        #else
        let deviceTypes: [AVCaptureDevice.DeviceType] = [
            .builtInWideAngleCamera,
        ]
        #endif
        let session = AVCaptureDevice.DiscoverySession(
            deviceTypes: deviceTypes,
            mediaType: .video,
            position: .unspecified
        )
        let devices = session.devices
        let hasFront = devices.contains(where: { $0.position == .front })
        let hasBack = devices.contains(where: { $0.position == .back })

        let authStatus = AVCaptureDevice.authorizationStatus(for: .video)
        let authLabel: String
        let availability: DeviceConditionAvailability
        switch authStatus {
        case .authorized:
            authLabel = "Authorized"
            availability = devices.isEmpty ? .unavailable : .verified
        case .notDetermined:
            authLabel = "NotDetermined"
            availability = .permissionRequired
        case .denied:
            authLabel = "Denied"
            availability = .denied
        case .restricted:
            authLabel = "Restricted"
            availability = .denied
        @unknown default:
            authLabel = "Unknown"
            availability = .unavailable
        }

        let detail = devices.isEmpty
            ? "No physical camera devices discovered (\(authLabel))"
            : "\(devices.count) camera(s) · Front: \(hasFront ? "Yes" : "No") · Back: \(hasBack ? "Yes" : "No")"

        return CameraConditionSnapshot(
            deviceCount: devices.count,
            hasFrontCamera: hasFront,
            hasBackCamera: hasBack,
            authorizationLabel: authLabel,
            availability: availability,
            detail: detail
        )
    }

    private func probeLocation() -> LocationConditionSnapshot {
        if let coords = overrides.locationCoords {
            return LocationConditionSnapshot(
                authorizationLabel: "SimulatedWhenInUse",
                latitude: coords.lat,
                longitude: coords.lon,
                horizontalAccuracyMeters: 5.0,
                capturedAtIso: lastLocationSample?.iso ?? ISO8601DateFormatter().string(from: Date()),
                availability: .simulated,
                detail: "Strictly on-device (-SELFWARE_SIMULATE_LOCATION)"
            )
        }

        let status = locationManager?.authorizationStatus ?? .notDetermined
        let (authLabel, availability) = Self.resolveLocationStatus(status, hasSample: lastLocationSample != nil)

        let detail = lastLocationError
            ?? (lastLocationSample != nil ? "On-device GPS fix retained in memory only" : "Passive GPS status (\(authLabel))")

        return LocationConditionSnapshot(
            authorizationLabel: authLabel,
            latitude: lastLocationSample?.lat,
            longitude: lastLocationSample?.lon,
            horizontalAccuracyMeters: lastLocationSample?.accuracy,
            capturedAtIso: lastLocationSample?.iso,
            availability: availability,
            detail: detail
        )
    }

    private func probeBatteryThermal() -> BatteryThermalConditionSnapshot {
        let thermal = overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        let hasThermalOverride = overrides.thermal != nil

        if let simBattery = overrides.batteryPercent {
            return BatteryThermalConditionSnapshot(
                batteryPercent: simBattery,
                batteryStateLabel: "Simulated",
                thermalLevel: thermal,
                availability: Self.resolveBatteryThermalAvailability(
                    batteryPercent: simBattery,
                    hasThermalOverride: hasThermalOverride,
                    hasBatteryOverride: true
                )
            )
        }

        #if canImport(UIKit) && !os(macOS)
        let level = UIDevice.current.batteryLevel
        let stateLabel: String
        switch UIDevice.current.batteryState {
        case .charging: stateLabel = "Charging"
        case .full: stateLabel = "Full"
        case .unplugged: stateLabel = "Unplugged"
        case .unknown: stateLabel = "Unknown"
        @unknown default: stateLabel = "Unknown"
        }

        if level >= 0.0 && level <= 1.0 {
            let pct = Int((level * 100.0).rounded())
            return BatteryThermalConditionSnapshot(
                batteryPercent: pct,
                batteryStateLabel: stateLabel,
                thermalLevel: thermal,
                availability: Self.resolveBatteryThermalAvailability(
                    batteryPercent: pct,
                    hasThermalOverride: hasThermalOverride,
                    hasBatteryOverride: false
                )
            )
        }
        return BatteryThermalConditionSnapshot(
            batteryPercent: nil,
            batteryStateLabel: "Unknown (Simulator)",
            thermalLevel: thermal,
            availability: Self.resolveBatteryThermalAvailability(
                batteryPercent: nil,
                hasThermalOverride: hasThermalOverride,
                hasBatteryOverride: false
            )
        )
        #else
        return BatteryThermalConditionSnapshot(
            batteryPercent: nil,
            batteryStateLabel: "Host Power (macOS)",
            thermalLevel: thermal,
            availability: Self.resolveBatteryThermalAvailability(
                batteryPercent: nil,
                hasThermalOverride: hasThermalOverride,
                hasBatteryOverride: false
            )
        )
        #endif
    }

    private func probeNetwork() -> NetworkConditionSnapshot {
        if let sim = overrides.networkProfile {
            switch sim.lowercased() {
            case "reset":
                break
            case "offline", "no-network":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Offline",
                    interfaceLabel: "None",
                    radioProfile: "Offline",
                    isExpensive: false,
                    isConstrained: false,
                    availability: .simulated
                )
            case "wifi", "wi-fi":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Satisfied",
                    interfaceLabel: "Wi-Fi",
                    radioProfile: "Wi-Fi",
                    isExpensive: false,
                    isConstrained: false,
                    availability: .simulated
                )
            case "2g", "2g-gprs-lossy":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Throttled",
                    interfaceLabel: "Cellular",
                    radioProfile: "2G",
                    isExpensive: true,
                    isConstrained: true,
                    availability: .simulated
                )
            case "3g", "3g-umts-good":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Throttled",
                    interfaceLabel: "Cellular",
                    radioProfile: "3G",
                    isExpensive: true,
                    isConstrained: true,
                    availability: .simulated
                )
            case "4g", "4g-lte-advanced-good":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Throttled",
                    interfaceLabel: "Cellular",
                    radioProfile: "4G",
                    isExpensive: true,
                    isConstrained: false,
                    availability: .simulated
                )
            case "5g":
                return NetworkConditionSnapshot(
                    statusLabel: "Simulated Throttled",
                    interfaceLabel: "Cellular",
                    radioProfile: "5G",
                    isExpensive: true,
                    isConstrained: false,
                    availability: .simulated
                )
            default:
                return NetworkConditionSnapshot(
                    statusLabel: "Unknown/Unsupported (\(sim))",
                    interfaceLabel: "Unknown",
                    radioProfile: "Unknown/Unsupported (\(sim))",
                    isExpensive: false,
                    isConstrained: false,
                    availability: .unavailable
                )
            }
        }

        if let raw = latestRawNetwork {
            return NetworkConditionSnapshot(
                statusLabel: raw.statusLabel,
                interfaceLabel: raw.interfaceLabel,
                radioProfile: raw.radioProfile,
                isExpensive: raw.isExpensive,
                isConstrained: raw.isConstrained,
                availability: raw.availability
            )
        }

        return NetworkConditionSnapshot(
            statusLabel: "Passive Monitoring",
            interfaceLabel: "Unknown",
            radioProfile: "Inspecting",
            isExpensive: false,
            isConstrained: false,
            availability: .unavailable
        )
    }
}
