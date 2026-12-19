import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 0. SADG v1 Constants & Zero-Byte NBSP Tokens

/// Canonical constants & non-breaking zero-byte tokens (`0\u{00A0}B`) for the
/// Permanent Sovereign Automation & Data-Flow Graph (`SADG v1`, Lean Model #10 `ADG1`–`ADG5`).
public enum AutomationDataflowTokens {
    public static let schemaVersion: Int = 1
    public static let maxGraphDepth: Int = 8
    public static let minCooldownSeconds: Int = 60
    public static let maxContextTokens: Int = 600
    public static let dualPaneThresholdWidth: CGFloat = 700.0
    public static let lowBatteryUnpluggedThresholdPct: Int = 15
    public static let severeThermalThreshold: Int = 2
    public static let collapsedThumbCapsuleHeight: CGFloat = 48.0

    /// Non-breaking zero-byte tokens (`U+00A0`) so compact & AX4 layouts never split `0` and `B`.
    public static let zeroBytesNbsp: String = "0\u{00A0}B"
    public static let zeroBytesCloudNbsp: String = "0\u{00A0}B Cloud"
    public static let zeroBytesBiometricNbsp: String = "0\u{00A0}B Biometric"
    public static let zeroBytesSeedNbsp: String = "0\u{00A0}B Seed"
    public static let localMemoryOnlyGuarantee: String = "LocalMemoryOnly (0\u{00A0}B Cloud)"
}

// MARK: - 1. Typed 4-Class Node, Edge, Taint, KV & Permission Models (1:1 Kotlin Parity)

/// Orthogonal 4-class DAG node taxonomy (`Trigger`, `Guard`, `Processor`, `Sink`).
public enum AutomationNodeClass: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case trigger = "Trigger"
    case guardNode = "Guard"
    case processor = "Processor"
    case sink = "Sink"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .trigger: return "Trigger"
        case .guardNode: return "Guard"
        case .processor: return "Processor"
        case .sink: return "Sink"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .trigger: return "bolt.circle.fill"
        case .guardNode: return "checkmark.shield.fill"
        case .processor: return "cpu.fill"
        case .sink: return "tray.and.arrow.down.fill"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .trigger: return .info
        case .guardNode: return .verified
        case .processor: return .partial
        case .sink: return .verified
        }
    }
}

/// Concrete typed variants across all 4 node classes matching `SADG v1`.
public enum AutomationNodeVariant: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    // 1. Trigger variants
    case timeCron = "TimeCron"
    case sensorEvent = "SensorEvent"
    case dataChange = "DataChange"
    case heartbeatPulse = "HeartbeatPulse"

    // 2. Guard variants
    case taintSanitizerFence = "TaintSanitizerFence"
    case resourceThermalBatteryGate = "ResourceThermalBatteryGate"
    case humanBiometricApproval = "HumanBiometricApproval"
    case percolatorSafetyGuard = "PercolatorSafetyGuard"
    case zeroEgressAirlock = "ZeroEgressAirlock"

    // 3. Processor variants
    case tier1VoiceRouter = "Tier1VoiceRouter"
    case tier2LocalCoderThinker = "Tier2LocalCoderThinker"
    case tier3LocalVision = "Tier3LocalVision"
    case deterministicEtl = "DeterministicEtl"

    // 4. Sink variants
    case encryptedVaultWrite = "EncryptedVaultWrite"
    case canonicalMarkdownSync = "CanonicalMarkdownSync"
    case microAppUiSurface = "MicroAppUiSurface"
    case localNotificationOrLiveActivity = "LocalNotificationOrLiveActivity"
    case burnableRamScratchpad = "BurnableRamScratchpad"
    case airlockExportPreview = "AirlockExportPreview"

    public var id: String { rawValue }

    public var nodeClass: AutomationNodeClass {
        switch self {
        case .timeCron, .sensorEvent, .dataChange, .heartbeatPulse:
            return .trigger
        case .taintSanitizerFence, .resourceThermalBatteryGate, .humanBiometricApproval,
             .percolatorSafetyGuard, .zeroEgressAirlock:
            return .guardNode
        case .tier1VoiceRouter, .tier2LocalCoderThinker, .tier3LocalVision, .deterministicEtl:
            return .processor
        case .encryptedVaultWrite, .canonicalMarkdownSync, .microAppUiSurface,
             .localNotificationOrLiveActivity, .burnableRamScratchpad, .airlockExportPreview:
            return .sink
        }
    }

    public var plainLabel: String {
        switch self {
        case .timeCron: return "Time Schedule"
        case .sensorEvent: return "Hardware Sensor Event"
        case .dataChange: return "Local Data Change"
        case .heartbeatPulse: return "Heartbeat Pulse"
        case .taintSanitizerFence: return "Taint Quarantine Guard"
        case .resourceThermalBatteryGate: return "Battery & Thermal Gate"
        case .humanBiometricApproval: return "Biometric Human Gate"
        case .percolatorSafetyGuard: return "Percolator Safety Guard"
        case .zeroEgressAirlock: return "Zero-Egress Airlock"
        case .tier1VoiceRouter: return "FunctionGemma-270M"
        case .tier2LocalCoderThinker: return "LFM3-1.7B-GSQ"
        case .tier3LocalVision: return "MedGemma-2-E4B Vision"
        case .deterministicEtl: return "Deterministic Rust ETL"
        case .encryptedVaultWrite: return "Encrypted Vault Write"
        case .canonicalMarkdownSync: return "Canonical Markdown Sync"
        case .microAppUiSurface: return "Micro-App UI Surface"
        case .localNotificationOrLiveActivity: return "Offline Alert & Activity"
        case .burnableRamScratchpad: return "Burnable RAM Scratchpad"
        case .airlockExportPreview: return "Human-Confirmed Airlock"
        }
    }
}

/// Typed taint classification carried by edges and emitted by nodes (`ADG3`).
public enum DataFlowTaintClass: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case trustedLocalVault = "TrustedLocalVault"
    case sanitizedHumanReviewed = "SanitizedHumanReviewed"
    case untrustedSensorOrOcr = "UntrustedSensorOrOcr"

    public var id: String { rawValue }

    public var shortTag: String {
        switch self {
        case .trustedLocalVault: return "Trusted Vault"
        case .sanitizedHumanReviewed: return "Sanitized"
        case .untrustedSensorOrOcr: return "Untrusted -> Quarantine"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .trustedLocalVault: return .verified
        case .sanitizedHumanReviewed: return .info
        case .untrustedSensorOrOcr: return .blocked
        }
    }

    public var isUntrusted: Bool {
        self == .untrustedSensorOrOcr
    }
}

/// KV cache precision lock (`ADG2`): strictly enforces 4-bit GSQ / TurboQuant or deterministic 0 MB,
/// rejecting `Q8_0`, `F16`, and `F32` unconditionally.
public enum KvCachePrecision: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case noneDeterministic = "none_deterministic"
    case gsqQ4_0 = "gsq_q4_0"
    case turboQuantK3V2 = "turboquant_k3v2"
    case q8_0 = "Q8_0"
    case f16 = "F16"
    case f32 = "F32"

    public var id: String { rawValue }

    public var isAllowed4BitLocked: Bool {
        switch self {
        case .noneDeterministic, .gsqQ4_0, .turboQuantK3V2:
            return true
        case .q8_0, .f16, .f32:
            return false
        }
    }

    public var displayLabel: String {
        switch self {
        case .noneDeterministic: return "Deterministic (0 MB KV)"
        case .gsqQ4_0: return "4-bit GSQ (Q4_0 Locked)"
        case .turboQuantK3V2: return "TurboQuant K3V2 (4-bit Locked)"
        case .q8_0: return "Q8_0 (Forbidden by ADG2)"
        case .f16: return "F16 (Forbidden by ADG2)"
        case .f32: return "F32 (Forbidden by ADG2)"
        }
    }
}

/// Plain-language permissions (zero `snake_case` in user-facing labels!).
public enum AutomationPermission: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case cameraAndLocalOcr = "cameraAndLocalOcr"
    case localBarometerSensor = "localBarometerSensor"
    case encryptedVaultStorage = "encryptedVaultStorage"
    case localNotifications = "localNotifications"
    case faceIdBiometricConfirmation = "faceIdBiometricConfirmation"
    case backgroundLocalSchedule = "backgroundLocalSchedule"
    case pairedLocalLanNode = "pairedLocalLanNode"

    public var id: String { rawValue }

    /// Strictly plain-English label with zero underscores / `snake_case`.
    public var plainLabel: String {
        switch self {
        case .cameraAndLocalOcr: return "Camera & On-Device OCR"
        case .localBarometerSensor: return "Local Barometer Sensor"
        case .encryptedVaultStorage: return "Encrypted Vault Storage"
        case .localNotifications: return "Offline Alerts & Live Activity"
        case .faceIdBiometricConfirmation: return "Face ID / Biometric Confirmation"
        case .backgroundLocalSchedule: return "Local Background Schedule"
        case .pairedLocalLanNode: return "Paired Local LAN Node (RFC-1918)"
        }
    }

    public var sortRank: Int {
        switch self {
        case .cameraAndLocalOcr: return 0
        case .localBarometerSensor: return 1
        case .encryptedVaultStorage: return 2
        case .localNotifications: return 3
        case .faceIdBiometricConfirmation: return 4
        case .backgroundLocalSchedule: return 5
        case .pairedLocalLanNode: return 6
        }
    }
}

public enum PermissionGrantStatus: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case granted = "Granted"
    case needsApproval = "Needs 1-Tap Approval"
    case hardwareUnavailable = "Hardware Unavailable"

    public var id: String { rawValue }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .granted: return .verified
        case .needsApproval: return .partial
        case .hardwareUnavailable: return .blocked
        }
    }
}

public struct PermissionRequirementEntry: Equatable, Hashable, Identifiable, Sendable {
    public let permission: AutomationPermission
    public let status: PermissionGrantStatus

    public var id: String { permission.id }
    public var plainLabel: String { permission.plainLabel }

    public init(permission: AutomationPermission, status: PermissionGrantStatus) {
        self.permission = permission
        self.status = status
    }
}

public enum RequiredHardwareSensor: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case none = "none"
    case barometer = "barometer"
    case nfc = "nfc"
    case camera = "camera"
    case biometricEnclave = "biometricEnclave"

    public var id: String { rawValue }

    public var plainLabel: String {
        switch self {
        case .none: return "None"
        case .barometer: return "Local Barometer Sensor"
        case .nfc: return "NFC Reader"
        case .camera: return "Local Camera"
        case .biometricEnclave: return "Hardware Biometric Enclave"
        }
    }
}

public enum AutomationAutonomyTier: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case l0Observe = "L0"
    case l1Draft = "L1"
    case l2LocalSafeAct = "L2"
    case l3BiometricGatedSign = "L3"

    public var id: String { rawValue }

    public var displayLabel: String {
        switch self {
        case .l0Observe: return "L0 Observe"
        case .l1Draft: return "L1 Draft"
        case .l2LocalSafeAct: return "L2 Local Safe Act"
        case .l3BiometricGatedSign: return "L3 Biometric-Gated Sign"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .l0Observe, .l1Draft: return .info
        case .l2LocalSafeAct: return .verified
        case .l3BiometricGatedSign: return .partial
        }
    }
}

/// Local model artifact tracked inside `REQUIREMENTS.json`.
public struct LocalModelArtifact: Equatable, Hashable, Identifiable, Sendable {
    public let id: String
    public let displayName: String
    public let ramMb: Int
    public let kvPrecision: KvCachePrecision
    public let sha256Prefix: String
    public let presenceStatus: String

    public init(
        id: String,
        displayName: String,
        ramMb: Int,
        kvPrecision: KvCachePrecision,
        sha256Prefix: String,
        presenceStatus: String
    ) {
        self.id = id
        self.displayName = displayName
        self.ramMb = ramMb
        self.kvPrecision = kvPrecision
        self.sha256Prefix = sha256Prefix
        self.presenceStatus = presenceStatus
    }
}

/// Typed node inside a `SADG v1` automation DAG.
public struct AutomationNode: Equatable, Hashable, Identifiable, Sendable, CustomStringConvertible {
    public let id: String
    public var title: String
    public var subtitle: String
    public let nodeClass: AutomationNodeClass
    public let variant: AutomationNodeVariant
    public var enabled: Bool
    public var cooldownSeconds: Int
    public var maxRunsPerDay: Int
    public var scheduleExpression: String?
    public var quietHoursWindow: String?
    public let emittedTaint: DataFlowTaintClass
    public var peakRamMb: Int
    public var kvPrecision: KvCachePrecision
    public var maxContextTokens: Int
    public var hasDeterministicFallback: Bool
    public var fallbackDescription: String?
    public var fallbackRamMb: Int
    public let requiredPermissions: [AutomationPermission]
    public let requiredSensor: RequiredHardwareSensor
    public let privilegedSink: Bool
    public let requiresBiometricSign: Bool
    public let reversibleUndo: Bool
    public var cloudEgressBytes: Int
    public var biometricEgressBytes: Int
    public var seedEgressBytes: Int
    public let modelArtifactId: String?
    public let modelSha256Prefix: String?

    public init(
        id: String,
        title: String,
        subtitle: String,
        nodeClass: AutomationNodeClass,
        variant: AutomationNodeVariant,
        enabled: Bool = true,
        cooldownSeconds: Int = 60,
        maxRunsPerDay: Int = 24,
        scheduleExpression: String? = nil,
        quietHoursWindow: String? = nil,
        emittedTaint: DataFlowTaintClass = .trustedLocalVault,
        peakRamMb: Int = 0,
        kvPrecision: KvCachePrecision = .noneDeterministic,
        maxContextTokens: Int = 0,
        hasDeterministicFallback: Bool = true,
        fallbackDescription: String? = nil,
        fallbackRamMb: Int = 0,
        requiredPermissions: [AutomationPermission] = [],
        requiredSensor: RequiredHardwareSensor = .none,
        privilegedSink: Bool = false,
        requiresBiometricSign: Bool = false,
        reversibleUndo: Bool = true,
        cloudEgressBytes: Int = 0,
        biometricEgressBytes: Int = 0,
        seedEgressBytes: Int = 0,
        modelArtifactId: String? = nil,
        modelSha256Prefix: String? = nil
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.nodeClass = nodeClass
        self.variant = variant
        self.enabled = enabled
        self.cooldownSeconds = cooldownSeconds
        self.maxRunsPerDay = maxRunsPerDay
        self.scheduleExpression = scheduleExpression
        self.quietHoursWindow = quietHoursWindow
        self.emittedTaint = emittedTaint
        self.peakRamMb = peakRamMb
        self.kvPrecision = kvPrecision
        self.maxContextTokens = maxContextTokens
        self.hasDeterministicFallback = hasDeterministicFallback
        self.fallbackDescription = fallbackDescription
        self.fallbackRamMb = fallbackRamMb
        self.requiredPermissions = requiredPermissions
        self.requiredSensor = requiredSensor
        self.privilegedSink = privilegedSink
        self.requiresBiometricSign = requiresBiometricSign
        self.reversibleUndo = reversibleUndo
        self.cloudEgressBytes = cloudEgressBytes
        self.biometricEgressBytes = biometricEgressBytes
        self.seedEgressBytes = seedEgressBytes
        self.modelArtifactId = modelArtifactId
        self.modelSha256Prefix = modelSha256Prefix
    }

    /// Redacted summary: never exposes private payloads, keys, or biometric material.
    public var description: String {
        "AutomationNode(id=\(id), class=\(nodeClass.rawValue), enabled=\(enabled), ramMb=\(peakRamMb), egress=\(cloudEgressBytes)B, [REDACTED_SECRETS])"
    }
}

/// Typed, taint-labeled data-flow wire connecting `sourceNodeId -> targetNodeId`.
public struct DataFlowEdge: Equatable, Hashable, Identifiable, Sendable {
    public let id: String
    public let sourceNodeId: String
    public let targetNodeId: String
    public let dataSchema: String
    public let taintClass: DataFlowTaintClass
    public let egressGuarantee: String

    public init(
        id: String,
        sourceNodeId: String,
        targetNodeId: String,
        dataSchema: String,
        taintClass: DataFlowTaintClass,
        egressGuarantee: String = AutomationDataflowTokens.localMemoryOnlyGuarantee
    ) {
        self.id = id
        self.sourceNodeId = sourceNodeId
        self.targetNodeId = targetNodeId
        self.dataSchema = dataSchema
        self.taintClass = taintClass
        self.egressGuarantee = egressGuarantee
    }

    public var wireBadgeText: String {
        "\(dataSchema) · \(taintClass.shortTag)"
    }
}

/// The 4 permanent built-in sovereign automation blueprints (`SADG v1`).
public enum AutomationBlueprintId: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case receiptOcrExpenseVault = "receipt_ocr_expense_vault"
    case migraineBarometerAlert = "migraine_barometer_alert"
    case morningSovereignBriefing = "morning_sovereign_briefing"
    case percolatorTreasuryWatch = "percolator_treasury_watch"

    public var id: String { rawValue }

    public var shortTitle: String {
        switch self {
        case .receiptOcrExpenseVault: return "Receipt OCR"
        case .migraineBarometerAlert: return "Barometer Alert"
        case .morningSovereignBriefing: return "Morning 07:30"
        case .percolatorTreasuryWatch: return "Treasury L3"
        }
    }

    public var fullTitle: String {
        switch self {
        case .receiptOcrExpenseVault: return "Receipt OCR -> Verified Expense Vault"
        case .migraineBarometerAlert: return "Migraine Barometer Drop -> Offline Alert & Log"
        case .morningSovereignBriefing: return "Morning Sovereign Briefing (07:30 HEARTBEAT.md L1)"
        case .percolatorTreasuryWatch: return "Percolator Guarded Treasury Watch (L3 Biometric)"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .receiptOcrExpenseVault: return "doc.text.viewfinder"
        case .migraineBarometerAlert: return "waveform.path.ecg"
        case .morningSovereignBriefing: return "clock.fill"
        case .percolatorTreasuryWatch: return "lock.shield.fill"
        }
    }
}

/// Canonical versioned `GRAPH.json` representation (`SADG v1`).
public struct AutomationDataflowGraph: Equatable, Hashable, Identifiable, Sendable, CustomStringConvertible {
    public let id: String
    public let blueprintId: AutomationBlueprintId
    public var name: String
    public var summary: String
    public var revision: Int
    public let schemaVersion: Int
    public let autonomyTier: AutomationAutonomyTier
    public var isPaused: Bool
    public let isSensitiveWalletFlow: Bool
    public var nodes: [AutomationNode]
    public var edges: [DataFlowEdge]
    public var digestSha256Hex: String

    public init(
        id: String,
        blueprintId: AutomationBlueprintId,
        name: String,
        summary: String,
        revision: Int = 1,
        schemaVersion: Int = AutomationDataflowTokens.schemaVersion,
        autonomyTier: AutomationAutonomyTier,
        isPaused: Bool = false,
        isSensitiveWalletFlow: Bool = false,
        nodes: [AutomationNode],
        edges: [DataFlowEdge],
        digestSha256Hex: String = ""
    ) {
        self.id = id
        self.blueprintId = blueprintId
        self.name = name
        self.summary = summary
        self.revision = revision
        self.schemaVersion = schemaVersion
        self.autonomyTier = autonomyTier
        self.isPaused = isPaused
        self.isSensitiveWalletFlow = isSensitiveWalletFlow
        self.nodes = nodes
        self.edges = edges
        if digestSha256Hex.isEmpty {
            self.digestSha256Hex = AutomationDataflowEngine.computeGraphDigestHex(
                id: id,
                blueprintId: blueprintId,
                name: name,
                revision: revision,
                autonomyTier: autonomyTier,
                isPaused: isPaused,
                isSensitiveWalletFlow: isSensitiveWalletFlow,
                nodes: nodes,
                edges: edges
            )
        } else {
            self.digestSha256Hex = digestSha256Hex
        }
    }

    public var shortDigestPrefix: String {
        String(digestSha256Hex.prefix(12))
    }

    public var description: String {
        "AutomationDataflowGraph(id=\(id), rev=v\(revision), nodes=\(nodes.count), edges=\(edges.count), paused=\(isPaused), sha256=\(shortDigestPrefix), [REDACTED_VAULT_DATA])"
    }
}

// MARK: - 2. Device Presets, Readiness Verdicts & Dry-Run Trace Models

/// 6 selectable real-device hardware presets for live Requirements & Dry-Run simulation.
public enum AutomationDevicePreset: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case iphoneX3Gb = "iphone_x_3gb"
    case compact4GbSe = "compact_4gb_se"
    case tablet4GbNoBaro = "tablet_4gb_no_baro"
    case midrange6Gb = "midrange_6gb"
    case flagship8Gb = "flagship_8gb"
    case android16Avf12Gb = "android_16_avf_12gb"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .iphoneX3Gb: return "iPhone X 3 GB"
        case .compact4GbSe: return "Compact 4 GB SE"
        case .tablet4GbNoBaro: return "4 GB Tablet (No Baro)"
        case .midrange6Gb: return "Midrange 6 GB"
        case .flagship8Gb: return "Flagship 8 GB"
        case .android16Avf12Gb: return "12 GB Android 16 AVF"
        }
    }

    public var totalRamMb: Int {
        switch self {
        case .iphoneX3Gb: return 3072
        case .compact4GbSe: return 4096
        case .tablet4GbNoBaro: return 4096
        case .midrange6Gb: return 6144
        case .flagship8Gb: return 8192
        case .android16Avf12Gb: return 12288
        }
    }

    /// Conservative safe usable local AI memory ceiling (`HWI1`).
    public var usableAiRamMb: Int {
        switch self {
        case .iphoneX3Gb: return 900
        case .compact4GbSe: return 1300
        case .tablet4GbNoBaro: return 1300
        case .midrange6Gb: return 2200
        case .flagship8Gb: return 3200
        case .android16Avf12Gb: return 5400
        }
    }

    public var hasBarometer: Bool {
        self != .tablet4GbNoBaro
    }

    public var hasCamera: Bool { true }
    public var hasNfc: Bool { self != .tablet4GbNoBaro }
    public var hasBiometricEnclave: Bool { true }

    public var sfSymbol: String {
        switch self {
        case .tablet4GbNoBaro: return "ipad"
        default: return "iphone"
        }
    }
}

/// Honest whole-graph readiness verdict (`ADG2` / `HWI1` / Rule 3).
public enum DeviceReadinessVerdict: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case readyNative = "READY_NATIVE"
    case readyWithFallback = "READY_WITH_FALLBACK"
    case requiresPairedLan = "REQUIRES_PAIRED_LAN"
    case blockedMissingRequirement = "BLOCKED_MISSING_REQUIREMENT"

    public var id: String { rawValue }

    public var displayBadge: String {
        switch self {
        case .readyNative: return "READY NATIVE"
        case .readyWithFallback: return "READY WITH FALLBACK"
        case .requiresPairedLan: return "REQUIRES PAIRED LAN"
        case .blockedMissingRequirement: return "BLOCKED MISSING REQ"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .readyNative: return .verified
        case .readyWithFallback: return .partial
        case .requiresPairedLan: return .info
        case .blockedMissingRequirement: return .blocked
        }
    }
}

/// Formal validation violation codes (`ADG1`–`ADG5`).
public enum AutomationGraphViolation: Equatable, Hashable, Sendable {
    case emptyGraph
    case unknownEdgeEndpoint(edgeId: String, nodeId: String)
    case cycleDetected(nodeIds: [String])
    case depthLimitExceeded(actual: Int, maxAllowed: Int)
    case cooldownBelowFloor(nodeId: String, actualSeconds: Int, floorSeconds: Int)
    case forbiddenKvPrecision(nodeId: String, precision: KvCachePrecision)
    case contextBudgetExceeded(nodeId: String, actualTokens: Int, maxTokens: Int)
    case nonZeroEgressViolation(nodeId: String, cloudBytes: Int, biometricBytes: Int, seedBytes: Int)
    case taintFenceBypass(sinkNodeId: String)
    case missingBiometricGateForL3(sinkNodeId: String)

    public var plainMessage: String {
        switch self {
        case .emptyGraph:
            return "ADG1: Automation graph contains zero nodes."
        case let .unknownEdgeEndpoint(edgeId, nodeId):
            return "ADG1: Wire '\(edgeId)' references missing node '\(nodeId)'."
        case let .cycleDetected(nodeIds):
            return "ADG1: Cycle detected involving nodes [\(nodeIds.joined(separator: ", "))]. Infinite trigger loops are forbidden."
        case let .depthLimitExceeded(actual, maxAllowed):
            return "ADG1: Graph depth \(actual) exceeds maximum \(maxAllowed) hops."
        case let .cooldownBelowFloor(nodeId, actual, floor):
            return "ADG1: Trigger '\(nodeId)' cooldown \(actual)s is below the \(floor)s safety floor."
        case let .forbiddenKvPrecision(nodeId, precision):
            return "ADG2: Processor '\(nodeId)' uses forbidden KV precision \(precision.rawValue). Only 4-bit GSQ / TurboQuant KV is permitted."
        case let .contextBudgetExceeded(nodeId, actual, maxTokens):
            return "ADG2: Processor '\(nodeId)' context \(actual) tokens exceeds \(maxTokens) cap."
        case let .nonZeroEgressViolation(nodeId, cloud, bio, seed):
            return "ADG3: Node '\(nodeId)' violates zero-egress lock (cloud=\(cloud) B, bio=\(bio) B, seed=\(seed) B)."
        case let .taintFenceBypass(sinkNodeId):
            return "ADG3: Untrusted trigger reaches privileged sink '\(sinkNodeId)' without an enabled Taint Quarantine or Biometric Guard."
        case let .missingBiometricGateForL3(sinkNodeId):
            return "ADG5: L3 biometric sink '\(sinkNodeId)' lacks an enabled swpoh1 Human Biometric Approval gate on every incoming path."
        }
    }
}

public struct AutomationGraphValidationReport: Equatable, Hashable, Sendable {
    public let topologicalOrder: [String]
    public let maxDepth: Int
    public let violations: [AutomationGraphViolation]

    public var isValid: Bool { violations.isEmpty }
    public var hasCycle: Bool {
        violations.contains {
            if case .cycleDetected = $0 { return true }
            return false
        }
    }
    public var hasTaintFenceViolation: Bool {
        violations.contains {
            if case .taintFenceBypass = $0 { return true }
            return false
        }
    }
    public var hasForbiddenKvViolation: Bool {
        violations.contains {
            if case .forbiddenKvPrecision = $0 { return true }
            return false
        }
    }
}

/// Deterministic `REQUIREMENTS.json` rollup across all reachable nodes (`ADG2`).
public struct AutomationRequirementsManifest: Equatable, Hashable, Sendable {
    public let graphId: String
    public let graphRevision: Int
    public let graphDigestSha256Hex: String
    public let peakRamMb: Int
    public let fallbackPeakRamMb: Int
    public let deviceUsableAiRamMb: Int
    public let requiredModels: [LocalModelArtifact]
    public let kvPrecisionLockSummary: String
    public let allKvPrecisionsValid: Bool
    public let permissions: [PermissionRequirementEntry]
    public let cooldownFloorSeconds: Int
    public let maxRunsPerDay: Int
    public let quietHoursLabel: String
    public let autoDownshiftPolicySummary: String
    public let cloudEgressBytes: Int
    public let biometricEgressBytes: Int
    public let seedEgressBytes: Int
    public let autonomyTier: AutomationAutonomyTier
    public let reversibleUndoGuaranteed: Bool
    public let downshiftedNodeIds: [String]
    public let missingRequirements: [String]
    public let verdict: DeviceReadinessVerdict
    public let verdictHeadline: String
    public let verdictExplanation: String
}

/// Dry-run packet tracer status per node, wire, and overall simulation.
public enum DryRunStepStatus: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case pass = "PASS"
    case fallbackDownshift = "FALLBACK_DOWNSHIFT"
    case blockedFailClosed = "BLOCKED_FAIL_CLOSED"

    public var id: String { rawValue }

    public var displayBadge: String {
        switch self {
        case .pass: return "PASS"
        case .fallbackDownshift: return "FALLBACK DOWNSHIFT"
        case .blockedFailClosed: return "BLOCKED FAIL-CLOSED"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .pass: return .verified
        case .fallbackDownshift: return .partial
        case .blockedFailClosed: return .blocked
        }
    }

    public var sfSymbol: String {
        switch self {
        case .pass: return "checkmark.circle.fill"
        case .fallbackDownshift: return "exclamationmark.triangle.fill"
        case .blockedFailClosed: return "xmark.octagon.fill"
        }
    }
}

/// Configurable live stress & device simulation toggles.
public struct DryRunSimulationConfig: Equatable, Hashable, Sendable {
    public var devicePreset: AutomationDevicePreset
    public var lowBattery12PctUnplugged: Bool
    public var thermalT2Severe: Bool
    public var injectUntrustedPromptAttack: Bool
    public var biometricApproved: Bool
    public var deniedPermissions: Set<AutomationPermission>

    public init(
        devicePreset: AutomationDevicePreset = .flagship8Gb,
        lowBattery12PctUnplugged: Bool = false,
        thermalT2Severe: Bool = false,
        injectUntrustedPromptAttack: Bool = false,
        biometricApproved: Bool = false,
        deniedPermissions: Set<AutomationPermission> = []
    ) {
        self.devicePreset = devicePreset
        self.lowBattery12PctUnplugged = lowBattery12PctUnplugged
        self.thermalT2Severe = thermalT2Severe
        self.injectUntrustedPromptAttack = injectUntrustedPromptAttack
        self.biometricApproved = biometricApproved
        self.deniedPermissions = deniedPermissions
    }

    public var effectiveBatteryPct: Int { lowBattery12PctUnplugged ? 12 : 82 }
    public var effectivePluggedIn: Bool { false }
    public var effectiveThermalState: Int { thermalT2Severe ? 2 : 0 }
}

public struct DryRunNodeTrace: Equatable, Hashable, Identifiable, Sendable {
    public let nodeId: String
    public let status: DryRunStepStatus
    public let reason: String
    public let effectiveRamMb: Int
    public let effectiveTaint: DataFlowTaintClass

    public var id: String { nodeId }
}

public struct DryRunEdgeTrace: Equatable, Hashable, Identifiable, Sendable {
    public let edgeId: String
    public let status: DryRunStepStatus
    public let packetLabel: String

    public var id: String { edgeId }
}

public struct DryRunTraceReport: Equatable, Hashable, Sendable {
    public let overallStatus: DryRunStepStatus
    public let readinessVerdict: DeviceReadinessVerdict
    public let nodeTraces: [DryRunNodeTrace]
    public let edgeTraces: [DryRunEdgeTrace]
    public let ambientCloudEgressBytes: Int
    public let biometricEgressBytes: Int
    public let seedEgressBytes: Int
    public let mutationsPerformed: Int
    public let headline: String
    public let summary: String

    public func trace(forNodeId nodeId: String) -> DryRunNodeTrace? {
        nodeTraces.first(where: { $0.nodeId == nodeId })
    }

    public func trace(forEdgeId edgeId: String) -> DryRunEdgeTrace? {
        edgeTraces.first(where: { $0.edgeId == edgeId })
    }
}

// MARK: - 3. Permanent Built-In Blueprints & Deterministic Engine (1:1 Kotlin Parity)

public enum AutomationDataflowEngine {

    public static func sha256Hex(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func computeGraphDigestHex(
        id: String,
        blueprintId: AutomationBlueprintId,
        name: String,
        revision: Int,
        autonomyTier: AutomationAutonomyTier,
        isPaused: Bool,
        isSensitiveWalletFlow: Bool,
        nodes: [AutomationNode],
        edges: [DataFlowEdge]
    ) -> String {
        let nodesSerialized = nodes.map { n in
            "\(n.id):\(n.nodeClass.rawValue):\(n.variant.rawValue):en=\(n.enabled ? 1 : 0):cd=\(n.cooldownSeconds):mr=\(n.maxRunsPerDay):taint=\(n.emittedTaint.rawValue):ram=\(n.peakRamMb):kv=\(n.kvPrecision.rawValue):ctx=\(n.maxContextTokens):fb=\(n.hasDeterministicFallback ? 1 : 0):fbram=\(n.fallbackRamMb):priv=\(n.privilegedSink ? 1 : 0):bio=\(n.requiresBiometricSign ? 1 : 0):ce=\(n.cloudEgressBytes):be=\(n.biometricEgressBytes):se=\(n.seedEgressBytes)"
        }.joined(separator: ";")
        let edgesSerialized = edges.map { e in
            "\(e.id):\(e.sourceNodeId)->\(e.targetNodeId):\(e.dataSchema):\(e.taintClass.rawValue)"
        }.joined(separator: ";")
        let payload = "sadg_v1|\(id)|\(blueprintId.rawValue)|\(name)|rev=\(revision)|autonomy=\(autonomyTier.rawValue)|paused=\(isPaused ? 1 : 0)|sensitive=\(isSensitiveWalletFlow ? 1 : 0)|nodes=[\(nodesSerialized)]|edges=[\(edgesSerialized)]"
        return sha256Hex(payload)
    }

    public static func recomputeDigest(_ graph: AutomationDataflowGraph) -> AutomationDataflowGraph {
        var copy = graph
        copy.digestSha256Hex = computeGraphDigestHex(
            id: copy.id,
            blueprintId: copy.blueprintId,
            name: copy.name,
            revision: copy.revision,
            autonomyTier: copy.autonomyTier,
            isPaused: copy.isPaused,
            isSensitiveWalletFlow: copy.isSensitiveWalletFlow,
            nodes: copy.nodes,
            edges: copy.edges
        )
        return copy
    }

    // MARK: - 4 Permanent Built-In Blueprints

    public static func builtInBlueprints() -> [AutomationDataflowGraph] {
        [
            makeReceiptOcrBlueprint(),
            makeMigraineBarometerBlueprint(),
            makeMorningBriefingBlueprint(),
            makePercolatorTreasuryBlueprint(),
        ]
    }

    public static func blueprint(for id: AutomationBlueprintId) -> AutomationDataflowGraph {
        switch id {
        case .receiptOcrExpenseVault: return makeReceiptOcrBlueprint()
        case .migraineBarometerAlert: return makeMigraineBarometerBlueprint()
        case .morningSovereignBriefing: return makeMorningBriefingBlueprint()
        case .percolatorTreasuryWatch: return makePercolatorTreasuryBlueprint()
        }
    }

    private static func makeReceiptOcrBlueprint() -> AutomationDataflowGraph {
        let nodes: [AutomationNode] = [
            AutomationNode(
                id: "t_receipt_ocr",
                title: "Receipt OCR Captured",
                subtitle: "Fires when local camera or scanner saves a receipt image.",
                nodeClass: .trigger,
                variant: .dataChange,
                cooldownSeconds: 60,
                maxRunsPerDay: 60,
                scheduleExpression: "on-ocr-capture",
                quietHoursWindow: "Always Active (User-Initiated)",
                emittedTaint: .untrustedSensorOrOcr,
                requiredPermissions: [.cameraAndLocalOcr],
                requiredSensor: .camera
            ),
            AutomationNode(
                id: "g_taint_quarantine",
                title: "Taint Quarantine & Review Fence",
                subtitle: "Strips <UNTRUSTED_VISION_OCR> prompt injections before ETL or vault writes.",
                nodeClass: .guardNode,
                variant: .taintSanitizerFence,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "g_resource_gate",
                title: "RAM, Battery & Thermal Gate",
                subtitle: "HWI1 guard: downshifts heavy vision model if < 3,600 MB RAM, < 15% battery, or Thermal T2.",
                nodeClass: .guardNode,
                variant: .resourceThermalBatteryGate,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "p_vision_ocr",
                title: "MedGemma-2-E4B Local Vision",
                subtitle: "Extracts receipt line items offline under TurboQuant 4-bit KV lock.",
                nodeClass: .processor,
                variant: .tier3LocalVision,
                emittedTaint: .sanitizedHumanReviewed,
                peakRamMb: 3600,
                kvPrecision: .turboQuantK3V2,
                maxContextTokens: 512,
                hasDeterministicFallback: true,
                fallbackDescription: "Auto-downshifts to <50 ms Apple Vision / ML Kit OCR (0 MB LLM overhead).",
                fallbackRamMb: 0,
                modelArtifactId: "medgemma-2-e4b-tq-k3v2",
                modelSha256Prefix: "8b3c14d9e20a"
            ),
            AutomationNode(
                id: "p_si_etl",
                title: "Deterministic SI / ISO-4217 ETL",
                subtitle: "Pure-Rust integer-cent conservation verifier & SHA-256 deduplication (0 MB).",
                nodeClass: .processor,
                variant: .deterministicEtl,
                emittedTaint: .trustedLocalVault,
                peakRamMb: 0,
                kvPrecision: .noneDeterministic,
                maxContextTokens: 0,
                hasDeterministicFallback: true,
                fallbackDescription: "Deterministic Rust ETL runs natively at 0 MB overhead.",
                fallbackRamMb: 0
            ),
            AutomationNode(
                id: "p_fg270m",
                title: "FunctionGemma-270M Categorizer",
                subtitle: "GBNF-constrained merchant category tagger under 4-bit GSQ KV lock (320 MB).",
                nodeClass: .processor,
                variant: .tier1VoiceRouter,
                emittedTaint: .trustedLocalVault,
                peakRamMb: 320,
                kvPrecision: .gsqQ4_0,
                maxContextTokens: 384,
                hasDeterministicFallback: true,
                fallbackDescription: "Auto-downshifts to deterministic local merchant rule table (0 MB).",
                fallbackRamMb: 0,
                modelArtifactId: "functiongemma-270m-gsq-q4",
                modelSha256Prefix: "4f21a90c71b8"
            ),
            AutomationNode(
                id: "s_expense_vault",
                title: "Encrypted Expense Vault & CANONICAL.md",
                subtitle: "AES-256-GCM atomic write with instant 1-tap Undo vN -> vN-1.",
                nodeClass: .sink,
                variant: .encryptedVaultWrite,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.encryptedVaultStorage],
                privilegedSink: true,
                reversibleUndo: true
            ),
            AutomationNode(
                id: "s_expense_ui",
                title: "Expense Vault Micro-App KPI",
                subtitle: "Refreshes local monthly spend totals inside the full-pixel canvas.",
                nodeClass: .sink,
                variant: .microAppUiSurface,
                emittedTaint: .trustedLocalVault,
                privilegedSink: false,
                reversibleUndo: true
            ),
        ]
        let edges: [DataFlowEdge] = [
            DataFlowEdge(id: "e_rcpt_1", sourceNodeId: "t_receipt_ocr", targetNodeId: "g_taint_quarantine", dataSchema: "ReceiptRawText", taintClass: .untrustedSensorOrOcr),
            DataFlowEdge(id: "e_rcpt_2", sourceNodeId: "g_taint_quarantine", targetNodeId: "g_resource_gate", dataSchema: "ReceiptVerified", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_rcpt_3", sourceNodeId: "g_resource_gate", targetNodeId: "p_vision_ocr", dataSchema: "GuardedScanFrame", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_rcpt_4", sourceNodeId: "p_vision_ocr", targetNodeId: "p_si_etl", dataSchema: "ReceiptLineItemsJson", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_rcpt_5", sourceNodeId: "p_si_etl", targetNodeId: "p_fg270m", dataSchema: "NormalizedExpenseRow", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_rcpt_6", sourceNodeId: "p_fg270m", targetNodeId: "s_expense_vault", dataSchema: "CategorizedPatch", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_rcpt_7", sourceNodeId: "p_fg270m", targetNodeId: "s_expense_ui", dataSchema: "UiPatchV5", taintClass: .trustedLocalVault),
        ]
        return AutomationDataflowGraph(
            id: "graph_receipt_ocr_vault",
            blueprintId: .receiptOcrExpenseVault,
            name: AutomationBlueprintId.receiptOcrExpenseVault.fullTitle,
            summary: "Quarantines untrusted OCR text, checks integer-cent math offline, and commits to Encrypted Expense Vault with 0\u{00A0}B cloud egress.",
            revision: 1,
            autonomyTier: .l2LocalSafeAct,
            isPaused: false,
            isSensitiveWalletFlow: false,
            nodes: nodes,
            edges: edges
        )
    }

    private static func makeMigraineBarometerBlueprint() -> AutomationDataflowGraph {
        let nodes: [AutomationNode] = [
            AutomationNode(
                id: "t_baro_drop",
                title: "Barometer Drop (>= 5 hPa / 3h)",
                subtitle: "Hardware pressure sensor trigger with 900s cooldown floor.",
                nodeClass: .trigger,
                variant: .sensorEvent,
                cooldownSeconds: 900,
                maxRunsPerDay: 12,
                scheduleExpression: "sensor:barometric_delta",
                quietHoursWindow: "Always Active (Health Alert)",
                emittedTaint: .untrustedSensorOrOcr,
                requiredPermissions: [.localBarometerSensor],
                requiredSensor: .barometer
            ),
            AutomationNode(
                id: "g_baro_fence",
                title: "Sensor Range & Taint Fence",
                subtitle: "Bounds pressure deltas to 870..1085 hPa and sanitizes sensor packets.",
                nodeClass: .guardNode,
                variant: .taintSanitizerFence,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "g_baro_airlock",
                title: "Zero-Egress Health Airlock",
                subtitle: "Enforces 0\u{00A0}B cloud transmission for local symptom & pressure telemetry.",
                nodeClass: .guardNode,
                variant: .zeroEgressAirlock,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "p_baro_etl",
                title: "Deterministic Pressure Slope ETL",
                subtitle: "Computes 3-hour barometric drop severity with 0 MB AI overhead.",
                nodeClass: .processor,
                variant: .deterministicEtl,
                emittedTaint: .trustedLocalVault,
                peakRamMb: 0,
                kvPrecision: .noneDeterministic,
                maxContextTokens: 0,
                hasDeterministicFallback: true,
                fallbackDescription: "Pure deterministic sensor math (0 MB RAM).",
                fallbackRamMb: 0
            ),
            AutomationNode(
                id: "s_migraine_log",
                title: "Encrypted Migraine Vault Log",
                subtitle: "Appends timestamped pressure drop row with 1-tap Undo.",
                nodeClass: .sink,
                variant: .encryptedVaultWrite,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.encryptedVaultStorage],
                privilegedSink: true,
                reversibleUndo: true
            ),
            AutomationNode(
                id: "s_migraine_alert",
                title: "Offline Migraine Alert & Activity",
                subtitle: "Surfaces local hydration & preventive care alert with 0\u{00A0}B cloud push.",
                nodeClass: .sink,
                variant: .localNotificationOrLiveActivity,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.localNotifications],
                privilegedSink: false,
                reversibleUndo: true
            ),
        ]
        let edges: [DataFlowEdge] = [
            DataFlowEdge(id: "e_baro_1", sourceNodeId: "t_baro_drop", targetNodeId: "g_baro_fence", dataSchema: "BarometerReadingHpa", taintClass: .untrustedSensorOrOcr),
            DataFlowEdge(id: "e_baro_2", sourceNodeId: "g_baro_fence", targetNodeId: "g_baro_airlock", dataSchema: "ValidatedPressureDelta", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_baro_3", sourceNodeId: "g_baro_airlock", targetNodeId: "p_baro_etl", dataSchema: "AirlockedSensorBatch", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_baro_4", sourceNodeId: "p_baro_etl", targetNodeId: "s_migraine_log", dataSchema: "MigraineEventRow", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_baro_5", sourceNodeId: "p_baro_etl", targetNodeId: "s_migraine_alert", dataSchema: "OfflineAlertCard", taintClass: .trustedLocalVault),
        ]
        return AutomationDataflowGraph(
            id: "graph_migraine_barometer",
            blueprintId: .migraineBarometerAlert,
            name: AutomationBlueprintId.migraineBarometerAlert.fullTitle,
            summary: "Detects sudden barometric drops offline with 0 MB LLM overhead and honestly blocks on hardware lacking a barometer.",
            revision: 1,
            autonomyTier: .l1Draft,
            isPaused: false,
            isSensitiveWalletFlow: false,
            nodes: nodes,
            edges: edges
        )
    }

    private static func makeMorningBriefingBlueprint() -> AutomationDataflowGraph {
        let nodes: [AutomationNode] = [
            AutomationNode(
                id: "t_cron_0730",
                title: "Daily 07:30 Cron (HEARTBEAT.md)",
                subtitle: "Scheduled local morning pulse obeying quiet hours 22:00-06:30.",
                nodeClass: .trigger,
                variant: .timeCron,
                cooldownSeconds: 3600,
                maxRunsPerDay: 1,
                scheduleExpression: "30 7 * * *",
                quietHoursWindow: "22:00-06:30",
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.backgroundLocalSchedule],
                requiredSensor: .none
            ),
            AutomationNode(
                id: "g_morning_resource",
                title: "Battery >= 15% & Thermal < T2 Gate",
                subtitle: "Auto-downshifts LFM3-1.7B when unplugged < 15% battery or Thermal T2 Severe.",
                nodeClass: .guardNode,
                variant: .resourceThermalBatteryGate,
                emittedTaint: .trustedLocalVault
            ),
            AutomationNode(
                id: "p_vault_rollup",
                title: "Zero-Token Vault Delta Prefilter",
                subtitle: "Skips LLM execution at 0 mW when zero vault records changed overnight.",
                nodeClass: .processor,
                variant: .deterministicEtl,
                emittedTaint: .trustedLocalVault,
                peakRamMb: 0,
                kvPrecision: .noneDeterministic,
                maxContextTokens: 0,
                hasDeterministicFallback: true,
                fallbackDescription: "Deterministic prefilter (0 MB RAM).",
                fallbackRamMb: 0
            ),
            AutomationNode(
                id: "p_lfm3_briefing",
                title: "LFM3-1.7B-GSQ Briefing Synthesizer",
                subtitle: "Drafts concise offline morning briefing under TurboQuant 4-bit KV lock (1,450 MB).",
                nodeClass: .processor,
                variant: .tier2LocalCoderThinker,
                emittedTaint: .trustedLocalVault,
                peakRamMb: 1450,
                kvPrecision: .turboQuantK3V2,
                maxContextTokens: 600,
                hasDeterministicFallback: true,
                fallbackDescription: "Auto-downshifts to FunctionGemma-270M + Markdown digest template (320 MB).",
                fallbackRamMb: 320,
                modelArtifactId: "lfm3-1.7b-gsq-tq-k3v2",
                modelSha256Prefix: "7e92c401ab55"
            ),
            AutomationNode(
                id: "s_morning_md",
                title: "Sync MORNING_BRIEFING.md",
                subtitle: "Writes reversible local Markdown summary inside encrypted workspace.",
                nodeClass: .sink,
                variant: .canonicalMarkdownSync,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.encryptedVaultStorage],
                privilegedSink: false,
                reversibleUndo: true
            ),
            AutomationNode(
                id: "s_morning_notify",
                title: "Quiet Morning Pulse Card",
                subtitle: "Displays local L1 draft card on Home canvas with 0\u{00A0}B cloud egress.",
                nodeClass: .sink,
                variant: .localNotificationOrLiveActivity,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.localNotifications],
                privilegedSink: false,
                reversibleUndo: true
            ),
        ]
        let edges: [DataFlowEdge] = [
            DataFlowEdge(id: "e_morn_1", sourceNodeId: "t_cron_0730", targetNodeId: "g_morning_resource", dataSchema: "HeartbeatTickL1", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_morn_2", sourceNodeId: "g_morning_resource", targetNodeId: "p_vault_rollup", dataSchema: "ResourceClearance", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_morn_3", sourceNodeId: "p_vault_rollup", targetNodeId: "p_lfm3_briefing", dataSchema: "VaultDeltaDigest", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_morn_4", sourceNodeId: "p_lfm3_briefing", targetNodeId: "s_morning_md", dataSchema: "BriefingDraftMd", taintClass: .trustedLocalVault),
            DataFlowEdge(id: "e_morn_5", sourceNodeId: "p_lfm3_briefing", targetNodeId: "s_morning_notify", dataSchema: "PulseCardSummary", taintClass: .trustedLocalVault),
        ]
        return AutomationDataflowGraph(
            id: "graph_morning_briefing",
            blueprintId: .morningSovereignBriefing,
            name: AutomationBlueprintId.morningSovereignBriefing.fullTitle,
            summary: "Compiles overnight encrypted vault deltas at 07:30 with LFM3-1.7B 4-bit KV and auto-downshifts on 3–4 GB phones or < 15% battery.",
            revision: 1,
            autonomyTier: .l1Draft,
            isPaused: false,
            isSensitiveWalletFlow: false,
            nodes: nodes,
            edges: edges
        )
    }

    private static func makePercolatorTreasuryBlueprint() -> AutomationDataflowGraph {
        let nodes: [AutomationNode] = [
            AutomationNode(
                id: "t_treasury_pulse",
                title: "Treasury Watch Pulse (15m)",
                subtitle: "Periodic local balance & quote drift check with 900s cooldown floor.",
                nodeClass: .trigger,
                variant: .heartbeatPulse,
                cooldownSeconds: 900,
                maxRunsPerDay: 96,
                scheduleExpression: "*/15 * * * *",
                quietHoursWindow: "23:00-07:00",
                emittedTaint: .untrustedSensorOrOcr,
                requiredPermissions: [.backgroundLocalSchedule],
                requiredSensor: .biometricEnclave
            ),
            AutomationNode(
                id: "g_percolator_taint",
                title: "Oracle Feed Taint Quarantine",
                subtitle: "Isolates external quote strings against prompt or address injection.",
                nodeClass: .guardNode,
                variant: .taintSanitizerFence,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "g_percolator_safety",
                title: "Percolator Conservation & Recipient Guard",
                subtitle: "Verifies exact conservation, allowlisted recipient, and oracle freshness.",
                nodeClass: .guardNode,
                variant: .percolatorSafetyGuard,
                emittedTaint: .sanitizedHumanReviewed
            ),
            AutomationNode(
                id: "p_treasury_etl",
                title: "Deterministic Risk & Limit Calculator",
                subtitle: "Exact integer arithmetic position audit with 0 MB LLM overhead.",
                nodeClass: .processor,
                variant: .deterministicEtl,
                emittedTaint: .sanitizedHumanReviewed,
                peakRamMb: 0,
                kvPrecision: .noneDeterministic,
                maxContextTokens: 0,
                hasDeterministicFallback: true,
                fallbackDescription: "Deterministic integer-math Percolator engine (0 MB RAM).",
                fallbackRamMb: 0
            ),
            AutomationNode(
                id: "g_biometric_swpoh1",
                title: "Mandatory swpoh1 Biometric Approval",
                subtitle: "ADG5: blocks ALL headless L3 execution. Requires fresh Face ID / StrongBox tap (0\u{00A0}B biometric egress).",
                nodeClass: .guardNode,
                variant: .humanBiometricApproval,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.faceIdBiometricConfirmation],
                requiredSensor: .biometricEnclave,
                requiresBiometricSign: true
            ),
            AutomationNode(
                id: "s_treasury_airlock",
                title: "Human-Signed PQ Treasury Proposal",
                subtitle: "ML-DSA-65 signed proposal preview; 0\u{00A0}B seed egress and 0\u{00A0}B biometric egress.",
                nodeClass: .sink,
                variant: .airlockExportPreview,
                emittedTaint: .trustedLocalVault,
                requiredPermissions: [.faceIdBiometricConfirmation, .encryptedVaultStorage],
                requiredSensor: .biometricEnclave,
                privilegedSink: true,
                requiresBiometricSign: true,
                reversibleUndo: true
            ),
        ]
        let edges: [DataFlowEdge] = [
            DataFlowEdge(id: "e_perc_1", sourceNodeId: "t_treasury_pulse", targetNodeId: "g_percolator_taint", dataSchema: "OracleQuoteSnapshot", taintClass: .untrustedSensorOrOcr),
            DataFlowEdge(id: "e_perc_2", sourceNodeId: "g_percolator_taint", targetNodeId: "g_percolator_safety", dataSchema: "SanitizedOracleQuote", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_perc_3", sourceNodeId: "g_percolator_safety", targetNodeId: "p_treasury_etl", dataSchema: "ConservationCheckedQuote", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_perc_4", sourceNodeId: "p_treasury_etl", targetNodeId: "g_biometric_swpoh1", dataSchema: "TreasuryActionProposal", taintClass: .sanitizedHumanReviewed),
            DataFlowEdge(id: "e_perc_5", sourceNodeId: "g_biometric_swpoh1", targetNodeId: "s_treasury_airlock", dataSchema: "SignedPqSummary", taintClass: .trustedLocalVault),
        ]
        return AutomationDataflowGraph(
            id: "graph_percolator_treasury_l3",
            blueprintId: .percolatorTreasuryWatch,
            name: AutomationBlueprintId.percolatorTreasuryWatch.fullTitle,
            summary: "Watches treasury thresholds deterministically and hard-blocks headless L3 signing until live swpoh1 biometric confirmation.",
            revision: 1,
            autonomyTier: .l3BiometricGatedSign,
            isPaused: false,
            isSensitiveWalletFlow: true,
            nodes: nodes,
            edges: edges
        )
    }

    // MARK: - Kahn Cycle Detection, Depth <= 8, Cooldown >= 60s, KV Lock & Taint-Fence Verifier (ADG1-ADG5)

    public static func validateGraph(_ graph: AutomationDataflowGraph) -> AutomationGraphValidationReport {
        var violations: [AutomationGraphViolation] = []
        if graph.nodes.isEmpty {
            return AutomationGraphValidationReport(topologicalOrder: [], maxDepth: 0, violations: [.emptyGraph])
        }

        let nodeById = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, $0) })
        var inDegree: [String: Int] = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, 0) })
        var adjacency: [String: [DataFlowEdge]] = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, []) })

        for edge in graph.edges {
            if nodeById[edge.sourceNodeId] == nil {
                violations.append(.unknownEdgeEndpoint(edgeId: edge.id, nodeId: edge.sourceNodeId))
                continue
            }
            if nodeById[edge.targetNodeId] == nil {
                violations.append(.unknownEdgeEndpoint(edgeId: edge.id, nodeId: edge.targetNodeId))
                continue
            }
            adjacency[edge.sourceNodeId, default: []].append(edge)
            inDegree[edge.targetNodeId, default: 0] += 1
        }

        // Deterministic Kahn's topological sort (tie-broken lexicographically by node ID)
        var readyQueue = inDegree.filter { $0.value == 0 }.map(\.key).sorted()
        var topoOrder: [String] = []
        var remainingInDegree = inDegree

        while !readyQueue.isEmpty {
            let current = readyQueue.removeFirst()
            topoOrder.append(current)
            let outgoing = (adjacency[current] ?? []).sorted { $0.targetNodeId < $1.targetNodeId }
            for edge in outgoing {
                let next = edge.targetNodeId
                remainingInDegree[next] = (remainingInDegree[next] ?? 1) - 1
                if remainingInDegree[next] == 0 {
                    readyQueue.append(next)
                    readyQueue.sort()
                }
            }
        }

        if topoOrder.count < graph.nodes.count {
            let cycleNodes = graph.nodes.map(\.id).filter { !topoOrder.contains($0) }.sorted()
            violations.append(.cycleDetected(nodeIds: cycleNodes))
        }

        // Longest path depth (in edges) on DAG portion
        var depthByNode: [String: Int] = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, 0) })
        for nodeId in topoOrder {
            let baseDepth = depthByNode[nodeId] ?? 0
            for edge in adjacency[nodeId] ?? [] {
                let candidate = baseDepth + 1
                if candidate > (depthByNode[edge.targetNodeId] ?? 0) {
                    depthByNode[edge.targetNodeId] = candidate
                }
            }
        }
        let maxDepth = depthByNode.values.max() ?? 0
        if maxDepth > AutomationDataflowTokens.maxGraphDepth {
            violations.append(.depthLimitExceeded(actual: maxDepth, maxAllowed: AutomationDataflowTokens.maxGraphDepth))
        }

        // Per-node checks: ADG1 cooldown >= 60s, ADG2 4-bit KV lock + context <= 600, ADG3 0 B egress
        for node in graph.nodes {
            if node.nodeClass == .trigger && node.cooldownSeconds < AutomationDataflowTokens.minCooldownSeconds {
                violations.append(
                    .cooldownBelowFloor(
                        nodeId: node.id,
                        actualSeconds: node.cooldownSeconds,
                        floorSeconds: AutomationDataflowTokens.minCooldownSeconds
                    )
                )
            }
            if !node.kvPrecision.isAllowed4BitLocked {
                violations.append(.forbiddenKvPrecision(nodeId: node.id, precision: node.kvPrecision))
            }
            if node.maxContextTokens > AutomationDataflowTokens.maxContextTokens {
                violations.append(
                    .contextBudgetExceeded(
                        nodeId: node.id,
                        actualTokens: node.maxContextTokens,
                        maxTokens: AutomationDataflowTokens.maxContextTokens
                    )
                )
            }
            if node.cloudEgressBytes != 0 || node.biometricEgressBytes != 0 || node.seedEgressBytes != 0 {
                violations.append(
                    .nonZeroEgressViolation(
                        nodeId: node.id,
                        cloudBytes: node.cloudEgressBytes,
                        biometricBytes: node.biometricEgressBytes,
                        seedBytes: node.seedEgressBytes
                    )
                )
            }
        }

        // ADG3: Taint-fence closure over DAG paths
        // Track whether ANY incoming path reaches a node while STILL carrying unsanitized untrusted taint.
        var reachableWithUntrustedTaint: [String: Bool] = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, false) })
        for node in graph.nodes where node.nodeClass == .trigger && node.enabled && node.emittedTaint.isUntrusted {
            reachableWithUntrustedTaint[node.id] = true
        }
        for nodeId in topoOrder {
            guard let node = nodeById[nodeId] else { continue }
            var carriesTaint = reachableWithUntrustedTaint[nodeId] ?? false
            // Enabled TaintSanitizerFence or HumanBiometricApproval clears untrusted taint on this path
            if node.enabled && (node.variant == .taintSanitizerFence || node.variant == .humanBiometricApproval) {
                carriesTaint = false
            }
            for edge in adjacency[nodeId] ?? [] {
                let edgeIntroducesTaint = (node.nodeClass == .trigger && edge.taintClass.isUntrusted)
                if carriesTaint || edgeIntroducesTaint {
                    reachableWithUntrustedTaint[edge.targetNodeId] = true
                }
            }
        }
        for node in graph.nodes where node.nodeClass == .sink && node.privilegedSink && node.enabled {
            if reachableWithUntrustedTaint[node.id] == true {
                violations.append(.taintFenceBypass(sinkNodeId: node.id))
            }
        }

        // ADG5: L3 biometric gate presence on EVERY trigger->L3-sink path
        var reachableWithoutBiometric: [String: Bool] = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, false) })
        for node in graph.nodes where node.nodeClass == .trigger && node.enabled {
            reachableWithoutBiometric[node.id] = true
        }
        for nodeId in topoOrder {
            guard let node = nodeById[nodeId] else { continue }
            var unapprovedPath = reachableWithoutBiometric[nodeId] ?? false
            if node.enabled && node.variant == .humanBiometricApproval {
                unapprovedPath = false
            }
            if unapprovedPath {
                for edge in adjacency[nodeId] ?? [] {
                    reachableWithoutBiometric[edge.targetNodeId] = true
                }
            }
        }
        for node in graph.nodes where node.nodeClass == .sink && node.enabled && (node.requiresBiometricSign || graph.autonomyTier == .l3BiometricGatedSign) {
            if reachableWithoutBiometric[node.id] == true {
                violations.append(.missingBiometricGateForL3(sinkNodeId: node.id))
            }
        }

        return AutomationGraphValidationReport(
            topologicalOrder: topoOrder,
            maxDepth: maxDepth,
            violations: violations
        )
    }

    // MARK: - Deterministic Requirements Rollup (`REQUIREMENTS.json`, ADG2)

    public static func computeRequirements(
        graph: AutomationDataflowGraph,
        config: DryRunSimulationConfig
    ) -> AutomationRequirementsManifest {
        let device = config.devicePreset
        let validation = validateGraph(graph)
        let enabledNodes = graph.nodes.filter(\.enabled)

        let peakRamMb = enabledNodes.map(\.peakRamMb).max() ?? 0
        let fallbackPeakRamMb = enabledNodes.map { n in
            n.hasDeterministicFallback ? n.fallbackRamMb : n.peakRamMb
        }.max() ?? 0

        // Deduplicated local model artifacts
        var seenModelIds = Set<String>()
        var requiredModels: [LocalModelArtifact] = []
        for node in enabledNodes where node.peakRamMb > 0 {
            let modelId = node.modelArtifactId ?? node.variant.rawValue
            if seenModelIds.insert(modelId).inserted {
                let installed = (node.variant == .tier1VoiceRouter) || (device.usableAiRamMb >= node.peakRamMb && device.totalRamMb >= 8192)
                requiredModels.append(
                    LocalModelArtifact(
                        id: modelId,
                        displayName: node.variant.plainLabel,
                        ramMb: node.peakRamMb,
                        kvPrecision: node.kvPrecision,
                        sha256Prefix: node.modelSha256Prefix ?? sha256Hex(modelId).prefix(12).description,
                        presenceStatus: installed ? "INSTALLED" : "OPT-IN WI-FI FETCH"
                    )
                )
            }
        }

        // Plain-language permissions rollup (zero snake_case)
        var permSet = Set<AutomationPermission>()
        for node in enabledNodes {
            for perm in node.requiredPermissions {
                permSet.insert(perm)
            }
        }
        let sortedPerms = permSet.sorted { $0.sortRank < $1.sortRank }
        var permissionEntries: [PermissionRequirementEntry] = []
        var missingRequirements: [String] = []

        for perm in sortedPerms {
            let status: PermissionGrantStatus
            if perm == .localBarometerSensor && !device.hasBarometer {
                status = .hardwareUnavailable
                missingRequirements.append("Hardware Unavailable: \(perm.plainLabel) on \(device.displayName)")
            } else if perm == .cameraAndLocalOcr && !device.hasCamera {
                status = .hardwareUnavailable
                missingRequirements.append("Hardware Unavailable: \(perm.plainLabel) on \(device.displayName)")
            } else if perm == .faceIdBiometricConfirmation && !device.hasBiometricEnclave {
                status = .hardwareUnavailable
                missingRequirements.append("Hardware Unavailable: \(perm.plainLabel) on \(device.displayName)")
            } else if config.deniedPermissions.contains(perm) {
                status = .needsApproval
                missingRequirements.append("Needs 1-Tap Approval: \(perm.plainLabel)")
            } else {
                status = .granted
            }
            permissionEntries.append(PermissionRequirementEntry(permission: perm, status: status))
        }

        // Check hardware sensors on nodes directly too
        for node in enabledNodes {
            switch node.requiredSensor {
            case .barometer where !device.hasBarometer:
                let msg = "Hardware Unavailable: Local Barometer Sensor on \(device.displayName)"
                if !missingRequirements.contains(msg) { missingRequirements.append(msg) }
            case .nfc where !device.hasNfc:
                let msg = "Hardware Unavailable: NFC Reader on \(device.displayName)"
                if !missingRequirements.contains(msg) { missingRequirements.append(msg) }
            case .camera where !device.hasCamera:
                let msg = "Hardware Unavailable: Local Camera on \(device.displayName)"
                if !missingRequirements.contains(msg) { missingRequirements.append(msg) }
            case .biometricEnclave where !device.hasBiometricEnclave:
                let msg = "Hardware Unavailable: Hardware Biometric Enclave on \(device.displayName)"
                if !missingRequirements.contains(msg) { missingRequirements.append(msg) }
            default:
                break
            }
        }

        for violation in validation.violations {
            missingRequirements.append(violation.plainMessage)
        }

        let triggerNodes = graph.nodes.filter { $0.nodeClass == .trigger }
        let cooldownFloor = triggerNodes.map(\.cooldownSeconds).min() ?? AutomationDataflowTokens.minCooldownSeconds
        let maxRuns = triggerNodes.map(\.maxRunsPerDay).max() ?? 1
        let quietHours = triggerNodes.compactMap(\.quietHoursWindow).first ?? "22:00-06:30"

        let allKvValid = graph.nodes.allSatisfy { $0.kvPrecision.isAllowed4BitLocked }
        let kvSummary = allKvValid
            ? "4-bit GSQ / TurboQuant KV Locked (Q8_0/F16/F32 Rejected)"
            : "KV Lock Violation: Uncompressed/8-bit KV Rejected by ADG2"

        let totalCloud = graph.nodes.reduce(0) { $0 + $1.cloudEgressBytes }
        let totalBio = graph.nodes.reduce(0) { $0 + $1.biometricEgressBytes }
        let totalSeed = graph.nodes.reduce(0) { $0 + $1.seedEgressBytes }
        let allReversible = graph.nodes.filter { $0.nodeClass == .sink }.allSatisfy(\.reversibleUndo)

        // RAM, Battery (< 15% unplugged), Thermal (>= T2) downshift / LAN handoff analysis
        let isBatteryConstrained = (!config.effectivePluggedIn && config.effectiveBatteryPct < AutomationDataflowTokens.lowBatteryUnpluggedThresholdPct)
        let isThermalConstrained = (config.effectiveThermalState >= AutomationDataflowTokens.severeThermalThreshold)
        var downshiftedNodeIds: [String] = []
        var downshiftDetails: [String] = []
        var requiresPairedLan = false
        var lanReasons: [String] = []

        for node in enabledNodes where node.peakRamMb > 0 {
            let overDeviceRam = node.peakRamMb > device.usableAiRamMb
            let stressConstrained = isBatteryConstrained || isThermalConstrained
            if overDeviceRam || stressConstrained {
                if node.hasDeterministicFallback && node.fallbackRamMb <= device.usableAiRamMb {
                    downshiftedNodeIds.append(node.id)
                    let cause: String
                    if overDeviceRam {
                        cause = "\(node.peakRamMb) MB > \(device.usableAiRamMb) MB budget"
                    } else if isBatteryConstrained && isThermalConstrained {
                        cause = "Battery 12% Unplugged & Thermal T2 Severe"
                    } else if isBatteryConstrained {
                        cause = "Battery 12% Unplugged (< 15%)"
                    } else {
                        cause = "Thermal T2 Severe"
                    }
                    downshiftDetails.append("\(node.title) (\(cause)) -> \(node.fallbackDescription ?? "Local deterministic fallback (\(node.fallbackRamMb) MB)")")
                } else {
                    requiresPairedLan = true
                    lanReasons.append("\(node.title) requires \(node.peakRamMb) MB RAM with fallback disabled (device usable ceiling: \(device.usableAiRamMb) MB).")
                }
            }
        }

        let verdict: DeviceReadinessVerdict
        let headline: String
        let explanation: String

        if !missingRequirements.isEmpty {
            verdict = .blockedMissingRequirement
            headline = "Blocked: Missing Required Safety or Hardware Gate"
            explanation = missingRequirements.joined(separator: " ")
        } else if requiresPairedLan {
            verdict = .requiresPairedLan
            headline = "Requires Paired Local LAN Node (RFC-1918 Only)"
            explanation = lanReasons.joined(separator: " ") + " Tap LAN handoff or re-enable deterministic fallback."
        } else if !downshiftedNodeIds.isEmpty {
            verdict = .readyWithFallback
            headline = "Ready via Automatic Local Fallback (\(fallbackPeakRamMb) MB Peak)"
            explanation = downshiftDetails.joined(separator: " ")
        } else {
            verdict = .readyNative
            headline = peakRamMb == 0
                ? "Ready Natively (0 MB LLM Overhead · Pure Deterministic)"
                : "Ready Natively on \(device.displayName) (\(peakRamMb) MB / \(device.usableAiRamMb) MB Budget)"
            explanation = "All sensors, permissions, 4-bit KV locks, and thermal/battery budgets satisfied locally with \(AutomationDataflowTokens.zeroBytesCloudNbsp)."
        }

        return AutomationRequirementsManifest(
            graphId: graph.id,
            graphRevision: graph.revision,
            graphDigestSha256Hex: graph.digestSha256Hex,
            peakRamMb: peakRamMb,
            fallbackPeakRamMb: fallbackPeakRamMb,
            deviceUsableAiRamMb: device.usableAiRamMb,
            requiredModels: requiredModels,
            kvPrecisionLockSummary: kvSummary,
            allKvPrecisionsValid: allKvValid,
            permissions: permissionEntries,
            cooldownFloorSeconds: cooldownFloor,
            maxRunsPerDay: maxRuns,
            quietHoursLabel: quietHours,
            autoDownshiftPolicySummary: "Auto-downshift heavy models when unplugged < 15% battery or Thermal >= T2 Severe (0\u{00A0}B cloud fallback).",
            cloudEgressBytes: totalCloud,
            biometricEgressBytes: totalBio,
            seedEgressBytes: totalSeed,
            autonomyTier: graph.autonomyTier,
            reversibleUndoGuaranteed: allReversible,
            downshiftedNodeIds: downshiftedNodeIds,
            missingRequirements: missingRequirements,
            verdict: verdict,
            verdictHeadline: headline,
            verdictExplanation: explanation
        )
    }

    // MARK: - Interactive Dry-Run Packet Tracer (`simulateDryRun`)

    public static func simulateDryRun(
        graph: AutomationDataflowGraph,
        config: DryRunSimulationConfig,
        globalKillSwitchActive: Bool
    ) -> DryRunTraceReport {
        let validation = validateGraph(graph)
        let manifest = computeRequirements(graph: graph, config: config)
        let nodeById = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, $0) })
        let orderedNodeIds = validation.topologicalOrder.count == graph.nodes.count
            ? validation.topologicalOrder
            : graph.nodes.map(\.id)

        // 1. Global Kill-Switch supremacy (ADG5)
        if globalKillSwitchActive {
            let nTraces = orderedNodeIds.compactMap { id -> DryRunNodeTrace? in
                guard let n = nodeById[id] else { return nil }
                return DryRunNodeTrace(
                    nodeId: id,
                    status: .blockedFailClosed,
                    reason: "Global Kill-Switch ON — all crons & triggers unconditionally paused (ADG5).",
                    effectiveRamMb: 0,
                    effectiveTaint: n.emittedTaint
                )
            }
            let eTraces = graph.edges.map { e in
                DryRunEdgeTrace(edgeId: e.id, status: .blockedFailClosed, packetLabel: "HALTED (Kill-Switch)")
            }
            return DryRunTraceReport(
                overallStatus: .blockedFailClosed,
                readinessVerdict: manifest.verdict,
                nodeTraces: nTraces,
                edgeTraces: eTraces,
                ambientCloudEgressBytes: 0,
                biometricEgressBytes: 0,
                seedEgressBytes: 0,
                mutationsPerformed: 0,
                headline: "Global Kill-Switch Active — 0 Runs Dispatched",
                summary: "ADG5 enforced: every cronjob and trigger is halted unconditionally with 0 local mutations and \(AutomationDataflowTokens.zeroBytesCloudNbsp)."
            )
        }

        // 2. Per-flow pause
        if graph.isPaused {
            let nTraces = orderedNodeIds.compactMap { id -> DryRunNodeTrace? in
                guard let n = nodeById[id] else { return nil }
                return DryRunNodeTrace(
                    nodeId: id,
                    status: .blockedFailClosed,
                    reason: "Automation paused by user — resume flow to dispatch.",
                    effectiveRamMb: 0,
                    effectiveTaint: n.emittedTaint
                )
            }
            let eTraces = graph.edges.map { e in
                DryRunEdgeTrace(edgeId: e.id, status: .blockedFailClosed, packetLabel: "PAUSED")
            }
            return DryRunTraceReport(
                overallStatus: .blockedFailClosed,
                readinessVerdict: manifest.verdict,
                nodeTraces: nTraces,
                edgeTraces: eTraces,
                ambientCloudEgressBytes: 0,
                biometricEgressBytes: 0,
                seedEgressBytes: 0,
                mutationsPerformed: 0,
                headline: "Flow Paused — Dry-Run Halted",
                summary: "This automation is paused locally. Resume to enable scheduled or sensor dispatch."
            )
        }

        // 3. Invalid graph (cycle, cooldown < 60s, Q8_0/F16 KV, taint fence bypass, missing L3 gate)
        if !validation.isValid {
            let firstViolation = validation.violations.first?.plainMessage ?? "Formal graph invariant failed."
            let nTraces = orderedNodeIds.compactMap { id -> DryRunNodeTrace? in
                guard let n = nodeById[id] else { return nil }
                return DryRunNodeTrace(
                    nodeId: id,
                    status: .blockedFailClosed,
                    reason: firstViolation,
                    effectiveRamMb: 0,
                    effectiveTaint: n.emittedTaint
                )
            }
            let eTraces = graph.edges.map { e in
                DryRunEdgeTrace(edgeId: e.id, status: .blockedFailClosed, packetLabel: "BLOCKED (Graph Invalid)")
            }
            return DryRunTraceReport(
                overallStatus: .blockedFailClosed,
                readinessVerdict: .blockedMissingRequirement,
                nodeTraces: nTraces,
                edgeTraces: eTraces,
                ambientCloudEgressBytes: 0,
                biometricEgressBytes: 0,
                seedEgressBytes: 0,
                mutationsPerformed: 0,
                headline: "Fail-Closed: Formal Graph Check Blocked",
                summary: firstViolation
            )
        }

        // 4. Step-by-step topological packet simulation
        let device = config.devicePreset
        let isBatteryConstrained = (!config.effectivePluggedIn && config.effectiveBatteryPct < AutomationDataflowTokens.lowBatteryUnpluggedThresholdPct)
        let isThermalConstrained = (config.effectiveThermalState >= AutomationDataflowTokens.severeThermalThreshold)
        let incomingByNode = Dictionary(grouping: graph.edges, by: \.targetNodeId)

        var statusByNode: [String: DryRunStepStatus] = [:]
        var reasonByNode: [String: String] = [:]
        var ramByNode: [String: Int] = [:]
        var taintByNode: [String: DataFlowTaintClass] = [:]
        var attackBlockedUpstream = false
        var mutationsCount = 0

        for nodeId in orderedNodeIds {
            guard let node = nodeById[nodeId] else { continue }
            let parents = incomingByNode[nodeId] ?? []
            let parentBlocked = parents.contains { statusByNode[$0.sourceNodeId] == .blockedFailClosed }
            let parentDownshifted = parents.contains { statusByNode[$0.sourceNodeId] == .fallbackDownshift }

            if !node.enabled {
                statusByNode[nodeId] = .fallbackDownshift
                reasonByNode[nodeId] = "Node bypassed (disabled by user)."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            if parentBlocked {
                statusByNode[nodeId] = .blockedFailClosed
                reasonByNode[nodeId] = attackBlockedUpstream
                    ? "Halted upstream by Taint Quarantine Fence — 0 local mutations."
                    : "Halted because an upstream node failed closed."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            // Missing hardware sensor or denied permission check on this node
            if node.requiredSensor == .barometer && !device.hasBarometer {
                statusByNode[nodeId] = .blockedFailClosed
                reasonByNode[nodeId] = "Hardware Unavailable: Local Barometer Sensor missing on \(device.displayName)."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }
            if node.requiredSensor == .nfc && !device.hasNfc {
                statusByNode[nodeId] = .blockedFailClosed
                reasonByNode[nodeId] = "Hardware Unavailable: NFC Reader missing on \(device.displayName)."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }
            if let deniedPerm = node.requiredPermissions.first(where: { config.deniedPermissions.contains($0) }) {
                statusByNode[nodeId] = .blockedFailClosed
                reasonByNode[nodeId] = "Missing Permission: \(deniedPerm.plainLabel) requires 1-tap approval."
                ramByNode[nodeId] = 0
                taintByNode[nodeId] = node.emittedTaint
                continue
            }

            switch node.nodeClass {
            case .trigger:
                if config.injectUntrustedPromptAttack {
                    statusByNode[nodeId] = .pass
                    reasonByNode[nodeId] = "Simulated untrusted injection payload captured at trigger (cooldown \(node.cooldownSeconds)s >= 60s)."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = .untrustedSensorOrOcr
                } else {
                    statusByNode[nodeId] = .pass
                    reasonByNode[nodeId] = "Trigger fired within \(node.cooldownSeconds)s cooldown & \(node.maxRunsPerDay)/day cap."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = node.emittedTaint
                }

            case .guardNode:
                if config.injectUntrustedPromptAttack && node.variant == .taintSanitizerFence {
                    attackBlockedUpstream = true
                    statusByNode[nodeId] = .blockedFailClosed
                    reasonByNode[nodeId] = "ADG3 Quarantine: Prompt injection payload intercepted & dropped before ETL/Vault/Wallet."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = .untrustedSensorOrOcr
                } else if config.injectUntrustedPromptAttack && !graph.nodes.contains(where: { $0.enabled && $0.variant == .taintSanitizerFence }) {
                    attackBlockedUpstream = true
                    statusByNode[nodeId] = .blockedFailClosed
                    reasonByNode[nodeId] = "ADG3 Fail-Closed: Untrusted prompt injection blocked because no Taint Sanitizer Fence cleared payload."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = .untrustedSensorOrOcr
                } else if node.variant == .resourceThermalBatteryGate {
                    if !manifest.downshiftedNodeIds.isEmpty || isBatteryConstrained || isThermalConstrained || manifest.peakRamMb > device.usableAiRamMb {
                        let reasons: [String] = [
                            manifest.peakRamMb > device.usableAiRamMb ? "RAM \(manifest.peakRamMb) MB > \(device.usableAiRamMb) MB" : nil,
                            isBatteryConstrained ? "Battery 12% Unplugged" : nil,
                            isThermalConstrained ? "Thermal T2 Severe" : nil,
                        ].compactMap { $0 }
                        statusByNode[nodeId] = .fallbackDownshift
                        reasonByNode[nodeId] = "HWI1 Auto-Downshift active (\(reasons.joined(separator: ", "))) -> routing to lightweight local fallback."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    } else {
                        statusByNode[nodeId] = .pass
                        reasonByNode[nodeId] = "HWI1 Cleared: \(device.usableAiRamMb) MB budget, Battery \(config.effectiveBatteryPct)%, Thermal T\(config.effectiveThermalState)."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    }
                } else if node.variant == .humanBiometricApproval {
                    if !config.biometricApproved {
                        statusByNode[nodeId] = .blockedFailClosed
                        reasonByNode[nodeId] = "ADG5 Fail-Closed: Headless L3 forbidden — tap Face ID / StrongBox swpoh1 approval (\(AutomationDataflowTokens.zeroBytesBiometricNbsp))."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = .sanitizedHumanReviewed
                    } else {
                        statusByNode[nodeId] = .pass
                        reasonByNode[nodeId] = "Fresh swpoh1 + ML-DSA-65 biometric confirmation verified (\(AutomationDataflowTokens.zeroBytesBiometricNbsp))."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = .trustedLocalVault
                    }
                } else {
                    statusByNode[nodeId] = .pass
                    reasonByNode[nodeId] = "\(node.variant.plainLabel) verified locally (\(AutomationDataflowTokens.zeroBytesCloudNbsp))."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = node.emittedTaint
                }

            case .processor:
                if config.injectUntrustedPromptAttack && !graph.nodes.contains(where: { $0.enabled && $0.variant == .taintSanitizerFence }) {
                    attackBlockedUpstream = true
                    statusByNode[nodeId] = .blockedFailClosed
                    reasonByNode[nodeId] = "ADG3 Fail-Closed: Processor refused unsanitized prompt injection payload."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = .untrustedSensorOrOcr
                } else if node.peakRamMb > 0 && (node.peakRamMb > device.usableAiRamMb || isBatteryConstrained || isThermalConstrained) {
                    if node.hasDeterministicFallback && node.fallbackRamMb <= device.usableAiRamMb {
                        statusByNode[nodeId] = .fallbackDownshift
                        reasonByNode[nodeId] = node.fallbackDescription ?? "Auto-downshifted to \(node.fallbackRamMb) MB deterministic fallback."
                        ramByNode[nodeId] = node.fallbackRamMb
                        taintByNode[nodeId] = node.emittedTaint
                    } else {
                        statusByNode[nodeId] = .blockedFailClosed
                        reasonByNode[nodeId] = "Requires Paired LAN: \(node.peakRamMb) MB exceeds \(device.usableAiRamMb) MB local ceiling with fallback disabled."
                        ramByNode[nodeId] = 0
                        taintByNode[nodeId] = node.emittedTaint
                    }
                } else {
                    statusByNode[nodeId] = .pass
                    let kvTag = node.peakRamMb > 0 ? " · \(node.kvPrecision.displayLabel)" : ""
                    reasonByNode[nodeId] = "Dry-Run simulated locally in \(node.peakRamMb) MB\(kvTag) (foreground simulation only)."
                    ramByNode[nodeId] = node.peakRamMb
                    taintByNode[nodeId] = node.emittedTaint
                }

            case .sink:
                if node.requiresBiometricSign && !config.biometricApproved {
                    statusByNode[nodeId] = .blockedFailClosed
                    reasonByNode[nodeId] = "ADG5 Fail-Closed: Biometric L3 approval missing."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = node.emittedTaint
                } else {
                    mutationsCount += 1
                    statusByNode[nodeId] = parentDownshifted ? .fallbackDownshift : .pass
                    reasonByNode[nodeId] = parentDownshifted
                        ? "Committed via safe fallback output (reversible Undo vN -> vN-1, \(AutomationDataflowTokens.zeroBytesCloudNbsp))."
                        : "Committed natively with reversible Undo vN -> vN-1 (\(AutomationDataflowTokens.zeroBytesCloudNbsp))."
                    ramByNode[nodeId] = 0
                    taintByNode[nodeId] = .trustedLocalVault
                }
            }
        }

        let nodeTraces: [DryRunNodeTrace] = orderedNodeIds.compactMap { id in
            guard let status = statusByNode[id], let reason = reasonByNode[id] else { return nil }
            return DryRunNodeTrace(
                nodeId: id,
                status: status,
                reason: reason,
                effectiveRamMb: ramByNode[id] ?? 0,
                effectiveTaint: taintByNode[id] ?? .trustedLocalVault
            )
        }

        let edgeTraces: [DryRunEdgeTrace] = graph.edges.map { edge in
            let srcStatus = statusByNode[edge.sourceNodeId] ?? .blockedFailClosed
            let dstStatus = statusByNode[edge.targetNodeId] ?? .blockedFailClosed
            let edgeStatus: DryRunStepStatus
            if srcStatus == .blockedFailClosed || dstStatus == .blockedFailClosed {
                edgeStatus = .blockedFailClosed
            } else if srcStatus == .fallbackDownshift || dstStatus == .fallbackDownshift {
                edgeStatus = .fallbackDownshift
            } else {
                edgeStatus = .pass
            }
            let packetLabel: String
            switch edgeStatus {
            case .pass: packetLabel = "\(edge.dataSchema) · PASS"
            case .fallbackDownshift: packetLabel = "\(edge.dataSchema) · DOWNSHIFT"
            case .blockedFailClosed: packetLabel = "\(edge.dataSchema) · BLOCKED"
            }
            return DryRunEdgeTrace(edgeId: edge.id, status: edgeStatus, packetLabel: packetLabel)
        }

        let overall: DryRunStepStatus
        if nodeTraces.contains(where: { $0.status == .blockedFailClosed }) {
            overall = .blockedFailClosed
        } else if nodeTraces.contains(where: { $0.status == .fallbackDownshift }) {
            overall = .fallbackDownshift
        } else {
            overall = .pass
        }

        let headline: String
        let summary: String
        switch overall {
        case .pass:
            headline = "Dry-Run PASS on \(device.displayName) (\(AutomationDataflowTokens.zeroBytesCloudNbsp))"
            summary = "All \(nodeTraces.count) nodes and \(edgeTraces.count) typed wires passed natively with \(mutationsCount) reversible local sink commit(s)."
        case .fallbackDownshift:
            let downCount = nodeTraces.filter { $0.status == .fallbackDownshift }.count
            headline = "Dry-Run FALLBACK DOWNSHIFT (\(downCount) node(s) downshifted)"
            summary = "Heavy model nodes auto-downshifted safely for \(device.displayName) (\(manifest.fallbackPeakRamMb) MB peak, \(AutomationDataflowTokens.zeroBytesCloudNbsp))."
        case .blockedFailClosed:
            let firstBlocked = nodeTraces.first(where: { $0.status == .blockedFailClosed })
            headline = "Dry-Run BLOCKED FAIL-CLOSED (0 Mutations)"
            summary = firstBlocked?.reason ?? "Automation failed closed to protect device safety & vault integrity."
        }

        return DryRunTraceReport(
            overallStatus: overall,
            readinessVerdict: manifest.verdict,
            nodeTraces: nodeTraces,
            edgeTraces: edgeTraces,
            ambientCloudEgressBytes: 0,
            biometricEgressBytes: 0,
            seedEgressBytes: 0,
            mutationsPerformed: mutationsCount,
            headline: headline,
            summary: summary
        )
    }

    // MARK: - Bijective `HEARTBEAT.md` Live Compiler (`ADG4`)

    public static func renderBijectiveHeartbeatMarkdown(
        graph: AutomationDataflowGraph,
        manifest: AutomationRequirementsManifest,
        globalKillSwitchActive: Bool
    ) -> String {
        let validation = validateGraph(graph)
        let orderedIds = validation.topologicalOrder.count == graph.nodes.count
            ? validation.topologicalOrder
            : graph.nodes.map(\.id)
        let nodeById = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, $0) })

        var lines: [String] = [
            "# HEARTBEAT.md — Bijective SADG v1 Contract",
            "graph_id: \(graph.id)",
            "revision: v\(graph.revision) · sha256: \(graph.shortDigestPrefix)",
            "autonomy: \(graph.autonomyTier.displayLabel)",
            "global_kill_switch: \(globalKillSwitchActive ? "ON (ALL PAUSED)" : "OFF")",
            "flow_state: \(graph.isPaused ? "PAUSED" : "ACTIVE")",
            "privacy_lock: \(AutomationDataflowTokens.zeroBytesCloudNbsp) · \(AutomationDataflowTokens.zeroBytesBiometricNbsp) · \(AutomationDataflowTokens.zeroBytesSeedNbsp)",
            "",
            "## Schedule & Requirements",
            "- Verdict: \(manifest.verdict.rawValue)",
            "- Peak RAM: \(manifest.peakRamMb) MB (Fallback: \(manifest.fallbackPeakRamMb) MB)",
            "- KV Policy: \(manifest.kvPrecisionLockSummary)",
            "- Cooldown Floor: \(manifest.cooldownFloorSeconds)s · Max Runs/Day: \(manifest.maxRunsPerDay) · Quiet: \(manifest.quietHoursLabel)",
            "- Permissions: \(manifest.permissions.map { "\($0.plainLabel) [\($0.status.rawValue)]" }.joined(separator: ", "))",
            "",
            "## Ordered Pipeline Hops (Depth \(validation.maxDepth) / \(AutomationDataflowTokens.maxGraphDepth))",
        ]

        for (index, id) in orderedIds.enumerated() {
            if let node = nodeById[id] {
                let stateTag = node.enabled ? "ON" : "BYPASSED"
                lines.append("\(index + 1). [\(node.nodeClass.displayTitle.uppercased())/\(stateTag)] \(node.title) (\(node.peakRamMb) MB)")
            }
        }

        lines.append("")
        lines.append("## Typed Wires")
        for edge in graph.edges {
            lines.append("- \(edge.sourceNodeId) -> \(edge.targetNodeId) : \(edge.dataSchema) [\(edge.taintClass.rawValue)]")
        }

        return lines.joined(separator: "\n")
    }
}

// MARK: - 4. Studio State with 1-Tap Cooldown/Toggle Editing, Clone & Undo (vN -> vN-1)

public struct AutomationDataflowStudioState: Equatable, Sendable, CustomStringConvertible {
    public var graphs: [AutomationDataflowGraph]
    public var selectedGraphId: String
    public var selectedNodeId: String
    public var globalKillSwitchActive: Bool
    public var simulationConfig: DryRunSimulationConfig
    public var undoStackByGraphId: [String: [AutomationDataflowGraph]]
    public var showHeartbeatMarkdown: Bool
    public var isCompactDrawerExpanded: Bool
    public var isChromeCollapsed: Bool
    public var statusBanner: String
    public var osSchedulerReceipt: SovereignOsSchedulerRegistrationReceipt

    public init(
        graphs: [AutomationDataflowGraph],
        selectedGraphId: String,
        selectedNodeId: String,
        globalKillSwitchActive: Bool = false,
        simulationConfig: DryRunSimulationConfig = DryRunSimulationConfig(),
        undoStackByGraphId: [String: [AutomationDataflowGraph]] = [:],
        showHeartbeatMarkdown: Bool = false,
        isCompactDrawerExpanded: Bool = true,
        isChromeCollapsed: Bool = false,
        statusBanner: String = "SADG v1 ready · \(SovereignBackgroundSchedulerTokens.manualForegroundOnlyLabel) · \(AutomationDataflowTokens.zeroBytesCloudNbsp)",
        osSchedulerReceipt: SovereignOsSchedulerRegistrationReceipt = .unregisteredManualOnly
    ) {
        self.graphs = graphs
        self.selectedGraphId = selectedGraphId
        self.selectedNodeId = selectedNodeId
        self.globalKillSwitchActive = globalKillSwitchActive
        self.simulationConfig = simulationConfig
        self.undoStackByGraphId = undoStackByGraphId
        self.showHeartbeatMarkdown = showHeartbeatMarkdown
        self.isCompactDrawerExpanded = isCompactDrawerExpanded
        self.isChromeCollapsed = isChromeCollapsed
        self.statusBanner = statusBanner
        self.osSchedulerReceipt = osSchedulerReceipt
    }

    public static func sampleDeterministicState(
        blueprint: AutomationBlueprintId = .receiptOcrExpenseVault,
        devicePreset: AutomationDevicePreset = .flagship8Gb,
        showHeartbeatMarkdown: Bool = false,
        isCompactDrawerExpanded: Bool = true
    ) -> AutomationDataflowStudioState {
        let builtins = AutomationDataflowEngine.builtInBlueprints()
        let selected = builtins.first(where: { $0.blueprintId == blueprint }) ?? builtins[0]
        return AutomationDataflowStudioState(
            graphs: builtins,
            selectedGraphId: selected.id,
            selectedNodeId: selected.nodes.first?.id ?? "",
            globalKillSwitchActive: false,
            simulationConfig: DryRunSimulationConfig(devicePreset: devicePreset),
            showHeartbeatMarkdown: showHeartbeatMarkdown,
            isCompactDrawerExpanded: isCompactDrawerExpanded
        )
    }

    public var activeGraphIndex: Int {
        graphs.firstIndex(where: { $0.id == selectedGraphId }) ?? 0
    }

    public var activeGraph: AutomationDataflowGraph {
        graphs[activeGraphIndex]
    }

    public var activeNode: AutomationNode? {
        activeGraph.nodes.first(where: { $0.id == selectedNodeId }) ?? activeGraph.nodes.first
    }

    public var activeValidation: AutomationGraphValidationReport {
        AutomationDataflowEngine.validateGraph(activeGraph)
    }

    public var activeRequirements: AutomationRequirementsManifest {
        AutomationDataflowEngine.computeRequirements(graph: activeGraph, config: simulationConfig)
    }

    public var activeDryRun: DryRunTraceReport {
        AutomationDataflowEngine.simulateDryRun(
            graph: activeGraph,
            config: simulationConfig,
            globalKillSwitchActive: globalKillSwitchActive
        )
    }

    public var activeHeartbeatMarkdown: String {
        AutomationDataflowEngine.renderBijectiveHeartbeatMarkdown(
            graph: activeGraph,
            manifest: activeRequirements,
            globalKillSwitchActive: globalKillSwitchActive
        )
    }

    public var canUndoActiveGraph: Bool {
        !(undoStackByGraphId[activeGraph.id] ?? []).isEmpty
    }

    public var undoButtonLabel: String {
        let rev = activeGraph.revision
        if canUndoActiveGraph && rev > 1 {
            return "Undo v\(rev) -> v\(rev - 1)"
        }
        return "Undo (v\(rev))"
    }

    public var description: String {
        "AutomationDataflowStudioState(active=\(activeGraph.id), rev=v\(activeGraph.revision), killSwitch=\(globalKillSwitchActive), device=\(simulationConfig.devicePreset.rawValue), [REDACTED_VAULT_DATA])"
    }

    // MARK: - Deterministic Mutators

    public mutating func selectGraph(id: String) {
        guard let target = graphs.first(where: { $0.id == id }) else { return }
        selectedGraphId = target.id
        selectedNodeId = target.nodes.first?.id ?? ""
        statusBanner = "Loaded '\(target.name)' (v\(target.revision) · \(AutomationDataflowTokens.zeroBytesCloudNbsp))."
    }

    public mutating func selectBlueprint(_ blueprintId: AutomationBlueprintId) {
        if let existing = graphs.first(where: { $0.blueprintId == blueprintId }) {
            selectGraph(id: existing.id)
        }
    }

    public mutating func toggleGlobalKillSwitch() {
        globalKillSwitchActive.toggle()
        if globalKillSwitchActive {
            statusBanner = "Global Kill-Switch ON — all crons & triggers paused unconditionally (ADG5)."
        } else if osSchedulerReceipt.hasSubmittedOsJob {
            statusBanner = "Global Kill-Switch released — \(osSchedulerReceipt.honestStatusLabel) (\(AutomationDataflowTokens.zeroBytesCloudNbsp))."
        } else {
            statusBanner = "Global Kill-Switch released — \(SovereignBackgroundSchedulerTokens.manualForegroundOnlyLabel) (\(AutomationDataflowTokens.zeroBytesCloudNbsp))."
        }
    }

    public mutating func toggleActiveGraphPaused() {
        let idx = activeGraphIndex
        let prev = graphs[idx]
        undoStackByGraphId[prev.id, default: []].append(prev)
        var next = prev
        next.isPaused.toggle()
        next.revision += 1
        next = AutomationDataflowEngine.recomputeDigest(next)
        graphs[idx] = next
        statusBanner = next.isPaused
            ? "Paused '\(next.name)' (v\(prev.revision) -> v\(next.revision))."
            : "Resumed '\(next.name)' (v\(prev.revision) -> v\(next.revision))."
    }

    /// 1-tap trigger cooldown editing enforcing the `>= 60s` floor (`ADG1`) with immutable snapshot push.
    public mutating func adjustTriggerCooldown(nodeId: String, deltaSeconds: Int) {
        let idx = activeGraphIndex
        let prev = graphs[idx]
        guard let nodeIdx = prev.nodes.firstIndex(where: { $0.id == nodeId && $0.nodeClass == .trigger }) else { return }
        let clamped = max(AutomationDataflowTokens.minCooldownSeconds, prev.nodes[nodeIdx].cooldownSeconds + deltaSeconds)
        guard clamped != prev.nodes[nodeIdx].cooldownSeconds else {
            statusBanner = "ADG1 Floor: Trigger cooldown cannot drop below \(AutomationDataflowTokens.minCooldownSeconds)s."
            return
        }
        undoStackByGraphId[prev.id, default: []].append(prev)
        var next = prev
        next.nodes[nodeIdx].cooldownSeconds = clamped
        next.revision += 1
        next = AutomationDataflowEngine.recomputeDigest(next)
        graphs[idx] = next
        statusBanner = "Updated cooldown to \(clamped)s (v\(prev.revision) -> v\(next.revision) · HEARTBEAT.md synced)."
    }

    /// 1-tap node enable/disable toggle with pre-edit snapshot for `vN -> vN-1` Undo.
    public mutating func toggleNodeEnabled(nodeId: String) {
        let idx = activeGraphIndex
        let prev = graphs[idx]
        guard let nodeIdx = prev.nodes.firstIndex(where: { $0.id == nodeId }) else { return }
        undoStackByGraphId[prev.id, default: []].append(prev)
        var next = prev
        next.nodes[nodeIdx].enabled.toggle()
        next.revision += 1
        next = AutomationDataflowEngine.recomputeDigest(next)
        graphs[idx] = next
        let label = next.nodes[nodeIdx].enabled ? "Enabled" : "Disabled"
        statusBanner = "\(label) '\(next.nodes[nodeIdx].title)' (v\(prev.revision) -> v\(next.revision))."
    }

    /// 1-tap fallback toggle on heavy AI processor nodes (demonstrates `READY_WITH_FALLBACK` vs `REQUIRES_PAIRED_LAN`).
    public mutating func toggleProcessorFallback(nodeId: String) {
        let idx = activeGraphIndex
        let prev = graphs[idx]
        guard let nodeIdx = prev.nodes.firstIndex(where: { $0.id == nodeId && $0.peakRamMb > 0 }) else { return }
        undoStackByGraphId[prev.id, default: []].append(prev)
        var next = prev
        next.nodes[nodeIdx].hasDeterministicFallback.toggle()
        next.revision += 1
        next = AutomationDataflowEngine.recomputeDigest(next)
        graphs[idx] = next
        let mode = next.nodes[nodeIdx].hasDeterministicFallback ? "enabled" : "disabled"
        statusBanner = "Local fallback \(mode) for '\(next.nodes[nodeIdx].title)' (v\(prev.revision) -> v\(next.revision))."
    }

    /// Clones the currently active blueprint into a customizable local draft.
    @discardableResult
    public mutating func cloneActiveGraph() -> AutomationDataflowGraph {
        let source = activeGraph
        let cloneNumber = graphs.count + 1
        let cloneId = "\(source.id)_clone_\(cloneNumber)"
        let cloned = AutomationDataflowGraph(
            id: cloneId,
            blueprintId: source.blueprintId,
            name: "Copy \(cloneNumber - 4): \(source.blueprintId.shortTitle)",
            summary: source.summary,
            revision: 1,
            autonomyTier: source.autonomyTier,
            isPaused: false,
            isSensitiveWalletFlow: source.isSensitiveWalletFlow,
            nodes: source.nodes,
            edges: source.edges
        )
        graphs.append(cloned)
        selectedGraphId = cloned.id
        selectedNodeId = cloned.nodes.first?.id ?? ""
        statusBanner = "Cloned '\(source.blueprintId.shortTitle)' -> '\(cloned.name)' (v1 · \(AutomationDataflowTokens.zeroBytesCloudNbsp))."
        return cloned
    }

    /// Instant 1-tap `vN -> vN-1` rollback restoring the exact prior graph revision & SHA-256 digest (`ADG4`).
    @discardableResult
    public mutating func undoLastEdit() -> Bool {
        let idx = activeGraphIndex
        let current = graphs[idx]
        guard var stack = undoStackByGraphId[current.id], let restored = stack.popLast() else {
            return false
        }
        undoStackByGraphId[current.id] = stack
        graphs[idx] = restored
        if !restored.nodes.contains(where: { $0.id == selectedNodeId }) {
            selectedNodeId = restored.nodes.first?.id ?? ""
        }
        statusBanner = "Rolled back v\(current.revision) -> v\(restored.revision) (SHA-256 \(restored.shortDigestPrefix) restored)."
        return true
    }
}

// MARK: - 5. Adaptive 2-Column Bento Layout (Compact Phone < 700pt, Dual-Pane >= 700pt)

/// Places Graph Canvas (left ~54%) and Inspector/Requirements/Dry-Run (right ~46%) side-by-side
/// on Tablet / Foldable (`>= 700pt`), collapsing cleanly to 1 column on compact phones or AX4.
public struct AutomationStudioBentoLayout: Layout {
    public let wideThreshold: CGFloat
    public let horizontalPadding: CGFloat
    public let columnSpacing: CGFloat
    public let rowSpacing: CGFloat
    public let forceSingleColumn: Bool

    public init(
        wideThreshold: CGFloat = AutomationDataflowTokens.dualPaneThresholdWidth,
        horizontalPadding: CGFloat = 12,
        columnSpacing: CGFloat = 12,
        rowSpacing: CGFloat = 12,
        forceSingleColumn: Bool = false
    ) {
        self.wideThreshold = wideThreshold
        self.horizontalPadding = horizontalPadding
        self.columnSpacing = columnSpacing
        self.rowSpacing = rowSpacing
        self.forceSingleColumn = forceSingleColumn
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let totalWidth = max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }

        let useDualPane = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useDualPane {
            let leftWidth = floor((innerWidth - columnSpacing) * 0.54)
            let rightWidth = max(200, innerWidth - columnSpacing - leftWidth)
            let leftSize = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil))
            var rightHeight: CGFloat = 0
            for idx in 1..<subviews.count {
                let s = subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
                if idx > 1 { rightHeight += rowSpacing }
                rightHeight += s.height.isFinite ? s.height : 0
            }
            let leftHeight = leftSize.height.isFinite ? leftSize.height : 0
            return CGSize(width: totalWidth, height: max(leftHeight, rightHeight))
        } else {
            var y: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let s = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                y += s.height.isFinite ? s.height : 0
            }
            return CGSize(width: totalWidth, height: y)
        }
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let totalWidth = bounds.width > 0 ? bounds.width : max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else { return }

        let useDualPane = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useDualPane {
            let leftWidth = floor((innerWidth - columnSpacing) * 0.54)
            let rightWidth = max(200, innerWidth - columnSpacing - leftWidth)
            let leftSize = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil))
            subviews[0].place(
                at: CGPoint(x: bounds.minX + horizontalPadding, y: bounds.minY),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: leftWidth, height: leftSize.height)
            )
            var rightY = bounds.minY
            for idx in 1..<subviews.count {
                let s = subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
                if idx > 1 { rightY += rowSpacing }
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX + horizontalPadding + leftWidth + columnSpacing, y: rightY),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: rightWidth, height: s.height)
                )
                rightY += s.height.isFinite ? s.height : 0
            }
        } else {
            var y = bounds.minY
            for (idx, subview) in subviews.enumerated() {
                let s = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                subview.place(
                    at: CGPoint(x: bounds.minX + horizontalPadding, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: innerWidth, height: s.height)
                )
                y += s.height.isFinite ? s.height : 0
            }
        }
    }
}

// MARK: - 6. Native iOS SwiftUI View (iOS 16+, Apple HIG >= 44pt, AX4, RTL, 2-Col Bento)

/// Native iOS SwiftUI Visual Automation Data-Flow & Requirements Studio (`SADG v1`).
public struct AutomationDataflowStudioView: View {
    public let scrollable: Bool
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var state: AutomationDataflowStudioState

    // High-contrast AA fill tokens (>= 6.3:1 against pure white)
    private static let cobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847)   // #1D4ED8
    private static let emeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275)  // #065F46
    private static let crimsonFill = Color(red: 0.745, green: 0.071, blue: 0.235)  // #BE123C
    private static let amberFill = Color(red: 0.573, green: 0.251, blue: 0.055)    // #92400E

    public init(
        initialState: AutomationDataflowStudioState = .sampleDeterministicState(),
        scrollable: Bool = true,
        onClose: (() -> Void)? = nil
    ) {
        self._state = State(initialValue: initialState)
        self.scrollable = scrollable
        self.onClose = onClose
    }

    public var body: some View {
        Group {
            if scrollable {
                VStack(spacing: 0) {
                    if !state.isChromeCollapsed {
                        studioHeaderSection
                        Divider().background(SelfwarePalette.hairline)
                    }
                    ScrollView {
                        mainContentStack
                    }
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    bottomCapsuleBar
                        .padding(.horizontal, 12)
                        .padding(.top, 4)
                        .padding(.bottom, 6)
                }
            } else {
                VStack(spacing: 0) {
                    if !state.isChromeCollapsed {
                        studioHeaderSection
                        Divider().background(SelfwarePalette.hairline)
                    }
                    mainContentStack
                    bottomCapsuleBar
                        .padding(.horizontal, 12)
                        .padding(.bottom, 8)
                }
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("automation_dataflow_studio_view")
    }

    // MARK: - Top Header, Global Kill-Switch & Blueprint Switcher

    private var studioHeaderSection: some View {
        let graph = state.activeGraph
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Automation & Data-Flow Studio")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "SADG v1 · Typed DAG · 4-bit KV Locked · \(AutomationDataflowTokens.zeroBytesCloudNbsp)"))
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(AutomationDataflowTokens.zeroBytesCloudNbsp, level: .verified)
                }
                if let onClose {
                    Button {
                        onClose()
                    } label: {
                        Text("Done")
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sadg_close_btn")
                    .accessibilityIdentifier("sadg_close_btn")
                    .accessibilityLabel("Close Automation Data-Flow Studio")
                }
            }

            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(AutomationDataflowTokens.zeroBytesCloudNbsp, level: .verified)
            }

            HonestStatusBadge(
                state.osSchedulerReceipt.honestStatusLabel,
                level: state.osSchedulerReceipt.isOsRegistered ? .verified : .info
            )
            .accessibilityIdentifier("sadg_os_scheduler_posture_badge")

            // Global Kill-Switch Banner ("Pause All Cron & Triggers")
            Button {
                withStudioAnimation {
                    state.toggleGlobalKillSwitch()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: state.globalKillSwitchActive ? "hand.raised.fill" : "pause.circle.fill")
                        .font(.callout.weight(.bold))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(state.globalKillSwitchActive ? "Global Kill-Switch ON (All Paused)" : "Pause All Cron & Triggers")
                            .font(.caption.weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                        Text(state.globalKillSwitchActive ? "ADG5 active: 0 triggers or crons can dispatch. Tap to resume." : "ADG5 Master Switch: 1-tap unconditional local pause.")
                            .font(.caption2)
                            .opacity(0.92)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 4)
                }
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .background(state.globalKillSwitchActive ? Self.crimsonFill : Self.emeraldFill)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "sadg_global_kill_switch_btn")
            .accessibilityIdentifier("sadg_global_kill_switch_btn")
            .accessibilityAddTraits(state.globalKillSwitchActive ? [.isSelected] : [])

            // 4 Permanent Blueprints (+ cloned graphs)
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(state.graphs) { item in
                    let isSelected = (item.id == graph.id)
                    Button {
                        withStudioAnimation {
                            state.selectGraph(id: item.id)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: item.blueprintId.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(item.id.contains("_clone_") ? item.name : item.blueprintId.shortTitle)
                                .font(.caption.weight(isSelected ? .bold : .semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.cobaltFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? Self.cobaltFill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sadg_blueprint_\(item.id)")
                    .accessibilityIdentifier("sadg_blueprint_\(item.id)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    // MARK: - Main Content Stack (2-Col Bento >= 700pt, Compact Vertical < 700pt)

    private var mainContentStack: some View {
        let graph = state.activeGraph
        let manifest = state.activeRequirements
        let trace = state.activeDryRun

        return VStack(alignment: .leading, spacing: 12) {
            // Sensitive L3 wallet banner
            if graph.isSensitiveWalletFlow {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "faceid")
                        .font(.callout.weight(.bold))
                        .foregroundStyle(SelfwarePalette.statusPartialInk)
                        .accessibilityHidden(true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "Sensitive L3 Biometric Wallet Flow: swpoh1 live confirmation required · \(AutomationDataflowTokens.zeroBytesBiometricNbsp) · \(AutomationDataflowTokens.zeroBytesSeedNbsp)."))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.statusPartial.opacity(0.12))
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusPartial.opacity(0.45), lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .padding(.horizontal, 12)
            }

            // Status telemetry strip
            Text(SelfwareBiDi.isolateTechnicalTokens(in: state.statusBanner))
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 12)

            AutomationStudioBentoLayout(
                wideThreshold: AutomationDataflowTokens.dualPaneThresholdWidth,
                horizontalPadding: 12,
                columnSpacing: 12,
                rowSpacing: 12,
                forceSingleColumn: dynamicTypeSize.isAccessibilitySize
            ) {
                // Pane 1 (Left on Tablet): Interactive Data-Flow Graph Canvas
                dataflowGraphCanvasCard(graph: graph, manifest: manifest, trace: trace)

                // Pane 2 (Right on Tablet): Inspector + Collapsible Requirements, Dry-Run & HEARTBEAT.md
                VStack(alignment: .leading, spacing: 12) {
                    nodeInspectorCard(graph: graph, trace: trace)

                    // Collapsible Requirements & Dry-Run Drawer Header
                    Button {
                        withStudioAnimation {
                            state.isCompactDrawerExpanded.toggle()
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: state.isCompactDrawerExpanded ? "chevron.up" : "chevron.down")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text("Requirements Rollup & Dry-Run Tracer")
                                .font(.caption.weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 4)
                            Text(manifest.verdict.displayBadge)
                                .font(.caption2.monospaced().weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(SelfwarePalette.panel)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "sadg_drawer_toggle_btn")
                    .accessibilityIdentifier("sadg_drawer_toggle_btn")

                    if state.isCompactDrawerExpanded {
                        requirementsManifestCard(manifest: manifest)
                        dryRunTracerCard(trace: trace, graph: graph)
                        if state.showHeartbeatMarkdown {
                            heartbeatMarkdownCard
                        }
                    }
                }
            }
        }
        .padding(.vertical, 12)
    }

    // MARK: - Pane 1: Interactive Data-Flow Graph Canvas (Nodes + Typed Color-Coded Wires)

    private func dataflowGraphCanvasCard(
        graph: AutomationDataflowGraph,
        manifest: AutomationRequirementsManifest,
        trace: DryRunTraceReport
    ) -> some View {
        let validation = state.activeValidation
        let orderedIds = validation.topologicalOrder.count == graph.nodes.count
            ? validation.topologicalOrder
            : graph.nodes.map(\.id)
        let nodeById = Dictionary(uniqueKeysWithValues: graph.nodes.map { ($0.id, $0) })
        let outgoingEdgesBySource = Dictionary(grouping: graph.edges, by: \.sourceNodeId)

        return studioSectionCard(borderColor: borderColor(for: trace.overallStatus)) {
            VStack(alignment: .leading, spacing: 8) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("DATA-FLOW CANVAS · v\(graph.revision)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    HonestStatusBadge(trace.overallStatus.displayBadge, level: trace.overallStatus.badgeLevel)
                    HonestStatusBadge(graph.autonomyTier.displayLabel, level: graph.autonomyTier.badgeLevel)
                    HonestStatusBadge("Depth \(validation.maxDepth)/\(AutomationDataflowTokens.maxGraphDepth)", level: validation.maxDepth <= AutomationDataflowTokens.maxGraphDepth ? .verified : .blocked)
                }

                Text(graph.name)
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                Text(SelfwareBiDi.isolateTechnicalTokens(in: graph.summary))
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                // Graph-level controls: Pause/Resume, Clone, Undo vN -> vN-1, HEARTBEAT.md
                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    compactActionButton(
                        id: "sadg_pause_flow_btn",
                        title: graph.isPaused ? "Resume Flow" : "Pause Flow",
                        sfSymbol: graph.isPaused ? "play.circle.fill" : "pause.circle.fill",
                        fill: graph.isPaused ? Self.emeraldFill : Self.amberFill
                    ) {
                        withStudioAnimation { state.toggleActiveGraphPaused() }
                    }

                    compactActionButton(
                        id: "sadg_clone_flow_btn",
                        title: "Clone",
                        sfSymbol: "doc.on.doc",
                        fill: Self.cobaltFill
                    ) {
                        withStudioAnimation { _ = state.cloneActiveGraph() }
                    }

                    compactActionButton(
                        id: "sadg_undo_btn",
                        title: state.undoButtonLabel,
                        sfSymbol: "arrow.uturn.backward",
                        fill: state.canUndoActiveGraph ? Self.cobaltFill : SelfwarePalette.panelAlt,
                        isEnabledStyle: state.canUndoActiveGraph
                    ) {
                        withStudioAnimation { _ = state.undoLastEdit() }
                    }

                    compactActionButton(
                        id: "sadg_heartbeat_md_btn",
                        title: state.showHeartbeatMarkdown ? "Hide HEARTBEAT.md" : "HEARTBEAT.md",
                        sfSymbol: "doc.plaintext",
                        fill: state.showHeartbeatMarkdown ? Self.emeraldFill : SelfwarePalette.panelAlt,
                        isEnabledStyle: state.showHeartbeatMarkdown
                    ) {
                        withStudioAnimation {
                            state.showHeartbeatMarkdown.toggle()
                            if state.showHeartbeatMarkdown {
                                state.isCompactDrawerExpanded = true
                            }
                        }
                    }
                }

                Divider().background(SelfwarePalette.hairline)

                // Ordered Node-and-Wire DAG Pipeline
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(orderedIds.enumerated()), id: \.element) { idx, nodeId in
                        if let node = nodeById[nodeId] {
                            let nodeTrace = trace.trace(forNodeId: nodeId)
                            let isSelected = (state.selectedNodeId == nodeId)
                            dagNodeRow(node: node, index: idx + 1, nodeTrace: nodeTrace, isSelected: isSelected)

                            // Explicit typed wire badges leaving this node
                            let outgoing = outgoingEdgesBySource[nodeId] ?? []
                            if !outgoing.isEmpty {
                                VStack(alignment: .leading, spacing: 4) {
                                    ForEach(outgoing) { edge in
                                        let edgeTrace = trace.trace(forEdgeId: edge.id)
                                        typedWireConnector(edge: edge, edgeTrace: edgeTrace)
                                    }
                                }
                                .padding(.leading, 14)
                            }
                        }
                    }
                }
            }
        }
    }

    private func dagNodeRow(
        node: AutomationNode,
        index: Int,
        nodeTrace: DryRunNodeTrace?,
        isSelected: Bool
    ) -> some View {
        let traceStatus = nodeTrace?.status ?? .pass
        let accent = borderColor(for: traceStatus)
        return Button {
            withStudioAnimation {
                state.selectedNodeId = node.id
            }
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: node.nodeClass.sfSymbol)
                        .font(.callout.weight(.bold))
                        .foregroundStyle(accent)
                        .accessibilityHidden(true)

                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(index). \(node.title)")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)

                        Text(SelfwareBiDi.isolateTechnicalTokens(in: node.subtitle))
                            .font(.caption2)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 4)
                    Image(systemName: traceStatus.sfSymbol)
                        .font(.callout.weight(.bold))
                        .foregroundStyle(accent)
                        .accessibilityHidden(true)
                }

                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                    HonestStatusBadge(node.nodeClass.displayTitle.uppercased(), level: node.nodeClass.badgeLevel)
                    HonestStatusBadge(traceStatus.displayBadge, level: traceStatus.badgeLevel)
                    if !node.enabled {
                        HonestStatusBadge("DISABLED", level: .blocked)
                    }
                    if node.peakRamMb > 0 {
                        let effRam = nodeTrace?.effectiveRamMb ?? node.peakRamMb
                        HonestStatusBadge("\(effRam) MB · \(node.kvPrecision.rawValue)", level: node.kvPrecision.isAllowed4BitLocked ? .info : .blocked)
                    }
                    if node.nodeClass == .trigger {
                        HonestStatusBadge("Cooldown \(node.cooldownSeconds)s", level: node.cooldownSeconds >= 60 ? .info : .blocked)
                    }
                }

                if let reason = nodeTrace?.reason {
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: reason))
                        .font(.caption2.monospaced())
                        .foregroundStyle(traceStatus == .blockedFailClosed ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textMuted)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(isSelected ? SelfwarePalette.chromeAccent.opacity(0.09) : SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(isSelected ? SelfwarePalette.chromeAccent : accent.opacity(0.55), lineWidth: isSelected ? 2 : 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "sadg_node_\(node.id)")
        .accessibilityIdentifier("sadg_node_\(node.id)")
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }

    private func typedWireConnector(edge: DataFlowEdge, edgeTrace: DryRunEdgeTrace?) -> some View {
        let status = edgeTrace?.status ?? .pass
        let wireColor = borderColor(for: status)
        return HStack(alignment: .center, spacing: 6) {
            Image(systemName: "arrow.down")
                .font(.caption2.weight(.bold))
                .foregroundStyle(wireColor)
                .accessibilityHidden(true)
            Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(edge.wireBadgeText) · \(AutomationDataflowTokens.zeroBytesCloudNbsp)"))
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(wireInkColor(for: edge.taintClass, status: status))
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(wireColor.opacity(0.10))
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(wireColor.opacity(0.4), lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    // MARK: - Pane 2A: Live Node Inspector + 1-Tap Cooldown & Toggle Editing

    private func nodeInspectorCard(graph: AutomationDataflowGraph, trace: DryRunTraceReport) -> some View {
        let node = state.activeNode ?? graph.nodes[0]
        let nodeTrace = trace.trace(forNodeId: node.id)

        return studioSectionCard(borderColor: SelfwarePalette.chromeAccent.opacity(0.55)) {
            VStack(alignment: .leading, spacing: 8) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("LIVE NODE INSPECTOR")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    HonestStatusBadge(node.nodeClass.displayTitle, level: node.nodeClass.badgeLevel)
                    HonestStatusBadge(node.emittedTaint.shortTag, level: node.emittedTaint.badgeLevel)
                }

                Text(node.title)
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(node.variant.plainLabel) · RAM \(node.peakRamMb) MB · KV \(node.kvPrecision.displayLabel)"))
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                if let traceReason = nodeTrace?.reason {
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "Trace: \(traceReason)"))
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                // 1-Tap Node Editing Controls (Cooldown +/-60s, Enable/Disable, Fallback toggle)
                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    compactActionButton(
                        id: "sadg_inspect_toggle_node_btn",
                        title: node.enabled ? "Disable Node" : "Enable Node",
                        sfSymbol: node.enabled ? "pause.circle.fill" : "play.circle.fill",
                        fill: node.enabled ? Self.amberFill : Self.emeraldFill
                    ) {
                        withStudioAnimation { state.toggleNodeEnabled(nodeId: node.id) }
                    }

                    if node.nodeClass == .trigger {
                        compactActionButton(
                            id: "sadg_cooldown_minus_btn",
                            title: "-60s Cooldown",
                            sfSymbol: "minus",
                            fill: Self.cobaltFill
                        ) {
                            withStudioAnimation { state.adjustTriggerCooldown(nodeId: node.id, deltaSeconds: -60) }
                        }
                        compactActionButton(
                            id: "sadg_cooldown_plus_btn",
                            title: "+60s Cooldown",
                            sfSymbol: "plus",
                            fill: Self.cobaltFill
                        ) {
                            withStudioAnimation { state.adjustTriggerCooldown(nodeId: node.id, deltaSeconds: 60) }
                        }
                    }

                    if node.peakRamMb > 0 {
                        compactActionButton(
                            id: "sadg_toggle_fallback_btn",
                            title: node.hasDeterministicFallback ? "Fallback: ON" : "Fallback: OFF",
                            sfSymbol: "cpu.fill",
                            fill: node.hasDeterministicFallback ? Self.emeraldFill : Self.crimsonFill
                        ) {
                            withStudioAnimation { state.toggleProcessorFallback(nodeId: node.id) }
                        }
                    }
                }
            }
        }
    }

    // MARK: - Pane 2B: Exact Deterministic Requirements Rollup (`REQUIREMENTS.json`)

    private func requirementsManifestCard(manifest: AutomationRequirementsManifest) -> some View {
        studioSectionCard(borderColor: verdictBorderColor(manifest.verdict)) {
            VStack(alignment: .leading, spacing: 8) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("REQUIREMENTS.JSON · ADG2")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    HonestStatusBadge(manifest.verdict.displayBadge, level: manifest.verdict.badgeLevel)
                    HonestStatusBadge("Peak \(manifest.peakRamMb) MB", level: manifest.peakRamMb <= manifest.deviceUsableAiRamMb ? .verified : .partial)
                }

                Text(manifest.verdictHeadline)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                Text(SelfwareBiDi.isolateTechnicalTokens(in: manifest.verdictExplanation))
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                // Model Stack & 4-bit KV Lock
                VStack(alignment: .leading, spacing: 4) {
                    Text("Memory & 4-Bit KV Lock")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: manifest.kvPrecisionLockSummary))
                        .font(.caption2.monospaced())
                        .foregroundStyle(manifest.allKvPrecisionsValid ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk)
                        .fixedSize(horizontal: false, vertical: true)

                    if manifest.requiredModels.isEmpty {
                        Text("0 MB AI Model Overhead — Pure Deterministic Rust ETL")
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        ForEach(manifest.requiredModels) { model in
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: "• \(model.displayName) · \(model.ramMb) MB · \(model.kvPrecision.displayLabel) · \(model.presenceStatus)"))
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }

                // Plain-Language Permissions (Zero snake_case)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Plain-Language Permissions")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        ForEach(manifest.permissions) { entry in
                            HonestStatusBadge("\(entry.plainLabel) · \(entry.status.rawValue)", level: entry.status.badgeLevel)
                        }
                    }
                }

                // Privacy & Auto-Downshift Contract
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    HonestStatusBadge(AutomationDataflowTokens.zeroBytesCloudNbsp, level: .verified)
                    HonestStatusBadge(AutomationDataflowTokens.zeroBytesBiometricNbsp, level: .verified)
                    HonestStatusBadge(AutomationDataflowTokens.zeroBytesSeedNbsp, level: .verified)
                    HonestStatusBadge("Cooldown >= \(manifest.cooldownFloorSeconds)s", level: .info)
                    if manifest.reversibleUndoGuaranteed {
                        HonestStatusBadge("Reversible Undo", level: .verified)
                    }
                }

                Text(SelfwareBiDi.isolateTechnicalTokens(in: manifest.autoDownshiftPolicySummary))
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    // MARK: - Pane 2C: Interactive Dry-Run Packet Tracer (6 Device Presets + Stress Toggles)

    private func dryRunTracerCard(trace: DryRunTraceReport, graph: AutomationDataflowGraph) -> some View {
        studioSectionCard(borderColor: borderColor(for: trace.overallStatus)) {
            VStack(alignment: .leading, spacing: 8) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    Text("DRY-RUN PACKET TRACER")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    HonestStatusBadge(trace.overallStatus.displayBadge, level: trace.overallStatus.badgeLevel)
                    HonestStatusBadge("Mutations: \(trace.mutationsPerformed)", level: trace.mutationsPerformed == 0 ? .info : .verified)
                }

                Text(trace.headline)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                Text(SelfwareBiDi.isolateTechnicalTokens(in: trace.summary))
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                Text("Real-Device Tier Presets (6)")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)

                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    ForEach(AutomationDevicePreset.allCases) { preset in
                        let isSelected = (state.simulationConfig.devicePreset == preset)
                        Button {
                            withStudioAnimation {
                                state.simulationConfig.devicePreset = preset
                                state.statusBanner = "Dry-run target set to \(preset.displayName) (\(preset.usableAiRamMb) MB usable AI budget)."
                            }
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: preset.sfSymbol)
                                    .font(.caption2.weight(.bold))
                                    .accessibilityHidden(true)
                                Text(preset.displayName)
                                    .font(.caption2.weight(isSelected ? .bold : .semibold))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(isSelected ? Self.cobaltFill : SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(isSelected ? Self.cobaltFill : SelfwarePalette.hairline, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "sadg_device_\(preset.rawValue)")
                        .accessibilityIdentifier("sadg_device_\(preset.rawValue)")
                        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                    }
                }

                Text("Stress & Security Fault Injection")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)

                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    stressToggleChip(
                        id: "sadg_toggle_battery_12",
                        title: "Battery 12% Unplugged",
                        sfSymbol: "battery.25",
                        isActive: state.simulationConfig.lowBattery12PctUnplugged,
                        activeFill: Self.amberFill
                    ) {
                        withStudioAnimation {
                            state.simulationConfig.lowBattery12PctUnplugged.toggle()
                        }
                    }

                    stressToggleChip(
                        id: "sadg_toggle_thermal_t2",
                        title: "Thermal T2 Severe",
                        sfSymbol: "thermometer.high",
                        isActive: state.simulationConfig.thermalT2Severe,
                        activeFill: Self.amberFill
                    ) {
                        withStudioAnimation {
                            state.simulationConfig.thermalT2Severe.toggle()
                        }
                    }

                    stressToggleChip(
                        id: "sadg_toggle_prompt_attack",
                        title: "Inject Untrusted Prompt Attack",
                        sfSymbol: "exclamationmark.triangle.fill",
                        isActive: state.simulationConfig.injectUntrustedPromptAttack,
                        activeFill: Self.crimsonFill
                    ) {
                        withStudioAnimation {
                            state.simulationConfig.injectUntrustedPromptAttack.toggle()
                        }
                    }

                    if graph.isSensitiveWalletFlow || graph.autonomyTier == .l3BiometricGatedSign {
                        stressToggleChip(
                            id: "sadg_toggle_biometric_swpoh1",
                            title: state.simulationConfig.biometricApproved ? "swpoh1 Biometric: Confirmed" : "Tap swpoh1 Biometric Confirm",
                            sfSymbol: "faceid",
                            isActive: state.simulationConfig.biometricApproved,
                            activeFill: Self.emeraldFill
                        ) {
                            withStudioAnimation {
                                state.simulationConfig.biometricApproved.toggle()
                            }
                        }
                    }
                }
            }
        }
    }

    // MARK: - Pane 2D: Bijective `HEARTBEAT.md` Live Viewer (`ADG4`)

    private var heartbeatMarkdownCard: some View {
        studioSectionCard(borderColor: SelfwarePalette.statusVerified.opacity(0.55)) {
            VStack(alignment: .leading, spacing: 6) {
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                    Text("BIJECTIVE HEARTBEAT.MD · ADG4")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    HonestStatusBadge("v\(state.activeGraph.revision) · \(state.activeGraph.shortDigestPrefix)", level: .verified)
                }

                Text(SelfwareBiDi.isolateTechnicalTokens(in: state.activeHeartbeatMarkdown))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
    }

    // MARK: - Full-Pixel Collapsible Bottom Capsule

    private var bottomCapsuleBar: some View {
        let trace = state.activeDryRun
        let dotColor = borderColor(for: trace.overallStatus)
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                capsuleStatusLabel(dotColor: dotColor)
                Spacer(minLength: 4)
                capsuleToggleButton
            }
            VStack(alignment: .leading, spacing: 6) {
                capsuleStatusLabel(dotColor: dotColor)
                capsuleToggleButton
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, minHeight: AutomationDataflowTokens.collapsedThumbCapsuleHeight, alignment: .leading)
        .background(SelfwarePalette.panel.opacity(0.96))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(state.isChromeCollapsed ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func capsuleStatusLabel(dotColor: Color) -> some View {
        HStack(spacing: 6) {
            Circle()
                .fill(dotColor)
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
            Text(state.activeGraph.blueprintId.shortTitle)
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Text(SelfwareBiDi.isolateLtr(AutomationDataflowTokens.zeroBytesNbsp))
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
        }
    }

    private var capsuleToggleButton: some View {
        Button {
            withStudioAnimation {
                state.isChromeCollapsed.toggle()
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: state.isChromeCollapsed ? "slider.horizontal.3" : "arrow.up.left.and.arrow.down.right")
                    .font(.caption.weight(.bold))
                    .accessibilityHidden(true)
                Text(state.isChromeCollapsed ? "Show Header" : "Full Pixel")
                    .font(.caption.weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(Color.white)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(Self.cobaltFill)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "sadg_chrome_toggle_btn")
        .accessibilityIdentifier("sadg_chrome_toggle_btn")
    }

    // MARK: - Reusable Subcomponents & Color Helpers

    private func compactActionButton(
        id: String,
        title: String,
        sfSymbol: String,
        fill: Color,
        isEnabledStyle: Bool = true,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: sfSymbol)
                    .font(.caption2.weight(.bold))
                    .accessibilityHidden(true)
                Text(title)
                    .font(.caption2.weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(isEnabledStyle ? Color.white : SelfwarePalette.textSecondary)
            .padding(.horizontal, 10)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(fill)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(isEnabledStyle ? fill : SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
    }

    private func stressToggleChip(
        id: String,
        title: String,
        sfSymbol: String,
        isActive: Bool,
        activeFill: Color,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: sfSymbol)
                    .font(.caption2.weight(.bold))
                    .accessibilityHidden(true)
                Text(title)
                    .font(.caption2.weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(isActive ? Color.white : SelfwarePalette.textPrimary)
            .padding(.horizontal, 10)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(isActive ? activeFill : SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(isActive ? activeFill : SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(isActive ? [.isSelected] : [])
    }

    private func studioSectionCard<Content: View>(
        borderColor: Color,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            content()
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(borderColor, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    private func borderColor(for status: DryRunStepStatus) -> Color {
        switch status {
        case .pass: return SelfwarePalette.statusVerified
        case .fallbackDownshift: return SelfwarePalette.statusPartial
        case .blockedFailClosed: return SelfwarePalette.statusBlocked
        }
    }

    private func verdictBorderColor(_ verdict: DeviceReadinessVerdict) -> Color {
        switch verdict {
        case .readyNative: return SelfwarePalette.statusVerified.opacity(0.65)
        case .readyWithFallback: return SelfwarePalette.statusPartial.opacity(0.65)
        case .requiresPairedLan: return SelfwarePalette.chromeAccent.opacity(0.65)
        case .blockedMissingRequirement: return SelfwarePalette.statusBlocked.opacity(0.75)
        }
    }

    private func wireInkColor(for taint: DataFlowTaintClass, status: DryRunStepStatus) -> Color {
        if status == .blockedFailClosed { return SelfwarePalette.statusBlockedInk }
        if status == .fallbackDownshift { return SelfwarePalette.statusPartialInk }
        switch taint {
        case .trustedLocalVault: return SelfwarePalette.statusVerifiedInk
        case .sanitizedHumanReviewed: return SelfwarePalette.chromeAccentInk
        case .untrustedSensorOrOcr: return SelfwarePalette.statusBlockedInk
        }
    }

    private func withStudioAnimation(_ body: () -> Void) {
        if reduceMotion {
            body()
        } else {
            withAnimation(.easeInOut(duration: 0.18), body)
        }
    }
}
