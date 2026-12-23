import CryptoKit
import Darwin
import Foundation
#if canImport(UIKit) && !os(macOS)
import UIKit
#endif
#if canImport(CoreMotion) && !os(macOS)
import CoreMotion
#endif
#if canImport(AVFoundation)
import AVFoundation
#endif

#if os(iOS) && canImport(BackgroundTasks)
import BackgroundTasks
#endif

// MARK: - 0. Canonical SADG v1 Background Scheduler Tokens (1:1 Android Kotlin Parity)

/// Canonical constants for the Sovereign Native Background Scheduler bridging permanent
/// `SADG v1` automations (`crates/selfware-mobile/src/automation_graph.rs`, Lean 4 Model #10
/// `ADG1`–`ADG5`) onto Apple `BGTaskScheduler` (iOS 16+ / macOS 13+ testable) and Android
/// `WorkManager` / `JobScheduler`.
public enum SovereignBackgroundSchedulerTokens {
    public static let schemaVersion: Int = 1
    public static let policySpecVersion: String = "sadg_bg_scheduler_v1"

    /// Exact Apple `Info.plist` `BGTaskSchedulerPermittedIdentifiers`.
    public static let iosHeartbeatRefreshIdentifier: String = "design.selfware.substrate.heartbeat.refresh"
    public static let iosVaultMaintenanceIdentifier: String = "design.selfware.substrate.vault.maintenance"
    public static let iosPermittedIdentifiers: [String] = [
        iosHeartbeatRefreshIdentifier,
        iosVaultMaintenanceIdentifier,
    ]

    /// Exact Android `WorkManager` unique periodic work names (1:1 parity).
    public static let androidHeartbeatRefreshWorkName: String = "design.selfware.substrate.work.heartbeat.refresh"
    public static let androidVaultMaintenanceWorkName: String = "design.selfware.substrate.work.vault.maintenance"
    public static let androidUniqueWorkNames: [String] = [
        androidHeartbeatRefreshWorkName,
        androidVaultMaintenanceWorkName,
    ]

    /// Hard privacy & offline lock: `requiresNetworkConnectivity` is ALWAYS `false`
    /// (`NetworkType.NOT_REQUIRED` on Android — strictly `0 B` cloud egress, works in Airplane Mode).
    public static let requiresNetworkConnectivity: Bool = false
    public static let androidRequiredNetworkType: String = "NOT_REQUIRED"
    public static let maxCloudEgressBytes: Int = 0
    public static let maxBiometricEgressBytes: Int = 0

    /// Automatic thermal & low-battery deferral thresholds (defer non-critical jobs with zero data loss).
    public static let lowBatteryDeferralPct: Int = 20
    public static let lowBatteryDownshiftPct: Int = 15
    public static let thermalDeferralLevel: Int = 3
    public static let thermalDownshiftLevel: Int = 2

    /// Lean 4 Model #10 (`ADG1`) structural bounds & OS periodic scheduling floors.
    public static let minCooldownSeconds: Int = 60
    public static let maxGraphHopDepth: Int = 8
    public static let androidMinPeriodicIntervalMinutes: Int = 15
    public static let androidMinPeriodicFlexMinutes: Int = 5
    public static let deferredLowBatteryRetryDelaySeconds: Int = 1800
    public static let deferredThermalRetryDelaySeconds: Int = 900

    /// Non-breaking zero-byte token (`U+00A0`) so compact layouts never split `0` and `B`.
    public static let zeroBytesCloudNbsp: String = "0\u{00A0}B Cloud"

    /// Honest presentation label whenever no verified OS `BGTaskScheduler` registration receipt exists (`IO-3` / `#12`).
    public static let manualForegroundOnlyLabel: String =
        "Manual / Foreground Only (OS background scheduler not registered)"
}

/// Verified OS-level background scheduler registration & wake receipt (`IO-3` / `#12`, `AGENTS.md` Rule 3).
/// UI and view-models MUST NOT display `"Armed"` or `"Executed"` unless `isOsRegistered == true`!
public struct SovereignOsSchedulerRegistrationReceipt: Equatable, Hashable, Codable, Sendable {
    public let isOsBackedDriver: Bool
    public let registeredIdentifiers: [String]
    public let submittedTaskIdentifiers: [String]
    public let lastOsWakeExecutionReceiptId: String?

    public init(
        isOsBackedDriver: Bool,
        registeredIdentifiers: [String] = [],
        submittedTaskIdentifiers: [String] = [],
        lastOsWakeExecutionReceiptId: String? = nil
    ) {
        self.isOsBackedDriver = isOsBackedDriver
        self.registeredIdentifiers = registeredIdentifiers
        self.submittedTaskIdentifiers = submittedTaskIdentifiers
        self.lastOsWakeExecutionReceiptId = lastOsWakeExecutionReceiptId
    }

    public var isOsRegistered: Bool {
        isOsBackedDriver && !registeredIdentifiers.isEmpty
    }

    public var hasSubmittedOsJob: Bool {
        isOsRegistered && !submittedTaskIdentifiers.isEmpty
    }

    public var hasExecutedOsWake: Bool {
        isOsRegistered && (lastOsWakeExecutionReceiptId?.isEmpty == false)
    }

    public var honestStatusLabel: String {
        guard isOsRegistered else {
            return SovereignBackgroundSchedulerTokens.manualForegroundOnlyLabel
        }
        if let receiptId = lastOsWakeExecutionReceiptId, !receiptId.isEmpty {
            return "OS BGTaskScheduler Executed (receipt \(receiptId))"
        }
        if hasSubmittedOsJob {
            return "OS BGTaskScheduler Armed (\(submittedTaskIdentifiers.count) job(s))"
        }
        return SovereignBackgroundSchedulerTokens.manualForegroundOnlyLabel
    }

    public static let unregisteredManualOnly = SovereignOsSchedulerRegistrationReceipt(
        isOsBackedDriver: false,
        registeredIdentifiers: [],
        submittedTaskIdentifiers: [],
        lastOsWakeExecutionReceiptId: nil
    )
}

// MARK: - 1. Cross-Platform Enums (Bit-Exact Wire Parity with Kotlin)

/// OS background task lane mapped to Apple `BGTaskScheduler` and Android `WorkManager`.
public enum SovereignBackgroundTaskKind: String, CaseIterable, Codable, Hashable, Sendable {
    case heartbeatRefresh = "heartbeat_refresh"
    case vaultMaintenance = "vault_maintenance"

    /// Exact Apple `BGTaskSchedulerPermittedIdentifiers` entry.
    public var iosTaskIdentifier: String {
        switch self {
        case .heartbeatRefresh:
            return SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier
        case .vaultMaintenance:
            return SovereignBackgroundSchedulerTokens.iosVaultMaintenanceIdentifier
        }
    }

    /// Exact Apple `BGTaskRequest` subclass label.
    public var iosRequestType: String {
        switch self {
        case .heartbeatRefresh:
            return "BGAppRefreshTaskRequest"
        case .vaultMaintenance:
            return "BGProcessingTaskRequest"
        }
    }

    /// Exact Android `WorkManager` unique work name.
    public var androidUniqueWorkName: String {
        switch self {
        case .heartbeatRefresh:
            return SovereignBackgroundSchedulerTokens.androidHeartbeatRefreshWorkName
        case .vaultMaintenance:
            return SovereignBackgroundSchedulerTokens.androidVaultMaintenanceWorkName
        }
    }

    /// Canonical WorkManager work tag.
    public var androidWorkTag: String {
        switch self {
        case .heartbeatRefresh:
            return "sadg_v1_heartbeat_refresh"
        case .vaultMaintenance:
            return "sadg_v1_vault_maintenance"
        }
    }
}

/// Canonical trigger source recorded in `RUN_LEDGER.jsonl`.
public enum SovereignBackgroundTriggerKind: String, CaseIterable, Codable, Hashable, Sendable {
    case timeCron = "time_cron"
    case sensorEvent = "sensor_event"
    case dataChange = "data_change"
    case heartbeatPulse = "heartbeat_pulse"
    case vaultMaintenance = "vault_maintenance"
}

/// Autonomy ceiling including `L3_BURNABLE` isolation for burnable health/HR/legal flows (`ADG5`).
public enum SovereignBackgroundAutonomyTier: String, CaseIterable, Codable, Hashable, Sendable {
    case l0Observe = "L0_observe"
    case l1Draft = "L1_draft"
    case l2LocalSafeAct = "L2_local_safe_act"
    case l3BiometricSign = "L3_biometric_sign"
    case l3Burnable = "L3_burnable"

    /// `true` for `L3_biometric_sign` and `L3_burnable` — strictly forbidden from unattended background wake.
    public var isBackgroundForbidden: Bool {
        switch self {
        case .l0Observe, .l1Draft, .l2LocalSafeAct:
            return false
        case .l3BiometricSign, .l3Burnable:
            return true
        }
    }
}

/// Strict 4-bit KV-cache policy matching Lean 4 Model #10 (`ADG2` / `DH2`).
public enum SovereignBackgroundKvPolicy: String, CaseIterable, Codable, Hashable, Sendable {
    case noneDeterministic = "none_deterministic"
    case gsqQ4_0 = "gsq_q4_0"
    case rotatedQ4_0 = "rotated_q4_0"
    case turboQuantK3V2 = "turboquant_k3v2"
    case q8_0 = "q8_0"
    case f16 = "f16"
    case f32 = "f32"

    public var isAllowed4Bit: Bool {
        switch self {
        case .noneDeterministic, .gsqQ4_0, .rotatedQ4_0, .turboQuantK3V2:
            return true
        case .q8_0, .f16, .f32:
            return false
        }
    }
}

/// Cross-platform OS network constraint model mirroring Android `WorkManager` `NetworkType`.
/// Only `.notRequired` (`NOT_REQUIRED`) is allowed; any network-requiring constraint fails closed.
public enum SovereignNetworkType: String, CaseIterable, Codable, Hashable, Sendable {
    case notRequired = "NOT_REQUIRED"
    case connected = "CONNECTED"
    case unmetered = "UNMETERED"
}

/// Deterministic decision recorded for every scheduler evaluation and `RUN_LEDGER.jsonl` entry.
public enum SovereignScheduleDecision: String, CaseIterable, Codable, Hashable, Sendable {
    case executed = "executed"
    case deferredLowBattery = "deferred_low_battery"
    case deferredThermal = "deferred_thermal"
    case blockedBurnableL3 = "blocked_burnable_l3"
    case blockedCycleOrTaint = "blocked_cycle_or_taint"
    case blockedKillSwitch = "blocked_kill_switch"
    case blockedMissingRequirement = "blocked_missing_requirement"

    public var isExecuted: Bool { self == .executed }
    public var isDeferred: Bool { self == .deferredLowBattery || self == .deferredThermal }
    public var isBlocked: Bool { !isExecuted && !isDeferred }
}

/// Typed fail-closed errors returned by the background scheduler and run ledger.
public enum SovereignBackgroundSchedulerError: Error, Equatable, CustomStringConvertible, Sendable {
    case networkConnectivityForbidden(identifier: String)
    case nonZeroEgressViolation(location: String, cloudBytes: Int, biometricBytes: Int)
    case nonMonotonicLedgerSequence(expected: Int, actual: Int)
    case invalidDuration(durationMs: Int)
    case unpermittedTaskIdentifier(identifier: String)
    case osSubmissionFailed(identifier: String, reason: String)

    public var description: String {
        switch self {
        case let .networkConnectivityForbidden(identifier):
            return "Offline airlock violation on '\(identifier)': requiresNetworkConnectivity MUST be false (NetworkType.NOT_REQUIRED)."
        case let .nonZeroEgressViolation(location, cloudBytes, biometricBytes):
            return "ADG3 zero-egress violation at '\(location)': cloud=\(cloudBytes) B, biometric=\(biometricBytes) B (must be 0 B)."
        case let .nonMonotonicLedgerSequence(expected, actual):
            return "ADG4 append-only ledger violation: expected seqNo \(expected), got \(actual)."
        case let .invalidDuration(durationMs):
            return "Invalid negative durationMs (\(durationMs)) for run ledger entry."
        case let .unpermittedTaskIdentifier(identifier):
            return "Task identifier '\(identifier)' is not in BGTaskSchedulerPermittedIdentifiers."
        case let .osSubmissionFailed(identifier, reason):
            return "OS background task submission failed for '\(identifier)': \(reason)"
        }
    }
}

// MARK: - 2. Blueprint Spec, Topology Validator, Device Snapshot & OS Task Request Models

/// Directed edge for standalone `ADG1`/`ADG3` Kahn cycle & BFS taint-fence verification.
public struct SovereignTopologyEdge: Equatable, Hashable, Sendable {
    public let src: String
    public let dst: String

    public init(src: String, dst: String) {
        self.src = src
        self.dst = dst
    }
}

/// Result of standalone Kahn topological cycle detection, hop-depth check, and BFS taint-fence check.
public struct SovereignTopologyValidationReport: Equatable, Hashable, Sendable {
    public let hasCycle: Bool
    public let maxHopDepth: Int
    public let hasUnfencedUntrustedPath: Bool
    public let topologicalOrder: [String]

    public var isValid: Bool {
        !hasCycle
            && maxHopDepth <= SovereignBackgroundSchedulerTokens.maxGraphHopDepth
            && !hasUnfencedUntrustedPath
    }
}

/// Platform-neutral permanent `SADG v1` blueprint schedule specification (1:1 Kotlin parity).
public struct SovereignBackgroundBlueprintSpec: Equatable, Hashable, Identifiable, Sendable, CustomStringConvertible {
    public let blueprintId: String
    public let title: String
    public let taskKind: SovereignBackgroundTaskKind
    public let triggerKind: SovereignBackgroundTriggerKind
    public let heartbeatTriggerKey: String
    public let autonomyTier: SovereignBackgroundAutonomyTier
    public let cooldownSec: Int
    public let repeatIntervalMinutes: Int
    public let maxRunsPerDay: Int
    public let quietHoursUtc: String?
    public let peakRamMb: Int
    public let fallbackRamMb: Int
    public let canFallback: Bool
    public let kvPolicy: SovereignBackgroundKvPolicy
    public let hopDepth: Int
    public let hasCycle: Bool
    public let hasUntrustedTrigger: Bool
    public let hasTaintFence: Bool
    public let hasPrivilegedSink: Bool
    public let isBurnableFlow: Bool
    public let requiresForegroundBiometric: Bool
    public let isCritical: Bool
    public let requiresBarometerSensor: Bool
    public let requiresCameraSensor: Bool
    public let requiresSecureEnclave: Bool
    public let requiresChargingPreference: Bool
    public let requestedNetworkType: SovereignNetworkType
    public let cloudEgressBytes: Int
    public let biometricEgressBytes: Int
    public let paused: Bool

    public var id: String { blueprintId }

    public init(
        blueprintId: String,
        title: String,
        taskKind: SovereignBackgroundTaskKind,
        triggerKind: SovereignBackgroundTriggerKind,
        heartbeatTriggerKey: String,
        autonomyTier: SovereignBackgroundAutonomyTier,
        cooldownSec: Int,
        repeatIntervalMinutes: Int,
        maxRunsPerDay: Int,
        quietHoursUtc: String? = nil,
        peakRamMb: Int,
        fallbackRamMb: Int,
        canFallback: Bool = true,
        kvPolicy: SovereignBackgroundKvPolicy = .gsqQ4_0,
        hopDepth: Int,
        hasCycle: Bool = false,
        hasUntrustedTrigger: Bool = false,
        hasTaintFence: Bool = false,
        hasPrivilegedSink: Bool = false,
        isBurnableFlow: Bool = false,
        requiresForegroundBiometric: Bool = false,
        isCritical: Bool = false,
        requiresBarometerSensor: Bool = false,
        requiresCameraSensor: Bool = false,
        requiresSecureEnclave: Bool = false,
        requiresChargingPreference: Bool = false,
        requestedNetworkType: SovereignNetworkType = .notRequired,
        cloudEgressBytes: Int = 0,
        biometricEgressBytes: Int = 0,
        paused: Bool = false
    ) {
        self.blueprintId = blueprintId
        self.title = title
        self.taskKind = taskKind
        self.triggerKind = triggerKind
        self.heartbeatTriggerKey = heartbeatTriggerKey
        self.autonomyTier = autonomyTier
        self.cooldownSec = cooldownSec
        self.repeatIntervalMinutes = repeatIntervalMinutes
        self.maxRunsPerDay = maxRunsPerDay
        self.quietHoursUtc = quietHoursUtc
        self.peakRamMb = peakRamMb
        self.fallbackRamMb = fallbackRamMb
        self.canFallback = canFallback
        self.kvPolicy = kvPolicy
        self.hopDepth = hopDepth
        self.hasCycle = hasCycle
        self.hasUntrustedTrigger = hasUntrustedTrigger
        self.hasTaintFence = hasTaintFence
        self.hasPrivilegedSink = hasPrivilegedSink
        self.isBurnableFlow = isBurnableFlow
        self.requiresForegroundBiometric = requiresForegroundBiometric
        self.isCritical = isCritical
        self.requiresBarometerSensor = requiresBarometerSensor
        self.requiresCameraSensor = requiresCameraSensor
        self.requiresSecureEnclave = requiresSecureEnclave
        self.requiresChargingPreference = requiresChargingPreference
        self.requestedNetworkType = requestedNetworkType
        self.cloudEgressBytes = cloudEgressBytes
        self.biometricEgressBytes = biometricEgressBytes
        self.paused = paused
    }

    /// Redacted `description`: never prints private vault records or biometric material.
    public var description: String {
        "SovereignBackgroundBlueprintSpec(id=\(blueprintId), task=\(taskKind.rawValue), autonomy=\(autonomyTier.rawValue), burnable=\(isBurnableFlow), fgBio=\(requiresForegroundBiometric), egress=\(cloudEgressBytes)B, [REDACTED_VAULT_DATA])"
    }
}

/// Live or simulated device battery, thermal, RAM, sensor, airplane-mode, and kill-switch snapshot.
public struct SovereignBackgroundDeviceSnapshot: Equatable, Hashable, Sendable {
    public let batteryPct: Int
    public let isCharging: Bool
    /// OS thermal severity (`0` Nominal, `1` Fair, `2` Warm/Serious, `3` Critical).
    public let thermalLevel: Int
    public let availRamMb: Int
    /// Airplane Mode status — MUST NOT block local offline automations (`0 B` network required).
    public let airplaneModeEnabled: Bool
    /// Global Kill-Switch (`ADG5`) — when `true`, unconditionally halts & cancels background dispatch.
    public let globalKillSwitch: Bool
    public let hasBarometerSensor: Bool
    public let hasCameraSensor: Bool
    public let hasSecureEnclave: Bool
    public let isLowPowerModeEnabled: Bool
    /// `true` strictly when `os_proc_available_memory()` returned measured iOS Jetsam dirty-RAM headroom (`AGENTS.md` Rule 3 & 4).
    public let ramHeadroomMeasured: Bool
    /// `true` strictly when `UIDevice.current.batteryLevel >= 0` returned a real OS battery percentage.
    public let batteryMeasured: Bool

    public init(
        batteryPct: Int = 82,
        isCharging: Bool = false,
        thermalLevel: Int = 0,
        availRamMb: Int = 4096,
        airplaneModeEnabled: Bool = false,
        globalKillSwitch: Bool = false,
        hasBarometerSensor: Bool = true,
        hasCameraSensor: Bool = true,
        hasSecureEnclave: Bool = true,
        isLowPowerModeEnabled: Bool = false,
        ramHeadroomMeasured: Bool = true,
        batteryMeasured: Bool = true
    ) {
        self.batteryPct = max(0, min(100, batteryPct))
        self.isCharging = isCharging
        self.thermalLevel = max(0, min(3, thermalLevel))
        self.availRamMb = max(0, availRamMb)
        self.airplaneModeEnabled = airplaneModeEnabled
        self.globalKillSwitch = globalKillSwitch
        self.hasBarometerSensor = hasBarometerSensor
        self.hasCameraSensor = hasCameraSensor
        self.hasSecureEnclave = hasSecureEnclave
        self.isLowPowerModeEnabled = isLowPowerModeEnabled
        self.ramHeadroomMeasured = ramHeadroomMeasured
        self.batteryMeasured = batteryMeasured
    }

    public static func nominalFlagship(airplaneMode: Bool = false) -> SovereignBackgroundDeviceSnapshot {
        SovereignBackgroundDeviceSnapshot(
            batteryPct: 82,
            isCharging: false,
            thermalLevel: 0,
            availRamMb: 4096,
            airplaneModeEnabled: airplaneMode,
            globalKillSwitch: false,
            hasBarometerSensor: true,
            hasCameraSensor: true,
            hasSecureEnclave: true
        )
    }

    public static func mapThermalState(_ state: ProcessInfo.ThermalState) -> Int {
        switch state {
        case .nominal: return 0
        case .fair: return 1
        case .serious: return 2
        case .critical: return 3
        @unknown default: return 3
        }
    }

    public static func currentHostThermalLevel() -> Int {
        mapThermalState(ProcessInfo.processInfo.thermalState)
    }

    /// Pure deterministic live-probe builder for unit verification of OS thermal, Low Power Mode,
    /// Jetsam vs physical-memory conservative fallback, and `< 0` unknown `UIDevice.batteryLevel` handling (`Imp-2`).
    public static func fromHostTelemetry(
        thermalState: ProcessInfo.ThermalState,
        isLowPowerModeEnabled: Bool,
        jetsamAvailableBytes: UInt64?,
        physicalMemoryBytes: UInt64,
        rawBatteryLevel: Float?,
        isCharging: Bool,
        hasBarometerSensor: Bool,
        hasCameraSensor: Bool,
        hasSecureEnclave: Bool,
        airplaneModeEnabled: Bool = false,
        globalKillSwitch: Bool = false
    ) -> SovereignBackgroundDeviceSnapshot {
        let thermal = mapThermalState(thermalState)

        let availRamMb: Int
        let ramMeasured: Bool
        if let jetsamBytes = jetsamAvailableBytes, jetsamBytes > 0 {
            availRamMb = Int(jetsamBytes / (1024 * 1024))
            ramMeasured = true
        } else {
            // Unmeasured host fallback (macOS / Simulator): conservative 1/8th physical RAM capped at 1024 MiB
            // (never fabricating flagship 4096 / 8192 MiB headroom!).
            let physMb = Int(physicalMemoryBytes / (1024 * 1024))
            availRamMb = max(384, min(1024, physMb / 8))
            ramMeasured = false
        }

        let resolvedBatteryPct: Int
        let batteryMeasured: Bool
        if let level = rawBatteryLevel, level >= 0.0, level <= 1.0 {
            resolvedBatteryPct = Int((level * 100.0).rounded())
            batteryMeasured = true
        } else {
            // Unknown (`< 0`) or unavailable battery level: treat conservatively rather than fabricating 82% / 92%!
            resolvedBatteryPct = (isLowPowerModeEnabled && !isCharging)
                ? SovereignBackgroundSchedulerTokens.lowBatteryDownshiftPct
                : SovereignBackgroundSchedulerTokens.lowBatteryDeferralPct
            batteryMeasured = false
        }

        return SovereignBackgroundDeviceSnapshot(
            batteryPct: resolvedBatteryPct,
            isCharging: isCharging,
            thermalLevel: thermal,
            availRamMb: availRamMb,
            airplaneModeEnabled: airplaneModeEnabled,
            globalKillSwitch: globalKillSwitch,
            hasBarometerSensor: hasBarometerSensor,
            hasCameraSensor: hasCameraSensor,
            hasSecureEnclave: hasSecureEnclave,
            isLowPowerModeEnabled: isLowPowerModeEnabled,
            ramHeadroomMeasured: ramMeasured,
            batteryMeasured: batteryMeasured
        )
    }

    /// Probes real host device telemetry (`ProcessInfo.thermalState`, `ProcessInfo.isLowPowerModeEnabled`,
    /// `os_proc_available_memory()` Jetsam headroom or conservative physical-RAM fallback, and `UIDevice`
    /// battery state/level) without ever fabricating static `nominalFlagship()` constants (`Imp-2`, `AGENTS.md` Rule 3 & 4).
    public static func probeLiveDevice() -> SovereignBackgroundDeviceSnapshot {
        let info = ProcessInfo.processInfo
        let thermalState = info.thermalState
        let lowPower: Bool = {
            if #available(macOS 12.0, iOS 11.0, *) {
                return info.isLowPowerModeEnabled
            }
            return false
        }()

        #if os(iOS) && !targetEnvironment(simulator)
        let rawJetsam = os_proc_available_memory()
        let jetsamBytes: UInt64? = rawJetsam > 0 ? UInt64(rawJetsam) : nil
        #else
        let jetsamBytes: UInt64? = nil
        #endif

        var rawBatteryLevel: Float? = nil
        var charging = false
        #if canImport(UIKit) && !os(macOS)
        if Thread.isMainThread {
            if !UIDevice.current.isBatteryMonitoringEnabled {
                UIDevice.current.isBatteryMonitoringEnabled = true
            }
            rawBatteryLevel = UIDevice.current.batteryLevel
            let st = UIDevice.current.batteryState
            charging = (st == .charging || st == .full)
        } else if UIDevice.current.isBatteryMonitoringEnabled {
            rawBatteryLevel = UIDevice.current.batteryLevel
            let st = UIDevice.current.batteryState
            charging = (st == .charging || st == .full)
        }
        #endif

        #if targetEnvironment(simulator)
        let sepAvailable = false
        #else
        let sepAvailable = SecureEnclave.isAvailable
        #endif

        #if canImport(CoreMotion) && !os(macOS) && !targetEnvironment(simulator)
        let baroAvailable = CMAltimeter.isRelativeAltitudeAvailable()
        #else
        let baroAvailable = false
        #endif

        #if targetEnvironment(simulator)
        let camAvailable = false
        #elseif canImport(AVFoundation)
        let camAvailable = !AVCaptureDevice.DiscoverySession(
            deviceTypes: [.builtInWideAngleCamera],
            mediaType: .video,
            position: .unspecified
        ).devices.isEmpty
        #else
        let camAvailable = false
        #endif

        return fromHostTelemetry(
            thermalState: thermalState,
            isLowPowerModeEnabled: lowPower,
            jetsamAvailableBytes: jetsamBytes,
            physicalMemoryBytes: info.physicalMemory,
            rawBatteryLevel: rawBatteryLevel,
            isCharging: charging,
            hasBarometerSensor: baroAvailable,
            hasCameraSensor: camAvailable,
            hasSecureEnclave: sepAvailable
        )
    }
}

/// Concrete OS task submission request emitted for Apple `BGTaskScheduler` and mirrored for Android `WorkManager`.
public struct SovereignOsTaskRequest: Equatable, Hashable, Sendable {
    public let taskKind: SovereignBackgroundTaskKind
    public let iosTaskIdentifier: String
    public let iosRequestType: String
    public let androidUniqueWorkName: String
    public let androidWorkTag: String
    public let androidNetworkType: SovereignNetworkType
    /// Hard offline lock: MUST always be `false`.
    public let requiresNetworkConnectivity: Bool
    public let requiresCharging: Bool
    public let requiresBatteryNotLow: Bool
    public let earliestBeginDelaySeconds: Int
    public let androidRepeatIntervalMinutes: Int
    public let androidFlexIntervalMinutes: Int
    public let blueprintIds: [String]
    public let policySha256: String

    public init(
        taskKind: SovereignBackgroundTaskKind,
        iosTaskIdentifier: String,
        iosRequestType: String,
        androidUniqueWorkName: String,
        androidWorkTag: String,
        androidNetworkType: SovereignNetworkType = .notRequired,
        requiresNetworkConnectivity: Bool = false,
        requiresCharging: Bool,
        requiresBatteryNotLow: Bool,
        earliestBeginDelaySeconds: Int,
        androidRepeatIntervalMinutes: Int,
        androidFlexIntervalMinutes: Int,
        blueprintIds: [String],
        policySha256: String
    ) {
        self.taskKind = taskKind
        self.iosTaskIdentifier = iosTaskIdentifier
        self.iosRequestType = iosRequestType
        self.androidUniqueWorkName = androidUniqueWorkName
        self.androidWorkTag = androidWorkTag
        self.androidNetworkType = androidNetworkType
        self.requiresNetworkConnectivity = requiresNetworkConnectivity
        self.requiresCharging = requiresCharging
        self.requiresBatteryNotLow = requiresBatteryNotLow
        self.earliestBeginDelaySeconds = earliestBeginDelaySeconds
        self.androidRepeatIntervalMinutes = androidRepeatIntervalMinutes
        self.androidFlexIntervalMinutes = androidFlexIntervalMinutes
        self.blueprintIds = blueprintIds
        self.policySha256 = policySha256
    }
}

/// Per-blueprint scheduling & execution policy evaluation result.
public struct SovereignScheduledTaskPlan: Equatable, Hashable, Sendable {
    public let blueprintId: String
    public let taskKind: SovereignBackgroundTaskKind
    public let iosTaskIdentifier: String
    public let iosRequestType: String
    public let androidUniqueWorkName: String
    public let androidNetworkType: SovereignNetworkType
    public let requiresNetworkConnectivity: Bool
    public let requiresCharging: Bool
    public let requiresBatteryNotLow: Bool
    public let earliestBeginDelaySeconds: Int
    public let androidRepeatIntervalMinutes: Int
    public let androidFlexIntervalMinutes: Int
    public let decision: SovereignScheduleDecision
    public let canScheduleOsTask: Bool
    public let shouldExecuteNow: Bool
    public let preservedPendingState: Bool
    public let downshiftedToFallback: Bool
    public let effectiveRamMb: Int
    public let cloudEgressBytes: Int
    public let biometricEgressBytes: Int
    public let reason: String
}

/// Batch schedule plan over a set of blueprints, including deduplicated OS requests & policy SHA-256.
public struct SovereignScheduleBatchPlan: Equatable, Hashable, Sendable {
    public let policySha256: String
    public let plans: [SovereignScheduledTaskPlan]
    public let osRequests: [SovereignOsTaskRequest]
    public let cancelledIdentifiers: [String]
}

// MARK: - 3. Deterministic Run Ledger (`RUN_LEDGER.jsonl`)

/// Append-only single-line JSONL execution receipt matching `automations/RUN_LEDGER.jsonl`.
public struct SovereignRunLedgerEntry: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public let seqNo: Int
    public let runId: String
    public let blueprintId: String
    public let triggerKind: SovereignBackgroundTriggerKind
    public let decision: SovereignScheduleDecision
    public let durationMs: Int
    public let cloudEgressBytes: Int
    public let biometricEgressBytes: Int
    public let timestampUnixMs: Int64
    public let policySha256: String
    public let downshiftedToFallback: Bool
    public let effectiveRamMb: Int
    public let reason: String

    public init(
        seqNo: Int,
        runId: String,
        blueprintId: String,
        triggerKind: SovereignBackgroundTriggerKind,
        decision: SovereignScheduleDecision,
        durationMs: Int,
        cloudEgressBytes: Int = 0,
        biometricEgressBytes: Int = 0,
        timestampUnixMs: Int64,
        policySha256: String,
        downshiftedToFallback: Bool,
        effectiveRamMb: Int,
        reason: String
    ) {
        self.seqNo = seqNo
        self.runId = runId
        self.blueprintId = blueprintId
        self.triggerKind = triggerKind
        self.decision = decision
        self.durationMs = durationMs
        self.cloudEgressBytes = cloudEgressBytes
        self.biometricEgressBytes = biometricEgressBytes
        self.timestampUnixMs = timestampUnixMs
        self.policySha256 = policySha256
        self.downshiftedToFallback = downshiftedToFallback
        self.effectiveRamMb = effectiveRamMb
        self.reason = reason
    }

    /// Deterministic single-line JSON encoding with identical field order across iOS & Android.
    public func toJsonLine() -> String {
        let escapedReason = Self.escapeJsonString(reason)
        let escapedRunId = Self.escapeJsonString(runId)
        let escapedBlueprintId = Self.escapeJsonString(blueprintId)
        let escapedPolicy = Self.escapeJsonString(policySha256)
        return "{\"seqNo\":\(seqNo),\"runId\":\"\(escapedRunId)\",\"blueprintId\":\"\(escapedBlueprintId)\",\"triggerKind\":\"\(triggerKind.rawValue)\",\"decision\":\"\(decision.rawValue)\",\"durationMs\":\(durationMs),\"cloudEgressBytes\":\(cloudEgressBytes),\"biometricEgressBytes\":\(biometricEgressBytes),\"timestampUnixMs\":\(timestampUnixMs),\"policySha256\":\"\(escapedPolicy)\",\"downshiftedToFallback\":\(downshiftedToFallback ? "true" : "false"),\"effectiveRamMb\":\(effectiveRamMb),\"reason\":\"\(escapedReason)\"}"
    }

    public static func deterministicRunId(seqNo: Int, blueprintId: String) -> String {
        let padded = String(format: "%06d", seqNo)
        return "run_\(padded)_\(blueprintId)"
    }

    public static func escapeJsonString(_ raw: String) -> String {
        var out = ""
        out.reserveCapacity(raw.count)
        for scalar in raw.unicodeScalars {
            switch scalar {
            case "\\": out += "\\\\"
            case "\"": out += "\\\""
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            default:
                if scalar.value < 0x20 {
                    out += String(format: "\\u%04x", scalar.value)
                } else {
                    out.unicodeScalars.append(scalar)
                }
            }
        }
        return out
    }

    public var description: String {
        "SovereignRunLedgerEntry(seq=\(seqNo), runId=\(runId), blueprint=\(blueprintId), decision=\(decision.rawValue), durationMs=\(durationMs), egress=\(cloudEgressBytes)B)"
    }
}

/// Strictly append-only, zero-egress-enforced `RUN_LEDGER.jsonl` store (`ADG4`).
public final class SovereignRunLedger: @unchecked Sendable {
    private let lock = NSLock()
    private var storedEntries: [SovereignRunLedgerEntry] = []

    public init() {}

    public var entries: [SovereignRunLedgerEntry] {
        lock.lock()
        defer { lock.unlock() }
        return storedEntries
    }

    public var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return storedEntries.count
    }

    public var nextSeqNo: Int {
        lock.lock()
        defer { lock.unlock() }
        return storedEntries.count + 1
    }

    /// Appends a verified zero-egress entry monotonically (`seqNo == count + 1`).
    @discardableResult
    public func append(_ entry: SovereignRunLedgerEntry) throws -> Int {
        lock.lock()
        defer { lock.unlock() }

        if entry.cloudEgressBytes != 0 || entry.biometricEgressBytes != 0 {
            throw SovereignBackgroundSchedulerError.nonZeroEgressViolation(
                location: "run_ledger:\(entry.runId)",
                cloudBytes: entry.cloudEgressBytes,
                biometricBytes: entry.biometricEgressBytes
            )
        }
        if entry.durationMs < 0 {
            throw SovereignBackgroundSchedulerError.invalidDuration(durationMs: entry.durationMs)
        }
        let expectedSeq = storedEntries.count + 1
        if entry.seqNo != expectedSeq {
            throw SovereignBackgroundSchedulerError.nonMonotonicLedgerSequence(
                expected: expectedSeq,
                actual: entry.seqNo
            )
        }
        storedEntries.append(entry)
        return storedEntries.count
    }

    /// Exports canonical `RUN_LEDGER.jsonl` text (newline-delimited JSON objects).
    public func exportJsonl() -> String {
        lock.lock()
        let snapshot = storedEntries
        lock.unlock()
        guard !snapshot.isEmpty else { return "" }
        return snapshot.map { $0.toJsonLine() }.joined(separator: "\n") + "\n"
    }

    /// Deterministic SHA-256 hex digest of the exported `RUN_LEDGER.jsonl` transcript.
    public func ledgerSha256Hex() -> String {
        SovereignBackgroundPolicyEngine.sha256Hex(exportJsonl())
    }

    /// Atomically writes `RUN_LEDGER.jsonl` to a confined local file URL (`0 B` cloud egress).
    public func writeJsonl(to fileURL: URL) throws {
        let content = exportJsonl()
        try Data(content.utf8).write(to: fileURL, options: [.atomic])
    }
}

// MARK: - 4. Canonical Policy Engine & Bit-Exact SHA-256 Schedule Hash (1:1 Kotlin Parity)

public enum SovereignBackgroundPolicyEngine {

    public static func sha256Hex(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    /// Resolves known UI wire aliases (e.g., `percolator_treasury_watch`) to the canonical
    /// Rust `crates/selfware-mobile/src/automation_graph.rs` `graph_id`.
    public static func canonicalBlueprintId(for rawId: String) -> String {
        switch rawId {
        case "percolator_treasury_watch":
            return "percolator_guarded_treasury_watch"
        default:
            return rawId
        }
    }

    /// Exact 4 canonical `SADG v1` starter blueprints mirroring `crates/selfware-mobile/src/automation_graph.rs`
    /// (`canonical_starter_blueprints()`) and Lean 4 Model #10 (`formal/AutomationDataflowGraphBounds.lean`).
    public static func canonicalStarterBlueprints() -> [SovereignBackgroundBlueprintSpec] {
        [
            blueprintReceiptOcrExpenseVault(),
            blueprintMigraineBarometerAlert(),
            blueprintMorningSovereignBriefing(),
            blueprintPercolatorGuardedTreasuryWatch(),
        ]
    }

    /// Starter Blueprint 1: `receipt_ocr_expense_vault` (`L2_local_safe_act`, Vault Maintenance).
    public static func blueprintReceiptOcrExpenseVault() -> SovereignBackgroundBlueprintSpec {
        SovereignBackgroundBlueprintSpec(
            blueprintId: "receipt_ocr_expense_vault",
            title: "Receipt OCR -> Verified Expense Vault",
            taskKind: .vaultMaintenance,
            triggerKind: .dataChange,
            heartbeatTriggerKey: "receipt_ocr_captured",
            autonomyTier: .l2LocalSafeAct,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 24,
            quietHoursUtc: nil,
            peakRamMb: 320,
            fallbackRamMb: 0,
            canFallback: true,
            kvPolicy: .gsqQ4_0,
            hopDepth: 5,
            hasCycle: false,
            hasUntrustedTrigger: true,
            hasTaintFence: true,
            hasPrivilegedSink: true,
            isBurnableFlow: false,
            requiresForegroundBiometric: false,
            isCritical: false,
            requiresBarometerSensor: false,
            requiresCameraSensor: true,
            requiresSecureEnclave: false,
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            paused: false
        )
    }

    /// Starter Blueprint 2: `migraine_barometer_alert` (`L1_draft`, Heartbeat Refresh).
    public static func blueprintMigraineBarometerAlert() -> SovereignBackgroundBlueprintSpec {
        SovereignBackgroundBlueprintSpec(
            blueprintId: "migraine_barometer_alert",
            title: "Migraine Barometer Drop -> Offline Alert & Log",
            taskKind: .heartbeatRefresh,
            triggerKind: .sensorEvent,
            heartbeatTriggerKey: "barometer_drop_4hpa",
            autonomyTier: .l1Draft,
            cooldownSec: 300,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 8,
            quietHoursUtc: "23:00-06:30",
            peakRamMb: 320,
            fallbackRamMb: 0,
            canFallback: true,
            kvPolicy: .gsqQ4_0,
            hopDepth: 3,
            hasCycle: false,
            hasUntrustedTrigger: false,
            hasTaintFence: false,
            hasPrivilegedSink: true,
            isBurnableFlow: false,
            requiresForegroundBiometric: false,
            isCritical: false,
            requiresBarometerSensor: true,
            requiresCameraSensor: false,
            requiresSecureEnclave: false,
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            paused: false
        )
    }

    /// Starter Blueprint 3: `morning_sovereign_briefing` (`L1_draft`, Daily 07:30 Heartbeat Refresh).
    public static func blueprintMorningSovereignBriefing() -> SovereignBackgroundBlueprintSpec {
        SovereignBackgroundBlueprintSpec(
            blueprintId: "morning_sovereign_briefing",
            title: "Morning Sovereign Briefing (07:30 L1)",
            taskKind: .heartbeatRefresh,
            triggerKind: .timeCron,
            heartbeatTriggerKey: "daily_cron_0730",
            autonomyTier: .l1Draft,
            cooldownSec: 3600,
            repeatIntervalMinutes: 60,
            maxRunsPerDay: 2,
            quietHoursUtc: "22:00-07:00",
            peakRamMb: 1450,
            fallbackRamMb: 320,
            canFallback: true,
            kvPolicy: .turboQuantK3V2,
            hopDepth: 3,
            hasCycle: false,
            hasUntrustedTrigger: false,
            hasTaintFence: false,
            hasPrivilegedSink: false,
            isBurnableFlow: false,
            requiresForegroundBiometric: false,
            isCritical: false,
            requiresBarometerSensor: false,
            requiresCameraSensor: false,
            requiresSecureEnclave: false,
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            paused: false
        )
    }

    /// Starter Blueprint 4: `percolator_guarded_treasury_watch` (`L3_biometric_sign` — NEVER runs in background).
    public static func blueprintPercolatorGuardedTreasuryWatch() -> SovereignBackgroundBlueprintSpec {
        SovereignBackgroundBlueprintSpec(
            blueprintId: "percolator_guarded_treasury_watch",
            title: "Percolator Guarded Treasury Watch (L3 Biometric)",
            taskKind: .heartbeatRefresh,
            triggerKind: .dataChange,
            heartbeatTriggerKey: "treasury_watch_data_change",
            autonomyTier: .l3BiometricSign,
            cooldownSec: 60,
            repeatIntervalMinutes: 15,
            maxRunsPerDay: 6,
            quietHoursUtc: nil,
            peakRamMb: 0,
            fallbackRamMb: 0,
            canFallback: true,
            kvPolicy: .noneDeterministic,
            hopDepth: 3,
            hasCycle: false,
            hasUntrustedTrigger: true,
            hasTaintFence: true,
            hasPrivilegedSink: true,
            isBurnableFlow: false,
            requiresForegroundBiometric: true,
            isCritical: false,
            requiresBarometerSensor: false,
            requiresCameraSensor: false,
            requiresSecureEnclave: true,
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            paused: false
        )
    }

    /// Canonical `L3_BURNABLE` specimen representing burnable health/HR/legal flows (`burnable_confidant`).
    /// Strictly blocked from unattended background scheduling or execution.
    public static func burnableHealthHrLegalSpecimen() -> SovereignBackgroundBlueprintSpec {
        SovereignBackgroundBlueprintSpec(
            blueprintId: "burnable_confidant_health_hr_legal",
            title: "Burnable Health / HR / Legal Confidant (L3_BURNABLE)",
            taskKind: .vaultMaintenance,
            triggerKind: .heartbeatPulse,
            heartbeatTriggerKey: "burnable_confidant_foreground_only",
            autonomyTier: .l3Burnable,
            cooldownSec: 300,
            repeatIntervalMinutes: 30,
            maxRunsPerDay: 4,
            quietHoursUtc: nil,
            peakRamMb: 320,
            fallbackRamMb: 0,
            canFallback: true,
            kvPolicy: .gsqQ4_0,
            hopDepth: 2,
            hasCycle: false,
            hasUntrustedTrigger: false,
            hasTaintFence: true,
            hasPrivilegedSink: false,
            isBurnableFlow: true,
            requiresForegroundBiometric: true,
            isCritical: false,
            requiresBarometerSensor: false,
            requiresCameraSensor: false,
            requiresSecureEnclave: true,
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            paused: false
        )
    }

    /// Standalone Kahn topological sort (`ADG1` cycle + depth `<= 8`) and BFS taint-fence closure (`ADG3`).
    public static func validateTopology(
        nodeIds: [String],
        edges: [SovereignTopologyEdge],
        untrustedTriggerIds: Set<String>,
        taintFenceIds: Set<String>,
        privilegedSinkIds: Set<String>
    ) -> SovereignTopologyValidationReport {
        let sortedNodes = Array(Set(nodeIds)).sorted()
        var adjacency: [String: [String]] = [:]
        var inDegree: [String: Int] = [:]
        var depth: [String: Int] = [:]

        for id in sortedNodes {
            adjacency[id] = []
            inDegree[id] = 0
            depth[id] = 0
        }

        var selfLoopDetected = false
        for edge in edges {
            if edge.src == edge.dst {
                selfLoopDetected = true
            }
            guard inDegree[edge.src] != nil, inDegree[edge.dst] != nil else {
                continue
            }
            adjacency[edge.src, default: []].append(edge.dst)
            inDegree[edge.dst, default: 0] += 1
        }

        var queue = sortedNodes.filter { (inDegree[$0] ?? 0) == 0 }
        var topo: [String] = []
        var cursor = 0

        while cursor < queue.count {
            let u = queue[cursor]
            cursor += 1
            topo.append(u)
            let uDepth = depth[u] ?? 0
            for v in (adjacency[u] ?? []).sorted() {
                if uDepth + 1 > (depth[v] ?? 0) {
                    depth[v] = uDepth + 1
                }
                let nextDeg = (inDegree[v] ?? 1) - 1
                inDegree[v] = nextDeg
                if nextDeg == 0 {
                    queue.append(v)
                }
            }
        }

        let hasCycle = selfLoopDetected || topo.count != sortedNodes.count
        let maxHopDepth = depth.values.max() ?? 0

        // ADG3 BFS taint-fence closure: untrusted trigger must never reach privileged sink unfenced.
        var unfencedPath = false
        for triggerId in untrustedTriggerIds.sorted() {
            if taintFenceIds.contains(triggerId) {
                continue
            }
            var visited: Set<String> = [triggerId]
            var bfs: [String] = [triggerId]
            var idx = 0
            while idx < bfs.count {
                let current = bfs[idx]
                idx += 1
                for next in (adjacency[current] ?? []).sorted() {
                    if taintFenceIds.contains(next) {
                        continue
                    }
                    if privilegedSinkIds.contains(next) {
                        unfencedPath = true
                        break
                    }
                    if visited.insert(next).inserted {
                        bfs.append(next)
                    }
                }
                if unfencedPath { break }
            }
            if unfencedPath { break }
        }

        return SovereignTopologyValidationReport(
            hasCycle: hasCycle,
            maxHopDepth: maxHopDepth,
            hasUnfencedUntrustedPath: unfencedPath,
            topologicalOrder: topo
        )
    }

    /// Canonical UTF-8 policy string hashed by `computeSchedulePolicySha256` (bit-exact with Kotlin).
    public static func canonicalSchedulePolicyPayload(
        blueprints: [SovereignBackgroundBlueprintSpec]
    ) -> String {
        let sorted = blueprints.sorted { $0.blueprintId < $1.blueprintId }
        let serializedBlueprints = sorted.map { bp in
            let qh = bp.quietHoursUtc ?? "none"
            return "\(bp.blueprintId):task=\(bp.taskKind.rawValue):ios=\(bp.taskKind.iosTaskIdentifier):android=\(bp.taskKind.androidUniqueWorkName):trigger=\(bp.triggerKind.rawValue):autonomy=\(bp.autonomyTier.rawValue):cd=\(bp.cooldownSec):rep_m=\(bp.repeatIntervalMinutes):max_day=\(bp.maxRunsPerDay):qh=\(qh):ram=\(bp.peakRamMb):fbram=\(bp.fallbackRamMb):fb=\(bp.canFallback ? 1 : 0):kv=\(bp.kvPolicy.rawValue):depth=\(bp.hopDepth):cycle=\(bp.hasCycle ? 1 : 0):untrusted=\(bp.hasUntrustedTrigger ? 1 : 0):fence=\(bp.hasTaintFence ? 1 : 0):priv=\(bp.hasPrivilegedSink ? 1 : 0):burn=\(bp.isBurnableFlow ? 1 : 0):fgbio=\(bp.requiresForegroundBiometric ? 1 : 0):crit=\(bp.isCritical ? 1 : 0):baro=\(bp.requiresBarometerSensor ? 1 : 0):cam=\(bp.requiresCameraSensor ? 1 : 0):enclave=\(bp.requiresSecureEnclave ? 1 : 0):chg=\(bp.requiresChargingPreference ? 1 : 0):net=\(bp.requestedNetworkType.rawValue):ce=\(bp.cloudEgressBytes):be=\(bp.biometricEgressBytes):paused=\(bp.paused ? 1 : 0)"
        }.joined(separator: ";")

        let iosIds = SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers.joined(separator: ",")
        let androidWork = SovereignBackgroundSchedulerTokens.androidUniqueWorkNames.joined(separator: ",")
        return "\(SovereignBackgroundSchedulerTokens.policySpecVersion)|ios_ids=\(iosIds)|android_work=\(androidWork)|net_required=0|android_net=\(SovereignBackgroundSchedulerTokens.androidRequiredNetworkType)|cloud_egress=\(SovereignBackgroundSchedulerTokens.maxCloudEgressBytes)|bio_egress=\(SovereignBackgroundSchedulerTokens.maxBiometricEgressBytes)|bat_defer_lt=\(SovereignBackgroundSchedulerTokens.lowBatteryDeferralPct)|bat_downshift_lt=\(SovereignBackgroundSchedulerTokens.lowBatteryDownshiftPct)|thermal_defer_ge=\(SovereignBackgroundSchedulerTokens.thermalDeferralLevel)|thermal_downshift_ge=\(SovereignBackgroundSchedulerTokens.thermalDownshiftLevel)|min_cooldown_s=\(SovereignBackgroundSchedulerTokens.minCooldownSeconds)|max_depth=\(SovereignBackgroundSchedulerTokens.maxGraphHopDepth)|min_periodic_m=\(SovereignBackgroundSchedulerTokens.androidMinPeriodicIntervalMinutes)|blueprints=[\(serializedBlueprints)]"
    }

    /// Computes the bit-exact cross-platform SHA-256 hex digest of a background schedule policy.
    public static func computeSchedulePolicySha256(
        blueprints: [SovereignBackgroundBlueprintSpec]
    ) -> String {
        sha256Hex(canonicalSchedulePolicyPayload(blueprints: blueprints))
    }

    /// Bit-exact SHA-256 schedule policy hash over the 4 canonical `SADG v1` starter blueprints.
    public static func canonicalStarterSchedulePolicySha256() -> String {
        computeSchedulePolicySha256(blueprints: canonicalStarterBlueprints())
    }

    /// Evaluates fail-closed `SADG v1` (`ADG1`–`ADG5`) + thermal/battery + `L3_BURNABLE` background policy.
    public static func evaluatePolicy(
        job: SovereignBackgroundBlueprintSpec,
        snapshot: SovereignBackgroundDeviceSnapshot
    ) -> SovereignScheduledTaskPlan {
        let repeatMinutes = max(
            SovereignBackgroundSchedulerTokens.androidMinPeriodicIntervalMinutes,
            job.repeatIntervalMinutes
        )
        let flexMinutes = max(
            SovereignBackgroundSchedulerTokens.androidMinPeriodicFlexMinutes,
            min(15, repeatMinutes / 3)
        )
        let nominalDelay = max(job.cooldownSec, repeatMinutes * 60)

        func makePlan(
            decision: SovereignScheduleDecision,
            canSchedule: Bool,
            shouldExecute: Bool,
            preservedPending: Bool,
            requiresCharging: Bool,
            delaySeconds: Int,
            downshifted: Bool,
            effectiveRamMb: Int,
            reason: String
        ) -> SovereignScheduledTaskPlan {
            SovereignScheduledTaskPlan(
                blueprintId: job.blueprintId,
                taskKind: job.taskKind,
                iosTaskIdentifier: job.taskKind.iosTaskIdentifier,
                iosRequestType: job.taskKind.iosRequestType,
                androidUniqueWorkName: job.taskKind.androidUniqueWorkName,
                androidNetworkType: .notRequired,
                requiresNetworkConnectivity: false,
                requiresCharging: requiresCharging,
                requiresBatteryNotLow: !job.isCritical,
                earliestBeginDelaySeconds: delaySeconds,
                androidRepeatIntervalMinutes: repeatMinutes,
                androidFlexIntervalMinutes: flexMinutes,
                decision: decision,
                canScheduleOsTask: canSchedule,
                shouldExecuteNow: shouldExecute,
                preservedPendingState: preservedPending,
                downshiftedToFallback: downshifted,
                effectiveRamMb: effectiveRamMb,
                cloudEgressBytes: 0,
                biometricEgressBytes: 0,
                reason: reason
            )
        }

        // 1. ADG5: Global Kill-Switch unconditional supremacy.
        if snapshot.globalKillSwitch {
            return makePlan(
                decision: .blockedKillSwitch,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: true,
                requiresCharging: job.requiresChargingPreference,
                delaySeconds: nominalDelay,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG5 Global Kill-Switch is ON; background scheduling and execution unconditionally halted."
            )
        }

        // 2. Strict L3_BURNABLE & L3_BIOMETRIC_SIGN foreground biometric isolation.
        if job.autonomyTier.isBackgroundForbidden || job.isBurnableFlow || job.requiresForegroundBiometric {
            return makePlan(
                decision: .blockedBurnableL3,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "Strict L3_BURNABLE / L3 biometric isolation: '\(job.blueprintId)' requires live foreground biometric approval and is forbidden from unattended background wake."
            )
        }

        // 3. ADG1 / ADG2 / ADG3 structural, cycle, depth, cooldown, KV, taint-fence & offline zero-egress lock.
        if job.hasCycle {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG1 cycle detected in '\(job.blueprintId)'; cyclic automations are rejected fail-closed."
            )
        }
        if job.hopDepth > SovereignBackgroundSchedulerTokens.maxGraphHopDepth {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG1 hop depth \(job.hopDepth) exceeds ceiling \(SovereignBackgroundSchedulerTokens.maxGraphHopDepth)."
            )
        }
        if job.cooldownSec < SovereignBackgroundSchedulerTokens.minCooldownSeconds {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG1 trigger cooldown \(job.cooldownSec)s is below minimum floor \(SovereignBackgroundSchedulerTokens.minCooldownSeconds)s."
            )
        }
        if job.hasUntrustedTrigger && job.hasPrivilegedSink && !job.hasTaintFence {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG3 untrusted trigger reaches privileged sink without a TaintSanitizerFence."
            )
        }
        if !job.kvPolicy.isAllowed4Bit {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG2/DH2 forbidden KV cache precision '\(job.kvPolicy.rawValue)'; only <= 4-bit KV policies are permitted."
            )
        }
        if job.cloudEgressBytes != 0 || job.biometricEgressBytes != 0 {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG3 zero-egress airlock rejected non-zero egress (cloud=\(job.cloudEgressBytes) B, biometric=\(job.biometricEgressBytes) B)."
            )
        }
        if job.requestedNetworkType != .notRequired {
            return makePlan(
                decision: .blockedCycleOrTaint,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "Offline airlock rejected network requirement '\(job.requestedNetworkType.rawValue)'; requiresNetworkConnectivity must be false (NetworkType.NOT_REQUIRED)."
            )
        }

        // 4. Flow pause, hardware sensor presence, and RAM floor (`ADG2`).
        if job.paused {
            return makePlan(
                decision: .blockedMissingRequirement,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: true,
                requiresCharging: job.requiresChargingPreference,
                delaySeconds: nominalDelay,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "Blueprint '\(job.blueprintId)' is paused by user HEARTBEAT.md contract."
            )
        }
        if job.requiresBarometerSensor && !snapshot.hasBarometerSensor {
            return makePlan(
                decision: .blockedMissingRequirement,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG2 missing required hardware barometer sensor on current device."
            )
        }
        if job.requiresCameraSensor && !snapshot.hasCameraSensor {
            return makePlan(
                decision: .blockedMissingRequirement,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG2 missing required on-device camera hardware."
            )
        }
        if job.requiresSecureEnclave && !snapshot.hasSecureEnclave {
            return makePlan(
                decision: .blockedMissingRequirement,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: false,
                requiresCharging: false,
                delaySeconds: 0,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG2 missing hardware Secure Enclave / StrongBox keystore."
            )
        }
        if snapshot.availRamMb < job.peakRamMb && (!job.canFallback || snapshot.availRamMb < job.fallbackRamMb) {
            return makePlan(
                decision: .blockedMissingRequirement,
                canSchedule: false,
                shouldExecute: false,
                preservedPending: true,
                requiresCharging: job.requiresChargingPreference,
                delaySeconds: nominalDelay,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "ADG2 insufficient RAM headroom (\(snapshot.availRamMb) MB available, \(job.peakRamMb) MB required)."
            )
        }

        // 5. Automatic thermal critical deferral (`thermalLevel >= 3`) for non-critical jobs.
        if !job.isCritical && snapshot.thermalLevel >= SovereignBackgroundSchedulerTokens.thermalDeferralLevel {
            return makePlan(
                decision: .deferredThermal,
                canSchedule: true,
                shouldExecute: false,
                preservedPending: true,
                requiresCharging: job.requiresChargingPreference,
                delaySeconds: SovereignBackgroundSchedulerTokens.deferredThermalRetryDelaySeconds,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "Deferred cleanly without data loss due to critical thermal level T\(snapshot.thermalLevel) (>= T\(SovereignBackgroundSchedulerTokens.thermalDeferralLevel))."
            )
        }

        // 6. Automatic low-battery unplugged deferral (`batteryPct < 20 && !isCharging`) for non-critical jobs.
        if !job.isCritical
            && snapshot.batteryPct < SovereignBackgroundSchedulerTokens.lowBatteryDeferralPct
            && !snapshot.isCharging
        {
            return makePlan(
                decision: .deferredLowBattery,
                canSchedule: true,
                shouldExecute: false,
                preservedPending: true,
                requiresCharging: true,
                delaySeconds: SovereignBackgroundSchedulerTokens.deferredLowBatteryRetryDelaySeconds,
                downshifted: false,
                effectiveRamMb: 0,
                reason: "Deferred cleanly without data loss due to unplugged battery \(snapshot.batteryPct)% (< \(SovereignBackgroundSchedulerTokens.lowBatteryDeferralPct)%)."
            )
        }

        // 7. Allowed local execution (0 B cloud egress, works in Airplane Mode; honors ADG2 fallback downshift).
        let needsDownshift = job.peakRamMb > job.fallbackRamMb
            && job.canFallback
            && (
                snapshot.availRamMb < job.peakRamMb
                    || (!snapshot.isCharging && snapshot.batteryPct < SovereignBackgroundSchedulerTokens.lowBatteryDownshiftPct)
                    || (!snapshot.isCharging && snapshot.isLowPowerModeEnabled)
                    || snapshot.thermalLevel >= SovereignBackgroundSchedulerTokens.thermalDownshiftLevel
            )
        let effectiveRam = needsDownshift ? job.fallbackRamMb : job.peakRamMb
        let modeNote = needsDownshift ? "fallback (\(effectiveRam) MB)" : "native (\(effectiveRam) MB)"
        let offlineNote = snapshot.airplaneModeEnabled ? "Airplane Mode verified" : "offline airlocked"
        return makePlan(
            decision: .executed,
            canSchedule: true,
            shouldExecute: true,
            preservedPending: false,
            requiresCharging: job.requiresChargingPreference,
            delaySeconds: nominalDelay,
            downshifted: needsDownshift,
            effectiveRamMb: effectiveRam,
            reason: "Executed locally in \(modeNote) mode (\(offlineNote), 0 B cloud egress)."
        )
    }

    /// Builds a deterministic batch schedule plan & deduplicated OS task requests across blueprints.
    public static func buildBatchPlan(
        blueprints: [SovereignBackgroundBlueprintSpec],
        snapshot: SovereignBackgroundDeviceSnapshot
    ) -> SovereignScheduleBatchPlan {
        let policySha = computeSchedulePolicySha256(blueprints: blueprints)
        let plans = blueprints.map { evaluatePolicy(job: $0, snapshot: snapshot) }

        var requests: [SovereignOsTaskRequest] = []
        var cancelled: [String] = []

        for taskKind in SovereignBackgroundTaskKind.allCases {
            let eligible = plans.filter { $0.taskKind == taskKind && $0.canScheduleOsTask }
            if eligible.isEmpty {
                cancelled.append(taskKind.iosTaskIdentifier)
                continue
            }
            let minDelay = eligible.map(\.earliestBeginDelaySeconds).min() ?? 900
            let minRepeat = eligible.map(\.androidRepeatIntervalMinutes).min()
                ?? SovereignBackgroundSchedulerTokens.androidMinPeriodicIntervalMinutes
            let minFlex = eligible.map(\.androidFlexIntervalMinutes).min()
                ?? SovereignBackgroundSchedulerTokens.androidMinPeriodicFlexMinutes
            let requiresCharging = eligible.allSatisfy(\.requiresCharging)
            let requiresBatteryNotLow = eligible.allSatisfy(\.requiresBatteryNotLow)
            let blueprintIds = eligible.map(\.blueprintId).sorted()

            requests.append(
                SovereignOsTaskRequest(
                    taskKind: taskKind,
                    iosTaskIdentifier: taskKind.iosTaskIdentifier,
                    iosRequestType: taskKind.iosRequestType,
                    androidUniqueWorkName: taskKind.androidUniqueWorkName,
                    androidWorkTag: taskKind.androidWorkTag,
                    androidNetworkType: .notRequired,
                    requiresNetworkConnectivity: false,
                    requiresCharging: requiresCharging,
                    requiresBatteryNotLow: requiresBatteryNotLow,
                    earliestBeginDelaySeconds: minDelay,
                    androidRepeatIntervalMinutes: minRepeat,
                    androidFlexIntervalMinutes: minFlex,
                    blueprintIds: blueprintIds,
                    policySha256: policySha
                )
            )
        }

        return SovereignScheduleBatchPlan(
            policySha256: policySha,
            plans: plans,
            osRequests: requests,
            cancelledIdentifiers: cancelled
        )
    }
}

// MARK: - 5. Testable Apple BGTaskScheduler Protocol & Native iOS 16+ Adapter

/// Context handed to registered OS task wake callbacks.
public struct SovereignBackgroundWakeContext: Sendable {
    public let identifier: String
    public let taskKind: SovereignBackgroundTaskKind
    public let markCompleted: @Sendable (Bool) -> Void

    public init(
        identifier: String,
        taskKind: SovereignBackgroundTaskKind,
        markCompleted: @escaping @Sendable (Bool) -> Void
    ) {
        self.identifier = identifier
        self.taskKind = taskKind
        self.markCompleted = markCompleted
    }
}

/// Protocol isolating Apple `BGTaskScheduler` so macOS SwiftPM tests run 100% deterministically.
public protocol SovereignBackgroundTaskDriver: Sendable {
    @discardableResult
    func register(
        identifier: String,
        handler: @escaping @Sendable (SovereignBackgroundWakeContext) -> Void
    ) -> Bool

    func submit(_ request: SovereignOsTaskRequest) throws
    func cancel(identifier: String)
    func cancelAll()
    var isOsBackedDriver: Bool { get }
    var registeredIdentifiers: [String] { get }
    var submittedRequests: [SovereignOsTaskRequest] { get }
    var cancelledIdentifiersHistory: [String] { get }
}

/// Deterministic in-memory driver for macOS / iOS SwiftPM unit testing (zero OS daemon flakiness).
/// Reports `isOsBackedDriver == false` honestly so UI never mistakes in-memory simulation for OS `BGTaskScheduler` registration (`IO-3`).
public final class InMemoryBackgroundTaskDriver: SovereignBackgroundTaskDriver, @unchecked Sendable {
    public var isOsBackedDriver: Bool { false }
    private let lock = NSLock()
    private var handlers: [String: @Sendable (SovereignBackgroundWakeContext) -> Void] = [:]
    private var activeRequestsById: [String: SovereignOsTaskRequest] = [:]
    private var cancelledHistory: [String] = []
    private var cancelAllCount: Int = 0

    public init() {}

    @discardableResult
    public func register(
        identifier: String,
        handler: @escaping @Sendable (SovereignBackgroundWakeContext) -> Void
    ) -> Bool {
        guard SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers.contains(identifier) else {
            return false
        }
        lock.lock()
        handlers[identifier] = handler
        lock.unlock()
        return true
    }

    public func submit(_ request: SovereignOsTaskRequest) throws {
        guard SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers.contains(request.iosTaskIdentifier) else {
            throw SovereignBackgroundSchedulerError.unpermittedTaskIdentifier(identifier: request.iosTaskIdentifier)
        }
        guard !request.requiresNetworkConnectivity && request.androidNetworkType == .notRequired else {
            throw SovereignBackgroundSchedulerError.networkConnectivityForbidden(identifier: request.iosTaskIdentifier)
        }
        lock.lock()
        activeRequestsById[request.iosTaskIdentifier] = request
        lock.unlock()
    }

    public func cancel(identifier: String) {
        lock.lock()
        activeRequestsById.removeValue(forKey: identifier)
        cancelledHistory.append(identifier)
        lock.unlock()
    }

    public func cancelAll() {
        lock.lock()
        let ids = activeRequestsById.keys.sorted()
        activeRequestsById.removeAll()
        cancelledHistory.append(contentsOf: ids)
        cancelAllCount += 1
        lock.unlock()
    }

    public var registeredIdentifiers: [String] {
        lock.lock()
        defer { lock.unlock() }
        return handlers.keys.sorted()
    }

    public var submittedRequests: [SovereignOsTaskRequest] {
        lock.lock()
        defer { lock.unlock() }
        return activeRequestsById.values.sorted { $0.iosTaskIdentifier < $1.iosTaskIdentifier }
    }

    public var cancelledIdentifiersHistory: [String] {
        lock.lock()
        defer { lock.unlock() }
        return cancelledHistory
    }

    public var cancelAllInvocations: Int {
        lock.lock()
        defer { lock.unlock() }
        return cancelAllCount
    }

    private final class CompletionBox: @unchecked Sendable {
        private let lock = NSLock()
        private var completed = false
        private var value = false
        private var underlyingCompletionCalls = 0

        func tryCompleteOnce(_ newValue: Bool, onFirstComplete: () -> Void) -> Bool {
            lock.lock()
            if completed {
                lock.unlock()
                return false
            }
            completed = true
            value = newValue
            underlyingCompletionCalls += 1
            lock.unlock()
            onFirstComplete()
            return true
        }

        func get() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            return value
        }

        func invocationCount() -> Int {
            lock.lock()
            defer { lock.unlock() }
            return underlyingCompletionCalls
        }
    }

    private var lastSimulatedWakeCompletionCalls: Int = 0

    public var lastWakeUnderlyingCompletionCalls: Int {
        lock.lock()
        defer { lock.unlock() }
        return lastSimulatedWakeCompletionCalls
    }

    /// Simulates an OS background wake (consuming the pending OS request as `BGTaskScheduler` does at wake time).
    @discardableResult
    public func simulateOsWake(identifier: String, simulateExpirationFirst: Bool = false) -> Bool {
        lock.lock()
        let handler = handlers[identifier]
        let priorSubmitted = activeRequestsById.removeValue(forKey: identifier)
        lock.unlock()
        guard let handler else { return false }
        let kind: SovereignBackgroundTaskKind =
            identifier == SovereignBackgroundSchedulerTokens.iosVaultMaintenanceIdentifier
            ? .vaultMaintenance
            : .heartbeatRefresh
        let completionBox = CompletionBox()
        if simulateExpirationFirst {
            _ = completionBox.tryCompleteOnce(false) {
                if let priorSubmitted {
                    try? self.submit(priorSubmitted)
                }
            }
        }
        let ctx = SovereignBackgroundWakeContext(identifier: identifier, taskKind: kind) { ok in
            _ = completionBox.tryCompleteOnce(ok) {
                if let priorSubmitted {
                    try? self.submit(priorSubmitted)
                }
            }
        }
        handler(ctx)
        lock.lock()
        lastSimulatedWakeCompletionCalls = completionBox.invocationCount()
        lock.unlock()
        return completionBox.get()
    }
}

/// Thread-safe single-shot completion fence ensuring `BGTask.setTaskCompleted(success:)` is invoked
/// at most once even if `task.expirationHandler` and the wake handler race (`Mobile P1 #9`).
public final class SingleShotTaskCompletionGate: @unchecked Sendable {
    private let lock = NSLock()
    private var completed = false
    private var underlyingCalls = 0

    public init() {}

    @discardableResult
    public func completeOnce(_ action: () -> Void) -> Bool {
        lock.lock()
        if completed {
            lock.unlock()
            return false
        }
        completed = true
        underlyingCalls += 1
        lock.unlock()
        action()
        return true
    }

    public var completionCallCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return underlyingCalls
    }
}

#if os(iOS) && canImport(BackgroundTasks)
/// Production iOS 17+ `BGTaskScheduler` adapter enforcing `requiresNetworkConnectivity = false` ALWAYS.
public final class AppleBGTaskSchedulerDriver: SovereignBackgroundTaskDriver, @unchecked Sendable {
    public static let shared = AppleBGTaskSchedulerDriver()
    public var isOsBackedDriver: Bool { true }
    private let lock = NSLock()
    private var registeredIds: Set<String> = []
    private var lastSubmittedById: [String: SovereignOsTaskRequest] = [:]
    private var cancelledHistory: [String] = []

    public init() {}

    private func defaultResubmissionRequest(for identifier: String, taskKind: SovereignBackgroundTaskKind) -> SovereignOsTaskRequest {
        lock.lock()
        let existing = lastSubmittedById[identifier]
        lock.unlock()
        if let existing {
            return existing
        }
        let starterPolicySha = SovereignBackgroundPolicyEngine.canonicalStarterSchedulePolicySha256()
        return SovereignOsTaskRequest(
            taskKind: taskKind,
            iosTaskIdentifier: identifier,
            iosRequestType: taskKind.iosRequestType,
            androidUniqueWorkName: taskKind.androidUniqueWorkName,
            androidWorkTag: taskKind.androidWorkTag,
            androidNetworkType: .notRequired,
            requiresNetworkConnectivity: false,
            requiresCharging: taskKind == .vaultMaintenance,
            requiresBatteryNotLow: true,
            earliestBeginDelaySeconds: taskKind == .vaultMaintenance ? 3600 : 1800,
            androidRepeatIntervalMinutes: taskKind == .vaultMaintenance ? 60 : 30,
            androidFlexIntervalMinutes: 15,
            blueprintIds: [],
            policySha256: starterPolicySha
        )
    }

    @discardableResult
    public func register(
        identifier: String,
        handler: @escaping @Sendable (SovereignBackgroundWakeContext) -> Void
    ) -> Bool {
        guard SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers.contains(identifier) else {
            return false
        }
        let taskKind: SovereignBackgroundTaskKind =
            identifier == SovereignBackgroundSchedulerTokens.iosVaultMaintenanceIdentifier
            ? .vaultMaintenance
            : .heartbeatRefresh
        let ok = BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: nil) { [weak self] task in
            let gate = SingleShotTaskCompletionGate()
            let finishOnce: @Sendable (Bool) -> Void = { [weak self] success in
                _ = gate.completeOnce {
                    if let self {
                        let nextReq = self.defaultResubmissionRequest(for: identifier, taskKind: taskKind)
                        try? self.submit(nextReq)
                    }
                    task.setTaskCompleted(success: success)
                }
            }
            task.expirationHandler = {
                finishOnce(false)
            }
            let ctx = SovereignBackgroundWakeContext(identifier: identifier, taskKind: taskKind) { completed in
                finishOnce(completed)
            }
            handler(ctx)
        }
        if ok {
            lock.lock()
            registeredIds.insert(identifier)
            lock.unlock()
        }
        return ok
    }

    public func submit(_ request: SovereignOsTaskRequest) throws {
        guard SovereignBackgroundSchedulerTokens.iosPermittedIdentifiers.contains(request.iosTaskIdentifier) else {
            throw SovereignBackgroundSchedulerError.unpermittedTaskIdentifier(identifier: request.iosTaskIdentifier)
        }
        guard !request.requiresNetworkConnectivity && request.androidNetworkType == .notRequired else {
            throw SovereignBackgroundSchedulerError.networkConnectivityForbidden(identifier: request.iosTaskIdentifier)
        }

        let osRequest: BGTaskRequest
        switch request.taskKind {
        case .heartbeatRefresh:
            let refresh = BGAppRefreshTaskRequest(identifier: request.iosTaskIdentifier)
            refresh.earliestBeginDate = Date(timeIntervalSinceNow: TimeInterval(max(60, request.earliestBeginDelaySeconds)))
            osRequest = refresh
        case .vaultMaintenance:
            let processing = BGProcessingTaskRequest(identifier: request.iosTaskIdentifier)
            // Hard Sovereign Airlock: NEVER require network connectivity (works in Airplane Mode, 0 B cloud egress).
            processing.requiresNetworkConnectivity = false
            processing.requiresExternalPower = request.requiresCharging
            processing.earliestBeginDate = Date(timeIntervalSinceNow: TimeInterval(max(60, request.earliestBeginDelaySeconds)))
            osRequest = processing
        }

        do {
            try BGTaskScheduler.shared.submit(osRequest)
            lock.lock()
            lastSubmittedById[request.iosTaskIdentifier] = request
            lock.unlock()
        } catch {
            throw SovereignBackgroundSchedulerError.osSubmissionFailed(
                identifier: request.iosTaskIdentifier,
                reason: error.localizedDescription
            )
        }
    }

    public func cancel(identifier: String) {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: identifier)
        lock.lock()
        lastSubmittedById.removeValue(forKey: identifier)
        cancelledHistory.append(identifier)
        lock.unlock()
    }

    public func cancelAll() {
        BGTaskScheduler.shared.cancelAllTaskRequests()
        lock.lock()
        cancelledHistory.append(contentsOf: lastSubmittedById.keys.sorted())
        lastSubmittedById.removeAll()
        lock.unlock()
    }

    public var registeredIdentifiers: [String] {
        lock.lock()
        defer { lock.unlock() }
        return registeredIds.sorted()
    }

    public var submittedRequests: [SovereignOsTaskRequest] {
        lock.lock()
        defer { lock.unlock() }
        return lastSubmittedById.values.sorted { $0.iosTaskIdentifier < $1.iosTaskIdentifier }
    }

    public var cancelledIdentifiersHistory: [String] {
        lock.lock()
        defer { lock.unlock() }
        return cancelledHistory
    }
}
#endif

// MARK: - 6. SovereignBackgroundScheduler Coordinator

/// Permanent `SADG v1` native background scheduler managing OS task registration, fail-closed
/// submission, deferred state preservation, and append-only `RUN_LEDGER.jsonl` accounting.
public final class SovereignBackgroundScheduler: @unchecked Sendable {
    public static let shared: SovereignBackgroundScheduler = {
        #if os(iOS) && canImport(BackgroundTasks)
        return SovereignBackgroundScheduler(driver: AppleBGTaskSchedulerDriver.shared)
        #else
        return SovereignBackgroundScheduler(driver: InMemoryBackgroundTaskDriver())
        #endif
    }()

    private static let startupRegistrationLock = NSLock()
    private static var hasRegisteredStartupTasks = false

    /// Synchronously registers both permitted `BGTaskScheduler` identifiers once during app startup
    /// (`App.init()` / `SubstrateAppCoordinator.init()`), satisfying Apple's launch-time registration requirement.
    @discardableResult
    public static func registerStartupTasksIfNeeded() -> Bool {
        startupRegistrationLock.lock()
        if hasRegisteredStartupTasks {
            startupRegistrationLock.unlock()
            return true
        }
        hasRegisteredStartupTasks = true
        startupRegistrationLock.unlock()

        #if canImport(UIKit) && !os(macOS)
        if Thread.isMainThread && !UIDevice.current.isBatteryMonitoringEnabled {
            UIDevice.current.isBatteryMonitoringEnabled = true
        }
        #endif

        let scheduler = Self.shared
        let registered = scheduler.registerPermittedTasks { ctx in
            let starterJobs = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints()
                .filter { $0.taskKind == ctx.taskKind }
            let nowMs = Int64(Date().timeIntervalSince1970 * 1000.0)
            let snap = SovereignBackgroundDeviceSnapshot.probeLiveDevice()
            for job in starterJobs {
                _ = try? scheduler.executeBackgroundWake(job: job, snapshot: snap, nowUnixMs: nowMs)
            }
            ctx.markCompleted(true)
        }
        _ = try? scheduler.reconcileAndSubmit(
            blueprints: SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
            snapshot: .probeLiveDevice()
        )
        return registered
    }

    public let driver: SovereignBackgroundTaskDriver
    public let ledger: SovereignRunLedger

    private let lock = NSLock()
    private var deferredPendingIds: Set<String> = []
    private var lastOsWakeRunId: String? = nil
    private var lastReconciledRequestsById: [String: SovereignOsTaskRequest] = [:]

    public init(
        driver: SovereignBackgroundTaskDriver = InMemoryBackgroundTaskDriver(),
        ledger: SovereignRunLedger = SovereignRunLedger()
    ) {
        self.driver = driver
        self.ledger = ledger
    }

    /// Honest OS scheduler registration receipt (`IO-3` / `#12`, `AGENTS.md` Rule 3).
    /// Returns `"Manual / Foreground Only (OS background scheduler not registered)"` whenever `driver` is in-memory or unregistered.
    public var currentOsRegistrationReceipt: SovereignOsSchedulerRegistrationReceipt {
        lock.lock()
        let wakeId = lastOsWakeRunId
        lock.unlock()
        return SovereignOsSchedulerRegistrationReceipt(
            isOsBackedDriver: driver.isOsBackedDriver,
            registeredIdentifiers: driver.registeredIdentifiers,
            submittedTaskIdentifiers: driver.submittedRequests.map(\.iosTaskIdentifier),
            lastOsWakeExecutionReceiptId: driver.isOsBackedDriver ? wakeId : nil
        )
    }

    /// Live production OS `BGTaskScheduler` receipt probe (`IO-3`).
    public static func probeLiveOsRegistrationReceipt() -> SovereignOsSchedulerRegistrationReceipt {
        #if os(iOS) && canImport(BackgroundTasks)
        let drv = AppleBGTaskSchedulerDriver.shared
        return SovereignOsSchedulerRegistrationReceipt(
            isOsBackedDriver: drv.isOsBackedDriver,
            registeredIdentifiers: drv.registeredIdentifiers,
            submittedTaskIdentifiers: drv.submittedRequests.map(\.iosTaskIdentifier),
            lastOsWakeExecutionReceiptId: nil
        )
        #else
        return .unregisteredManualOnly
        #endif
    }

    /// Blueprint IDs currently preserved in the deferred queue after battery or thermal deferral (zero data loss).
    public var pendingDeferredBlueprintIds: [String] {
        lock.lock()
        defer { lock.unlock() }
        return deferredPendingIds.sorted()
    }

    /// Registers both permitted `BGTaskScheduler` identifiers (`heartbeat.refresh` and `vault.maintenance`)
    /// with single-shot idempotent completion fencing and automatic next-wake resubmission.
    @discardableResult
    public func registerPermittedTasks(
        onWake: @escaping @Sendable (SovereignBackgroundWakeContext) -> Void
    ) -> Bool {
        let wrappedWake: @Sendable (SovereignBackgroundWakeContext) -> Void = { [weak self] ctx in
            let gate = SingleShotTaskCompletionGate()
            let fencedCtx = SovereignBackgroundWakeContext(
                identifier: ctx.identifier,
                taskKind: ctx.taskKind
            ) { [weak self] ok in
                _ = gate.completeOnce {
                    if let self {
                        self.lock.lock()
                        let nextReq = self.lastReconciledRequestsById[ctx.identifier]
                        self.lock.unlock()
                        if let nextReq {
                            try? self.driver.submit(nextReq)
                        }
                    }
                    ctx.markCompleted(ok)
                }
            }
            onWake(fencedCtx)
        }
        let okHeartbeat = driver.register(
            identifier: SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier,
            handler: wrappedWake
        )
        let okVault = driver.register(
            identifier: SovereignBackgroundSchedulerTokens.iosVaultMaintenanceIdentifier,
            handler: wrappedWake
        )
        return okHeartbeat && okVault
    }

    /// Plans background tasks deterministically without mutating OS scheduler state.
    public func planSchedule(
        for blueprints: [SovereignBackgroundBlueprintSpec],
        snapshot: SovereignBackgroundDeviceSnapshot
    ) -> SovereignScheduleBatchPlan {
        SovereignBackgroundPolicyEngine.buildBatchPlan(blueprints: blueprints, snapshot: snapshot)
    }

    /// Reconciles and submits strictly valid offline OS background requests, cancelling forbidden or killed lanes.
    @discardableResult
    public func reconcileAndSubmit(
        blueprints: [SovereignBackgroundBlueprintSpec],
        snapshot: SovereignBackgroundDeviceSnapshot
    ) throws -> SovereignScheduleBatchPlan {
        let batch = planSchedule(for: blueprints, snapshot: snapshot)
        if snapshot.globalKillSwitch {
            lock.lock()
            lastReconciledRequestsById.removeAll()
            lock.unlock()
            driver.cancelAll()
            return batch
        }
        for cancelledId in batch.cancelledIdentifiers {
            lock.lock()
            lastReconciledRequestsById.removeValue(forKey: cancelledId)
            lock.unlock()
            driver.cancel(identifier: cancelledId)
        }
        for request in batch.osRequests {
            try driver.submit(request)
            lock.lock()
            lastReconciledRequestsById[request.iosTaskIdentifier] = request
            lock.unlock()
        }
        return batch
    }

    /// Executes or defers/blocks a single blueprint wake fail-closed and appends a `0 B` receipt to `RUN_LEDGER.jsonl`.
    @discardableResult
    public func executeBackgroundWake(
        job: SovereignBackgroundBlueprintSpec,
        snapshot: SovereignBackgroundDeviceSnapshot,
        policySha256: String? = nil,
        nowUnixMs: Int64,
        localExecutor: ((SovereignBackgroundBlueprintSpec, Bool) -> Int)? = nil
    ) throws -> SovereignRunLedgerEntry {
        let effectivePolicySha = policySha256
            ?? SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(blueprints: [job])
        let plan = SovereignBackgroundPolicyEngine.evaluatePolicy(job: job, snapshot: snapshot)

        let durationMs: Int
        switch plan.decision {
        case .executed:
            durationMs = max(0, localExecutor?(job, plan.downshiftedToFallback) ?? 0)
            lock.lock()
            deferredPendingIds.remove(job.blueprintId)
            lock.unlock()

        case .deferredLowBattery, .deferredThermal:
            durationMs = 0
            lock.lock()
            deferredPendingIds.insert(job.blueprintId)
            lock.unlock()
            // Reschedule cleanly without data loss, always offline (requiresNetworkConnectivity = false).
            let retryRequest = SovereignOsTaskRequest(
                taskKind: job.taskKind,
                iosTaskIdentifier: plan.iosTaskIdentifier,
                iosRequestType: plan.iosRequestType,
                androidUniqueWorkName: plan.androidUniqueWorkName,
                androidWorkTag: job.taskKind.androidWorkTag,
                androidNetworkType: .notRequired,
                requiresNetworkConnectivity: false,
                requiresCharging: plan.requiresCharging,
                requiresBatteryNotLow: plan.requiresBatteryNotLow,
                earliestBeginDelaySeconds: plan.earliestBeginDelaySeconds,
                androidRepeatIntervalMinutes: plan.androidRepeatIntervalMinutes,
                androidFlexIntervalMinutes: plan.androidFlexIntervalMinutes,
                blueprintIds: [job.blueprintId],
                policySha256: effectivePolicySha
            )
            try driver.submit(retryRequest)

        case .blockedBurnableL3, .blockedCycleOrTaint, .blockedKillSwitch, .blockedMissingRequirement:
            durationMs = 0
            if plan.decision == .blockedKillSwitch {
                driver.cancelAll()
            }
        }

        let seq = ledger.nextSeqNo
        let entry = SovereignRunLedgerEntry(
            seqNo: seq,
            runId: SovereignRunLedgerEntry.deterministicRunId(seqNo: seq, blueprintId: job.blueprintId),
            blueprintId: job.blueprintId,
            triggerKind: job.triggerKind,
            decision: plan.decision,
            durationMs: durationMs,
            cloudEgressBytes: 0,
            biometricEgressBytes: 0,
            timestampUnixMs: nowUnixMs,
            policySha256: effectivePolicySha,
            downshiftedToFallback: plan.downshiftedToFallback,
            effectiveRamMb: plan.effectiveRamMb,
            reason: plan.reason
        )
        try ledger.append(entry)
        if driver.isOsBackedDriver && entry.decision == .executed {
            lock.lock()
            lastOsWakeRunId = entry.runId
            lock.unlock()
        }
        return entry
    }
}

// MARK: - 7. Bridge Extension from Visual SADG v1 AutomationDataflowGraph

public extension SovereignBackgroundBlueprintSpec {
    /// Converts a live `AutomationDataflowGraph` from `AutomationDataflowStudioView` into a
    /// verified `SovereignBackgroundBlueprintSpec`, running full `SADG v1` Kahn & taint validation.
    static func from(graph: AutomationDataflowGraph) -> SovereignBackgroundBlueprintSpec {
        let validation = AutomationDataflowEngine.validateGraph(graph)
        let activeNodes = graph.nodes.filter(\.enabled)
        let triggerNode = activeNodes.first(where: { $0.nodeClass == .trigger })

        let triggerKind: SovereignBackgroundTriggerKind
        switch triggerNode?.variant {
        case .timeCron: triggerKind = .timeCron
        case .sensorEvent: triggerKind = .sensorEvent
        case .dataChange: triggerKind = .dataChange
        case .heartbeatPulse: triggerKind = .heartbeatPulse
        default: triggerKind = .heartbeatPulse
        }

        let hasVaultWrite = activeNodes.contains(where: { $0.variant == .encryptedVaultWrite })
        let hasBurnableSink = activeNodes.contains(where: { $0.variant == .burnableRamScratchpad })
        let hasBiometricGate = activeNodes.contains(where: {
            $0.variant == .humanBiometricApproval || $0.requiresBiometricSign
        })

        let taskKind: SovereignBackgroundTaskKind =
            (graph.blueprintId == .receiptOcrExpenseVault || hasVaultWrite && triggerKind == .dataChange)
            ? .vaultMaintenance
            : .heartbeatRefresh

        let autonomyTier: SovereignBackgroundAutonomyTier
        if hasBurnableSink {
            autonomyTier = .l3Burnable
        } else {
            switch graph.autonomyTier {
            case .l0Observe: autonomyTier = .l0Observe
            case .l1Draft: autonomyTier = .l1Draft
            case .l2LocalSafeAct: autonomyTier = .l2LocalSafeAct
            case .l3BiometricGatedSign: autonomyTier = .l3BiometricSign
            }
        }

        let processors = activeNodes.filter { $0.nodeClass == .processor }
        let peakRam = processors.map(\.peakRamMb).max() ?? 0
        let fallbackRam = processors.map { $0.hasDeterministicFallback ? $0.fallbackRamMb : $0.peakRamMb }.max() ?? 0
        let canFallback = processors.allSatisfy { $0.hasDeterministicFallback || $0.peakRamMb == 0 }

        let worstKv: SovereignBackgroundKvPolicy = {
            if let bad = processors.first(where: { !$0.kvPrecision.isAllowed4BitLocked }) {
                switch bad.kvPrecision {
                case .q8_0: return .q8_0
                case .f16: return .f16
                case .f32: return .f32
                default: return .q8_0
                }
            }
            if processors.contains(where: { $0.kvPrecision == .turboQuantK3V2 }) {
                return .turboQuantK3V2
            }
            if processors.contains(where: { $0.kvPrecision == .gsqQ4_0 }) {
                return .gsqQ4_0
            }
            return .noneDeterministic
        }()

        let totalCloud = activeNodes.reduce(0) { $0 + $1.cloudEgressBytes }
        let totalBio = activeNodes.reduce(0) { $0 + $1.biometricEgressBytes }
        let minCooldown = activeNodes
            .filter { $0.nodeClass == .trigger }
            .map(\.cooldownSeconds)
            .min() ?? SovereignBackgroundSchedulerTokens.minCooldownSeconds

        let untrustedTrigger = activeNodes.contains(where: { $0.nodeClass == .trigger && $0.emittedTaint.isUntrusted })
        let hasFence = activeNodes.contains(where: {
            $0.variant == .taintSanitizerFence || $0.variant == .humanBiometricApproval
        }) && !validation.hasTaintFenceViolation
        let hasPrivSink = activeNodes.contains(where: { $0.nodeClass == .sink && $0.privilegedSink })

        return SovereignBackgroundBlueprintSpec(
            blueprintId: SovereignBackgroundPolicyEngine.canonicalBlueprintId(for: graph.blueprintId.rawValue),
            title: graph.name,
            taskKind: taskKind,
            triggerKind: triggerKind,
            heartbeatTriggerKey: triggerNode?.scheduleExpression ?? graph.blueprintId.rawValue,
            autonomyTier: autonomyTier,
            cooldownSec: minCooldown,
            repeatIntervalMinutes: max(15, minCooldown / 60),
            maxRunsPerDay: triggerNode?.maxRunsPerDay ?? 24,
            quietHoursUtc: triggerNode?.quietHoursWindow,
            peakRamMb: peakRam,
            fallbackRamMb: fallbackRam,
            canFallback: canFallback,
            kvPolicy: worstKv,
            hopDepth: validation.maxDepth,
            hasCycle: validation.hasCycle,
            hasUntrustedTrigger: untrustedTrigger,
            hasTaintFence: hasFence,
            hasPrivilegedSink: hasPrivSink,
            isBurnableFlow: hasBurnableSink,
            requiresForegroundBiometric: hasBurnableSink || graph.isSensitiveWalletFlow || graph.autonomyTier == .l3BiometricGatedSign || hasBiometricGate,
            isCritical: false,
            requiresBarometerSensor: activeNodes.contains(where: { $0.requiredSensor == .barometer }),
            requiresCameraSensor: activeNodes.contains(where: { $0.requiredSensor == .camera }),
            requiresSecureEnclave: activeNodes.contains(where: { $0.requiredSensor == .biometricEnclave }),
            requiresChargingPreference: false,
            requestedNetworkType: .notRequired,
            cloudEgressBytes: totalCloud,
            biometricEgressBytes: totalBio,
            paused: graph.isPaused
        )
    }
}
