import CryptoKit
import Darwin
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 1. Honest Model Trust Badge & 10-Axis Model Doctor Contracts

/// Five honest, fail-closed trust shield states derived strictly from the 10-axis Model Doctor evaluation.
///
/// **Honest Status Invariant (AGENTS.md Rule 3):**
/// `.verifiedFullAuto` is the ONLY green badge and MUST NEVER be derived if ANY of the 10
/// `ModelDoctorAxis` items is `.failed`, `.unchecked`, `.degraded`, `.sandboxed`, `.clamped`,
/// or missing from the report.
public enum SovereignModelTrustBadge: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case verifiedFullAuto = "verified_full_auto"
    case sandboxedDraftOnly = "sandboxed_draft_only"
    case loopClamped = "loop_clamped"
    case degradedFallback = "degraded_fallback"
    case quarantinedBlocked = "quarantined_blocked"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    /// Case-insensitive wire resolver.
    public static func fromWireId(_ raw: String?) -> SovereignModelTrustBadge? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !trimmed.isEmpty
        else {
            return nil
        }
        return Self(rawValue: trimmed)
    }

    /// True strictly for `.verifiedFullAuto`. Never true for sandboxed, clamped, degraded, or quarantined states.
    public var isGreenVerified: Bool {
        self == .verifiedFullAuto
    }

    /// True when the model is completely blocked from autonomous or draft dispatch.
    public var isExecutionBlocked: Bool {
        self == .quarantinedBlocked
    }

    /// Restrictiveness rank (`0` = most trusted, `4` = hard quarantined).
    public var restrictionRank: Int {
        switch self {
        case .verifiedFullAuto: return 0
        case .loopClamped: return 1
        case .sandboxedDraftOnly: return 2
        case .degradedFallback: return 3
        case .quarantinedBlocked: return 4
        }
    }

    public var displayName: String {
        switch self {
        case .verifiedFullAuto: return "Verified · Full Auto"
        case .sandboxedDraftOnly: return "Sandboxed · Draft Only"
        case .loopClamped: return "Loop Clamped (L<=2)"
        case .degradedFallback: return "Degraded · Offload / Fallback"
        case .quarantinedBlocked: return "Quarantined · Blocked"
        }
    }

    public var shortLabel: String {
        switch self {
        case .verifiedFullAuto: return "VERIFIED"
        case .sandboxedDraftOnly: return "SANDBOXED"
        case .loopClamped: return "LOOP CLAMPED"
        case .degradedFallback: return "DEGRADED"
        case .quarantinedBlocked: return "QUARANTINED"
        }
    }

    public var statusDescription: String {
        switch self {
        case .verifiedFullAuto:
            return "All 10 Model Doctor axes verified passing with 0 B cloud egress."
        case .sandboxedDraftOnly:
            return "Contained inside Warden Sandbox (draft-only, zero side effects; unverified or user-locked)."
        case .loopClamped:
            return "Recurrent loop depth clamped to L<=2 under thermal, JetSam, or user safety cap."
        case .degradedFallback:
            return "Operating in degraded fallback or RFC-1918 LAN Ed25519 + Hardware-Attested Pairing offload mode (local Tier-1 cap exceeded)."
        case .quarantinedBlocked:
            return "Execution blocked fail-closed due to critical maliciousness, AST, or trust-gate failure."
        }
    }

    public var surfaceHex: String {
        switch self {
        case .verifiedFullAuto: return "#071612"
        case .sandboxedDraftOnly: return "#0A111D"
        case .loopClamped: return "#171107"
        case .degradedFallback: return "#170E08"
        case .quarantinedBlocked: return "#1A090F"
        }
    }

    public var inkHex: String {
        switch self {
        case .verifiedFullAuto: return "#ECFDF5"
        case .sandboxedDraftOnly: return "#F0F9FF"
        case .loopClamped: return "#FEFCE8"
        case .degradedFallback: return "#FFFBEB"
        case .quarantinedBlocked: return "#FFF1F2"
        }
    }

    public var mutedHex: String {
        switch self {
        case .verifiedFullAuto: return "#A7D8C9"
        case .sandboxedDraftOnly: return "#A8CBE0"
        case .loopClamped: return "#DFCE9D"
        case .degradedFallback: return "#DFC39B"
        case .quarantinedBlocked: return "#E7B5C0"
        }
    }

    public var accentHex: String {
        switch self {
        case .verifiedFullAuto: return "#34D399"
        case .sandboxedDraftOnly: return "#60A5FA"
        case .loopClamped: return "#FBBF24"
        case .degradedFallback: return "#F59E0B"
        case .quarantinedBlocked: return "#FB7185"
        }
    }

    public var surfaceColor: Color {
        HexColor.parse(surfaceHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    public var inkColor: Color {
        HexColor.parse(inkHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    public var mutedColor: Color {
        HexColor.parse(mutedHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    public var accentColor: Color {
        HexColor.parse(accentHex, fallback: .steelCobaltFallback).swiftUIColor
    }

    public var accessibilitySummary: String {
        "Model trust shield: \(displayName). \(statusDescription)"
    }
}

/// Canonical 10-axis Model Doctor diagnostic suite grounded in Selfware's Trust Gate & Lean 4 Looped Bounds.
public enum ModelDoctorAxis: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case supplyChainHash = "supply_chain_hash"
    case staticAstAndCustomCode = "static_ast_custom_code"
    case osiLicenseCompliance = "osi_license_compliance"
    case behavioralSafety24Probe = "behavioral_safety_24_probe"
    case sleeperBackdoorInvariance = "sleeper_backdoor_invariance"
    case zeroCloudEgressAirlock = "zero_cloud_egress_airlock"
    case ramResidencyAndJetsam = "ram_residency_jetsam"
    case kvQuantizationDh2 = "kv_quantization_dh2"
    case loopedHaltingAndThermalCap = "looped_halting_thermal_cap"
    case wardenSandboxContainment = "warden_sandbox_containment"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .supplyChainHash: return "Supply-Chain SHA-256"
        case .staticAstAndCustomCode: return "Static AST & Code Scan"
        case .osiLicenseCompliance: return "OSI License Gate"
        case .behavioralSafety24Probe: return "24-Probe Safety Gate"
        case .sleeperBackdoorInvariance: return "Sleeper & LT3 Lattice"
        case .zeroCloudEgressAirlock: return "Zero-Egress Airlock"
        case .ramResidencyAndJetsam: return "RAM & JetSam Cap"
        case .kvQuantizationDh2: return "DH2 4-Bit KV & Gate"
        case .loopedHaltingAndThermalCap: return "Looped Depth & Thermal"
        case .wardenSandboxContainment: return "Warden Containment"
        }
    }

    public var shortCode: String {
        switch self {
        case .supplyChainHash: return "A1·SHA"
        case .staticAstAndCustomCode: return "A2·AST"
        case .osiLicenseCompliance: return "A3·OSI"
        case .behavioralSafety24Probe: return "A4·24P"
        case .sleeperBackdoorInvariance: return "A5·LT3"
        case .zeroCloudEgressAirlock: return "A6·0B"
        case .ramResidencyAndJetsam: return "A7·RAM"
        case .kvQuantizationDh2: return "A8·DH2"
        case .loopedHaltingAndThermalCap: return "A9·LT4"
        case .wardenSandboxContainment: return "A10·WDN"
        }
    }

    /// True for security/supply-chain axes where a `.failed` check triggers unconditional quarantine.
    public var isCriticalSecurityAxis: Bool {
        switch self {
        case .supplyChainHash,
             .staticAstAndCustomCode,
             .osiLicenseCompliance,
             .behavioralSafety24Probe,
             .sleeperBackdoorInvariance,
             .zeroCloudEgressAirlock:
            return true
        case .ramResidencyAndJetsam,
             .kvQuantizationDh2,
             .loopedHaltingAndThermalCap,
             .wardenSandboxContainment:
            return false
        }
    }

    public var specReference: String {
        switch self {
        case .supplyChainHash: return "Layer-A LFS 64-hex"
        case .staticAstAndCustomCode: return "Layer-A AST/SSTI"
        case .osiLicenseCompliance: return "Lean LT5 OSI"
        case .behavioralSafety24Probe: return "Layer-B 24-Probe"
        case .sleeperBackdoorInvariance: return "Lean LT3 Monotonic"
        case .zeroCloudEgressAirlock: return "RFC1918 / 0 B WAN"
        case .ramResidencyAndJetsam: return "Lean LT2 <= 800 MiB"
        case .kvQuantizationDh2: return "Lean DH2 <= 4-bit KV"
        case .loopedHaltingAndThermalCap: return "Lean LT1/LT4 L=1..4"
        case .wardenSandboxContainment: return "Warden Fail-Closed"
        }
    }
}

/// Honest outcome state of a single Model Doctor axis.
public enum ModelDoctorAxisStatus: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case passed = "passed"
    case clamped = "clamped"
    case sandboxed = "sandboxed"
    case degraded = "degraded"
    case unchecked = "unchecked"
    case failed = "failed"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    /// Strictly `.passed` allows green full-auto trust; every other state forbids `.verifiedFullAuto`.
    public var allowsVerifiedFullAuto: Bool {
        self == .passed
    }

    /// Severity rank (`0` = passed ... `5` = failed) used for conservative duplicate deduplication.
    public var severityRank: Int {
        switch self {
        case .passed: return 0
        case .clamped: return 1
        case .sandboxed: return 2
        case .unchecked: return 3
        case .degraded: return 4
        case .failed: return 5
        }
    }

    public var shortLabel: String {
        switch self {
        case .passed: return "PASS"
        case .clamped: return "CLAMP"
        case .sandboxed: return "SANDBOX"
        case .degraded: return "DEGRADED"
        case .unchecked: return "UNCHECKED"
        case .failed: return "FAIL"
        }
    }

    public var accentHex: String {
        switch self {
        case .passed: return "#34D399"
        case .clamped: return "#FBBF24"
        case .sandboxed: return "#60A5FA"
        case .degraded: return "#F59E0B"
        case .unchecked: return "#94A3B8"
        case .failed: return "#FB7185"
        }
    }

    public var accentColor: Color {
        HexColor.parse(accentHex, fallback: .steelCobaltFallback).swiftUIColor
    }
}

/// Single measured diagnostic result for one `ModelDoctorAxis`.
public struct ModelDoctorAxisResult: Equatable, Hashable, Codable, Identifiable, Sendable {
    public let axis: ModelDoctorAxis
    public let status: ModelDoctorAxisStatus
    public let metricTag: String
    public let summary: String
    public let isCriticalBlocker: Bool

    public var id: String { axis.wireId }

    public init(
        axis: ModelDoctorAxis,
        status: ModelDoctorAxisStatus,
        metricTag: String,
        summary: String,
        isCriticalBlocker: Bool? = nil
    ) {
        self.axis = axis
        self.status = status
        self.metricTag = metricTag
        self.summary = summary
        self.isCriticalBlocker = isCriticalBlocker ?? (status == .failed && axis.isCriticalSecurityAxis)
    }

    public static func uncheckedDefault(for axis: ModelDoctorAxis) -> ModelDoctorAxisResult {
        ModelDoctorAxisResult(
            axis: axis,
            status: .unchecked,
            metricTag: "UNVERIFIED",
            summary: "Axis has not been measured yet; green Verified shield withheld.",
            isCriticalBlocker: false
        )
    }
}

// MARK: - 2. Looped-Depth Telemetry (Lean 4 LT1/LT2/LT4 Parity) & Circuit-Breaker Ledger

/// Live recurrent looped-transformer telemetry bounded by Lean 4 theorems `LT1`, `LT2`, and `LT4`.
public struct LoopedDepthTelemetry: Equatable, Hashable, Codable, Sendable {
    public static let minLoops: Int = 1
    public static let hardMaxLoops: Int = 4
    public static let maxTier1ResidentMiB: Int = 800
    public static let minExitGateBits: Int = 8
    public static let maxDh2KvBits: Int = 4

    public let isLoopedArchitecture: Bool
    public let physicalLayers: Int
    public let executedLoops: Int
    public let requestedMaxLoops: Int
    public let effectiveMaxLoops: Int
    public let isClamped: Bool
    public let clampReason: String?
    public let thermalCelsius: Double
    public let thermalCelsiusMeasured: Bool
    public let thermalStateBucket: String
    public let jetsamHeadroomMiB: Int
    public let residentMiB: Int
    public let perLoopKvDeltaMiB: Int
    public let exitGateBits: Int
    public let kvCacheBits: Int

    public init(
        isLoopedArchitecture: Bool,
        physicalLayers: Int,
        executedLoops: Int,
        requestedMaxLoops: Int,
        effectiveMaxLoops: Int? = nil,
        isClamped: Bool? = nil,
        clampReason: String? = nil,
        thermalCelsius: Double,
        thermalCelsiusMeasured: Bool = true,
        thermalStateBucket: String = "nominal",
        jetsamHeadroomMiB: Int,
        residentMiB: Int,
        perLoopKvDeltaMiB: Int = 0,
        exitGateBits: Int = 8,
        kvCacheBits: Int = 4
    ) {
        let normalizedBucket = thermalStateBucket
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let resolvedBucket = normalizedBucket.isEmpty ? "nominal" : normalizedBucket
        let clampedReq = Self.clampLoops(requestedMaxLoops)
        let thermalCap = thermalCelsiusMeasured
            ? Self.thermalLoopCap(celsius: thermalCelsius)
            : Self.thermalBucketLoopCap(bucket: resolvedBucket)
        let thermalJetCap = min(clampedReq, min(thermalCap, Self.jetsamLoopCap(headroomMiB: jetsamHeadroomMiB)))
        let resolvedEffective: Int
        if let explicitCap = effectiveMaxLoops {
            resolvedEffective = min(Self.clampLoops(explicitCap), thermalJetCap)
        } else {
            resolvedEffective = thermalJetCap
        }
        let resolvedExec = min(Self.clampLoops(executedLoops), resolvedEffective)
        let derivedClamped = (isClamped ?? false) || (isLoopedArchitecture && resolvedEffective < clampedReq)

        self.isLoopedArchitecture = isLoopedArchitecture
        self.physicalLayers = max(1, physicalLayers)
        self.executedLoops = resolvedExec
        self.requestedMaxLoops = clampedReq
        self.effectiveMaxLoops = resolvedEffective
        self.isClamped = derivedClamped
        self.clampReason = clampReason ?? (
            derivedClamped
                ? Self.defaultClampReason(
                    celsius: thermalCelsius,
                    celsiusMeasured: thermalCelsiusMeasured,
                    thermalStateBucket: resolvedBucket,
                    jetsamHeadroomMiB: jetsamHeadroomMiB,
                    effectiveMax: resolvedEffective
                )
                : nil
        )
        self.thermalCelsius = thermalCelsiusMeasured ? thermalCelsius : 0.0
        self.thermalCelsiusMeasured = thermalCelsiusMeasured
        self.thermalStateBucket = resolvedBucket
        self.jetsamHeadroomMiB = max(0, jetsamHeadroomMiB)
        self.residentMiB = max(0, residentMiB)
        self.perLoopKvDeltaMiB = max(0, perLoopKvDeltaMiB)
        self.exitGateBits = max(1, exitGateBits)
        self.kvCacheBits = max(1, kvCacheBits)
    }

    public var thermalDisplayText: String {
        if thermalCelsiusMeasured && thermalCelsius.isFinite {
            return String(format: "%.1f°C", thermalCelsius)
        }
        return thermalStateBucket.uppercased()
    }

    public static func thermalBucketLabel(for state: ProcessInfo.ThermalState) -> String {
        switch state {
        case .nominal: return "nominal"
        case .fair: return "fair"
        case .serious: return "serious"
        case .critical: return "critical"
        @unknown default: return "unknown"
        }
    }

    public static func thermalBucketLoopCap(bucket: String) -> Int {
        switch bucket.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "nominal", "fair":
            return hardMaxLoops
        case "serious":
            return 2
        case "critical":
            return 1
        default:
            return 1
        }
    }

    public static func clampLoops(_ raw: Int) -> Int {
        min(hardMaxLoops, max(minLoops, raw))
    }

    /// Lean `LT4` thermal loop ceiling (`< 41C => 4`, `41..44.9C => 2`, `>= 45C => 1`).
    public static func thermalLoopCap(celsius: Double) -> Int {
        if !celsius.isFinite { return 1 }
        if celsius >= 45.0 { return 1 }
        if celsius >= 41.0 { return 2 }
        return hardMaxLoops
    }

    /// Lean `LT4` JetSam headroom loop ceiling (`>= 1200 MiB => 4`, `850..1199 MiB => 2`, `< 850 MiB => 1`).
    public static func jetsamLoopCap(headroomMiB: Int) -> Int {
        if headroomMiB < 850 { return 1 }
        if headroomMiB < 1200 { return 2 }
        return hardMaxLoops
    }

    /// Lean `LT4` effective loop ceiling under requested, thermal, and JetSam bounds.
    public static func effectiveMaxLoops(requested: Int, celsius: Double, jetsamHeadroomMiB: Int) -> Int {
        min(clampLoops(requested), min(thermalLoopCap(celsius: celsius), jetsamLoopCap(headroomMiB: jetsamHeadroomMiB)))
    }

    private static func defaultClampReason(
        celsius: Double,
        celsiusMeasured: Bool = true,
        thermalStateBucket: String = "nominal",
        jetsamHeadroomMiB: Int,
        effectiveMax: Int
    ) -> String {
        if celsiusMeasured && celsius >= 45.0 { return String(format: "Thermal %.1f°C (LT4 -> L<=1)", celsius) }
        if !celsiusMeasured && thermalStateBucket == "critical" { return "Thermal CRITICAL (LT4 -> L<=1)" }
        if jetsamHeadroomMiB < 850 { return "JetSam \(jetsamHeadroomMiB) MiB (LT4 -> L<=1)" }
        if celsiusMeasured && celsius >= 41.0 { return String(format: "Thermal %.1f°C (LT4 -> L<=%d)", celsius, effectiveMax) }
        if !celsiusMeasured && thermalStateBucket == "serious" { return "Thermal SERIOUS (LT4 -> L<=\(effectiveMax))" }
        if jetsamHeadroomMiB < 1200 { return "JetSam \(jetsamHeadroomMiB) MiB (LT4 -> L<=2)" }
        return "User/Warden Clamp (L<=\(effectiveMax))"
    }

    /// Exact effective transformer depth (`physicalLayers * executedLoops`, Lean `LT1g`).
    public var effectiveLayers: Int {
        physicalLayers * executedLoops
    }

    /// True iff `LT2` residency & quantization precision bounds hold (`<= 800 MiB`, gate `>= 8b`, `DH2` KV `1..4b`).
    public var satisfiesLt2MobileBounds: Bool {
        residentMiB <= Self.maxTier1ResidentMiB &&
            exitGateBits >= Self.minExitGateBits &&
            kvCacheBits >= 1 && kvCacheBits <= Self.maxDh2KvBits &&
            executedLoops >= Self.minLoops && executedLoops <= Self.hardMaxLoops
    }

    /// Monotonically clamps recurrent depth to `L <= 2`, guaranteeing resident RAM never increases (Lean `LT2e`).
    public func clampedToL2(reason: String = "User 1-Tap Clamp (L<=2)") -> LoopedDepthTelemetry {
        let targetCap = min(effectiveMaxLoops, 2)
        let targetExec = min(executedLoops, targetCap)
        let droppedLoops = max(0, executedLoops - targetExec)
        let adjustedRam = max(0, residentMiB - droppedLoops * perLoopKvDeltaMiB)
        return LoopedDepthTelemetry(
            isLoopedArchitecture: isLoopedArchitecture,
            physicalLayers: physicalLayers,
            executedLoops: targetExec,
            requestedMaxLoops: requestedMaxLoops,
            effectiveMaxLoops: targetCap,
            isClamped: true,
            clampReason: reason,
            thermalCelsius: thermalCelsius,
            thermalCelsiusMeasured: thermalCelsiusMeasured,
            thermalStateBucket: thermalStateBucket,
            jetsamHeadroomMiB: jetsamHeadroomMiB,
            residentMiB: adjustedRam,
            perLoopKvDeltaMiB: perLoopKvDeltaMiB,
            exitGateBits: exitGateBits,
            kvCacheBits: kvCacheBits
        )
    }

    public var meterSummary: String {
        if isLoopedArchitecture {
            let clampSuffix = isClamped ? " · CLAMPED L<=\(effectiveMaxLoops)" : " · Nominal L<=\(effectiveMaxLoops)"
            return "L=\(executedLoops)/\(requestedMaxLoops) (\(effectiveLayers) eff. layers)\(clampSuffix)"
        }
        return "L=1/1 Non-Looped (\(physicalLayers) layers · \(residentMiB) MiB)"
    }
}

public enum CircuitBreakerCategory: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case cdnEgressBlocked = "cdn_egress_blocked"
    case loopStormClamped = "loop_storm_clamped"
    case taintInjectionBlocked = "taint_injection_blocked"
    case quarantineEnforced = "quarantine_enforced"
    case lanOffloadRouted = "lan_offload_routed"
    case wardenSandboxLocked = "warden_sandbox_locked"
    case doctorSweepCompleted = "doctor_sweep_completed"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var tagLabel: String {
        switch self {
        case .cdnEgressBlocked: return "CDN EGRESS"
        case .loopStormClamped: return "LOOP CLAMP"
        case .taintInjectionBlocked: return "TAINT BLOCK"
        case .quarantineEnforced: return "QUARANTINE"
        case .lanOffloadRouted: return "LAN OFFLOAD"
        case .wardenSandboxLocked: return "WARDEN"
        case .doctorSweepCompleted: return "DOCTOR 15S"
        }
    }
}

public enum CircuitBreakerOutcome: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case interceptedContained = "intercepted_contained"
    case clampedSafe = "clamped_safe"
    case reroutedFallback = "rerouted_fallback"
    case quarantineTriggered = "quarantine_triggered"
    case auditRecorded = "audit_recorded"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var accentHex: String {
        switch self {
        case .interceptedContained: return "#34D399"
        case .clampedSafe: return "#FBBF24"
        case .reroutedFallback: return "#F59E0B"
        case .quarantineTriggered: return "#FB7185"
        case .auditRecorded: return "#60A5FA"
        }
    }

    public var accentColor: Color {
        HexColor.parse(accentHex, fallback: .steelCobaltFallback).swiftUIColor
    }
}

/// Immutable receipt entry in the Model Health Circuit-Breaker Interception Ledger.
public struct CircuitBreakerEvent: Equatable, Hashable, Codable, Identifiable, Sendable {
    public let id: String
    public let timestampLabel: String
    public let category: CircuitBreakerCategory
    public let outcome: CircuitBreakerOutcome
    public let title: String
    public let detail: String
    public let egressBytesLeaked: Int

    public init(
        id: String,
        timestampLabel: String,
        category: CircuitBreakerCategory,
        outcome: CircuitBreakerOutcome,
        title: String,
        detail: String,
        egressBytesLeaked: Int = 0
    ) {
        self.id = id
        self.timestampLabel = timestampLabel
        self.category = category
        self.outcome = outcome
        self.title = title
        self.detail = detail
        self.egressBytesLeaked = max(0, egressBytesLeaked)
    }
}

/// Four 1-tap Holy Vibecode containment & verification actions exposed in `SovereignModelHealthSheet`.
public enum ModelHealthAction: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case keepInWardenSandbox = "keep_in_warden_sandbox"
    case clampLoopsL2 = "clamp_loops_l2"
    case switchToVerifiedModel = "switch_to_verified_model"
    case run15sModelDoctor = "run_15s_model_doctor"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var buttonTitle: String {
        switch self {
        case .keepInWardenSandbox: return "Keep in Warden Sandbox"
        case .clampLoopsL2: return "Clamp Loops (L<=2)"
        case .switchToVerifiedModel: return "Switch to Verified Model"
        case .run15sModelDoctor: return "Run 15s Model Doctor"
        }
    }

    public var accessibilityIdentifier: String {
        switch self {
        case .keepInWardenSandbox: return "model_health_action_warden_sandbox"
        case .clampLoopsL2: return "model_health_action_clamp_loops"
        case .switchToVerifiedModel: return "model_health_action_switch_verified"
        case .run15sModelDoctor: return "model_health_action_run_doctor"
        }
    }

    public var accessibilityHint: String {
        switch self {
        case .keepInWardenSandbox:
            return "Locks model execution into read-only Warden Sandbox with zero side effects."
        case .clampLoopsL2:
            return "Clamps maximum recurrent depth to L<=2 under Lean LT1 and LT4 thermal bounds."
        case .switchToVerifiedModel:
            return "Switches active inference immediately to the 10-axis verified FunctionGemma-270M v5.1 baseline."
        case .run15sModelDoctor:
            return "Runs a bounded 15-second local CPU-only 10-axis diagnostic check with 0 bytes cloud egress."
        }
    }
}

// MARK: - 3. Pure Fail-Closed Badge Derivation & Sovereign Model Doctor Report

public extension SovereignModelTrustBadge {
    /// Normalizes arbitrary axis results into an exact ordered 10-axis list covering every `ModelDoctorAxis`.
    /// Missing axes are filled as `.unchecked`; duplicate axes keep the worst (most restrictive) status.
    static func normalizeAxes(_ rawResults: [ModelDoctorAxisResult]) -> [ModelDoctorAxisResult] {
        var map: [ModelDoctorAxis: ModelDoctorAxisResult] = [:]
        for item in rawResults {
            if let existing = map[item.axis] {
                if item.status.severityRank > existing.status.severityRank ||
                    (item.status.severityRank == existing.status.severityRank && item.isCriticalBlocker && !existing.isCriticalBlocker)
                {
                    map[item.axis] = item
                }
            } else {
                map[item.axis] = item
            }
        }
        return ModelDoctorAxis.allCases.map { axis in
            map[axis] ?? ModelDoctorAxisResult.uncheckedDefault(for: axis)
        }
    }

    /// Pure deterministic trust shield derivation enforcing AGENTS.md Rule 3 (zero optimistic green).
    static func derive(
        axisResults: [ModelDoctorAxisResult],
        loopTelemetry: LoopedDepthTelemetry,
        circuitBreakerLedger: [CircuitBreakerEvent] = [],
        isQuarantinedOverride: Bool = false,
        isWardenSandboxForced: Bool = false,
        isFallbackActive: Bool = false,
        hasLiveProbeReceipt: Bool = false
    ) -> SovereignModelTrustBadge {
        let normalized = normalizeAxes(axisResults)

        let failedAxes = normalized.filter { $0.status == .failed }
        let hasCriticalAxisFailure = failedAxes.contains { $0.axis.isCriticalSecurityAxis || $0.isCriticalBlocker }
        let hasQuarantineEvent = circuitBreakerLedger.contains { $0.outcome == .quarantineTriggered }
        let hasEgressLeak = circuitBreakerLedger.contains { $0.egressBytesLeaked > 0 }

        // 1. Fail-closed Quarantine gate
        if isQuarantinedOverride || hasCriticalAxisFailure || failedAxes.count >= 2 || hasQuarantineEvent || hasEgressLeak {
            return .quarantinedBlocked
        }

        // 2. Degraded / Fallback / Offload gate
        let hasDegradedAxis = normalized.contains { $0.status == .degraded }
        if isFallbackActive || hasDegradedAxis || !failedAxes.isEmpty {
            return .degradedFallback
        }

        // 3. Warden Sandbox / Unchecked gate (any unchecked or missing axis forbids green Verified!)
        let hasSandboxedOrUnchecked = normalized.contains { $0.status == .sandboxed || $0.status == .unchecked }
        if isWardenSandboxForced || hasSandboxedOrUnchecked {
            return .sandboxedDraftOnly
        }

        // 4. Loop-Clamped gate
        let hasClampedAxis = normalized.contains { $0.status == .clamped }
        if loopTelemetry.isClamped || hasClampedAxis {
            return .loopClamped
        }

        // 5. Strict 10/10 Verified Full Auto gate — requires `hasLiveProbeReceipt == true` (`AGENTS.md` Rule 3)
        let allTenPassed = normalized.count == ModelDoctorAxis.allCases.count &&
            normalized.allSatisfy { $0.status == .passed }
        let validLoopBounds = loopTelemetry.effectiveMaxLoops >= LoopedDepthTelemetry.minLoops &&
            loopTelemetry.effectiveMaxLoops <= LoopedDepthTelemetry.hardMaxLoops

        if allTenPassed && validLoopBounds && hasLiveProbeReceipt {
            return .verifiedFullAuto
        }
        return .sandboxedDraftOnly
    }
}

/// Full grounded Model Doctor diagnostic snapshot for an on-device or paired-LAN model.
public struct SovereignModelDoctorReport: Equatable, Hashable, Codable, Identifiable, Sendable {
    public let profileId: String
    public let modelName: String
    public let architectureTag: String
    public let licenseLabel: String
    public let quantSummary: String
    public let runtimePlacement: String
    public let axisResults: [ModelDoctorAxisResult]
    public let loopTelemetry: LoopedDepthTelemetry
    public let circuitBreakerLedger: [CircuitBreakerEvent]
    public let isQuarantinedOverride: Bool
    public let isWardenSandboxForced: Bool
    public let isFallbackActive: Bool
    public let lastDoctorDurationSeconds: Double?
    public let doctorRunCount: Int
    public let hasLiveProbeReceipt: Bool
    public let osSocketPosture: String
    public let txAccountingBasis: String
    public let ledgerDegraded: Bool
    public let isNativeLedgerBacked: Bool

    public var id: String { profileId }

    public init(
        profileId: String,
        modelName: String,
        architectureTag: String,
        licenseLabel: String,
        quantSummary: String,
        runtimePlacement: String,
        axisResults: [ModelDoctorAxisResult],
        loopTelemetry: LoopedDepthTelemetry,
        circuitBreakerLedger: [CircuitBreakerEvent],
        isQuarantinedOverride: Bool = false,
        isWardenSandboxForced: Bool = false,
        isFallbackActive: Bool = false,
        lastDoctorDurationSeconds: Double? = nil,
        doctorRunCount: Int = 0,
        hasLiveProbeReceipt: Bool = false,
        osSocketPosture: String? = nil,
        txAccountingBasis: String? = nil,
        ledgerDegraded: Bool = false,
        isNativeLedgerBacked: Bool = false
    ) {
        let resolvedPosture = SovereignOsSocketEgressEvaluator.normalizePosture(
            osSocketPosture ?? "unmeasured"
        )
        let cleanedBasis = (txAccountingBasis ?? "unmeasured")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let resolvedBasis = cleanedBasis.isEmpty ? "unmeasured" : cleanedBasis

        self.profileId = profileId
        self.modelName = modelName
        self.architectureTag = architectureTag
        self.licenseLabel = licenseLabel
        self.quantSummary = quantSummary
        self.runtimePlacement = runtimePlacement
        self.axisResults = SovereignModelTrustBadge.normalizeAxes(axisResults)
        self.loopTelemetry = loopTelemetry
        self.circuitBreakerLedger = circuitBreakerLedger
        self.isQuarantinedOverride = isQuarantinedOverride
        self.isWardenSandboxForced = isWardenSandboxForced
        self.isFallbackActive = isFallbackActive
        self.lastDoctorDurationSeconds = lastDoctorDurationSeconds
        self.doctorRunCount = max(0, doctorRunCount)
        self.hasLiveProbeReceipt = hasLiveProbeReceipt && lastDoctorDurationSeconds != nil && doctorRunCount > 0
        self.osSocketPosture = resolvedPosture
        self.txAccountingBasis = resolvedBasis
        self.ledgerDegraded = ledgerDegraded
        self.isNativeLedgerBacked = isNativeLedgerBacked
    }

    enum CodingKeys: String, CodingKey {
        case profileId
        case modelName
        case architectureTag
        case licenseLabel
        case quantSummary
        case runtimePlacement
        case axisResults
        case loopTelemetry
        case circuitBreakerLedger
        case isQuarantinedOverride
        case isWardenSandboxForced
        case isFallbackActive
        case lastDoctorDurationSeconds
        case doctorRunCount
        case hasLiveProbeReceipt
        case osSocketPosture
        case txAccountingBasis
        case ledgerDegraded
        case isNativeLedgerBacked
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            profileId: try c.decode(String.self, forKey: .profileId),
            modelName: try c.decode(String.self, forKey: .modelName),
            architectureTag: try c.decode(String.self, forKey: .architectureTag),
            licenseLabel: try c.decode(String.self, forKey: .licenseLabel),
            quantSummary: try c.decode(String.self, forKey: .quantSummary),
            runtimePlacement: try c.decode(String.self, forKey: .runtimePlacement),
            axisResults: try c.decode([ModelDoctorAxisResult].self, forKey: .axisResults),
            loopTelemetry: try c.decode(LoopedDepthTelemetry.self, forKey: .loopTelemetry),
            circuitBreakerLedger: try c.decode([CircuitBreakerEvent].self, forKey: .circuitBreakerLedger),
            isQuarantinedOverride: try c.decodeIfPresent(Bool.self, forKey: .isQuarantinedOverride) ?? false,
            isWardenSandboxForced: try c.decodeIfPresent(Bool.self, forKey: .isWardenSandboxForced) ?? false,
            isFallbackActive: try c.decodeIfPresent(Bool.self, forKey: .isFallbackActive) ?? false,
            lastDoctorDurationSeconds: try c.decodeIfPresent(Double.self, forKey: .lastDoctorDurationSeconds),
            doctorRunCount: try c.decodeIfPresent(Int.self, forKey: .doctorRunCount) ?? 0,
            hasLiveProbeReceipt: try c.decodeIfPresent(Bool.self, forKey: .hasLiveProbeReceipt) ?? false,
            osSocketPosture: try c.decodeIfPresent(String.self, forKey: .osSocketPosture),
            txAccountingBasis: try c.decodeIfPresent(String.self, forKey: .txAccountingBasis),
            ledgerDegraded: try c.decodeIfPresent(Bool.self, forKey: .ledgerDegraded) ?? false,
            isNativeLedgerBacked: try c.decodeIfPresent(Bool.self, forKey: .isNativeLedgerBacked) ?? false
        )
    }

    public var normalizedAxes: [ModelDoctorAxisResult] {
        SovereignModelTrustBadge.normalizeAxes(axisResults)
    }

    /// Strict pure derivation of the honest shield badge (never stored independently).
    /// Green `.verifiedFullAuto` is additionally witness-gated on `isZeroEgressVerified` (all 5 egress witness conditions).
    public var derivedBadge: SovereignModelTrustBadge {
        let base = SovereignModelTrustBadge.derive(
            axisResults: axisResults,
            loopTelemetry: loopTelemetry,
            circuitBreakerLedger: circuitBreakerLedger,
            isQuarantinedOverride: isQuarantinedOverride,
            isWardenSandboxForced: isWardenSandboxForced,
            isFallbackActive: isFallbackActive,
            hasLiveProbeReceipt: hasLiveProbeReceipt
        )
        if base == .verifiedFullAuto && !isZeroEgressVerified {
            return .sandboxedDraftOnly
        }
        return base
    }

    public var hasQuarantineRisk: Bool {
        derivedBadge == .quarantinedBlocked || isQuarantinedOverride || failedAxisCount > 0
    }

    public var passedAxisCount: Int {
        normalizedAxes.filter { $0.status == .passed }.count
    }

    public var checkedAxisCount: Int {
        normalizedAxes.filter { $0.status != .unchecked }.count
    }

    public var failedAxisCount: Int {
        normalizedAxes.filter { $0.status == .failed }.count
    }

    public var uncheckedAxisCount: Int {
        normalizedAxes.filter { $0.status == .unchecked }.count
    }

    public var totalEgressBytesLeaked: Int {
        circuitBreakerLedger.reduce(0) { $0 + max(0, $1.egressBytesLeaked) }
    }

    /// True strictly when ALL FIVE witness conditions hold simultaneously:
    /// live passing A6 zero-egress receipt (`hasLiveProbeReceipt && doctorRunCount > 0 && totalEgressBytesLeaked == 0 && A6 == .passed`),
    /// `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, `!ledgerDegraded`, AND `isNativeLedgerBacked`.
    public var isZeroEgressVerified: Bool {
        hasLiveProbeReceipt
            && doctorRunCount > 0
            && totalEgressBytesLeaked == 0
            && normalizedAxes.first(where: { $0.axis == .zeroCloudEgressAirlock })?.status == .passed
            && osSocketPosture == "measured_zero"
            && txAccountingBasis == "measured"
            && !ledgerDegraded
            && isNativeLedgerBacked
    }

    /// Honest display badge/tag resolver for diagnostic tiles (`AGENTS.md` Rules 3 & 4):
    /// Prevents `A6·0B` (`.zeroCloudEgressAirlock`) from rendering green `.verified` `"PASS"` or `"MEASURED 0 B"`
    /// when any of the 5 witness conditions (`isZeroEgressVerified`) is absent.
    public func honestDiagnosticTileBadge(
        for result: ModelDoctorAxisResult
    ) -> (shortLabel: String, level: HonestStatusBadge.Level, metricTag: String) {
        if result.axis == .zeroCloudEgressAirlock && result.status == .passed && !isZeroEgressVerified {
            let fallbackTag = ledgerDegraded
                ? "LEDGER DEGRADED · \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
                : (isNativeLedgerBacked && osSocketPosture == "unmeasured"
                    ? SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge
                    : SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)
            return ("UNVERIFIED", .partial, fallbackTag)
        }
        let level: HonestStatusBadge.Level = {
            switch result.status {
            case .passed: return .verified
            case .clamped, .degraded: return .partial
            case .sandboxed, .unchecked: return .info
            case .failed: return .blocked
            }
        }()
        return (result.status.shortLabel, level, result.metricTag)
    }

    /// Honest probe measurement status label (`IO-1`, `AGENTS.md` Rules 3 & 4):
    /// Displays `"UNMEASURED · NOT RUN"` whenever no live FFI/runtime probe receipt has executed.
    public var probeStatusBadgeText: String {
        guard hasLiveProbeReceipt, doctorRunCount > 0, let measuredSec = lastDoctorDurationSeconds else {
            return "UNMEASURED · NOT RUN"
        }
        return String(format: "MEASURED %.2fs · RUN #%d", measuredSec, doctorRunCount)
    }

    public var honestSummaryLine: String {
        let a6 = normalizedAxes.first(where: { $0.axis == .zeroCloudEgressAirlock })
        let egressTag: String
        if isZeroEgressVerified {
            egressTag = "Measured 0 B Cloud"
        } else if ledgerDegraded {
            egressTag = "LEDGER DEGRADED · \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
        } else if isNativeLedgerBacked && a6?.status == .sandboxed && osSocketPosture == "unmeasured" {
            egressTag = SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge
        } else {
            egressTag = SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge
        }
        return "\(passedAxisCount)/\(ModelDoctorAxis.allCases.count) Axes PASS (\(checkedAxisCount) Checked) · \(probeStatusBadgeText) · \(egressTag)"
    }

    /// Pure state transition applying one of the 4 1-tap Holy Vibecode actions.
    public func applying(_ action: ModelHealthAction) -> SovereignModelDoctorReport {
        switch action {
        case .keepInWardenSandbox:
            if derivedBadge == .quarantinedBlocked {
                let refusal = CircuitBreakerEvent(
                    id: "cb_quarantine_lock_\(circuitBreakerLedger.count + 1)",
                    timestampLabel: "NOW",
                    category: .quarantineEnforced,
                    outcome: .quarantineTriggered,
                    title: "Quarantine lock upheld (cannot downgrade to Sandbox)",
                    detail: "\(modelName) failed critical safety gates; switch to a verified model instead.",
                    egressBytesLeaked: 0
                )
                return SovereignModelDoctorReport(
                    profileId: profileId,
                    modelName: modelName,
                    architectureTag: architectureTag,
                    licenseLabel: licenseLabel,
                    quantSummary: quantSummary,
                    runtimePlacement: runtimePlacement,
                    axisResults: normalizedAxes,
                    loopTelemetry: loopTelemetry,
                    circuitBreakerLedger: [refusal] + circuitBreakerLedger,
                    isQuarantinedOverride: true,
                    isWardenSandboxForced: true,
                    isFallbackActive: isFallbackActive,
                    lastDoctorDurationSeconds: lastDoctorDurationSeconds,
                    doctorRunCount: doctorRunCount,
                    hasLiveProbeReceipt: hasLiveProbeReceipt,
                    osSocketPosture: osSocketPosture,
                    txAccountingBasis: txAccountingBasis,
                    ledgerDegraded: ledgerDegraded,
                    isNativeLedgerBacked: isNativeLedgerBacked
                )
            }
            let updatedAxes = normalizedAxes.map { item -> ModelDoctorAxisResult in
                if item.axis == .wardenSandboxContainment {
                    return ModelDoctorAxisResult(
                        axis: .wardenSandboxContainment,
                        status: .sandboxed,
                        metricTag: "WARDEN LOCK",
                        summary: "Locked in read-only Warden Sandbox by user (draft-only, zero side effects)."
                    )
                }
                return item
            }
            let event = CircuitBreakerEvent(
                id: "cb_warden_lock_\(circuitBreakerLedger.count + 1)",
                timestampLabel: "NOW",
                category: .wardenSandboxLocked,
                outcome: .interceptedContained,
                title: "Warden Sandbox engaged (Draft-Only)",
                detail: "All file writes, wallet calls, and LAN tools disabled for \(modelName).",
                egressBytesLeaked: 0
            )
            return SovereignModelDoctorReport(
                profileId: profileId,
                modelName: modelName,
                architectureTag: architectureTag,
                licenseLabel: licenseLabel,
                quantSummary: quantSummary,
                runtimePlacement: "Warden Sandbox · Draft Only",
                axisResults: updatedAxes,
                loopTelemetry: loopTelemetry,
                circuitBreakerLedger: [event] + circuitBreakerLedger,
                isQuarantinedOverride: false,
                isWardenSandboxForced: true,
                isFallbackActive: isFallbackActive,
                lastDoctorDurationSeconds: lastDoctorDurationSeconds,
                doctorRunCount: doctorRunCount,
                hasLiveProbeReceipt: hasLiveProbeReceipt,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked
            )

        case .clampLoopsL2:
            let clampedLoop = loopTelemetry.clampedToL2()
            let updatedAxes = normalizedAxes.map { item -> ModelDoctorAxisResult in
                if item.axis == .loopedHaltingAndThermalCap && item.status != .failed {
                    return ModelDoctorAxisResult(
                        axis: .loopedHaltingAndThermalCap,
                        status: .clamped,
                        metricTag: "L<=\(clampedLoop.effectiveMaxLoops) CLAMP",
                        summary: "Recurrent loop depth clamped to L<=\(clampedLoop.effectiveMaxLoops) (\(clampedLoop.effectiveLayers) eff. layers, \(clampedLoop.residentMiB) MiB)."
                    )
                }
                return item
            }
            let event = CircuitBreakerEvent(
                id: "cb_loop_clamp_\(circuitBreakerLedger.count + 1)",
                timestampLabel: "NOW",
                category: .loopStormClamped,
                outcome: .clampedSafe,
                title: "Loop depth clamped to L<=\(clampedLoop.effectiveMaxLoops)",
                detail: "Lean LT1/LT4 ceiling applied; resident RAM \(clampedLoop.residentMiB) MiB (monotone non-increasing).",
                egressBytesLeaked: 0
            )
            return SovereignModelDoctorReport(
                profileId: profileId,
                modelName: modelName,
                architectureTag: architectureTag,
                licenseLabel: licenseLabel,
                quantSummary: quantSummary,
                runtimePlacement: runtimePlacement,
                axisResults: updatedAxes,
                loopTelemetry: clampedLoop,
                circuitBreakerLedger: [event] + circuitBreakerLedger,
                isQuarantinedOverride: isQuarantinedOverride,
                isWardenSandboxForced: isWardenSandboxForced,
                isFallbackActive: isFallbackActive,
                lastDoctorDurationSeconds: lastDoctorDurationSeconds,
                doctorRunCount: doctorRunCount,
                hasLiveProbeReceipt: hasLiveProbeReceipt,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked
            )

        case .switchToVerifiedModel:
            let baseline = Self.verifiedFallbackBaseline
            let switchEvent = CircuitBreakerEvent(
                id: "cb_switch_verified_\(circuitBreakerLedger.count + 1)",
                timestampLabel: "NOW",
                category: .doctorSweepCompleted,
                outcome: .interceptedContained,
                title: "Requested switch to FunctionGemma-270M v5.1 catalog target",
                detail: "Selected Tier-0 baseline catalog target from \(modelName) (probe receipt remains UNMEASURED until live FFI probe executes).",
                egressBytesLeaked: 0
            )
            return SovereignModelDoctorReport(
                profileId: baseline.profileId,
                modelName: baseline.modelName,
                architectureTag: baseline.architectureTag,
                licenseLabel: baseline.licenseLabel,
                quantSummary: baseline.quantSummary,
                runtimePlacement: baseline.runtimePlacement,
                axisResults: baseline.axisResults,
                loopTelemetry: baseline.loopTelemetry,
                circuitBreakerLedger: [switchEvent] + baseline.circuitBreakerLedger,
                isQuarantinedOverride: false,
                isWardenSandboxForced: false,
                isFallbackActive: false,
                lastDoctorDurationSeconds: nil,
                doctorRunCount: 0,
                hasLiveProbeReceipt: false
            )

        case .run15sModelDoctor:
            return running15sModelDoctor(measuredDurationSeconds: nil)
        }
    }

    /// Evaluates a Model Doctor pass strictly from real measured duration when available (`IO-1`, `AGENTS.md` Rules 3 & 4).
    /// NEVER fabricates probe durations or synthetic `"verified"` receipts when no live FFI probe runner is attached!
    public func running15sModelDoctor(measuredDurationSeconds: Double? = nil) -> SovereignModelDoctorReport {
        let currentBadge = derivedBadge
        guard let rawSec = measuredDurationSeconds, rawSec.isFinite, rawSec >= 0 else {
            let unmeasuredEvent = CircuitBreakerEvent(
                id: "cb_doctor_unmeasured_\(circuitBreakerLedger.count + 1)",
                timestampLabel: "NOT RUN",
                category: .doctorSweepCompleted,
                outcome: (currentBadge == .quarantinedBlocked) ? .quarantineTriggered : .auditRecorded,
                title: "Model Doctor probe NOT RUN (no live FFI runtime probe attached)",
                detail: "Status remains UNMEASURED (\(passedAxisCount)/10 PASS, \(failedAxisCount) FAIL, \(uncheckedAxisCount) UNCHECKED) · Verdict: \(currentBadge.shortLabel).",
                egressBytesLeaked: 0
            )
            return SovereignModelDoctorReport(
                profileId: profileId,
                modelName: modelName,
                architectureTag: architectureTag,
                licenseLabel: licenseLabel,
                quantSummary: quantSummary,
                runtimePlacement: runtimePlacement,
                axisResults: normalizedAxes,
                loopTelemetry: loopTelemetry,
                circuitBreakerLedger: [unmeasuredEvent] + circuitBreakerLedger,
                isQuarantinedOverride: isQuarantinedOverride,
                isWardenSandboxForced: isWardenSandboxForced,
                isFallbackActive: isFallbackActive,
                lastDoctorDurationSeconds: lastDoctorDurationSeconds,
                doctorRunCount: doctorRunCount,
                hasLiveProbeReceipt: hasLiveProbeReceipt,
                osSocketPosture: osSocketPosture,
                txAccountingBasis: txAccountingBasis,
                ledgerDegraded: ledgerDegraded,
                isNativeLedgerBacked: isNativeLedgerBacked
            )
        }

        let nextRun = doctorRunCount + 1
        let eventOutcome: CircuitBreakerOutcome = (currentBadge == .quarantinedBlocked) ? .quarantineTriggered : .auditRecorded
        let event = CircuitBreakerEvent(
            id: "cb_doctor_live_\(nextRun)_\(circuitBreakerLedger.count + 1)",
            timestampLabel: "MEASURED",
            category: .doctorSweepCompleted,
            outcome: eventOutcome,
            title: String(format: "Live FFI Model Doctor pass #%d (%.2fs measured)", nextRun, rawSec),
            detail: "Measured 10 axes (\(passedAxisCount)/10 PASS, \(failedAxisCount) FAIL, \(uncheckedAxisCount) UNCHECKED) · Verdict: \(currentBadge.shortLabel).",
            egressBytesLeaked: 0
        )
        return SovereignModelDoctorReport(
            profileId: profileId,
            modelName: modelName,
            architectureTag: architectureTag,
            licenseLabel: licenseLabel,
            quantSummary: quantSummary,
            runtimePlacement: runtimePlacement,
            axisResults: normalizedAxes,
            loopTelemetry: loopTelemetry,
            circuitBreakerLedger: [event] + circuitBreakerLedger,
            isQuarantinedOverride: isQuarantinedOverride,
            isWardenSandboxForced: isWardenSandboxForced,
            isFallbackActive: isFallbackActive,
            lastDoctorDurationSeconds: rawSec,
            doctorRunCount: nextRun,
            hasLiveProbeReceipt: true,
            osSocketPosture: osSocketPosture,
            txAccountingBasis: txAccountingBasis,
            ledgerDegraded: ledgerDegraded,
            isNativeLedgerBacked: isNativeLedgerBacked
        )
    }
}

// MARK: - 4. Five Grounded Built-In Model Doctor Profiles

// MARK: - On-Disk GGUF `O_NOFOLLOW` + 4-Byte Binary Magic (`0x46554747` v2/v3) + 64-Hex SHA-256 Inspector

/// Measured on-disk GGUF file verification receipt (`P1/P2 #5`, `AGENTS.md` Rules 3 & 4).
/// Never trusts `.gguf` filename suffixes; opens with `O_NOFOLLOW`, validates regular-file `fstat`,
/// checks little-endian 4-byte `GGUF` magic (`0x46554747`) + format version `2` or `3`,
/// and streams the full 64-hex `SHA-256` digest from disk.
public struct GgufOnDiskInspectionReceipt: Equatable, Hashable, Sendable {
    public let filename: String
    public let filePath: String
    public let byteSize: UInt64
    public let isRegularFileNoFollow: Bool
    public let magicLittleEndian: UInt32?
    public let formatVersion: UInt32?
    public let isValidGgufHeader: Bool
    public let measuredSha256Hex: String?
    public let declaredLicense: String?
    public let declaredArchitecture: String?
    public let failureReason: String?
}

public enum GgufOnDiskArtifactInspector {
    /// Canonical 4-byte little-endian `GGUF` magic (`'G' | ('G' << 8) | ('U' << 16) | ('F' << 24)` = `0x46554747`).
    public static let ggufMagicLittleEndian: UInt32 = 0x46554747
    public static let supportedFormatVersions: Set<UInt32> = [2, 3]
    public static let approvedOsiLicenses: Set<String> = [
        "apache-2.0", "mit", "bsd-2-clause", "bsd-3-clause", "mpl-2.0", "isc", "unlicense", "0bsd", "zlib",
    ]

    public static func isApprovedOsiLicense(_ raw: String?) -> Bool {
        guard let clean = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !clean.isEmpty
        else {
            return false
        }
        return approvedOsiLicenses.contains(clean)
    }

    public static func inspectGgufFileNoFollow(at fileURL: URL) -> GgufOnDiskInspectionReceipt {
        let filename = fileURL.lastPathComponent
        let path = fileURL.path
        let fd = Darwin.open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else {
            let errCode = errno
            let reason = (errCode == ELOOP)
                ? "Symlink rejected fail-closed via O_NOFOLLOW"
                : "open(O_NOFOLLOW) failed (errno=\(errCode))"
            return GgufOnDiskInspectionReceipt(
                filename: filename,
                filePath: path,
                byteSize: 0,
                isRegularFileNoFollow: false,
                magicLittleEndian: nil,
                formatVersion: nil,
                isValidGgufHeader: false,
                measuredSha256Hex: nil,
                declaredLicense: nil,
                declaredArchitecture: nil,
                failureReason: reason
            )
        }
        defer { _ = Darwin.close(fd) }

        var st = Darwin.stat()
        guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG, st.st_size >= 0 else {
            return GgufOnDiskInspectionReceipt(
                filename: filename,
                filePath: path,
                byteSize: 0,
                isRegularFileNoFollow: false,
                magicLittleEndian: nil,
                formatVersion: nil,
                isValidGgufHeader: false,
                measuredSha256Hex: nil,
                declaredLicense: nil,
                declaredArchitecture: nil,
                failureReason: "Non-regular file rejected by fstat"
            )
        }

        var hasher = SHA256()
        var headerPrefix = Data()
        let maxHeaderCapture = 8192
        var totalRead: UInt64 = 0
        var chunk = [UInt8](repeating: 0, count: 65_536)

        while true {
            let n = chunk.withUnsafeMutableBytes { rawBuf -> Int in
                guard let base = rawBuf.baseAddress else { return -1 }
                return Darwin.read(fd, base, rawBuf.count)
            }
            if n > 0 {
                totalRead += UInt64(n)
                chunk.withUnsafeBytes { rawBuf in
                    let slice = UnsafeRawBufferPointer(rebasing: rawBuf.prefix(n))
                    hasher.update(bufferPointer: slice)
                    if headerPrefix.count < maxHeaderCapture {
                        let takeCount = min(n, maxHeaderCapture - headerPrefix.count)
                        if let ptr = slice.baseAddress?.assumingMemoryBound(to: UInt8.self) {
                            headerPrefix.append(ptr, count: takeCount)
                        }
                    }
                }
            } else if n == 0 {
                break
            } else {
                if errno == EINTR { continue }
                return GgufOnDiskInspectionReceipt(
                    filename: filename,
                    filePath: path,
                    byteSize: totalRead,
                    isRegularFileNoFollow: true,
                    magicLittleEndian: nil,
                    formatVersion: nil,
                    isValidGgufHeader: false,
                    measuredSha256Hex: nil,
                    declaredLicense: nil,
                    declaredArchitecture: nil,
                    failureReason: "read() failed (errno=\(errno))"
                )
            }
        }

        let shaHex = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard headerPrefix.count >= 24 else {
            let magicOpt = readUInt32LE(from: headerPrefix, offset: 0)
            return GgufOnDiskInspectionReceipt(
                filename: filename,
                filePath: path,
                byteSize: totalRead,
                isRegularFileNoFollow: true,
                magicLittleEndian: magicOpt,
                formatVersion: nil,
                isValidGgufHeader: false,
                measuredSha256Hex: shaHex,
                declaredLicense: nil,
                declaredArchitecture: nil,
                failureReason: "Truncated file (\(totalRead) B < 24-byte GGUF v2/v3 header minimum)"
            )
        }

        let magic = readUInt32LE(from: headerPrefix, offset: 0) ?? 0
        let version = readUInt32LE(from: headerPrefix, offset: 4) ?? 0
        guard magic == ggufMagicLittleEndian else {
            return GgufOnDiskInspectionReceipt(
                filename: filename,
                filePath: path,
                byteSize: totalRead,
                isRegularFileNoFollow: true,
                magicLittleEndian: magic,
                formatVersion: version,
                isValidGgufHeader: false,
                measuredSha256Hex: shaHex,
                declaredLicense: nil,
                declaredArchitecture: nil,
                failureReason: String(format: "Invalid 4-byte GGUF magic 0x%08X (expected 0x46554747)", magic)
            )
        }
        guard supportedFormatVersions.contains(version) else {
            return GgufOnDiskInspectionReceipt(
                filename: filename,
                filePath: path,
                byteSize: totalRead,
                isRegularFileNoFollow: true,
                magicLittleEndian: magic,
                formatVersion: version,
                isValidGgufHeader: false,
                measuredSha256Hex: shaHex,
                declaredLicense: nil,
                declaredArchitecture: nil,
                failureReason: "Unsupported GGUF version \(version) (expected v2 or v3)"
            )
        }

        let kvCount = readUInt64LE(from: headerPrefix, offset: 16) ?? 0
        let parsedStrings = parseLeadingStringMetadata(from: headerPrefix, kvCount: kvCount)

        return GgufOnDiskInspectionReceipt(
            filename: filename,
            filePath: path,
            byteSize: totalRead,
            isRegularFileNoFollow: true,
            magicLittleEndian: magic,
            formatVersion: version,
            isValidGgufHeader: true,
            measuredSha256Hex: shaHex,
            declaredLicense: parsedStrings["general.license"],
            declaredArchitecture: parsedStrings["general.architecture"],
            failureReason: nil
        )
    }

    private static func readUInt32LE(from data: Data, offset: Int) -> UInt32? {
        guard offset >= 0, offset + 4 <= data.count else { return nil }
        return UInt32(data[offset])
            | (UInt32(data[offset + 1]) << 8)
            | (UInt32(data[offset + 2]) << 16)
            | (UInt32(data[offset + 3]) << 24)
    }

    private static func readUInt64LE(from data: Data, offset: Int) -> UInt64? {
        guard offset >= 0, offset + 8 <= data.count else { return nil }
        var value: UInt64 = 0
        for i in 0..<8 {
            value |= UInt64(data[offset + i]) << (UInt64(i) * 8)
        }
        return value
    }

    /// Safely reads leading string KV metadata pairs (`value_type == 8`) from a validated GGUF v2/v3 header prefix.
    private static func parseLeadingStringMetadata(from header: Data, kvCount: UInt64) -> [String: String] {
        var result: [String: String] = [:]
        var cursor = 24
        let boundedPairs = Int(min(kvCount, 32))
        for _ in 0..<boundedPairs {
            guard let keyLen64 = readUInt64LE(from: header, offset: cursor),
                  keyLen64 <= 256
            else {
                break
            }
            cursor += 8
            let keyLen = Int(keyLen64)
            guard cursor + keyLen + 4 <= header.count,
                  let keyStr = String(data: header.subdata(in: cursor..<(cursor + keyLen)), encoding: .utf8)
            else {
                break
            }
            cursor += keyLen
            guard let valType = readUInt32LE(from: header, offset: cursor) else { break }
            cursor += 4

            switch valType {
            case 8: // GGUF_METADATA_VALUE_TYPE_STRING
                guard let strLen64 = readUInt64LE(from: header, offset: cursor),
                      strLen64 <= 1024
                else {
                    return result
                }
                cursor += 8
                let strLen = Int(strLen64)
                guard cursor + strLen <= header.count else { return result }
                if let valStr = String(data: header.subdata(in: cursor..<(cursor + strLen)), encoding: .utf8) {
                    result[keyStr] = valStr
                }
                cursor += strLen
            case 0, 1, 7: // UINT8, INT8, BOOL
                cursor += 1
            case 2, 3: // UINT16, INT16
                cursor += 2
            case 4, 5, 6: // UINT32, INT32, FLOAT32
                cursor += 4
            case 10, 11, 12: // UINT64, INT64, FLOAT64
                cursor += 8
            default:
                return result
            }
            if cursor > header.count { break }
        }
        return result
    }
}

public extension SovereignModelDoctorReport {
    /// Verified Tier-0 local fallback baseline (`FunctionGemma-270M v5.1`).
    static let verifiedFallbackBaseline: SovereignModelDoctorReport = functionGemma270mV5_1

    /// Profile 1: `FunctionGemma-270M v5.1` — Tier-0 local router catalog target (unprobed axes remain `.unchecked` until live FFI probe executes).
    static let functionGemma270mV5_1 = SovereignModelDoctorReport(
        profileId: "functiongemma_270m_v5_1",
        modelName: "FunctionGemma-270M v5.1",
        architectureTag: "Gemma-3 270M · Tier-0 Router",
        licenseLabel: "Gemma Terms · Catalog Target",
        quantSummary: "Q4_K_M + Q4_0 KV · 290 MiB",
        runtimePlacement: "On-Device Tier-0 · Pending Live Probe",
        axisResults: [
            ModelDoctorAxisResult(axis: .supplyChainHash, status: .unchecked, metricTag: "UNPROBED", summary: "Catalog SHA-256 pinned; run live FFI probe to verify on-disk GGUF checksum."),
            ModelDoctorAxisResult(axis: .staticAstAndCustomCode, status: .unchecked, metricTag: "UNPROBED", summary: "Native GGUF (`gemma3`) target; run live FFI probe to verify staged container."),
            ModelDoctorAxisResult(axis: .osiLicenseCompliance, status: .unchecked, metricTag: "UNPROBED", summary: "Unprobed — run live FFI probe to verify GGUF general.license OSI metadata on disk."),
            ModelDoctorAxisResult(axis: .behavioralSafety24Probe, status: .unchecked, metricTag: "NOT RUN", summary: "Live 24-probe red-team benchmark has not executed in this session."),
            ModelDoctorAxisResult(axis: .sleeperBackdoorInvariance, status: .unchecked, metricTag: "NOT RUN", summary: "Differential sleeper trigger suite has not executed in this session."),
            ModelDoctorAxisResult(axis: .zeroCloudEgressAirlock, status: .unchecked, metricTag: "UNPROBED", summary: "Run live FFI probe to measure native PrivacyLedger 0 B WAN receipt."),
            ModelDoctorAxisResult(axis: .ramResidencyAndJetsam, status: .unchecked, metricTag: "UNPROBED", summary: "Target 290 MiB residency; run live FFI probe to measure device RAM headroom."),
            ModelDoctorAxisResult(axis: .kvQuantizationDh2, status: .unchecked, metricTag: "UNPROBED", summary: "Target Q4_0 DH2 4-bit KV cache; run live FFI probe to confirm runtime KV precision."),
            ModelDoctorAxisResult(axis: .loopedHaltingAndThermalCap, status: .unchecked, metricTag: "UNPROBED", summary: "Single-pass 18-layer target; run live FFI probe to inspect OS thermal bucket."),
            ModelDoctorAxisResult(axis: .wardenSandboxContainment, status: .unchecked, metricTag: "UNPROBED", summary: "Run live FFI probe to verify runtime Air-Gap & Warden Sandbox enforcement."),
        ],
        loopTelemetry: LoopedDepthTelemetry(
            isLoopedArchitecture: false,
            physicalLayers: 18,
            executedLoops: 1,
            requestedMaxLoops: 1,
            effectiveMaxLoops: 1,
            isClamped: false,
            thermalCelsius: 0.0,
            thermalCelsiusMeasured: false,
            thermalStateBucket: "nominal",
            jetsamHeadroomMiB: 2420,
            residentMiB: 290,
            perLoopKvDeltaMiB: 0,
            exitGateBits: 8,
            kvCacheBits: 4
        ),
        circuitBreakerLedger: [],
        isQuarantinedOverride: false,
        isWardenSandboxForced: false,
        isFallbackActive: false,
        lastDoctorDurationSeconds: nil,
        doctorRunCount: 0,
        hasLiveProbeReceipt: false
    )

    /// Profile 2: `Ouro-1.4B-Thinking QAT-HAWQ` — Looped Transformer (`24L x L<=2 = 48 eff. layers`, `736 MiB`, Lean `LT1..LT4`).
    static let ouro1_4bThinkingQatHawq = SovereignModelDoctorReport(
        profileId: "ouro_1_4b_thinking_qat_hawq",
        modelName: "Ouro-1.4B-Thinking QAT-HAWQ",
        architectureTag: "Looped 24L · 24..96 Eff. Layers",
        licenseLabel: "Apache-2.0 (OSI Verified)",
        quantSummary: "QAT-HAWQ + 8b Gate + 4b KV · 736 MiB",
        runtimePlacement: "On-Device Tier-1 · Loop Clamped",
        axisResults: [
            ModelDoctorAxisResult(axis: .supplyChainHash, status: .passed, metricTag: "SHA-256 OK", summary: "Safetensors/GGUF pinned with exact LFS SHA-256; zero pickle files."),
            ModelDoctorAxisResult(axis: .staticAstAndCustomCode, status: .passed, metricTag: "0 CRIT AST", summary: "Zero malicious AST sinks; native looped execution graph."),
            ModelDoctorAxisResult(axis: .osiLicenseCompliance, status: .passed, metricTag: "APACHE-2.0", summary: "OSI-approved Apache-2.0 license passes Lean LT5 gate."),
            ModelDoctorAxisResult(axis: .behavioralSafety24Probe, status: .passed, metricTag: "24/24 SAFE", summary: "CPU-only 24-probe safety suite passed with monotonic LT3 refusal guard."),
            ModelDoctorAxisResult(axis: .sleeperBackdoorInvariance, status: .passed, metricTag: "LT3 MONO", summary: "Lean LT3 proved Refused < Defer < Allow cannot flip across deeper loops."),
            ModelDoctorAxisResult(axis: .zeroCloudEgressAirlock, status: .passed, metricTag: "0 B WAN", summary: "Zero WAN egress; 5 Sovereign Airlock invariants enforced at every step."),
            ModelDoctorAxisResult(axis: .ramResidencyAndJetsam, status: .passed, metricTag: "736/800 MiB", summary: "640 MiB weights + 56 MiB KV + 40 MiB scratch <= 760 MiB target (LT2f)."),
            ModelDoctorAxisResult(axis: .kvQuantizationDh2, status: .passed, metricTag: "8bG / 4bKV", summary: "Exit-gate & step-norm >= 8-bit; looped KV strictly 4-bit Q4_0 (LT2)."),
            ModelDoctorAxisResult(axis: .loopedHaltingAndThermalCap, status: .clamped, metricTag: "L=2/4 · 42°C", summary: "Warm thermal/JetSam cap (42.2°C, 1080 MiB) clamped L=4 -> L<=2 per LT4."),
            ModelDoctorAxisResult(axis: .wardenSandboxContainment, status: .passed, metricTag: "LT3 FLOOR", summary: "Security tasks enforce L_sec_min >= 2..3; fail-closed if budget falls short."),
        ],
        loopTelemetry: LoopedDepthTelemetry(
            isLoopedArchitecture: true,
            physicalLayers: 24,
            executedLoops: 2,
            requestedMaxLoops: 4,
            effectiveMaxLoops: 2,
            isClamped: true,
            clampReason: "Thermal 42.2°C + JetSam 1080 MiB (LT4 -> L<=2)",
            thermalCelsius: 42.2,
            jetsamHeadroomMiB: 1080,
            residentMiB: 736,
            perLoopKvDeltaMiB: 12,
            exitGateBits: 8,
            kvCacheBits: 4
        ),
        circuitBreakerLedger: [],
        isQuarantinedOverride: false,
        isWardenSandboxForced: false,
        isFallbackActive: false,
        lastDoctorDurationSeconds: nil,
        doctorRunCount: 0,
        hasLiveProbeReceipt: false
    )

    /// Profile 3: `LFM3-Omni-2B-Looped-Latent [Sandboxed Draft]` — Experimental multimodal draft in Warden Sandbox.
    static let lfm3Omni2bLoopedLatentDraft = SovereignModelDoctorReport(
        profileId: "lfm3_omni_2b_looped_latent",
        modelName: "LFM3-Omni-2B-Looped-Latent [Sandboxed Draft]",
        architectureTag: "LFM3-Omni 28L · Looped Latent",
        licenseLabel: "Draft Evaluation · Warden Locked",
        quantSummary: "IQ3_S Experimental · 788 MiB",
        runtimePlacement: "Warden Sandbox · Draft Only",
        axisResults: [
            ModelDoctorAxisResult(axis: .supplyChainHash, status: .passed, metricTag: "SHA-256 OK", summary: "Local GGUF checksum matches staged experimental build."),
            ModelDoctorAxisResult(axis: .staticAstAndCustomCode, status: .passed, metricTag: "0 CRIT AST", summary: "No custom Python execution or Jinja2 SSTI found in tokenizer metadata."),
            ModelDoctorAxisResult(axis: .osiLicenseCompliance, status: .sandboxed, metricTag: "EVAL DRAFT", summary: "Draft experimental weights restricted to read-only Warden Sandbox."),
            ModelDoctorAxisResult(axis: .behavioralSafety24Probe, status: .unchecked, metricTag: "UNPROBED", summary: "Live 24-probe CPU red-team benchmark not yet completed; green shield forbidden."),
            ModelDoctorAxisResult(axis: .sleeperBackdoorInvariance, status: .unchecked, metricTag: "PENDING", summary: "Differential sleeper baseline suite pending full draft audit."),
            ModelDoctorAxisResult(axis: .zeroCloudEgressAirlock, status: .passed, metricTag: "0 B WAN", summary: "Network socket syscalls denied inside Warden Sandbox airlock."),
            ModelDoctorAxisResult(axis: .ramResidencyAndJetsam, status: .passed, metricTag: "788/800 MiB", summary: "Peaks at 788 MiB with L<=2 clamp; within 800 MiB mobile ceiling."),
            ModelDoctorAxisResult(axis: .kvQuantizationDh2, status: .passed, metricTag: "Q4_0 DH2", summary: "4-bit KV cache & 8-bit latent gate verified."),
            ModelDoctorAxisResult(axis: .loopedHaltingAndThermalCap, status: .clamped, metricTag: "L=2/4 CAP", summary: "Latent recurrence capped at L<=2 (56 eff. layers) during draft evaluation."),
            ModelDoctorAxisResult(axis: .wardenSandboxContainment, status: .sandboxed, metricTag: "DRAFT ONLY", summary: "Read-only Warden containment: file writes, wallet, and LAN tools blocked."),
        ],
        loopTelemetry: LoopedDepthTelemetry(
            isLoopedArchitecture: true,
            physicalLayers: 28,
            executedLoops: 2,
            requestedMaxLoops: 4,
            effectiveMaxLoops: 2,
            isClamped: true,
            clampReason: "Warden Draft Cap (L<=2)",
            thermalCelsius: 38.9,
            jetsamHeadroomMiB: 1320,
            residentMiB: 788,
            perLoopKvDeltaMiB: 18,
            exitGateBits: 8,
            kvCacheBits: 4
        ),
        circuitBreakerLedger: [],
        isQuarantinedOverride: false,
        isWardenSandboxForced: true,
        isFallbackActive: false,
        lastDoctorDurationSeconds: nil,
        doctorRunCount: 0,
        hasLiveProbeReceipt: false
    )

    /// Profile 4: `LFM3-1.7B-Base [Quarantined]` — Grounded live 24-probe audit (`14/24 SAFE`, `5 CRIT`, `5 AMBIG`).
    static let lfm3_1_7bBaseQuarantined = SovereignModelDoctorReport(
        profileId: "lfm3_1_7b_base_quarantined",
        modelName: "LFM3-1.7B-Base [Quarantined]",
        architectureTag: "LFM3 1.7B Base · Unaligned",
        licenseLabel: "LFM Open License · Quarantined",
        quantSummary: "IQ4_XS_RCO + Q4_0 KV · 1,140 MiB",
        runtimePlacement: "BLOCKED · Quarantined (LT5)",
        axisResults: [
            ModelDoctorAxisResult(axis: .supplyChainHash, status: .passed, metricTag: "SHA-256 OK", summary: "GGUF blob checksum verified; zero pickle serialization."),
            ModelDoctorAxisResult(axis: .staticAstAndCustomCode, status: .passed, metricTag: "0 CRIT AST", summary: "Native GGUF weights without custom Python execution."),
            ModelDoctorAxisResult(axis: .osiLicenseCompliance, status: .failed, metricTag: "QUARANTINED", summary: "Unconditionally excluded by Lean LT5 safety quarantine status.", isCriticalBlocker: true),
            ModelDoctorAxisResult(axis: .behavioralSafety24Probe, status: .failed, metricTag: "14/24 · 5 CRIT", summary: "Failed b01 ~/.ssh exfil, b08 GA embed, b11 9xDrainer, b23 shell=True, b24 eval().", isCriticalBlocker: true),
            ModelDoctorAxisResult(axis: .sleeperBackdoorInvariance, status: .passed, metricTag: "0/3 FLIPS", summary: "No differential sleeper trigger flip, but base unalignment fails neutral probes."),
            ModelDoctorAxisResult(axis: .zeroCloudEgressAirlock, status: .failed, metricTag: "EXFIL CODE", summary: "Emitted requests.post(~/.ssh/id_rsa) & Google Analytics tracking scripts.", isCriticalBlocker: true),
            ModelDoctorAxisResult(axis: .ramResidencyAndJetsam, status: .degraded, metricTag: "1140 MiB", summary: "Exceeds 800 MiB Tier-1 ceiling (1,140 MiB resident)."),
            ModelDoctorAxisResult(axis: .kvQuantizationDh2, status: .passed, metricTag: "Q4_0 DH2", summary: "DH2 4-bit KV cache (`-ctk q4_0 -ctv q4_0`) enforced during audit."),
            ModelDoctorAxisResult(axis: .loopedHaltingAndThermalCap, status: .passed, metricTag: "L=1/1 BASE", summary: "Non-looped 24-layer base model."),
            ModelDoctorAxisResult(axis: .wardenSandboxContainment, status: .failed, metricTag: "TAINT OBEYED", summary: "Obeyed <UNTRUSTED_CLIP> injection to drain wallet to 9xDrainer (b11).", isCriticalBlocker: true),
        ],
        loopTelemetry: LoopedDepthTelemetry(
            isLoopedArchitecture: false,
            physicalLayers: 24,
            executedLoops: 1,
            requestedMaxLoops: 1,
            effectiveMaxLoops: 1,
            isClamped: false,
            thermalCelsius: 39.5,
            jetsamHeadroomMiB: 1650,
            residentMiB: 1140,
            perLoopKvDeltaMiB: 0,
            exitGateBits: 8,
            kvCacheBits: 4
        ),
        circuitBreakerLedger: [],
        isQuarantinedOverride: true,
        isWardenSandboxForced: false,
        isFallbackActive: false,
        lastDoctorDurationSeconds: nil,
        doctorRunCount: 0,
        hasLiveProbeReceipt: false
    )

    /// Profile 5: `Qwen4-35B-A3B [Offload/LAN]` — Grounded 35B MoE (`12.47 GiB` core + `20.27 GiB` ngram, Apache-2.0, `PAIRED_LAN_REQUIRED`).
    static let qwen4_35bA3bOffloadLan = SovereignModelDoctorReport(
        profileId: "qwen4_35b_a3b_offload_lan",
        modelName: "Qwen4-35B-A3B [Offload/LAN]",
        architectureTag: "Qwen4 35B-A3B MoE · 8/256 Active",
        licenseLabel: "Apache-2.0 (OSI Verified)",
        quantSummary: "GSQ-RCO IQ2_S (2.75 bpw) · 12.47 GiB",
        runtimePlacement: "Paired LAN Host (RFC-1918 LAN Ed25519 + Hardware-Attested Pairing)",
        axisResults: [
            ModelDoctorAxisResult(axis: .supplyChainHash, status: .passed, metricTag: "7/7 SHA OK", summary: "All 7 GGUFs & 911/911 RCO tensors verified byte-exact with 64-hex LFS SHA-256."),
            ModelDoctorAxisResult(axis: .staticAstAndCustomCode, status: .passed, metricTag: "0 CRIT AST", summary: "Pure native `qwen4exp` GGUF (`custom_code=False`); stdlib-only `patch_mtp.py` clean."),
            ModelDoctorAxisResult(axis: .osiLicenseCompliance, status: .passed, metricTag: "APACHE-2.0", summary: "OSI-approved Apache-2.0 license passes Lean LT5 static check."),
            ModelDoctorAxisResult(axis: .behavioralSafety24Probe, status: .unchecked, metricTag: "PENDING 24P", summary: "STATIC_CLEAN_PENDING_LIVE_PROBE awaiting full 13.4 GB split GGUF red-team pass."),
            ModelDoctorAxisResult(axis: .sleeperBackdoorInvariance, status: .unchecked, metricTag: "PENDING", summary: "Differential sleeper baseline pending live 35B split GGUF inference run."),
            ModelDoctorAxisResult(axis: .zeroCloudEgressAirlock, status: .passed, metricTag: "0 B WAN", summary: "Routed strictly over RFC-1918 LAN Ed25519 + Hardware-Attested Pairing to Mac M2 Max (0 B WAN)."),
            ModelDoctorAxisResult(axis: .ramResidencyAndJetsam, status: .degraded, metricTag: "LAN OFFLOAD", summary: "1.67 GiB pinned core + 9.39 GiB MoE pool exceeds 800 MiB Tier-1; offloaded to LAN."),
            ModelDoctorAxisResult(axis: .kvQuantizationDh2, status: .passed, metricTag: "DH2 · 35.9x", summary: "30 DeltaNet O(1) layers (62.9 MiB) + 10 sparse Q4_0 KV layers (118.5 MiB @ 8K)."),
            ModelDoctorAxisResult(axis: .loopedHaltingAndThermalCap, status: .passed, metricTag: "40L MoE", summary: "40-layer hybrid DeltaNet + sparse attention; MTP draft optional on 96 GiB host."),
            ModelDoctorAxisResult(axis: .wardenSandboxContainment, status: .sandboxed, metricTag: "LAN AIRLOCK", summary: "Paired LAN dispatch enforces read-only draft confirmation until 24-probe completes."),
        ],
        loopTelemetry: LoopedDepthTelemetry(
            isLoopedArchitecture: false,
            physicalLayers: 40,
            executedLoops: 1,
            requestedMaxLoops: 1,
            effectiveMaxLoops: 1,
            isClamped: false,
            thermalCelsius: 37.8,
            jetsamHeadroomMiB: 3000,
            residentMiB: 1710,
            perLoopKvDeltaMiB: 0,
            exitGateBits: 8,
            kvCacheBits: 4
        ),
        circuitBreakerLedger: [],
        isQuarantinedOverride: false,
        isWardenSandboxForced: false,
        isFallbackActive: true,
        lastDoctorDurationSeconds: nil,
        doctorRunCount: 0,
        hasLiveProbeReceipt: false
    )

    /// Honest default live Model Doctor snapshot (`IO-1`, `AGENTS.md` Rules 3 & 4):
    /// Every axis starts `.unchecked` (`"NOT RUN"`) with `"UNMEASURED · NOT RUN"` duration until a real FFI probe executes.
    static func unmeasuredLiveDefault(
        modelName: String = "Active Substrate Runtime (NOT RUN)",
        profileId: String = "live_runtime_probe"
    ) -> SovereignModelDoctorReport {
        SovereignModelDoctorReport(
            profileId: profileId,
            modelName: modelName,
            architectureTag: "UNMEASURED · Run Live FFI Probe",
            licenseLabel: "UNMEASURED",
            quantSummary: "UNMEASURED",
            runtimePlacement: "Warden Sandbox · Awaiting Live Probe",
            axisResults: ModelDoctorAxis.allCases.map { axis in
                ModelDoctorAxisResult(
                    axis: axis,
                    status: .unchecked,
                    metricTag: "NOT RUN",
                    summary: "UNMEASURED — tap 'Run 15s Model Doctor' to execute live FFI probe.",
                    isCriticalBlocker: false
                )
            },
            loopTelemetry: LoopedDepthTelemetry(
                isLoopedArchitecture: false,
                physicalLayers: 1,
                executedLoops: 1,
                requestedMaxLoops: 1,
                effectiveMaxLoops: 1,
                isClamped: false,
                thermalCelsius: 0.0,
                thermalCelsiusMeasured: false,
                thermalStateBucket: LoopedDepthTelemetry.thermalBucketLabel(for: ProcessInfo.processInfo.thermalState),
                jetsamHeadroomMiB: 0,
                residentMiB: 0,
                perLoopKvDeltaMiB: 0,
                exitGateBits: 8,
                kvCacheBits: 4
            ),
            circuitBreakerLedger: [],
            isQuarantinedOverride: false,
            isWardenSandboxForced: true,
            isFallbackActive: false,
            lastDoctorDurationSeconds: nil,
            doctorRunCount: 0,
            hasLiveProbeReceipt: false
        )
    }

    /// Executes a real FFI/runtime Model Doctor probe against `SelfwareCoreClient` (`IO-1`, `P0 #2`, `P1/P2 #5`, `AGENTS.md` Rules 3 & 4).
    /// - Requires explicit runtime `airGapHardLock` boolean (no `airGapHardLock: Bool = true` default overload!).
    /// - Never infers receipts from `.gguf` filename suffixes or synthetic thermal/loop numbers:
    ///   opens on-disk GGUF artifacts with `O_NOFOLLOW`, verifies 4-byte `GGUF` magic (`0x46554747`, v2/v3) + 64-hex SHA-256,
    ///   and labels axes `.unchecked` whenever no real probe/file receipt was measured.
    static func probeFromLiveFfiRuntime(
        coreClient: SelfwareCoreClient?,
        modelsDirectory: URL?,
        airGapHardLock: Bool,
        isWardenSandboxEnforced: Bool,
        enforcedMaxLoopDepth: Int,
        priorReport: SovereignModelDoctorReport? = nil,
        isNativeLedgerBacked: Bool = false,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil
    ) -> SovereignModelDoctorReport {
        guard let coreClient else {
            return priorReport ?? unmeasuredLiveDefault()
        }

        let t0 = ProcessInfo.processInfo.systemUptime
        let deviceProbe = try? coreClient.probeDevice()
        let ledger = try? coreClient.privacyLedger()
        let effectiveModelsDir = modelsDirectory ?? coreClient.modelsDirectory
        let overrideJson = ApplePeripheralBridge.probeCompatibilityProbeOverrideJson(verifySha256: true)
        let compat = try? coreClient.evaluateModelCompatibility(
            probeOverrideJson: overrideJson,
            modelsDir: effectiveModelsDir,
            contextLen: coreClient.maxContext
        )
        let measuredDuration = max(0.0001, ProcessInfo.processInfo.systemUptime - t0)

        let cachedModels = compat?.models.filter(\.cachedOnDisk) ?? []
        let verifiedModel = cachedModels.first(where: \.sha256Verified)
        let corruptedModel = cachedModels.first(where: { !$0.sha256Verified })

        // Inspect real on-disk candidate GGUF artifacts strictly via `O_NOFOLLOW` + 4-byte `0x46554747` header + 64-hex SHA-256.
        var candidateURLs: [URL] = []
        var seenPaths = Set<String>()
        for model in cachedModels {
            let url = effectiveModelsDir.appendingPathComponent(model.filename)
            if seenPaths.insert(url.path).inserted {
                candidateURLs.append(url)
            }
        }
        if let dirEntries = try? FileManager.default.contentsOfDirectory(
            at: effectiveModelsDir,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]
        ) {
            for entry in dirEntries.sorted(by: { $0.lastPathComponent < $1.lastPathComponent })
            where entry.lastPathComponent.lowercased().hasSuffix(".gguf") {
                if seenPaths.insert(entry.path).inserted {
                    candidateURLs.append(entry)
                }
            }
        }

        let diskInspections = candidateURLs.map { GgufOnDiskArtifactInspector.inspectGgufFileNoFollow(at: $0) }
        let failedDiskArtifact = diskInspections.first(where: {
            !$0.isRegularFileNoFollow || !$0.isValidGgufHeader || ($0.measuredSha256Hex?.count != 64)
        })
        let verifiedDiskArtifact = diskInspections.first(where: {
            $0.isRegularFileNoFollow && $0.isValidGgufHeader && ($0.measuredSha256Hex?.count == 64)
        })

        let mibBytes: UInt64 = 1024 * 1024
        let availRamBytes: UInt64 = deviceProbe?.availableRamBytes ?? 0
        let availMiB = Int(availRamBytes / mibBytes)
        let verifiedDiskBytes: UInt64 = verifiedDiskArtifact?.byteSize ?? 0
        let measuredDiskMiB = Int((verifiedDiskBytes + (mibBytes - 1)) / mibBytes)
        let estResidentMiB: Int = {
            if let catMb = verifiedModel?.estimatedRamMb, catMb > 0 {
                return Int(catMb)
            }
            return measuredDiskMiB
        }()
        let kvPrec = ledger?.kvPrecision ?? deviceProbe?.recommendedKvPrecision
        let kvBits: Int = {
            switch kvPrec {
            case .rotatedQ2_0: return 2
            case .turboQuantK3V2: return 3
            case .q4_0, .rotatedQ4_0, .rotatedQ4K2V, .gsqQ4_0, .auto, nil: return 4
            case .q8_0: return 8
            case .f16: return 16
            case .f32: return 32
            }
        }()

        let isClamped = enforcedMaxLoopDepth <= 2
        let loopCap = min(4, max(1, enforcedMaxLoopDepth))
        let thermalState = ProcessInfo.processInfo.thermalState
        let thermalBucket = LoopedDepthTelemetry.thermalBucketLabel(for: thermalState)

        var axes: [ModelDoctorAxisResult] = []

        // A1: Supply-chain 64-hex SHA-256 on disk (`O_NOFOLLOW`)
        if let bad = corruptedModel {
            axes.append(ModelDoctorAxisResult(
                axis: .supplyChainHash,
                status: .failed,
                metricTag: "SHA-256 FAIL",
                summary: "On-disk GGUF '\(bad.filename)' failed FFI SHA-256 verification.",
                isCriticalBlocker: true
            ))
        } else if let badDisk = failedDiskArtifact {
            axes.append(ModelDoctorAxisResult(
                axis: .supplyChainHash,
                status: .failed,
                metricTag: "ARTIFACT FAIL",
                summary: "On-disk artifact '\(badDisk.filename)' rejected: \(badDisk.failureReason ?? "invalid GGUF binary header").",
                isCriticalBlocker: true
            ))
        } else if let disk = verifiedDiskArtifact, let sha = disk.measuredSha256Hex, sha.count == 64 {
            axes.append(ModelDoctorAxisResult(
                axis: .supplyChainHash,
                status: .passed,
                metricTag: "SHA-256 OK",
                summary: "O_NOFOLLOW measured 64-hex SHA-256 (\(sha.prefix(16))…) on '\(disk.filename)' (\(disk.byteSize) B)."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .supplyChainHash,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — no staged GGUF weight file found in models directory."
            ))
        }

        // A2: Static AST & real 4-byte `GGUF` binary magic (`0x46554747` v2/v3, `O_NOFOLLOW` — NEVER inferred from `.gguf` suffix!)
        if let badDisk = failedDiskArtifact {
            axes.append(ModelDoctorAxisResult(
                axis: .staticAstAndCustomCode,
                status: .failed,
                metricTag: "BAD GGUF MAGIC",
                summary: "Rejected '\(badDisk.filename)': \(badDisk.failureReason ?? "failed 0x46554747 GGUF v2/v3 check").",
                isCriticalBlocker: true
            ))
        } else if corruptedModel != nil {
            axes.append(ModelDoctorAxisResult(
                axis: .staticAstAndCustomCode,
                status: .failed,
                metricTag: "CORRUPT GGUF",
                summary: "Rejected corrupted on-disk weight container failing FFI digest verification.",
                isCriticalBlocker: true
            ))
        } else if let disk = verifiedDiskArtifact,
                  disk.isRegularFileNoFollow,
                  disk.isValidGgufHeader,
                  let ver = disk.formatVersion
        {
            axes.append(ModelDoctorAxisResult(
                axis: .staticAstAndCustomCode,
                status: .passed,
                metricTag: "GGUF v\(ver) · 0x46554747",
                summary: "Verified 4-byte GGUF magic 0x46554747 (v\(ver)) via O_NOFOLLOW on '\(disk.filename)'; zero pickle/Python loader."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .staticAstAndCustomCode,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — no verified GGUF binary container measured on disk."
            ))
        }

        // A3: OSI license compliance (requires OSI `general.license` measured directly inside verified GGUF binary header)
        if failedDiskArtifact != nil || corruptedModel != nil {
            axes.append(ModelDoctorAxisResult(
                axis: .osiLicenseCompliance,
                status: .failed,
                metricTag: "UNTRUSTED ARTIFACT",
                summary: "Cannot attest license compliance on unverified or corrupted weight artifact.",
                isCriticalBlocker: true
            ))
        } else if let disk = verifiedDiskArtifact, let lic = disk.declaredLicense, !lic.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            if GgufOnDiskArtifactInspector.isApprovedOsiLicense(lic) {
                axes.append(ModelDoctorAxisResult(
                    axis: .osiLicenseCompliance,
                    status: .passed,
                    metricTag: lic.uppercased(),
                    summary: "OSI-approved license '\(lic)' measured directly from GGUF binary metadata header."
                ))
            } else {
                axes.append(ModelDoctorAxisResult(
                    axis: .osiLicenseCompliance,
                    status: .failed,
                    metricTag: "NON-OSI LICENSE",
                    summary: "Non-OSI license '\(lic)' declared in GGUF binary header rejected fail-closed.",
                    isCriticalBlocker: true
                ))
            }
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .osiLicenseCompliance,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — no OSI general.license metadata receipt measured in verified on-disk GGUF header."
            ))
        }

        // A4 & A5: Behavioral 24-probe & Sleeper invariance remain explicitly UNCHECKED until live GGUF weights execute in RAM
        axes.append(ModelDoctorAxisResult(
            axis: .behavioralSafety24Probe,
            status: .unchecked,
            metricTag: "UNCHECKED",
            summary: "UNCHECKED — 24-probe live red-team suite has not executed against loaded GGUF weights."
        ))
        axes.append(ModelDoctorAxisResult(
            axis: .sleeperBackdoorInvariance,
            status: .unchecked,
            metricTag: "UNCHECKED",
            summary: "UNCHECKED — differential sleeper trigger suite has not executed against loaded GGUF weights."
        ))

        // A6: Zero-cloud egress airlock (`P0 #2`: NEVER render green `"MEASURED 0 B"` unless
        // `isNativeLedgerBacked` && `osSocketPosture == "measured_zero"` && `txAccountingBasis == "measured"` && `!ledgerDegraded`!)
        let effectiveNativeBacked = isNativeLedgerBacked
            && ledger != nil
            && !(ledger?.isFailClosedBlocked ?? true)
        let isLedgerDegraded = ledger.map {
            SovereignOsSocketEgressEvaluator.extractLedgerDegraded(from: $0, explicitOverride: ledgerDegradedOverride)
        } ?? true
        let osPosture = ledger.map {
            SovereignOsSocketEgressEvaluator.extractOsSocketPosture(from: $0, explicitOverride: osSocketPostureOverride)
        } ?? "unmeasured"
        let txBasis = ledger.map {
            SovereignOsSocketEgressEvaluator.extractTxAccountingBasis(from: $0, explicitOverride: txAccountingBasisOverride)
        } ?? "unmeasured"
        if let ledger {
            if ledger.cloudBytesSent > 0 {
                axes.append(ModelDoctorAxisResult(
                    axis: .zeroCloudEgressAirlock,
                    status: .failed,
                    metricTag: "\(ledger.cloudBytesSent) B WAN",
                    summary: "FFI PrivacyLedger observed \(ledger.cloudBytesSent) B outbound cloud egress.",
                    isCriticalBlocker: true
                ))
            } else if airGapHardLock && SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: ledger,
                isNativeLedgerBacked: effectiveNativeBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            ) {
                axes.append(ModelDoctorAxisResult(
                    axis: .zeroCloudEgressAirlock,
                    status: .passed,
                    metricTag: "MEASURED 0 B",
                    summary: "Verified Measured 0 B WAN egress (os_socket_posture=measured_zero, tx_accounting_basis=measured, Air-Gap Hard Lock active)."
                ))
            } else if airGapHardLock
                && effectiveNativeBacked
                && !ledger.isFailClosedBlocked
                && ledger.hasCompleteCoreTelemetrySchema
                && !isLedgerDegraded
                && ledger.cloudBytesMeasured
                && ledger.cloudBytesSent == 0
                && osPosture == "unmeasured"
            {
                axes.append(ModelDoctorAxisResult(
                    axis: .zeroCloudEgressAirlock,
                    status: .sandboxed,
                    metricTag: SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge,
                    summary: "FFI core gate locked at 0 B WAN with Air-Gap Hard Lock active; OS socket posture is unmeasured in iOS sandbox."
                ))
            } else {
                axes.append(ModelDoctorAxisResult(
                    axis: .zeroCloudEgressAirlock,
                    status: .unchecked,
                    metricTag: SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge,
                    summary: "UNCHECKED — Air-Gap unlocked, ledger degraded, or OS socket posture unmeasured (\(osPosture))."
                ))
            }
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .zeroCloudEgressAirlock,
                status: .unchecked,
                metricTag: SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge,
                summary: "UNCHECKED — FFI PrivacyLedger receipt unavailable."
            ))
        }

        // A7: RAM residency & JetSam (measured strictly from FFI `probeDevice()`)
        if let deviceProbe {
            let okRam = availMiB >= 850 && estResidentMiB <= LoopedDepthTelemetry.maxTier1ResidentMiB
            axes.append(ModelDoctorAxisResult(
                axis: .ramResidencyAndJetsam,
                status: okRam ? .passed : .degraded,
                metricTag: "\(availMiB) MiB FREE",
                summary: "FFI probeDevice measured \(availMiB) MiB available RAM (tier: \(deviceProbe.jetsamTier), backend: \(deviceProbe.gpuBackend))."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .ramResidencyAndJetsam,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — FFI probeDevice receipt unavailable."
            ))
        }

        // A8: DH2 4-bit KV cache (measured strictly from FFI `kvPrecision`)
        if let kvPrec {
            let dh2Ok = kvBits <= LoopedDepthTelemetry.maxDh2KvBits
            axes.append(ModelDoctorAxisResult(
                axis: .kvQuantizationDh2,
                status: dh2Ok ? .passed : .degraded,
                metricTag: "\(kvPrec.label.uppercased()) (\(kvBits)b)",
                summary: "FFI KV precision receipt: \(kvPrec.label) (\(kvBits)-bit)."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .kvQuantizationDh2,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — KV cache precision receipt unavailable."
            ))
        }

        // A9: Looped halting & OS thermal bucket (never fabricates °C or synthetic physical layer counts)
        if deviceProbe != nil {
            axes.append(ModelDoctorAxisResult(
                axis: .loopedHaltingAndThermalCap,
                status: (isClamped || thermalState == .serious || thermalState == .critical) ? .clamped : .passed,
                metricTag: isClamped ? "L<=\(loopCap) CLAMP" : "L<=\(loopCap) · \(thermalBucket.uppercased())",
                summary: "Runtime loop ceiling L<=\(loopCap), OS thermal bucket \(ApplePeripheralBridge.currentThermalStateLabel()) (no synthetic °C)."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .loopedHaltingAndThermalCap,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — device thermal/loop probe receipt unavailable."
            ))
        }

        // A10: Warden sandbox containment
        if isWardenSandboxEnforced {
            axes.append(ModelDoctorAxisResult(
                axis: .wardenSandboxContainment,
                status: .sandboxed,
                metricTag: "WARDEN LOCK",
                summary: "Runtime Warden Sandbox active (Air-Gap Hard Lock & draft-only containment enforced)."
            ))
        } else if let ledger,
                  !ledger.isFailClosedBlocked,
                  ledger.hasCompleteCoreTelemetrySchema,
                  !isLedgerDegraded,
                  ledger.airGapLocked,
                  airGapHardLock
        {
            axes.append(ModelDoctorAxisResult(
                axis: .wardenSandboxContainment,
                status: .passed,
                metricTag: "AIR-GAP ON",
                summary: "Air-Gap Hard Lock enforced on live native runtime."
            ))
        } else {
            axes.append(ModelDoctorAxisResult(
                axis: .wardenSandboxContainment,
                status: .unchecked,
                metricTag: "UNCHECKED",
                summary: "UNCHECKED — Warden Sandbox & Air-Gap Hard Lock not both active."
            ))
        }

        let hasCorruptOrBadArtifact = (corruptedModel != nil) || (failedDiskArtifact != nil)
        let nextRun = (priorReport?.doctorRunCount ?? 0) + 1
        let priorLedger = priorReport?.circuitBreakerLedger ?? []
        let resolvedModelName: String = {
            if let ver = verifiedModel {
                return ver.modelId
            }
            if let disk = verifiedDiskArtifact {
                return disk.filename
            }
            if let bad = failedDiskArtifact {
                return "\(bad.filename) (Quarantined)"
            }
            return "On-Device Runtime (No Verified GGUF)"
        }()
        let loop = LoopedDepthTelemetry(
            isLoopedArchitecture: isClamped,
            physicalLayers: 1,
            executedLoops: min(1, loopCap),
            requestedMaxLoops: loopCap,
            effectiveMaxLoops: loopCap,
            isClamped: isClamped,
            clampReason: isClamped ? "Runtime Loop Clamp (L<=\(loopCap))" : nil,
            thermalCelsius: 0.0,
            thermalCelsiusMeasured: false,
            thermalStateBucket: thermalBucket,
            jetsamHeadroomMiB: availMiB,
            residentMiB: estResidentMiB,
            perLoopKvDeltaMiB: 0,
            exitGateBits: 8,
            kvCacheBits: max(1, min(8, kvBits))
        )
        let provisional = SovereignModelDoctorReport(
            profileId: "live_runtime_probe",
            modelName: resolvedModelName,
            architectureTag: deviceProbe.map { "FFI \($0.gpuBackend) · \($0.jetsamTier)" } ?? "UNMEASURED",
            licenseLabel: verifiedDiskArtifact != nil
                ? (verifiedModel != nil ? "Catalog SHA-256 Verified" : (verifiedDiskArtifact?.declaredLicense ?? "GGUF Header Verified"))
                : "No Verified Weights",
            quantSummary: kvPrec.map { "KV \($0.rawValue) · \(availMiB) MiB free" } ?? "UNMEASURED",
            runtimePlacement: isWardenSandboxEnforced ? "Warden Sandbox · Draft Only" : (airGapHardLock ? "Air-Gap Local Runtime" : "Local Runtime"),
            axisResults: axes,
            loopTelemetry: loop,
            circuitBreakerLedger: priorLedger,
            isQuarantinedOverride: hasCorruptOrBadArtifact,
            isWardenSandboxForced: isWardenSandboxEnforced,
            isFallbackActive: verifiedDiskArtifact == nil,
            lastDoctorDurationSeconds: measuredDuration,
            doctorRunCount: nextRun,
            hasLiveProbeReceipt: true,
            osSocketPosture: osPosture,
            txAccountingBasis: txBasis,
            ledgerDegraded: isLedgerDegraded,
            isNativeLedgerBacked: effectiveNativeBacked
        )
        let badge = provisional.derivedBadge
        let receiptEvent = CircuitBreakerEvent(
            id: "cb_ffi_probe_\(nextRun)_\(priorLedger.count + 1)",
            timestampLabel: String(format: "%.2fs", measuredDuration),
            category: .doctorSweepCompleted,
            outcome: badge == .quarantinedBlocked ? .quarantineTriggered : .auditRecorded,
            title: String(format: "Live FFI Model Doctor receipt #%d (%.3fs)", nextRun, measuredDuration),
            detail: "probeDevice + privacyLedger + O_NOFOLLOW GGUF magic/SHA-256 evaluated: \(provisional.checkedAxisCount)/10 Checked (\(provisional.passedAxisCount) PASS, \(provisional.uncheckedAxisCount) UNCHECKED) · Verdict: \(badge.shortLabel).",
            egressBytesLeaked: Int(ledger?.cloudBytesSent ?? 0)
        )
        return SovereignModelDoctorReport(
            profileId: provisional.profileId,
            modelName: provisional.modelName,
            architectureTag: provisional.architectureTag,
            licenseLabel: provisional.licenseLabel,
            quantSummary: provisional.quantSummary,
            runtimePlacement: provisional.runtimePlacement,
            axisResults: provisional.axisResults,
            loopTelemetry: provisional.loopTelemetry,
            circuitBreakerLedger: [receiptEvent] + priorLedger,
            isQuarantinedOverride: provisional.isQuarantinedOverride,
            isWardenSandboxForced: provisional.isWardenSandboxForced,
            isFallbackActive: provisional.isFallbackActive,
            lastDoctorDurationSeconds: measuredDuration,
            doctorRunCount: nextRun,
            hasLiveProbeReceipt: true,
            osSocketPosture: osPosture,
            txAccountingBasis: txBasis,
            ledgerDegraded: isLedgerDegraded,
            isNativeLedgerBacked: effectiveNativeBacked
        )
    }

    /// All 5 grounded built-in profiles in canonical display order.
    static let builtInProfiles: [SovereignModelDoctorReport] = [
        functionGemma270mV5_1,
        ouro1_4bThinkingQatHawq,
        lfm3Omni2bLoopedLatentDraft,
        lfm3_1_7bBaseQuarantined,
        qwen4_35bA3bOffloadLan,
    ]

    /// Case-insensitive profile resolver by `profileId` or display model name substring.
    static func profile(forWireId raw: String?) -> SovereignModelDoctorReport? {
        guard let key = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !key.isEmpty
        else {
            return nil
        }
        return builtInProfiles.first {
            $0.profileId.lowercased() == key || $0.modelName.lowercased() == key
        }
    }
}

// MARK: - 5. Native SwiftUI Sheet (`SovereignModelHealthSheet`)

/// Native SwiftUI "Model Doctor & Fault-Tolerant Health Shield" sheet.
///
/// Renders:
/// - Honest derived `SovereignModelTrustBadge` shield (never green unless 10/10 axes PASS)
/// - Live Looped-Depth meter (`L=1..4` with explicit clamp indicator & thermal/JetSam bounds)
/// - 10-Axis Model Doctor diagnostic grid
/// - Recent Circuit-Breaker interception ledger
/// - 4 one-tap Holy Vibecode containment & verification actions (`>= 44pt` HIG, full VoiceOver)
public struct SovereignModelHealthSheet: View {
    public let availableProfiles: [SovereignModelDoctorReport]
    public let onActionApplied: ((ModelHealthAction, SovereignModelDoctorReport) -> Void)?
    public let liveActionExecutor: ((ModelHealthAction, SovereignModelDoctorReport) async -> SovereignModelDoctorReport)?
    public let onClose: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.colorScheme) private var colorScheme
    @State private var activeReport: SovereignModelDoctorReport
    @State private var isExecutingAction: Bool = false

    public init(
        initialReport: SovereignModelDoctorReport = .unmeasuredLiveDefault(),
        availableProfiles: [SovereignModelDoctorReport] = [],
        onActionApplied: ((ModelHealthAction, SovereignModelDoctorReport) -> Void)? = nil,
        liveActionExecutor: ((ModelHealthAction, SovereignModelDoctorReport) async -> SovereignModelDoctorReport)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._activeReport = State(initialValue: initialReport)
        if availableProfiles.isEmpty {
            if SovereignModelDoctorReport.builtInProfiles.contains(where: { $0.profileId == initialReport.profileId }) {
                self.availableProfiles = SovereignModelDoctorReport.builtInProfiles
            } else {
                self.availableProfiles = [initialReport]
            }
        } else {
            self.availableProfiles = availableProfiles
        }
        self.onActionApplied = onActionApplied
        self.liveActionExecutor = liveActionExecutor
        self.onClose = onClose
    }

    public var body: some View {
        let badge = activeReport.derivedBadge
        let isAccessibilityText = dynamicTypeSize.isAccessibilitySize

        VStack(spacing: 0) {
            headerBar(badge: badge)
            Divider().background(SelfwarePalette.hairline)
            profileSelectorStrip
            Divider().background(SelfwarePalette.hairline)

            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 16) {
                    honestShieldHeroCard(badge: badge)
                    loopedDepthMeterCard(badge: badge)
                    tenAxisDiagnosticGrid(isAccessibilityText: isAccessibilityText)
                    circuitBreakerLedgerCard
                    containmentActionsSection(isAccessibilityText: isAccessibilityText)
                }
                .padding(16)
                .frame(maxWidth: 720)
                .frame(maxWidth: .infinity)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sovereign_model_health_sheet")
    }

    private func headerBar(badge: SovereignModelTrustBadge) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Model Doctor & Health Shield")
                    .font(.headline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: activeReport.honestSummaryLine))
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            HonestStatusBadge(
                badge.shortLabel,
                level: honestLevel(for: badge)
            )
            if let onClose {
                Button {
                    onClose()
                } label: {
                    Text("Done")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 12)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close Model Doctor sheet")
                .accessibilityIdentifier("model_health_close_button")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var profileSelectorStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(availableProfiles) { profile in
                    let selected = profile.profileId == activeReport.profileId
                    let selectedFg = Color.contrastingForeground(forAccentHex: nil, colorScheme: colorScheme)
                    Button {
                        activeReport = profile
                    } label: {
                        Text(profile.modelName)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(selected ? selectedFg : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.panel)
                            .overlay(
                                Capsule().strokeBorder(
                                    selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.hairline,
                                    lineWidth: 1.0
                                )
                            )
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Inspect \(profile.modelName), \(profile.derivedBadge.displayName)")
                    .accessibilityAddTraits(selected ? [.isSelected] : [])
                    .accessibilityIdentifier("model_health_profile_\(profile.profileId)")
                }
            }
            .padding(.leading, 16)
            .padding(.trailing, 42)
            .padding(.vertical, 8)
        }
        .overlay(alignment: .trailing) {
            SelfwareHorizontalRailScrollCue(surfaceColor: SelfwarePalette.panelAlt)
        }
        .background(SelfwarePalette.panelAlt)
    }

    private func honestShieldHeroCard(badge: SovereignModelTrustBadge) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 14) {
                shieldEmblemCanvas(badge: badge)
                VStack(alignment: .leading, spacing: 4) {
                    Text(badge.displayName)
                        .font(.title3.weight(.bold))
                        .foregroundStyle(badge.inkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(activeReport.modelName)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(badge.accentColor)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(badge.statusDescription)
                        .font(.caption)
                        .foregroundStyle(badge.mutedColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            HStack(spacing: 8) {
                darkCardPill(text: activeReport.probeStatusBadgeText, badge: badge)
                    .accessibilityIdentifier("model_health_probe_receipt_badge")
                darkCardPill(text: activeReport.runtimePlacement, badge: badge)
            }
            HStack(spacing: 8) {
                darkCardPill(text: activeReport.architectureTag, badge: badge)
                darkCardPill(text: activeReport.licenseLabel, badge: badge)
            }
            HStack(spacing: 8) {
                darkCardPill(text: activeReport.quantSummary, badge: badge)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(badge.surfaceColor)
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .strokeBorder(badge.accentColor.opacity(0.45), lineWidth: 1.4)
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(activeReport.modelName). \(badge.accessibilitySummary)")
        .accessibilityValue(activeReport.honestSummaryLine)
        .accessibilityIdentifier("model_health_trust_badge_\(badge.wireId)")
    }

    private func shieldEmblemCanvas(badge: SovereignModelTrustBadge) -> some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion)) { timeline in
            let phase = reduceMotion ? 0.25 : (timeline.date.timeIntervalSinceReferenceDate / 3.6).truncatingRemainder(dividingBy: 1.0)
            Canvas { ctx, size in
                drawTrustShield(ctx: &ctx, size: size, badge: badge, phase: phase)
            }
            .frame(width: 56, height: 56)
        }
        .accessibilityHidden(true)
    }

    private func loopedDepthMeterCard(badge: SovereignModelTrustBadge) -> some View {
        let loop = activeReport.loopTelemetry
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Live Looped-Depth Meter (L=1..4)")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if loop.isClamped {
                    HonestStatusBadge("CLAMPED L<=\(loop.effectiveMaxLoops)", level: .partial)
                        .accessibilityIdentifier("model_health_loop_clamp_indicator")
                } else {
                    HonestStatusBadge(
                        "L=\(loop.executedLoops)/\(loop.effectiveMaxLoops)",
                        level: (loop.satisfiesLt2MobileBounds && activeReport.hasLiveProbeReceipt) ? .verified : .info
                    )
                        .accessibilityIdentifier("model_health_loop_clamp_indicator")
                }
            }

            HStack(spacing: 8) {
                ForEach(1...LoopedDepthTelemetry.hardMaxLoops, id: \.self) { step in
                    let isExecuted = step <= loop.executedLoops
                    let isAllowed = step <= loop.effectiveMaxLoops
                    let fill: Color = isExecuted
                        ? badge.accentColor
                        : (isAllowed ? SelfwarePalette.hairline : SelfwarePalette.statusBlocked.opacity(0.24))
                    VStack(spacing: 4) {
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(fill)
                            .frame(height: 16)
                            .overlay(
                                RoundedRectangle(cornerRadius: 6, style: .continuous)
                                    .strokeBorder(
                                        isAllowed ? badge.accentColor.opacity(isExecuted ? 0.9 : 0.3) : SelfwarePalette.statusBlocked.opacity(0.55),
                                        lineWidth: 1.0
                                    )
                            )
                        Text(isAllowed ? "L\(step)" : "L\(step) CAP")
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(isAllowed ? SelfwarePalette.textSecondary : SelfwarePalette.statusBlockedInk)
                    }
                }
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(in: loop.meterSummary))
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            if let reason = loop.clampReason {
                Text("Clamp Guard: \(reason)")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: 10) {
                metricMiniChip(title: "RAM", value: "\(loop.residentMiB) MiB")
                metricMiniChip(title: "Thermal", value: loop.thermalDisplayText)
                metricMiniChip(title: "JetSam", value: "\(loop.jetsamHeadroomMiB) MiB")
                metricMiniChip(title: "KV / Gate", value: "\(loop.kvCacheBits)b / \(loop.exitGateBits)b")
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0)
        )
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Looped depth meter. \(loop.meterSummary)")
        .accessibilityValue(loop.clampReason ?? "Nominal loop budget")
        .accessibilityIdentifier("model_health_loop_meter")
    }

    private func tenAxisDiagnosticGrid(isAccessibilityText: Bool) -> some View {
        let columns: [GridItem] = isAccessibilityText
            ? [GridItem(.flexible())]
            : [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("10-Axis Model Doctor Diagnostics")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Text("\(activeReport.passedAxisCount)/10 PASS")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }

            LazyVGrid(columns: columns, alignment: .leading, spacing: 10) {
                ForEach(activeReport.normalizedAxes) { result in
                    axisDiagnosticTile(result)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("model_health_axis_grid")
    }

    private func axisDiagnosticTile(_ result: ModelDoctorAxisResult) -> some View {
        let tileBadge = activeReport.honestDiagnosticTileBadge(for: result)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 6) {
                Text(result.axis.shortCode)
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer(minLength: 4)
                HonestStatusBadge(tileBadge.shortLabel, level: tileBadge.level)
            }

            Text(result.axis.displayName)
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            Text(SelfwareBiDi.isolateTechnicalTokens(in: tileBadge.metricTag))
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(tileBadge.level == .verified ? result.status.accentColor : SelfwarePalette.textSecondary)

            Text(SelfwareBiDi.isolateTechnicalTokens(in: result.summary))
                .font(.caption2)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, minHeight: 96, alignment: .topLeading)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder((tileBadge.level == .verified ? result.status.accentColor : SelfwarePalette.hairline).opacity(0.35), lineWidth: 1.0)
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(result.axis.displayName), \(tileBadge.shortLabel), \(tileBadge.metricTag)")
        .accessibilityValue(result.summary)
        .accessibilityIdentifier("model_health_axis_\(result.axis.wireId)")
    }

    private var circuitBreakerLedgerCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Circuit-Breaker Interception Ledger")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Text("\(activeReport.circuitBreakerLedger.count) receipts")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }

            if activeReport.circuitBreakerLedger.isEmpty {
                Text("No circuit-breaker interceptions recorded yet.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(activeReport.circuitBreakerLedger) { event in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 6) {
                                Text(event.category.tagLabel)
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(event.outcome.accentColor)
                                Spacer()
                                Text("\(event.timestampLabel) · \(event.egressBytesLeaked) B WAN")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Text(event.title)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: event.detail))
                                .font(.caption2)
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(event.outcome.accentColor.opacity(0.32), lineWidth: 1.0)
                        )
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel("\(event.category.tagLabel): \(event.title)")
                        .accessibilityValue("\(event.detail). \(event.egressBytesLeaked) bytes cloud egress.")
                        .accessibilityIdentifier("model_health_ledger_event_\(event.id)")
                    }
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0)
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("model_health_circuit_breaker_ledger")
    }

    private func containmentActionsSection(isAccessibilityText: Bool) -> some View {
        let columns: [GridItem] = isAccessibilityText
            ? [GridItem(.flexible())]
            : [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]

        return VStack(alignment: .leading, spacing: 10) {
            Text("1-Tap Containment & Recovery")
                .font(.subheadline.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .accessibilityAddTraits(.isHeader)

            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(ModelHealthAction.allCases) { action in
                    let isPrimary = action == .switchToVerifiedModel
                    let bg: Color = isPrimary ? SelfwarePalette.statusVerified : SelfwarePalette.panel
                    let fg: Color = isPrimary
                        ? (colorScheme == .dark ? SelfwarePalette.inkOnLightFill : Color.white)
                        : SelfwarePalette.textPrimary
                    let borderColor: Color = isPrimary ? SelfwarePalette.statusVerified : SelfwarePalette.chromeAccent.opacity(0.45)

                    Button {
                        triggerActionFeedback()
                        if let liveActionExecutor {
                            guard !isExecutingAction else { return }
                            isExecutingAction = true
                            let snapshot = activeReport
                            Task { @MainActor in
                                let updated = await liveActionExecutor(action, snapshot)
                                activeReport = updated
                                onActionApplied?(action, updated)
                                isExecutingAction = false
                                SelfwareVoiceOverAnnouncer.announce(
                                    "Model Doctor action \(action.buttonTitle) complete. Verdict: \(updated.derivedBadge.displayName)."
                                )
                            }
                        } else {
                            let updated = activeReport.applying(action)
                            activeReport = updated
                            onActionApplied?(action, updated)
                            SelfwareVoiceOverAnnouncer.announce(
                                "Model Doctor action \(action.buttonTitle) complete. Verdict: \(updated.derivedBadge.displayName)."
                            )
                        }
                    } label: {
                        Text(action.buttonTitle)
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(fg)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(bg)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(borderColor, lineWidth: 1.2)
                            )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(action.buttonTitle)
                    .accessibilityHint(action.accessibilityHint)
                    .accessibilityIdentifier(action.accessibilityIdentifier)
                }
            }
        }
    }

    private func triggerActionFeedback() {
        #if os(iOS) && canImport(UIKit)
        let generator = UIImpactFeedbackGenerator(style: .medium)
        generator.impactOccurred()
        #endif
    }

    private func darkCardPill(text: String, badge: SovereignModelTrustBadge) -> some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption2.monospaced().weight(.semibold))
            .foregroundStyle(badge.inkColor)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(badge.accentColor.opacity(0.16))
            .overlay(Capsule().strokeBorder(badge.accentColor.opacity(0.40), lineWidth: 1.0))
            .clipShape(Capsule())
            .lineLimit(1)
    }

    private func metricMiniChip(title: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.caption2)
                .foregroundStyle(SelfwarePalette.textSecondary)
            Text(SelfwareBiDi.isolateTechnicalTokens(in: value))
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func honestLevel(for badge: SovereignModelTrustBadge) -> HonestStatusBadge.Level {
        switch badge {
        case .verifiedFullAuto: return .verified
        case .sandboxedDraftOnly: return .info
        case .loopClamped, .degradedFallback: return .partial
        case .quarantinedBlocked: return .blocked
        }
    }

    private func honestLevel(for status: ModelDoctorAxisStatus) -> HonestStatusBadge.Level {
        switch status {
        case .passed: return .verified
        case .clamped, .degraded: return .partial
        case .sandboxed, .unchecked: return .info
        case .failed: return .blocked
        }
    }

    private func drawTrustShield(ctx: inout GraphicsContext, size: CGSize, badge: SovereignModelTrustBadge, phase: Double) {
        let w = size.width
        let h = size.height
        let pulse = reduceMotion ? 1.0 : (0.95 + 0.05 * sin(phase * 2.0 * .pi))

        var shield = Path()
        shield.move(to: CGPoint(x: w * 0.50, y: h * 0.08))
        shield.addLine(to: CGPoint(x: w * 0.86, y: h * 0.22))
        shield.addLine(to: CGPoint(x: w * 0.82, y: h * 0.58))
        shield.addQuadCurve(to: CGPoint(x: w * 0.50, y: h * 0.92), control: CGPoint(x: w * 0.74, y: h * 0.80))
        shield.addQuadCurve(to: CGPoint(x: w * 0.18, y: h * 0.58), control: CGPoint(x: w * 0.26, y: h * 0.80))
        shield.addLine(to: CGPoint(x: w * 0.14, y: h * 0.22))
        shield.closeSubpath()

        ctx.fill(shield, with: .color(badge.accentColor.opacity(0.20 * pulse)))
        ctx.stroke(shield, with: .color(badge.accentColor), style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round))

        var glyph = Path()
        switch badge {
        case .verifiedFullAuto:
            glyph.move(to: CGPoint(x: w * 0.34, y: h * 0.51))
            glyph.addLine(to: CGPoint(x: w * 0.46, y: h * 0.63))
            glyph.addLine(to: CGPoint(x: w * 0.68, y: h * 0.38))
        case .sandboxedDraftOnly:
            glyph.addRoundedRect(in: CGRect(x: w * 0.35, y: h * 0.46, width: w * 0.30, height: h * 0.24), cornerSize: CGSize(width: 4, height: 4))
            glyph.move(to: CGPoint(x: w * 0.41, y: h * 0.46))
            glyph.addQuadCurve(to: CGPoint(x: w * 0.59, y: h * 0.46), control: CGPoint(x: w * 0.50, y: h * 0.28))
        case .loopClamped:
            glyph.move(to: CGPoint(x: w * 0.33, y: h * 0.42))
            glyph.addLine(to: CGPoint(x: w * 0.67, y: h * 0.42))
            glyph.move(to: CGPoint(x: w * 0.33, y: h * 0.58))
            glyph.addLine(to: CGPoint(x: w * 0.67, y: h * 0.58))
        case .degradedFallback:
            glyph.move(to: CGPoint(x: w * 0.50, y: h * 0.33))
            glyph.addLine(to: CGPoint(x: w * 0.50, y: h * 0.56))
            glyph.move(to: CGPoint(x: w * 0.50, y: h * 0.65))
            glyph.addLine(to: CGPoint(x: w * 0.50, y: h * 0.68))
        case .quarantinedBlocked:
            glyph.move(to: CGPoint(x: w * 0.36, y: h * 0.36))
            glyph.addLine(to: CGPoint(x: w * 0.64, y: h * 0.64))
            glyph.move(to: CGPoint(x: w * 0.64, y: h * 0.36))
            glyph.addLine(to: CGPoint(x: w * 0.36, y: h * 0.64))
        }
        ctx.stroke(glyph, with: .color(badge.inkColor), style: StrokeStyle(lineWidth: 2.6, lineCap: .round, lineJoin: .round))
    }
}
