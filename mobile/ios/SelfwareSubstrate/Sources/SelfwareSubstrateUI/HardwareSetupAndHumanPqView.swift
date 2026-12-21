import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - Top-Level Studio Tab

/// The 3 unified Sovereign Hardware Setup & Proof-of-Human (`swpoh1`) Studio tabs:
/// 1. What My Device Can Run (Live Hardware Capability & Introspection Studio)
/// 2. Human-Behind-Key (`swpoh1`) (Post-Quantum Proof-of-Human Attestation)
/// 3. 6-Step Sovereign Setup Loop (Guided First-Run Onboarding)
public enum HardwareSetupStudioTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case hardwareIntrospection = "hardware_introspection"
    case humanBehindKey = "human_behind_key"
    case sovereignSetupLoop = "sovereign_setup_loop"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .hardwareIntrospection: return "My Device"
        case .humanBehindKey: return "Human Key"
        case .sovereignSetupLoop: return "6-Step Setup"
        }
    }

    public var fullTitle: String {
        switch self {
        case .hardwareIntrospection: return "What My Device Can Run"
        case .humanBehindKey: return "Human-Behind-Key (swpoh1)"
        case .sovereignSetupLoop: return "6-Step Sovereign Setup Loop"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .hardwareIntrospection: return "cpu"
        case .humanBehindKey: return "person.badge.shield.checkmark.fill"
        case .sovereignSetupLoop: return "checkmark.seal.fill"
        }
    }
}

// MARK: - 1. Live Hardware Introspection & Capability Evaluator

public enum DeviceOperatingSystem: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case ios = "ios"
    case android = "android"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .ios: return "iOS / iPadOS"
        case .android: return "Android"
        }
    }

    public var localOcrEngineName: String {
        switch self {
        case .ios: return "Apple Vision OCR"
        case .android: return "Android MLKit OCR"
        }
    }

    public var hardwareEnclaveName: String {
        switch self {
        case .ios: return "Apple Secure Enclave"
        case .android: return "Android StrongBox / Titan M2"
        }
    }
}

/// Six representative real-silicon device tiers users can detect or simulate live.
public enum HardwareSiliconTier: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case budget2Gb = "budget_2gb"
    case compact4Gb = "compact_4gb"
    case midrange6Gb = "midrange_6gb"
    case flagship8Gb = "flagship_8gb"
    case flagship12GbAvf = "flagship_12gb_avf"
    case workstation16Gb = "workstation_16gb"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .budget2Gb:
            return "2 GB Budget Phone"
        case .compact4Gb:
            return "4 GB Compact Phone (iPhone SE)"
        case .midrange6Gb:
            return "6 GB Midrange (iPhone 13 / Pixel 6)"
        case .flagship8Gb:
            return "8 GB Flagship (iPhone 17 Pro / Pixel 8)"
        case .flagship12GbAvf:
            return "12 GB Android 16 AVF Flagship (Pixel 10 Pro / Galaxy S26)"
        case .workstation16Gb:
            return "16 GB Tablet / Paired LAN Workstation"
        }
    }

    public var chipLabel: String {
        switch self {
        case .budget2Gb: return "2 GB Budget"
        case .compact4Gb: return "4 GB SE"
        case .midrange6Gb: return "6 GB Midrange"
        case .flagship8Gb: return "8 GB Flagship"
        case .flagship12GbAvf: return "12 GB AVF"
        case .workstation16Gb: return "16 GB Tablet/LAN"
        }
    }

    public var defaultSnapshot: DeviceHardwareSnapshot {
        switch self {
        case .budget2Gb:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .android,
                osApiLevel: 33,
                osVersionLabel: "Android 13 (API 33)",
                totalRamMb: 2048,
                availRamMb: 1150,
                perfCores: 2,
                totalCores: 4,
                gpuLabel: "Vulkan Mali/Adreno Basic",
                avfHardwareSupported: false,
                pairedLanAvailable: false,
                thermalState: 0,
                batteryPct: 82,
                pluggedIn: false
            )
        case .compact4Gb:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .ios,
                osApiLevel: 18,
                osVersionLabel: "iOS 18 (Jetsam ~1.8 GiB)",
                totalRamMb: 4096,
                availRamMb: 1650,
                perfCores: 2,
                totalCores: 6,
                gpuLabel: "Apple Metal A15",
                avfHardwareSupported: false,
                pairedLanAvailable: false,
                thermalState: 0,
                batteryPct: 84,
                pluggedIn: false
            )
        case .midrange6Gb:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .android,
                osApiLevel: 34,
                osVersionLabel: "Android 14 (API 34) / iOS 18",
                totalRamMb: 6144,
                availRamMb: 2900,
                perfCores: 2,
                totalCores: 8,
                gpuLabel: "Apple Metal A15 / Tensor G1",
                avfHardwareSupported: false,
                pairedLanAvailable: false,
                thermalState: 0,
                batteryPct: 80,
                pluggedIn: false
            )
        case .flagship8Gb:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .ios,
                osApiLevel: 26,
                osVersionLabel: "iOS 26 (Apple Silicon)",
                totalRamMb: 8192,
                availRamMb: 4400,
                perfCores: 4,
                totalCores: 6,
                gpuLabel: "Apple Metal Pro GPU",
                avfHardwareSupported: false,
                pairedLanAvailable: false,
                thermalState: 0,
                batteryPct: 88,
                pluggedIn: false
            )
        case .flagship12GbAvf:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .android,
                osApiLevel: 36,
                osVersionLabel: "Android 16 (API 36 · AVF pKVM)",
                totalRamMb: 12288,
                availRamMb: 7200,
                perfCores: 4,
                totalCores: 8,
                gpuLabel: "Vulkan Adreno 8 / Tensor G5",
                avfHardwareSupported: true,
                pairedLanAvailable: false,
                thermalState: 0,
                batteryPct: 90,
                pluggedIn: false
            )
        case .workstation16Gb:
            return DeviceHardwareSnapshot(
                tier: self,
                profileLabel: displayName,
                platform: .ios,
                osApiLevel: 26,
                osVersionLabel: "iPadOS 26 + Paired LAN Micro-VM",
                totalRamMb: 16384,
                availRamMb: 10800,
                perfCores: 6,
                totalCores: 10,
                gpuLabel: "Apple Metal M-Series + LAN Node",
                avfHardwareSupported: false,
                pairedLanAvailable: true,
                thermalState: 0,
                batteryPct: 96,
                pluggedIn: true
            )
        }
    }

    /// Maps measured physical RAM in MiB to the closest representative silicon tier.
    public static func detectTier(physicalRamMb: Int, platform: DeviceOperatingSystem = .ios, avfSupported: Bool = false) -> HardwareSiliconTier {
        if physicalRamMb >= 14_336 {
            return .workstation16Gb
        } else if physicalRamMb >= 10_240 {
            return (platform == .android && avfSupported) ? .flagship12GbAvf : .workstation16Gb
        } else if physicalRamMb >= 7_168 {
            return .flagship8Gb
        } else if physicalRamMb >= 5_120 {
            return .midrange6Gb
        } else if physicalRamMb >= 3_072 {
            return .compact4Gb
        } else {
            return .budget2Gb
        }
    }

    /// Detects the live host device's representative tier from `ProcessInfo.processInfo.physicalMemory`.
    public static func detectCurrentHostTier() -> HardwareSiliconTier {
        let bytes = ProcessInfo.processInfo.physicalMemory
        let ramMb = Int(bytes / (1024 * 1024))
        return detectTier(physicalRamMb: ramMb, platform: .ios, avfSupported: false)
    }
}

/// Strictly permitted 4-bit GSQ / TurboQuant KV cache precisions for `LFM3-1.7B-GSQ-IQ4_XS_RCO`.
/// Uncompressed `Q8_0` and `F16` KV precisions are strictly forbidden on mobile hardware.
public enum AllowedLfm3KvPrecision: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case gsqQ4_0 = "GsqQ4_0"
    case rotatedQ4_0 = "RotatedQ4_0"
    case turboQuantK3V2 = "TurboQuantK3V2"

    public var id: String { rawValue }

    public var compressionLabel: String {
        switch self {
        case .gsqQ4_0: return "GsqQ4_0 (4-Bit GSQ · 3.56× vs F16)"
        case .rotatedQ4_0: return "RotatedQ4_0 (4-Bit FWHT · 3.56× vs F16)"
        case .turboQuantK3V2: return "TurboQuantK3V2 (3.5b K / 2.25b V · 5.57× vs F16)"
        }
    }

    /// Fail-closed KV precision guard: returns `true` ONLY for `GsqQ4_0`, `RotatedQ4_0`, or `TurboQuantK3V2`.
    /// Always rejects `Q8_0`, `F16`, `F32`, or arbitrary strings.
    public static func isPermittedForLfm3(_ rawPrecision: String) -> Bool {
        AllowedLfm3KvPrecision(rawValue: rawPrecision) != nil
    }
}

public enum ModelTierRunStatus: String, Codable, Equatable, Hashable, Sendable {
    case active = "active"
    case throttled = "throttled"
    case paused = "paused"
    case fallbackOcr = "fallback_ocr"

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .active: return .verified
        case .throttled: return .partial
        case .paused: return .blocked
        case .fallbackOcr: return .info
        }
    }
}

public struct ModelTierEvaluation: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let tierTitle: String
    public let modelName: String
    public let status: ModelTierRunStatus
    public let statusBadgeLabel: String
    public let estimatedTokPerSecTenths: Int
    public let lockedKvPrecision: AllowedLfm3KvPrecision?
    public let plainEnglishExplanation: String
    public let fallbackEngineLabel: String?

    public var formattedTokPerSec: String {
        if estimatedTokPerSecTenths <= 0 {
            return "0.0 tok/s (paused)"
        }
        let whole = estimatedTokPerSecTenths / 10
        let frac = estimatedTokPerSecTenths % 10
        return "\(whole).\(frac) tok/s"
    }
}

public enum ExecutionSubstrateKind: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case inProcessWasmWasi = "in_process_wasm_wasi"
    case androidAvfPkvmPodman = "android_avf_pkvm_podman"
    case pairedLanMicroVm = "paired_lan_micro_vm"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .inProcessWasmWasi:
            return "In-Process WASM/WASI"
        case .androidAvfPkvmPodman:
            return "Android 15/16 AVF pKVM + Rootless Podman"
        case .pairedLanMicroVm:
            return "Paired LAN Micro-VM (Firecracker/vfkit/Podman)"
        }
    }
}

public struct ExecutionSubstrateEvaluation: Identifiable, Equatable, Hashable, Sendable {
    public let kind: ExecutionSubstrateKind
    public let available: Bool
    public let recommended: Bool
    public let badgeLabel: String
    public let honestExplanation: String

    public var id: String { kind.rawValue }

    public var badgeLevel: HonestStatusBadge.Level {
        if available {
            return .verified
        }
        return kind == .pairedLanMicroVm ? .info : .blocked
    }
}

public struct DeviceHardwareSnapshot: Equatable, Hashable, Sendable {
    public let tier: HardwareSiliconTier
    public let profileLabel: String
    public let platform: DeviceOperatingSystem
    public let osApiLevel: Int
    public let osVersionLabel: String
    public let totalRamMb: Int
    public let availRamMb: Int
    public let perfCores: Int
    public let totalCores: Int
    public let gpuLabel: String
    public let avfHardwareSupported: Bool
    public let pairedLanAvailable: Bool
    /// Thermal state strictly clamped to `0...4` (`0` = Nominal, `4` = Emergency).
    public let thermalState: Int
    /// Battery percentage strictly clamped to `5...100`.
    public let batteryPct: Int
    public let pluggedIn: Bool

    public init(
        tier: HardwareSiliconTier,
        profileLabel: String,
        platform: DeviceOperatingSystem,
        osApiLevel: Int,
        osVersionLabel: String,
        totalRamMb: Int,
        availRamMb: Int,
        perfCores: Int,
        totalCores: Int,
        gpuLabel: String,
        avfHardwareSupported: Bool,
        pairedLanAvailable: Bool,
        thermalState: Int,
        batteryPct: Int,
        pluggedIn: Bool
    ) {
        self.tier = tier
        self.profileLabel = profileLabel
        self.platform = platform
        self.osApiLevel = osApiLevel
        self.osVersionLabel = osVersionLabel
        self.totalRamMb = max(512, totalRamMb)
        self.availRamMb = max(256, min(availRamMb, max(512, totalRamMb)))
        self.perfCores = max(1, perfCores)
        self.totalCores = max(max(1, perfCores), totalCores)
        self.gpuLabel = gpuLabel
        self.avfHardwareSupported = avfHardwareSupported
        self.pairedLanAvailable = pairedLanAvailable
        self.thermalState = max(0, min(4, thermalState))
        self.batteryPct = max(5, min(100, batteryPct))
        self.pluggedIn = pluggedIn
    }

    public func withTelemetry(thermalState: Int? = nil, batteryPct: Int? = nil, pluggedIn: Bool? = nil) -> DeviceHardwareSnapshot {
        DeviceHardwareSnapshot(
            tier: tier,
            profileLabel: profileLabel,
            platform: platform,
            osApiLevel: osApiLevel,
            osVersionLabel: osVersionLabel,
            totalRamMb: totalRamMb,
            availRamMb: availRamMb,
            perfCores: perfCores,
            totalCores: totalCores,
            gpuLabel: gpuLabel,
            avfHardwareSupported: avfHardwareSupported,
            pairedLanAvailable: pairedLanAvailable,
            thermalState: thermalState ?? self.thermalState,
            batteryPct: batteryPct ?? self.batteryPct,
            pluggedIn: pluggedIn ?? self.pluggedIn
        )
    }

    public var thermalLabel: String {
        switch thermalState {
        case 0: return "0 · Cool (Nominal)"
        case 1: return "1 · Fair (Warm)"
        case 2: return "2 · Serious (Hot)"
        case 3: return "3 · Critical (Downshift)"
        default: return "4 · Emergency (Thermal Lock)"
        }
    }
}

public struct HardwareCapabilityReport: Equatable, Hashable, Sendable {
    public let snapshot: DeviceHardwareSnapshot
    public let tier1VoiceRouter: ModelTierEvaluation
    public let tier2LocalCoder: ModelTierEvaluation
    public let tier3VisionSidecar: ModelTierEvaluation
    public let enforcedLfm3KvPrecision: AllowedLfm3KvPrecision
    public let substrates: [ExecutionSubstrateEvaluation]
    public let recommendedSubstrate: ExecutionSubstrateKind
    /// Honest OS substrate invariant: local `dockerd` is NEVER supported on iOS or Android API <= 34.
    public let localDockerdSupported: Bool
    public let downshiftActive: Bool
    public let plainLanguageSuggestions: [String]
    public let summaryHeadline: String

    public var allModelTiers: [ModelTierEvaluation] {
        [tier1VoiceRouter, tier2LocalCoder, tier3VisionSidecar]
    }
}

public struct AppliedHardwarePlan: Equatable, Hashable, Sendable {
    public let profileLabel: String
    public let enforcedKvPrecision: AllowedLfm3KvPrecision
    public let tier1Status: ModelTierRunStatus
    public let tier2Status: ModelTierRunStatus
    public let tier3Status: ModelTierRunStatus
    public let selectedSubstrate: ExecutionSubstrateKind
    public let planDigestHex: String
    public let cloudEgressBytes: Int
}

/// Pure, deterministic hardware capability evaluator with 100% bit-exact parity across iOS & Android.
public enum HardwareCapabilityEvaluator {
    public static let tier1ModelName = "FunctionGemma-270M AWQ-RCO-MXFP4 · 184.78 MiB"
    public static let tier2ModelName = "LFM3-1.7B-GSQ-IQ4_XS_RCO"
    public static let tier3ModelName = "Gemma-4-E4B mmproj"

    public static let tier2MinAvailRamMb: Int = 1800
    public static let tier3MinAvailRamMb: Int = 4200
    public static let batteryDownshiftThresholdPct: Int = 15

    public static func evaluate(_ snapshot: DeviceHardwareSnapshot) -> HardwareCapabilityReport {
        let lowBatteryUnplugged = snapshot.batteryPct < batteryDownshiftThresholdPct && !snapshot.pluggedIn
        let thermalCritical = snapshot.thermalState >= 3

        // Select mandatory 4-bit GSQ / TurboQuant KV precision (NEVER Q8_0 or F16)
        let kvPrecision: AllowedLfm3KvPrecision
        if snapshot.availRamMb < 2600 || snapshot.thermalState >= 2 {
            kvPrecision = .turboQuantK3V2
        } else if snapshot.availRamMb < 4200 {
            kvPrecision = .rotatedQ4_0
        } else {
            kvPrecision = .gsqQ4_0
        }

        // 1. Tier-1 Voice Router (`FunctionGemma-270M AWQ-RCO-MXFP4 · 184.78 MiB`)
        let t1BaseTenths = 320 + snapshot.perfCores * 65 + (snapshot.totalRamMb >= 8192 ? 90 : (snapshot.totalRamMb >= 6144 ? 40 : 0))
        let t1ThermalPct: Int
        switch snapshot.thermalState {
        case 0: t1ThermalPct = 100
        case 1: t1ThermalPct = 92
        case 2: t1ThermalPct = 74
        case 3: t1ThermalPct = 55
        default: t1ThermalPct = 35
        }
        let t1BatteryPctMul = lowBatteryUnplugged ? 65 : 100
        let t1Status: ModelTierRunStatus
        let t1Badge: String
        let t1TokTenths: Int
        let t1Reason: String
        if snapshot.availRamMb < 512 {
            t1Status = .paused
            t1Badge = "PAUSED · RAM < 512 MB"
            t1TokTenths = 0
            t1Reason = "Available RAM (\(snapshot.availRamMb) MB) is below the 512 MB floor for FunctionGemma-270M."
        } else if snapshot.thermalState >= 4 {
            t1Status = .throttled
            t1Badge = "THROTTLED · THERMAL 4/4"
            t1TokTenths = max(80, (t1BaseTenths * t1ThermalPct * t1BatteryPctMul) / 10_000)
            t1Reason = "Thermal lock (4/4): Voice router stays online at safety-floor speed until device cools."
        } else if lowBatteryUnplugged {
            t1Status = .throttled
            t1Badge = "ECO BURST · < 15% BATTERY"
            t1TokTenths = max(80, (t1BaseTenths * t1ThermalPct * t1BatteryPctMul) / 10_000)
            t1Reason = "Battery at \(snapshot.batteryPct)% unplugged: Voice router stays responsive in low-power burst mode."
        } else if snapshot.thermalState >= 2 {
            t1Status = .throttled
            t1Badge = "THROTTLED · WARM SILICON"
            t1TokTenths = max(80, (t1BaseTenths * t1ThermalPct * t1BatteryPctMul) / 10_000)
            t1Reason = "Device warm (thermal \(snapshot.thermalState)/4): Voice router rate-limited cleanly with zero drops."
        } else {
            t1Status = .active
            t1Badge = "ACTIVE · ALWAYS RESIDENT"
            t1TokTenths = max(80, (t1BaseTenths * t1ThermalPct * t1BatteryPctMul) / 10_000)
            t1Reason = "Compact 184.78 MiB MXFP4 voice router fits comfortably in RAM for instant local voice routing (0 B Cloud)."
        }

        let tier1 = ModelTierEvaluation(
            id: "tier1_voice_router",
            tierTitle: "Tier-1 Voice Router",
            modelName: tier1ModelName,
            status: t1Status,
            statusBadgeLabel: t1Badge,
            estimatedTokPerSecTenths: t1TokTenths,
            lockedKvPrecision: nil,
            plainEnglishExplanation: t1Reason,
            fallbackEngineLabel: nil
        )

        // 2. Tier-2 Local Coder (`LFM3-1.7B-GSQ-IQ4_XS_RCO`)
        // Strictly enforces 4-bit GSQ / TurboQuant KV and auto-pauses if availRamMb < 1800, thermalState >= 3, or batteryPct < 15 && !pluggedIn.
        let lowRamForTier2 = snapshot.availRamMb < tier2MinAvailRamMb
        let tier2AutoPaused = lowRamForTier2 || thermalCritical || lowBatteryUnplugged

        let tier2: ModelTierEvaluation
        if tier2AutoPaused {
            var pauseReasons: [String] = []
            if lowRamForTier2 {
                pauseReasons.append("Available RAM (\(snapshot.availRamMb) MB) is below the 1,800 MB minimum for LFM3-1.7B.")
            }
            if thermalCritical {
                pauseReasons.append("Thermal state \(snapshot.thermalState)/4 (>= 3 critical heat) triggered automatic thermal pause.")
            }
            if lowBatteryUnplugged {
                pauseReasons.append("Battery is \(snapshot.batteryPct)% unplugged (< 15%); plug in charger to resume local coding.")
            }
            tier2 = ModelTierEvaluation(
                id: "tier2_local_coder",
                tierTitle: "Tier-2 Local Coder",
                modelName: tier2ModelName,
                status: .paused,
                statusBadgeLabel: "AUTO-PAUSED · SAFE DOWNSHIFT",
                estimatedTokPerSecTenths: 0,
                lockedKvPrecision: kvPrecision,
                plainEnglishExplanation: pauseReasons.joined(separator: " ") + " Enforced KV lock remains \(kvPrecision.rawValue) (never Q8_0/F16).",
                fallbackEngineLabel: "Tier-1 Voice Router + Local Templates"
            )
        } else {
            let t2BaseTenths = 110 + snapshot.perfCores * 35 + (snapshot.totalRamMb >= 12288 ? 80 : (snapshot.totalRamMb >= 8192 ? 45 : 0))
            let t2ThermalPct = snapshot.thermalState == 0 ? 100 : (snapshot.thermalState == 1 ? 90 : 68)
            let t2TokTenths = (t2BaseTenths * t2ThermalPct) / 100
            let t2Throttled = snapshot.thermalState == 2
            tier2 = ModelTierEvaluation(
                id: "tier2_local_coder",
                tierTitle: "Tier-2 Local Coder",
                modelName: tier2ModelName,
                status: t2Throttled ? .throttled : .active,
                statusBadgeLabel: t2Throttled ? "THROTTLED · \(kvPrecision.rawValue)" : "ACTIVE · \(kvPrecision.rawValue)",
                estimatedTokPerSecTenths: t2TokTenths,
                lockedKvPrecision: kvPrecision,
                plainEnglishExplanation: t2Throttled
                    ? "Running LFM3-1.7B at reduced thermal pace with locked \(kvPrecision.compressionLabel) (Q8_0/F16 blocked)."
                    : "Ready for local micro-app & code synthesis with locked \(kvPrecision.compressionLabel) (Q8_0/F16 blocked).",
                fallbackEngineLabel: nil
            )
        }

        // 3. Tier-3 Rich Vision Sidecar (`Gemma-4-E4B mmproj`)
        // Runs ONLY when availRamMb >= 4200 && thermalState <= 1 (and not critically unplugged < 15%),
        // otherwise honestly shows fast < 50 ms local Apple Vision / Android MLKit OCR fallback.
        let visionEligible = snapshot.availRamMb >= tier3MinAvailRamMb && snapshot.thermalState <= 1 && !lowBatteryUnplugged
        let ocrFallbackName = "\(snapshot.platform.localOcrEngineName) (< 50 ms local)"
        let tier3: ModelTierEvaluation
        if visionEligible {
            let t3BaseTenths = 65 + snapshot.perfCores * 18 + (snapshot.totalRamMb >= 12288 ? 35 : 0)
            let t3ThermalPct = snapshot.thermalState == 0 ? 100 : 88
            let t3TokTenths = (t3BaseTenths * t3ThermalPct) / 100
            tier3 = ModelTierEvaluation(
                id: "tier3_vision_sidecar",
                tierTitle: "Tier-3 Rich Vision Sidecar",
                modelName: tier3ModelName,
                status: .active,
                statusBadgeLabel: "ACTIVE · MULTIMODAL READY",
                estimatedTokPerSecTenths: t3TokTenths,
                lockedKvPrecision: nil,
                plainEnglishExplanation: "Multimodal Gemma-4-E4B mmproj active (\(snapshot.availRamMb) MB >= 4,200 MB & thermal \(snapshot.thermalState) <= 1). Fast < 50 ms \(snapshot.platform.localOcrEngineName) remains instant standby.",
                fallbackEngineLabel: ocrFallbackName
            )
        } else {
            var ocrReasons: [String] = []
            if snapshot.availRamMb < tier3MinAvailRamMb {
                ocrReasons.append("available RAM \(snapshot.availRamMb) MB < 4,200 MB")
            }
            if snapshot.thermalState > 1 {
                ocrReasons.append("thermal state \(snapshot.thermalState)/4 > 1")
            }
            if lowBatteryUnplugged {
                ocrReasons.append("battery \(snapshot.batteryPct)% unplugged (< 15%)")
            }
            tier3 = ModelTierEvaluation(
                id: "tier3_vision_sidecar",
                tierTitle: "Tier-3 Rich Vision Sidecar",
                modelName: tier3ModelName,
                status: .fallbackOcr,
                statusBadgeLabel: "OCR FALLBACK · < 50 ms LOCAL",
                estimatedTokPerSecTenths: 0,
                lockedKvPrecision: nil,
                plainEnglishExplanation: "Gemma-4-E4B sidecar skipped (\(ocrReasons.joined(separator: ", "))). Using fast < 50 ms local \(snapshot.platform.localOcrEngineName) fallback with 0 B Cloud.",
                fallbackEngineLabel: ocrFallbackName
            )
        }

        // 4. Execution / Container Substrate (OS-Honest; NEVER local dockerd on iOS or Android API <= 34)
        let avfEligible = (snapshot.platform == .android && snapshot.osApiLevel >= 35 && snapshot.avfHardwareSupported)
        let recommendedSubstrate: ExecutionSubstrateKind
        if avfEligible {
            recommendedSubstrate = .androidAvfPkvmPodman
        } else if snapshot.pairedLanAvailable {
            recommendedSubstrate = .pairedLanMicroVm
        } else {
            recommendedSubstrate = .inProcessWasmWasi
        }

        let wasmEval = ExecutionSubstrateEvaluation(
            kind: .inProcessWasmWasi,
            available: true,
            recommended: recommendedSubstrate == .inProcessWasmWasi,
            badgeLabel: recommendedSubstrate == .inProcessWasmWasi ? "RECOMMENDED · ALL DEVICES" : "AVAILABLE · BUILT-IN",
            honestExplanation: "Deterministic in-process WASM/WASI sandbox runs locally on every iOS & Android device with 0 B Cloud and no root daemon."
        )

        let avfExplanation: String
        if avfEligible {
            avfExplanation = "Android API \(snapshot.osApiLevel) (>= 35) with hardware pKVM AVF detected: runs isolated Linux micro-VM + Rootless Podman safely."
        } else if snapshot.platform == .ios {
            avfExplanation = "Not available on iOS: Apple iOS does not expose local Linux AVF or local dockerd. Use In-Process WASM/WASI or Paired LAN Micro-VM."
        } else if snapshot.osApiLevel <= 34 {
            avfExplanation = "Not available on Android API \(snapshot.osApiLevel) (<= 34): requires Android 15/16 (API >= 35) AVF pKVM; local dockerd is never falsely claimed."
        } else {
            avfExplanation = "Not available: this Android API \(snapshot.osApiLevel) device lacks hardware AVF pKVM virtualization support."
        }
        let avfEval = ExecutionSubstrateEvaluation(
            kind: .androidAvfPkvmPodman,
            available: avfEligible,
            recommended: recommendedSubstrate == .androidAvfPkvmPodman,
            badgeLabel: avfEligible ? "RECOMMENDED · API \(snapshot.osApiLevel) AVF" : "UNAVAILABLE ON THIS OS",
            honestExplanation: avfExplanation
        )

        let lanEval = ExecutionSubstrateEvaluation(
            kind: .pairedLanMicroVm,
            available: snapshot.pairedLanAvailable,
            recommended: recommendedSubstrate == .pairedLanMicroVm,
            badgeLabel: snapshot.pairedLanAvailable ? "RECOMMENDED · LAN PAIRED" : "OPTIONAL · PAIR OVER LAN",
            honestExplanation: snapshot.pairedLanAvailable
                ? "Encrypted ML-KEM-768 LAN link to local Firecracker/vfkit/Podman micro-VM active (0 B public cloud)."
                : "Pair a Mac/Linux machine on your local Wi-Fi LAN for Firecracker/vfkit/Podman containers without any cloud relay."
        )

        let downshiftActive = tier2AutoPaused || snapshot.thermalState >= 2 || lowBatteryUnplugged

        // 5. Plain-Language Next-Step Suggestions
        var suggestions: [String] = []
        if lowBatteryUnplugged {
            suggestions.append("Plug in a charger (> 15% or AC) to lift battery downshift and re-enable LFM3-1.7B local coding.")
        }
        if snapshot.thermalState >= 2 {
            suggestions.append("Let the phone cool to thermal 0–1 to restore peak tok/s and unlock Gemma-4-E4B vision.")
        }
        if lowRamForTier2 {
            suggestions.append("On \(snapshot.totalRamMb / 1024) GB silicon, keep FunctionGemma-270M + In-Process WASM/WASI active or pair a LAN micro-VM for heavy builds.")
        } else {
            suggestions.append("Lock \(kvPrecision.rawValue) KV cache on LFM3-1.7B — saves 3.56×–5.57× memory vs F16 and prevents Jetsam/LMK kills.")
        }
        if avfEligible {
            suggestions.append("Enable Android 15/16 AVF pKVM + Rootless Podman for on-device Linux toolchains without cloud offload.")
        } else if !snapshot.pairedLanAvailable {
            suggestions.append("Start immediately with In-Process WASM/WASI; optionally pair a LAN Micro-VM when you need full Linux containers.")
        }

        let summaryHeadline: String
        if tier3.status == .active && tier2.status == .active {
            summaryHeadline = "Full 3-Tier Sovereign Stack Ready (\(kvPrecision.rawValue) KV · \(recommendedSubstrate.title))"
        } else if tier2.status != .paused {
            summaryHeadline = "Voice + Local Coder Ready (\(kvPrecision.rawValue) KV · Fast < 50 ms OCR Fallback)"
        } else {
            summaryHeadline = "Safe Downshift Active — Voice Router + WASM/WASI Online (LFM3 Paused)"
        }

        return HardwareCapabilityReport(
            snapshot: snapshot,
            tier1VoiceRouter: tier1,
            tier2LocalCoder: tier2,
            tier3VisionSidecar: tier3,
            enforcedLfm3KvPrecision: kvPrecision,
            substrates: [wasmEval, avfEval, lanEval],
            recommendedSubstrate: recommendedSubstrate,
            localDockerdSupported: false,
            downshiftActive: downshiftActive,
            plainLanguageSuggestions: suggestions,
            summaryHeadline: summaryHeadline
        )
    }

    public static func buildOptimalPlan(from report: HardwareCapabilityReport) -> AppliedHardwarePlan {
        let preimage = "selfware.hwplan.v1|tier=\(report.snapshot.tier.rawValue)|ram=\(report.snapshot.availRamMb)|kv=\(report.enforcedLfm3KvPrecision.rawValue)|sub=\(report.recommendedSubstrate.rawValue)|t1=\(report.tier1VoiceRouter.status.rawValue)|t2=\(report.tier2LocalCoder.status.rawValue)|t3=\(report.tier3VisionSidecar.status.rawValue)"
        let digest = SwpohEngine.sha256Hex(preimage)
        return AppliedHardwarePlan(
            profileLabel: report.snapshot.profileLabel,
            enforcedKvPrecision: report.enforcedLfm3KvPrecision,
            tier1Status: report.tier1VoiceRouter.status,
            tier2Status: report.tier2LocalCoder.status,
            tier3Status: report.tier3VisionSidecar.status,
            selectedSubstrate: report.recommendedSubstrate,
            planDigestHex: digest,
            cloudEgressBytes: 0
        )
    }
}

// MARK: - 2. Human-Behind-Key (`swpoh1`) Post-Quantum Proof-of-Human Engine

public enum SwpohAttackSimulation: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case headlessBotNoBiometric = "headless_bot_no_biometric"
    case noLivenessGesture = "no_liveness_gesture"
    case replayedNonceOrCounter = "replayed_nonce_or_counter"
    case expiredChallenge = "expired_challenge"
    case lostPhoneRevokedEnclave = "lost_phone_revoked_enclave"

    public var id: String { rawValue }

    public var buttonTitle: String {
        switch self {
        case .headlessBotNoBiometric:
            return "Headless Bot / Cron (No Biometric)"
        case .noLivenessGesture:
            return "No Liveness Gesture"
        case .replayedNonceOrCounter:
            return "Replayed Nonce (ctr <= prev)"
        case .expiredChallenge:
            return "Expired Challenge (> 120s)"
        case .lostPhoneRevokedEnclave:
            return "Lost Phone (Revoked Enclave)"
        }
    }

    public var expectedFailureCode: SwpohFailureCode {
        switch self {
        case .headlessBotNoBiometric: return .headlessBotNoBiometric
        case .noLivenessGesture: return .noLivenessGesture
        case .replayedNonceOrCounter: return .replayedNonceOrCounter
        case .expiredChallenge: return .expiredChallenge
        case .lostPhoneRevokedEnclave: return .revokedEnclave
        }
    }
}

public enum SwpohFailureCode: String, Codable, Equatable, Hashable, Sendable {
    case headlessBotNoBiometric = "HEADLESS_BOT_NO_BIOMETRIC"
    case noLivenessGesture = "NO_LIVENESS_GESTURE"
    case replayedNonceOrCounter = "REPLAYED_NONCE_OR_COUNTER"
    case expiredChallenge = "EXPIRED_CHALLENGE_TTL_EXCEEDED"
    case revokedEnclave = "REVOKED_ENCLAVE_SILICON"
    case biometricEgressViolation = "BIOMETRIC_EGRESS_NONZERO"
    case invalidRecoveryPhrase = "INVALID_24_WORD_RECOVERY"
    case reusedRevokedSilicon = "REUSED_REVOKED_SILICON_ID"
}

public struct SwpohProofToken: Equatable, Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let pqDid: String
    public let enclaveDeviceId: String
    public let counter: UInt64
    public let challengeNonce: String
    public let issuedAtSec: Int64
    public let ttlSec: Int
    public let biometricBytesInPayload: Int
    public let canonicalPreimage: String
    public let sha256DigestHex: String
    public let tokenString: String
    public let qrPayload: String
    public let honestBackingLabel: String

    public var shortDigestHex: String {
        String(sha256DigestHex.prefix(32))
    }

    public var description: String {
        "<SwpohProofToken token=\(tokenString) did=\(pqDid) enclave=\(enclaveDeviceId) ctr=\(counter) ttl=\(ttlSec)s biometric_bytes=0 B recovery_words=[REDACTED] enclave_secret=[HARDWARE_NON_EXPORTABLE]>"
    }

    public var debugDescription: String { description }
}

public struct SwpohRejection: Equatable, Hashable, Sendable {
    public let code: SwpohFailureCode
    public let title: String
    public let plainEnglishReason: String
}

public enum SwpohMintOutcome: Equatable, Hashable, Sendable {
    case minted(SwpohProofToken)
    case blocked(SwpohRejection)
}

public enum SwpohRebindOutcome: Equatable, Hashable, Sendable {
    case rebound(pqDid: String, revokedEnclaveId: String, newEnclaveId: String, counter: UInt64)
    case blocked(SwpohRejection)
}

/// Sensitive state container for `swpoh1` Proof-of-Human attestation.
/// Overrides `description` and `debugDescription` to guarantee zero biometric or 24-word recovery leak.
public struct SwpohAttestationState: Equatable, Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public static let canonicalGoldenDid = "did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8"
    public static let canonicalInitialEnclaveId = "enclave-silicon-gen1"
    public static let canonicalInitialNonce = "ch_swpoh_v1_0001"
    public static let canonicalIssuedAtSec: Int64 = 1_765_640_000
    public static let maxAllowedTtlSec: Int = 120
    public static let honestBackingLabel = "UI Deterministic SHA-256 · Rust FIPS 204 Enclave Backing"

    public var pqDid: String
    public var enclaveDeviceId: String
    public var enclaveHardwareBacked: Bool
    public var enclaveBindingActive: Bool
    public var revokedEnclaveIds: [String]
    public var counter: UInt64
    public var challengeNonce: String
    public var issuedAtSec: Int64
    public var currentTimeSec: Int64
    public var ttlSec: Int
    public var localBiometricUnlocked: Bool
    public var livenessGesturePassed: Bool
    public let biometricBytesInPayload: Int
    public var lastProof: SwpohProofToken?
    public var lastRejection: SwpohRejection?
    public var lastRecoveryBanner: String?

    public init(
        pqDid: String = SwpohAttestationState.canonicalGoldenDid,
        enclaveDeviceId: String = SwpohAttestationState.canonicalInitialEnclaveId,
        enclaveHardwareBacked: Bool = true,
        enclaveBindingActive: Bool = true,
        revokedEnclaveIds: [String] = [],
        counter: UInt64 = 0,
        challengeNonce: String = SwpohAttestationState.canonicalInitialNonce,
        issuedAtSec: Int64 = SwpohAttestationState.canonicalIssuedAtSec,
        currentTimeSec: Int64 = SwpohAttestationState.canonicalIssuedAtSec + 15,
        ttlSec: Int = SwpohAttestationState.maxAllowedTtlSec,
        localBiometricUnlocked: Bool = true,
        livenessGesturePassed: Bool = true,
        lastProof: SwpohProofToken? = nil,
        lastRejection: SwpohRejection? = nil,
        lastRecoveryBanner: String? = nil
    ) {
        self.pqDid = pqDid
        self.enclaveDeviceId = enclaveDeviceId
        self.enclaveHardwareBacked = enclaveHardwareBacked
        self.enclaveBindingActive = enclaveBindingActive
        self.revokedEnclaveIds = revokedEnclaveIds
        self.counter = counter
        self.challengeNonce = challengeNonce
        self.issuedAtSec = issuedAtSec
        self.currentTimeSec = currentTimeSec
        self.ttlSec = ttlSec
        self.localBiometricUnlocked = localBiometricUnlocked
        self.livenessGesturePassed = livenessGesturePassed
        self.biometricBytesInPayload = 0
        self.lastProof = lastProof
        self.lastRejection = lastRejection
        self.lastRecoveryBanner = lastRecoveryBanner
    }

    public var description: String {
        "<SwpohAttestationState did=\(pqDid) enclave=\(enclaveDeviceId) active=\(enclaveBindingActive) ctr=\(counter) ttl=\(ttlSec)s biometric_bytes=0 B recovery_words=[REDACTED] enclave_secret=[HARDWARE_NON_EXPORTABLE]>"
    }

    public var debugDescription: String { description }

    public func safeTelemetrySummary() -> String {
        "did=\(pqDid) | enclave=\(enclaveDeviceId) | active=\(enclaveBindingActive) | ctr=\(counter) | revoked=\(revokedEnclaveIds.count) | biometric_bytes=0 B | cloud_egress=0 B"
    }
}

/// Deterministic `swpoh1` Proof-of-Human Engine (`CryptoKit.SHA256`), bit-exact with Android `SwpohEngine`.
public enum SwpohEngine {
    public static let goldenPreimage =
        "selfware.swpoh1.v1|did=did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8|enclave=enclave-silicon-gen1|ctr=1|nonce=ch_swpoh_v1_0001|iat=1765640000|ttl=120|bio_bytes=0"
    public static let goldenSha256Hex =
        "662f260855f970924b0eccd665be2013d955d3726af41d94c9c97e88c0bc14c9"
    public static let goldenTokenString =
        "swpoh1:662f260855f970924b0eccd665be2013:c1:t120"
    public static let goldenQrPayload =
        "swpoh1|did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8|662f260855f970924b0eccd665be2013|c1|bio0"

    public static let goldenGen2Sha256Hex =
        "c05f47cfe9bef9d4603c3cf2b8b0a778ce721ea290255e69fdba1b7c0f4b07a9"
    public static let goldenGen2TokenString =
        "swpoh1:c05f47cfe9bef9d4603c3cf2b8b0a778:c2:t120"

    public static func sha256Hex(_ text: String) -> String {
        let digest = SHA256.hash(data: Data(text.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func canonicalPreimage(
        pqDid: String,
        enclaveDeviceId: String,
        counter: UInt64,
        challengeNonce: String,
        issuedAtSec: Int64,
        ttlSec: Int
    ) -> String {
        "selfware.swpoh1.v1|did=\(pqDid)|enclave=\(enclaveDeviceId)|ctr=\(counter)|nonce=\(challengeNonce)|iat=\(issuedAtSec)|ttl=\(ttlSec)|bio_bytes=0"
    }

    /// Evaluates all fail-closed Proof-of-Human security gates and mints a deterministic `swpoh1` token.
    public static func evaluateAndMint(
        pqDid: String,
        enclaveDeviceId: String,
        enclaveHardwareBacked: Bool,
        enclaveBindingActive: Bool,
        revokedEnclaveIds: [String],
        previousCounter: UInt64,
        proposedCounter: UInt64,
        challengeNonce: String,
        issuedAtSec: Int64,
        currentTimeSec: Int64,
        ttlSec: Int,
        localBiometricUnlocked: Bool,
        livenessGesturePassed: Bool,
        biometricBytesInPayload: Int = 0
    ) -> SwpohMintOutcome {
        // Gate 1: Active non-revoked hardware enclave binding
        if !enclaveHardwareBacked || !enclaveBindingActive || revokedEnclaveIds.contains(enclaveDeviceId) {
            return .blocked(
                SwpohRejection(
                    code: .revokedEnclave,
                    title: "HARD BLOCKED · Revoked / Unbound Enclave",
                    plainEnglishReason: "This device's Secure Enclave / StrongBox binding (\(enclaveDeviceId)) is revoked or inactive. Re-bind on new silicon using your 24-word PQ recovery + fresh human biometric."
                )
            )
        }

        // Gate 2: Local hardware biometric unlock (blocks headless bots & cron daemons)
        if !localBiometricUnlocked {
            return .blocked(
                SwpohRejection(
                    code: .headlessBotNoBiometric,
                    title: "HARD BLOCKED · Headless Bot / No Biometric",
                    plainEnglishReason: "Headless bot or background cron blocked: Secure Enclave / StrongBox local human biometric unlock is mandatory (0 B biometric data leaves silicon)."
                )
            )
        }

        // Gate 3: Live local human liveness gesture
        if !livenessGesturePassed {
            return .blocked(
                SwpohRejection(
                    code: .noLivenessGesture,
                    title: "HARD BLOCKED · Missing Liveness Gesture",
                    plainEnglishReason: "Live human liveness gesture did not complete. Attestation failed closed to block unattended automation or spoofed prompts."
                )
            )
        }

        // Gate 4: Strict monotonic anti-replay counter (proposedCounter > previousCounter)
        if proposedCounter <= previousCounter {
            return .blocked(
                SwpohRejection(
                    code: .replayedNonceOrCounter,
                    title: "HARD BLOCKED · Replayed Nonce / Counter",
                    plainEnglishReason: "Replay detected: counter \(proposedCounter) <= previous counter \(previousCounter). Every swpoh1 proof requires a strictly increasing monotonic counter."
                )
            )
        }

        // Gate 5: Strict TTL <= 120s & freshness check
        let ageSec = currentTimeSec - issuedAtSec
        if ttlSec <= 0 || ttlSec > SwpohAttestationState.maxAllowedTtlSec || ageSec < 0 || ageSec > Int64(ttlSec) {
            return .blocked(
                SwpohRejection(
                    code: .expiredChallenge,
                    title: "HARD BLOCKED · Expired Challenge (> 120s)",
                    plainEnglishReason: "Challenge age \(ageSec)s (TTL \(ttlSec)s) violates the strict <= 120s freshness ceiling. Request a fresh local challenge nonce."
                )
            )
        }

        // Gate 6: Zero biometric bytes in egress payload
        if biometricBytesInPayload != 0 {
            return .blocked(
                SwpohRejection(
                    code: .biometricEgressViolation,
                    title: "HARD BLOCKED · Biometric Egress Violation",
                    plainEnglishReason: "Refused to mint payload with \(biometricBytesInPayload) B biometric bytes. Biometric bytes in payload must ALWAYS be 0 B."
                )
            )
        }

        let preimage = canonicalPreimage(
            pqDid: pqDid,
            enclaveDeviceId: enclaveDeviceId,
            counter: proposedCounter,
            challengeNonce: challengeNonce,
            issuedAtSec: issuedAtSec,
            ttlSec: ttlSec
        )
        let digestHex = sha256Hex(preimage)
        let shortDigest = String(digestHex.prefix(32))
        let tokenString = "swpoh1:\(shortDigest):c\(proposedCounter):t\(ttlSec)"
        let qrPayload = "swpoh1|\(pqDid)|\(shortDigest)|c\(proposedCounter)|bio0"

        return .minted(
            SwpohProofToken(
                pqDid: pqDid,
                enclaveDeviceId: enclaveDeviceId,
                counter: proposedCounter,
                challengeNonce: challengeNonce,
                issuedAtSec: issuedAtSec,
                ttlSec: ttlSec,
                biometricBytesInPayload: 0,
                canonicalPreimage: preimage,
                sha256DigestHex: digestHex,
                tokenString: tokenString,
                qrPayload: qrPayload,
                honestBackingLabel: SwpohAttestationState.honestBackingLabel
            )
        )
    }

    /// Mints the next monotonic `swpoh1` proof on `state` when live human biometric + liveness succeed.
    public static func mintNextProof(state: inout SwpohAttestationState) -> SwpohMintOutcome {
        let nextCounter = state.counter + 1
        let outcome = evaluateAndMint(
            pqDid: state.pqDid,
            enclaveDeviceId: state.enclaveDeviceId,
            enclaveHardwareBacked: state.enclaveHardwareBacked,
            enclaveBindingActive: state.enclaveBindingActive,
            revokedEnclaveIds: state.revokedEnclaveIds,
            previousCounter: state.counter,
            proposedCounter: nextCounter,
            challengeNonce: state.challengeNonce,
            issuedAtSec: state.issuedAtSec,
            currentTimeSec: state.currentTimeSec,
            ttlSec: state.ttlSec,
            localBiometricUnlocked: state.localBiometricUnlocked,
            livenessGesturePassed: state.livenessGesturePassed,
            biometricBytesInPayload: 0
        )
        switch outcome {
        case .minted(let token):
            state.counter = nextCounter
            state.lastProof = token
            state.lastRejection = nil
            // Advance deterministic nonce for subsequent mints while preserving initial golden vector on counter 1
            state.challengeNonce = String(format: "ch_swpoh_v1_%04llu", nextCounter + 1)
            state.issuedAtSec += 30
            state.currentTimeSec = state.issuedAtSec + 15
        case .blocked(let rejection):
            state.lastRejection = rejection
        }
        return outcome
    }

    /// Simulates one of the 5 fail-closed Proof-of-Human attack scenarios without corrupting valid counter monotonicity.
    public static func simulateAttack(
        _ attack: SwpohAttackSimulation,
        state: inout SwpohAttestationState
    ) -> SwpohMintOutcome {
        let outcome: SwpohMintOutcome
        switch attack {
        case .headlessBotNoBiometric:
            outcome = evaluateAndMint(
                pqDid: state.pqDid,
                enclaveDeviceId: state.enclaveDeviceId,
                enclaveHardwareBacked: state.enclaveHardwareBacked,
                enclaveBindingActive: state.enclaveBindingActive,
                revokedEnclaveIds: state.revokedEnclaveIds,
                previousCounter: state.counter,
                proposedCounter: state.counter + 1,
                challengeNonce: state.challengeNonce,
                issuedAtSec: state.issuedAtSec,
                currentTimeSec: state.currentTimeSec,
                ttlSec: state.ttlSec,
                localBiometricUnlocked: false,
                livenessGesturePassed: true,
                biometricBytesInPayload: 0
            )
        case .noLivenessGesture:
            outcome = evaluateAndMint(
                pqDid: state.pqDid,
                enclaveDeviceId: state.enclaveDeviceId,
                enclaveHardwareBacked: state.enclaveHardwareBacked,
                enclaveBindingActive: state.enclaveBindingActive,
                revokedEnclaveIds: state.revokedEnclaveIds,
                previousCounter: state.counter,
                proposedCounter: state.counter + 1,
                challengeNonce: state.challengeNonce,
                issuedAtSec: state.issuedAtSec,
                currentTimeSec: state.currentTimeSec,
                ttlSec: state.ttlSec,
                localBiometricUnlocked: true,
                livenessGesturePassed: false,
                biometricBytesInPayload: 0
            )
        case .replayedNonceOrCounter:
            // Attempt to replay counter <= previousCounter
            let prev = max(UInt64(1), state.counter)
            outcome = evaluateAndMint(
                pqDid: state.pqDid,
                enclaveDeviceId: state.enclaveDeviceId,
                enclaveHardwareBacked: state.enclaveHardwareBacked,
                enclaveBindingActive: state.enclaveBindingActive,
                revokedEnclaveIds: state.revokedEnclaveIds,
                previousCounter: prev,
                proposedCounter: prev,
                challengeNonce: state.challengeNonce,
                issuedAtSec: state.issuedAtSec,
                currentTimeSec: state.currentTimeSec,
                ttlSec: state.ttlSec,
                localBiometricUnlocked: true,
                livenessGesturePassed: true,
                biometricBytesInPayload: 0
            )
        case .expiredChallenge:
            outcome = evaluateAndMint(
                pqDid: state.pqDid,
                enclaveDeviceId: state.enclaveDeviceId,
                enclaveHardwareBacked: state.enclaveHardwareBacked,
                enclaveBindingActive: state.enclaveBindingActive,
                revokedEnclaveIds: state.revokedEnclaveIds,
                previousCounter: state.counter,
                proposedCounter: state.counter + 1,
                challengeNonce: state.challengeNonce,
                issuedAtSec: state.issuedAtSec,
                currentTimeSec: state.issuedAtSec + 185,
                ttlSec: 120,
                localBiometricUnlocked: true,
                livenessGesturePassed: true,
                biometricBytesInPayload: 0
            )
        case .lostPhoneRevokedEnclave:
            outcome = evaluateAndMint(
                pqDid: state.pqDid,
                enclaveDeviceId: state.enclaveDeviceId,
                enclaveHardwareBacked: state.enclaveHardwareBacked,
                enclaveBindingActive: false,
                revokedEnclaveIds: state.revokedEnclaveIds + [state.enclaveDeviceId],
                previousCounter: state.counter,
                proposedCounter: state.counter + 1,
                challengeNonce: state.challengeNonce,
                issuedAtSec: state.issuedAtSec,
                currentTimeSec: state.currentTimeSec,
                ttlSec: state.ttlSec,
                localBiometricUnlocked: true,
                livenessGesturePassed: true,
                biometricBytesInPayload: 0
            )
        }

        if case .blocked(let rejection) = outcome {
            state.lastRejection = rejection
        }
        return outcome
    }

    /// Revokes the old silicon enclave permanently (Lost Phone flow) while preserving the exact `did:swpq1:...` identity.
    public static func revokeOldEnclave(state: inout SwpohAttestationState) -> String {
        let oldId = state.enclaveDeviceId
        if !state.revokedEnclaveIds.contains(oldId) {
            state.revokedEnclaveIds.append(oldId)
        }
        state.enclaveBindingActive = false
        state.localBiometricUnlocked = false
        state.livenessGesturePassed = false
        state.lastProof = nil
        state.lastRejection = SwpohRejection(
            code: .revokedEnclave,
            title: "OLD SILICON REVOKED · \(oldId)",
            plainEnglishReason: "Lost device \(oldId) is permanently revoked. Your PQ DID (\(state.pqDid)) is intact — complete 24-word PQ recovery + fresh biometric re-bind on new silicon."
        )
        state.lastRecoveryBanner = "Revoked lost silicon \(oldId). DID \(state.pqDid) preserved — ready to re-bind on new hardware."
        return oldId
    }

    /// Re-binds the preserved `did:swpq1:...` onto brand-new hardware silicon using 24-word PQ recovery
    /// plus mandatory fresh human biometric + liveness verification.
    public static func rebindOnNewSilicon(
        state: inout SwpohAttestationState,
        newEnclaveId: String,
        recoveryWordCount: Int = 24,
        recoveryChecksumValid: Bool = true,
        freshBiometricUnlocked: Bool = true,
        freshLivenessPassed: Bool = true
    ) -> SwpohRebindOutcome {
        guard recoveryWordCount == 24 && recoveryChecksumValid else {
            let rej = SwpohRejection(
                code: .invalidRecoveryPhrase,
                title: "RE-BIND BLOCKED · 24-Word PQ Recovery Required",
                plainEnglishReason: "All 24 valid paper recovery words with matching 8-bit SHA-256 checksum are required to re-bind \(state.pqDid)."
            )
            state.lastRejection = rej
            return .blocked(rej)
        }
        guard freshBiometricUnlocked else {
            let rej = SwpohRejection(
                code: .headlessBotNoBiometric,
                title: "RE-BIND BLOCKED · Fresh Biometric Required",
                plainEnglishReason: "New silicon binding requires live local Secure Enclave / StrongBox human biometric authentication."
            )
            state.lastRejection = rej
            return .blocked(rej)
        }
        guard freshLivenessPassed else {
            let rej = SwpohRejection(
                code: .noLivenessGesture,
                title: "RE-BIND BLOCKED · Fresh Liveness Required",
                plainEnglishReason: "Complete a fresh live human liveness gesture on the new device before activating enclave binding."
            )
            state.lastRejection = rej
            return .blocked(rej)
        }
        let cleanedNewId = newEnclaveId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanedNewId.isEmpty && !state.revokedEnclaveIds.contains(cleanedNewId) && cleanedNewId != state.enclaveDeviceId else {
            let rej = SwpohRejection(
                code: .reusedRevokedSilicon,
                title: "RE-BIND BLOCKED · Revoked Silicon ID",
                plainEnglishReason: "Cannot re-bind onto a previously revoked silicon ID (\(cleanedNewId)). A fresh hardware enclave is required."
            )
            state.lastRejection = rej
            return .blocked(rej)
        }

        let revokedOld = revokeOldEnclave(state: &state)
        state.enclaveDeviceId = cleanedNewId
        state.enclaveHardwareBacked = true
        state.enclaveBindingActive = true
        state.localBiometricUnlocked = true
        state.livenessGesturePassed = true
        state.lastRejection = nil
        state.lastRecoveryBanner = "Preserved \(state.pqDid) · revoked \(revokedOld) · freshly bound to \(cleanedNewId) (0 B biometric egress)."
        return .rebound(
            pqDid: state.pqDid,
            revokedEnclaveId: revokedOld,
            newEnclaveId: cleanedNewId,
            counter: state.counter
        )
    }
}

// MARK: - 3. Monotonic 6-Step Sovereign Setup Loop FSM

public enum SovereignSetupStep: Int, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case probeHardware = 1
    case lockModelAndKv = 2
    case privacyBubbleAndPermissions = 3
    case pqKeyGenesisOrRestore = 4
    case humanBehindKeyEnclaveBind = 5
    case offlineVerificationAndReady = 6

    public var id: Int { rawValue }

    public var title: String {
        switch self {
        case .probeHardware:
            return "1. Probe Hardware"
        case .lockModelAndKv:
            return "2. Lock Model & 4-Bit GSQ KV"
        case .privacyBubbleAndPermissions:
            return "3. Privacy Bubble & Permissions"
        case .pqKeyGenesisOrRestore:
            return "4. 24-Word PQ Key Genesis/Restore"
        case .humanBehindKeyEnclaveBind:
            return "5. Human-Behind-Key Enclave Bind"
        case .offlineVerificationAndReady:
            return "6. Offline Verification & Ready"
        }
    }

    public var plainDescription: String {
        switch self {
        case .probeHardware:
            return "Measure RAM, thermal state, battery power, and OS container honesty (WASM/WASI vs AVF vs Paired LAN)."
        case .lockModelAndKv:
            return "Lock FunctionGemma-270M + LFM3-1.7B with 4-bit GSQ / TurboQuant KV (never Q8_0 or F16)."
        case .privacyBubbleAndPermissions:
            return "Enforce 0 B Cloud Sovereign Device-Only bubble and explicit local mic/biometric permission scopes."
        case .pqKeyGenesisOrRestore:
            return "Generate or restore your 24-word ML-DSA-65 + ML-KEM-768 sovereign key (paper-only backup)."
        case .humanBehindKeyEnclaveBind:
            return "Bind PQ identity to Secure Enclave / StrongBox local biometrics (0 B biometric egress) and mint swpoh1."
        case .offlineVerificationAndReady:
            return "Verify 0 B Cloud, 0 B Biometric, 4-bit GSQ KV, and PQ+PoH integrity offline — unlock launch pills."
        }
    }

    public var actionButtonLabel: String {
        switch self {
        case .probeHardware: return "Run Hardware Probe"
        case .lockModelAndKv: return "Lock 4-Bit GSQ KV Plan"
        case .privacyBubbleAndPermissions: return "Seal 0 B Cloud Privacy Bubble"
        case .pqKeyGenesisOrRestore: return "Confirm 24-Word PQ Key"
        case .humanBehindKeyEnclaveBind: return "Bind Enclave & Mint swpoh1"
        case .offlineVerificationAndReady: return "Run Offline Self-Check & Finish"
        }
    }

    public var prerequisite: SovereignSetupStep? {
        SovereignSetupStep(rawValue: rawValue - 1)
    }
}

public enum SetupNextStepAction: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case buildFirstAppByVoice = "build_first_app_by_voice"
    case openPqWallet = "open_pq_wallet"
    case exportOfflineProofQr = "export_offline_proof_qr"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .buildFirstAppByVoice: return "Build First App by Voice"
        case .openPqWallet: return "Open PQ Wallet"
        case .exportOfflineProofQr: return "Export Offline Proof QR"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .buildFirstAppByVoice: return "mic.fill"
        case .openPqWallet: return "lock.shield.fill"
        case .exportOfflineProofQr: return "qrcode"
        }
    }
}

public enum SetupStepAdvanceOutcome: Equatable, Hashable, Sendable {
    case completed(step: SovereignSetupStep, completedCount: Int)
    case blocked(step: SovereignSetupStep, missingPrerequisite: SovereignSetupStep, reason: String)
}

public enum HighRiskSigningGateOutcome: Equatable, Hashable, Sendable {
    case permitted(pqDid: String, swpohToken: String)
    case locked(reason: String, missingSteps: [SovereignSetupStep])
}

public struct SovereignSetupFsmState: Equatable, Hashable, Sendable {
    public var completedSteps: Set<SovereignSetupStep>
    public var hardwareIntrospectionCount: Int
    public var lastHardwareReprobeSummary: String?
    public var lastError: String?
    public var lastNextStepAction: SetupNextStepAction?

    public init(
        completedSteps: Set<SovereignSetupStep> = [],
        hardwareIntrospectionCount: Int = 0,
        lastHardwareReprobeSummary: String? = nil,
        lastError: String? = nil,
        lastNextStepAction: SetupNextStepAction? = nil
    ) {
        self.completedSteps = completedSteps
        self.hardwareIntrospectionCount = hardwareIntrospectionCount
        self.lastHardwareReprobeSummary = lastHardwareReprobeSummary
        self.lastError = lastError
        self.lastNextStepAction = lastNextStepAction
    }

    public var completedCount: Int { completedSteps.count }

    public var nextPendingStep: SovereignSetupStep? {
        SovereignSetupStep.allCases.first { !completedSteps.contains($0) }
    }

    public var isAllComplete: Bool {
        completedSteps.count == SovereignSetupStep.allCases.count
    }

    /// Strict fail-closed gate: high-risk PQ & PoH signing stays LOCKED until Steps 4 & 5 BOTH complete.
    public func isHighRiskPqPohSigningUnlocked(enclaveBindingActive: Bool) -> Bool {
        completedSteps.contains(.pqKeyGenesisOrRestore)
            && completedSteps.contains(.humanBehindKeyEnclaveBind)
            && enclaveBindingActive
    }

    /// Attempts to complete `step` strictly monotonically. Out-of-order jumps are rejected fail-closed.
    public mutating func attemptComplete(step: SovereignSetupStep) -> SetupStepAdvanceOutcome {
        for prior in SovereignSetupStep.allCases where prior.rawValue < step.rawValue {
            if !completedSteps.contains(prior) {
                let reason = "Monotonic setup lock: complete '\(prior.title)' before '\(step.title)'."
                lastError = reason
                return .blocked(step: step, missingPrerequisite: prior, reason: reason)
            }
        }
        completedSteps.insert(step)
        if step == .probeHardware {
            hardwareIntrospectionCount += 1
        }
        lastError = nil
        return .completed(step: step, completedCount: completedSteps.count)
    }
}

// MARK: - 4. Unified Studio State

public struct HardwareSetupAndHumanPqState: Equatable, Sendable {
    public var selectedTab: HardwareSetupStudioTab
    public var detectedTier: HardwareSiliconTier
    public var snapshot: DeviceHardwareSnapshot
    public var appliedHardwarePlan: AppliedHardwarePlan?
    public var swpoh: SwpohAttestationState
    public var setupFsm: SovereignSetupFsmState
    public var statusBanner: String?
    public var showLostPhoneRecoveryPanel: Bool

    public var capabilityReport: HardwareCapabilityReport {
        HardwareCapabilityEvaluator.evaluate(snapshot)
    }

    public var isHighRiskSigningUnlocked: Bool {
        setupFsm.isHighRiskPqPohSigningUnlocked(enclaveBindingActive: swpoh.enclaveBindingActive)
    }

    public init(
        selectedTab: HardwareSetupStudioTab = .hardwareIntrospection,
        detectedTier: HardwareSiliconTier = .flagship8Gb,
        snapshot: DeviceHardwareSnapshot? = nil,
        appliedHardwarePlan: AppliedHardwarePlan? = nil,
        swpoh: SwpohAttestationState = SwpohAttestationState(),
        setupFsm: SovereignSetupFsmState = SovereignSetupFsmState(),
        statusBanner: String? = nil,
        showLostPhoneRecoveryPanel: Bool = false
    ) {
        self.selectedTab = selectedTab
        self.detectedTier = detectedTier
        self.snapshot = snapshot ?? detectedTier.defaultSnapshot
        self.appliedHardwarePlan = appliedHardwarePlan
        self.swpoh = swpoh
        self.setupFsm = setupFsm
        self.statusBanner = statusBanner
        self.showLostPhoneRecoveryPanel = showLostPhoneRecoveryPanel
    }

    public static func sampleDeterministicState(
        selectedTab: HardwareSetupStudioTab = .hardwareIntrospection,
        tier: HardwareSiliconTier = .flagship8Gb,
        mintInitialProof: Bool = true,
        completedSetupSteps: Set<SovereignSetupStep> = [.probeHardware, .lockModelAndKv]
    ) -> HardwareSetupAndHumanPqState {
        var swpohState = SwpohAttestationState()
        if mintInitialProof {
            _ = SwpohEngine.mintNextProof(state: &swpohState)
        }
        return HardwareSetupAndHumanPqState(
            selectedTab: selectedTab,
            detectedTier: tier,
            snapshot: tier.defaultSnapshot,
            appliedHardwarePlan: nil,
            swpoh: swpohState,
            setupFsm: SovereignSetupFsmState(
                completedSteps: completedSetupSteps,
                hardwareIntrospectionCount: completedSetupSteps.contains(.probeHardware) ? 1 : 0
            ),
            statusBanner: nil,
            showLostPhoneRecoveryPanel: false
        )
    }

    public mutating func selectSiliconTier(_ tier: HardwareSiliconTier) {
        let currentThermal = snapshot.thermalState
        let currentBattery = snapshot.batteryPct
        let currentPlugged = snapshot.pluggedIn
        snapshot = tier.defaultSnapshot.withTelemetry(
            thermalState: currentThermal,
            batteryPct: currentBattery,
            pluggedIn: currentPlugged
        )
        statusBanner = "Inspecting \(tier.displayName) · \(capabilityReport.enforcedLfm3KvPrecision.rawValue) KV · \(capabilityReport.recommendedSubstrate.title)."
    }

    public mutating func updateThermalState(_ level: Int) {
        snapshot = snapshot.withTelemetry(thermalState: level)
    }

    public mutating func updateBattery(pct: Int? = nil, pluggedIn: Bool? = nil) {
        snapshot = snapshot.withTelemetry(batteryPct: pct, pluggedIn: pluggedIn)
    }

    @discardableResult
    public mutating func applyOptimalHardwarePlan() -> AppliedHardwarePlan {
        let report = capabilityReport
        let plan = HardwareCapabilityEvaluator.buildOptimalPlan(from: report)
        appliedHardwarePlan = plan
        statusBanner = "Applied optimal plan for \(plan.profileLabel) · KV \(plan.enforcedKvPrecision.rawValue) · \(plan.selectedSubstrate.title) · 0 B Cloud."
        return plan
    }

    @discardableResult
    public mutating func verifyHumanAndMintProof() -> SwpohMintOutcome {
        if swpoh.enclaveBindingActive {
            swpoh.localBiometricUnlocked = true
            swpoh.livenessGesturePassed = true
        }
        let outcome = SwpohEngine.mintNextProof(state: &swpoh)
        switch outcome {
        case .minted(let token):
            statusBanner = "Minted \(token.tokenString) · 0 B biometric egress · 0 B Cloud."
        case .blocked(let rejection):
            statusBanner = "\(rejection.title): \(rejection.plainEnglishReason)"
        }
        return outcome
    }

    @discardableResult
    public mutating func runAttackSimulation(_ attack: SwpohAttackSimulation) -> SwpohMintOutcome {
        let outcome = SwpohEngine.simulateAttack(attack, state: &swpoh)
        if case .blocked(let rejection) = outcome {
            statusBanner = "Simulation verified fail-closed: \(rejection.title)."
        }
        return outcome
    }

    @discardableResult
    public mutating func executeLostPhoneRevokeAndRebind(
        newEnclaveId: String? = nil,
        recoveryWordCount: Int = 24,
        recoveryChecksumValid: Bool = true,
        freshBiometricUnlocked: Bool = true,
        freshLivenessPassed: Bool = true
    ) -> SwpohRebindOutcome {
        let nextGenIndex = swpoh.revokedEnclaveIds.count + 2
        let targetSilicon = newEnclaveId ?? "enclave-silicon-gen\(nextGenIndex)"
        let outcome = SwpohEngine.rebindOnNewSilicon(
            state: &swpoh,
            newEnclaveId: targetSilicon,
            recoveryWordCount: recoveryWordCount,
            recoveryChecksumValid: recoveryChecksumValid,
            freshBiometricUnlocked: freshBiometricUnlocked,
            freshLivenessPassed: freshLivenessPassed
        )
        switch outcome {
        case .rebound(let did, let revokedId, let newId, _):
            statusBanner = "Lost phone \(revokedId) revoked · DID \(did) preserved & bound to \(newId)."
        case .blocked(let rejection):
            statusBanner = "\(rejection.title): \(rejection.plainEnglishReason)"
        }
        return outcome
    }

    @discardableResult
    public mutating func advanceSetupStep(_ step: SovereignSetupStep) -> SetupStepAdvanceOutcome {
        let outcome = setupFsm.attemptComplete(step: step)
        if case .completed(let completed, _) = outcome {
            switch completed {
            case .probeHardware:
                let report = capabilityReport
                setupFsm.lastHardwareReprobeSummary = "\(report.snapshot.profileLabel) · \(report.enforcedLfm3KvPrecision.rawValue) · \(report.recommendedSubstrate.title)"
                statusBanner = "Step 1 complete: probed \(report.snapshot.profileLabel)."
            case .lockModelAndKv:
                let plan = applyOptimalHardwarePlan()
                statusBanner = "Step 2 complete: locked \(plan.enforcedKvPrecision.rawValue) KV (Q8_0/F16 blocked)."
            case .privacyBubbleAndPermissions:
                statusBanner = "Step 3 complete: Sovereign Device-Only 0 B Cloud bubble sealed."
            case .pqKeyGenesisOrRestore:
                statusBanner = "Step 4 complete: 24-word PQ identity \(swpoh.pqDid) verified (offline paper backup)."
            case .humanBehindKeyEnclaveBind:
                swpoh.enclaveBindingActive = true
                swpoh.localBiometricUnlocked = true
                swpoh.livenessGesturePassed = true
                if swpoh.lastProof == nil {
                    _ = SwpohEngine.mintNextProof(state: &swpoh)
                }
                statusBanner = "Step 5 complete: Enclave bound & swpoh1 minted — High-Risk PQ/PoH signing UNLOCKED."
            case .offlineVerificationAndReady:
                statusBanner = "Step 6 complete: Offline verification passed (0 B Cloud · 0 B Biometric · 6/6 Ready)."
            }
        }
        return outcome
    }

    /// Re-runs hardware introspection at any setup stage without losing PQ DID, enclave binding, or counter.
    @discardableResult
    public mutating func reintrospectHardwarePreservingIdentity() -> HardwareCapabilityReport {
        let report = capabilityReport
        setupFsm.hardwareIntrospectionCount += 1
        setupFsm.lastHardwareReprobeSummary = "Re-probed #\(setupFsm.hardwareIntrospectionCount): \(report.snapshot.profileLabel) · \(report.enforcedLfm3KvPrecision.rawValue) · \(report.recommendedSubstrate.title)"
        if setupFsm.completedSteps.contains(.lockModelAndKv) {
            appliedHardwarePlan = HardwareCapabilityEvaluator.buildOptimalPlan(from: report)
        }
        statusBanner = "Re-introspected hardware (\(report.snapshot.profileLabel)) · PQ DID \(swpoh.pqDid) & swpoh1 ctr=\(swpoh.counter) preserved untouched."
        return report
    }

    /// Evaluates whether high-risk PQ/PoH signing is permitted in the current setup state.
    public func evaluateHighRiskPqPohSigningGate() -> HighRiskSigningGateOutcome {
        var missing: [SovereignSetupStep] = []
        if !setupFsm.completedSteps.contains(.pqKeyGenesisOrRestore) {
            missing.append(.pqKeyGenesisOrRestore)
        }
        if !setupFsm.completedSteps.contains(.humanBehindKeyEnclaveBind) {
            missing.append(.humanBehindKeyEnclaveBind)
        }
        guard missing.isEmpty else {
            let names = missing.map(\.title).joined(separator: " & ")
            return .locked(
                reason: "High-risk PQ/PoH signing stays locked until \(names) complete.",
                missingSteps: missing
            )
        }
        guard swpoh.enclaveBindingActive else {
            return .locked(
                reason: "High-risk PQ/PoH signing locked: enclave binding is revoked. Re-bind on new silicon.",
                missingSteps: [.humanBehindKeyEnclaveBind]
            )
        }
        let token = swpoh.lastProof?.tokenString ?? "swpoh1:pending_fresh_mint:c\(swpoh.counter):t\(swpoh.ttlSec)"
        return .permitted(pqDid: swpoh.pqDid, swpohToken: token)
    }

    public mutating func triggerNextStepAction(_ action: SetupNextStepAction) {
        setupFsm.lastNextStepAction = action
        switch action {
        case .buildFirstAppByVoice:
            statusBanner = "Launching Voice App Builder with FunctionGemma-270M + \(capabilityReport.enforcedLfm3KvPrecision.rawValue) KV (0 B Cloud)."
        case .openPqWallet:
            statusBanner = "Opening PQ Wallet for \(swpoh.pqDid) (ML-DSA-65 + ML-KEM-768)."
        case .exportOfflineProofQr:
            selectedTab = .humanBehindKey
            if swpoh.lastProof == nil && swpoh.enclaveBindingActive {
                _ = SwpohEngine.mintNextProof(state: &swpoh)
            }
            statusBanner = "Switched to Offline swpoh1 Proof QR card (public DID + proof digest only · 0 B biometric)."
        }
    }
}

// MARK: - 5. Responsive Bento 2-Column Layout (>= 700pt) / Edge-to-Edge Compact (< 700pt)

/// Responsive multi-column layout using SwiftUI `Layout` (zero `GeometryReader` height collapse):
/// - Wide viewports (`>= 700pt`, non-accessibility text): 2-column Bento masonry with 12pt gutters.
/// - Compact viewports (`375pt`) or AX4 Dynamic Type: full-width edge-to-edge 1-column stack.
public struct HardwareSetupBentoLayout: Layout {
    public let wideThreshold: CGFloat
    public let horizontalPadding: CGFloat
    public let columnSpacing: CGFloat
    public let rowSpacing: CGFloat
    public let forceSingleColumn: Bool

    public init(
        wideThreshold: CGFloat = 700,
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
        guard !subviews.isEmpty else {
            return CGSize(width: totalWidth, height: 0)
        }

        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useTwoColumns {
            let colWidth = floor((innerWidth - columnSpacing) / 2.0)
            var colHeights: [CGFloat] = [0, 0]
            var colCounts: [Int] = [0, 0]
            for subview in subviews {
                let col = colHeights[0] <= colHeights[1] ? 0 : 1
                let size = subview.sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                if colCounts[col] > 0 {
                    colHeights[col] += rowSpacing
                }
                colHeights[col] += size.height.isFinite ? size.height : 0
                colCounts[col] += 1
            }
            return CGSize(width: totalWidth, height: max(colHeights[0], colHeights[1]))
        } else {
            var y: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let size = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                y += size.height.isFinite ? size.height : 0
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

        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useTwoColumns {
            let colWidth = floor((innerWidth - columnSpacing) / 2.0)
            var colHeights: [CGFloat] = [0, 0]
            var colCounts: [Int] = [0, 0]
            for subview in subviews {
                let col = colHeights[0] <= colHeights[1] ? 0 : 1
                let size = subview.sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                if colCounts[col] > 0 {
                    colHeights[col] += rowSpacing
                }
                let x = bounds.minX + horizontalPadding + CGFloat(col) * (colWidth + columnSpacing)
                let y = bounds.minY + colHeights[col]
                subview.place(
                    at: CGPoint(x: x, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: colWidth, height: size.height)
                )
                colHeights[col] += size.height.isFinite ? size.height : 0
                colCounts[col] += 1
            }
        } else {
            var y = bounds.minY
            for (idx, subview) in subviews.enumerated() {
                let size = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                subview.place(
                    at: CGPoint(x: bounds.minX + horizontalPadding, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: innerWidth, height: size.height)
                )
                y += size.height.isFinite ? size.height : 0
            }
        }
    }
}

// MARK: - 6. Native iOS SwiftUI View (Zero NavigationStack / Zero TabView · Apple HIG & AX4/RTL Ready)

/// Native iOS SwiftUI Sovereign Setup, Hardware Introspection ("What Can My Device Run?") &
/// Proof-of-Human Post-Quantum Key (`swpoh1`) Studio.
public struct HardwareSetupAndHumanPqView: View {
    public let scrollable: Bool
    public let ledger: PrivacyLedger?
    public let isNativeLedgerBacked: Bool
    public let airGapHardLock: Bool
    public let onClose: (() -> Void)?
    public let onNextStepAction: ((SetupNextStepAction) -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var circularBadgeDiameter: CGFloat = 24

    @State private var state: HardwareSetupAndHumanPqState

    private static let primaryCobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847) // #1D4ED8 (>= 7.1:1 w/ white)
    private static let verifiedEmeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275) // #065F46 (>= 7.8:1 w/ white)
    private static let criticalCrimsonFill = Color(red: 0.745, green: 0.071, blue: 0.235) // #BE123C (>= 6.3:1 w/ white)
    private static let warningAmberFill = Color(red: 0.573, green: 0.251, blue: 0.055) // #92400E (>= 7.0:1 w/ white)

    public init(
        initialState: HardwareSetupAndHumanPqState = .sampleDeterministicState(),
        scrollable: Bool = true,
        ledger: PrivacyLedger? = nil,
        isNativeLedgerBacked: Bool = false,
        airGapHardLock: Bool = true,
        onClose: (() -> Void)? = nil,
        onNextStepAction: ((SetupNextStepAction) -> Void)? = nil
    ) {
        self._state = State(initialValue: initialState)
        self.scrollable = scrollable
        self.ledger = ledger
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.airGapHardLock = airGapHardLock
        self.onClose = onClose
        self.onNextStepAction = onNextStepAction
    }

    public var resolvedEgressBadge: (label: String, level: HonestStatusBadge.Level) {
        SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            airGapHardLock: airGapHardLock,
            measuredZeroLabel: "MEASURED 0 B CLOUD",
            coreGateUnmeasuredShortLabel: "CORE 0 B · UNMEASURED",
            unmeasuredFallbackLabel: "OS TX UNMEASURED"
        )
    }

    public var body: some View {
        VStack(spacing: 0) {
            studioHeaderBar
            Divider().background(SelfwarePalette.hairline)

            if scrollable {
                ScrollView {
                    studioContentStack
                }
            } else {
                studioContentStack
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("hardware_setup_human_pq_view")
    }

    // MARK: - Header & Compact 3-Tab Switcher

    private var studioHeaderBar: some View {
        let egressBadge = resolvedEgressBadge
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign Hardware & Human Key")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "4-Bit GSQ KV · swpoh1 · ML-DSA-65 · \(egressBadge.label)"))
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(egressBadge.label, level: egressBadge.level)
                        .accessibilityIdentifier("hw_studio_zero_egress_badge")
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
                    .reportHigTouchTarget(id: "hw_studio_close_btn")
                    .accessibilityIdentifier("hw_studio_close_btn")
                    .accessibilityLabel("Close Hardware Setup & Human Key Studio")
                }
            }

            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(egressBadge.label, level: egressBadge.level)
                    .accessibilityIdentifier("hw_studio_zero_egress_badge")
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(HardwareSetupStudioTab.allCases) { tab in
                    let isSelected = (state.selectedTab == tab)
                    Button {
                        withStudioAnimation {
                            state.selectedTab = tab
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: tab.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(tab.title)
                                .font(.caption.weight(isSelected ? .bold : .semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline,
                                    lineWidth: isSelected ? 1.5 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hw_studio_tab_\(tab.rawValue)")
                    .accessibilityIdentifier("hw_studio_tab_\(tab.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var studioContentStack: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let banner = state.statusBanner {
                statusBannerCard(banner, isError: false)
                    .padding(.horizontal, 12)
                    .accessibilityIdentifier("hw_studio_status_banner")
            }

            switch state.selectedTab {
            case .hardwareIntrospection:
                hardwareIntrospectionTabContent
            case .humanBehindKey:
                humanBehindKeyTabContent
            case .sovereignSetupLoop:
                sovereignSetupTabContent
            }
        }
        .padding(.vertical, 12)
    }

    // MARK: - TAB 1: What My Device Can Run (Live Hardware Capability & Introspection Studio)

    private var hardwareIntrospectionTabContent: some View {
        let report = state.capabilityReport
        return HardwareSetupBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            siliconProfileSelectorCard(report: report)
            thermalAndBatteryControlCard(report: report)
            modelTiersCapabilityCard(report: report)
            executionSubstrateCard(report: report)
            optimalPlanAndSuggestionsCard(report: report)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_hardware_introspection")
    }

    private func siliconProfileSelectorCard(report: HardwareCapabilityReport) -> some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("WHAT MY DEVICE CAN RUN")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("DETECTED · \(state.detectedTier.chipLabel.uppercased())", level: .info)
                HonestStatusBadge(
                    report.downshiftActive ? "SAFE DOWNSHIFT ACTIVE" : "NOMINAL HEADROOM",
                    level: report.downshiftActive ? .partial : .verified
                )
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(in: report.summaryHeadline))
                .font(.subheadline.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            keyValueRow("Active Profile", value: report.snapshot.profileLabel)
            keyValueRow("OS & Silicon", value: "\(report.snapshot.osVersionLabel) · \(report.snapshot.gpuLabel)")
            keyValueRow("Available / Total RAM", value: "\(report.snapshot.availRamMb) MB / \(report.snapshot.totalRamMb) MB")
            keyValueRow("Locked LFM3 KV Policy", value: report.enforcedLfm3KvPrecision.rawValue)

            Text("SIMULATE 6 REAL-SILICON TIERS")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(HardwareSiliconTier.allCases) { tier in
                    let isSelected = (state.snapshot.tier == tier)
                    Button {
                        withStudioAnimation {
                            state.selectSiliconTier(tier)
                        }
                    } label: {
                        Text(tier.chipLabel)
                            .font(.caption.weight(isSelected ? .bold : .medium))
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(isSelected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                            .overlay(
                                Capsule()
                                    .strokeBorder(
                                        isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline,
                                        lineWidth: isSelected ? 1.5 : 1
                                    )
                            )
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hw_tier_\(tier.rawValue)")
                    .accessibilityIdentifier("hw_tier_\(tier.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    private func thermalAndBatteryControlCard(report: HardwareCapabilityReport) -> some View {
        let lowBattery = report.snapshot.batteryPct < HardwareCapabilityEvaluator.batteryDownshiftThresholdPct && !report.snapshot.pluggedIn
        return cardContainer(
            borderColor: (report.snapshot.thermalState >= 3 || lowBattery)
                ? SelfwarePalette.statusBlocked.opacity(0.65)
                : SelfwarePalette.hairline
        ) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("LIVE THERMAL & BATTERY GUARD")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    "THERMAL \(report.snapshot.thermalState)/4",
                    level: report.snapshot.thermalState >= 3 ? .blocked : (report.snapshot.thermalState >= 2 ? .partial : .verified)
                )
                HonestStatusBadge(
                    "\(report.snapshot.batteryPct)% \(report.snapshot.pluggedIn ? "AC" : "BAT")",
                    level: lowBattery ? .blocked : .verified
                )
            }

            Text("Test automatic fail-closed downshift: Thermal >= 3 or Battery < 15% unplugged automatically pauses LFM3-1.7B while keeping Voice Router safe.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            Text("THERMAL LEVEL (0 = COOL · 4 = EMERGENCY)")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(0...4, id: \.self) { level in
                    let isSelected = (state.snapshot.thermalState == level)
                    let fillColor: Color = level >= 3 ? Self.criticalCrimsonFill : (level == 2 ? Self.warningAmberFill : Self.verifiedEmeraldFill)
                    Button {
                        withStudioAnimation {
                            state.updateThermalState(level)
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: level >= 3 ? "flame.fill" : "cpu")
                                .font(.caption2.weight(.bold))
                                .accessibilityHidden(true)
                            Text("T\(level)")
                                .font(.caption.monospaced().weight(isSelected ? .bold : .semibold))
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(isSelected ? fillColor : SelfwarePalette.panelAlt)
                        .overlay(
                            Capsule()
                                .strokeBorder(isSelected ? fillColor : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hw_thermal_\(level)")
                    .accessibilityIdentifier("hw_thermal_\(level)")
                    .accessibilityLabel("Thermal level \(level) of 4")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            Text("BATTERY LEVEL (5%–100%) & CHARGER")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach([10, 14, 30, 65, 100], id: \.self) { pct in
                    let isSelected = (state.snapshot.batteryPct == pct)
                    let fillColor = (pct < 15 && !state.snapshot.pluggedIn) ? Self.criticalCrimsonFill : Self.primaryCobaltFill
                    Button {
                        withStudioAnimation {
                            state.updateBattery(pct: pct)
                        }
                    } label: {
                        Text("\(pct)%")
                            .font(.caption.monospaced().weight(isSelected ? .bold : .semibold))
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 48, minHeight: 44)
                            .background(isSelected ? fillColor : SelfwarePalette.panelAlt)
                            .overlay(
                                Capsule()
                                    .strokeBorder(isSelected ? fillColor : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                            )
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hw_battery_\(pct)")
                    .accessibilityIdentifier("hw_battery_\(pct)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }

                Button {
                    withStudioAnimation {
                        state.updateBattery(pct: max(5, state.snapshot.batteryPct - 5))
                    }
                } label: {
                    Text("-5%")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(Capsule().strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hw_battery_minus5")
                .accessibilityIdentifier("hw_battery_minus5")

                Button {
                    withStudioAnimation {
                        state.updateBattery(pct: min(100, state.snapshot.batteryPct + 5))
                    }
                } label: {
                    Text("+5%")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(Capsule().strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hw_battery_plus5")
                .accessibilityIdentifier("hw_battery_plus5")
            }

            Button {
                withStudioAnimation {
                    state.updateBattery(pluggedIn: !state.snapshot.pluggedIn)
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: state.snapshot.pluggedIn ? "bolt.fill" : "battery.100")
                        .accessibilityHidden(true)
                    Text(state.snapshot.pluggedIn ? "Plugged In (AC Power Active)" : "On Battery Power — Tap to Plug In")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.bold))
                .foregroundStyle(state.snapshot.pluggedIn ? Color.white : SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(state.snapshot.pluggedIn ? Self.verifiedEmeraldFill : SelfwarePalette.chromeAccent.opacity(0.12))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "hw_plugged_in_toggle")
            .accessibilityIdentifier("hw_plugged_in_toggle")
        }
    }

    private func modelTiersCapabilityCard(report: HardwareCapabilityReport) -> some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("3-TIER ON-DEVICE AI CAPABILITY")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("4-BIT GSQ KV ONLY · NO Q8/F16", level: .verified)
            }

            ForEach(Array(report.allModelTiers.enumerated()), id: \.element.id) { idx, tier in
                HStack(alignment: .top, spacing: 10) {
                    Text("\(idx + 1)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tierStatusInk(tier.status))
                        .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                        .background(tierStatusFill(tier.status).opacity(0.16))
                        .clipShape(Circle())

                    VStack(alignment: .leading, spacing: 4) {
                        V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                            Text(tier.tierTitle)
                                .font(.caption.weight(.bold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                            HonestStatusBadge(tier.statusBadgeLabel, level: tier.status.badgeLevel)
                        }
                        Text(SelfwareBiDi.isolateLtr(tier.modelName))
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: tier.plainEnglishExplanation))
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                        if tier.estimatedTokPerSecTenths > 0 {
                            Text(SelfwareBiDi.isolateLtr("Estimated Throughput: \(tier.formattedTokPerSec)"))
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                        }
                        if let kv = tier.lockedKvPrecision {
                            Text(SelfwareBiDi.isolateLtr("Enforced KV: \(kv.compressionLabel)"))
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textMuted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        if let fallback = tier.fallbackEngineLabel {
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: "Standby / Fallback: \(fallback)"))
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(
                            tier.status == .paused ? SelfwarePalette.statusBlocked.opacity(0.65) : SelfwarePalette.hairline,
                            lineWidth: tier.status == .paused ? 1.5 : 1
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("hw_model_\(tier.id)")
            }
        }
    }

    private func executionSubstrateCard(report: HardwareCapabilityReport) -> some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("EXECUTION & CONTAINER SUBSTRATE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("OS-HONEST · NO FAKE DOCKERD", level: .info)
            }

            ForEach(report.substrates) { sub in
                VStack(alignment: .leading, spacing: 4) {
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: sub.kind.title))
                            .font(.caption.weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                        HonestStatusBadge(sub.badgeLabel, level: sub.badgeLevel)
                    }
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: sub.honestExplanation))
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(
                            sub.recommended ? SelfwarePalette.statusVerified.opacity(0.75) : SelfwarePalette.hairline,
                            lineWidth: sub.recommended ? 1.5 : 1
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("hw_substrate_\(sub.kind.rawValue)")
            }
        }
    }

    private func optimalPlanAndSuggestionsCard(report: HardwareCapabilityReport) -> some View {
        cardContainer(borderColor: SelfwarePalette.chromeAccent.opacity(0.55)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("OPTIMAL HARDWARE PLAN")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                if let plan = state.appliedHardwarePlan {
                    HonestStatusBadge("APPLIED · \(plan.enforcedKvPrecision.rawValue)", level: .verified)
                        .accessibilityIdentifier("hw_plan_applied_badge")
                } else {
                    HonestStatusBadge("READY TO APPLY", level: .info)
                }
            }

            ForEach(Array(report.plainLanguageSuggestions.enumerated()), id: \.offset) { _, tip in
                HStack(alignment: .top, spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .accessibilityHidden(true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: tip))
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            if let plan = state.appliedHardwarePlan {
                keyValueRow("Plan SHA-256", value: String(plan.planDigestHex.prefix(16)) + "…")
                keyValueRow("Selected Substrate", value: plan.selectedSubstrate.title)
            }

            Button {
                withStudioAnimation {
                    _ = state.applyOptimalHardwarePlan()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "memorychip")
                        .accessibilityHidden(true)
                    Text("Apply Optimal Hardware Plan")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Self.primaryCobaltFill)
                .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "hw_apply_optimal_plan_btn")
            .accessibilityIdentifier("hw_apply_optimal_plan_btn")
        }
    }

    // MARK: - TAB 2: Human-Behind-Key (`swpoh1`) Post-Quantum Proof-of-Human

    private var humanBehindKeyTabContent: some View {
        HardwareSetupBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            swpohIdentityAndMintCard
            swpohOfflineQrCard
            swpohAttackSimulatorCard
            swpohLostPhoneRecoveryCard
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_human_behind_key")
    }

    private var swpohIdentityAndMintCard: some View {
        cardContainer(
            borderColor: state.swpoh.enclaveBindingActive
                ? SelfwarePalette.statusVerified.opacity(0.60)
                : SelfwarePalette.statusBlocked
        ) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                let egressBadge = resolvedEgressBadge
                let bioBlocked = state.swpoh.biometricBytesInPayload > 0 || egressBadge.level == .blocked
                Text("HUMAN-BEHIND-KEY (swpoh1)")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    bioBlocked
                        ? "BIO EGRESS BLOCKED"
                        : (egressBadge.level == .verified ? "MEASURED 0 B BIO EGRESS" : "BIO LOCAL · OS UNMEASURED"),
                    level: bioBlocked ? .blocked : egressBadge.level
                )
                HonestStatusBadge(
                    state.swpoh.enclaveBindingActive ? "ENCLAVE BOUND" : "ENCLAVE REVOKED",
                    level: state.swpoh.enclaveBindingActive ? .verified : .blocked
                )
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(in: "Prove a live human controls your ML-DSA-65 Post-Quantum key — using your phone's Secure Enclave / StrongBox local biometrics with 0 B biometric data ever leaving silicon."))
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            HonestStatusBadge(SwpohAttestationState.honestBackingLabel, level: .info)
                .accessibilityIdentifier("swpoh_honest_backing_badge")

            keyValueRow("PQ Sovereign DID", value: state.swpoh.pqDid)
            keyValueRow("Hardware Enclave", value: state.swpoh.enclaveDeviceId)
            keyValueRow("Monotonic Counter", value: "ctr=\(state.swpoh.counter) · anti-replay")
            keyValueRow("Challenge TTL", value: "\(state.swpoh.ttlSec)s (strict <= 120s)")
            keyValueRow("Biometric Bytes Exported", value: "\(state.swpoh.biometricBytesInPayload) B")

            if let rejection = state.swpoh.lastRejection {
                statusBannerCard("\(rejection.title) — \(rejection.plainEnglishReason)", isError: true)
                    .accessibilityIdentifier("swpoh_rejection_banner")
            }

            Button {
                withStudioAnimation {
                    _ = state.verifyHumanAndMintProof()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "person.badge.shield.checkmark.fill")
                        .accessibilityHidden(true)
                    Text("Verify Human Presence & Mint \(SelfwareBiDi.isolateLtr("swpoh1")) Proof")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(state.swpoh.enclaveBindingActive ? Self.verifiedEmeraldFill : Self.criticalCrimsonFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "swpoh_mint_proof_btn")
            .accessibilityIdentifier("swpoh_mint_proof_btn")
        }
    }

    private var swpohOfflineQrCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                let egressBadge = resolvedEgressBadge
                let bioBlocked = state.swpoh.biometricBytesInPayload > 0 || egressBadge.level == .blocked
                Text("OFFLINE swpoh1 PROOF QR")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    bioBlocked
                        ? "QR PAYLOAD BLOCKED"
                        : (egressBadge.level == .verified ? "DID + DIGEST · MEASURED 0 B" : "DID + DIGEST · OS UNMEASURED"),
                    level: bioBlocked ? .blocked : egressBadge.level
                )
            }

            if let proof = state.swpoh.lastProof {
                HStack {
                    Spacer(minLength: 0)
                    LocalQrCodeImageView(
                        payload: proof.qrPayload,
                        size: 148,
                        accessibilityText: "Offline swpoh1 proof QR for \(proof.pqDid) counter \(proof.counter)"
                    )
                    .accessibilityIdentifier("swpoh_offline_qr")
                    Spacer(minLength: 0)
                }

                keyValueRow("Proof Token", value: proof.tokenString)
                keyValueRow("SHA-256 Digest", value: proof.shortDigestHex + "…")
                keyValueRow("Biometric / Seed Bytes", value: "0 B / 0 B")

                Button {
                    LocalExpiringClipboard.copyPublic(proof.tokenString)
                    state.statusBanner = "Copied public swpoh1 token (0 B biometric · 0 B seed)."
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "doc.on.doc")
                            .accessibilityHidden(true)
                        Text("Copy Public swpoh1 Token")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.chromeAccent.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "swpoh_copy_token_btn")
                .accessibilityIdentifier("swpoh_copy_token_btn")
            } else {
                Text("No active swpoh1 proof minted. Complete local human biometric verification above to generate a public offline QR proof.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var swpohAttackSimulatorCard: some View {
        cardContainer(borderColor: SelfwarePalette.statusBlocked.opacity(0.55)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("ATTACK & FAILURE MODE SIMULATOR")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("5 FAIL-CLOSED GATES", level: .blocked)
            }

            Text("Tap any of the 5 adversarial scenarios below to verify that Proof-of-Human minting ALWAYS fails closed.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            VStack(alignment: .leading, spacing: 8) {
                ForEach(SwpohAttackSimulation.allCases) { attack in
                    Button {
                        withStudioAnimation {
                            _ = state.runAttackSimulation(attack)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "xmark.octagon.fill")
                                .font(.caption.weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .accessibilityHidden(true)
                            Text(attack.buttonTitle)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 4)
                            Text("BLOCK")
                                .font(.caption2.monospaced().weight(.heavy))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(SelfwarePalette.statusBlocked.opacity(0.08))
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.45), lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "swpoh_attack_\(attack.rawValue)")
                    .accessibilityIdentifier("swpoh_attack_\(attack.rawValue)")
                }
            }
        }
    }

    private var swpohLostPhoneRecoveryCard: some View {
        cardContainer(borderColor: SelfwarePalette.statusPartial.opacity(0.65)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("LOST PHONE · REVOKE & RE-BIND")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("DID PRESERVED · OLD SILICON REVOKED", level: .partial)
            }

            Text("Lost your device? Permanently revoke the old Secure Enclave / StrongBox and re-bind your exact PQ DID onto new silicon using your 24-word paper backup + fresh human biometric.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            keyValueRow("Revoked Enclaves", value: state.swpoh.revokedEnclaveIds.isEmpty ? "None" : state.swpoh.revokedEnclaveIds.joined(separator: ", "))

            if let recBanner = state.swpoh.lastRecoveryBanner {
                statusBannerCard(recBanner, isError: false)
                    .accessibilityIdentifier("swpoh_recovery_banner")
            }

            Button {
                withStudioAnimation {
                    _ = state.executeLostPhoneRevokeAndRebind()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "arrow.counterclockwise")
                        .accessibilityHidden(true)
                    Text("Lost Phone? Revoke Old Device & Re-Bind on New Silicon (24-Word PQ Recovery)")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Self.warningAmberFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "swpoh_lost_phone_rebind_btn")
            .accessibilityIdentifier("swpoh_lost_phone_rebind_btn")
        }
        .screenCaptureShield(isProtected: state.showLostPhoneRecoveryPanel) {
            state.showLostPhoneRecoveryPanel = false
            state.statusBanner = "Screen capture detected — recovery session masked."
        }
    }

    // MARK: - TAB 3: 6-Step Sovereign Setup Loop (Guided First-Run Onboarding)

    private var sovereignSetupTabContent: some View {
        let signingGate = state.evaluateHighRiskPqPohSigningGate()
        return HardwareSetupBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            setupProgressHeaderCard(signingGate: signingGate)
            setupSixStepStepperCard
            setupNextStepPillsCard
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_sovereign_setup_loop")
    }

    private func setupProgressHeaderCard(signingGate: HighRiskSigningGateOutcome) -> some View {
        let unlocked = state.isHighRiskSigningUnlocked
        return cardContainer(
            borderColor: unlocked ? SelfwarePalette.statusVerified.opacity(0.65) : SelfwarePalette.statusPartial.opacity(0.65)
        ) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("6-STEP SOVEREIGN SETUP LOOP")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    "\(state.setupFsm.completedCount)/6 COMPLETE",
                    level: state.setupFsm.isAllComplete ? .verified : .partial
                )
                .accessibilityIdentifier("setup_progress_badge")
                HonestStatusBadge(
                    unlocked ? "PQ/PoH SIGNING UNLOCKED" : "PQ/PoH SIGNING LOCKED",
                    level: unlocked ? .verified : .blocked
                )
                .accessibilityIdentifier("setup_signing_lock_badge")
            }

            switch signingGate {
            case .permitted(let did, _):
                Text(SelfwareBiDi.isolateTechnicalTokens(in: "Steps 4 & 5 verified — High-risk ML-DSA-65 + swpoh1 signing is unlocked for \(did)."))
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                    .fixedSize(horizontal: false, vertical: true)
            case .locked(let reason, _):
                Text(SelfwareBiDi.isolateTechnicalTokens(in: reason))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let reprobe = state.setupFsm.lastHardwareReprobeSummary {
                keyValueRow("Last Hardware Probe", value: reprobe)
            }
            keyValueRow("Preserved PQ DID", value: state.swpoh.pqDid)

            Button {
                withStudioAnimation {
                    _ = state.reintrospectHardwarePreservingIdentity()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "arrow.triangle.2.circlepath")
                        .accessibilityHidden(true)
                    Text("Re-Introspect Hardware (Preserves PQ Identity)")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(SelfwarePalette.chromeAccent.opacity(0.12))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "setup_reintrospect_hw_btn")
            .accessibilityIdentifier("setup_reintrospect_hw_btn")
        }
    }

    private var setupSixStepStepperCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("MONOTONIC GUIDED ONBOARDING")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("STRICT ORDER · ZERO SKIP", level: .info)
            }

            if let err = state.setupFsm.lastError {
                statusBannerCard(err, isError: true)
                    .accessibilityIdentifier("setup_fsm_error_banner")
            }

            ForEach(SovereignSetupStep.allCases) { step in
                let isDone = state.setupFsm.completedSteps.contains(step)
                let isNext = (state.setupFsm.nextPendingStep == step)
                let badgeFill = isDone ? SelfwarePalette.statusVerified : (isNext ? SelfwarePalette.chromeAccent : SelfwarePalette.textMuted)
                let badgeInk = isDone ? SelfwarePalette.statusVerifiedInk : (isNext ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textMuted)

                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .top, spacing: 10) {
                        Text("\(step.rawValue)")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(badgeInk)
                            .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                            .background(badgeFill.opacity(0.16))
                            .clipShape(Circle())

                        VStack(alignment: .leading, spacing: 3) {
                            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: step.title))
                                    .font(.caption.weight(.bold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                    .fixedSize(horizontal: false, vertical: true)
                                HonestStatusBadge(
                                    isDone ? "DONE" : (isNext ? "NEXT" : "LOCKED"),
                                    level: isDone ? .verified : (isNext ? .info : .partial)
                                )
                            }
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: step.plainDescription))
                                .font(.caption)
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }

                    if !isDone {
                        Button {
                            withStudioAnimation {
                                _ = state.advanceSetupStep(step)
                            }
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: isNext ? "checkmark.circle.fill" : "lock.fill")
                                    .accessibilityHidden(true)
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: step.actionButtonLabel))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .font(.caption.weight(.bold))
                            .foregroundStyle(Color.white)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(isNext ? Self.primaryCobaltFill : SelfwarePalette.textMuted.opacity(0.65))
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "setup_step_btn_\(step.rawValue)")
                        .accessibilityIdentifier("setup_step_btn_\(step.rawValue)")
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(
                            isDone ? SelfwarePalette.statusVerified.opacity(0.55) : (isNext ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline),
                            lineWidth: isNext ? 1.5 : 1
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("setup_step_row_\(step.rawValue)")
            }
        }
    }

    private var setupNextStepPillsCard: some View {
        cardContainer(borderColor: state.setupFsm.isAllComplete ? SelfwarePalette.statusVerified : SelfwarePalette.hairline) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("1-CLICK NEXT STEPS")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    state.setupFsm.isAllComplete ? "SOVEREIGN READY" : "FINISH STEPS 1–6 TO UNLOCK",
                    level: state.setupFsm.isAllComplete ? .verified : .partial
                )
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(SetupNextStepAction.allCases) { action in
                    Button {
                        withStudioAnimation {
                            state.triggerNextStepAction(action)
                            onNextStepAction?(action)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: action.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(action.title)
                                .font(.caption.weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(state.setupFsm.isAllComplete ? Self.verifiedEmeraldFill : Self.primaryCobaltFill)
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "setup_next_\(action.rawValue)")
                    .accessibilityIdentifier("setup_next_\(action.rawValue)")
                }
            }
        }
    }

    // MARK: - Shared UI Helpers

    private func tierStatusFill(_ status: ModelTierRunStatus) -> Color {
        switch status {
        case .active: return SelfwarePalette.statusVerified
        case .throttled: return SelfwarePalette.statusPartial
        case .paused: return SelfwarePalette.statusBlocked
        case .fallbackOcr: return SelfwarePalette.statusInfo
        }
    }

    private func tierStatusInk(_ status: ModelTierRunStatus) -> Color {
        switch status {
        case .active: return SelfwarePalette.statusVerifiedInk
        case .throttled: return SelfwarePalette.statusPartialInk
        case .paused: return SelfwarePalette.statusBlockedInk
        case .fallbackOcr: return SelfwarePalette.chromeAccentInk
        }
    }

    private func cardContainer<Content: View>(
        borderColor: Color = SelfwarePalette.hairline,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            content()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(borderColor, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func keyValueRow(_ label: String, value: String) -> some View {
        let isoLabel = SelfwareBiDi.isolateTechnicalTokens(in: label)
        let isoValue = SelfwareBiDi.isolateLtr(value)
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(isoLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(isoValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(isoLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Text(isoValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func statusBannerCard(_ text: String, isError: Bool) -> some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption.monospaced())
            .foregroundStyle(isError ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
            .fixedSize(horizontal: false, vertical: true)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.10))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(
                        (isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.45),
                        lineWidth: 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func withStudioAnimation(_ updates: () -> Void) {
        if reduceMotion {
            updates()
        } else {
            withAnimation(.easeInOut(duration: 0.18)) {
                updates()
            }
        }
    }
}
