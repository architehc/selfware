import Darwin
import Foundation
import SwiftUI

// MARK: - 1. Real `sysctlbyname("hw.machine")` Hardware Identity (Zero Fake "Pro" Labels)

/// Honest Apple hardware identity derived directly from kernel `sysctlbyname("hw.machine")`.
///
/// Guarantees:
/// - Physical `iPhone10,3` / `iPhone10,6` resolves to `"iPhone X"` (NEVER `"iPhone Pro"`).
/// - Physical `iPhone14,5` resolves to `"iPhone 13"` (NEVER `"iPhone Pro"`).
/// - Physical `iPad12,1` / `iPad12,2` resolves to `"iPad (9th gen)"` (NEVER `"iPad Pro"`).
/// - Unknown or future `hw.machine` identifiers fall back honestly to the raw `hw.machine` string
///   with conservative capability gating (never fabricating `"Pro"` or Dynamic Island hardware).
public struct DeviceHardwareIdentity: Equatable, Hashable, Sendable {
    /// Raw kernel `hw.machine` string (e.g., `"iPhone10,3"`, `"iPhone14,5"`, `"iPad12,1"`, `"arm64"`).
    public let rawMachineIdentifier: String
    /// Honest user-facing hardware model name (falls back to raw `hw.machine` when unrecognized).
    public let marketingName: String
    /// Mapped honest capability tier for strict capability gating (zero fake green).
    public let hardwareTier: IosDeviceHardwareTier
    /// True when executing on iOS Simulator or macOS host rather than physical iOS silicon.
    public let isSimulatorOrHost: Bool
    /// True only on physical iPhones verified to ship with Dynamic Island hardware.
    public let hasDynamicIsland: Bool
    /// True on physical iPads supporting Apple Pencil.
    public let supportsApplePencil: Bool
    /// True on physical iPhones equipped with a Taptic Engine / CoreHaptics actuator.
    public let supportsCoreHaptics: Bool
    /// True on physical iOS devices equipped with a hardware barometric altimeter.
    public let supportsBarometer: Bool

    /// Non-breaking space (`U+00A0`) zero-byte token preventing line-wrapping between `"0"` and `"B"`.
    public static let nonBreakingZeroBytes: String = "0\u{00A0}B"

    public init(
        rawMachineIdentifier: String,
        marketingName: String,
        hardwareTier: IosDeviceHardwareTier,
        isSimulatorOrHost: Bool,
        hasDynamicIsland: Bool,
        supportsApplePencil: Bool,
        supportsCoreHaptics: Bool,
        supportsBarometer: Bool
    ) {
        self.rawMachineIdentifier = rawMachineIdentifier
        self.marketingName = marketingName
        self.hardwareTier = hardwareTier
        self.isSimulatorOrHost = isSimulatorOrHost
        self.hasDynamicIsland = hasDynamicIsland
        self.supportsApplePencil = supportsApplePencil
        self.supportsCoreHaptics = supportsCoreHaptics
        self.supportsBarometer = supportsBarometer
    }

    /// Replaces ASCII `"0 B"` with `"0\u{00A0}B"` so zero-egress badges and captions never split across lines.
    public static func withNonBreakingZeroBytes(_ text: String) -> String {
        text.replacingOccurrences(of: "0 B", with: nonBreakingZeroBytes)
    }

    /// Reads the real kernel `hw.machine` string via `sysctlbyname("hw.machine")`.
    public static func readSysctlMachine() -> String {
        var size: size_t = 0
        guard sysctlbyname("hw.machine", nil, &size, nil, 0) == 0, size > 0 else {
            return ""
        }
        var buffer = [CChar](repeating: 0, count: size)
        guard sysctlbyname("hw.machine", &buffer, &size, nil, 0) == 0 else {
            return ""
        }
        return String(cString: buffer).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Live honest hardware identity of the current execution host.
    public static var current: DeviceHardwareIdentity {
        #if targetEnvironment(simulator)
        let simModel = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"]
        return resolve(
            hwMachine: readSysctlMachine(),
            isSimulatorHost: true,
            simulatorModelIdentifier: simModel
        )
        #elseif os(macOS)
        return resolve(
            hwMachine: readSysctlMachine(),
            isSimulatorHost: true,
            simulatorModelIdentifier: nil
        )
        #else
        return resolve(
            hwMachine: readSysctlMachine(),
            isSimulatorHost: false,
            simulatorModelIdentifier: nil
        )
        #endif
    }

    /// Synthetic identity corresponding to an explicit `IosDeviceHardwareTier` (used in deterministic tests & previews).
    public static func synthetic(for tier: IosDeviceHardwareTier) -> DeviceHardwareIdentity {
        switch tier {
        case .iphonePro:
            return resolve(hwMachine: "iPhone17,1", isSimulatorHost: false)
        case .iphoneSeBudget:
            return resolve(hwMachine: "iPhone14,6", isSimulatorHost: false)
        case .ipad9thGen:
            return resolve(hwMachine: "iPad12,1", isSimulatorHost: false)
        case .ipadProPencil:
            return resolve(hwMachine: "iPad16,5", isSimulatorHost: false)
        case .simulator:
            return resolve(hwMachine: "arm64", isSimulatorHost: true)
        }
    }

    private struct KnownModelSpec: Sendable {
        let marketingName: String
        let tier: IosDeviceHardwareTier
        let hasDynamicIsland: Bool
        let supportsApplePencil: Bool
        let supportsCoreHaptics: Bool
        let supportsBarometer: Bool
    }

    /// Verified Apple `hw.machine` model registry (physical iPhone & iPad hardware).
    private static let knownModels: [String: KnownModelSpec] = [
        // iPhone 8 / X / XS / XR / 11 / 12 / 13 / 14 / SE (no Dynamic Island)
        "iPhone10,1": KnownModelSpec(marketingName: "iPhone 8", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone10,4": KnownModelSpec(marketingName: "iPhone 8", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone10,2": KnownModelSpec(marketingName: "iPhone 8 Plus", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone10,5": KnownModelSpec(marketingName: "iPhone 8 Plus", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone10,3": KnownModelSpec(marketingName: "iPhone X", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone10,6": KnownModelSpec(marketingName: "iPhone X", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone11,2": KnownModelSpec(marketingName: "iPhone XS", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone11,4": KnownModelSpec(marketingName: "iPhone XS Max", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone11,6": KnownModelSpec(marketingName: "iPhone XS Max", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone11,8": KnownModelSpec(marketingName: "iPhone XR", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone12,1": KnownModelSpec(marketingName: "iPhone 11", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone12,3": KnownModelSpec(marketingName: "iPhone 11 Pro", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone12,5": KnownModelSpec(marketingName: "iPhone 11 Pro Max", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone12,8": KnownModelSpec(marketingName: "iPhone SE (2nd gen)", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone13,1": KnownModelSpec(marketingName: "iPhone 12 mini", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone13,2": KnownModelSpec(marketingName: "iPhone 12", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone13,3": KnownModelSpec(marketingName: "iPhone 12 Pro", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone13,4": KnownModelSpec(marketingName: "iPhone 12 Pro Max", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,2": KnownModelSpec(marketingName: "iPhone 13 Pro", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,3": KnownModelSpec(marketingName: "iPhone 13 Pro Max", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,4": KnownModelSpec(marketingName: "iPhone 13 mini", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,5": KnownModelSpec(marketingName: "iPhone 13", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,6": KnownModelSpec(marketingName: "iPhone SE (3rd gen)", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,7": KnownModelSpec(marketingName: "iPhone 14", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone14,8": KnownModelSpec(marketingName: "iPhone 14 Plus", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone17,5": KnownModelSpec(marketingName: "iPhone 16e", tier: .iphoneSeBudget, hasDynamicIsland: false, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),

        // Dynamic Island iPhones
        "iPhone15,2": KnownModelSpec(marketingName: "iPhone 14 Pro", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone15,3": KnownModelSpec(marketingName: "iPhone 14 Pro Max", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone15,4": KnownModelSpec(marketingName: "iPhone 15", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone15,5": KnownModelSpec(marketingName: "iPhone 15 Plus", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone16,1": KnownModelSpec(marketingName: "iPhone 15 Pro", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone16,2": KnownModelSpec(marketingName: "iPhone 15 Pro Max", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone17,1": KnownModelSpec(marketingName: "iPhone Pro", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone17,2": KnownModelSpec(marketingName: "iPhone Pro Max", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone17,3": KnownModelSpec(marketingName: "iPhone 16", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone17,4": KnownModelSpec(marketingName: "iPhone 16 Plus", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone18,1": KnownModelSpec(marketingName: "iPhone Pro", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone18,2": KnownModelSpec(marketingName: "iPhone Pro Max", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone18,3": KnownModelSpec(marketingName: "iPhone 17", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),
        "iPhone18,4": KnownModelSpec(marketingName: "iPhone 17 Air", tier: .iphonePro, hasDynamicIsland: true, supportsApplePencil: false, supportsCoreHaptics: true, supportsBarometer: true),

        // Budget / Standard iPads (Apple Pencil ready, conservative barometer/haptics)
        "iPad7,11": KnownModelSpec(marketingName: "iPad (7th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad7,12": KnownModelSpec(marketingName: "iPad (7th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad11,6": KnownModelSpec(marketingName: "iPad (8th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad11,7": KnownModelSpec(marketingName: "iPad (8th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad12,1": KnownModelSpec(marketingName: "iPad (9th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad12,2": KnownModelSpec(marketingName: "iPad (9th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad13,18": KnownModelSpec(marketingName: "iPad (10th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad13,19": KnownModelSpec(marketingName: "iPad (10th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad15,7": KnownModelSpec(marketingName: "iPad (11th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),
        "iPad15,8": KnownModelSpec(marketingName: "iPad (11th gen)", tier: .ipad9thGen, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: false),

        // iPad Air / Mini / Pro
        "iPad13,1": KnownModelSpec(marketingName: "iPad Air (4th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,2": KnownModelSpec(marketingName: "iPad Air (4th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,16": KnownModelSpec(marketingName: "iPad Air (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,17": KnownModelSpec(marketingName: "iPad Air (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,1": KnownModelSpec(marketingName: "iPad mini (6th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,2": KnownModelSpec(marketingName: "iPad mini (6th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,8": KnownModelSpec(marketingName: "iPad Air 11", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,9": KnownModelSpec(marketingName: "iPad Air 11", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,10": KnownModelSpec(marketingName: "iPad Air 13", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,11": KnownModelSpec(marketingName: "iPad Air 13", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad15,3": KnownModelSpec(marketingName: "iPad Air 11 (M3)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad15,4": KnownModelSpec(marketingName: "iPad Air 11 (M3)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad15,5": KnownModelSpec(marketingName: "iPad Air 13 (M3)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad15,6": KnownModelSpec(marketingName: "iPad Air 13 (M3)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,1": KnownModelSpec(marketingName: "iPad mini (7th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,2": KnownModelSpec(marketingName: "iPad mini (7th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad19,1": KnownModelSpec(marketingName: "iPad mini (2026)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad19,2": KnownModelSpec(marketingName: "iPad mini (2026)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,4": KnownModelSpec(marketingName: "iPad Pro 11 (3rd gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,5": KnownModelSpec(marketingName: "iPad Pro 11 (3rd gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,6": KnownModelSpec(marketingName: "iPad Pro 11 (3rd gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,7": KnownModelSpec(marketingName: "iPad Pro 11 (3rd gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,8": KnownModelSpec(marketingName: "iPad Pro 12.9 (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,9": KnownModelSpec(marketingName: "iPad Pro 12.9 (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,10": KnownModelSpec(marketingName: "iPad Pro 12.9 (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad13,11": KnownModelSpec(marketingName: "iPad Pro 12.9 (5th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,3": KnownModelSpec(marketingName: "iPad Pro 11 (4th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,4": KnownModelSpec(marketingName: "iPad Pro 11 (4th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,5": KnownModelSpec(marketingName: "iPad Pro 12.9 (6th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad14,6": KnownModelSpec(marketingName: "iPad Pro 12.9 (6th gen)", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,3": KnownModelSpec(marketingName: "iPad Pro 11", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,4": KnownModelSpec(marketingName: "iPad Pro 11", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,5": KnownModelSpec(marketingName: "iPad Pro 13", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
        "iPad16,6": KnownModelSpec(marketingName: "iPad Pro 13", tier: .ipadProPencil, hasDynamicIsland: false, supportsApplePencil: true, supportsCoreHaptics: false, supportsBarometer: true),
    ]

    /// Pure deterministic resolver mapping any `hw.machine` string to an honest `DeviceHardwareIdentity`.
    /// Never guesses `"Pro"` for unrecognized identifiers.
    public static func resolve(
        hwMachine: String,
        isSimulatorHost: Bool = false,
        simulatorModelIdentifier: String? = nil
    ) -> DeviceHardwareIdentity {
        let trimmed = hwMachine.trimmingCharacters(in: .whitespacesAndNewlines)
        let isSimArch = isSimulatorHost
            || trimmed == "x86_64"
            || trimmed == "i386"
            || trimmed == "arm64"
            || trimmed.hasPrefix("Mac")
            || trimmed.hasPrefix("VirtualMac")

        if isSimArch {
            let simRaw = simulatorModelIdentifier?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let simName: String = {
                if !simRaw.isEmpty {
                    let mapped = knownModels[simRaw]?.marketingName ?? simRaw
                    return "iOS Simulator (\(mapped))"
                }
                return "iOS Simulator"
            }()
            return DeviceHardwareIdentity(
                rawMachineIdentifier: trimmed.isEmpty ? "simulator" : trimmed,
                marketingName: simName,
                hardwareTier: .simulator,
                isSimulatorOrHost: true,
                hasDynamicIsland: false,
                supportsApplePencil: false,
                supportsCoreHaptics: false,
                supportsBarometer: false
            )
        }

        if let spec = knownModels[trimmed] {
            return DeviceHardwareIdentity(
                rawMachineIdentifier: trimmed,
                marketingName: spec.marketingName,
                hardwareTier: spec.tier,
                isSimulatorOrHost: false,
                hasDynamicIsland: spec.hasDynamicIsland,
                supportsApplePencil: spec.supportsApplePencil,
                supportsCoreHaptics: spec.supportsCoreHaptics,
                supportsBarometer: spec.supportsBarometer
            )
        }

        // Honest unknown-model fallback: return the raw `hw.machine` string and conservative capabilities.
        // NEVER guess "Pro" or fabricate Dynamic Island / Barometer hardware.
        if trimmed.isEmpty {
            return DeviceHardwareIdentity(
                rawMachineIdentifier: "unknown",
                marketingName: "Apple Device",
                hardwareTier: .simulator,
                isSimulatorOrHost: true,
                hasDynamicIsland: false,
                supportsApplePencil: false,
                supportsCoreHaptics: false,
                supportsBarometer: false
            )
        }

        if trimmed.hasPrefix("iPhone") {
            return DeviceHardwareIdentity(
                rawMachineIdentifier: trimmed,
                marketingName: trimmed,
                hardwareTier: .iphoneSeBudget,
                isSimulatorOrHost: false,
                hasDynamicIsland: false,
                supportsApplePencil: false,
                supportsCoreHaptics: true,
                supportsBarometer: true
            )
        }

        if trimmed.hasPrefix("iPad") {
            return DeviceHardwareIdentity(
                rawMachineIdentifier: trimmed,
                marketingName: trimmed,
                hardwareTier: .ipad9thGen,
                isSimulatorOrHost: false,
                hasDynamicIsland: false,
                supportsApplePencil: true,
                supportsCoreHaptics: false,
                supportsBarometer: false
            )
        }

        return DeviceHardwareIdentity(
            rawMachineIdentifier: trimmed,
            marketingName: trimmed,
            hardwareTier: .simulator,
            isSimulatorOrHost: false,
            hasDynamicIsland: false,
            supportsApplePencil: false,
            supportsCoreHaptics: false,
            supportsBarometer: false
        )
    }
}

// MARK: - 2. Top Status-Bar Scroll Scrim (Zero Transparent Clock/Battery Collision)

/// Top gradient scrim extending cleanly across the iOS status bar safe area so scrolled cards
/// dissolve smoothly beneath the clock, notch/Dynamic Island, and battery indicators.
/// Purely decorative (`allowsHitTesting(false)`), zero layout impact on `ImageRenderer` or HIG touch audits.
public struct TopStatusBarScrollScrim: View {
    public let backgroundColor: Color
    public let fadeHeight: CGFloat

    public init(backgroundColor: Color, fadeHeight: CGFloat = 18) {
        self.backgroundColor = backgroundColor
        self.fadeHeight = max(8, fadeHeight)
    }

    public var body: some View {
        GeometryReader { proxy in
            let topInset = max(0, proxy.safeAreaInsets.top)
            VStack(spacing: 0) {
                if topInset > 0 {
                    backgroundColor
                        .opacity(0.98)
                        .frame(height: topInset)
                }
                LinearGradient(
                    stops: [
                        .init(color: backgroundColor.opacity(0.98), location: 0.0),
                        .init(color: backgroundColor.opacity(0.84), location: 0.50),
                        .init(color: backgroundColor.opacity(0.0), location: 1.0),
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                )
                .frame(height: fadeHeight)
            }
            .frame(maxWidth: .infinity, alignment: .top)
            .offset(y: -topInset)
        }
        .frame(maxWidth: .infinity)
        .frame(height: fadeHeight)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
