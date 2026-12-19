import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 1. SingularityRank (Lv.1..Lv.7) & SovereigntyMilestones Pure Derivation

/// Seven progressive Self-Singularity sovereignty & builder-agency ranks.
///
/// **Honest Status Invariant (AGENTS.md Rule 3):**
/// Ranks 5–7 (`fullSiliconNavigator`, `hardwareSkillAlchemist`, `definingSelfSingularity`) and
/// a green 100% Privacy Shield MUST NEVER be derived or displayed when `unconsentedEgressBytes > 0`
/// or `unboxedQuarantinedModel == true` (breach cap: `privacyScore <= 40`, `rank <= .sovereignKeyholder`).
///
/// **Zero Streak-Decay Invariant:**
/// Idle days (`idleDaysSinceLastSession`) NEVER reduce `privacyScore`, `capabilityScore`, or `SingularityRank`.
public enum SingularityRank: Int, CaseIterable, Codable, Identifiable, Comparable, Hashable, Sendable {
    case awakenedGuest = 1
    case bubbleKeeper = 2
    case sovereignKeyholder = 3
    case interfaceSculptor = 4
    case fullSiliconNavigator = 5
    case hardwareSkillAlchemist = 6
    case definingSelfSingularity = 7

    public var id: Int { rawValue }
    public var level: Int { rawValue }

    public static func < (lhs: SingularityRank, rhs: SingularityRank) -> Bool {
        lhs.rawValue < rhs.rawValue
    }

    public var wireId: String {
        switch self {
        case .awakenedGuest: return "awakened_guest"
        case .bubbleKeeper: return "bubble_keeper"
        case .sovereignKeyholder: return "sovereign_keyholder"
        case .interfaceSculptor: return "interface_sculptor"
        case .fullSiliconNavigator: return "full_silicon_navigator"
        case .hardwareSkillAlchemist: return "hardware_skill_alchemist"
        case .definingSelfSingularity: return "defining_self_singularity"
        }
    }

    public static func fromWireId(_ raw: String?) -> SingularityRank? {
        guard let key = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !key.isEmpty
        else {
            return nil
        }
        return allCases.first { $0.wireId == key }
    }

    public var shortTitle: String {
        switch self {
        case .awakenedGuest: return "Awakened Guest"
        case .bubbleKeeper: return "Bubble Keeper"
        case .sovereignKeyholder: return "Sovereign Keyholder"
        case .interfaceSculptor: return "Interface Sculptor"
        case .fullSiliconNavigator: return "Full-Silicon Navigator"
        case .hardwareSkillAlchemist: return "Hardware & Skill Alchemist"
        case .definingSelfSingularity: return "Defining Self-Singularity"
        }
    }

    public var displayName: String {
        "Lv.\(rawValue) · \(shortTitle)"
    }

    public var ceremonialMotto: String {
        switch self {
        case .awakenedGuest:
            return "Local silicon awakened; ready to seal your 0 B cloud bubble."
        case .bubbleKeeper:
            return "Zero-egress airlock active; every prompt stays inside your device."
        case .sovereignKeyholder:
            return "Post-quantum swpoh1 identity sealed in hardware enclave."
        case .interfaceSculptor:
            return "Personal micro-apps spoken and sculpted live offline."
        case .fullSiliconNavigator:
            return "Live-probed local neural runtime cruising with 4-bit DH2 KV."
        case .hardwareSkillAlchemist:
            return "Peripherals, burnable personas, and encrypted LoRA skills composed."
        case .definingSelfSingularity:
            return "100% private, test-gated local intelligence — calm, sovereign, yours."
        }
    }

    public var surfaceHex: String {
        switch self {
        case .awakenedGuest: return "#0B101B"
        case .bubbleKeeper: return "#08141A"
        case .sovereignKeyholder: return "#071612"
        case .interfaceSculptor: return "#141008"
        case .fullSiliconNavigator: return "#0B1320"
        case .hardwareSkillAlchemist: return "#160F08"
        case .definingSelfSingularity: return "#061510"
        }
    }

    public var inkHex: String {
        switch self {
        case .awakenedGuest: return "#F1F5F9"
        case .bubbleKeeper: return "#ECFEFF"
        case .sovereignKeyholder: return "#ECFDF5"
        case .interfaceSculptor: return "#FEFCE8"
        case .fullSiliconNavigator: return "#EFF6FF"
        case .hardwareSkillAlchemist: return "#FFFBEB"
        case .definingSelfSingularity: return "#FFFFFF"
        }
    }

    public var mutedHex: String {
        switch self {
        case .awakenedGuest: return "#A8B8CD"
        case .bubbleKeeper: return "#A5D8E6"
        case .sovereignKeyholder: return "#A7D8C9"
        case .interfaceSculptor: return "#DFCE9D"
        case .fullSiliconNavigator: return "#ADC9EA"
        case .hardwareSkillAlchemist: return "#E2C69E"
        case .definingSelfSingularity: return "#B7E4D4"
        }
    }

    public var accentHex: String {
        switch self {
        case .awakenedGuest: return "#60A5FA"
        case .bubbleKeeper: return "#38BDF8"
        case .sovereignKeyholder: return "#34D399"
        case .interfaceSculptor: return "#FBBF24"
        case .fullSiliconNavigator: return "#60A5FA"
        case .hardwareSkillAlchemist: return "#F59E0B"
        case .definingSelfSingularity: return "#6EE7B7"
        }
    }

    public var ceremonialSealPalette: FoxWaxSealPalette {
        switch self {
        case .awakenedGuest, .bubbleKeeper: return .crimsonClassic
        case .sovereignKeyholder, .fullSiliconNavigator: return .emeraldVault
        case .interfaceSculptor, .hardwareSkillAlchemist: return .amberStudio
        case .definingSelfSingularity: return .obsidianAaa
        }
    }

    public var surfaceColor: Color { HexColor.parse(surfaceHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var inkColor: Color { HexColor.parse(inkHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var mutedColor: Color { HexColor.parse(mutedHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var accentColor: Color { HexColor.parse(accentHex, fallback: .steelCobaltFallback).swiftUIColor }
}

/// Grounded milestone ledger from which `privacyScore` (`0..100`), `capabilityScore` (`0..100`),
/// and `SingularityRank` (`Lv.1..Lv.7`) are purely and deterministically derived.
public struct SovereigntyMilestones: Equatable, Hashable, Codable, Sendable {
    public static let honestBreachPrivacyCap: Int = 40
    public static let honestBreachMaxRank: SingularityRank = .sovereignKeyholder

    public static let breachSurfaceHex: String = "#1A090F"
    public static let breachInkHex: String = "#FFF1F2"
    public static let breachMutedHex: String = "#E7B5C0"
    public static let breachAccentHex: String = "#FB7185"

    // Privacy Shield axes (25 + 20 + 15 + 15 + 15 + 10 = 100 pts)
    public let zeroCloudBubbleSealed: Bool
    public let pqIdentitySealed: Bool
    public let burnablePersonaActive: Bool
    public let passkeyVaultBound: Bool
    public let modelDoctorTenAxisVerified: Bool
    public let loraVaultEncrypted: Bool

    // Builder Agency axes (18 + 16 + 18 + 16 + 16 + 16 = 100 pts)
    public let firstMicroAppSpoken: Bool
    public let liveUiSculptedCount: Int
    public let fullSiliconRuntimeVerified: Bool
    public let hardwarePeripheralsLinkedCount: Int
    public let activeLoraSkillsCount: Int
    public let selfEvolutionCycleVerified: Bool

    // Honest breach & anti-dark-pattern telemetry
    public let unconsentedEgressBytes: Int
    public let unboxedQuarantinedModel: Bool
    public let idleDaysSinceLastSession: Int

    public init(
        zeroCloudBubbleSealed: Bool = false,
        pqIdentitySealed: Bool = false,
        burnablePersonaActive: Bool = false,
        passkeyVaultBound: Bool = false,
        modelDoctorTenAxisVerified: Bool = false,
        loraVaultEncrypted: Bool = false,
        firstMicroAppSpoken: Bool = false,
        liveUiSculptedCount: Int = 0,
        fullSiliconRuntimeVerified: Bool = false,
        hardwarePeripheralsLinkedCount: Int = 0,
        activeLoraSkillsCount: Int = 0,
        selfEvolutionCycleVerified: Bool = false,
        unconsentedEgressBytes: Int = 0,
        unboxedQuarantinedModel: Bool = false,
        idleDaysSinceLastSession: Int = 0
    ) {
        self.zeroCloudBubbleSealed = zeroCloudBubbleSealed
        self.pqIdentitySealed = pqIdentitySealed
        self.burnablePersonaActive = burnablePersonaActive
        self.passkeyVaultBound = passkeyVaultBound
        self.modelDoctorTenAxisVerified = modelDoctorTenAxisVerified
        self.loraVaultEncrypted = loraVaultEncrypted
        self.firstMicroAppSpoken = firstMicroAppSpoken
        self.liveUiSculptedCount = max(0, liveUiSculptedCount)
        self.fullSiliconRuntimeVerified = fullSiliconRuntimeVerified
        self.hardwarePeripheralsLinkedCount = max(0, hardwarePeripheralsLinkedCount)
        self.activeLoraSkillsCount = max(0, activeLoraSkillsCount)
        self.selfEvolutionCycleVerified = selfEvolutionCycleVerified
        self.unconsentedEgressBytes = max(0, unconsentedEgressBytes)
        self.unboxedQuarantinedModel = unboxedQuarantinedModel
        self.idleDaysSinceLastSession = max(0, idleDaysSinceLastSession)
    }

    /// True whenever unconsented WAN egress occurred (`> 0 B`) or a quarantined model runs outside Warden Sandbox.
    public var hasHonestBreach: Bool {
        unconsentedEgressBytes > 0 || unboxedQuarantinedModel
    }

    /// Raw privacy milestone sum (`0..100`) prior to applying the honest breach cap.
    public var rawPrivacyScore: Int {
        var pts = 0
        if zeroCloudBubbleSealed { pts += 25 }
        if pqIdentitySealed { pts += 20 }
        if burnablePersonaActive { pts += 15 }
        if passkeyVaultBound { pts += 15 }
        if modelDoctorTenAxisVerified { pts += 15 }
        if loraVaultEncrypted { pts += 10 }
        return min(100, max(0, pts))
    }

    /// Honest Privacy Shield score (`0..100`), strictly capped to `<= 40` on any egress or quarantine breach,
    /// and strictly invariant to `idleDaysSinceLastSession` (zero streak decay).
    public var privacyScore: Int {
        if hasHonestBreach {
            return min(Self.honestBreachPrivacyCap, rawPrivacyScore)
        }
        return rawPrivacyScore
    }

    /// Builder Agency capability score (`0..100`), strictly invariant to `idleDaysSinceLastSession` (zero streak decay).
    public var capabilityScore: Int {
        var pts = 0
        if firstMicroAppSpoken { pts += 18 }
        pts += min(4, liveUiSculptedCount) * 4
        if fullSiliconRuntimeVerified { pts += 18 }
        pts += min(2, hardwarePeripheralsLinkedCount) * 8
        pts += min(4, activeLoraSkillsCount) * 4
        if selfEvolutionCycleVerified { pts += 16 }
        return min(100, max(0, pts))
    }

    /// Green 100% Privacy Shield is earned ONLY when `privacyScore == 100` AND `hasHonestBreach == false`.
    public var isGreenPrivacyShieldEarned: Bool {
        !hasHonestBreach && privacyScore == 100
    }

    /// Pure deterministic rank derivation (`Lv.1..Lv.7`), capped at `<= Lv.3` on any honest breach.
    public var derivedRank: SingularityRank {
        SingularityRank.derive(from: self)
    }

    public func withIdleDays(_ days: Int) -> SovereigntyMilestones {
        SovereigntyMilestones(
            zeroCloudBubbleSealed: zeroCloudBubbleSealed,
            pqIdentitySealed: pqIdentitySealed,
            burnablePersonaActive: burnablePersonaActive,
            passkeyVaultBound: passkeyVaultBound,
            modelDoctorTenAxisVerified: modelDoctorTenAxisVerified,
            loraVaultEncrypted: loraVaultEncrypted,
            firstMicroAppSpoken: firstMicroAppSpoken,
            liveUiSculptedCount: liveUiSculptedCount,
            fullSiliconRuntimeVerified: fullSiliconRuntimeVerified,
            hardwarePeripheralsLinkedCount: hardwarePeripheralsLinkedCount,
            activeLoraSkillsCount: activeLoraSkillsCount,
            selfEvolutionCycleVerified: selfEvolutionCycleVerified,
            unconsentedEgressBytes: unconsentedEgressBytes,
            unboxedQuarantinedModel: unboxedQuarantinedModel,
            idleDaysSinceLastSession: days
        )
    }
}

public extension SingularityRank {
    /// Pure deterministic derivation of `SingularityRank` from `SovereigntyMilestones`.
    /// - Honest breach cap: `unconsentedEgressBytes > 0` or `unboxedQuarantinedModel == true` caps rank to `<= .sovereignKeyholder` (`Lv.3`).
    /// - Zero streak decay: `idleDaysSinceLastSession` has zero weight.
    static func derive(from milestones: SovereigntyMilestones) -> SingularityRank {
        let p = milestones.privacyScore
        let c = milestones.capabilityScore

        let uncapped: SingularityRank
        if p >= 95 && c >= 90 && milestones.selfEvolutionCycleVerified {
            uncapped = .definingSelfSingularity
        } else if p >= 80 && c >= 72 {
            uncapped = .hardwareSkillAlchemist
        } else if p >= 65 && c >= 52 {
            uncapped = .fullSiliconNavigator
        } else if p >= 45 && c >= 30 {
            uncapped = .interfaceSculptor
        } else if p >= 40 || (milestones.zeroCloudBubbleSealed && milestones.pqIdentitySealed) {
            uncapped = .sovereignKeyholder
        } else if p >= 20 || milestones.zeroCloudBubbleSealed {
            uncapped = .bubbleKeeper
        } else {
            uncapped = .awakenedGuest
        }

        if milestones.hasHonestBreach {
            return min(uncapped, SovereigntyMilestones.honestBreachMaxRank)
        }
        return uncapped
    }
}

// MARK: - 2. First-Breath 60-Second Calm Onboarding (3 Cards + 1-Tap Skip & Undo)

/// Three calm 20-second onboarding cards (60 seconds total) with zero coercion and 1-tap Skip & Undo.
public enum FirstBreathOnboardingStep: Int, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case sealYourBubble = 1
    case speakYourFirstApp = 2
    case stampYourFoxWaxSeal = 3

    public var id: Int { rawValue }
    public var stepNumber: Int { rawValue }
    public static let totalEstimatedSeconds: Int = 60

    public var wireId: String {
        switch self {
        case .sealYourBubble: return "seal_your_bubble"
        case .speakYourFirstApp: return "speak_your_first_app"
        case .stampYourFoxWaxSeal: return "stamp_your_fox_wax_seal"
        }
    }

    public var estimatedSeconds: Int { 20 }

    public var title: String {
        switch self {
        case .sealYourBubble: return "1. Seal Your Bubble · 0 B Cloud"
        case .speakYourFirstApp: return "2. Speak Your First App"
        case .stampYourFoxWaxSeal: return "3. Stamp Your Fox Wax Seal"
        }
    }

    public var calmSubtitle: String {
        switch self {
        case .sealYourBubble:
            return "Lock outbound WAN traffic to 0 B so every note, voice breath, and draft stays strictly on your silicon."
        case .speakYourFirstApp:
            return "Describe a personal micro-app in one calm sentence and watch local FunctionGemma sculpt it offline."
        case .stampYourFoxWaxSeal:
            return "Mint your post-quantum swpoh1 ML-DSA-65 identity stamp inside hardware enclave with zero cloud accounts."
        }
    }

    public var primaryActionLabel: String {
        switch self {
        case .sealYourBubble: return "Seal 0 B Bubble"
        case .speakYourFirstApp: return "Speak First App"
        case .stampYourFoxWaxSeal: return "Stamp Fox Wax Seal"
        }
    }

    public var proofBadgeLabel: String {
        switch self {
        case .sealYourBubble: return "0 B CLOUD · 20s"
        case .speakYourFirstApp: return "LOCAL APP · 20s"
        case .stampYourFoxWaxSeal: return "swpoh1 · 20s"
        }
    }
}

public enum FirstBreathStepOutcome: String, CaseIterable, Codable, Hashable, Sendable {
    case pending = "pending"
    case completed = "completed"
    case skipped = "skipped"
}

public struct FirstBreathHistorySnapshot: Equatable, Hashable, Codable, Sendable {
    public let outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]
    public let activeStep: FirstBreathOnboardingStep
    public let receipts: FirstBreathVerificationReceipts

    public init(
        outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome],
        activeStep: FirstBreathOnboardingStep,
        receipts: FirstBreathVerificationReceipts = FirstBreathVerificationReceipts()
    ) {
        self.outcomes = outcomes
        self.activeStep = activeStep
        self.receipts = receipts
    }
}

/// Verifiable receipt proving Air-Gap Hard Lock & transactional privacy posture (`P0 #2` & `P0 #3`).
/// Never treats an unmeasured fresh/degraded ledger `0 B` counter as `"MEASURED 0 B"`.
public struct PrivacyReceipt: Equatable, Hashable, Codable, Sendable {
    public let mode: String
    public let airGapHardLocked: Bool
    public let transferPolicyHardLocked: Bool
    public let measuredAppCloudBytes: UInt64
    public let cloudBytesMeasured: Bool
    public let receiptSha256: String

    public init(
        mode: String,
        airGapHardLocked: Bool,
        transferPolicyHardLocked: Bool,
        measuredAppCloudBytes: UInt64,
        cloudBytesMeasured: Bool = true,
        receiptSha256: String? = nil
    ) {
        self.mode = mode
        self.airGapHardLocked = airGapHardLocked
        self.transferPolicyHardLocked = transferPolicyHardLocked
        self.measuredAppCloudBytes = measuredAppCloudBytes
        self.cloudBytesMeasured = cloudBytesMeasured
        if let receiptSha256, !receiptSha256.isEmpty {
            self.receiptSha256 = receiptSha256
        } else {
            let payload = "privacy|\(mode)|\(airGapHardLocked)|\(transferPolicyHardLocked)|\(measuredAppCloudBytes)|measured=\(cloudBytesMeasured)"
            self.receiptSha256 = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
        }
    }

    /// Builds a verified `PrivacyReceipt` strictly from a live, non-degraded, measured `PrivacyLedger` (`P0 #2`).
    /// Never defaults `uiAirGapHardLocked` to `true`, and returns `nil` whenever `cloudBytesMeasured == false`,
    /// `isFailClosedBlocked == true`, or `ledgerDegraded == true`.
    public static func fromLiveMeasuredLedger(
        _ ledger: PrivacyLedger,
        uiAirGapHardLocked: Bool,
        transferPolicyHardLocked: Bool,
        isClientLedgerDegraded: Bool = false
    ) -> PrivacyReceipt? {
        guard ledger.cloudBytesMeasured,
              !ledger.isFailClosedBlocked,
              !ledger.ledgerDegraded,
              !isClientLedgerDegraded
        else {
            return nil
        }
        return PrivacyReceipt(
            mode: ledger.privacyMode.displayName,
            airGapHardLocked: uiAirGapHardLocked && ledger.airGapLocked,
            transferPolicyHardLocked: transferPolicyHardLocked,
            measuredAppCloudBytes: ledger.cloudBytesSent,
            cloudBytesMeasured: ledger.cloudBytesMeasured
        )
    }

    public var isValidZeroEgressReceipt: Bool {
        let lowerMode = mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isSyntheticPreset = lowerMode.hasPrefix("preset_") || lowerMode.contains("simulated")
        return !lowerMode.isEmpty
            && !isSyntheticPreset
            && airGapHardLocked
            && transferPolicyHardLocked
            && cloudBytesMeasured
            && measuredAppCloudBytes == 0
            && receiptSha256.count == 64
    }
}

/// Verifiable receipt proving either deterministic offline readiness or a SHA-256-verified GGUF model (`P0 #3`).
public struct ModelReadinessReceipt: Equatable, Hashable, Codable, Sendable {
    public let posture: String
    public let verifiedModelId: String?
    public let verifiedSha256: String?
    public let deterministicEngineReady: Bool
    public let receiptSha256: String

    public init(
        posture: String,
        verifiedModelId: String? = nil,
        verifiedSha256: String? = nil,
        deterministicEngineReady: Bool,
        receiptSha256: String? = nil
    ) {
        self.posture = posture
        self.verifiedModelId = verifiedModelId
        self.verifiedSha256 = verifiedSha256
        self.deterministicEngineReady = deterministicEngineReady
        if let receiptSha256, !receiptSha256.isEmpty {
            self.receiptSha256 = receiptSha256
        } else {
            let payload = "model|\(posture)|\(verifiedModelId ?? "none")|\(verifiedSha256 ?? "none")|\(deterministicEngineReady)"
            self.receiptSha256 = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
        }
    }

    public var isValidReadinessReceipt: Bool {
        let lowerPosture = posture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isSyntheticPreset = lowerPosture.hasPrefix("preset_") || lowerPosture.contains("simulated")
        let shaValid = (verifiedSha256?.count == 64) && (verifiedSha256?.allSatisfy(\.isHexDigit) == true)
        let modelOk = deterministicEngineReady || shaValid
        return !lowerPosture.isEmpty && !isSyntheticPreset && modelOk && receiptSha256.count == 64
    }
}

/// Verifiable receipt proving a starter micro-app bundle was persisted inside `EncryptedVault` (`P0 #3`).
public struct PersistedStarterAppReceipt: Equatable, Hashable, Codable, Sendable {
    public let appId: String
    public let version: Int
    public let encryptedVaultRecordExists: Bool
    public let ciphertextSha256: String

    public init(
        appId: String,
        version: Int,
        encryptedVaultRecordExists: Bool,
        ciphertextSha256: String
    ) {
        self.appId = appId
        self.version = version
        self.encryptedVaultRecordExists = encryptedVaultRecordExists
        self.ciphertextSha256 = ciphertextSha256
    }

    public var isValidVaultReceipt: Bool {
        let lowerAppId = appId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isSyntheticPreset = lowerAppId.hasPrefix("preset_")
        return !lowerAppId.isEmpty && !isSyntheticPreset && version >= 1 && encryptedVaultRecordExists && ciphertextSha256.count == 64
    }
}

/// Verifiable receipt proving a real Undo/rollback restored a micro-app to its prior state (`P0 #3`).
public struct VerifiedUndoRollbackReceipt: Equatable, Hashable, Codable, Sendable {
    public let appId: String
    public let fromVersion: Int
    public let restoredVersion: Int
    public let postRollbackTitle: String
    public let expectedOriginalTitle: String
    public let receiptSha256: String

    public init(
        appId: String,
        fromVersion: Int,
        restoredVersion: Int,
        postRollbackTitle: String,
        expectedOriginalTitle: String,
        receiptSha256: String? = nil
    ) {
        self.appId = appId
        self.fromVersion = fromVersion
        self.restoredVersion = restoredVersion
        self.postRollbackTitle = postRollbackTitle
        self.expectedOriginalTitle = expectedOriginalTitle
        if let receiptSha256, !receiptSha256.isEmpty {
            self.receiptSha256 = receiptSha256
        } else {
            let payload = "undo|\(appId)|\(fromVersion)->\(restoredVersion)|\(postRollbackTitle)|\(expectedOriginalTitle)"
            self.receiptSha256 = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
        }
    }

    public var isValidRollbackReceipt: Bool {
        let lowerAppId = appId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return !lowerAppId.isEmpty
            && !lowerAppId.hasPrefix("preset_")
            && fromVersion > restoredVersion
            && !postRollbackTitle.isEmpty
            && postRollbackTitle == expectedOriginalTitle
            && receiptSha256.count == 64
    }
}

/// Verifiable receipt proving off-main-thread post-quantum (`ML-KEM-768` + `ML-DSA-65`) identity provisioning
/// and `3,309`-byte `ML-DSA-65` challenge verification with measured `0 B` cloud egress (`P0 #2` & `P3`).
public struct OnboardingPqKeygenVerificationReceipt: Equatable, Hashable, Codable, Sendable {
    public let didSwpq1: String
    public let recoveryFingerprintHex: String
    public let kemAlgorithm: String
    public let sigAlgorithm: String
    public let dsaPublicKeySha256: String
    public let signatureBytes: Int
    public let challengeVerified: Bool
    public let cloudBytesSent: UInt64
    public let cloudBytesMeasured: Bool
    public let executedOffMainThread: Bool
    public let receiptSha256: String

    public init(
        didSwpq1: String,
        recoveryFingerprintHex: String,
        kemAlgorithm: String,
        sigAlgorithm: String,
        dsaPublicKeySha256: String,
        signatureBytes: Int,
        challengeVerified: Bool,
        cloudBytesSent: UInt64,
        cloudBytesMeasured: Bool = true,
        executedOffMainThread: Bool,
        receiptSha256: String? = nil
    ) {
        self.didSwpq1 = didSwpq1
        self.recoveryFingerprintHex = recoveryFingerprintHex
        self.kemAlgorithm = kemAlgorithm
        self.sigAlgorithm = sigAlgorithm
        self.dsaPublicKeySha256 = dsaPublicKeySha256
        self.signatureBytes = signatureBytes
        self.challengeVerified = challengeVerified
        self.cloudBytesSent = cloudBytesSent
        self.cloudBytesMeasured = cloudBytesMeasured
        self.executedOffMainThread = executedOffMainThread
        if let receiptSha256, !receiptSha256.isEmpty {
            self.receiptSha256 = receiptSha256
        } else {
            let payload = "pq_onboarding|\(didSwpq1)|\(recoveryFingerprintHex)|\(dsaPublicKeySha256)|\(signatureBytes)|\(challengeVerified)|\(cloudBytesSent)|measured=\(cloudBytesMeasured)|\(executedOffMainThread)"
            self.receiptSha256 = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
        }
    }

    public var isValidZeroEgressPqReceipt: Bool {
        let cleanFp = recoveryFingerprintHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return !cleanFp.isEmpty
            && !cleanFp.hasPrefix("preset_")
            && dsaPublicKeySha256.count == 64
            && signatureBytes > 0
            && challengeVerified
            && cloudBytesMeasured
            && cloudBytesSent == 0
            && executedOffMainThread
            && receiptSha256.count == 64
    }
}

/// Async off-main-thread onboarding post-quantum key-generation & signature verification executor (`P3`).
/// Executes CPU-heavy lattice cryptography (`ML-KEM-768` + `ML-DSA-65`) strictly inside
/// `Task.detached(priority: .userInitiated)` so onboarding verification never blocks the main UI thread.
public enum SovereignOnboardingPqVerifier {
    private static func isExecutingOffMainThreadSync() -> Bool {
        pthread_main_np() == 0
    }

    /// Executes an arbitrary onboarding cryptographic or vault verification closure off the main thread
    /// via `Task.detached(priority: .userInitiated)`, returning both the result and measured `!Thread.isMainThread`.
    public static func runDetachedOffMain<T: Sendable>(
        _ operation: @Sendable @escaping () throws -> T
    ) async throws -> (value: T, executedOffMainThread: Bool) {
        try await Task.detached(priority: .userInitiated) {
            let ranOffMain = isExecutingOffMainThreadSync()
            let result = try operation()
            return (result, ranOffMain)
        }.value
    }

    /// Provisions or loads the local post-quantum (`ML-KEM-768` + `ML-DSA-65`) device identity and verifies
    /// a live `ML-DSA-65` challenge signature strictly off the main UI thread via `Task.detached(priority: .userInitiated)`.
    public static func generateAndVerifyPqIdentityOffMain(
        using client: SelfwareSubstrateClient,
        challengeMessage: String = "selfware-first-breath-fox-wax-seal-v1",
        context: String = "selfware-pq-onboarding-v1"
    ) async throws -> OnboardingPqKeygenVerificationReceipt {
        try await Task.detached(priority: .userInitiated) {
            let ranOffMain = isExecutingOffMainThreadSync()
            let identityOutcome = try client.getOrCreatePqIdentity()
            guard identityOutcome.ok else {
                throw SelfwareCoreError.backendError("PQ identity provisioning returned ok == false.")
            }
            let proof = try client.signPqChallenge(message: challengeMessage, context: context)
            let sigVerified = try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: proof.verifying_key_hex,
                message: challengeMessage,
                context: context,
                signatureHex: proof.signature_hex
            )
            guard sigVerified else {
                throw SelfwareCoreError.backendError("ML-DSA-65 onboarding challenge signature verification failed.")
            }
            let liveLedger = try client.privacyLedger()
            let ledgerMeasured = liveLedger.cloudBytesMeasured
                && !liveLedger.isFailClosedBlocked
                && !liveLedger.ledgerDegraded
                && !client.isPrivacyLedgerDegraded
            let opEgress = identityOutcome.cloud_bytes_sent
                ?? identityOutcome.egress_cloud_bytes
                ?? identityOutcome.identity.cloud_bytes_sent
            let measuredEgress = max(liveLedger.cloudBytesSent, opEgress)
            return OnboardingPqKeygenVerificationReceipt(
                didSwpq1: identityOutcome.identity.resolvedDid,
                recoveryFingerprintHex: identityOutcome.identity.recovery_fingerprint_hex,
                kemAlgorithm: identityOutcome.identity.kem_algorithm,
                sigAlgorithm: identityOutcome.identity.sig_algorithm,
                dsaPublicKeySha256: identityOutcome.identity.dsa_public_key_sha256,
                signatureBytes: proof.signature_bytes,
                challengeVerified: sigVerified,
                cloudBytesSent: measuredEgress,
                cloudBytesMeasured: ledgerMeasured,
                executedOffMainThread: ranOffMain
            )
        }.value
    }

    /// Builds `FirstBreathVerificationReceipts` backed by an off-main-thread `OnboardingPqKeygenVerificationReceipt`.
    public static func buildFirstBreathPqStepReceiptsOffMain(
        using client: SelfwareSubstrateClient
    ) async -> FirstBreathVerificationReceipts? {
        guard let receipt = try? await generateAndVerifyPqIdentityOffMain(using: client),
              receipt.isValidZeroEgressPqReceipt
        else {
            return nil
        }
        return FirstBreathVerificationReceipts(pqIdentityReceipt: receipt)
    }

    /// Verifies `.stampPqFoxSeal` off the main UI thread via `Task.detached(priority: .userInitiated)`.
    public static func verifyPqSealQuestOffMain(
        using client: SelfwareSubstrateClient
    ) async -> Bool {
        guard let receipt = try? await generateAndVerifyPqIdentityOffMain(using: client) else {
            return false
        }
        return receipt.isValidZeroEgressPqReceipt
    }
}

/// Bundle of verifiable receipts backing First-Breath onboarding milestone progression (`P0 #3` / `P3`).
public struct FirstBreathVerificationReceipts: Equatable, Hashable, Codable, Sendable {
    public var privacyReceipt: PrivacyReceipt?
    public var modelReadinessReceipt: ModelReadinessReceipt?
    public var starterAppReceipt: PersistedStarterAppReceipt?
    public var undoRollbackReceipt: VerifiedUndoRollbackReceipt?
    public var pqIdentityReceipt: OnboardingPqKeygenVerificationReceipt?

    public init(
        privacyReceipt: PrivacyReceipt? = nil,
        modelReadinessReceipt: ModelReadinessReceipt? = nil,
        starterAppReceipt: PersistedStarterAppReceipt? = nil,
        undoRollbackReceipt: VerifiedUndoRollbackReceipt? = nil,
        pqIdentityReceipt: OnboardingPqKeygenVerificationReceipt? = nil
    ) {
        self.privacyReceipt = privacyReceipt
        self.modelReadinessReceipt = modelReadinessReceipt
        self.starterAppReceipt = starterAppReceipt
        self.undoRollbackReceipt = undoRollbackReceipt
        self.pqIdentityReceipt = pqIdentityReceipt
    }

    public func merging(_ other: FirstBreathVerificationReceipts) -> FirstBreathVerificationReceipts {
        FirstBreathVerificationReceipts(
            privacyReceipt: other.privacyReceipt ?? privacyReceipt,
            modelReadinessReceipt: other.modelReadinessReceipt ?? modelReadinessReceipt,
            starterAppReceipt: other.starterAppReceipt ?? starterAppReceipt,
            undoRollbackReceipt: other.undoRollbackReceipt ?? undoRollbackReceipt,
            pqIdentityReceipt: other.pqIdentityReceipt ?? pqIdentityReceipt
        )
    }

    public func satisfiesRequirement(for step: FirstBreathOnboardingStep) -> Bool {
        switch step {
        case .sealYourBubble:
            return privacyReceipt?.isValidZeroEgressReceipt == true
                && modelReadinessReceipt?.isValidReadinessReceipt == true
        case .speakYourFirstApp:
            return starterAppReceipt?.isValidVaultReceipt == true
        case .stampYourFoxWaxSeal:
            return undoRollbackReceipt?.isValidRollbackReceipt == true
                || pqIdentityReceipt?.isValidZeroEgressPqReceipt == true
        }
    }
}

/// Pure immutable state machine for the 3-card First-Breath flow with deterministic 1-tap `Skip` and `Undo`.
///
/// **Pass-2 `P0 #3` Honest Receipt Invariant:**
/// In production (`isPreviewSandbox == false`), milestones advance ONLY when backed by real verifiable receipts
/// (`PrivacyReceipt`, `ModelReadinessReceipt`, `PersistedStarterAppReceipt` from `EncryptedVault`, and
/// `VerifiedUndoRollbackReceipt`). Local click-through without receipts is gated strictly behind `isPreviewSandbox == true`.
public struct FirstBreathOnboardingState: Equatable, Hashable, Codable, Sendable {
    public let outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]
    public let activeStep: FirstBreathOnboardingStep
    public let history: [FirstBreathHistorySnapshot]
    public let isPreviewSandbox: Bool
    public let receipts: FirstBreathVerificationReceipts
    public let lastBlockedStepReason: String?

    public init(
        outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]? = nil,
        activeStep: FirstBreathOnboardingStep = .sealYourBubble,
        history: [FirstBreathHistorySnapshot] = [],
        isPreviewSandbox: Bool = false,
        receipts: FirstBreathVerificationReceipts = FirstBreathVerificationReceipts(),
        lastBlockedStepReason: String? = nil
    ) {
        var normalized: [FirstBreathOnboardingStep: FirstBreathStepOutcome] = [:]
        for step in FirstBreathOnboardingStep.allCases {
            normalized[step] = outcomes?[step] ?? .pending
        }
        self.outcomes = normalized
        self.activeStep = activeStep
        self.history = history
        self.isPreviewSandbox = isPreviewSandbox
        self.receipts = receipts
        self.lastBlockedStepReason = lastBlockedStepReason
    }

    public static var initial: FirstBreathOnboardingState {
        FirstBreathOnboardingState(isPreviewSandbox: false)
    }

    public static var previewSandboxInitial: FirstBreathOnboardingState {
        FirstBreathOnboardingState(isPreviewSandbox: true)
    }

    public static var allCompleted: FirstBreathOnboardingState {
        FirstBreathOnboardingState(
            outcomes: [
                .sealYourBubble: .completed,
                .speakYourFirstApp: .completed,
                .stampYourFoxWaxSeal: .completed,
            ],
            activeStep: .stampYourFoxWaxSeal,
            isPreviewSandbox: true
        )
    }

    public var canUndo: Bool { !history.isEmpty }

    public var completedCount: Int {
        FirstBreathOnboardingStep.allCases.filter { outcomes[$0] == .completed }.count
    }

    public var skippedCount: Int {
        FirstBreathOnboardingStep.allCases.filter { outcomes[$0] == .skipped }.count
    }

    public var isFlowFinished: Bool {
        FirstBreathOnboardingStep.allCases.allSatisfy { (outcomes[$0] ?? .pending) != .pending }
    }

    public func outcome(for step: FirstBreathOnboardingStep) -> FirstBreathStepOutcome {
        outcomes[step] ?? .pending
    }

    public func withPreviewSandbox(_ enabled: Bool) -> FirstBreathOnboardingState {
        if enabled {
            return FirstBreathOnboardingState(
                outcomes: outcomes,
                activeStep: activeStep,
                history: history,
                isPreviewSandbox: true,
                receipts: receipts,
                lastBlockedStepReason: nil
            )
        }
        var verifiedOutcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome] = [:]
        for step in FirstBreathOnboardingStep.allCases {
            let cur = outcomes[step] ?? .pending
            if cur == .completed && !receipts.satisfiesRequirement(for: step) {
                verifiedOutcomes[step] = .pending
            } else {
                verifiedOutcomes[step] = cur
            }
        }
        let nextActive = FirstBreathOnboardingStep.allCases.first { (verifiedOutcomes[$0] ?? .pending) == .pending } ?? .sealYourBubble
        return FirstBreathOnboardingState(
            outcomes: verifiedOutcomes,
            activeStep: nextActive,
            history: [],
            isPreviewSandbox: false,
            receipts: receipts,
            lastBlockedStepReason: nil
        )
    }

    /// Attempts to complete `activeStep`. In production (`isPreviewSandbox == false`), refuses to advance unless
    /// the required verifiable receipt for `activeStep` is present and valid!
    public func completingCurrentStep(
        with newReceipts: FirstBreathVerificationReceipts? = nil
    ) -> FirstBreathOnboardingState {
        guard !isFlowFinished else { return self }
        let mergedReceipts = newReceipts.map { receipts.merging($0) } ?? receipts
        if !isPreviewSandbox && !mergedReceipts.satisfiesRequirement(for: activeStep) {
            let missingMsg: String
            switch activeStep {
            case .sealYourBubble:
                missingMsg = "Requires verified PrivacyReceipt (Air-Gap Hard Lock, 0 B egress) and ModelReadinessReceipt."
            case .speakYourFirstApp:
                missingMsg = "Requires PersistedStarterAppReceipt from EncryptedVault."
            case .stampYourFoxWaxSeal:
                missingMsg = "Requires VerifiedUndoRollbackReceipt or off-main OnboardingPqKeygenVerificationReceipt."
            }
            return FirstBreathOnboardingState(
                outcomes: outcomes,
                activeStep: activeStep,
                history: history,
                isPreviewSandbox: false,
                receipts: mergedReceipts,
                lastBlockedStepReason: missingMsg
            )
        }
        return transitioningCurrentStep(to: .completed, updatedReceipts: mergedReceipts)
    }

    public func skippingCurrentStep() -> FirstBreathOnboardingState {
        transitioningCurrentStep(to: .skipped, updatedReceipts: receipts)
    }

    public func undoingLastAction() -> FirstBreathOnboardingState {
        guard let previous = history.last else { return self }
        return FirstBreathOnboardingState(
            outcomes: previous.outcomes,
            activeStep: previous.activeStep,
            history: Array(history.dropLast()),
            isPreviewSandbox: isPreviewSandbox,
            receipts: previous.receipts,
            lastBlockedStepReason: nil
        )
    }

    private func transitioningCurrentStep(
        to newOutcome: FirstBreathStepOutcome,
        updatedReceipts: FirstBreathVerificationReceipts
    ) -> FirstBreathOnboardingState {
        guard !isFlowFinished else { return self }
        let snapshot = FirstBreathHistorySnapshot(outcomes: outcomes, activeStep: activeStep, receipts: receipts)
        var updated = outcomes
        updated[activeStep] = newOutcome
        let nextStep = FirstBreathOnboardingStep.allCases.first { (updated[$0] ?? .pending) == .pending } ?? activeStep
        return FirstBreathOnboardingState(
            outcomes: updated,
            activeStep: nextStep,
            history: history + [snapshot],
            isPreviewSandbox: isPreviewSandbox,
            receipts: updatedReceipts,
            lastBlockedStepReason: nil
        )
    }

    /// Projects completed First-Breath cards onto `SovereigntyMilestones`.
    /// In production (`isPreviewSandbox == false`), completed steps only project when their verifiable receipt is valid!
    public func applying(to base: SovereigntyMilestones) -> SovereigntyMilestones {
        let bubbleVerified = outcomes[.sealYourBubble] == .completed
            && (isPreviewSandbox || receipts.satisfiesRequirement(for: .sealYourBubble))
        let appVerified = outcomes[.speakYourFirstApp] == .completed
            && (isPreviewSandbox || receipts.satisfiesRequirement(for: .speakYourFirstApp))
        let sealVerified = outcomes[.stampYourFoxWaxSeal] == .completed
            && (isPreviewSandbox || receipts.satisfiesRequirement(for: .stampYourFoxWaxSeal))
        return SovereigntyMilestones(
            zeroCloudBubbleSealed: base.zeroCloudBubbleSealed || bubbleVerified,
            pqIdentitySealed: base.pqIdentitySealed || sealVerified,
            burnablePersonaActive: base.burnablePersonaActive,
            passkeyVaultBound: base.passkeyVaultBound,
            modelDoctorTenAxisVerified: base.modelDoctorTenAxisVerified,
            loraVaultEncrypted: base.loraVaultEncrypted,
            firstMicroAppSpoken: base.firstMicroAppSpoken || appVerified,
            liveUiSculptedCount: base.liveUiSculptedCount,
            fullSiliconRuntimeVerified: base.fullSiliconRuntimeVerified,
            hardwarePeripheralsLinkedCount: base.hardwarePeripheralsLinkedCount,
            activeLoraSkillsCount: base.activeLoraSkillsCount,
            selfEvolutionCycleVerified: base.selfEvolutionCycleVerified,
            unconsentedEgressBytes: base.unconsentedEgressBytes,
            unboxedQuarantinedModel: base.unboxedQuarantinedModel,
            idleDaysSinceLastSession: base.idleDaysSinceLastSession
        )
    }
}

// MARK: - 3. Lv.7 Defining Self-Singularity 3-Pillar Telemetry (Capability Unlocks, Compute Speed, Latent Mechanistic)

/// Canonical 8 verified capability unlocks showcased across the Self-Singularity journey.
public enum AchievedCapabilityUnlock: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case zeroCloudAirlock = "zero_cloud_airlock"
    case postQuantumIdentity = "post_quantum_identity"
    case spokenMicroApp = "spoken_micro_app"
    case liveUiSculpting = "live_ui_sculpting"
    case fullSiliconRuntime = "full_silicon_runtime"
    case peripheralHardwareLink = "peripheral_hardware_link"
    case orthogonalLoraVault = "orthogonal_lora_vault"
    case selfEvolutionLoop = "self_evolution_loop"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var shortLabel: String {
        switch self {
        case .zeroCloudAirlock: return "0 B Cloud Airlock"
        case .postQuantumIdentity: return "swpoh1 PQ Seal"
        case .spokenMicroApp: return "Spoken Micro-App"
        case .liveUiSculpting: return "Live UI Sculptor"
        case .fullSiliconRuntime: return "Full-Silicon GGUF"
        case .peripheralHardwareLink: return "Hardware Lab Link"
        case .orthogonalLoraVault: return "100-LoRA Skill Vault"
        case .selfEvolutionLoop: return "Self-Evolution Gate"
        }
    }

    public func isAchieved(in milestones: SovereigntyMilestones) -> Bool {
        switch self {
        case .zeroCloudAirlock:
            return milestones.zeroCloudBubbleSealed && milestones.unconsentedEgressBytes == 0
        case .postQuantumIdentity:
            return milestones.pqIdentitySealed
        case .spokenMicroApp:
            return milestones.firstMicroAppSpoken
        case .liveUiSculpting:
            return milestones.liveUiSculptedCount >= 2
        case .fullSiliconRuntime:
            return milestones.fullSiliconRuntimeVerified && !milestones.unboxedQuarantinedModel
        case .peripheralHardwareLink:
            return milestones.hardwarePeripheralsLinkedCount >= 1
        case .orthogonalLoraVault:
            return milestones.loraVaultEncrypted && milestones.activeLoraSkillsCount >= 2
        case .selfEvolutionLoop:
            return milestones.selfEvolutionCycleVerified && !milestones.hasHonestBreach
        }
    }

    public static func verifiedUnlocks(for milestones: SovereigntyMilestones) -> [AchievedCapabilityUnlock] {
        allCases.filter { $0.isAchieved(in: milestones) }
    }
}

/// Four hardware execution planes participating in 4-plane silicon amplification.
public enum SiliconComputePlane: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case cpuSimd = "cpu_simd"
    case gpuShader = "gpu_shader"
    case neuralAccelerator = "neural_accelerator"
    case unifiedMemoryFabric = "unified_memory_fabric"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var shortCode: String {
        switch self {
        case .cpuSimd: return "CPU·SIMD"
        case .gpuShader: return "GPU·ALU"
        case .neuralAccelerator: return "NPU·ANE"
        case .unifiedMemoryFabric: return "UMA·DH2"
        }
    }
}

/// Pillar 2: Compute & Speed of Compute (`tok/s`, `TTFT ms`, 4-plane silicon amplification).
public struct ComputeVelocityTelemetry: Equatable, Hashable, Codable, Sendable {
    public let decodeTokensPerSec: Double
    public let ttftMilliseconds: Double
    public let activePlanes: [SiliconComputePlane]
    public let amplificationFactor: Double

    public init(
        decodeTokensPerSec: Double,
        ttftMilliseconds: Double,
        activePlanes: [SiliconComputePlane],
        amplificationFactor: Double
    ) {
        self.decodeTokensPerSec = decodeTokensPerSec.isFinite ? max(0.0, decodeTokensPerSec) : 0.0
        self.ttftMilliseconds = ttftMilliseconds.isFinite ? max(0.0, ttftMilliseconds) : 0.0
        var seen = Set<SiliconComputePlane>()
        self.activePlanes = SiliconComputePlane.allCases.filter { activePlanes.contains($0) && seen.insert($0).inserted }
        self.amplificationFactor = amplificationFactor.isFinite ? max(1.0, amplificationFactor) : 1.0
    }

    public var activePlaneCount: Int { activePlanes.count }
    public var isFourPlaneAmplified: Bool { activePlaneCount == SiliconComputePlane.allCases.count }

    public static let unmeasured = ComputeVelocityTelemetry(
        decodeTokensPerSec: 0.0,
        ttftMilliseconds: 0.0,
        activePlanes: [],
        amplificationFactor: 1.0
    )

    public var velocitySummary: String {
        if decodeTokensPerSec <= 0.0001 && activePlanes.isEmpty {
            return "Unmeasured"
        }
        return String(
            format: "%.1f tok/s · %.1f ms TTFT · %d/4 Planes (%.1fx)",
            decodeTokensPerSec,
            ttftMilliseconds,
            activePlaneCount,
            amplificationFactor
        )
    }
}

/// Pillar 3: Multidimensional Latent-Space Mechanistic Compute (`L=1..4` recurrent latent convergence + orthogonal LoRA subspaces).
public struct LatentMechanisticTelemetry: Equatable, Hashable, Codable, Sendable {
    public static let convergenceThreshold: Double = 0.05
    public static let orthogonalityMaxCosineThreshold: Double = 0.05

    public let recurrentLoopDepth: Int
    public let maxRecurrentLoops: Int
    public let latentConvergenceResidual: Double
    public let activeOrthogonalLoraSubspaces: Int
    public let maxPairwiseCosineOverlap: Double
    public let latentRankSummary: String

    public init(
        recurrentLoopDepth: Int,
        maxRecurrentLoops: Int = 4,
        latentConvergenceResidual: Double,
        activeOrthogonalLoraSubspaces: Int,
        maxPairwiseCosineOverlap: Double,
        latentRankSummary: String = "d=2048 · r=16×4"
    ) {
        let clampedMax = min(4, max(1, maxRecurrentLoops))
        self.maxRecurrentLoops = clampedMax
        self.recurrentLoopDepth = min(clampedMax, max(1, recurrentLoopDepth))
        self.latentConvergenceResidual = latentConvergenceResidual.isFinite ? max(0.0, latentConvergenceResidual) : 1.0
        self.activeOrthogonalLoraSubspaces = min(100, max(0, activeOrthogonalLoraSubspaces))
        self.maxPairwiseCosineOverlap = maxPairwiseCosineOverlap.isFinite ? min(1.0, max(0.0, maxPairwiseCosineOverlap)) : 1.0
        self.latentRankSummary = latentRankSummary
    }

    public var isLatentConverged: Bool {
        latentConvergenceResidual <= Self.convergenceThreshold
    }

    public var isOrthogonalSubspaceVerified: Bool {
        activeOrthogonalLoraSubspaces > 0 && maxPairwiseCosineOverlap <= Self.orthogonalityMaxCosineThreshold
    }

    public static let unmeasured = LatentMechanisticTelemetry(
        recurrentLoopDepth: 1,
        maxRecurrentLoops: 1,
        latentConvergenceResidual: 1.0,
        activeOrthogonalLoraSubspaces: 0,
        maxPairwiseCosineOverlap: 1.0,
        latentRankSummary: "Unmeasured"
    )

    public var mechanisticSummary: String {
        if latentRankSummary == "Unmeasured" {
            return "Unmeasured"
        }
        let convTag = isLatentConverged ? "Converged" : "Iterating"
        return String(
            format: "L=%d/%d %@ (Δ=%.3f) · %d LoRA Subspaces (cos<=%.3f)",
            recurrentLoopDepth,
            maxRecurrentLoops,
            convTag,
            latentConvergenceResidual,
            activeOrthogonalLoraSubspaces,
            maxPairwiseCosineOverlap
        )
    }
}

// MARK: - 4. Tap-to-Verify Cryptographic Proof Pills & Next-Best-Unlock Recommender (1..3 Quests, <=280 Chars)

/// Five tap-to-verify cryptographic sovereignty proof domains surfaced in `SovereignSingularityJourneySheet`.
public enum SovereignCryptoProofDomain: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case zeroByteLedger = "zero_byte_ledger"
    case pqDsaAttestation = "swpoh1_ml_dsa_65"
    case burnablePersona = "l3_burnable"
    case sovereignPasskey = "swpass_v1"
    case hundredLoraVault = "lora_100_vault"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var pillLabel: String {
        switch self {
        case .zeroByteLedger: return "0 B Ledger"
        case .pqDsaAttestation: return "swpoh1 ML-DSA-65"
        case .burnablePersona: return "L3_BURNABLE"
        case .sovereignPasskey: return "swpass-v1"
        case .hundredLoraVault: return "100-LoRA Vault"
        }
    }

    public var cryptographicSpec: String {
        switch self {
        case .zeroByteLedger: return "RFC1918 Airlock · 0 B WAN Receipt"
        case .pqDsaAttestation: return "FIPS 204 ML-DSA-65 Post-Quantum Seal"
        case .burnablePersona: return "L3_BURNABLE Compartmentalized Persona"
        case .sovereignPasskey: return "swpass-v1 Hardware Enclave Binding"
        case .hundredLoraVault: return "ChaCha20-Poly1305 100-LoRA Enclave"
        }
    }
}

public enum CryptoProofStatus: String, CaseIterable, Codable, Hashable, Sendable {
    case verified = "verified"
    case pendingSetup = "pending_setup"
    case breachBlocked = "breach_blocked"

    public var shortBadge: String {
        switch self {
        case .verified: return "VERIFIED"
        case .pendingSetup: return "UNSEALED"
        case .breachBlocked: return "BREACH"
        }
    }
}

/// Honest tap-to-verify cryptographic receipt (never green `.verified` unless underlying milestone & breach gates pass).
public struct CryptoProofReceipt: Equatable, Hashable, Codable, Identifiable, Sendable {
    public let domain: SovereignCryptoProofDomain
    public let status: CryptoProofStatus
    public let witnessToken: String
    public let plainExplanation: String

    public var id: String { domain.wireId }

    public static func evaluate(domain: SovereignCryptoProofDomain, milestones: SovereigntyMilestones) -> CryptoProofReceipt {
        switch domain {
        case .zeroByteLedger:
            if milestones.unconsentedEgressBytes > 0 {
                return CryptoProofReceipt(
                    domain: domain,
                    status: .breachBlocked,
                    witnessToken: "\(milestones.unconsentedEgressBytes) B WAN EGRESS",
                    plainExplanation: "Outbound bytes detected (\(milestones.unconsentedEgressBytes) B); green 100% Privacy Shield withheld until 0 B bubble is re-sealed."
                )
            }
            if milestones.zeroCloudBubbleSealed {
                return CryptoProofReceipt(
                    domain: domain,
                    status: .verified,
                    witnessToken: "0 B WAN · ledger#0000",
                    plainExplanation: "Verified 0 B outbound cloud traffic; all inference and storage remain inside your local bubble."
                )
            }
            return CryptoProofReceipt(
                domain: domain,
                status: .pendingSetup,
                witnessToken: "AIRLOCK OPEN",
                plainExplanation: "Seal your 0 B Cloud Bubble in one tap to lock external egress to zero bytes."
            )
        case .pqDsaAttestation:
            return milestones.pqIdentitySealed
                ? CryptoProofReceipt(domain: domain, status: .verified, witnessToken: "swpoh1:mldsa65:ok", plainExplanation: "Post-quantum ML-DSA-65 Fox Wax Seal stamped locally with zero remote authority.")
                : CryptoProofReceipt(domain: domain, status: .pendingSetup, witnessToken: "swpoh1:unstamped", plainExplanation: "Stamp your Fox Wax Seal whenever ready to mint a local ML-DSA-65 attestation key.")
        case .burnablePersona:
            return milestones.burnablePersonaActive
                ? CryptoProofReceipt(domain: domain, status: .verified, witnessToken: "L3_BURNABLE:isolated", plainExplanation: "Ephemeral L3_BURNABLE persona boundary active; context rotates cleanly on demand.")
                : CryptoProofReceipt(domain: domain, status: .pendingSetup, witnessToken: "L3_BURNABLE:standby", plainExplanation: "Enable L3_BURNABLE persona isolation to separate sensitive experiments from daily workspaces.")
        case .sovereignPasskey:
            return milestones.passkeyVaultBound
                ? CryptoProofReceipt(domain: domain, status: .verified, witnessToken: "swpass-v1:enclave", plainExplanation: "Hardware-backed swpass-v1 passkey bound to local biometric enclave.")
                : CryptoProofReceipt(domain: domain, status: .pendingSetup, witnessToken: "swpass-v1:unbound", plainExplanation: "Bind a local swpass-v1 hardware passkey to protect private vaults without passwords.")
        case .hundredLoraVault:
            if milestones.unboxedQuarantinedModel {
                return CryptoProofReceipt(domain: domain, status: .breachBlocked, witnessToken: "QUARANTINE UNBOXED", plainExplanation: "An unverified model is outside Warden Sandbox; contain it to restore vault green status.")
            }
            return milestones.loraVaultEncrypted
                ? CryptoProofReceipt(domain: domain, status: .verified, witnessToken: "100-LoRA:\(milestones.activeLoraSkillsCount) active", plainExplanation: "Encrypted 100-LoRA skill vault sealed at rest with orthogonal subspace isolation.")
                : CryptoProofReceipt(domain: domain, status: .pendingSetup, witnessToken: "100-LoRA:unsealed", plainExplanation: "Encrypt your local 100-LoRA Vault to compose personal skill adapters privately.")
        }
    }
}

public enum UnlockQuestKind: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case containQuarantinedModel = "contain_quarantined_model"
    case resealZeroEgressBubble = "reseal_zero_egress_bubble"
    case sealFirstCloudBubble = "seal_first_cloud_bubble"
    case speakFirstMicroApp = "speak_first_micro_app"
    case stampPqFoxSeal = "stamp_pq_fox_seal"
    case verifyTenAxisDoctor = "verify_ten_axis_doctor"
    case sculptLiveInterface = "sculpt_live_interface"
    case bindEnclavePasskey = "bind_enclave_passkey"
    case activateBurnablePersona = "activate_burnable_persona"
    case unlockFullSiliconRuntime = "unlock_full_silicon_runtime"
    case linkHardwarePeripheral = "link_hardware_peripheral"
    case encryptHundredLoraVault = "encrypt_hundred_lora_vault"
    case runSelfEvolutionGate = "run_self_evolution_gate"
    case stewardshipSnapshot = "stewardship_snapshot"

    public var id: String { rawValue }
    public var wireId: String { rawValue }
}

/// Progressive-disclosure Next-Best-Unlock quest (`<= 280` characters, plain-English, zero blame/coercion).
public struct NextBestUnlockQuest: Equatable, Hashable, Codable, Identifiable, Sendable {
    public static let maxGuidanceChars: Int = 280

    public let kind: UnlockQuestKind
    public let title: String
    public let guidanceText: String
    public let axisBadge: String
    public let pointsGainLabel: String
    public let ctaTitle: String

    public var id: String { kind.wireId }

    public init(
        kind: UnlockQuestKind,
        title: String,
        guidanceText: String,
        axisBadge: String,
        pointsGainLabel: String,
        ctaTitle: String
    ) {
        self.kind = kind
        self.title = title
        self.guidanceText = String(guidanceText.prefix(Self.maxGuidanceChars))
        self.axisBadge = axisBadge
        self.pointsGainLabel = pointsGainLabel
        self.ctaTitle = ctaTitle
    }
}

public enum NextBestUnlockRecommender {
    /// Recommends strictly `1..3` progressive-disclosure quests (`<= 280` chars each, calm & non-blaming).
    public static func recommend(for milestones: SovereigntyMilestones) -> [NextBestUnlockQuest] {
        recommend(for: milestones, latestDoctorReport: nil)
    }

    /// Recommends `1..3` quests while aligning `.verifyTenAxisDoctor` title/badge honestly to
    /// `"Live FFI Model Doctor Probe"` when A4/A5 are `.unchecked` vs `10/10` when a full 24-probe receipt is present (`P2 #6a`).
    public static func recommend(
        for milestones: SovereigntyMilestones,
        latestDoctorReport: SovereignModelDoctorReport?
    ) -> [NextBestUnlockQuest] {
        var quests: [NextBestUnlockQuest] = []

        if milestones.unboxedQuarantinedModel {
            quests.append(NextBestUnlockQuest(
                kind: .containQuarantinedModel,
                title: "Place Model in Warden Sandbox",
                guidanceText: "Move the unverified model back into read-only Warden Sandbox so local drafts stay safe and your rank ceiling lifts cleanly.",
                axisBadge: "SAFE RECOVERY",
                pointsGainLabel: "Lift Lv.3 Cap",
                ctaTitle: "Contain in Warden"
            ))
        }
        if milestones.unconsentedEgressBytes > 0 {
            quests.append(NextBestUnlockQuest(
                kind: .resealZeroEgressBubble,
                title: "Re-Seal 0 B Cloud Airlock",
                guidanceText: "Pause outbound network traffic and lock the 0 B Cloud Bubble so every future session runs privately on your device.",
                axisBadge: "SAFE RECOVERY",
                pointsGainLabel: "Restore 0 B",
                ctaTitle: "Re-Seal 0 B Bubble"
            ))
        }
        if !milestones.zeroCloudBubbleSealed && milestones.unconsentedEgressBytes == 0 {
            quests.append(NextBestUnlockQuest(
                kind: .sealFirstCloudBubble,
                title: "Seal Your 0 B Cloud Bubble",
                guidanceText: "Engage the local zero-egress airlock so prompts, voice notes, and micro-apps stay 100% on your silicon.",
                axisBadge: "PRIVACY SHIELD",
                pointsGainLabel: "+25 Privacy",
                ctaTitle: "Seal 0 B Bubble"
            ))
        }
        if !milestones.firstMicroAppSpoken && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .speakFirstMicroApp,
                title: "Speak Your First Micro-App",
                guidanceText: "Say one plain sentence to generate a personal tool offline — no coding or cloud login needed.",
                axisBadge: "BUILDER AGENCY",
                pointsGainLabel: "+18 Agency",
                ctaTitle: "Speak First App"
            ))
        }
        if !milestones.pqIdentitySealed && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .stampPqFoxSeal,
                title: "Stamp Your Fox Wax Seal",
                guidanceText: "Mint a local post-quantum swpoh1 ML-DSA-65 attestation key inside your device enclave in one tap.",
                axisBadge: "PRIVACY SHIELD",
                pointsGainLabel: "+20 Privacy",
                ctaTitle: "Stamp Fox Seal"
            ))
        }
        if !milestones.modelDoctorTenAxisVerified && quests.count < 3 {
            let fullTenVerified = latestDoctorReport?.derivedBadge == .verifiedFullAuto
                && latestDoctorReport?.passedAxisCount == ModelDoctorAxis.allCases.count
                && latestDoctorReport?.uncheckedAxisCount == 0
            if fullTenVerified {
                quests.append(NextBestUnlockQuest(
                    kind: .verifyTenAxisDoctor,
                    title: "10/10 Local Model Doctor Verified",
                    guidanceText: "All 10 Model Doctor axes (including live 24-probe behavioral safety and sleeper invariance) verified on CPU with 0 B cloud egress.",
                    axisBadge: "10/10 VERIFIED",
                    pointsGainLabel: "+15 Privacy",
                    ctaTitle: "Verify 10/10 Doctor"
                ))
            } else {
                quests.append(NextBestUnlockQuest(
                    kind: .verifyTenAxisDoctor,
                    title: "Run Live FFI Model Doctor Probe",
                    guidanceText: "Verify installed GGUF header, SHA-256, RAM/thermal bounds, and live FFI airlock on CPU (0 failed axes, live receipt attached; 10/10 requires 24-probe receipt).",
                    axisBadge: "LIVE FFI PROBE",
                    pointsGainLabel: "+15 Privacy",
                    ctaTitle: "Run Live Doctor Probe"
                ))
            }
        }
        if milestones.liveUiSculptedCount < 4 && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .sculptLiveInterface,
                title: "Sculpt a Live UI Surface",
                guidanceText: "Restyle any card, palette, or layout live on screen; every change is reversible anytime.",
                axisBadge: "BUILDER AGENCY",
                pointsGainLabel: "+\(min(16, (4 - milestones.liveUiSculptedCount) * 4)) Agency",
                ctaTitle: "Sculpt Live UI"
            ))
        }
        if !milestones.passkeyVaultBound && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .bindEnclavePasskey,
                title: "Bind swpass-v1 Enclave Passkey",
                guidanceText: "Protect private workspaces with your local biometric enclave instead of memorized passwords.",
                axisBadge: "PRIVACY SHIELD",
                pointsGainLabel: "+15 Privacy",
                ctaTitle: "Bind swpass-v1"
            ))
        }
        if !milestones.burnablePersonaActive && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .activateBurnablePersona,
                title: "Enable L3_BURNABLE Persona",
                guidanceText: "Spin up a clean compartmentalized persona space that you can rotate or archive in one tap.",
                axisBadge: "PRIVACY SHIELD",
                pointsGainLabel: "+15 Privacy",
                ctaTitle: "Enable L3_BURNABLE"
            ))
        }
        if !milestones.fullSiliconRuntimeVerified && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .unlockFullSiliconRuntime,
                title: "Activate Full-Silicon Runtime",
                guidanceText: "Enable 4-plane local acceleration with DH2 4-bit KV caching for smooth offline reasoning.",
                axisBadge: "BUILDER AGENCY",
                pointsGainLabel: "+18 Agency",
                ctaTitle: "Activate 4-Plane"
            ))
        }
        if (!milestones.loraVaultEncrypted || milestones.activeLoraSkillsCount < 4) && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .encryptHundredLoraVault,
                title: "Seal 100-LoRA Skill Subspace",
                guidanceText: "Encrypt your personal 100-LoRA skill vault and compose orthogonal local adapters without interference.",
                axisBadge: "DUAL SOVEREIGNTY",
                pointsGainLabel: "+LoRA Vault",
                ctaTitle: "Seal LoRA Vault"
            ))
        }
        if milestones.hardwarePeripheralsLinkedCount < 2 && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .linkHardwarePeripheral,
                title: "Link a Local Sensor or LAN Peer",
                guidanceText: "Connect an offline sensor, Bluetooth tool, or RFC-1918 LAN Ed25519 + Hardware-Attested Pairing desktop node whenever useful.",
                axisBadge: "BUILDER AGENCY",
                pointsGainLabel: "+8 Agency",
                ctaTitle: "Link Hardware"
            ))
        }
        if !milestones.selfEvolutionCycleVerified && quests.count < 3 {
            quests.append(NextBestUnlockQuest(
                kind: .runSelfEvolutionGate,
                title: "Complete Test-Gated Self-Evolution",
                guidanceText: "Let your local agent synthesize and test-verify a custom skill upgrade strictly inside your sandbox.",
                axisBadge: "SELF-SINGULARITY",
                pointsGainLabel: "+16 Agency",
                ctaTitle: "Verify Evolution"
            ))
        }
        if quests.isEmpty {
            quests.append(NextBestUnlockQuest(
                kind: .stewardshipSnapshot,
                title: "Archive Signed swpoh1 Snapshot",
                guidanceText: "Your Lv.7 Self-Singularity vault is 100% private with zero streak decay — export an offline backup anytime at your own pace.",
                axisBadge: "STEWARDSHIP",
                pointsGainLabel: "100/100 Kept",
                ctaTitle: "Verify Snapshot"
            ))
        }
        return Array(quests.prefix(3))
    }
}

public extension SovereigntyMilestones {
    /// Applies a 1-tap `UnlockQuestKind` unlock or recovery transition deterministically.
    func applyingQuest(_ kind: UnlockQuestKind) -> SovereigntyMilestones {
        SovereigntyMilestones(
            zeroCloudBubbleSealed: zeroCloudBubbleSealed || kind == .sealFirstCloudBubble || kind == .resealZeroEgressBubble,
            pqIdentitySealed: pqIdentitySealed || kind == .stampPqFoxSeal,
            burnablePersonaActive: burnablePersonaActive || kind == .activateBurnablePersona,
            passkeyVaultBound: passkeyVaultBound || kind == .bindEnclavePasskey,
            modelDoctorTenAxisVerified: modelDoctorTenAxisVerified || kind == .verifyTenAxisDoctor,
            loraVaultEncrypted: loraVaultEncrypted || kind == .encryptHundredLoraVault,
            firstMicroAppSpoken: firstMicroAppSpoken || kind == .speakFirstMicroApp,
            liveUiSculptedCount: kind == .sculptLiveInterface ? min(4, liveUiSculptedCount + 2) : liveUiSculptedCount,
            fullSiliconRuntimeVerified: fullSiliconRuntimeVerified || kind == .unlockFullSiliconRuntime,
            hardwarePeripheralsLinkedCount: kind == .linkHardwarePeripheral ? min(2, hardwarePeripheralsLinkedCount + 1) : hardwarePeripheralsLinkedCount,
            activeLoraSkillsCount: kind == .encryptHundredLoraVault ? max(activeLoraSkillsCount, 4) : activeLoraSkillsCount,
            selfEvolutionCycleVerified: selfEvolutionCycleVerified || kind == .runSelfEvolutionGate,
            unconsentedEgressBytes: kind == .resealZeroEgressBubble ? 0 : unconsentedEgressBytes,
            unboxedQuarantinedModel: kind == .containQuarantinedModel ? false : unboxedQuarantinedModel,
            idleDaysSinceLastSession: idleDaysSinceLastSession
        )
    }
}

// MARK: - 5. Grounded Journey Presets (Lv.1 -> Lv.7 + Honest Breach-Cap Fixture)

public struct SovereignJourneyPreset: Equatable, Hashable, Codable, Identifiable, Sendable {
    public let presetId: String
    public let label: String
    public let milestones: SovereigntyMilestones
    public let onboardingState: FirstBreathOnboardingState
    public let computeTelemetry: ComputeVelocityTelemetry
    public let latentTelemetry: LatentMechanisticTelemetry

    public var id: String { presetId }

    public init(
        presetId: String,
        label: String,
        milestones: SovereigntyMilestones,
        onboardingState: FirstBreathOnboardingState,
        computeTelemetry: ComputeVelocityTelemetry,
        latentTelemetry: LatentMechanisticTelemetry
    ) {
        self.presetId = presetId
        self.label = label
        self.milestones = milestones
        self.onboardingState = onboardingState
        self.computeTelemetry = computeTelemetry
        self.latentTelemetry = latentTelemetry
    }

    public static let productionUnmeasuredInitial = SovereignJourneyPreset(
        presetId: "production_live_unmeasured",
        label: "Live Vault",
        milestones: SovereigntyMilestones(),
        onboardingState: .initial,
        computeTelemetry: .unmeasured,
        latentTelemetry: .unmeasured
    )

    public static let freshAwakenedGuest = SovereignJourneyPreset(
        presetId: "fresh_awakened_guest",
        label: "Lv.1 Guest",
        milestones: SovereigntyMilestones(),
        onboardingState: .initial,
        computeTelemetry: ComputeVelocityTelemetry(
            decodeTokensPerSec: 28.4,
            ttftMilliseconds: 62.0,
            activePlanes: [.cpuSimd],
            amplificationFactor: 1.0
        ),
        latentTelemetry: LatentMechanisticTelemetry(
            recurrentLoopDepth: 1,
            maxRecurrentLoops: 4,
            latentConvergenceResidual: 0.084,
            activeOrthogonalLoraSubspaces: 0,
            maxPairwiseCosineOverlap: 0.0,
            latentRankSummary: "d=1024 · Tier-0 Baseline"
        )
    )

    public static let sealedKeyholder = SovereignJourneyPreset(
        presetId: "sealed_keyholder",
        label: "Lv.3 Keyholder",
        milestones: SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            firstMicroAppSpoken: true
        ),
        onboardingState: .allCompleted,
        computeTelemetry: ComputeVelocityTelemetry(
            decodeTokensPerSec: 39.2,
            ttftMilliseconds: 44.5,
            activePlanes: [.cpuSimd, .unifiedMemoryFabric],
            amplificationFactor: 1.9
        ),
        latentTelemetry: LatentMechanisticTelemetry(
            recurrentLoopDepth: 2,
            maxRecurrentLoops: 4,
            latentConvergenceResidual: 0.038,
            activeOrthogonalLoraSubspaces: 1,
            maxPairwiseCosineOverlap: 0.012,
            latentRankSummary: "d=1536 · r=8×2"
        )
    )

    public static let fullSiliconNavigator = SovereignJourneyPreset(
        presetId: "full_silicon_navigator",
        label: "Lv.5 Navigator",
        milestones: SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            passkeyVaultBound: true,
            modelDoctorTenAxisVerified: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 3,
            fullSiliconRuntimeVerified: true,
            activeLoraSkillsCount: 2
        ),
        onboardingState: .allCompleted,
        computeTelemetry: ComputeVelocityTelemetry(
            decodeTokensPerSec: 46.8,
            ttftMilliseconds: 36.1,
            activePlanes: [.cpuSimd, .gpuShader, .unifiedMemoryFabric],
            amplificationFactor: 2.9
        ),
        latentTelemetry: LatentMechanisticTelemetry(
            recurrentLoopDepth: 3,
            maxRecurrentLoops: 4,
            latentConvergenceResidual: 0.022,
            activeOrthogonalLoraSubspaces: 4,
            maxPairwiseCosineOverlap: 0.019,
            latentRankSummary: "d=2048 · r=16×3"
        )
    )

    public static let breachCappedQuarantine = SovereignJourneyPreset(
        presetId: "breach_capped_quarantine",
        label: "Breach Cap <=Lv.3",
        milestones: SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            burnablePersonaActive: true,
            passkeyVaultBound: true,
            modelDoctorTenAxisVerified: true,
            loraVaultEncrypted: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 4,
            fullSiliconRuntimeVerified: true,
            hardwarePeripheralsLinkedCount: 2,
            activeLoraSkillsCount: 4,
            selfEvolutionCycleVerified: true,
            unconsentedEgressBytes: 128,
            unboxedQuarantinedModel: true
        ),
        onboardingState: .allCompleted,
        computeTelemetry: ComputeVelocityTelemetry(
            decodeTokensPerSec: 19.5,
            ttftMilliseconds: 88.0,
            activePlanes: [.cpuSimd],
            amplificationFactor: 1.0
        ),
        latentTelemetry: LatentMechanisticTelemetry(
            recurrentLoopDepth: 1,
            maxRecurrentLoops: 2,
            latentConvergenceResidual: 0.091,
            activeOrthogonalLoraSubspaces: 0,
            maxPairwiseCosineOverlap: 0.140,
            latentRankSummary: "Clamped · Breach Containment"
        )
    )

    public static let selfSingularityMaster = SovereignJourneyPreset(
        presetId: "self_singularity_master",
        label: "Lv.7 Self-Singularity",
        milestones: SovereigntyMilestones(
            zeroCloudBubbleSealed: true,
            pqIdentitySealed: true,
            burnablePersonaActive: true,
            passkeyVaultBound: true,
            modelDoctorTenAxisVerified: true,
            loraVaultEncrypted: true,
            firstMicroAppSpoken: true,
            liveUiSculptedCount: 4,
            fullSiliconRuntimeVerified: true,
            hardwarePeripheralsLinkedCount: 2,
            activeLoraSkillsCount: 4,
            selfEvolutionCycleVerified: true,
            unconsentedEgressBytes: 0,
            unboxedQuarantinedModel: false,
            idleDaysSinceLastSession: 42
        ),
        onboardingState: .allCompleted,
        computeTelemetry: ComputeVelocityTelemetry(
            decodeTokensPerSec: 54.8,
            ttftMilliseconds: 29.4,
            activePlanes: SiliconComputePlane.allCases,
            amplificationFactor: 3.8
        ),
        latentTelemetry: LatentMechanisticTelemetry(
            recurrentLoopDepth: 4,
            maxRecurrentLoops: 4,
            latentConvergenceResidual: 0.011,
            activeOrthogonalLoraSubspaces: 12,
            maxPairwiseCosineOverlap: 0.007,
            latentRankSummary: "d=2048 · r=16×4 Orthogonal"
        )
    )

    public static let builtInPresets: [SovereignJourneyPreset] = [
        freshAwakenedGuest,
        sealedKeyholder,
        fullSiliconNavigator,
        breachCappedQuarantine,
        selfSingularityMaster,
    ]
}

// MARK: - 6. Ceremonial FoxWaxSealView & Dual-Ring Sovereignty Meter (SwiftUI)

/// Ceremonial rank emblem integrating `FoxWaxSealStampView` with honest breach-lock refusal semantics.
public struct FoxWaxSealView: View {
    public let milestones: SovereigntyMilestones
    public let size: CGFloat
    public let onStamp: (() -> Void)?

    public init(
        milestones: SovereigntyMilestones,
        size: CGFloat = 60,
        onStamp: (() -> Void)? = nil
    ) {
        self.milestones = milestones
        self.size = max(44, size)
        self.onStamp = onStamp
    }

    public var sealState: FoxWaxSealState {
        if milestones.hasHonestBreach {
            return .refusalBlocked
        }
        return milestones.pqIdentitySealed ? .sealedVerified : .idleBreathing
    }

    public var sealPalette: FoxWaxSealPalette {
        if milestones.hasHonestBreach {
            return .crimsonClassic
        }
        return milestones.derivedRank.ceremonialSealPalette
    }

    public var body: some View {
        VStack(spacing: 4) {
            FoxWaxSealStampView(
                state: sealState,
                palette: sealPalette,
                size: size,
                onStamp: onStamp
            )
            Text(milestones.hasHonestBreach ? "LV.\(milestones.derivedRank.level) CAP" : "LV.\(milestones.derivedRank.level)")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(
                    milestones.hasHonestBreach
                        ? HexColor.parse(SovereigntyMilestones.breachAccentHex, fallback: .steelCobaltFallback).swiftUIColor
                        : milestones.derivedRank.accentColor
                )
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Ceremonial Fox Wax Seal, \(milestones.derivedRank.displayName), \(sealState.accessibilitySummary)")
        .accessibilityIdentifier("singularity_fox_wax_seal_badge")
    }
}

/// Dual concentric ring meter rendering **Privacy Shield (`0–100`) × Builder Agency (`0–100`)**.
public struct DualRingSovereigntyMeterView: View {
    public let milestones: SovereigntyMilestones

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(milestones: SovereigntyMilestones) {
        self.milestones = milestones
    }

    public var outerPrivacyColor: Color {
        if milestones.hasHonestBreach {
            return SelfwarePalette.statusBlocked
        }
        if milestones.isGreenPrivacyShieldEarned {
            return SelfwarePalette.statusVerified
        }
        return SelfwarePalette.chromeAccentInk
    }

    public var innerAgencyColor: Color {
        SelfwarePalette.adaptive(
            light: HexColor(red: 0.706, green: 0.325, blue: 0.035, hex: "#B45309"),
            dark: HexColor(red: 0.984, green: 0.749, blue: 0.141, hex: "#FBBF24")
        )
    }

    public var outerTrackColor: Color {
        SelfwareVisualPolishTokens.dualRingOuterTrack
    }

    public var innerTrackColor: Color {
        SelfwareVisualPolishTokens.dualRingInnerTrack
    }

    public var body: some View {
        let pFrac = Double(milestones.privacyScore) / 100.0
        let cFrac = Double(milestones.capabilityScore) / 100.0

        HStack(spacing: 16) {
            Canvas { ctx, size in
                let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
                let outerR = min(size.width, size.height) * 0.43
                let innerR = min(size.width, size.height) * 0.29

                func arcPath(radius: CGFloat, fraction: Double) -> Path {
                    var path = Path()
                    let start = Angle.degrees(-90)
                    let end = Angle.degrees(-90 + 360.0 * min(1.0, max(0.0, fraction)))
                    path.addArc(center: center, radius: radius, startAngle: start, endAngle: end, clockwise: false)
                    return path
                }

                ctx.stroke(arcPath(radius: outerR, fraction: 1.0), with: .color(outerTrackColor), style: StrokeStyle(lineWidth: 7.5, lineCap: .round))
                if pFrac > 0 {
                    ctx.stroke(arcPath(radius: outerR, fraction: pFrac), with: .color(outerPrivacyColor), style: StrokeStyle(lineWidth: 7.5, lineCap: .round))
                }
                ctx.stroke(arcPath(radius: innerR, fraction: 1.0), with: .color(innerTrackColor), style: StrokeStyle(lineWidth: 6.5, lineCap: .round))
                if cFrac > 0 {
                    ctx.stroke(arcPath(radius: innerR, fraction: cFrac), with: .color(innerAgencyColor), style: StrokeStyle(lineWidth: 6.5, lineCap: .round))
                }
            }
            .frame(width: 88, height: 88)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.28), value: milestones.privacyScore)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.28), value: milestones.capabilityScore)
            .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Circle().fill(outerPrivacyColor).frame(width: 8, height: 8)
                    Text("Privacy Shield: \(milestones.privacyScore)/100")
                        .font(.subheadline.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                HStack(spacing: 6) {
                    Circle().fill(innerAgencyColor).frame(width: 8, height: 8)
                    Text("Builder Agency: \(milestones.capabilityScore)/100")
                        .font(.subheadline.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                Text(milestones.hasHonestBreach ? "Honest Breach Cap: <=40 Privacy · <=Lv.3" : "Zero Streak Decay · \(milestones.idleDaysSinceLastSession)d Idle Safe")
                    .font(.caption2.monospaced())
                    .foregroundStyle(milestones.hasHonestBreach ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textSecondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Dual Sovereignty Meter. Privacy Shield \(milestones.privacyScore) of 100. Builder Agency \(milestones.capabilityScore) of 100.")
        .accessibilityValue(milestones.isGreenPrivacyShieldEarned ? "100 percent green verified privacy shield" : (milestones.hasHonestBreach ? "Capped due to active breach" : "In progress"))
        .accessibilityIdentifier("singularity_dual_ring_meter")
    }
}

// MARK: - 7. Native SwiftUI Sheet (`SovereignSingularityJourneySheet`)

/// Native SwiftUI "Self-Singularity & Privacy Onboarding Journey" sheet.
public struct SovereignSingularityJourneySheet: View {
    public let availablePresets: [SovereignJourneyPreset]
    public let allowSandboxToggleInProduction: Bool
    public let coreClient: SelfwareSubstrateClient?
    public let latestDoctorReportProvider: (() -> SovereignModelDoctorReport?)?
    public let onExecuteStepAction: ((FirstBreathOnboardingStep) async -> FirstBreathVerificationReceipts?)?
    public let onVerifyQuest: ((UnlockQuestKind) async -> Bool)?
    public let onMilestonesChanged: ((SovereigntyMilestones) -> Void)?
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.colorScheme) private var colorScheme

    @State private var isPreviewSandbox: Bool
    @State private var activePresetId: String
    @State private var baseMilestones: SovereigntyMilestones
    @State private var activeMilestones: SovereigntyMilestones
    @State private var onboardingState: FirstBreathOnboardingState
    @State private var computeTelemetry: ComputeVelocityTelemetry
    @State private var latentTelemetry: LatentMechanisticTelemetry
    @State private var selectedProofDomain: SovereignCryptoProofDomain = .zeroByteLedger
    @State private var isStepActionInFlight: Bool = false
    @State private var isQuestVerificationInFlight: Bool = false
    @State private var lastQuestVerificationNotice: String? = nil

    public init(
        initialPreset: SovereignJourneyPreset = .productionUnmeasuredInitial,
        isPreviewSandbox: Bool = false,
        allowSandboxToggleInProduction: Bool = false,
        availablePresets: [SovereignJourneyPreset] = SovereignJourneyPreset.builtInPresets,
        coreClient: SelfwareSubstrateClient? = nil,
        latestDoctorReportProvider: (() -> SovereignModelDoctorReport?)? = nil,
        onExecuteStepAction: ((FirstBreathOnboardingStep) async -> FirstBreathVerificationReceipts?)? = nil,
        onVerifyQuest: ((UnlockQuestKind) async -> Bool)? = nil,
        onMilestonesChanged: ((SovereigntyMilestones) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let presets = availablePresets.isEmpty ? SovereignJourneyPreset.builtInPresets : availablePresets
        self.availablePresets = presets
        self.allowSandboxToggleInProduction = allowSandboxToggleInProduction
        self.coreClient = coreClient
        self.latestDoctorReportProvider = latestDoctorReportProvider
        self.onExecuteStepAction = onExecuteStepAction
        self.onVerifyQuest = onVerifyQuest
        self.onMilestonesChanged = onMilestonesChanged
        self.onClose = onClose
        // B-P2-11: Simulated presets NEVER bypass the production evidence gate when `isPreviewSandbox == false`.
        let effectivePreset = isPreviewSandbox ? initialPreset : .productionUnmeasuredInitial
        let initialOnboarding = effectivePreset.onboardingState.withPreviewSandbox(isPreviewSandbox)
        self._isPreviewSandbox = State(initialValue: isPreviewSandbox)
        self._activePresetId = State(initialValue: effectivePreset.presetId)
        self._baseMilestones = State(initialValue: effectivePreset.milestones)
        self._onboardingState = State(initialValue: initialOnboarding)
        self._activeMilestones = State(initialValue: initialOnboarding.applying(to: effectivePreset.milestones))
        self._computeTelemetry = State(initialValue: effectivePreset.computeTelemetry)
        self._latentTelemetry = State(initialValue: effectivePreset.latentTelemetry)
    }

    public var body: some View {
        let rank = activeMilestones.derivedRank
        let isA11ySize = dynamicTypeSize.isAccessibilitySize

        VStack(spacing: 0) {
            headerBar(rank: rank)
            Divider().background(SelfwarePalette.hairline)
            if isPreviewSandbox {
                presetSelectorStrip
                Divider().background(SelfwarePalette.hairline)
            }

            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 16) {
                    ceremonialRankHeroCard(rank: rank)
                    firstBreathOnboardingCard
                    definingSelfSingularityThreePillarDeck(rank: rank, isA11ySize: isA11ySize)
                    cryptoProofPillsCard
                    nextBestUnlockQuestsSection
                }
                .padding(16)
                .frame(maxWidth: 720)
                .frame(maxWidth: .infinity)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("singularity_journey_sheet")
    }

    private func headerBar(rank: SingularityRank) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Self-Singularity & Privacy Journey")
                    .font(.headline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(rank.displayName) · Privacy \(activeMilestones.privacyScore)/100 · Agency \(activeMilestones.capabilityScore)/100"))
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            if isPreviewSandbox {
                HonestStatusBadge("PREVIEW SANDBOX · SIMULATED", level: .partial)
                    .accessibilityIdentifier("singularity_preview_sandbox_badge")
            }
            if allowSandboxToggleInProduction || isPreviewSandbox {
                Button {
                    let nextPreview = !isPreviewSandbox
                    isPreviewSandbox = nextPreview
                    if !nextPreview {
                        activePresetId = SovereignJourneyPreset.productionUnmeasuredInitial.presetId
                        baseMilestones = SovereigntyMilestones()
                        onboardingState = .initial
                        computeTelemetry = .unmeasured
                        latentTelemetry = .unmeasured
                    } else {
                        onboardingState = onboardingState.withPreviewSandbox(true)
                    }
                    activeMilestones = onboardingState.applying(to: baseMilestones)
                    lastQuestVerificationNotice = nil
                } label: {
                    Text(isPreviewSandbox ? "Exit Preview" : "Preview Sandbox")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 10)
                        .frame(minWidth: 44, minHeight: 36)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(Capsule().strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("singularity_preview_sandbox_toggle")
            }

            HonestStatusBadge(
                activeMilestones.hasHonestBreach
                    ? "BREACH CAP <=LV.3"
                    : (activeMilestones.isGreenPrivacyShieldEarned && !isPreviewSandbox ? "100% SHIELD" : "LV.\(rank.level)"),
                level: activeMilestones.hasHonestBreach
                    ? .blocked
                    : (activeMilestones.isGreenPrivacyShieldEarned && !isPreviewSandbox ? .verified : .info)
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
                .accessibilityLabel("Close Self-Singularity Journey sheet")
                .accessibilityIdentifier("singularity_journey_close_button")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var presetSelectorStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(availablePresets) { preset in
                    let selected = preset.presetId == activePresetId
                    let selectedFg = Color.contrastingForeground(forAccentHex: nil, colorScheme: colorScheme)
                    Button {
                        guard isPreviewSandbox else { return }
                        activePresetId = preset.presetId
                        baseMilestones = preset.milestones
                        onboardingState = preset.onboardingState.withPreviewSandbox(true)
                        activeMilestones = onboardingState.applying(to: preset.milestones)
                        computeTelemetry = preset.computeTelemetry
                        latentTelemetry = preset.latentTelemetry
                    } label: {
                        Text(preset.label)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(selected ? selectedFg : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.panel)
                            .overlay(Capsule().strokeBorder(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.hairline, lineWidth: 1.0))
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("singularity_preset_\(preset.presetId)")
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

    private func ceremonialRankHeroCard(rank: SingularityRank) -> some View {
        let breached = activeMilestones.hasHonestBreach
        let bg = breached ? HexColor.parse(SovereigntyMilestones.breachSurfaceHex, fallback: .steelCobaltFallback).swiftUIColor : rank.surfaceColor
        let ink = breached ? HexColor.parse(SovereigntyMilestones.breachInkHex, fallback: .steelCobaltFallback).swiftUIColor : rank.inkColor
        let muted = breached ? HexColor.parse(SovereigntyMilestones.breachMutedHex, fallback: .steelCobaltFallback).swiftUIColor : rank.mutedColor
        let accent = breached ? HexColor.parse(SovereigntyMilestones.breachAccentHex, fallback: .steelCobaltFallback).swiftUIColor : rank.accentColor

        return VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .center, spacing: 14) {
                FoxWaxSealView(milestones: activeMilestones, size: 60) {
                    guard isPreviewSandbox else { return }
                    triggerHaptic()
                    let updated = activeMilestones.applyingQuest(.stampPqFoxSeal)
                    baseMilestones = updated
                    activeMilestones = onboardingState.applying(to: updated)
                    onMilestonesChanged?(activeMilestones)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(rank.displayName)
                        .font(.title3.weight(.bold))
                        .foregroundStyle(ink)
                        .accessibilityAddTraits(.isHeader)
                    Text(breached ? "Privacy Shield capped <= 40 & Rank <= Lv.3 until egress/sandbox recovery." : rank.ceremonialMotto)
                        .font(.caption)
                        .foregroundStyle(muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            DualRingSovereigntyMeterView(milestones: activeMilestones)
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0)
                )
                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(bg)
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(accent.opacity(0.48), lineWidth: 1.4))
        .accessibilityIdentifier("singularity_rank_hero_\(rank.wireId)")
    }

    private var firstBreathOnboardingCard: some View {
        let step = onboardingState.activeStep
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("First-Breath 60s Calm Setup")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge(
                    onboardingState.isFlowFinished ? "\(onboardingState.completedCount)/3 DONE" : step.proofBadgeLabel,
                    level: onboardingState.completedCount == 3 ? .verified : .info
                )
            }

            HStack(spacing: 8) {
                ForEach(FirstBreathOnboardingStep.allCases) { item in
                    let outcome = onboardingState.outcome(for: item)
                    let fill: Color = outcome == .completed
                        ? SelfwarePalette.statusVerified
                        : (outcome == .skipped ? SelfwarePalette.statusPartial.opacity(0.45) : (item == step && !onboardingState.isFlowFinished ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline))
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(fill)
                        .frame(height: 6)
                }
            }

            if onboardingState.isFlowFinished {
                Text("Calm setup complete (\(onboardingState.completedCount) sealed, \(onboardingState.skippedCount) skipped). You can undo any step in one tap.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                Text(step.title)
                    .font(.callout.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: step.calmSubtitle))
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let blockedReason = onboardingState.lastBlockedStepReason, !isPreviewSandbox {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: blockedReason))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("singularity_onboarding_blocked_reason")
            }

            HStack(spacing: 10) {
                if !onboardingState.isFlowFinished {
                    Button {
                        triggerHaptic()
                        if isPreviewSandbox {
                            onboardingState = onboardingState.completingCurrentStep()
                            activeMilestones = onboardingState.applying(to: baseMilestones)
                            onMilestonesChanged?(activeMilestones)
                        } else if onExecuteStepAction != nil || (onboardingState.activeStep == .stampYourFoxWaxSeal && coreClient != nil) {
                            let targetStep = onboardingState.activeStep
                            let clientForOffMainPq = coreClient
                            isStepActionInFlight = true
                            Task { @MainActor in
                                var verifiedReceipts = await onExecuteStepAction?(targetStep)
                                if targetStep == .stampYourFoxWaxSeal,
                                   verifiedReceipts?.satisfiesRequirement(for: .stampYourFoxWaxSeal) != true,
                                   let clientForOffMainPq
                                {
                                    if let pqReceipts = await SovereignOnboardingPqVerifier.buildFirstBreathPqStepReceiptsOffMain(
                                        using: clientForOffMainPq
                                    ) {
                                        verifiedReceipts = verifiedReceipts.map { $0.merging(pqReceipts) } ?? pqReceipts
                                    }
                                }
                                onboardingState = onboardingState.completingCurrentStep(with: verifiedReceipts)
                                activeMilestones = onboardingState.applying(to: baseMilestones)
                                onMilestonesChanged?(activeMilestones)
                                isStepActionInFlight = false
                            }
                        } else {
                            onboardingState = onboardingState.completingCurrentStep(with: nil)
                            activeMilestones = onboardingState.applying(to: baseMilestones)
                        }
                    } label: {
                        Text(isStepActionInFlight ? "Verifying Receipt…" : step.primaryActionLabel)
                            .font(.caption.weight(.bold))
                            .foregroundStyle(colorScheme == .dark ? SelfwarePalette.inkOnLightFill : Color.white)
                            .padding(.horizontal, 12)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(SelfwarePalette.statusVerified)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .disabled(isStepActionInFlight)
                    .accessibilityIdentifier("singularity_onboarding_complete_btn")

                    Button {
                        triggerHaptic()
                        onboardingState = onboardingState.skippingCurrentStep()
                        activeMilestones = onboardingState.applying(to: baseMilestones)
                        onMilestonesChanged?(activeMilestones)
                    } label: {
                        Text("Skip")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 14)
                            .frame(minWidth: 64, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(SelfwareVisualPolishTokens.disabledBorder, lineWidth: 1.1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("singularity_onboarding_skip_btn")
                }

                Button {
                    triggerHaptic()
                    onboardingState = onboardingState.undoingLastAction()
                    activeMilestones = onboardingState.applying(to: baseMilestones)
                    onMilestonesChanged?(activeMilestones)
                } label: {
                    Text("Undo")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(
                            onboardingState.canUndo
                                ? SelfwarePalette.chromeAccentInk
                                : SelfwareVisualPolishTokens.disabledLabel
                        )
                        .padding(.horizontal, 14)
                        .frame(minWidth: 64, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    onboardingState.canUndo
                                        ? SelfwarePalette.chromeAccent
                                        : SelfwareVisualPolishTokens.disabledBorder,
                                    lineWidth: 1.15
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!onboardingState.canUndo)
                .accessibilityIdentifier("singularity_onboarding_undo_btn")
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("singularity_first_breath_card")
    }

    private func definingSelfSingularityThreePillarDeck(rank: SingularityRank, isA11ySize: Bool) -> some View {
        let achieved = AchievedCapabilityUnlock.verifiedUnlocks(for: activeMilestones)
        let crownVerified = rank == .definingSelfSingularity &&
            !activeMilestones.hasHonestBreach &&
            computeTelemetry.isFourPlaneAmplified &&
            latentTelemetry.isLatentConverged &&
            latentTelemetry.isOrthogonalSubspaceVerified

        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Defining Self-Singularity · 3-Pillar Compute")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge(
                    crownVerified ? "LV.7 VERIFIED" : "\(achieved.count)/8 UNLOCKS",
                    level: activeMilestones.hasHonestBreach ? .blocked : (crownVerified ? .verified : .info)
                )
            }

            pillarRowCard(
                tagId: "singularity_pillar_capability_unlocks",
                title: "1. Verified Achieved Capability Unlocks",
                metricLine: "\(achieved.count)/\(AchievedCapabilityUnlock.allCases.count) Verified · \(achieved.isEmpty ? "Ready to unlock" : achieved.map(\.shortLabel).joined(separator: " · "))"
            )

            pillarRowCard(
                tagId: "singularity_pillar_compute_speed",
                title: "2. Compute & Speed of Compute (4-Plane Silicon)",
                metricLine: "\(computeTelemetry.velocitySummary) · [\(computeTelemetry.activePlanes.map(\.shortCode).joined(separator: " + "))]"
            )

            pillarRowCard(
                tagId: "singularity_pillar_latent_mechanistic",
                title: "3. Multidimensional Latent-Space Mechanistic Compute",
                metricLine: "\(latentTelemetry.mechanisticSummary) · \(latentTelemetry.latentRankSummary)"
            )
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("singularity_mechanistic_compute_card")
    }

    private func pillarRowCard(tagId: String, title: String, metricLine: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
            Text(SelfwareBiDi.isolateTechnicalTokens(in: metricLine))
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(tagId)
    }

    private var cryptoProofPillsCard: some View {
        let receipt = CryptoProofReceipt.evaluate(domain: selectedProofDomain, milestones: activeMilestones)
        return VStack(alignment: .leading, spacing: 10) {
            Text("Tap-to-Verify Cryptographic Proofs")
                .font(.subheadline.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .accessibilityAddTraits(.isHeader)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(SovereignCryptoProofDomain.allCases) { domain in
                        let r = CryptoProofReceipt.evaluate(domain: domain, milestones: activeMilestones)
                        let isSelected = domain == selectedProofDomain
                        let tint: Color = r.status == .verified
                            ? SelfwarePalette.statusVerified
                            : (r.status == .breachBlocked ? SelfwarePalette.statusBlocked : SelfwarePalette.chromeAccent)
                        Button {
                            triggerHaptic()
                            selectedProofDomain = domain
                        } label: {
                            HStack(spacing: 6) {
                                Circle().fill(tint).frame(width: 7, height: 7)
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: domain.pillLabel))
                                    .font(.caption.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                            }
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(isSelected ? tint.opacity(0.16) : SelfwarePalette.panelAlt)
                            .overlay(Capsule().strokeBorder(isSelected ? tint : SelfwarePalette.hairline, lineWidth: isSelected ? 1.4 : 1.0))
                            .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("\(domain.pillLabel), \(r.status.shortBadge)")
                        .accessibilityIdentifier("singularity_proof_pill_\(domain.wireId)")
                    }
                }
                .padding(.trailing, 34)
            }
            .overlay(alignment: .trailing) {
                SelfwareHorizontalRailScrollCue(surfaceColor: SelfwarePalette.panel)
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(receipt.domain.cryptographicSpec)
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    HonestStatusBadge(receipt.status.shortBadge, level: honestLevel(for: receipt.status))
                }
                Text(SelfwareBiDi.isolateTechnicalTokens(in: "Witness: \(receipt.witnessToken)"))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: receipt.plainExplanation))
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("singularity_proof_inspector")
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("singularity_crypto_proofs_card")
    }

    private var nextBestUnlockQuestsSection: some View {
        let liveDoctorReport = isPreviewSandbox ? nil : latestDoctorReportProvider?()
        let quests = NextBestUnlockRecommender.recommend(
            for: activeMilestones,
            latestDoctorReport: liveDoctorReport
        )
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Next-Best Unlocks (\(quests.count) Calm Steps)")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Text("1..3 Progressive")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }

            if let notice = lastQuestVerificationNotice {
                Text(notice)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .accessibilityIdentifier("singularity_quest_verification_notice")
            }

            ForEach(quests) { quest in
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text(quest.axisBadge)
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        Spacer()
                        Text(quest.pointsGainLabel)
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                    }
                    Text(quest.title)
                        .font(.callout.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: quest.guidanceText))
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)

                    let hasOffMainPqVerifier = (quest.kind == .stampPqFoxSeal && coreClient != nil)
                    let canInvokeQuest = isPreviewSandbox || ((onVerifyQuest != nil || hasOffMainPqVerifier) && !isQuestVerificationInFlight)
                    Button {
                        if isPreviewSandbox {
                            triggerHaptic()
                            baseMilestones = activeMilestones.applyingQuest(quest.kind)
                            activeMilestones = onboardingState.applying(to: baseMilestones)
                            onMilestonesChanged?(activeMilestones)
                            return
                        }
                        guard (onVerifyQuest != nil || hasOffMainPqVerifier), !isQuestVerificationInFlight else { return }
                        let clientForOffMainPq = coreClient
                        isQuestVerificationInFlight = true
                        lastQuestVerificationNotice = nil
                        Task { @MainActor in
                            var verified = false
                            if let onVerifyQuest {
                                verified = await onVerifyQuest(quest.kind)
                            }
                            if !verified, quest.kind == .stampPqFoxSeal, let clientForOffMainPq {
                                verified = await SovereignOnboardingPqVerifier.verifyPqSealQuestOffMain(
                                    using: clientForOffMainPq
                                )
                            }
                            isQuestVerificationInFlight = false
                            if verified {
                                triggerHaptic()
                                baseMilestones = activeMilestones.applyingQuest(quest.kind)
                                activeMilestones = onboardingState.applying(to: baseMilestones)
                                if quest.kind == .verifyTenAxisDoctor {
                                    let postDoctor = latestDoctorReportProvider?()
                                    lastQuestVerificationNotice = postDoctor?.onboardingVerificationBadgeLabel
                                        ?? "Live FFI Model Doctor Probe Verified (0 Failed Axes, Live Receipt Attached)"
                                } else {
                                    lastQuestVerificationNotice = "Verified \(quest.title) from live receipts."
                                }
                                onMilestonesChanged?(activeMilestones)
                            } else {
                                lastQuestVerificationNotice = "Live receipt not yet satisfied for \(quest.title)."
                            }
                        }
                    } label: {
                        Text(
                            isPreviewSandbox
                                ? "\(quest.ctaTitle) (Preview)"
                                : ((onVerifyQuest != nil || hasOffMainPqVerifier) ? "Verify \(quest.ctaTitle)" : "Verified via Live Controls")
                        )
                        .font(.caption.weight(.bold))
                        .foregroundStyle(canInvokeQuest ? SelfwarePalette.textPrimary : SelfwareVisualPolishTokens.disabledLabel)
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(
                                    canInvokeQuest ? SelfwarePalette.chromeAccent.opacity(0.45) : SelfwareVisualPolishTokens.disabledBorder,
                                    lineWidth: 1.1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .disabled(!canInvokeQuest)
                    .accessibilityIdentifier("singularity_quest_action_\(quest.id)")
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panel)
                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1.0))
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("singularity_quest_card_\(quest.id)")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("singularity_next_unlocks_section")
    }

    private func honestLevel(for status: CryptoProofStatus) -> HonestStatusBadge.Level {
        switch status {
        case .verified: return .verified
        case .pendingSetup: return .info
        case .breachBlocked: return .blocked
        }
    }

    private func triggerHaptic() {
        #if os(iOS) && canImport(UIKit)
        let generator = UIImpactFeedbackGenerator(style: .light)
        generator.impactOccurred()
        #endif
    }
}
