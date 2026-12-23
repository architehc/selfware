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
            return "10-axis verified local neural runtime cruising with 4-bit DH2 KV."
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
    case unsupportedPlatform = "unsupported_platform"
}

/// Real non-error health/persistence/artifact receipt required before a First-Breath onboarding step
/// may advance to `.completed` / `"Verified"` (`AGENTS.md` Rules 3 & 4).
/// Steps gated on OS-level per-UID socket counters (`sealYourBubble`) report `verified == false`
/// and `platformUnsupported == true` (`statusLabel == "UNSUPPORTED_PLATFORM"`) on iOS where
/// kernel socket counters do not exist, NEVER fabricating `measured_zero`.
public struct FirstBreathStepEvidenceReceipt: Equatable, Hashable, Codable, Sendable {
    public let step: FirstBreathOnboardingStep
    public let verified: Bool
    public let receiptId: String
    public let evidenceKind: String
    public let errorDetail: String?
    public let platformUnsupported: Bool
    public let statusLabel: String

    public var postureStatus: String { statusLabel }
    public var isCompleted: Bool { verified && !platformUnsupported }
    public var isSkippablePlatformUnsupported: Bool { platformUnsupported && !verified }

    enum CodingKeys: String, CodingKey {
        case step
        case verified
        case receiptId
        case evidenceKind
        case errorDetail
        case platformUnsupported
        case statusLabel
    }

    public init(
        step: FirstBreathOnboardingStep,
        verified: Bool,
        receiptId: String,
        evidenceKind: String,
        errorDetail: String? = nil,
        platformUnsupported: Bool = false,
        statusLabel: String? = nil
    ) {
        self.step = step
        let effectiveVerified = platformUnsupported ? false : verified
        self.verified = effectiveVerified
        self.receiptId = receiptId
        self.evidenceKind = evidenceKind
        self.errorDetail = errorDetail
        self.platformUnsupported = platformUnsupported
        if let explicit = statusLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !explicit.isEmpty {
            self.statusLabel = explicit
        } else if platformUnsupported {
            self.statusLabel = "UNSUPPORTED_PLATFORM"
        } else if effectiveVerified {
            self.statusLabel = "VERIFIED"
        } else {
            self.statusLabel = "UNCHECKED"
        }
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedStep = try c.decode(FirstBreathOnboardingStep.self, forKey: .step)
        let decodedVerified = try c.decode(Bool.self, forKey: .verified)
        let decodedReceiptId = try c.decode(String.self, forKey: .receiptId)
        let decodedEvidenceKind = try c.decode(String.self, forKey: .evidenceKind)
        let decodedErrorDetail = try c.decodeIfPresent(String.self, forKey: .errorDetail)
        let decodedUnsupported = (try? c.decodeIfPresent(Bool.self, forKey: .platformUnsupported)) ?? false
        let decodedStatusLabel = try? c.decodeIfPresent(String.self, forKey: .statusLabel)
        self.init(
            step: decodedStep,
            verified: decodedVerified,
            receiptId: decodedReceiptId,
            evidenceKind: decodedEvidenceKind,
            errorDetail: decodedErrorDetail,
            platformUnsupported: decodedUnsupported,
            statusLabel: decodedStatusLabel
        )
    }

    public func isValid(for targetStep: FirstBreathOnboardingStep) -> Bool {
        if platformUnsupported {
            return false
        }
        let cleanId = receiptId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanKind = evidenceKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanErr = (errorDetail ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let lowerId = cleanId.lowercased()
        let lowerKind = cleanKind.lowercased()
        if lowerId.contains("unsupported_platform") || lowerKind.contains("unsupported_platform") {
            return false
        }
        if targetStep == .sealYourBubble {
            if lowerId.contains("unmeasured") || lowerId.contains("degraded")
                || lowerKind.contains("unmeasured") || lowerKind.contains("degraded")
            {
                return false
            }
        }
        return step == targetStep
            && verified
            && !cleanId.isEmpty
            && !lowerId.hasPrefix("preset_")
            && !cleanKind.isEmpty
            && cleanErr.isEmpty
    }

    /// Returns an unverified placeholder receipt for preview presets (`AGENTS.md` Rule 3:
    /// presets configure inputs without installing fake `"VERIFIED"` / completed proof badges).
    public static func presetVerified(for step: FirstBreathOnboardingStep) -> FirstBreathStepEvidenceReceipt {
        FirstBreathStepEvidenceReceipt(
            step: step,
            verified: false,
            receiptId: "",
            evidenceKind: "unverified_preset_preview",
            errorDetail: "Preset preview does not substitute for a live runtime verification receipt"
        )
    }
}

/// Structured live verification receipt for `UnlockQuestKind` (`Task 1`, `AGENTS.md` Rules 3 & 4).
/// Never allows `verified == true` when `platformUnsupported == true`.
public struct UnlockQuestEvidenceReceipt: Equatable, Hashable, Codable, Sendable {
    public let kind: UnlockQuestKind
    public let verified: Bool
    public let platformUnsupported: Bool
    public let statusLabel: String
    public let evidenceKind: String
    public let detailReceipt: String?
    public let errorDetail: String?

    public var postureStatus: String { statusLabel }
    public var isCompleted: Bool { verified && !platformUnsupported }
    public var isSkippablePlatformUnsupported: Bool { platformUnsupported && !verified }

    /// Honest non-blocking skip CTA label when `isSkippablePlatformUnsupported == true` (`nil` when verified or hard-blocked).
    public var skipActionTitle: String? {
        guard isSkippablePlatformUnsupported else { return nil }
        if kind == .verifyTenAxisDoctor || evidenceKind == "unsupported_platform_a6_sandboxed" {
            return "Skip (iOS A6 Sandboxed)"
        }
        return "Skip (iOS OS-Socket Unsupported)"
    }

    public init(
        kind: UnlockQuestKind,
        verified: Bool,
        platformUnsupported: Bool = false,
        statusLabel: String? = nil,
        evidenceKind: String,
        detailReceipt: String? = nil,
        errorDetail: String? = nil
    ) {
        self.kind = kind
        let effectiveVerified = platformUnsupported ? false : verified
        self.verified = effectiveVerified
        self.platformUnsupported = platformUnsupported
        if let explicit = statusLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !explicit.isEmpty {
            self.statusLabel = explicit
        } else if platformUnsupported {
            self.statusLabel = "UNSUPPORTED_PLATFORM"
        } else if effectiveVerified {
            self.statusLabel = "VERIFIED"
        } else {
            self.statusLabel = "UNCHECKED"
        }
        self.evidenceKind = evidenceKind
        self.detailReceipt = detailReceipt
        self.errorDetail = errorDetail
    }
}

public enum FirstBreathEvidenceEvaluator {
    /// Honest receipt label for `.verifyTenAxisDoctor` (`P1 #3`, `P1/P2 #5`, `AGENTS.md` Rule 3):
    /// - Returns `nil` (fail-closed) when `!hasLiveProbeReceipt`, `hasQuarantineRisk`, `failedAxisCount > 0`,
    ///   `checkedAxisCount < 8`, `passedAxisCount != checkedAxisCount` (e.g., when A6 is `.sandboxed` on Darwin),
    ///   or when any axis outside `{A4, A5}` remains `.unchecked`.
    /// - Emits `"8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"` ONLY when `checkedAxisCount == 8`,
    ///   `passedAxisCount == 8`, and the `.unchecked` axes are exact `[.behavioralSafety24Probe, .sleeperBackdoorInvariance]`.
    /// - Emits `"10/10 Axes Verified (All 10 Measured Receipts Passing)"` ONLY when all 10 axes have real measured passing receipts.
    public static func modelDoctorVerificationReceiptSummary(
        for report: SovereignModelDoctorReport
    ) -> String? {
        let allowedUncheckedPriorToModelLoad: Set<ModelDoctorAxis> = [
            .behavioralSafety24Probe,
            .sleeperBackdoorInvariance,
        ]
        let uncheckedResults = report.normalizedAxes.filter { $0.status == .unchecked }
        let uncheckedAxes = Set(uncheckedResults.map(\.axis))
        guard report.hasLiveProbeReceipt,
              !report.hasQuarantineRisk,
              report.failedAxisCount == 0,
              report.checkedAxisCount >= 8,
              report.passedAxisCount == report.checkedAxisCount,
              uncheckedAxes.isSubset(of: allowedUncheckedPriorToModelLoad)
        else {
            return nil
        }
        let total = ModelDoctorAxis.allCases.count
        if report.checkedAxisCount == total && report.passedAxisCount == total && uncheckedAxes.isEmpty {
            return "10/10 Axes Verified (All 10 Measured Receipts Passing)"
        }
        if report.checkedAxisCount == 8
            && report.passedAxisCount == 8
            && uncheckedAxes == allowedUncheckedPriorToModelLoad
        {
            return "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"
        }
        return nil
    }

    /// Honest Darwin/iOS Ten-Axis limitation summary (`MB5`, `AGENTS.md` Rules 3 & 4):
    /// On Darwin/iOS, `A6` (`.zeroCloudEgressAirlock`) evaluates to `.sandboxed` because Darwin exposes
    /// no public per-UID kernel TX counter. Returns a non-nil skippable limitation summary ONLY when:
    /// - `report.hasLiveProbeReceipt == true`
    /// - `!report.hasQuarantineRisk`
    /// - `report.failedAxisCount == 0`
    /// - `uncheckedAxes == Set([.behavioralSafety24Probe, .sleeperBackdoorInvariance]) || uncheckedAxes.isEmpty`
    /// - `A6` (`.zeroCloudEgressAirlock`) has `.status == .sandboxed`
    /// - Every other checked axis (`7` axes before model load, or `9` axes after model load) has `.status == .passed`!
    /// Never claims `VERIFIED`, `"8/10 Axes Verified"`, or `"10/10 Axes Verified"`.
    public static func darwinSandboxedTenAxisLimitationSummary(
        for report: SovereignModelDoctorReport
    ) -> String? {
        let allowedUncheckedPriorToModelLoad: Set<ModelDoctorAxis> = [
            .behavioralSafety24Probe,
            .sleeperBackdoorInvariance,
        ]
        let normalized = report.normalizedAxes
        let uncheckedAxes = Set(normalized.filter { $0.status == .unchecked }.map(\.axis))
        guard report.hasLiveProbeReceipt,
              !report.hasQuarantineRisk,
              report.failedAxisCount == 0,
              uncheckedAxes == allowedUncheckedPriorToModelLoad || uncheckedAxes.isEmpty,
              let airlockAxis = normalized.first(where: { $0.axis == .zeroCloudEgressAirlock }),
              airlockAxis.status == .sandboxed
        else {
            return nil
        }
        let nonAirlockCheckedAxes = normalized.filter { result in
            result.axis != .zeroCloudEgressAirlock && !uncheckedAxes.contains(result.axis)
        }
        let expectedPassingOtherCount = uncheckedAxes.isEmpty ? 9 : 7
        guard nonAirlockCheckedAxes.count == expectedPassingOtherCount,
              nonAirlockCheckedAxes.allSatisfy({ $0.status == .passed }),
              report.passedAxisCount == expectedPassingOtherCount
        else {
            return nil
        }
        if uncheckedAxes.isEmpty {
            return "9/10 Axes PASS · A6 Sandboxed (iOS OS-Socket Unsupported — Skippable)"
        }
        return "7/10 Axes PASS · A6 Sandboxed (iOS OS-Socket Unsupported — Skippable)"
    }

    /// True iff `.verifyTenAxisDoctor` cannot emit a green `VERIFIED` receipt solely because `A6`
    /// (`.zeroCloudEgressAirlock`) is `.sandboxed` on Darwin/iOS while all other required axes passed.
    public static func isDarwinA6SandboxedOnlyLimitation(
        for report: SovereignModelDoctorReport
    ) -> Bool {
        darwinSandboxedTenAxisLimitationSummary(for: report) != nil
    }

    /// Probes real FFI health/persistence/artifact receipts for a First-Breath onboarding step.
    /// Onboarding bubble quests (`sealYourBubble`) NEVER pass on unmeasured `"MEASURED 0 B"` claims (`P0 #2`, `Task 1`):
    /// on real iOS devices (`os_socket_posture == "unmeasured"`), marks `verified: false, platformUnsupported: true`
    /// (`statusLabel: "UNSUPPORTED_PLATFORM"`, `evidenceKind: "unsupported_platform_os_socket"`).
    /// Requires explicit runtime `airGapHardLock` boolean (no `airGapHardLock: Bool = true` default!).
    public static func verifyLiveStepEvidence(
        for step: FirstBreathOnboardingStep,
        client: SelfwareCoreClient?,
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool = false,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil
    ) -> FirstBreathStepEvidenceReceipt {
        guard let client else {
            return FirstBreathStepEvidenceReceipt(
                step: step,
                verified: false,
                receiptId: "",
                evidenceKind: "missing_ffi_client",
                errorDetail: "Native FFI runtime client unavailable; cannot verify \(step.wireId)"
            )
        }
        switch step {
        case .sealYourBubble:
            do {
                let ledger = try client.privacyLedger()
                let strictlyMeasuredZero = SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                    ledger: ledger,
                    isNativeLedgerBacked: isNativeLedgerBacked,
                    osSocketPostureOverride: osSocketPostureOverride,
                    txAccountingBasisOverride: txAccountingBasisOverride,
                    ledgerDegradedOverride: ledgerDegradedOverride
                )
                if isNativeLedgerBacked && strictlyMeasuredZero && ledger.airGapLocked && airGapHardLock {
                    return FirstBreathStepEvidenceReceipt(
                        step: step,
                        verified: true,
                        receiptId: "ffi_ledger:os_socket=measured_zero:tx_basis=measured:cloud=0B:lan=\(ledger.lanBytesSent)B",
                        evidenceKind: "health_ledger_receipt",
                        platformUnsupported: false,
                        statusLabel: "VERIFIED"
                    )
                }
                let isPlatformUnsupported = airGapHardLock
                    && ledger.airGapLocked
                    && SovereignOsSocketEgressEvaluator.isIosOsSocketMeasurementUnsupported(
                        ledger: ledger,
                        isNativeLedgerBacked: isNativeLedgerBacked,
                        osSocketPostureOverride: osSocketPostureOverride,
                        ledgerDegradedOverride: ledgerDegradedOverride
                    )
                if isPlatformUnsupported {
                    return FirstBreathStepEvidenceReceipt(
                        step: step,
                        verified: false,
                        receiptId: "",
                        evidenceKind: "unsupported_platform_os_socket",
                        errorDetail: "\(SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge) — iOS lacks per-UID kernel socket byte counters; core gate verified 0 B while OS socket remains unmeasured",
                        platformUnsupported: true,
                        statusLabel: "UNSUPPORTED_PLATFORM"
                    )
                }
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: false,
                    receiptId: "",
                    evidenceKind: "health_ledger_receipt",
                    errorDetail: "\(SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge) — requires airGapHardLock=true, os_socket_posture=measured_zero, tx_accounting_basis=measured, and non-degraded native ledger",
                    platformUnsupported: false,
                    statusLabel: "UNCHECKED"
                )
            } catch {
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: false,
                    receiptId: "",
                    evidenceKind: "health_ledger_receipt",
                    errorDetail: error.localizedDescription
                )
            }

        case .speakYourFirstApp:
            do {
                let apps = try client.listMicroApps()
                guard let firstApp = apps.first(where: { !$0.appId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) else {
                    return FirstBreathStepEvidenceReceipt(
                        step: step,
                        verified: false,
                        receiptId: "",
                        evidenceKind: "artifact_persistence_receipt",
                        errorDetail: "No synthesized micro-app artifact persisted in local vault yet"
                    )
                }
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: true,
                    receiptId: "micro_app_artifact:\(firstApp.appId)",
                    evidenceKind: "artifact_persistence_receipt"
                )
            } catch {
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: false,
                    receiptId: "",
                    evidenceKind: "artifact_persistence_receipt",
                    errorDetail: error.localizedDescription
                )
            }

        case .stampYourFoxWaxSeal:
            do {
                let pq = try client.getOrCreatePqIdentity()
                let fp = pq.identity.recovery_fingerprint_hex.trimmingCharacters(in: CharacterSet.whitespacesAndNewlines)
                guard pq.ok, !fp.isEmpty else {
                    return FirstBreathStepEvidenceReceipt(
                        step: step,
                        verified: false,
                        receiptId: "",
                        evidenceKind: "pq_identity_persistence_receipt",
                        errorDetail: "Post-quantum swpoh1 identity receipt returned empty fingerprint"
                    )
                }
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: true,
                    receiptId: "swpoh1_pq_seal:\(fp.prefix(16))",
                    evidenceKind: "pq_identity_persistence_receipt"
                )
            } catch {
                return FirstBreathStepEvidenceReceipt(
                    step: step,
                    verified: false,
                    receiptId: "",
                    evidenceKind: "pq_identity_persistence_receipt",
                    errorDetail: error.localizedDescription
                )
            }
        }
    }

    /// Evaluates structured quest-specific live runtime/persistence evidence (`UnlockQuestEvidenceReceipt`)
    /// for every one of the 14 `UnlockQuestKind` cases without any `default:` or `probeDevice() != nil` shortcut (`AGENTS.md` Rule 3).
    /// - Requires explicit `airGapHardLock: Bool` (no `= true` default!).
    /// - For OS-socket-required quests (`.sealFirstCloudBubble`, `.resealZeroEgressBubble`), returns
    ///   `verified == false` and `platformUnsupported == true` (`statusLabel == "UNSUPPORTED_PLATFORM"`,
    ///   `evidenceKind == "unsupported_platform_os_socket"`) on iOS where OS socket posture is `"unmeasured"`.
    public static func evaluateLiveQuestEvidence(
        for kind: UnlockQuestKind,
        client: SelfwareCoreClient?,
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool = false,
        latestModelDoctorReport: SovereignModelDoctorReport? = nil,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil,
        biometricProofSigner: BiometricProofSigner? = nil
    ) -> UnlockQuestEvidenceReceipt {
        guard let client else {
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: false,
                platformUnsupported: false,
                statusLabel: "UNCHECKED",
                evidenceKind: "missing_ffi_client",
                errorDetail: "Native FFI runtime client unavailable; cannot verify \(kind.wireId)"
            )
        }
        switch kind {
        case .sealFirstCloudBubble, .resealZeroEgressBubble:
            let stepReceipt = verifyLiveStepEvidence(
                for: .sealYourBubble,
                client: client,
                airGapHardLock: airGapHardLock,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            )
            let isVerified = stepReceipt.isValid(for: .sealYourBubble)
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: isVerified,
                platformUnsupported: stepReceipt.platformUnsupported,
                statusLabel: stepReceipt.statusLabel,
                evidenceKind: stepReceipt.evidenceKind,
                detailReceipt: isVerified ? stepReceipt.receiptId : nil,
                errorDetail: stepReceipt.errorDetail
            )

        case .speakFirstMicroApp:
            let stepReceipt = verifyLiveStepEvidence(
                for: .speakYourFirstApp,
                client: client,
                airGapHardLock: airGapHardLock,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            )
            let isVerified = stepReceipt.isValid(for: .speakYourFirstApp)
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: isVerified,
                platformUnsupported: false,
                statusLabel: isVerified ? "VERIFIED" : "UNCHECKED",
                evidenceKind: stepReceipt.evidenceKind,
                detailReceipt: isVerified ? stepReceipt.receiptId : nil,
                errorDetail: stepReceipt.errorDetail
            )

        case .stampPqFoxSeal:
            let pqVaultPathV1 = client.vaultDirectory.appendingPathComponent("pq_identity.enc").path
            let pqVaultPathV2 = client.vaultDirectory.appendingPathComponent("identity/pq_root_v2.enc").path
            guard FileManager.default.fileExists(atPath: pqVaultPathV1)
                    || FileManager.default.fileExists(atPath: pqVaultPathV2),
                  let pq = try? client.getOrCreatePqIdentity(),
                  pq.ok,
                  !pq.identity.recovery_fingerprint_hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  let sig = try? client.signPqChallenge(
                      message: "fox-wax-seal-v1",
                      biometricProofSigner: biometricProofSigner
                  ),
                  sig.signature_bytes >= 3309
            else {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: false,
                    evidenceKind: "pq_identity_persistence_receipt",
                    errorDetail: "Missing biometric-authorized persisted ML-DSA-65 swpoh1 identity or >=3309 B challenge signature"
                )
            }
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: true,
                evidenceKind: "pq_identity_persistence_receipt",
                detailReceipt: "swpoh1_pq_seal:\(pq.identity.recovery_fingerprint_hex.prefix(16))"
            )

        case .containQuarantinedModel:
            guard let ledger = try? client.privacyLedger(),
                  !ledger.isFailClosedBlocked,
                  !ledger.activeModels.isEmpty
            else {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: false,
                    evidenceKind: "warden_sandbox_receipt",
                    errorDetail: "No active verified model in non-blocked privacy ledger"
                )
            }
            let report = latestModelDoctorReport ?? SovereignModelDoctorReport.probeFromLiveFfiRuntime(
                coreClient: client,
                modelsDirectory: client.modelsDirectory,
                airGapHardLock: airGapHardLock,
                isWardenSandboxEnforced: false,
                enforcedMaxLoopDepth: 4,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            )
            let ok = isNativeLedgerBacked
                && report.hasLiveProbeReceipt
                && !report.hasQuarantineRisk
                && (report.isWardenSandboxForced
                    || report.derivedBadge == .sandboxedDraftOnly
                    || report.derivedBadge == .verifiedFullAuto)
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "warden_sandbox_receipt"
            )

        case .verifyTenAxisDoctor:
            let report = latestModelDoctorReport ?? SovereignModelDoctorReport.probeFromLiveFfiRuntime(
                coreClient: client,
                modelsDirectory: client.modelsDirectory,
                airGapHardLock: airGapHardLock,
                isWardenSandboxEnforced: false,
                enforcedMaxLoopDepth: 4,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            )
            let summary = (isNativeLedgerBacked && report.passedAxisCount == report.checkedAxisCount)
                ? modelDoctorVerificationReceiptSummary(for: report)
                : nil
            let isVerified = isNativeLedgerBacked
                && report.passedAxisCount == report.checkedAxisCount
                && summary != nil
            if isVerified {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: true,
                    platformUnsupported: false,
                    statusLabel: "VERIFIED",
                    evidenceKind: "model_doctor_receipt",
                    detailReceipt: summary
                )
            }
            if airGapHardLock,
               isNativeLedgerBacked,
               let limitationSummary = darwinSandboxedTenAxisLimitationSummary(for: report)
            {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: false,
                    platformUnsupported: true,
                    statusLabel: "UNSUPPORTED_PLATFORM",
                    evidenceKind: "unsupported_platform_a6_sandboxed",
                    detailReceipt: limitationSummary,
                    errorDetail: limitationSummary
                )
            }
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: false,
                platformUnsupported: false,
                statusLabel: "UNCHECKED",
                evidenceKind: "model_doctor_receipt",
                errorDetail: "Requires exact 10/10 passing Model Doctor axes or pre-model 8/10 with both A4/A5 unchecked prior to RAM load (incomplete 9/10 A4/A5 split fails closed)"
            )

        case .sculptLiveInterface:
            let ok: Bool = {
                guard let apps = try? client.listMicroApps() else { return false }
                return apps.count >= 2 || apps.contains(where: { $0.version >= 2 })
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "live_ui_sculpt_receipt"
            )

        case .bindEnclavePasskey:
            let ok: Bool = {
                guard let mig = try? client.vaultMigrationStatus(),
                      mig.ok,
                      !mig.health.downgradeBlocked,
                      mig.health.unreadableStores.isEmpty
                else {
                    return false
                }
                return mig.health.keyEpoch >= 2
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "enclave_passkey_epoch_receipt"
            )

        case .activateBurnablePersona:
            let ok: Bool = {
                guard let threads = try? client.listAssistantThreads(),
                      threads.ok
                else {
                    return false
                }
                return threads.threads.contains(where: { $0.mode == .burnable })
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "burnable_persona_receipt"
            )

        case .unlockFullSiliconRuntime:
            let ok: Bool = {
                guard let ledger = try? client.privacyLedger(),
                      !ledger.isFailClosedBlocked,
                      !ledger.activeModels.isEmpty
                else {
                    return false
                }
                return ledger.activeModels.allSatisfy {
                    !$0.sha256.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "full_silicon_runtime_receipt"
            )

        case .linkHardwarePeripheral:
            let ok: Bool = {
                guard let toggles = try? client.getInterfaceToggles(),
                      toggles.ok
                else {
                    return false
                }
                return toggles.interfaces.contains(where: {
                    $0.granted && $0.userEnabled && !$0.globallyDisabled && !$0.appDisabled
                })
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "hardware_peripheral_receipt"
            )

        case .encryptHundredLoraVault:
            let ok: Bool = {
                guard let ledger = try? client.privacyLedger(),
                      !ledger.isFailClosedBlocked,
                      ledger.vaultEncrypted == true,
                      let mig = try? client.vaultMigrationStatus(),
                      mig.ok,
                      mig.health.unreadableStores.isEmpty,
                      let apps = try? client.listMicroApps()
                else {
                    return false
                }
                return ledger.activeModels.count >= 2 || apps.count >= 4
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "lora_vault_encryption_receipt"
            )

        case .runSelfEvolutionGate:
            let ok: Bool = {
                guard let wsList = try? client.listWorkspaces(),
                      wsList.ok
                else {
                    return false
                }
                return wsList.workspaces.contains(where: { ws in
                    guard let chain = try? client.verifyWorkspacePqChain(workspaceId: ws.id) else {
                        return false
                    }
                    return chain.valid && chain.pqSignedCommits >= 1 && chain.commitsChecked >= 2
                })
            }()
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "self_evolution_pq_chain_receipt"
            )

        case .stewardshipSnapshot:
            // P0 #2 & P0 #3: Never silently export raw unauthenticated `swpq1` secret recovery keys without
            // biometric proof, and never accept unmeasured OS socket posture. Verify persisted PQ identity,
            // strictly measured 0 B ledger, non-empty micro-apps, and a biometric-sealed `.swbk1.json` snapshot in `<vault>/exports/`.
            let pqVaultPathV1 = client.vaultDirectory.appendingPathComponent("pq_identity.enc").path
            let pqVaultPathV2 = client.vaultDirectory.appendingPathComponent("identity/pq_root_v2.enc").path
            let exportsDir = client.vaultDirectory.appendingPathComponent("exports", isDirectory: true)
            let hasSealedBackupArtifact: Bool = {
                guard let files = try? FileManager.default.contentsOfDirectory(
                    at: exportsDir,
                    includingPropertiesForKeys: [.fileSizeKey],
                    options: [.skipsHiddenFiles]
                ) else {
                    return false
                }
                return files.contains { url in
                    let name = url.lastPathComponent.lowercased()
                    guard name.hasSuffix(".swbk1.json") || name.hasSuffix(".swmv.json") else { return false }
                    let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
                    return size > 64
                }
            }()
            guard FileManager.default.fileExists(atPath: pqVaultPathV1)
                    || FileManager.default.fileExists(atPath: pqVaultPathV2),
                  hasSealedBackupArtifact,
                  isNativeLedgerBacked,
                  let ledger = try? client.privacyLedger(),
                  let pq = try? client.getOrCreatePqIdentity(),
                  pq.ok,
                  !pq.identity.recovery_fingerprint_hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  let apps = try? client.listMicroApps(),
                  !apps.isEmpty
            else {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: false,
                    evidenceKind: "stewardship_snapshot_receipt",
                    errorDetail: "Missing persisted PQ identity, sealed snapshot artifact, or micro-app inventory"
                )
            }
            if airGapHardLock && ledger.airGapLocked && SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: ledger,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            ) {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: true,
                    evidenceKind: "stewardship_snapshot_receipt"
                )
            }
            if airGapHardLock && ledger.airGapLocked && SovereignOsSocketEgressEvaluator.isIosOsSocketMeasurementUnsupported(
                ledger: ledger,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            ) {
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: false,
                    platformUnsupported: true,
                    statusLabel: "UNSUPPORTED_PLATFORM",
                    evidenceKind: "unsupported_platform_os_socket",
                    errorDetail: "\(SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge) — iOS lacks per-UID kernel socket byte counters"
                )
            }
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: false,
                evidenceKind: "stewardship_snapshot_receipt",
                errorDetail: "Requires airGapHardLock=true and strictly measured 0 B OS socket posture"
            )
        }
    }

    /// Verifies quest-specific live runtime/persistence evidence for every one of the 14
    /// `UnlockQuestKind` cases without any `default:` or `probeDevice() != nil` shortcut (`AGENTS.md` Rule 3).
    /// Fails closed (`false`) whenever the specific quest domain artifact/receipt has not been earned
    /// or when `platformUnsupported == true` (NEVER fabricates `measured_zero` on iOS!).
    public static func verifyLiveQuestEvidence(
        for kind: UnlockQuestKind,
        client: SelfwareCoreClient?,
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool = false,
        latestModelDoctorReport: SovereignModelDoctorReport? = nil,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil,
        biometricProofSigner: BiometricProofSigner? = nil
    ) -> Bool {
        evaluateLiveQuestEvidence(
            for: kind,
            client: client,
            airGapHardLock: airGapHardLock,
            isNativeLedgerBacked: isNativeLedgerBacked,
            latestModelDoctorReport: latestModelDoctorReport,
            osSocketPostureOverride: osSocketPostureOverride,
            txAccountingBasisOverride: txAccountingBasisOverride,
            ledgerDegradedOverride: ledgerDegradedOverride,
            biometricProofSigner: biometricProofSigner
        ).isCompleted
    }
}

public struct FirstBreathHistorySnapshot: Equatable, Hashable, Codable, Sendable {
    public let outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]
    public let activeStep: FirstBreathOnboardingStep
    public let verifiedReceipts: [FirstBreathOnboardingStep: FirstBreathStepEvidenceReceipt]
    public let lastEvidenceRejection: String?

    public init(
        outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome],
        activeStep: FirstBreathOnboardingStep,
        verifiedReceipts: [FirstBreathOnboardingStep: FirstBreathStepEvidenceReceipt] = [:],
        lastEvidenceRejection: String? = nil
    ) {
        self.outcomes = outcomes
        self.activeStep = activeStep
        self.verifiedReceipts = verifiedReceipts
        self.lastEvidenceRejection = lastEvidenceRejection
    }
}

/// Pure immutable state machine for the 3-card First-Breath flow with deterministic 1-tap `Skip`, `Undo`,
/// and strict non-error evidence receipt gating on step completion.
public struct FirstBreathOnboardingState: Equatable, Hashable, Codable, Sendable {
    public let outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]
    public let activeStep: FirstBreathOnboardingStep
    public let history: [FirstBreathHistorySnapshot]
    public let verifiedReceipts: [FirstBreathOnboardingStep: FirstBreathStepEvidenceReceipt]
    public let lastEvidenceRejection: String?

    public init(
        outcomes: [FirstBreathOnboardingStep: FirstBreathStepOutcome]? = nil,
        activeStep: FirstBreathOnboardingStep = .sealYourBubble,
        history: [FirstBreathHistorySnapshot] = [],
        verifiedReceipts: [FirstBreathOnboardingStep: FirstBreathStepEvidenceReceipt] = [:],
        lastEvidenceRejection: String? = nil
    ) {
        var normalized: [FirstBreathOnboardingStep: FirstBreathStepOutcome] = [:]
        for step in FirstBreathOnboardingStep.allCases {
            normalized[step] = outcomes?[step] ?? .pending
        }
        self.outcomes = normalized
        self.activeStep = activeStep
        self.history = history
        self.verifiedReceipts = verifiedReceipts
        self.lastEvidenceRejection = lastEvidenceRejection
    }

    public static var initial: FirstBreathOnboardingState {
        FirstBreathOnboardingState()
    }

    public static var allCompleted: FirstBreathOnboardingState {
        FirstBreathOnboardingState.initial
    }

    public var canUndo: Bool { !history.isEmpty }

    public var completedCount: Int {
        FirstBreathOnboardingStep.allCases.filter { isStepVerifiedCompleted($0) }.count
    }

    public var skippedCount: Int {
        FirstBreathOnboardingStep.allCases.filter { outcomes[$0] == .skipped }.count
    }

    public var unsupportedCount: Int {
        FirstBreathOnboardingStep.allCases.filter { isStepPlatformUnsupported($0) }.count
    }

    public var isFlowFinished: Bool {
        FirstBreathOnboardingStep.allCases.allSatisfy { step in
            isStepVerifiedCompleted(step) || isStepPlatformUnsupported(step) || outcomes[step] == .skipped
        }
    }

    public func isStepVerifiedCompleted(_ step: FirstBreathOnboardingStep) -> Bool {
        guard outcomes[step] == .completed,
              let receipt = verifiedReceipts[step]
        else {
            return false
        }
        return receipt.isValid(for: step)
    }

    public func isStepPlatformUnsupported(_ step: FirstBreathOnboardingStep) -> Bool {
        outcomes[step] == .unsupportedPlatform || (verifiedReceipts[step]?.platformUnsupported == true)
    }

    public func outcome(for step: FirstBreathOnboardingStep) -> FirstBreathStepOutcome {
        let raw = outcomes[step] ?? .pending
        if raw == .completed && !isStepVerifiedCompleted(step) {
            return .pending
        }
        return raw
    }

    /// Advances the active step to `.completed` STRICTLY when `receipt` is a valid non-error
    /// health/persistence/artifact receipt for `activeStep`.
    /// - When `receipt.platformUnsupported == true` (e.g. `.sealYourBubble` on iOS where OS-socket
    ///   counters are unavailable), marks the step `.unsupportedPlatform` (`verified == false`,
    ///   `isStepVerifiedCompleted == false`) and advances `activeStep` to the next pending step so
    ///   non-OS-socket steps (`.speakYourFirstApp`, `.stampYourFoxWaxSeal`) advance independently
    ///   without deadlock while NEVER inflating `zeroCloudBubbleSealed` (`Task 1`, `AGENTS.md` Rules 3 & 4).
    /// - Without a valid receipt (and not platform-unsupported), holds the step `.pending` and records
    ///   `lastEvidenceRejection` honestly.
    public func completingCurrentStep(
        with receipt: FirstBreathStepEvidenceReceipt? = nil
    ) -> FirstBreathOnboardingState {
        guard !isFlowFinished else { return self }
        let snapshot = FirstBreathHistorySnapshot(
            outcomes: outcomes,
            activeStep: activeStep,
            verifiedReceipts: verifiedReceipts,
            lastEvidenceRejection: lastEvidenceRejection
        )
        if let receipt, receipt.platformUnsupported {
            var updatedOutcomes = outcomes
            updatedOutcomes[activeStep] = .unsupportedPlatform
            var updatedReceipts = verifiedReceipts
            updatedReceipts[activeStep] = receipt
            let nextStep = FirstBreathOnboardingStep.allCases.first { step in
                let o = updatedOutcomes[step] ?? .pending
                return o == .pending
            } ?? activeStep
            let reason = receipt.errorDetail?.trimmingCharacters(in: .whitespacesAndNewlines)
            let detail = (reason?.isEmpty == false)
                ? reason!
                : SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge
            return FirstBreathOnboardingState(
                outcomes: updatedOutcomes,
                activeStep: nextStep,
                history: history + [snapshot],
                verifiedReceipts: updatedReceipts,
                lastEvidenceRejection: "UNSUPPORTED_PLATFORM[\(activeStep.wireId)] · \(detail)"
            )
        }
        guard let receipt, receipt.isValid(for: activeStep) else {
            let reason = receipt?.errorDetail?.trimmingCharacters(in: .whitespacesAndNewlines)
            let detail = (reason?.isEmpty == false)
                ? reason!
                : "Real non-error health/persistence/artifact receipt required before advancing to Verified"
            return FirstBreathOnboardingState(
                outcomes: outcomes,
                activeStep: activeStep,
                history: history + [snapshot],
                verifiedReceipts: verifiedReceipts,
                lastEvidenceRejection: "UNVERIFIED[missing_\(activeStep.wireId)_receipt] · \(detail)"
            )
        }
        var updatedOutcomes = outcomes
        updatedOutcomes[activeStep] = .completed
        var updatedReceipts = verifiedReceipts
        updatedReceipts[activeStep] = receipt
        let nextStep = FirstBreathOnboardingStep.allCases.first { step in
            let o = updatedOutcomes[step] ?? .pending
            return o == .pending
        } ?? activeStep
        return FirstBreathOnboardingState(
            outcomes: updatedOutcomes,
            activeStep: nextStep,
            history: history + [snapshot],
            verifiedReceipts: updatedReceipts,
            lastEvidenceRejection: nil
        )
    }

    public func skippingCurrentStep() -> FirstBreathOnboardingState {
        guard !isFlowFinished else { return self }
        let snapshot = FirstBreathHistorySnapshot(
            outcomes: outcomes,
            activeStep: activeStep,
            verifiedReceipts: verifiedReceipts,
            lastEvidenceRejection: lastEvidenceRejection
        )
        var updated = outcomes
        updated[activeStep] = .skipped
        let nextStep = FirstBreathOnboardingStep.allCases.first { (updated[$0] ?? .pending) == .pending } ?? activeStep
        return FirstBreathOnboardingState(
            outcomes: updated,
            activeStep: nextStep,
            history: history + [snapshot],
            verifiedReceipts: verifiedReceipts,
            lastEvidenceRejection: nil
        )
    }

    public func undoingLastAction() -> FirstBreathOnboardingState {
        guard let previous = history.last else { return self }
        return FirstBreathOnboardingState(
            outcomes: previous.outcomes,
            activeStep: previous.activeStep,
            history: Array(history.dropLast()),
            verifiedReceipts: previous.verifiedReceipts,
            lastEvidenceRejection: previous.lastEvidenceRejection
        )
    }

    /// Projects verified-completed First-Breath cards onto `SovereigntyMilestones`
    /// (unverified, undone, or skipped steps never inflate scores).
    public func applying(to base: SovereigntyMilestones) -> SovereigntyMilestones {
        SovereigntyMilestones(
            zeroCloudBubbleSealed: base.zeroCloudBubbleSealed || isStepVerifiedCompleted(.sealYourBubble),
            pqIdentitySealed: base.pqIdentitySealed || isStepVerifiedCompleted(.stampYourFoxWaxSeal),
            burnablePersonaActive: base.burnablePersonaActive,
            passkeyVaultBound: base.passkeyVaultBound,
            modelDoctorTenAxisVerified: base.modelDoctorTenAxisVerified,
            loraVaultEncrypted: base.loraVaultEncrypted,
            firstMicroAppSpoken: base.firstMicroAppSpoken || isStepVerifiedCompleted(.speakYourFirstApp),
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

    public var velocitySummary: String {
        String(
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

    public var mechanisticSummary: String {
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
    /// Records a non-blocking skip strictly when `receipt.isSkippablePlatformUnsupported == true`
    /// (`receipt.platformUnsupported && !receipt.verified`). Hard-blocked or verified receipts are never skipped.
    public static func recordingUnsupportedSkip(
        for receipt: UnlockQuestEvidenceReceipt,
        in skippedUnsupportedQuests: Set<UnlockQuestKind> = []
    ) -> Set<UnlockQuestKind> {
        guard receipt.isSkippablePlatformUnsupported else {
            return skippedUnsupportedQuests
        }
        var updated = skippedUnsupportedQuests
        updated.insert(receipt.kind)
        return updated
    }

    /// Recommends strictly `1..3` progressive-disclosure quests (`<= 280` chars each, calm & non-blaming).
    /// Explicitly skipped `UNSUPPORTED_PLATFORM` quests (e.g. `.verifyTenAxisDoctor` when Darwin `A6` is `.sandboxed`,
    /// or `.sealFirstCloudBubble` on iOS) yield their slots to subsequent quests without marking any milestone verified.
    public static func recommend(
        for milestones: SovereigntyMilestones,
        skippedUnsupportedQuests: Set<UnlockQuestKind> = []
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
        if milestones.unconsentedEgressBytes > 0 && !skippedUnsupportedQuests.contains(.resealZeroEgressBubble) {
            quests.append(NextBestUnlockQuest(
                kind: .resealZeroEgressBubble,
                title: "Re-Seal 0 B Cloud Airlock",
                guidanceText: "Pause outbound network traffic and lock the 0 B Cloud Bubble so every future session runs privately on your device.",
                axisBadge: "SAFE RECOVERY",
                pointsGainLabel: "Restore 0 B",
                ctaTitle: "Re-Seal 0 B Bubble"
            ))
        }
        if !milestones.zeroCloudBubbleSealed
            && milestones.unconsentedEgressBytes == 0
            && !skippedUnsupportedQuests.contains(.sealFirstCloudBubble)
        {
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
        if !milestones.modelDoctorTenAxisVerified
            && !skippedUnsupportedQuests.contains(.verifyTenAxisDoctor)
            && quests.count < 3
        {
            quests.append(NextBestUnlockQuest(
                kind: .verifyTenAxisDoctor,
                title: "Run Local Model Doctor",
                guidanceText: "Verify >=8/10 local GGUF magic/SHA-256, DH2 KV, airlock, and thermal axes via FFI (A4/A5 stay Unchecked until live weights load).",
                axisBadge: "PRIVACY SHIELD",
                pointsGainLabel: "+15 Privacy",
                ctaTitle: "Verify Model Doctor"
            ))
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

    /// Applies an `UnlockQuestEvidenceReceipt` strictly when `receipt.isCompleted == true`
    /// (`verified && !platformUnsupported`). Platform-unsupported or unverified receipts never credit milestones.
    func applyingVerifiedQuestReceipt(_ receipt: UnlockQuestEvidenceReceipt) -> SovereigntyMilestones {
        guard receipt.isCompleted else { return self }
        return applyingQuest(receipt.kind)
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
        onboardingState: .initial,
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
        onboardingState: .initial,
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
        onboardingState: .initial,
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
        onboardingState: .initial,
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
    public let client: SelfwareCoreClient?
    public let airGapHardLock: Bool
    public let isNativeLedgerBacked: Bool
    public let latestModelDoctorReport: SovereignModelDoctorReport?
    public let evidenceVerifier: ((FirstBreathOnboardingStep) -> FirstBreathStepEvidenceReceipt?)?
    public let questEvidenceVerifier: ((UnlockQuestKind) -> Bool)?
    public let questReceiptVerifier: ((UnlockQuestKind) -> UnlockQuestEvidenceReceipt)?
    public let onMilestonesChanged: ((SovereigntyMilestones) -> Void)?
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.colorScheme) private var colorScheme

    @State private var activePresetId: String
    @State private var baseMilestones: SovereigntyMilestones
    @State private var activeMilestones: SovereigntyMilestones
    @State private var onboardingState: FirstBreathOnboardingState
    @State private var computeTelemetry: ComputeVelocityTelemetry
    @State private var latentTelemetry: LatentMechanisticTelemetry
    @State private var selectedProofDomain: SovereignCryptoProofDomain = .zeroByteLedger
    @State private var lastQuestGateNotice: String? = nil
    @State private var isVerifyingEvidenceAsync: Bool = false
    @State private var isUnverifiedSimulationPreset: Bool
    @State private var observedUnsupportedQuestReceipts: [UnlockQuestKind: UnlockQuestEvidenceReceipt] = [:]
    @State private var skippedUnsupportedQuests: Set<UnlockQuestKind> = []

    public init(
        initialPreset: SovereignJourneyPreset = .freshAwakenedGuest,
        availablePresets: [SovereignJourneyPreset] = SovereignJourneyPreset.builtInPresets,
        client: SelfwareCoreClient? = nil,
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool = false,
        latestModelDoctorReport: SovereignModelDoctorReport? = nil,
        evidenceVerifier: ((FirstBreathOnboardingStep) -> FirstBreathStepEvidenceReceipt?)? = nil,
        questEvidenceVerifier: ((UnlockQuestKind) -> Bool)? = nil,
        questReceiptVerifier: ((UnlockQuestKind) -> UnlockQuestEvidenceReceipt)? = nil,
        onMilestonesChanged: ((SovereigntyMilestones) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let presets = availablePresets.isEmpty ? SovereignJourneyPreset.builtInPresets : availablePresets
        self.availablePresets = presets
        self.client = client
        self.airGapHardLock = airGapHardLock
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.latestModelDoctorReport = latestModelDoctorReport
        self.evidenceVerifier = evidenceVerifier
        self.questEvidenceVerifier = questEvidenceVerifier
        self.questReceiptVerifier = questReceiptVerifier
        self.onMilestonesChanged = onMilestonesChanged
        self.onClose = onClose
        self._activePresetId = State(initialValue: initialPreset.presetId)
        self._baseMilestones = State(initialValue: initialPreset.milestones)
        self._onboardingState = State(initialValue: initialPreset.onboardingState)
        self._activeMilestones = State(initialValue: initialPreset.onboardingState.applying(to: initialPreset.milestones))
        self._computeTelemetry = State(initialValue: initialPreset.computeTelemetry)
        self._latentTelemetry = State(initialValue: initialPreset.latentTelemetry)
        self._isUnverifiedSimulationPreset = State(
            initialValue: initialPreset.presetId != SovereignJourneyPreset.freshAwakenedGuest.presetId
        )
    }

    public var isIosOsSocketPlatformUnsupported: Bool {
        guard isNativeLedgerBacked, airGapHardLock, let client, let ledger = try? client.privacyLedger() else {
            return false
        }
        return ledger.airGapLocked
            && SovereignOsSocketEgressEvaluator.isIosOsSocketMeasurementUnsupported(
                ledger: ledger,
                isNativeLedgerBacked: isNativeLedgerBacked
            )
    }

    /// True iff `airGapHardLock` is engaged and `latestModelDoctorReport` satisfies
    /// `FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for:)` (`MB5`).
    public var isTenAxisDarwinSandboxedUnsupported: Bool {
        guard airGapHardLock, let report = latestModelDoctorReport else {
            return false
        }
        return FirstBreathEvidenceEvaluator.isDarwinA6SandboxedOnlyLimitation(for: report)
    }

    private func resolveStepReceiptAsync(_ step: FirstBreathOnboardingStep) async -> FirstBreathStepEvidenceReceipt? {
        if let evidenceVerifier {
            return evidenceVerifier(step)
        }
        let capturedClient = client
        let capturedHardLock = airGapHardLock
        let capturedNativeBacked = isNativeLedgerBacked
        return await Task.detached(priority: .userInitiated) {
            FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                for: step,
                client: capturedClient,
                airGapHardLock: capturedHardLock,
                isNativeLedgerBacked: capturedNativeBacked
            )
        }.value
    }

    public func evaluateQuestReceipt(_ kind: UnlockQuestKind) -> UnlockQuestEvidenceReceipt {
        if let questReceiptVerifier {
            return questReceiptVerifier(kind)
        }
        if let questEvidenceVerifier {
            let ok = questEvidenceVerifier(kind)
            let summary = (ok && kind == .verifyTenAxisDoctor)
                ? latestModelDoctorReport.flatMap { FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(for: $0) }
                : nil
            return UnlockQuestEvidenceReceipt(
                kind: kind,
                verified: ok,
                evidenceKind: "custom_quest_verifier",
                detailReceipt: summary
            )
        }
        if let evidenceVerifier {
            switch kind {
            case .sealFirstCloudBubble, .resealZeroEgressBubble:
                let r = evidenceVerifier(.sealYourBubble)
                let ok = r?.isValid(for: .sealYourBubble) == true
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: ok,
                    platformUnsupported: r?.platformUnsupported == true,
                    statusLabel: r?.statusLabel,
                    evidenceKind: r?.evidenceKind ?? "custom_step_verifier",
                    detailReceipt: ok ? r?.receiptId : nil,
                    errorDetail: r?.errorDetail
                )
            case .speakFirstMicroApp:
                let r = evidenceVerifier(.speakYourFirstApp)
                let ok = r?.isValid(for: .speakYourFirstApp) == true
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: ok,
                    evidenceKind: r?.evidenceKind ?? "custom_step_verifier",
                    detailReceipt: ok ? r?.receiptId : nil,
                    errorDetail: r?.errorDetail
                )
            case .stampPqFoxSeal:
                let r = evidenceVerifier(.stampYourFoxWaxSeal)
                let ok = r?.isValid(for: .stampYourFoxWaxSeal) == true
                return UnlockQuestEvidenceReceipt(
                    kind: kind,
                    verified: ok,
                    evidenceKind: r?.evidenceKind ?? "custom_step_verifier",
                    detailReceipt: ok ? r?.receiptId : nil,
                    errorDetail: r?.errorDetail
                )
            default:
                break
            }
        }
        return FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: kind,
            client: client,
            airGapHardLock: airGapHardLock,
            isNativeLedgerBacked: isNativeLedgerBacked,
            latestModelDoctorReport: latestModelDoctorReport
        )
    }

    public func verifyQuestReceipt(_ kind: UnlockQuestKind) -> Bool {
        evaluateQuestReceipt(kind).isCompleted
    }

    private func verifyQuestReceiptAsync(_ kind: UnlockQuestKind) async -> UnlockQuestEvidenceReceipt {
        if questReceiptVerifier != nil || questEvidenceVerifier != nil || evidenceVerifier != nil {
            return evaluateQuestReceipt(kind)
        }
        let capturedClient = client
        let capturedHardLock = airGapHardLock
        let capturedNativeBacked = isNativeLedgerBacked
        let capturedReport = latestModelDoctorReport
        return await Task.detached(priority: .userInitiated) {
            var interactiveSepSigner: BiometricProofSigner? = nil
            if kind == .stampPqFoxSeal,
               let capturedClient,
               capturedClient.biometricProofSigner == nil,
               AppleBiometricGateService().isHardwareBacked
            {
                interactiveSepSigner = try? AppleBiometricGateService.makeHardwareSecureEnclaveProofSigner(
                    coreClient: capturedClient,
                    localizedReason: "Authenticate to stamp your Sovereign ML-DSA-65 Fox Wax Seal"
                )
            }
            return FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
                for: kind,
                client: capturedClient,
                airGapHardLock: capturedHardLock,
                isNativeLedgerBacked: capturedNativeBacked,
                latestModelDoctorReport: capturedReport,
                biometricProofSigner: interactiveSepSigner
            )
        }.value
    }

    public var body: some View {
        let rank = activeMilestones.derivedRank
        let isA11ySize = dynamicTypeSize.isAccessibilitySize

        VStack(spacing: 0) {
            headerBar(rank: rank)
            Divider().background(SelfwarePalette.hairline)
            presetSelectorStrip
            Divider().background(SelfwarePalette.hairline)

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
            HonestStatusBadge(
                activeMilestones.hasHonestBreach
                    ? "BREACH CAP <=LV.3"
                    : (isUnverifiedSimulationPreset
                        ? "PREVIEW · UNVERIFIED"
                        : (activeMilestones.isGreenPrivacyShieldEarned ? "100% SHIELD" : "LV.\(rank.level)")),
                level: activeMilestones.hasHonestBreach
                    ? .blocked
                    : (isUnverifiedSimulationPreset
                        ? .partial
                        : (activeMilestones.isGreenPrivacyShieldEarned ? .verified : .info))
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
                        activePresetId = preset.presetId
                        baseMilestones = preset.milestones
                        onboardingState = .initial
                        activeMilestones = onboardingState.applying(to: preset.milestones)
                        computeTelemetry = preset.computeTelemetry
                        latentTelemetry = preset.latentTelemetry
                        isUnverifiedSimulationPreset = preset.presetId != SovereignJourneyPreset.freshAwakenedGuest.presetId
                        observedUnsupportedQuestReceipts = [:]
                        skippedUnsupportedQuests = []
                        lastQuestGateNotice = isUnverifiedSimulationPreset
                            ? "PREVIEW PRESET · Run live verification checks to mint real cryptographic receipts."
                            : nil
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
                    guard !isVerifyingEvidenceAsync else { return }
                    triggerHaptic()
                    isVerifyingEvidenceAsync = true
                    Task {
                        let outcome = await verifyQuestReceiptAsync(.stampPqFoxSeal)
                        await MainActor.run {
                            isVerifyingEvidenceAsync = false
                            if outcome.verified {
                                lastQuestGateNotice = nil
                                let updated = activeMilestones.applyingQuest(.stampPqFoxSeal)
                                baseMilestones = updated
                                activeMilestones = onboardingState.applying(to: updated)
                                onMilestonesChanged?(activeMilestones)
                            } else {
                                lastQuestGateNotice = "UNVERIFIED · Real swpoh1 ML-DSA-65 persistence receipt required before sealing Fox Wax Seal."
                            }
                        }
                    }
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
        let activeStepUnsupportedOnIos = (step == .sealYourBubble && isIosOsSocketPlatformUnsupported)
            || onboardingState.isStepPlatformUnsupported(step)
        let firstBreathBadgeLabel: String = {
            if onboardingState.isFlowFinished {
                if onboardingState.unsupportedCount > 0 {
                    return "\(onboardingState.completedCount)/3 VERIFIED · \(SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge)"
                }
                return "\(onboardingState.completedCount)/3 DONE"
            }
            if activeStepUnsupportedOnIos {
                return SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge
            }
            if onboardingState.lastEvidenceRejection != nil {
                return "UNVERIFIED · RECEIPT REQUIRED"
            }
            return step.proofBadgeLabel
        }()
        let firstBreathBadgeLevel: HonestStatusBadge.Level = {
            if onboardingState.completedCount == 3 {
                return .verified
            }
            if onboardingState.unsupportedCount > 0 || activeStepUnsupportedOnIos || onboardingState.lastEvidenceRejection != nil {
                return .partial
            }
            return .info
        }()
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("First-Breath 60s Calm Setup")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge(
                    firstBreathBadgeLabel,
                    level: firstBreathBadgeLevel
                )
            }

            HStack(spacing: 8) {
                ForEach(FirstBreathOnboardingStep.allCases) { item in
                    let outcome = onboardingState.outcome(for: item)
                    let fill: Color = outcome == .completed
                        ? SelfwarePalette.statusVerified
                        : (outcome == .unsupportedPlatform
                            ? SelfwarePalette.statusPartial
                            : (outcome == .skipped
                                ? SelfwarePalette.statusPartial.opacity(0.45)
                                : (item == step && !onboardingState.isFlowFinished ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline)))
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(fill)
                        .frame(height: 6)
                }
            }

            if onboardingState.isFlowFinished {
                if onboardingState.unsupportedCount > 0 {
                    Text("Calm setup complete (\(onboardingState.completedCount) verified, \(onboardingState.unsupportedCount) platform-unsupported [\(SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge)], \(onboardingState.skippedCount) skipped). You can undo any step in one tap.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                } else {
                    Text("Calm setup complete (\(onboardingState.completedCount) sealed, \(onboardingState.skippedCount) skipped). You can undo any step in one tap.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            } else {
                Text(step.title)
                    .font(.callout.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: step.calmSubtitle))
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let rejection = onboardingState.lastEvidenceRejection {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: rejection))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("singularity_onboarding_evidence_gate_notice")
            }

            HStack(spacing: 10) {
                if !onboardingState.isFlowFinished {
                    Button {
                        guard !isVerifyingEvidenceAsync else { return }
                        triggerHaptic()
                        isVerifyingEvidenceAsync = true
                        Task {
                            let receipt = await resolveStepReceiptAsync(step)
                            await MainActor.run {
                                isVerifyingEvidenceAsync = false
                                onboardingState = onboardingState.completingCurrentStep(with: receipt)
                                activeMilestones = onboardingState.applying(to: baseMilestones)
                                onMilestonesChanged?(activeMilestones)
                            }
                        }
                    } label: {
                        Text(step.primaryActionLabel)
                            .font(.caption.weight(.bold))
                            .foregroundStyle(colorScheme == .dark ? SelfwarePalette.inkOnLightFill : Color.white)
                            .padding(.horizontal, 12)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(SelfwarePalette.statusVerified)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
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
                    isUnverifiedSimulationPreset
                        ? "PREVIEW · UNVERIFIED"
                        : (crownVerified ? "LV.7 VERIFIED" : "\(achieved.count)/8 UNLOCKS"),
                    level: activeMilestones.hasHonestBreach
                        ? .blocked
                        : (isUnverifiedSimulationPreset ? .partial : (crownVerified ? .verified : .info))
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
                    HonestStatusBadge(
                        isUnverifiedSimulationPreset && receipt.status == .verified
                            ? "UNVERIFIED PREVIEW"
                            : receipt.status.shortBadge,
                        level: isUnverifiedSimulationPreset && receipt.status == .verified
                            ? .partial
                            : honestLevel(for: receipt.status)
                    )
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
        let quests = NextBestUnlockRecommender.recommend(
            for: activeMilestones,
            skippedUnsupportedQuests: skippedUnsupportedQuests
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

            if let questNotice = lastQuestGateNotice {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: questNotice))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("singularity_quest_evidence_gate_notice")
            }

            ForEach(quests) { quest in
                let isQuestTenAxisSandboxedUnsupported = quest.kind == .verifyTenAxisDoctor
                    && (isTenAxisDarwinSandboxedUnsupported
                        || observedUnsupportedQuestReceipts[.verifyTenAxisDoctor]?.isSkippablePlatformUnsupported == true)
                let isQuestBubbleOsSocketUnsupported = (quest.kind == .sealFirstCloudBubble || quest.kind == .resealZeroEgressBubble)
                    && (isIosOsSocketPlatformUnsupported
                        || observedUnsupportedQuestReceipts[quest.kind]?.isSkippablePlatformUnsupported == true)
                let isQuestPlatformUnsupported = isQuestBubbleOsSocketUnsupported || isQuestTenAxisSandboxedUnsupported
                let skipButtonTitle = isQuestTenAxisSandboxedUnsupported
                    ? "Skip (iOS A6 Sandboxed)"
                    : "Skip (iOS OS-Socket Unsupported)"
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text(quest.axisBadge)
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        Spacer()
                        if isQuestPlatformUnsupported {
                            HonestStatusBadge(
                                SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge,
                                level: .partial
                            )
                        } else {
                            Text(quest.pointsGainLabel)
                                .font(.caption2.monospaced().weight(.semibold))
                                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                        }
                    }
                    Text(quest.title)
                        .font(.callout.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: quest.guidanceText))
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)

                    if isQuestTenAxisSandboxedUnsupported,
                       let limitationDetail = observedUnsupportedQuestReceipts[.verifyTenAxisDoctor]?.detailReceipt
                        ?? latestModelDoctorReport.flatMap(FirstBreathEvidenceEvaluator.darwinSandboxedTenAxisLimitationSummary(for:))
                    {
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: limitationDetail))
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.statusPartialInk)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("singularity_quest_unsupported_detail_\(quest.id)")
                    }

                    Button {
                        guard !isVerifyingEvidenceAsync else { return }
                        triggerHaptic()
                        isVerifyingEvidenceAsync = true
                        let questKind = quest.kind
                        let questTitle = quest.title
                        Task {
                            let outcome = await verifyQuestReceiptAsync(questKind)
                            await MainActor.run {
                                isVerifyingEvidenceAsync = false
                                if outcome.isCompleted {
                                    observedUnsupportedQuestReceipts.removeValue(forKey: questKind)
                                    skippedUnsupportedQuests.remove(questKind)
                                    lastQuestGateNotice = outcome.detailReceipt.map { "VERIFIED · \($0)" }
                                    baseMilestones = activeMilestones.applyingVerifiedQuestReceipt(outcome)
                                    activeMilestones = onboardingState.applying(to: baseMilestones)
                                    onMilestonesChanged?(activeMilestones)
                                } else if outcome.platformUnsupported {
                                    observedUnsupportedQuestReceipts[questKind] = outcome
                                    lastQuestGateNotice = "UNSUPPORTED_PLATFORM · \(outcome.detailReceipt ?? outcome.errorDetail ?? SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge)"
                                } else {
                                    observedUnsupportedQuestReceipts.removeValue(forKey: questKind)
                                    skippedUnsupportedQuests.remove(questKind)
                                    lastQuestGateNotice = "UNVERIFIED · Missing non-error runtime/persistence receipt for '\(questTitle)'."
                                }
                            }
                        }
                    } label: {
                        Text(quest.ctaTitle)
                            .font(.caption.weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1.1))
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("singularity_quest_action_\(quest.id)")

                    if isQuestPlatformUnsupported {
                        Button {
                            guard !isVerifyingEvidenceAsync else { return }
                            triggerHaptic()
                            isVerifyingEvidenceAsync = true
                            let questKind = quest.kind
                            let questTitle = quest.title
                            Task {
                                let outcome = await verifyQuestReceiptAsync(questKind)
                                await MainActor.run {
                                    isVerifyingEvidenceAsync = false
                                    if outcome.isSkippablePlatformUnsupported {
                                        observedUnsupportedQuestReceipts[questKind] = outcome
                                        skippedUnsupportedQuests = NextBestUnlockRecommender.recordingUnsupportedSkip(
                                            for: outcome,
                                            in: skippedUnsupportedQuests
                                        )
                                        lastQuestGateNotice = "UNSUPPORTED_PLATFORM SKIPPED · '\(questTitle)' bypassed without Verified credit (\(outcome.detailReceipt ?? outcome.errorDetail ?? SovereignOsSocketEgressEvaluator.unsupportedPlatformOnboardingBadge))."
                                    } else if outcome.isCompleted {
                                        observedUnsupportedQuestReceipts.removeValue(forKey: questKind)
                                        skippedUnsupportedQuests.remove(questKind)
                                        lastQuestGateNotice = outcome.detailReceipt.map { "VERIFIED · \($0)" }
                                        baseMilestones = activeMilestones.applyingVerifiedQuestReceipt(outcome)
                                        activeMilestones = onboardingState.applying(to: baseMilestones)
                                        onMilestonesChanged?(activeMilestones)
                                    } else {
                                        observedUnsupportedQuestReceipts.removeValue(forKey: questKind)
                                        skippedUnsupportedQuests.remove(questKind)
                                        lastQuestGateNotice = "UNVERIFIED · '\(questTitle)' is blocked by missing or failing axes and cannot be skipped."
                                    }
                                }
                            }
                        } label: {
                            Text(skipButtonTitle)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.statusPartialInk)
                                .padding(.horizontal, 12)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .background(SelfwarePalette.panelAlt)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .strokeBorder(SelfwarePalette.statusPartial.opacity(0.65), lineWidth: 1.1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("singularity_quest_skip_\(quest.id)")
                    }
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
