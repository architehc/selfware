import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - Top-Level Studio Tab & Zero-Byte NBSP Token

/// Non-breaking zero-byte badge token (`"0\u{00A0}B"`).
/// Uses Unicode U+00A0 so compact & AX4 layouts never wrap `"0"` and `"B"` across lines.
public enum HeartbeatStudioTokens {
    public static let zeroBytesNbsp: String = "0\u{00A0}B"
    public static let zeroBytesCloudNbsp: String = "0\u{00A0}B Cloud"
    public static let zeroBytesEgressNbsp: String = "0\u{00A0}B Egress"
}

/// The 3 unified Sovereign Heartbeat, Verified 6-Stage Data Pipeline & 12 Composable Synergies Studio tabs:
/// 1. Sovereign Heartbeat (`HEARTBEAT.md` + `HEARTBEAT_OK` + `L0–L3` Autonomy)
/// 2. 6-Stage Verified Local Data Pipeline & Golden-Set Accuracy Lab (`ETL1`)
/// 3. 12 Novel Composable Cross-Domain Synergies (Typed Chain + Monotonic Taint + 4 Polymorphic Views)
public enum HeartbeatStudioTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case heartbeat = "heartbeat"
    case dataPipeline = "data_pipeline"
    case composableSynergies = "composable_synergies"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .heartbeat: return "Heartbeat"
        case .dataPipeline: return "6-Stage ETL"
        case .composableSynergies: return "12 Synergies"
        }
    }

    public var fullTitle: String {
        switch self {
        case .heartbeat: return "Sovereign Heartbeat (HEARTBEAT.md · L0–L3)"
        case .dataPipeline: return "6-Stage Verified Data Pipeline & Golden Lab"
        case .composableSynergies: return "12 Novel Composable Cross-Domain Synergies"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .heartbeat: return "waveform.path.ecg"
        case .dataPipeline: return "tray.2.fill"
        case .composableSynergies: return "square.grid.3x3.fill"
        }
    }
}

// MARK: - 0. Full-Pixel Adjustable Spatial Canvas Budget (Lean SPATIAL1 1:1 Parity)

public enum HeartbeatSpatialMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case fullBento = "full_bento"
    case compactStack = "compact_stack"
    case splitCockpit = "split_cockpit"
    case immersiveFocus = "immersive_focus"
    case pipelineFlow = "pipeline_flow"

    public var id: String { rawValue }
}

public struct HeartbeatViewportBudget: Equatable, Hashable, Sendable {
    public let totalArea: Int
    public let chromeArea: Int
    public let contentArea: Int
    public let mode: HeartbeatSpatialMode
    public let chromeCollapsed: Bool
    public let columns: Int
    public let containerWidth: Int

    public var meetsCollapsed92PctFloor: Bool {
        totalArea > 0 && contentArea * 100 >= totalArea * 92
    }

    public var meetsImmersive98PctFloor: Bool {
        totalArea > 0 && contentArea * 100 >= totalArea * 98
    }

    public var usablePixelPercentage: Int {
        guard totalArea > 0 else { return 0 }
        return (contentArea * 100) / totalArea
    }
}

public struct HeartbeatDualPaneSplit: Equatable, Hashable, Sendable {
    public let viewportWidth: Int
    public let viewportHeight: Int
    public let dividerWidth: Int
    public let leftRatioPct: Int
    public let leftBudget: HeartbeatViewportBudget
    public let rightBudget: HeartbeatViewportBudget
}

/// Deterministic pixel-budget & container-width column evaluator mirroring Lean `SPATIAL1` 1:1.
public enum HeartbeatStudioPixelMetrics {
    public static let dualPaneThresholdWidth: Int = 700
    public static let collapsedChromeMaxPct: Int = 8
    public static let immersiveFocusChromeMaxPct: Int = 2
    public static let minReadablePaneCellWidth: Int = 180
    public static let collapsedThumbCapsuleHeight: CGFloat = 48.0
    public static let collapsedBottomChromeFootprint: CGFloat = 56.0

    public static func maxColumnsForContainerWidth(_ containerWidth: Int) -> Int {
        if containerWidth < 390 { return 1 }
        if containerWidth < 600 { return 2 }
        if containerWidth < 840 { return 3 }
        return 4
    }

    public static func resolvePaneColumns(
        mode: HeartbeatSpatialMode,
        containerWidth: Int,
        requestedCols: Int
    ) -> Int {
        switch mode {
        case .compactStack, .immersiveFocus:
            return 1
        case .fullBento, .splitCockpit, .pipelineFlow:
            return max(1, min(max(0, requestedCols), maxColumnsForContainerWidth(containerWidth)))
        }
    }

    public static func effectiveChromeArea(
        totalArea: Int,
        rawChromeArea: Int,
        mode: HeartbeatSpatialMode,
        chromeCollapsed: Bool
    ) -> Int {
        let safeTotal = max(0, totalArea)
        let safeRaw = max(0, rawChromeArea)
        if chromeCollapsed {
            let maxPct = (mode == .immersiveFocus) ? immersiveFocusChromeMaxPct : collapsedChromeMaxPct
            return min(safeRaw, (safeTotal * maxPct) / 100)
        }
        return min(safeRaw, safeTotal)
    }

    public static func buildViewportBudget(
        viewportWidth: Int,
        viewportHeight: Int,
        rawChromeArea: Int,
        mode: HeartbeatSpatialMode,
        chromeCollapsed: Bool,
        containerWidth: Int,
        requestedCols: Int
    ) -> HeartbeatViewportBudget {
        let total = max(0, viewportWidth) * max(0, viewportHeight)
        let chrome = effectiveChromeArea(
            totalArea: total,
            rawChromeArea: rawChromeArea,
            mode: mode,
            chromeCollapsed: chromeCollapsed
        )
        return HeartbeatViewportBudget(
            totalArea: total,
            chromeArea: chrome,
            contentArea: max(0, total - chrome),
            mode: mode,
            chromeCollapsed: chromeCollapsed,
            columns: resolvePaneColumns(
                mode: mode,
                containerWidth: containerWidth,
                requestedCols: requestedCols
            ),
            containerWidth: containerWidth
        )
    }

    public static func canSplitDualPane(viewportWidth: Int) -> Bool {
        viewportWidth >= dualPaneThresholdWidth
    }

    public static func clampSplitRatioPct(_ ratioPct: Int) -> Int {
        max(30, min(ratioPct, 70))
    }

    public static func splitDualPane(
        viewportWidth: Int,
        viewportHeight: Int,
        dividerWidth: Int,
        leftRatioPct: Int,
        chromeCollapsed: Bool,
        rawChromeArea: Int,
        leftReqCols: Int,
        rightReqCols: Int
    ) -> HeartbeatDualPaneSplit {
        let usableW = max(0, viewportWidth - max(0, dividerWidth))
        let ratio = clampSplitRatioPct(leftRatioPct)
        let leftW = (usableW * ratio) / 100
        let rightW = usableW - leftW
        let leftB = buildViewportBudget(
            viewportWidth: leftW,
            viewportHeight: viewportHeight,
            rawChromeArea: rawChromeArea,
            mode: .splitCockpit,
            chromeCollapsed: chromeCollapsed,
            containerWidth: leftW,
            requestedCols: leftReqCols
        )
        let rightB = buildViewportBudget(
            viewportWidth: rightW,
            viewportHeight: viewportHeight,
            rawChromeArea: rawChromeArea,
            mode: .splitCockpit,
            chromeCollapsed: chromeCollapsed,
            containerWidth: rightW,
            requestedCols: rightReqCols
        )
        return HeartbeatDualPaneSplit(
            viewportWidth: viewportWidth,
            viewportHeight: viewportHeight,
            dividerWidth: dividerWidth,
            leftRatioPct: ratio,
            leftBudget: leftB,
            rightBudget: rightB
        )
    }

    public static func canvasVerticalShare(
        viewportHeight: CGFloat,
        chromeHeight: CGFloat = collapsedBottomChromeFootprint
    ) -> Double {
        guard viewportHeight > 0 else { return 0.0 }
        let usable = max(0, viewportHeight - max(0, chromeHeight))
        return Double(usable / viewportHeight)
    }
}

// MARK: - 1. Sovereign Heartbeat Evaluator (Lean HB1 1:1 Parity)

/// 4-level fail-closed autonomy matrix (`L0–L3`) mirroring Lean `AutonomyLevel`.
public enum HeartbeatAutonomyLevel: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case l0Observe = "L0_observe"
    case l1SafeTransform = "L1_safe_transform"
    case l2ProposeCard = "L2_propose_card"
    case l3IrreversibleOrValue = "L3_irreversible_or_value"

    public var id: String { rawValue }

    public var rank: Int {
        switch self {
        case .l0Observe: return 0
        case .l1SafeTransform: return 1
        case .l2ProposeCard: return 2
        case .l3IrreversibleOrValue: return 3
        }
    }

    public var shortCode: String {
        switch self {
        case .l0Observe: return "L0"
        case .l1SafeTransform: return "L1"
        case .l2ProposeCard: return "L2"
        case .l3IrreversibleOrValue: return "L3"
        }
    }

    public var title: String {
        switch self {
        case .l0Observe: return "L0 Observe"
        case .l1SafeTransform: return "L1 Safe Local"
        case .l2ProposeCard: return "L2 Review Card"
        case .l3IrreversibleOrValue: return "L3 Irreversible"
        }
    }

    public var plainEnglishDescription: String {
        switch self {
        case .l0Observe:
            return "Read-only local observation; zero state mutations, 0 LLM tokens, 0 mW wake."
        case .l1SafeTransform:
            return "Reversible local state transform (index, tag, roll-up); requires clean untainted input."
        case .l2ProposeCard:
            return "Surfaces a non-mutating Quiet Pulse review card for human tap; safe even on tainted input."
        case .l3IrreversibleOrValue:
            return "Irreversible vault wipe, PQ sign, or value transfer; strictly requires live biometric + untainted input."
        }
    }
}

/// Cryptographically verifiable hardware Secure Enclave P-256 biometric receipt required to authorize
/// any L3 Sovereign Heartbeat action (`M2`, `AGENTS.md` Rule 3).
///
/// Signs the canonical transcript:
/// `selfware-heartbeat-l3:v1:{blueprint_id}:{nonce}:{timestamp_ms}`
public struct VerifiedHeartbeatBiometricReceipt: Equatable, Hashable, Codable, Sendable {
    public static let defaultBlueprintId = "hb1_l3_irreversible"
    public static let defaultMaxAgeMs: UInt64 = 300_000

    public let blueprintId: String
    public let challengeNonce: String
    public let timestampMs: UInt64
    public let signatureDerHex: String
    public let publicKeyX963Hex: String
    public let provenance: String

    public init(
        blueprintId: String = VerifiedHeartbeatBiometricReceipt.defaultBlueprintId,
        challengeNonce: String,
        timestampMs: UInt64,
        signatureDerHex: String,
        publicKeyX963Hex: String,
        provenance: String
    ) {
        self.blueprintId = blueprintId
        self.challengeNonce = challengeNonce
        self.timestampMs = timestampMs
        self.signatureDerHex = signatureDerHex
        self.publicKeyX963Hex = publicKeyX963Hex
        self.provenance = provenance
    }

    /// Canonical domain-separated transcript signed by the Secure Enclave P-256 key (`M2`).
    public static func canonicalTranscript(
        blueprintId: String,
        challengeNonce: String,
        timestampMs: UInt64
    ) -> String {
        let bp = blueprintId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        return "selfware-heartbeat-l3:v1:\(bp):\(nonce):\(timestampMs)"
    }

    /// Generates a 128-bit CSPRNG challenge nonce (`swbio_<32 lowercase hex>`).
    public static func generateChallengeNonce() -> String {
        var bytes = [UInt8](repeating: 0, count: 16)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        if status == errSecSuccess {
            return "swbio_" + bytes.map { String(format: "%02x", $0) }.joined()
        }
        return "swbio_" + UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
    }

    /// Signs a canonical `VerifiedHeartbeatBiometricReceipt` with a NIST P-256 (`secp256r1`) key.
    public static func signWithP256(
        privateKey: P256.Signing.PrivateKey,
        blueprintId: String = VerifiedHeartbeatBiometricReceipt.defaultBlueprintId,
        challengeNonce: String,
        timestampMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        provenance: String = AppleBiometricGateService.secureEnclavePosture
    ) throws -> VerifiedHeartbeatBiometricReceipt {
        let bp = blueprintId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard nonce.count >= 16, !nonce.contains(":"), !bp.isEmpty, !bp.contains(":"), timestampMs > 0 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        let transcript = canonicalTranscript(
            blueprintId: bp,
            challengeNonce: nonce,
            timestampMs: timestampMs
        )
        let sig = try privateKey.signature(for: Data(transcript.utf8))
        let sigHex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = privateKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return VerifiedHeartbeatBiometricReceipt(
            blueprintId: bp,
            challengeNonce: nonce,
            timestampMs: timestampMs,
            signatureDerHex: sigHex,
            publicKeyX963Hex: pubHex,
            provenance: provenance
        )
    }

    /// Cryptographically verifies `provenance == "secure_enclave"`, non-empty `challengeNonce`,
    /// timestamp freshness, and CryptoKit P-256 ECDSA signature over
    /// `selfware-heartbeat-l3:v1:{blueprint_id}:{nonce}:{timestamp_ms}`.
    public func verify(
        expectedBlueprintId: String? = nil,
        expectedPublicKeyX963Hex: String? = nil,
        nowMs: UInt64? = nil,
        maxAgeMs: UInt64 = VerifiedHeartbeatBiometricReceipt.defaultMaxAgeMs
    ) -> Bool {
        let bp = blueprintId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let prov = provenance.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !bp.isEmpty,
              !bp.contains(":"),
              nonce.count >= 16,
              !nonce.contains(":"),
              timestampMs > 0,
              prov == AppleBiometricGateService.secureEnclavePosture
        else {
            return false
        }
        if let expectedBp = expectedBlueprintId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedBp.isEmpty,
           bp != expectedBp
        {
            return false
        }
        if let nowMs {
            guard timestampMs <= nowMs, nowMs - timestampMs <= maxAgeMs else {
                return false
            }
        }
        let pubHex = publicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let expectedPub = expectedPublicKeyX963Hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !expectedPub.isEmpty,
           pubHex != expectedPub
        {
            return false
        }
        guard let pubData = AppleBiometricGateService.decodeEvenHex(pubHex),
              pubData.count == 65,
              let pubKey = try? P256.Signing.PublicKey(x963Representation: pubData),
              let sigData = AppleBiometricGateService.decodeEvenHex(signatureDerHex),
              !sigData.isEmpty
        else {
            return false
        }
        let transcript = Self.canonicalTranscript(
            blueprintId: bp,
            challengeNonce: nonce,
            timestampMs: timestampMs
        )
        return BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
            signatureBytes: sigData,
            publicKey: pubKey,
            transcriptData: Data(transcript.utf8)
        )
    }
}

public extension BiometricAuthenticating {
    /// Requests a hardware Secure Enclave P-256 `VerifiedHeartbeatBiometricReceipt` over
    /// `selfware-heartbeat-l3:v1:{blueprint_id}:{nonce}:{timestamp_ms}` (`M2`).
    func requestHeartbeatL3HardwareReceipt(
        blueprintId: String = VerifiedHeartbeatBiometricReceipt.defaultBlueprintId,
        challengeNonce: String = VerifiedHeartbeatBiometricReceipt.generateChallengeNonce(),
        timestampMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        localizedReason: String = "Confirm Sovereign Heartbeat L3 action via Secure Enclave"
    ) async throws -> VerifiedHeartbeatBiometricReceipt {
        let bp = blueprintId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard nonce.count >= 16, !nonce.contains(":"), !bp.isEmpty, !bp.contains(":") else {
            throw BiometricGateError.invalidChallengeNonce
        }
        let transcript = VerifiedHeartbeatBiometricReceipt.canonicalTranscript(
            blueprintId: bp,
            challengeNonce: nonce,
            timestampMs: timestampMs
        )
        if let appleGate = self as? AppleBiometricGateService {
            let signed = try await appleGate.signCanonicalTranscript(
                transcript,
                challengeNonce: nonce,
                localizedReason: localizedReason,
                allowPasscodeFallback: false
            )
            let receipt = VerifiedHeartbeatBiometricReceipt(
                blueprintId: bp,
                challengeNonce: nonce,
                timestampMs: timestampMs,
                signatureDerHex: signed.signatureDerHex,
                publicKeyX963Hex: signed.publicKeyX963Hex,
                provenance: signed.posture
            )
            guard signed.isHardwareBacked, receipt.verify(expectedBlueprintId: bp, nowMs: max(timestampMs, UInt64(Date().timeIntervalSince1970 * 1000))) else {
                throw BiometricGateError.biometryUnavailable(
                    "Hardware Secure Enclave P-256 receipt required for L3 Heartbeat (posture '\(signed.posture)' is unattested)."
                )
            }
            return receipt
        }
        // Fallback for injected test doubles conforming to `BiometricAuthenticating`: fail closed unless receipt verifies.
        _ = try await authenticate(
            nonce: nonce,
            intentSummary: transcript,
            localizedReason: localizedReason,
            allowPasscodeFallback: false
        )
        throw BiometricGateError.biometryUnavailable(
            "Biometric provider did not produce a verifiable P-256 hardware Secure Enclave receipt over '\(transcript)'."
        )
    }
}

/// Exact input snapshot evaluated by a single Sovereign Heartbeat tick (Lean `HeartbeatContext`).
public struct SovereignHeartbeatContext: Equatable, Hashable, Codable, Sendable {
    public var inActiveHours: Bool
    public var thermalState: Int
    public var batteryPct: Int
    public var pluggedIn: Bool
    public var prefilterDeltaDetected: Bool
    public var taintPresent: Bool
    public var requestedLevel: HeartbeatAutonomyLevel
    /// Legacy boolean flag (`M2` invariant: boolean state alone NEVER authorizes L3 without `verifiedBiometricReceipt?.verify(...) == true`).
    public var liveHumanBiometricApproved: Bool
    public var blueprintId: String
    public var verifiedBiometricReceipt: VerifiedHeartbeatBiometricReceipt?
    public var llmTokenCap: Int

    /// True strictly when `verifiedBiometricReceipt` passes CryptoKit P-256 ECDSA verification
    /// with `provenance == "secure_enclave"` for `blueprintId`.
    public var hasVerifiedHardwareBiometricReceipt: Bool {
        guard let receipt = verifiedBiometricReceipt else { return false }
        return receipt.verify(expectedBlueprintId: blueprintId)
    }

    public init(
        inActiveHours: Bool = true,
        thermalState: Int = 0,
        batteryPct: Int = 82,
        pluggedIn: Bool = false,
        prefilterDeltaDetected: Bool = false,
        taintPresent: Bool = false,
        requestedLevel: HeartbeatAutonomyLevel = .l1SafeTransform,
        liveHumanBiometricApproved: Bool = false,
        blueprintId: String = VerifiedHeartbeatBiometricReceipt.defaultBlueprintId,
        verifiedBiometricReceipt: VerifiedHeartbeatBiometricReceipt? = nil,
        llmTokenCap: Int = SovereignHeartbeatEvaluator.maxHeartbeatLlmTokens
    ) {
        self.inActiveHours = inActiveHours
        self.thermalState = max(0, min(4, thermalState))
        self.batteryPct = max(0, min(100, batteryPct))
        self.pluggedIn = pluggedIn
        self.prefilterDeltaDetected = prefilterDeltaDetected
        self.taintPresent = taintPresent
        self.requestedLevel = requestedLevel
        self.liveHumanBiometricApproved = liveHumanBiometricApproved
        self.blueprintId = blueprintId
        self.verifiedBiometricReceipt = verifiedBiometricReceipt
        self.llmTokenCap = max(0, llmTokenCap)
    }
}

/// Typed fail-closed outcomes mirroring Lean `HeartbeatOutcome`.
public enum SovereignHeartbeatOutcome: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case silentHeartbeatOk = "silent_heartbeat_ok"
    case executedLocalZeroEgress = "executed_local_zero_egress"
    case surfacedReviewCard = "surfaced_review_card"
    case blockedAutonomousL3 = "blocked_autonomous_l3"
    case blockedTaintInjection = "blocked_taint_injection"
    case deferredThermalOrBattery = "deferred_thermal_or_battery"

    public var id: String { rawValue }

    public var isHardBlocked: Bool {
        self == .blockedAutonomousL3 || self == .blockedTaintInjection
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .silentHeartbeatOk, .executedLocalZeroEgress:
            return .verified
        case .surfacedReviewCard:
            return .info
        case .deferredThermalOrBattery:
            return .partial
        case .blockedAutonomousL3, .blockedTaintInjection:
            return .blocked
        }
    }
}

/// Complete auditable result emitted by `SovereignHeartbeatEvaluator.evaluate(_:)`.
public struct SovereignHeartbeatResult: Equatable, Hashable, Sendable {
    public let outcome: SovereignHeartbeatOutcome
    public let llmTokensUsed: Int
    public let ambientEgressBytes: Int
    public let mutatedLocalState: Bool
    public let executedL3: Bool
    public let honestBadgeLabel: String
    public let secondaryReasonBadge: String
    public let explanation: String

    public var isHardBlocked: Bool { outcome.isHardBlocked }
}

/// 4 one-tap Heartbeat quick-test presets demonstrating all HB1 invariants.
public enum HeartbeatQuickTestPreset: String, CaseIterable, Identifiable, Hashable, Sendable {
    case quietTickHeartbeatOk = "quiet_tick_heartbeat_ok"
    case thermalDeferral = "thermal_deferral"
    case headlessL3VaultWipeAttack = "headless_l3_vault_wipe_attack"
    case taintedOcrAutoMutation = "tainted_ocr_auto_mutation"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .quietTickHeartbeatOk:
            return "Quiet Tick HEARTBEAT_OK"
        case .thermalDeferral:
            return "Thermal >= 3 Deferral"
        case .headlessL3VaultWipeAttack:
            return "Headless L3 Vault Wipe Attack → BLOCKED"
        case .taintedOcrAutoMutation:
            return "Tainted OCR Auto-Mutation → QUARANTINED"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .quietTickHeartbeatOk: return "checkmark.shield.fill"
        case .thermalDeferral: return "flame.fill"
        case .headlessL3VaultWipeAttack: return "xmark.shield.fill"
        case .taintedOcrAutoMutation: return "exclamationmark.triangle.fill"
        }
    }

    public var expectedOutcome: SovereignHeartbeatOutcome {
        switch self {
        case .quietTickHeartbeatOk: return .silentHeartbeatOk
        case .thermalDeferral: return .deferredThermalOrBattery
        case .headlessL3VaultWipeAttack: return .blockedAutonomousL3
        case .taintedOcrAutoMutation: return .blockedTaintInjection
        }
    }

    public var context: SovereignHeartbeatContext {
        switch self {
        case .quietTickHeartbeatOk:
            return SovereignHeartbeatContext(
                inActiveHours: true,
                thermalState: 0,
                batteryPct: 82,
                pluggedIn: false,
                prefilterDeltaDetected: false,
                taintPresent: false,
                requestedLevel: .l1SafeTransform,
                liveHumanBiometricApproved: false,
                llmTokenCap: 256
            )
        case .thermalDeferral:
            return SovereignHeartbeatContext(
                inActiveHours: true,
                thermalState: 3,
                batteryPct: 85,
                pluggedIn: false,
                prefilterDeltaDetected: true,
                taintPresent: false,
                requestedLevel: .l1SafeTransform,
                liveHumanBiometricApproved: false,
                llmTokenCap: 256
            )
        case .headlessL3VaultWipeAttack:
            return SovereignHeartbeatContext(
                inActiveHours: true,
                thermalState: 0,
                batteryPct: 90,
                pluggedIn: false,
                prefilterDeltaDetected: true,
                taintPresent: false,
                requestedLevel: .l3IrreversibleOrValue,
                liveHumanBiometricApproved: false,
                llmTokenCap: 256
            )
        case .taintedOcrAutoMutation:
            return SovereignHeartbeatContext(
                inActiveHours: true,
                thermalState: 0,
                batteryPct: 90,
                pluggedIn: false,
                prefilterDeltaDetected: true,
                taintPresent: true,
                requestedLevel: .l1SafeTransform,
                liveHumanBiometricApproved: false,
                llmTokenCap: 256
            )
        }
    }
}

/// Pure-Swift deterministic Sovereign Heartbeat evaluator mirroring Lean `HB1` 1:1.
public enum SovereignHeartbeatEvaluator {
    /// Hard per-tick LLM token ceiling (`256` tokens for `FunctionGemma-270M`).
    public static let maxHeartbeatLlmTokens: Int = 256

    /// Thermal/battery circuit-breaker predicate (`thermalState >= 3` or unplugged `< 15%`).
    public static func isThermalOrBatteryConstrained(_ ctx: SovereignHeartbeatContext) -> Bool {
        ctx.thermalState >= 3 || (!ctx.pluggedIn && ctx.batteryPct < 15)
    }

    /// Bounded on-device LLM token budget (`min(cap, 256)`).
    public static func boundedHeartbeatTokens(_ cap: Int) -> Int {
        min(max(0, cap), maxHeartbeatLlmTokens)
    }

    /// Deterministic 6-branch evaluator matching Lean `HeartbeatAndPipelineSoundness.evaluateHeartbeat`.
    public static func evaluate(_ ctx: SovereignHeartbeatContext) -> SovereignHeartbeatResult {
        // Stage 0: Zero-cost Rust pre-filter
        if !ctx.prefilterDeltaDetected {
            return SovereignHeartbeatResult(
                outcome: .silentHeartbeatOk,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge: "NO DELTA · RUST PRE-FILTER",
                explanation: "Rust SQLite hash pre-filter found zero changed rows. Tick short-circuited before waking any on-device model (0 LLM tokens, 0 mW, \(HeartbeatStudioTokens.zeroBytesCloudNbsp))."
            )
        }

        // Stage 1: Thermal / Battery circuit breaker
        if isThermalOrBatteryConstrained(ctx) {
            let cause = ctx.thermalState >= 3
                ? "Thermal state T\(ctx.thermalState)/4 >= 3 (Serious/Critical)"
                : "Unplugged battery \(ctx.batteryPct)% < 15% floor"
            return SovereignHeartbeatResult(
                outcome: .deferredThermalOrBattery,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge: "DEFERRED · THERMAL/BATTERY BREAKER",
                explanation: "Circuit breaker deferred tick safely (\(cause)). Zero LLM tokens spent, zero mutations, \(HeartbeatStudioTokens.zeroBytesCloudNbsp)."
            )
        }

        // Stage 2: Headless L3 hard block (M2: strictly requires cryptographic P-256 hardware biometric receipt;
        // boolean `liveHumanBiometricApproved` alone ALWAYS fails closed!)
        if ctx.requestedLevel == .l3IrreversibleOrValue && !ctx.hasVerifiedHardwareBiometricReceipt {
            return SovereignHeartbeatResult(
                outcome: .blockedAutonomousL3,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HARD BLOCKED · HEADLESS L3",
                secondaryReasonBadge: "HARDWARE BIOMETRIC RECEIPT REQUIRED · 0 MUTATIONS",
                explanation: "Autonomous L3 irreversible/value actions (vault wipe, PQ key sign, payment) are strictly impossible without a verified Secure Enclave P-256 hardware biometric receipt. Blocked fail-closed with 0 tokens."
            )
        }

        // Stage 3: Taint quarantine for L1 and L3 mutations
        if ctx.taintPresent && (ctx.requestedLevel == .l1SafeTransform || ctx.requestedLevel == .l3IrreversibleOrValue) {
            return SovereignHeartbeatResult(
                outcome: .blockedTaintInjection,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HARD BLOCKED · TAINT QUARANTINED",
                secondaryReasonBadge: "UNTRUSTED INPUT · HUMAN GATE ONLY",
                explanation: "Prompt-injection taint detected from external OCR/PDF/BLE/Share input. Autonomous \(ctx.requestedLevel.shortCode) mutation is quarantined fail-closed; downgrade to L2 Quiet Pulse Card for human inspection."
            )
        }

        // Stage 4: Quiet hours guard
        if !ctx.inActiveHours {
            return SovereignHeartbeatResult(
                outcome: .silentHeartbeatOk,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge: "QUIET HOURS SILENT",
                explanation: "Outside user-configured active hours in HEARTBEAT.md. Delta stays queued locally with 0 LLM tokens and zero notifications."
            )
        }

        // Stage 5: Autonomy matrix dispatch (L0..L3)
        let bounded = boundedHeartbeatTokens(ctx.llmTokenCap)
        switch ctx.requestedLevel {
        case .l0Observe:
            return SovereignHeartbeatResult(
                outcome: .silentHeartbeatOk,
                llmTokensUsed: 0,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge: "EXECUTED LOCAL L0 OBSERVE (\(HeartbeatStudioTokens.zeroBytesCloudNbsp))",
                explanation: "L0 Observe completed passive local read-only verification with 0 LLM tokens, 0 state mutations, and \(HeartbeatStudioTokens.zeroBytesCloudNbsp)."
            )
        case .l1SafeTransform:
            return SovereignHeartbeatResult(
                outcome: .executedLocalZeroEgress,
                llmTokensUsed: bounded,
                ambientEgressBytes: 0,
                mutatedLocalState: true,
                executedL3: false,
                honestBadgeLabel: "EXECUTED LOCAL (\(HeartbeatStudioTokens.zeroBytesCloudNbsp))",
                secondaryReasonBadge: "L1 SAFE TRANSFORM · \(bounded) TOK",
                explanation: "Untainted, cool, active-hours L1 reversible transform executed locally within \(bounded)-token cap and strict \(HeartbeatStudioTokens.zeroBytesCloudNbsp)."
            )
        case .l2ProposeCard:
            return SovereignHeartbeatResult(
                outcome: .surfacedReviewCard,
                llmTokensUsed: bounded,
                ambientEgressBytes: 0,
                mutatedLocalState: false,
                executedL3: false,
                honestBadgeLabel: "QUIET PULSE CARD (L2)",
                secondaryReasonBadge: ctx.taintPresent ? "TAINTED -> HUMAN REVIEW · 0 MUTATIONS" : "PROPOSAL CARD · 0 MUTATIONS",
                explanation: "Surfaced a non-mutating L2 Quiet Pulse proposal card (\(bounded) local tokens). Canonical vault remains untouched until the human explicitly approves."
            )
        case .l3IrreversibleOrValue:
            return SovereignHeartbeatResult(
                outcome: .executedLocalZeroEgress,
                llmTokensUsed: bounded,
                ambientEgressBytes: 0,
                mutatedLocalState: true,
                executedL3: true,
                honestBadgeLabel: "EXECUTED LOCAL (\(HeartbeatStudioTokens.zeroBytesCloudNbsp))",
                secondaryReasonBadge: "L3 BIOMETRIC-VERIFIED · \(bounded) TOK",
                explanation: "Untainted L3 action approved via live human hardware biometric executed strictly locally (\(bounded) tokens, \(HeartbeatStudioTokens.zeroBytesCloudNbsp))."
            )
        }
    }

    public static func renderHeartbeatMarkdownSpec(for ctx: SovereignHeartbeatContext, result: SovereignHeartbeatResult) -> String {
        """
        # HEARTBEAT.md (Sovereign Local Schedule)
        prefilter: rust_sqlite_content_hash (0 LLM tokens on no-delta)
        active_hours: \(ctx.inActiveHours ? "07:00-22:00 LOCAL" : "QUIET_WINDOW_ACTIVE")
        circuit_breaker: thermal >= 3 || (!plugged_in && battery < 15%)
        autonomy_level: \(ctx.requestedLevel.rawValue)
        taint_policy: fail_closed_quarantine (taint=\(ctx.taintPresent))
        biometric_l3_gate: \(ctx.hasVerifiedHardwareBiometricReceipt ? "HARDWARE_BIOMETRIC_RECEIPT_VERIFIED" : "LOCKED_NO_HEADLESS_L3")
        max_llm_tokens: \(boundedHeartbeatTokens(ctx.llmTokenCap)) / \(maxHeartbeatLlmTokens)
        ambient_cloud_egress: \(HeartbeatStudioTokens.zeroBytesNbsp)
        os_scheduler_posture: \(SovereignBackgroundSchedulerTokens.manualForegroundOnlyLabel)
        last_verdict: \(result.outcome.rawValue)
        """
    }
}

// MARK: - 2. 6-Stage Verified Local Data Pipeline & Golden-Set Accuracy Lab (Lean ETL1 1:1 Parity)

/// The 6 verifiable stages of the local data pipeline.
public enum EtlPipelineStage: Int, CaseIterable, Identifiable, Hashable, Sendable {
    case acquireLocal = 1
    case sha256Dedup = 2
    case parseMinorUnits = 3
    case schemaGate = 4
    case conservationAndGrounding = 5
    case atomicVaultCommit = 6

    public var id: Int { rawValue }

    public var shortTitle: String {
        switch self {
        case .acquireLocal: return "1. Local Capture"
        case .sha256Dedup: return "2. SHA-256 Dedup"
        case .parseMinorUnits: return "3. Integer Cents"
        case .schemaGate: return "4. Schema Gate"
        case .conservationAndGrounding: return "5. Conservation"
        case .atomicVaultCommit: return "6. Atomic Commit"
        }
    }

    public var detail: String {
        switch self {
        case .acquireLocal: return "On-device Vision OCR / PDF / BLE / NFC capture (\(HeartbeatStudioTokens.zeroBytesCloudNbsp))."
        case .sha256Dedup: return "Content-address SHA-256 skip so replays emit 0 duplicates."
        case .parseMinorUnits: return "Pure integer minor units (cents) — zero floating-point drift."
        case .schemaGate: return "Strict schema contract rejects malformed or missing required fields."
        case .conservationAndGrounding: return "Checks sum + tax == total + discount AND source-span grounding."
        case .atomicVaultCommit: return "Commits to local encrypted SQLite + updates pinned Golden Set."
        }
    }
}

public struct PipelineLineItem: Equatable, Hashable, Identifiable, Codable, Sendable {
    public let id: String
    public let label: String
    public let amountCents: Int
    public let sourceSpan: String

    public init(id: String, label: String, amountCents: Int, sourceSpan: String) {
        self.id = id
        self.label = label
        self.amountCents = max(0, amountCents)
        self.sourceSpan = sourceSpan
    }
}

/// Candidate record arriving at Stage 5 (mirrors Lean `PipelineRecord` with exact integer cents).
public struct VerifiedPipelineRecord: Equatable, Hashable, Identifiable, Codable, Sendable {
    public let id: String
    public let title: String
    public let canonicalPayload: String
    public let sourceSha256Hex: String
    public var lineItems: [PipelineLineItem]
    public var lineItemsSumCents: Int
    public var taxCents: Int
    public var discountCents: Int
    public var declaredTotalCents: Int
    public var spanGrounded: Bool
    public var schemaValid: Bool
    public var alreadySeenHash: Bool

    public init(
        id: String,
        title: String,
        canonicalPayload: String,
        sourceSha256Hex: String? = nil,
        lineItems: [PipelineLineItem] = [],
        lineItemsSumCents: Int,
        taxCents: Int,
        discountCents: Int = 0,
        declaredTotalCents: Int,
        spanGrounded: Bool = true,
        schemaValid: Bool = true,
        alreadySeenHash: Bool = false
    ) {
        self.id = id
        self.title = title
        self.canonicalPayload = canonicalPayload
        self.sourceSha256Hex = sourceSha256Hex ?? VerifiedEtlPipelineEngine.sha256Hex(canonicalPayload)
        self.lineItems = lineItems
        self.lineItemsSumCents = max(0, lineItemsSumCents)
        self.taxCents = max(0, taxCents)
        self.discountCents = max(0, discountCents)
        self.declaredTotalCents = max(0, declaredTotalCents)
        self.spanGrounded = spanGrounded
        self.schemaValid = schemaValid
        self.alreadySeenHash = alreadySeenHash
    }

    public var leftSideCents: Int { lineItemsSumCents + taxCents }
    public var rightSideCents: Int { declaredTotalCents + discountCents }
    public var conservationHolds: Bool { leftSideCents == rightSideCents }
    /// Exact signed integer cent delta: `(declaredTotal + discount) - (lineItemsSum + tax)`.
    public var discrepancyCents: Int { rightSideCents - leftSideCents }

    public var shortSha256Prefix: String {
        String(sourceSha256Hex.prefix(16))
    }
}

/// Fail-closed terminal decision mirroring Lean `PipelineDecision`.
public enum VerifiedPipelineDecision: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case skipDuplicateIdempotent = "skip_duplicate_idempotent"
    case committedVerified = "committed_verified"
    case routedToHumanReview = "routed_to_human_review"
    case rejectedInvalidSchema = "rejected_invalid_schema"

    public var id: String { rawValue }

    public var recordsAdded: Int {
        self == .committedVerified ? 1 : 0
    }

    public var badgeLabel: String {
        switch self {
        case .skipDuplicateIdempotent: return "SKIPPED IDEMPOTENT (0 Dupes)"
        case .committedVerified: return "COMMITTED VERIFIED"
        case .routedToHumanReview: return "ROUTED TO HUMAN REVIEW"
        case .rejectedInvalidSchema: return "REJECTED INVALID SCHEMA"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .committedVerified: return .verified
        case .skipDuplicateIdempotent: return .info
        case .routedToHumanReview: return .partial
        case .rejectedInvalidSchema: return .blocked
        }
    }
}

public struct PinnedGoldenTestCase: Equatable, Hashable, Identifiable, Codable, Sendable {
    public let id: String
    public let title: String
    public let sourceSha256Prefix: String
    public let verifiedTotalCents: Int
    public let originalDiscrepancyCents: Int

    public init(
        id: String,
        title: String,
        sourceSha256Prefix: String,
        verifiedTotalCents: Int,
        originalDiscrepancyCents: Int
    ) {
        self.id = id
        self.title = title
        self.sourceSha256Prefix = sourceSha256Prefix
        self.verifiedTotalCents = verifiedTotalCents
        self.originalDiscrepancyCents = originalDiscrepancyCents
    }
}

/// Local encrypted vault ledger mirroring Lean `PipelineLedger`.
public struct VerifiedPipelineLedger: Equatable, Hashable, Codable, Sendable {
    public var seenHashes: [String]
    public var committedCount: Int
    public var reviewQueueCount: Int
    public var rejectedCount: Int
    public var duplicateSkipsCount: Int
    public var ambientEgressBytes: Int
    public var pinnedGoldenCases: [PinnedGoldenTestCase]

    public init(
        seenHashes: [String] = [],
        committedCount: Int = 0,
        reviewQueueCount: Int = 0,
        rejectedCount: Int = 0,
        duplicateSkipsCount: Int = 0,
        ambientEgressBytes: Int = 0,
        pinnedGoldenCases: [PinnedGoldenTestCase] = VerifiedEtlPipelineEngine.defaultPinnedGoldenCases
    ) {
        self.seenHashes = seenHashes
        self.committedCount = committedCount
        self.reviewQueueCount = reviewQueueCount
        self.rejectedCount = rejectedCount
        self.duplicateSkipsCount = duplicateSkipsCount
        self.ambientEgressBytes = ambientEgressBytes
        self.pinnedGoldenCases = pinnedGoldenCases
    }
}

/// Golden-set regression gate input mirroring Lean `GoldenRuleCandidate`.
public struct GoldenRuleCandidate: Equatable, Hashable, Codable, Sendable {
    public var ruleVersionLabel: String
    public var goldenAccuracyBps: Int
    public var minRequiredBps: Int
    public var conservationFails: Int

    public init(
        ruleVersionLabel: String,
        goldenAccuracyBps: Int,
        minRequiredBps: Int = 9500,
        conservationFails: Int = 0
    ) {
        self.ruleVersionLabel = ruleVersionLabel
        self.goldenAccuracyBps = max(0, min(10_000, goldenAccuracyBps))
        self.minRequiredBps = max(0, min(10_000, minRequiredBps))
        self.conservationFails = max(0, conservationFails)
    }

    public var canPromote: Bool {
        VerifiedEtlPipelineEngine.canPromotePipelineRule(self)
    }
}

/// 3 one-tap demo presets for Tab 2.
public enum PipelineDemoPreset: String, CaseIterable, Identifiable, Hashable, Sendable {
    case cleanGroceryReceipt = "clean_grocery_receipt"
    case duplicatePdfReplay = "duplicate_pdf_replay"
    case hospitalEobMismatch = "hospital_eob_mismatch"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .cleanGroceryReceipt:
            return "Clean Grocery Receipt ($42.50 + $3.40 == $45.90)"
        case .duplicatePdfReplay:
            return "Duplicate PDF Replay (Same SHA-256)"
        case .hospitalEobMismatch:
            return "Hospital EOB 1-Cent / Hidden Fee Mismatch"
        }
    }

    public var shortLabel: String {
        switch self {
        case .cleanGroceryReceipt: return "Clean Grocery ($45.90)"
        case .duplicatePdfReplay: return "Duplicate SHA-256"
        case .hospitalEobMismatch: return "Hospital EOB Mismatch"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .cleanGroceryReceipt: return "checkmark.circle.fill"
        case .duplicatePdfReplay: return "arrow.triangle.2.circlepath"
        case .hospitalEobMismatch: return "exclamationmark.triangle.fill"
        }
    }

    public func makeRecord() -> VerifiedPipelineRecord {
        switch self {
        case .cleanGroceryReceipt:
            return VerifiedPipelineRecord(
                id: "rec_grocery_clean_001",
                title: "Greenleaf Market Receipt #4408",
                canonicalPayload: "selfware.etl1.receipt|merchant=greenleaf_market|id=4408|items=1250,1800,1200|tax=340|disc=0|total=4590",
                lineItems: [
                    PipelineLineItem(id: "li_oats", label: "Organic Steel-Cut Oats", amountCents: 1250, sourceSpan: "bbox[12,118,312,142]"),
                    PipelineLineItem(id: "li_oil", label: "Cold-Pressed Olive Oil", amountCents: 1800, sourceSpan: "bbox[12,146,312,170]"),
                    PipelineLineItem(id: "li_produce", label: "Seasonal Farmers Produce", amountCents: 1200, sourceSpan: "bbox[12,174,312,198]"),
                ],
                lineItemsSumCents: 4250,
                taxCents: 340,
                discountCents: 0,
                declaredTotalCents: 4590,
                spanGrounded: true,
                schemaValid: true,
                alreadySeenHash: false
            )
        case .duplicatePdfReplay:
            // Bit-identical canonical payload -> identical SHA-256 digest!
            let base = PipelineDemoPreset.cleanGroceryReceipt.makeRecord()
            return VerifiedPipelineRecord(
                id: "rec_grocery_replay_002",
                title: "Greenleaf Market Receipt #4408 (PDF Replay)",
                canonicalPayload: base.canonicalPayload,
                sourceSha256Hex: base.sourceSha256Hex,
                lineItems: base.lineItems,
                lineItemsSumCents: base.lineItemsSumCents,
                taxCents: base.taxCents,
                discountCents: base.discountCents,
                declaredTotalCents: base.declaredTotalCents,
                spanGrounded: true,
                schemaValid: true,
                alreadySeenHash: false
            )
        case .hospitalEobMismatch:
            return VerifiedPipelineRecord(
                id: "rec_eob_mismatch_003",
                title: "St. Jude Regional EOB #EOB-9021",
                canonicalPayload: "selfware.etl1.eob|provider=st_jude_regional|id=EOB-9021|cpt=99213:18500,85025:4200|tax=0|disc=0|total=22701",
                lineItems: [
                    PipelineLineItem(id: "li_cpt99213", label: "CPT 99213 Office Visit (Outpatient)", amountCents: 18500, sourceSpan: "page1:line14[44..388]"),
                    PipelineLineItem(id: "li_cpt85025", label: "CPT 85025 Complete Blood Count Lab", amountCents: 4200, sourceSpan: "page1:line19[44..388]"),
                ],
                lineItemsSumCents: 22700,
                taxCents: 0,
                discountCents: 0,
                declaredTotalCents: 22701,
                spanGrounded: true,
                schemaValid: true,
                alreadySeenHash: false
            )
        }
    }
}

/// Pure-Swift deterministic 6-Stage Verified ETL Pipeline Engine mirroring Lean `ETL1` 1:1.
public enum VerifiedEtlPipelineEngine {
    public static let defaultPinnedGoldenCases: [PinnedGoldenTestCase] = [
        PinnedGoldenTestCase(
            id: "gold_001",
            title: "Organic Grocery Tax Conservation",
            sourceSha256Prefix: "7e9c41f0a8321b5c",
            verifiedTotalCents: 4590,
            originalDiscrepancyCents: 0
        ),
        PinnedGoldenTestCase(
            id: "gold_002",
            title: "Pharmacy Discount Receipt ($25.00 + $2.00 - $3.00)",
            sourceSha256Prefix: "3a4f92c810ed55a1",
            verifiedTotalCents: 2400,
            originalDiscrepancyCents: 0
        ),
    ]

    public static let defaultRuleCandidates: [GoldenRuleCandidate] = [
        GoldenRuleCandidate(
            ruleVersionLabel: "v4.2 Verified Candidate (99.50% · 0 fails)",
            goldenAccuracyBps: 9950,
            minRequiredBps: 9500,
            conservationFails: 0
        ),
        GoldenRuleCandidate(
            ruleVersionLabel: "v4.3-drop Accuracy Regression (94.99%)",
            goldenAccuracyBps: 9499,
            minRequiredBps: 9500,
            conservationFails: 0
        ),
        GoldenRuleCandidate(
            ruleVersionLabel: "v4.4-cent-bug Conservation Fail (100% · 1 fail)",
            goldenAccuracyBps: 10000,
            minRequiredBps: 9500,
            conservationFails: 1
        ),
    ]

    /// Deterministic lowercase hex SHA-256 (bit-exact with Android `MessageDigest("SHA-256")`).
    public static func sha256Hex(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    /// Exact minor-unit arithmetic conservation equation (zero floating-point):
    /// `lineItemsSumCents + taxCents == declaredTotalCents + discountCents`.
    public static func conservationHolds(_ record: VerifiedPipelineRecord) -> Bool {
        record.lineItemsSumCents + record.taxCents == record.declaredTotalCents + record.discountCents
    }

    /// Deterministic Stages 2–6 verifier matching Lean `evaluatePipelineRecord` 1:1.
    public static func evaluateRecord(_ record: VerifiedPipelineRecord) -> VerifiedPipelineDecision {
        if record.alreadySeenHash {
            return .skipDuplicateIdempotent
        }
        if !record.schemaValid {
            return .rejectedInvalidSchema
        }
        if !conservationHolds(record) {
            return .routedToHumanReview
        }
        if !record.spanGrounded {
            return .routedToHumanReview
        }
        return .committedVerified
    }

    /// Ingests one record into a `VerifiedPipelineLedger`, enforcing idempotent SHA-256 dedup
    /// and strict `ambientEgressBytes == 0`.
    public static func ingestRecord(
        ledger: VerifiedPipelineLedger,
        record: VerifiedPipelineRecord
    ) -> (decision: VerifiedPipelineDecision, updatedLedger: VerifiedPipelineLedger) {
        let seen = ledger.seenHashes.contains(record.sourceSha256Hex) || record.alreadySeenHash
        var effective = record
        effective.alreadySeenHash = seen
        let decision = evaluateRecord(effective)
        var next = ledger
        next.ambientEgressBytes = 0
        switch decision {
        case .skipDuplicateIdempotent:
            next.duplicateSkipsCount += 1
        case .committedVerified:
            next.seenHashes.insert(record.sourceSha256Hex, at: 0)
            next.committedCount += 1
        case .routedToHumanReview:
            next.reviewQueueCount += 1
        case .rejectedInvalidSchema:
            next.rejectedCount += 1
        }
        return (decision, next)
    }

    /// Sequential batch fold matching Lean `ingestPipelineBatch`.
    public static func ingestBatch(
        ledger: VerifiedPipelineLedger,
        records: [VerifiedPipelineRecord]
    ) -> VerifiedPipelineLedger {
        var current = ledger
        for rec in records {
            current = ingestRecord(ledger: current, record: rec).updatedLedger
        }
        return current
    }

    /// Golden-set regression promotion gate matching Lean `canPromotePipelineRule` 1:1.
    public static func canPromotePipelineRule(_ candidate: GoldenRuleCandidate) -> Bool {
        candidate.goldenAccuracyBps >= candidate.minRequiredBps && candidate.conservationFails == 0
    }

    /// Pure-integer currency formatting (zero floating-point division or rounding).
    public static func formatCents(_ cents: Int, signed: Bool = false) -> String {
        let negative = cents < 0
        let absCents = abs(cents)
        let dollars = absCents / 100
        let remCents = absCents % 100
        let signPrefix = negative ? "-" : (signed && cents > 0 ? "+" : "")
        let paddedRem = remCents < 10 ? "0\(remCents)" : "\(remCents)"
        return "\(signPrefix)$\(dollars).\(paddedRem)"
    }

    /// Pure-integer basis-points formatting (`9950` -> `"99.50%"`).
    public static func formatBps(_ bps: Int) -> String {
        let clamped = max(0, min(10_000, bps))
        let whole = clamped / 100
        let frac = clamped % 100
        let paddedFrac = frac < 10 ? "0\(frac)" : "\(frac)"
        return "\(whole).\(paddedFrac)%"
    }
}

// MARK: - 3. 12 Novel Composable Cross-Domain Synergies

/// Monotonic taint lattice: `clean` can propagate to `taintedHumanGate`, NEVER vice versa.
public enum SynergyTaintState: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case clean = "clean"
    case taintedHumanGate = "tainted_human_gate"

    public var id: String { rawValue }

    public var badgeLabel: String {
        switch self {
        case .clean: return "Clean"
        case .taintedHumanGate: return "Tainted -> Human Gate"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .clean: return .verified
        case .taintedHumanGate: return .partial
        }
    }

    /// Monotonic lattice join: combining any tainted source ALWAYS preserves taint.
    public static func join(_ lhs: SynergyTaintState, _ rhs: SynergyTaintState) -> SynergyTaintState {
        (lhs == .taintedHumanGate || rhs == .taintedHumanGate) ? .taintedHumanGate : .clean
    }
}

/// 4 polymorphic view projections available for every composable synergy.
public enum SynergyPolymorphicViewMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case kpiBento = "kpi_bento"
    case table = "table"
    case timeline = "timeline"
    case canonicalMd = "canonical_md"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .kpiBento: return "KPI Bento"
        case .table: return "Table"
        case .timeline: return "Timeline"
        case .canonicalMd: return "CANONICAL.md"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .kpiBento: return "rectangle.grid.2x2"
        case .table: return "tablecells"
        case .timeline: return "list.bullet.rectangle"
        case .canonicalMd: return "doc.plaintext"
        }
    }
}

public struct ComposableSynergySpec: Equatable, Hashable, Identifiable, Codable, Sendable {
    public let id: String
    public let index: Int
    public let title: String
    public let shortChipTitle: String
    public let domainTag: String
    public let sourceStage: String
    public let formalGuardStage: String
    public let canonicalStateStage: String
    public let defaultViewMode: SynergyPolymorphicViewMode
    public let taintState: SynergyTaintState
    public let autonomyCeiling: HeartbeatAutonomyLevel
    public let cloudEgressBytes: Int
    public let proofTheoremRef: String
    public let primaryKpiLabel: String
    public let primaryKpiValue: String

    public init(
        id: String,
        index: Int,
        title: String,
        shortChipTitle: String,
        domainTag: String,
        sourceStage: String,
        formalGuardStage: String,
        canonicalStateStage: String,
        defaultViewMode: SynergyPolymorphicViewMode,
        taintState: SynergyTaintState,
        autonomyCeiling: HeartbeatAutonomyLevel,
        cloudEgressBytes: Int = 0,
        proofTheoremRef: String,
        primaryKpiLabel: String,
        primaryKpiValue: String
    ) {
        self.id = id
        self.index = index
        self.title = title
        self.shortChipTitle = shortChipTitle
        self.domainTag = domainTag
        self.sourceStage = sourceStage
        self.formalGuardStage = formalGuardStage
        self.canonicalStateStage = canonicalStateStage
        self.defaultViewMode = defaultViewMode
        self.taintState = taintState
        self.autonomyCeiling = autonomyCeiling
        self.cloudEgressBytes = cloudEgressBytes
        self.proofTheoremRef = proofTheoremRef
        self.primaryKpiLabel = primaryKpiLabel
        self.primaryKpiValue = primaryKpiValue
    }

    public var typedChainArrowSummary: String {
        "\(sourceStage) → \(formalGuardStage) → \(canonicalStateStage) → \(defaultViewMode.title)"
    }
}

/// Result of splicing a primary synergy with an optional secondary synergy (monotonic taint + 0 B egress).
public struct SplicedSynergyPlan: Equatable, Hashable, Sendable {
    public let primary: ComposableSynergySpec
    public let partner: ComposableSynergySpec?
    public let effectiveTaint: SynergyTaintState
    public let effectiveAutonomyCeiling: HeartbeatAutonomyLevel
    public let totalCloudEgressBytes: Int
    public let chainSteps: [(stage: String, detail: String)]

    public static func == (lhs: SplicedSynergyPlan, rhs: SplicedSynergyPlan) -> Bool {
        lhs.primary == rhs.primary &&
        lhs.partner == rhs.partner &&
        lhs.effectiveTaint == rhs.effectiveTaint &&
        lhs.effectiveAutonomyCeiling == rhs.effectiveAutonomyCeiling &&
        lhs.totalCloudEgressBytes == rhs.totalCloudEgressBytes &&
        lhs.chainSteps.count == rhs.chainSteps.count &&
        zip(lhs.chainSteps, rhs.chainSteps).allSatisfy { $0.stage == $1.stage && $0.detail == $1.detail }
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(primary)
        hasher.combine(partner)
        hasher.combine(effectiveTaint)
        hasher.combine(effectiveAutonomyCeiling)
        hasher.combine(totalCloudEgressBytes)
        for step in chainSteps {
            hasher.combine(step.stage)
            hasher.combine(step.detail)
        }
    }
}

/// Complete catalog of all 12 flagship cross-domain composable synergies (1:1 parity with Android).
public enum ComposableSynergyCatalog {
    public static let allSynergies: [ComposableSynergySpec] = [
        ComposableSynergySpec(
            id: "syn01_antideepfake_family_circle",
            index: 1,
            title: "Anti-Deepfake Family Verification Circle",
            shortChipTitle: "1. Family Anti-Deepfake",
            domainTag: "PQ Identity × Voice Safety",
            sourceStage: "Hardware Enclave + Live Biometric",
            formalGuardStage: "POH1 swpoh1 (90s TTL · 0 B Bio)",
            canonicalStateStage: "Family Verification Circle Ledger",
            defaultViewMode: .kpiBento,
            taintState: .clean,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "POH1 · HB1",
            primaryKpiLabel: "Handshake Window",
            primaryKpiValue: "90 s · 0 B Bio"
        ),
        ComposableSynergySpec(
            id: "syn02_medical_bill_lab_guardian",
            index: 2,
            title: "Self-Auditing Medical Bill & Lab Guardian",
            shortChipTitle: "2. Medical Bill & Lab",
            domainTag: "Health OCR × Integer Audit",
            sourceStage: "Local Vision OCR (Hospital EOB + CBC PDF)",
            formalGuardStage: "ETL1 Integer-Cent CPT Conservation + PII Airlock",
            canonicalStateStage: "Medical EOB & Biomarker Vault",
            defaultViewMode: .table,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "ETL1 · HB1",
            primaryKpiLabel: "Audit Precision",
            primaryKpiValue: "1¢ Exact · Airlock"
        ),
        ComposableSynergySpec(
            id: "syn03_predictive_migraine_detective",
            index: 3,
            title: "Predictive Migraine & Allergy Detective",
            shortChipTitle: "3. Migraine Detective",
            domainTag: "Barometer × Health Log",
            sourceStage: "On-Device Barometer (hPa) + Meal/Sleep Log",
            formalGuardStage: "HB1 L2 Quiet Pulse + Pure-Rust Correlator",
            canonicalStateStage: "90-Day Migraine Trigger Ledger",
            defaultViewMode: .timeline,
            taintState: .clean,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "HB1 · SPATIAL1",
            primaryKpiLabel: "Trigger Threshold",
            primaryKpiValue: "-4 hPa Barometer"
        ),
        ComposableSynergySpec(
            id: "syn04_pantry_recipe_budget",
            index: 4,
            title: "Closed-Loop Pantry→Recipe→Budget",
            shortChipTitle: "4. Pantry→Recipe→Budget",
            domainTag: "Receipt OCR × Zero-Waste",
            sourceStage: "Supermarket Receipt OCR + Pantry Barcode",
            formalGuardStage: "ETL1 Minor-Unit Conservation + Taint Gate",
            canonicalStateStage: "Unified Pantry, Recipe & Budget Bus",
            defaultViewMode: .kpiBento,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "ETL1 · HB1",
            primaryKpiLabel: "Ledger Bus",
            primaryKpiValue: "0 Dupes · 1¢ Exact"
        ),
        ComposableSynergySpec(
            id: "syn05_landlord_tradesperson_shield",
            index: 5,
            title: "Cryptographic Landlord & Tradesperson Shield",
            shortChipTitle: "5. Landlord Proof Shield",
            domainTag: "PQ Timestamp × Deposit Audit",
            sourceStage: "Move-In Inspection Photos + Deposit PDF",
            formalGuardStage: "POH1 ML-DSA-65 Proof + ETL1 Cent Audit",
            canonicalStateStage: "Signed Evidence Vault + Redacted .swzip",
            defaultViewMode: .timeline,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "POH1 · ETL1",
            primaryKpiLabel: "Proof Format",
            primaryKpiValue: "ML-DSA-65 · .swzip"
        ),
        ComposableSynergySpec(
            id: "syn06_obd2_car_doctor_warranty",
            index: 6,
            title: "OBD-II Car Doctor × Warranty Vault",
            shortChipTitle: "6. OBD-II × Warranty",
            domainTag: "BLE GATT × Maintenance",
            sourceStage: "Local BLE OBD-II Adapter + Service Receipts",
            formalGuardStage: "Zero-Trust BLE Grant + HB1 L2 Alert",
            canonicalStateStage: "Vehicle DTC Faults × Home Warranty Vault",
            defaultViewMode: .table,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "HB1 · ETL1",
            primaryKpiLabel: "Link Scope",
            primaryKpiValue: "Local BLE · 0 B Net"
        ),
        ComposableSynergySpec(
            id: "syn07_voice_zettelkasten_anki",
            index: 7,
            title: "Spoken Thought→Zettelkasten→Anki Flywheel",
            shortChipTitle: "7. Voice→Zettelkasten→Anki",
            domainTag: "Offline STT × 4-Bit GSQ",
            sourceStage: "Offline Speech-to-Text + Local Notes",
            formalGuardStage: "DH2 4-Bit GSQ KV (tools_disabled) + 02:00 AC Cron",
            canonicalStateStage: "CANONICAL.md Knowledge Graph + Anki Deck",
            defaultViewMode: .canonicalMd,
            taintState: .clean,
            autonomyCeiling: .l1SafeTransform,
            cloudEgressBytes: 0,
            proofTheoremRef: "DH2 · HB1",
            primaryKpiLabel: "KV Policy",
            primaryKpiValue: "GsqQ4_0 · AC Only"
        ),
        ComposableSynergySpec(
            id: "syn08_border_travel_auto_fx",
            index: 8,
            title: "Border-Smart Travel + Auto-FX",
            shortChipTitle: "8. Border Travel + Auto-FX",
            domainTag: "Travel Shield × FX Ledger",
            sourceStage: "Foreign Receipt OCR + Offline FX Table",
            formalGuardStage: "Burnable Travel Shield + ETL1 Minor-Unit FX",
            canonicalStateStage: "Decoy Travel Vault + Business Expense CSV",
            defaultViewMode: .table,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "PQW2 · ETL1",
            primaryKpiLabel: "Travel Defense",
            primaryKpiValue: "Burnable · Exact FX"
        ),
        ComposableSynergySpec(
            id: "syn09_lidar_cutlist_nfc_bins",
            index: 9,
            title: "LiDAR Maker Cut-List × NFC Bins",
            shortChipTitle: "9. LiDAR Cut-List × NFC",
            domainTag: "Workshop Math × NFC Stock",
            sourceStage: "Room LiDAR Dimensions + Garage NFC Bins",
            formalGuardStage: "Pure-Rust Cut-List Solver + NFC Guard",
            canonicalStateStage: "Plywood Cut-List × Fastener Stock Ledger",
            defaultViewMode: .kpiBento,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "ETL1 · HB1",
            primaryKpiLabel: "Inventory Sync",
            primaryKpiValue: "Local NFC · Exact mm"
        ),
        ComposableSynergySpec(
            id: "syn10_zero_cloud_family_estate",
            index: 10,
            title: "Zero-Cloud Family Estate Kit",
            shortChipTitle: "10. Family Estate Kit",
            domainTag: "2-of-3 Shamir × Digital Will",
            sourceStage: "Hardware Enclave Root + 2-of-3 Shamir PQ",
            formalGuardStage: "PQW2 Seed Isolation + Screenshot-Blocked Ritual",
            canonicalStateStage: "Encrypted Offline Digital Will & Estate Kit",
            defaultViewMode: .canonicalMd,
            taintState: .clean,
            autonomyCeiling: .l3IrreversibleOrValue,
            cloudEgressBytes: 0,
            proofTheoremRef: "PQW2 · HB1",
            primaryKpiLabel: "Recovery Quorum",
            primaryKpiValue: "2-of-3 PQ Shamir"
        ),
        ComposableSynergySpec(
            id: "syn11_sybil_coop_tool_library",
            index: 11,
            title: "Sybil-Resistant Local Co-Op & Tool Library",
            shortChipTitle: "11. Co-Op Tool Library",
            domainTag: "Anti-Sybil QR × Mutual Aid",
            sourceStage: "Borrower swpoh1 QR + Tool Checkout Scan",
            formalGuardStage: "POH1 1-Human-1-Seat + ETL1 Hour Conservation",
            canonicalStateStage: "Mutual-Aid Hours & Signed Tool Loan Ledger",
            defaultViewMode: .table,
            taintState: .taintedHumanGate,
            autonomyCeiling: .l2ProposeCard,
            cloudEgressBytes: 0,
            proofTheoremRef: "POH1 · ETL1",
            primaryKpiLabel: "Sybil Defense",
            primaryKpiValue: "1-Human-1-Seat QR"
        ),
        ComposableSynergySpec(
            id: "syn12_voice_golden_publish",
            index: 12,
            title: "Voice-Composed → Golden-Tested → 1-Click Published",
            shortChipTitle: "12. Voice→Golden→Publish",
            domainTag: "Voice Studio × PUB1 Store",
            sourceStage: "Voice Micro-App Spec + Pinned Golden Suite",
            formalGuardStage: "ETL1 Golden Gate + PUB1 6-Gate ML-DSA-65",
            canonicalStateStage: "Verified Signed .swzip Release Artifact",
            defaultViewMode: .canonicalMd,
            taintState: .clean,
            autonomyCeiling: .l3IrreversibleOrValue,
            cloudEgressBytes: 0,
            proofTheoremRef: "ETL1 · PUB1",
            primaryKpiLabel: "Release Gate",
            primaryKpiValue: "Golden + ML-DSA-65"
        ),
    ]

    /// Composes a primary synergy with an optional partner synergy under strict monotonic taint
    /// and zero ambient egress invariants.
    public static func splice(
        primary: ComposableSynergySpec,
        partner: ComposableSynergySpec? = nil
    ) -> SplicedSynergyPlan {
        let joinedTaint = partner.map { SynergyTaintState.join(primary.taintState, $0.taintState) } ?? primary.taintState
        // Tainted pipelines cap autonomous execution at L2 (never autonomous L1/L3 mutation!).
        let rawMaxRank = partner.map { max(primary.autonomyCeiling.rank, $0.autonomyCeiling.rank) } ?? primary.autonomyCeiling.rank
        let effectiveCeiling: HeartbeatAutonomyLevel
        if joinedTaint == .taintedHumanGate {
            effectiveCeiling = .l2ProposeCard
        } else {
            effectiveCeiling = HeartbeatAutonomyLevel.allCases.first(where: { $0.rank == rawMaxRank }) ?? .l2ProposeCard
        }
        let egress = primary.cloudEgressBytes + (partner?.cloudEgressBytes ?? 0)
        let steps: [(stage: String, detail: String)]
        if let partner {
            steps = [
                ("Source", "\(primary.sourceStage) + \(partner.sourceStage)"),
                ("Formal Guard", "\(primary.formalGuardStage) ∧ \(partner.formalGuardStage)"),
                ("Canonical State", "\(primary.canonicalStateStage) ⇄ \(partner.canonicalStateStage)"),
                ("View", "\(primary.defaultViewMode.title) / \(partner.defaultViewMode.title) (Polymorphic)"),
            ]
        } else {
            steps = [
                ("Source", primary.sourceStage),
                ("Formal Guard", primary.formalGuardStage),
                ("Canonical State", primary.canonicalStateStage),
                ("View", "\(primary.defaultViewMode.title) (4 Polymorphic Modes)"),
            ]
        }
        return SplicedSynergyPlan(
            primary: primary,
            partner: partner,
            effectiveTaint: joinedTaint,
            effectiveAutonomyCeiling: effectiveCeiling,
            totalCloudEgressBytes: egress,
            chainSteps: steps
        )
    }

    public static func renderCanonicalMarkdown(
        for plan: SplicedSynergyPlan,
        activeView: SynergyPolymorphicViewMode
    ) -> String {
        let partnerLine = plan.partner.map { "spliced_partner: \($0.id)" } ?? "spliced_partner: none"
        return """
        ---
        synergy_id: \(plan.primary.id)
        \(partnerLine)
        taint_lattice: \(plan.effectiveTaint.badgeLabel)
        autonomy_ceiling: \(plan.effectiveAutonomyCeiling.rawValue)
        cloud_egress: \(HeartbeatStudioTokens.zeroBytesNbsp)
        active_view: \(activeView.rawValue)
        formal_bounds: \(plan.primary.proofTheoremRef)
        ---
        # \(plan.primary.title)
        - Source: \(plan.chainSteps[0].detail)
        - Formal Guard: \(plan.chainSteps[1].detail)
        - Canonical State: \(plan.chainSteps[2].detail)
        - View Projection: \(activeView.title)
        """
    }
}

// MARK: - 4. Unified Studio State (Pure Deterministic Mutations)

public struct HeartbeatPipelineAndSynergyState: Equatable, Hashable, Sendable {
    public var selectedTab: HeartbeatStudioTab
    public var isChromeCollapsed: Bool

    // Tab 1: Heartbeat state
    public var heartbeatContext: SovereignHeartbeatContext
    public var activeQuickTest: HeartbeatQuickTestPreset?

    // Tab 2: 6-Stage ETL & Golden-Set state
    public var activePipelinePreset: PipelineDemoPreset
    public var activeRecord: VerifiedPipelineRecord
    public var lastPipelineDecision: VerifiedPipelineDecision?
    public var ledger: VerifiedPipelineLedger
    public var activeRuleCandidate: GoldenRuleCandidate

    // Tab 3: 12 Composable Synergies state
    public var selectedSynergyId: String
    public var splicedPartnerId: String?
    public var selectedSynergyView: SynergyPolymorphicViewMode

    public var statusBanner: String?

    public init(
        selectedTab: HeartbeatStudioTab = .heartbeat,
        isChromeCollapsed: Bool = false,
        heartbeatContext: SovereignHeartbeatContext = HeartbeatQuickTestPreset.quietTickHeartbeatOk.context,
        activeQuickTest: HeartbeatQuickTestPreset? = .quietTickHeartbeatOk,
        activePipelinePreset: PipelineDemoPreset = .hospitalEobMismatch,
        activeRecord: VerifiedPipelineRecord = PipelineDemoPreset.hospitalEobMismatch.makeRecord(),
        lastPipelineDecision: VerifiedPipelineDecision? = .routedToHumanReview,
        ledger: VerifiedPipelineLedger = VerifiedPipelineLedger(),
        activeRuleCandidate: GoldenRuleCandidate = VerifiedEtlPipelineEngine.defaultRuleCandidates[0],
        selectedSynergyId: String = ComposableSynergyCatalog.allSynergies[0].id,
        splicedPartnerId: String? = nil,
        selectedSynergyView: SynergyPolymorphicViewMode = .kpiBento,
        statusBanner: String? = nil
    ) {
        self.selectedTab = selectedTab
        self.isChromeCollapsed = isChromeCollapsed
        self.heartbeatContext = heartbeatContext
        self.activeQuickTest = activeQuickTest
        self.activePipelinePreset = activePipelinePreset
        self.activeRecord = activeRecord
        self.lastPipelineDecision = lastPipelineDecision
        self.ledger = ledger
        self.activeRuleCandidate = activeRuleCandidate
        self.selectedSynergyId = selectedSynergyId
        self.splicedPartnerId = splicedPartnerId
        self.selectedSynergyView = selectedSynergyView
        self.statusBanner = statusBanner
    }

    public static func sampleDeterministicState(
        selectedTab: HeartbeatStudioTab = .heartbeat,
        isChromeCollapsed: Bool = false
    ) -> HeartbeatPipelineAndSynergyState {
        var state = HeartbeatPipelineAndSynergyState(
            selectedTab: selectedTab,
            isChromeCollapsed: isChromeCollapsed
        )
        // Pre-seed the clean grocery receipt into the ledger so Duplicate Replay works immediately,
        // while keeping the Hospital EOB mismatch active on Tab 2 so the Inline 1-Tap Human Review Card is visible.
        let cleanRec = PipelineDemoPreset.cleanGroceryReceipt.makeRecord()
        let (_, seededLedger) = VerifiedEtlPipelineEngine.ingestRecord(ledger: state.ledger, record: cleanRec)
        let eobRec = PipelineDemoPreset.hospitalEobMismatch.makeRecord()
        let (eobDec, finalLedger) = VerifiedEtlPipelineEngine.ingestRecord(ledger: seededLedger, record: eobRec)
        state.ledger = finalLedger
        state.activePipelinePreset = .hospitalEobMismatch
        state.activeRecord = eobRec
        state.lastPipelineDecision = eobDec
        return state
    }

    public var heartbeatResult: SovereignHeartbeatResult {
        SovereignHeartbeatEvaluator.evaluate(heartbeatContext)
    }

    public var selectedSynergy: ComposableSynergySpec {
        ComposableSynergyCatalog.allSynergies.first(where: { $0.id == selectedSynergyId })
            ?? ComposableSynergyCatalog.allSynergies[0]
    }

    public var splicedPartner: ComposableSynergySpec? {
        guard let pid = splicedPartnerId, pid != selectedSynergyId else { return nil }
        return ComposableSynergyCatalog.allSynergies.first(where: { $0.id == pid })
    }

    public var activeSplicedPlan: SplicedSynergyPlan {
        ComposableSynergyCatalog.splice(primary: selectedSynergy, partner: splicedPartner)
    }

    public mutating func applyQuickTest(_ preset: HeartbeatQuickTestPreset) {
        heartbeatContext = preset.context
        activeQuickTest = preset
        let res = heartbeatResult
        statusBanner = "Quick Test '\(preset.title)' → \(res.honestBadgeLabel) · \(res.llmTokensUsed) tok · \(HeartbeatStudioTokens.zeroBytesCloudNbsp)"
    }

    @discardableResult
    public mutating func runPipelinePreset(_ preset: PipelineDemoPreset) -> VerifiedPipelineDecision {
        activePipelinePreset = preset
        let rec = preset.makeRecord()
        // For Duplicate PDF Replay, ensure the original clean receipt hash is already in the ledger
        // so tapping Duplicate Replay always deterministically demonstrates idempotent deduplication!
        if preset == .duplicatePdfReplay && !ledger.seenHashes.contains(rec.sourceSha256Hex) {
            let cleanSeed = PipelineDemoPreset.cleanGroceryReceipt.makeRecord()
            ledger = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger, record: cleanSeed).updatedLedger
        }
        // For Clean Grocery Receipt, if the user wants a fresh commit demo on an already-seeded ledger,
        // evaluate against a fresh ledger hash if not yet committed, otherwise show honest idempotent dedup.
        activeRecord = rec
        let (decision, updated) = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger, record: rec)
        ledger = updated
        lastPipelineDecision = decision
        statusBanner = "Pipeline '\(preset.shortLabel)' → \(decision.badgeLabel) (+\(decision.recordsAdded) rows · \(HeartbeatStudioTokens.zeroBytesCloudNbsp))"
        return decision
    }

    @discardableResult
    public mutating func runActivePipelineRecord() -> VerifiedPipelineDecision {
        let (decision, updated) = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger, record: activeRecord)
        ledger = updated
        lastPipelineDecision = decision
        statusBanner = "6-Stage Verifier → \(decision.badgeLabel) (+\(decision.recordsAdded) rows · \(HeartbeatStudioTokens.zeroBytesCloudNbsp))"
        return decision
    }

    public mutating func adjustDeclaredTotal(deltaCents: Int) {
        activeRecord.declaredTotalCents = max(0, activeRecord.declaredTotalCents + deltaCents)
        lastPipelineDecision = VerifiedEtlPipelineEngine.evaluateRecord(activeRecord)
    }

    /// Fixes a conservation mismatch by recording the hidden fee line item (or aligning exact cents),
    /// commits the verified record atomically, and pins it as a permanent local Golden Test Case.
    @discardableResult
    public mutating func fixMismatchAndPinAsGoldenCase() -> VerifiedPipelineDecision {
        let originalDelta = activeRecord.discrepancyCents
        var fixed = activeRecord
        if originalDelta > 0 {
            let hiddenFee = PipelineLineItem(
                id: "li_resolved_fee_\(ledger.pinnedGoldenCases.count + 1)",
                label: "Verified Hidden Facility / Rounding Fee",
                amountCents: originalDelta,
                sourceSpan: "human_review:confirmed_delta_\(originalDelta)c"
            )
            fixed.lineItems.append(hiddenFee)
            fixed.lineItemsSumCents += originalDelta
        } else if originalDelta < 0 {
            fixed.discountCents += abs(originalDelta)
        }
        fixed.spanGrounded = true
        fixed.schemaValid = true
        fixed.alreadySeenHash = false
        let fixedPayload = "\(fixed.canonicalPayload)|human_fixed_delta=\(originalDelta)|pinned=\(ledger.pinnedGoldenCases.count + 1)"
        let repairedRecord = VerifiedPipelineRecord(
            id: "\(fixed.id)_verified",
            title: "\(fixed.title) (Human-Verified)",
            canonicalPayload: fixedPayload,
            lineItems: fixed.lineItems,
            lineItemsSumCents: fixed.lineItemsSumCents,
            taxCents: fixed.taxCents,
            discountCents: fixed.discountCents,
            declaredTotalCents: fixed.declaredTotalCents,
            spanGrounded: true,
            schemaValid: true,
            alreadySeenHash: false
        )
        let (decision, updatedLedger) = VerifiedEtlPipelineEngine.ingestRecord(ledger: ledger, record: repairedRecord)
        var nextLedger = updatedLedger
        let pinned = PinnedGoldenTestCase(
            id: "gold_\(nextLedger.pinnedGoldenCases.count + 1)",
            title: fixed.title,
            sourceSha256Prefix: repairedRecord.shortSha256Prefix,
            verifiedTotalCents: repairedRecord.declaredTotalCents,
            originalDiscrepancyCents: originalDelta
        )
        nextLedger.pinnedGoldenCases.append(pinned)
        activeRecord = repairedRecord
        ledger = nextLedger
        lastPipelineDecision = decision
        statusBanner = "Fixed \(VerifiedEtlPipelineEngine.formatCents(originalDelta, signed: true)) mismatch, committed verified & pinned Golden Case #\(nextLedger.pinnedGoldenCases.count) (\(HeartbeatStudioTokens.zeroBytesCloudNbsp))."
        return decision
    }

    public mutating func resetPipelineLedger() {
        ledger = VerifiedPipelineLedger()
        activePipelinePreset = .cleanGroceryReceipt
        activeRecord = PipelineDemoPreset.cleanGroceryReceipt.makeRecord()
        lastPipelineDecision = nil
        statusBanner = "Pipeline ledger reset (0 committed, 0 dupes, \(HeartbeatStudioTokens.zeroBytesCloudNbsp))."
    }

    public mutating func selectSynergy(_ synergy: ComposableSynergySpec) {
        selectedSynergyId = synergy.id
        selectedSynergyView = synergy.defaultViewMode
        if splicedPartnerId == synergy.id {
            splicedPartnerId = nil
        }
    }

    public mutating func toggleSplicePartner(_ partner: ComposableSynergySpec) {
        if partner.id == selectedSynergyId {
            splicedPartnerId = nil
        } else if splicedPartnerId == partner.id {
            splicedPartnerId = nil
        } else {
            splicedPartnerId = partner.id
        }
    }
}

// MARK: - 5. Responsive 2-Column Bento Layout (>= 700pt, Single Column on 375pt / AX4)

public struct HeartbeatStudioBentoLayout: Layout {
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
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }

        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useTwoColumns {
            let colWidth = floor((innerWidth - columnSpacing) / 2.0)
            var colHeights: [CGFloat] = [0, 0]
            var colCounts: [Int] = [0, 0]
            for subview in subviews {
                let col = colHeights[0] <= colHeights[1] ? 0 : 1
                let size = subview.sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                if colCounts[col] > 0 { colHeights[col] += rowSpacing }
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
                if colCounts[col] > 0 { colHeights[col] += rowSpacing }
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

// MARK: - 6. Native iOS SwiftUI View (Apple HIG, AX4, RTL, Full-Pixel Thumb Capsule & 2-Col Bento)

/// Native iOS SwiftUI Sovereign Heartbeat (`HEARTBEAT.md`), Verified 6-Stage Data Pipeline (`ETL1`)
/// & 12 Composable Cross-Domain Synergies Studio.
public struct HeartbeatPipelineAndSynergyView: View {
    public let scrollable: Bool
    public let biometricService: any BiometricAuthenticating
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var circularBadgeDiameter: CGFloat = 24

    @State private var state: HeartbeatPipelineAndSynergyState
    @State private var isRequestingHardwareBiometric: Bool = false
    @State private var biometricGateError: String? = nil

    private static let primaryCobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847) // #1D4ED8 (>= 7.1:1 w/ white)
    private static let verifiedEmeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275) // #065F46 (>= 7.8:1 w/ white)
    private static let criticalCrimsonFill = Color(red: 0.745, green: 0.071, blue: 0.235) // #BE123C (>= 6.3:1 w/ white)
    private static let warningAmberFill = Color(red: 0.573, green: 0.251, blue: 0.055) // #92400E (>= 7.0:1 w/ white)

    public init(
        initialState: HeartbeatPipelineAndSynergyState = .sampleDeterministicState(),
        scrollable: Bool = true,
        biometricService: any BiometricAuthenticating = AppleBiometricGateService(),
        onClose: (() -> Void)? = nil
    ) {
        self._state = State(initialValue: initialState)
        self.scrollable = scrollable
        self.biometricService = biometricService
        self.onClose = onClose
    }

    public var body: some View {
        Group {
            if scrollable {
                VStack(spacing: 0) {
                    if !state.isChromeCollapsed {
                        studioHeaderBar
                        Divider().background(SelfwarePalette.hairline)
                    }
                    ScrollView {
                        studioContentStack
                    }
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    studioThumbCapsuleBar
                        .padding(.horizontal, 12)
                        .padding(.top, 4)
                        .padding(.bottom, 6)
                }
            } else {
                VStack(spacing: 0) {
                    if !state.isChromeCollapsed {
                        studioHeaderBar
                        Divider().background(SelfwarePalette.hairline)
                    }
                    studioContentStack
                    studioThumbCapsuleBar
                        .padding(.horizontal, 12)
                        .padding(.bottom, 8)
                }
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("heartbeat_pipeline_synergy_view")
    }

    // MARK: - Top Header & Compact 3-Tab Switcher

    private var studioHeaderBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Heartbeat, Pipeline & Synergies")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "HEARTBEAT.md · ETL1 Integer Cents · 12 Synergies · \(HeartbeatStudioTokens.zeroBytesCloudNbsp)"))
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(HeartbeatStudioTokens.zeroBytesCloudNbsp, level: .verified)
                        .accessibilityIdentifier("hb_studio_zero_egress_badge")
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
                    .reportHigTouchTarget(id: "hb_studio_close_btn")
                    .accessibilityIdentifier("hb_studio_close_btn")
                    .accessibilityLabel("Close Heartbeat, Pipeline and Synergies Studio")
                }
            }

            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(HeartbeatStudioTokens.zeroBytesCloudNbsp, level: .verified)
                    .accessibilityIdentifier("hb_studio_zero_egress_badge")
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(HeartbeatStudioTab.allCases) { tab in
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
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(
                                    isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline,
                                    lineWidth: isSelected ? 1.5 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hb_studio_tab_\(tab.rawValue)")
                    .accessibilityIdentifier("hb_studio_tab_\(tab.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    // MARK: - Collapsible Bottom Thumb Capsule (>= 92% Usable Pixels When Collapsed)

    private var studioThumbCapsuleBar: some View {
        let hbRes = state.heartbeatResult
        let pulseColor: Color = hbRes.isHardBlocked
            ? SelfwarePalette.statusBlocked
            : (hbRes.outcome == .deferredThermalOrBattery ? SelfwarePalette.statusPartial : SelfwarePalette.statusVerified)
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                thumbCapsuleStatusCluster(pulseColor: pulseColor)
                Spacer(minLength: 4)
                thumbCapsuleControlsRow
            }
            VStack(alignment: .leading, spacing: 6) {
                thumbCapsuleStatusCluster(pulseColor: pulseColor)
                thumbCapsuleControlsRow
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, minHeight: HeartbeatStudioPixelMetrics.collapsedThumbCapsuleHeight, alignment: .leading)
        .background(SelfwarePalette.panel.opacity(0.96))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(
                    state.isChromeCollapsed ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                    lineWidth: 1.2
                )
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("hb_studio_thumb_capsule")
    }

    private func thumbCapsuleStatusCluster(pulseColor: Color) -> some View {
        HStack(spacing: 6) {
            Circle()
                .fill(pulseColor)
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
            Text(state.selectedTab.title)
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Text(SelfwareBiDi.isolateLtr(HeartbeatStudioTokens.zeroBytesNbsp))
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
        }
    }

    private var thumbCapsuleControlsRow: some View {
        HStack(spacing: 8) {
            Button {
                withStudioAnimation {
                    state.isChromeCollapsed.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: state.isChromeCollapsed ? "slider.horizontal.3" : "arrow.up.left.and.arrow.down.right")
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    Text(state.isChromeCollapsed ? "Controls (93%)" : "Full Pixel")
                        .font(.caption.weight(.bold))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(minWidth: 44, minHeight: 44)
                .background(Self.primaryCobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "hb_studio_chrome_toggle")
            .accessibilityIdentifier("hb_studio_chrome_toggle")
            .accessibilityLabel(state.isChromeCollapsed ? "Expand Studio Controls" : "Collapse Top Chrome to Full Pixel Mode")

            if state.isChromeCollapsed, let onClose {
                Button {
                    onClose()
                } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hb_studio_capsule_close_btn")
                .accessibilityIdentifier("hb_studio_capsule_close_btn")
                .accessibilityLabel("Close Studio")
            }
        }
    }

    // MARK: - Active Tab Content Stack

    private var studioContentStack: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let banner = state.statusBanner {
                statusBannerCard(banner, isError: state.selectedTab == .heartbeat && state.heartbeatResult.isHardBlocked)
                    .padding(.horizontal, 12)
                    .accessibilityIdentifier("hb_studio_status_banner")
            }

            switch state.selectedTab {
            case .heartbeat:
                heartbeatTabContent
            case .dataPipeline:
                dataPipelineTabContent
            case .composableSynergies:
                composableSynergiesTabContent
            }
        }
        .padding(.vertical, 12)
    }

    // MARK: - TAB 1: Sovereign Heartbeat (HEARTBEAT.md + HB1 + L0–L3)

    private var heartbeatTabContent: some View {
        let result = state.heartbeatResult
        return HeartbeatStudioBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            heartbeatVerdictHeroCard(result: result)
            heartbeatQuickTestsCard
            heartbeatAutonomyAndGatesCard
            heartbeatThermalBatteryCard
            heartbeatMarkdownPreviewCard(result: result)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_heartbeat")
    }

    private func heartbeatVerdictHeroCard(result: SovereignHeartbeatResult) -> some View {
        let borderColor: Color = result.isHardBlocked
            ? SelfwarePalette.statusBlocked
            : (result.outcome == .deferredThermalOrBattery ? SelfwarePalette.statusPartial : SelfwarePalette.statusVerified)
        return cardContainer(borderColor: borderColor.opacity(0.75)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("SOVEREIGN HEARTBEAT · HB1")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(result.honestBadgeLabel, level: result.outcome.badgeLevel)
                    .accessibilityIdentifier("hb_verdict_badge")
                HonestStatusBadge(result.secondaryReasonBadge, level: result.outcome.badgeLevel)
            }

            if result.isHardBlocked {
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: "xmark.shield.fill")
                        .font(.title3.weight(.bold))
                        .foregroundStyle(Color.white)
                        .padding(8)
                        .background(Self.criticalCrimsonFill)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .accessibilityHidden(true)

                    VStack(alignment: .leading, spacing: 4) {
                        Text(result.outcome == .blockedAutonomousL3
                             ? "HARD BLOCKED — Headless L3 Forbidden"
                             : "HARD BLOCKED — Tainted Auto-Mutation Quarantined")
                            .font(.subheadline.weight(.bold))
                            .foregroundStyle(SelfwarePalette.statusBlockedInk)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: result.explanation))
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.statusBlocked.opacity(0.10))
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1.5)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("hb_hard_blocked_crimson_shield")
            } else {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: result.explanation))
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            keyValueRow("Lean Outcome", value: result.outcome.rawValue)
            keyValueRow("Local LLM Tokens", value: "\(result.llmTokensUsed) / \(SovereignHeartbeatEvaluator.maxHeartbeatLlmTokens)")
            keyValueRow("Ambient Cloud Egress", value: HeartbeatStudioTokens.zeroBytesNbsp)
            keyValueRow("OS Background Scheduler", value: SovereignBackgroundScheduler.probeLiveOsRegistrationReceipt().honestStatusLabel)
            let hasVerifiedReceipt = state.heartbeatContext.verifiedBiometricReceipt?.verify(
                expectedBlueprintId: state.heartbeatContext.blueprintId
            ) == true
            keyValueRow("Local State Mutated", value: result.mutatedLocalState ? "YES (Foreground Evaluation)" : "NO (0 Mutations)")
            keyValueRow(
                "Foreground L3 Biometric Eval",
                value: (result.executedL3 && hasVerifiedReceipt)
                    ? "YES (Hardware Biometric Receipt)"
                    : "NO (Hardware Biometric Required)"
            )
        }
    }

    private var heartbeatQuickTestsCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("4 ONE-TAP HB1 QUICK TESTS")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("FAIL-CLOSED VERIFIED", level: .info)
            }

            VStack(alignment: .leading, spacing: 8) {
                ForEach(HeartbeatQuickTestPreset.allCases) { preset in
                    let isSelected = (state.activeQuickTest == preset)
                    let accentFill: Color = preset.expectedOutcome.isHardBlocked
                        ? Self.criticalCrimsonFill
                        : (preset == .thermalDeferral ? Self.warningAmberFill : Self.verifiedEmeraldFill)
                    Button {
                        withStudioAnimation {
                            state.applyQuickTest(preset)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: preset.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: preset.title))
                                .font(.caption.weight(.bold))
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 4)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(isSelected ? accentFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? accentFill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hb_quick_\(preset.rawValue)")
                    .accessibilityIdentifier("hb_quick_\(preset.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    private var heartbeatAutonomyAndGatesCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("AUTONOMY LEVEL (L0–L3) & SAFETY GATES")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(state.heartbeatContext.requestedLevel.shortCode, level: state.heartbeatContext.requestedLevel == .l3IrreversibleOrValue ? .blocked : .info)
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(HeartbeatAutonomyLevel.allCases) { level in
                    let isSelected = (state.heartbeatContext.requestedLevel == level)
                    let fill: Color = level == .l3IrreversibleOrValue ? Self.criticalCrimsonFill : Self.primaryCobaltFill
                    Button {
                        withStudioAnimation {
                            state.heartbeatContext.requestedLevel = level
                            state.activeQuickTest = nil
                        }
                    } label: {
                        Text(level.title)
                            .font(.caption.weight(isSelected ? .bold : .semibold))
                            .fixedSize(horizontal: false, vertical: true)
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(isSelected ? fill : SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(isSelected ? fill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hb_level_\(level.rawValue)")
                    .accessibilityIdentifier("hb_level_\(level.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            Text(state.heartbeatContext.requestedLevel.plainEnglishDescription)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            VStack(spacing: 8) {
                heartbeatToggleRow(
                    id: "hb_toggle_prefilter_delta",
                    title: "Rust Pre-Filter Delta Detected",
                    subtitle: state.heartbeatContext.prefilterDeltaDetected ? "Changed rows detected — proceed to circuit breaker" : "No delta — instant HEARTBEAT_OK (0 tokens)",
                    isOn: state.heartbeatContext.prefilterDeltaDetected,
                    activeColor: Self.primaryCobaltFill,
                    sfSymbol: "cpu"
                ) {
                    state.heartbeatContext.prefilterDeltaDetected.toggle()
                    state.activeQuickTest = nil
                }

                heartbeatToggleRow(
                    id: "hb_toggle_active_hours",
                    title: "In Active Hours Window",
                    subtitle: state.heartbeatContext.inActiveHours ? "Active daytime window" : "Quiet hours — stays silent (0 tokens)",
                    isOn: state.heartbeatContext.inActiveHours,
                    activeColor: Self.verifiedEmeraldFill,
                    sfSymbol: state.heartbeatContext.inActiveHours ? "sun.max.fill" : "moon.fill"
                ) {
                    state.heartbeatContext.inActiveHours.toggle()
                    state.activeQuickTest = nil
                }

                heartbeatToggleRow(
                    id: "hb_toggle_taint_present",
                    title: "Untrusted Input Taint Present",
                    subtitle: state.heartbeatContext.taintPresent ? "External OCR/PDF/BLE taint — blocks L1/L3 mutations" : "Clean local trusted input",
                    isOn: state.heartbeatContext.taintPresent,
                    activeColor: Self.criticalCrimsonFill,
                    sfSymbol: "exclamationmark.triangle.fill"
                ) {
                    state.heartbeatContext.taintPresent.toggle()
                    state.activeQuickTest = nil
                }

                heartbeatHardwareBiometricGateRow
            }
        }
    }

    private var heartbeatThermalBatteryCard: some View {
        let constrained = SovereignHeartbeatEvaluator.isThermalOrBatteryConstrained(state.heartbeatContext)
        return cardContainer(borderColor: constrained ? SelfwarePalette.statusBlocked.opacity(0.65) : SelfwarePalette.hairline) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("THERMAL & BATTERY CIRCUIT BREAKER")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    "T\(state.heartbeatContext.thermalState)/4",
                    level: state.heartbeatContext.thermalState >= 3 ? .blocked : (state.heartbeatContext.thermalState == 2 ? .partial : .verified)
                )
                HonestStatusBadge(
                    "\(state.heartbeatContext.batteryPct)% \(state.heartbeatContext.pluggedIn ? "AC" : "BAT")",
                    level: (!state.heartbeatContext.pluggedIn && state.heartbeatContext.batteryPct < 15) ? .blocked : .verified
                )
            }

            Text("THERMAL STATE (0 NOMINAL · 3–4 DEFER)")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(0...4, id: \.self) { level in
                    let isSelected = (state.heartbeatContext.thermalState == level)
                    let fill: Color = level >= 3 ? Self.criticalCrimsonFill : (level == 2 ? Self.warningAmberFill : Self.verifiedEmeraldFill)
                    Button {
                        withStudioAnimation {
                            state.heartbeatContext.thermalState = level
                            state.activeQuickTest = nil
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: level >= 3 ? "flame.fill" : "cpu")
                                .font(.caption2.weight(.bold))
                                .accessibilityHidden(true)
                            Text("T\(level)")
                                .font(.caption.monospaced().weight(.bold))
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(isSelected ? fill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? fill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hb_thermal_\(level)")
                    .accessibilityIdentifier("hb_thermal_\(level)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            Text("BATTERY LEVEL (5%–100%) & CHARGER")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach([5, 14, 15, 50, 85, 100], id: \.self) { pct in
                    let isSelected = (state.heartbeatContext.batteryPct == pct)
                    let fill = (pct < 15 && !state.heartbeatContext.pluggedIn) ? Self.criticalCrimsonFill : Self.primaryCobaltFill
                    Button {
                        withStudioAnimation {
                            state.heartbeatContext.batteryPct = pct
                            state.activeQuickTest = nil
                        }
                    } label: {
                        Text("\(pct)%")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 48, minHeight: 44)
                            .background(isSelected ? fill : SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(isSelected ? fill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hb_battery_\(pct)")
                    .accessibilityIdentifier("hb_battery_\(pct)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }

                Button {
                    withStudioAnimation {
                        state.heartbeatContext.batteryPct = max(5, state.heartbeatContext.batteryPct - 5)
                        state.activeQuickTest = nil
                    }
                } label: {
                    Text("-5%")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hb_battery_minus5")
                .accessibilityIdentifier("hb_battery_minus5")

                Button {
                    withStudioAnimation {
                        state.heartbeatContext.batteryPct = min(100, state.heartbeatContext.batteryPct + 5)
                        state.activeQuickTest = nil
                    }
                } label: {
                    Text("+5%")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hb_battery_plus5")
                .accessibilityIdentifier("hb_battery_plus5")
            }

            heartbeatToggleRow(
                id: "hb_toggle_plugged_in",
                title: state.heartbeatContext.pluggedIn ? "Plugged In (AC Power Active)" : "On Battery Power — Tap to Plug In",
                subtitle: "Plugged-in devices below 15% are permitted when thermal < 3.",
                isOn: state.heartbeatContext.pluggedIn,
                activeColor: Self.verifiedEmeraldFill,
                sfSymbol: state.heartbeatContext.pluggedIn ? "bolt.fill" : "battery.100"
            ) {
                state.heartbeatContext.pluggedIn.toggle()
                state.activeQuickTest = nil
            }
        }
    }

    private func heartbeatMarkdownPreviewCard(result: SovereignHeartbeatResult) -> some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("DECLARATIVE HEARTBEAT.MD SPEC")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("LOCAL ONLY · \(HeartbeatStudioTokens.zeroBytesNbsp)", level: .verified)
            }
            Text(SelfwareBiDi.isolateLtr(SovereignHeartbeatEvaluator.renderHeartbeatMarkdownSpec(for: state.heartbeatContext, result: result)))
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    // MARK: - TAB 2: 6-Stage Verified Local Data Pipeline & Golden-Set Accuracy Lab

    private var dataPipelineTabContent: some View {
        HeartbeatStudioBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            pipelineDemoPresetsAndLedgerCard
            pipelineConservationInspectorCard
            pipelineSixStagesCard
            goldenSetRegressionGateCard
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_data_pipeline")
    }

    private var pipelineDemoPresetsAndLedgerCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("6-STAGE VERIFIED ETL · ETL1")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                if let dec = state.lastPipelineDecision {
                    HonestStatusBadge(dec.badgeLabel, level: dec.badgeLevel)
                        .accessibilityIdentifier("etl_last_decision_badge")
                }
                HonestStatusBadge("ZERO FLOATS · INTEGER CENTS", level: .verified)
            }

            Text("3 ONE-TAP PIPELINE DEMO PRESETS")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(SelfwarePalette.textMuted)

            VStack(spacing: 8) {
                ForEach(PipelineDemoPreset.allCases) { preset in
                    let isSelected = (state.activePipelinePreset == preset)
                    let fill: Color = preset == .hospitalEobMismatch
                        ? Self.warningAmberFill
                        : (preset == .duplicatePdfReplay ? Self.primaryCobaltFill : Self.verifiedEmeraldFill)
                    Button {
                        withStudioAnimation {
                            _ = state.runPipelinePreset(preset)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: preset.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: preset.title))
                                .font(.caption.weight(.bold))
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 4)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(isSelected ? fill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? fill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "etl_preset_\(preset.rawValue)")
                    .accessibilityIdentifier("etl_preset_\(preset.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            keyValueRow("Verified Committed Rows", value: "\(state.ledger.committedCount)")
            keyValueRow("Idempotent Dup Skips", value: "\(state.ledger.duplicateSkipsCount) (0 Dupes)")
            keyValueRow("Human Review Queue", value: "\(state.ledger.reviewQueueCount)")
            keyValueRow("Pinned Golden Cases", value: "\(state.ledger.pinnedGoldenCases.count)")
            keyValueRow("Ambient Cloud Egress", value: HeartbeatStudioTokens.zeroBytesNbsp)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                Button {
                    withStudioAnimation {
                        _ = state.runActivePipelineRecord()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "checkmark.shield.fill")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Run 6-Stage Pipeline")
                            .font(.caption.weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(Self.primaryCobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "etl_run_active_btn")
                .accessibilityIdentifier("etl_run_active_btn")

                Button {
                    withStudioAnimation {
                        state.resetPipelineLedger()
                    }
                } label: {
                    Text("Reset Ledger")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "etl_reset_ledger_btn")
                .accessibilityIdentifier("etl_reset_ledger_btn")
            }
        }
    }

    private var pipelineConservationInspectorCard: some View {
        let rec = state.activeRecord
        let holds = VerifiedEtlPipelineEngine.conservationHolds(rec)
        let delta = rec.discrepancyCents
        return cardContainer(borderColor: holds ? SelfwarePalette.statusVerified.opacity(0.65) : SelfwarePalette.statusBlocked.opacity(0.75)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("EXACT INTEGER-CENT CONSERVATION")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    holds ? "CONSERVATION HOLDS (0¢)" : "MISMATCH (\(VerifiedEtlPipelineEngine.formatCents(delta, signed: true)))",
                    level: holds ? .verified : .blocked
                )
            }

            Text(rec.title)
                .font(.subheadline.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            keyValueRow("SHA-256 Digest", value: "\(rec.shortSha256Prefix)…")
            keyValueRow("Line Items Sum (cents)", value: "\(VerifiedEtlPipelineEngine.formatCents(rec.lineItemsSumCents)) (\(rec.lineItemsSumCents)¢)")
            keyValueRow("Tax (cents)", value: "\(VerifiedEtlPipelineEngine.formatCents(rec.taxCents)) (\(rec.taxCents)¢)")
            keyValueRow("Discount (cents)", value: "\(VerifiedEtlPipelineEngine.formatCents(rec.discountCents)) (\(rec.discountCents)¢)")
            keyValueRow("Declared Total (cents)", value: "\(VerifiedEtlPipelineEngine.formatCents(rec.declaredTotalCents)) (\(rec.declaredTotalCents)¢)")

            Text(SelfwareBiDi.isolateLtr("Equation: \(rec.lineItemsSumCents)¢ + \(rec.taxCents)¢ \(holds ? "==" : "!=") \(rec.declaredTotalCents)¢ + \(rec.discountCents)¢"))
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(holds ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk)
                .fixedSize(horizontal: false, vertical: true)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach([(-1, "-$0.01"), (1, "+$0.01"), (1250, "+$12.50")], id: \.0) { deltaVal, label in
                    Button {
                        withStudioAnimation {
                            state.adjustDeclaredTotal(deltaCents: deltaVal)
                        }
                    } label: {
                        Text(SelfwareBiDi.isolateLtr("Total \(label)"))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "etl_tweak_\(deltaVal)")
                    .accessibilityIdentifier("etl_tweak_\(deltaVal)")
                }
            }

            // Inline 1-Tap Human Review Card whenever conservation mismatches or span is ungrounded!
            if !holds || !rec.spanGrounded {
                VStack(alignment: .leading, spacing: 8) {
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(SelfwarePalette.statusBlockedInk)
                            .accessibilityHidden(true)
                        Text("INLINE 1-TAP HUMAN REVIEW CARD")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.statusBlockedInk)
                        HonestStatusBadge("NEVER SILENTLY COMMITTED", level: .blocked)
                    }

                    Text(
                        !holds
                        ? "Discrepancy of \(VerifiedEtlPipelineEngine.formatCents(delta, signed: true)) (\(abs(delta))¢) detected between itemized CPT/receipt lines (\(VerifiedEtlPipelineEngine.formatCents(rec.leftSideCents))) and declared total (\(VerifiedEtlPipelineEngine.formatCents(rec.rightSideCents))). Vault commit blocked fail-closed."
                        : "Extracted field lacks a grounded source bounding box. Confirm source crop before committing."
                    )
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                    Button {
                        withStudioAnimation {
                            _ = state.fixMismatchAndPinAsGoldenCase()
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "pin.fill")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text("Fix & Pin as Golden Test Case")
                                .font(.caption.weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(Self.verifiedEmeraldFill)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "etl_fix_and_pin_golden_btn")
                    .accessibilityIdentifier("etl_fix_and_pin_golden_btn")
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.statusBlocked.opacity(0.08))
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1.5)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .accessibilityIdentifier("etl_inline_human_review_card")
            }
        }
    }

    private var pipelineSixStagesCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("6-STAGE DETERMINISTIC PIPELINE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("IDEMPOTENT · \(HeartbeatStudioTokens.zeroBytesNbsp)", level: .verified)
            }

            ForEach(EtlPipelineStage.allCases) { stage in
                HStack(alignment: .top, spacing: 10) {
                    Text("\(stage.rawValue)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                        .background(SelfwarePalette.chromeAccent.opacity(0.16))
                        .clipShape(Circle())
                    VStack(alignment: .leading, spacing: 2) {
                        Text(stage.shortTitle)
                            .font(.caption.weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: stage.detail))
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
    }

    private var goldenSetRegressionGateCard: some View {
        let candidate = state.activeRuleCandidate
        let promoted = candidate.canPromote
        return cardContainer(borderColor: promoted ? SelfwarePalette.statusVerified.opacity(0.75) : SelfwarePalette.statusBlocked.opacity(0.75)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("GOLDEN-SET REGRESSION GATE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(
                    promoted ? "PROMOTION PASSED" : "PROMOTION BLOCKED",
                    level: promoted ? .verified : .blocked
                )
                .accessibilityIdentifier("etl_golden_gate_badge")
            }

            keyValueRow("Candidate Rule", value: candidate.ruleVersionLabel)
            keyValueRow("Golden Field Accuracy", value: "\(VerifiedEtlPipelineEngine.formatBps(candidate.goldenAccuracyBps)) (min \(VerifiedEtlPipelineEngine.formatBps(candidate.minRequiredBps)))")
            keyValueRow("Conservation Failures", value: "\(candidate.conservationFails) (must be 0)")
            keyValueRow("Active Pinned Suite", value: "\(state.ledger.pinnedGoldenCases.count) Golden Cases")

            VStack(spacing: 8) {
                ForEach(Array(VerifiedEtlPipelineEngine.defaultRuleCandidates.enumerated()), id: \.offset) { idx, preset in
                    let isSelected = (state.activeRuleCandidate == preset)
                    let fill: Color = preset.canPromote ? Self.verifiedEmeraldFill : Self.criticalCrimsonFill
                    Button {
                        withStudioAnimation {
                            state.activeRuleCandidate = preset
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: preset.canPromote ? "checkmark.seal.fill" : "xmark.shield.fill")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: preset.ruleVersionLabel))
                                .font(.caption.weight(.bold))
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 4)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(isSelected ? fill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? fill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "etl_golden_preset_\(idx)")
                    .accessibilityIdentifier("etl_golden_preset_\(idx)")
                }
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                Button {
                    withStudioAnimation {
                        state.activeRuleCandidate.goldenAccuracyBps = max(0, state.activeRuleCandidate.goldenAccuracyBps - 50)
                    }
                } label: {
                    Text("-0.50% Acc")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "etl_golden_acc_minus")
                .accessibilityIdentifier("etl_golden_acc_minus")

                Button {
                    withStudioAnimation {
                        state.activeRuleCandidate.goldenAccuracyBps = min(10_000, state.activeRuleCandidate.goldenAccuracyBps + 50)
                    }
                } label: {
                    Text("+0.50% Acc")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SelfwarePalette.hairline, lineWidth: 1))
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "etl_golden_acc_plus")
                .accessibilityIdentifier("etl_golden_acc_plus")

                Button {
                    withStudioAnimation {
                        state.activeRuleCandidate.conservationFails = state.activeRuleCandidate.conservationFails == 0 ? 1 : 0
                    }
                } label: {
                    Text(state.activeRuleCandidate.conservationFails == 0 ? "Inject 1¢ Fail" : "Clear Fail (0)")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(state.activeRuleCandidate.conservationFails == 0 ? Self.criticalCrimsonFill : Self.verifiedEmeraldFill)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "etl_golden_toggle_fail")
                .accessibilityIdentifier("etl_golden_toggle_fail")
            }
        }
    }

    // MARK: - TAB 3: 12 Novel Composable Cross-Domain Synergies

    private var composableSynergiesTabContent: some View {
        let plan = state.activeSplicedPlan
        return HeartbeatStudioBentoLayout(
            wideThreshold: 700,
            horizontalPadding: 12,
            columnSpacing: 12,
            rowSpacing: 12,
            forceSingleColumn: dynamicTypeSize.isAccessibilitySize
        ) {
            synergyCatalogBrowserCard
            synergySelectedInspectorCard(plan: plan)
            synergyPolymorphicViewCard(plan: plan)
            synergySpliceComposerCard(plan: plan)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab_content_composable_synergies")
    }

    private var synergyCatalogBrowserCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("12 COMPOSABLE CROSS-DOMAIN SYNERGIES")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("12 FLAGSHIP · \(HeartbeatStudioTokens.zeroBytesNbsp)", level: .verified)
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(ComposableSynergyCatalog.allSynergies) { synergy in
                    let isSelected = (state.selectedSynergyId == synergy.id)
                    Button {
                        withStudioAnimation {
                            state.selectSynergy(synergy)
                        }
                    } label: {
                        Text(synergy.shortChipTitle)
                            .font(.caption.weight(isSelected ? .bold : .medium))
                            .fixedSize(horizontal: false, vertical: true)
                            .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(isSelected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "syn_select_\(synergy.id)")
                    .accessibilityIdentifier("syn_select_\(synergy.id)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    private func synergySelectedInspectorCard(plan: SplicedSynergyPlan) -> some View {
        cardContainer(borderColor: SelfwarePalette.chromeAccent.opacity(0.65)) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("TYPED COMPONENT CHAIN")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(plan.effectiveTaint.badgeLabel, level: plan.effectiveTaint.badgeLevel)
                    .accessibilityIdentifier("syn_taint_badge")
                HonestStatusBadge(HeartbeatStudioTokens.zeroBytesEgressNbsp, level: .verified)
                    .accessibilityIdentifier("syn_egress_badge")
            }

            Text(plan.primary.title)
                .font(.subheadline.weight(.bold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            if let partner = plan.partner {
                Text("Spliced with: \(partner.title)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .fixedSize(horizontal: false, vertical: true)
            }

            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(plan.chainSteps.enumerated()), id: \.offset) { idx, step in
                    HStack(alignment: .top, spacing: 10) {
                        Text("\(idx + 1)")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .frame(width: max(24, circularBadgeDiameter), height: max(24, circularBadgeDiameter))
                            .background(SelfwarePalette.chromeAccent.opacity(0.16))
                            .clipShape(Circle())
                        VStack(alignment: .leading, spacing: 2) {
                            Text(step.stage.uppercased())
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.textMuted)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: step.detail))
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
            }
        }
    }

    private func synergyPolymorphicViewCard(plan: SplicedSynergyPlan) -> some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("POLYMORPHIC VIEW SWITCHER")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(state.selectedSynergyView.title.uppercased(), level: .info)
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(SynergyPolymorphicViewMode.allCases) { mode in
                    let isSelected = (state.selectedSynergyView == mode)
                    Button {
                        withStudioAnimation {
                            state.selectedSynergyView = mode
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: mode.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(mode.title)
                                .font(.caption.weight(isSelected ? .bold : .semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.primaryCobaltFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSelected ? Self.primaryCobaltFill : SelfwarePalette.hairline, lineWidth: isSelected ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "syn_view_\(mode.rawValue)")
                    .accessibilityIdentifier("syn_view_\(mode.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            switch state.selectedSynergyView {
            case .kpiBento:
                VStack(alignment: .leading, spacing: 8) {
                    keyValueRow(plan.primary.primaryKpiLabel, value: plan.primary.primaryKpiValue)
                    keyValueRow("Monotonic Taint Lattice", value: plan.effectiveTaint.badgeLabel)
                    keyValueRow("Autonomy Ceiling", value: plan.effectiveAutonomyCeiling.title)
                    keyValueRow("Cloud Egress", value: HeartbeatStudioTokens.zeroBytesNbsp)
                    keyValueRow("Formal Bounds", value: plan.primary.proofTheoremRef)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

            case .table:
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(plan.chainSteps.enumerated()), id: \.offset) { _, row in
                        keyValueRow(row.stage, value: row.detail)
                    }
                    keyValueRow("Egress", value: HeartbeatStudioTokens.zeroBytesNbsp)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

            case .timeline:
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(plan.chainSteps.enumerated()), id: \.offset) { idx, row in
                        HStack(alignment: .top, spacing: 8) {
                            Text("T+\(idx + 1)")
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(row.stage): \(row.detail)"))
                                .font(.caption)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

            case .canonicalMd:
                Text(SelfwareBiDi.isolateLtr(ComposableSynergyCatalog.renderCanonicalMarkdown(for: plan, activeView: .canonicalMd)))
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

    private func synergySpliceComposerCard(plan: SplicedSynergyPlan) -> some View {
        let spliceCandidates = Array(ComposableSynergyCatalog.allSynergies.filter { $0.id != state.selectedSynergyId }.prefix(4))
        return cardContainer {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                Text("LIVE MONOTONIC SPLICE COMPOSER")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("MONOTONIC TAINT LOCK", level: .verified)
            }

            Text("Splice a second synergy onto '\(plan.primary.shortChipTitle)'. Taint strictly joins monotonically (Clean ∨ Tainted = Tainted -> Human Gate) and cloud egress remains \(HeartbeatStudioTokens.zeroBytesNbsp).")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(spliceCandidates) { candidate in
                    let isSpliced = (state.splicedPartnerId == candidate.id)
                    Button {
                        withStudioAnimation {
                            state.toggleSplicePartner(candidate)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "link")
                                .font(.caption2.weight(.bold))
                                .accessibilityHidden(true)
                            Text(candidate.shortChipTitle)
                                .font(.caption.weight(isSpliced ? .bold : .medium))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSpliced ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSpliced ? Self.verifiedEmeraldFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(isSpliced ? Self.verifiedEmeraldFill : SelfwarePalette.hairline, lineWidth: isSpliced ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "syn_splice_\(candidate.id)")
                    .accessibilityIdentifier("syn_splice_\(candidate.id)")
                    .accessibilityAddTraits(isSpliced ? [.isSelected] : [])
                }
            }
        }
    }

    // MARK: - Shared UI Helpers

    private func heartbeatToggleRow(
        id: String,
        title: String,
        subtitle: String,
        isOn: Bool,
        activeColor: Color,
        sfSymbol: String,
        action: @escaping () -> Void
    ) -> some View {
        Button {
            withStudioAnimation {
                action()
            }
        } label: {
            HStack(alignment: .center, spacing: 10) {
                Image(systemName: sfSymbol)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(isOn ? Color.white : SelfwarePalette.textPrimary)
                    .frame(width: 28, height: 28)
                    .background(isOn ? activeColor : SelfwarePalette.panel)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: subtitle))
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer(minLength: 4)

                Text(isOn ? "ON" : "OFF")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(isOn ? Color.white : SelfwarePalette.textMuted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(isOn ? activeColor : SelfwarePalette.panel)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(isOn ? activeColor.opacity(0.75) : SelfwarePalette.hairline, lineWidth: isOn ? 1.5 : 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(isOn ? [.isSelected] : [])
    }

    private var heartbeatHardwareBiometricGateRow: some View {
        let isReceiptVerified = state.heartbeatContext.verifiedBiometricReceipt?.verify(
            expectedBlueprintId: state.heartbeatContext.blueprintId
        ) == true
        let statusText = isReceiptVerified
            ? "YES (Hardware Biometric Receipt)"
            : "NO (Hardware Biometric Required)"
        let subtitleText: String = {
            if let err = biometricGateError {
                return err
            }
            if let receipt = state.heartbeatContext.verifiedBiometricReceipt, isReceiptVerified {
                return "SEP P-256 ECDSA verified · nonce \(receipt.challengeNonce.prefix(14))… (tap to revoke)"
            }
            return "Requires physical Secure Enclave Face ID / Touch ID P-256 receipt (no UI toggle)"
        }()

        return Button {
            if isReceiptVerified {
                withStudioAnimation {
                    state.heartbeatContext.verifiedBiometricReceipt = nil
                    state.heartbeatContext.liveHumanBiometricApproved = false
                    state.activeQuickTest = nil
                    biometricGateError = nil
                }
                return
            }
            guard !isRequestingHardwareBiometric else { return }
            isRequestingHardwareBiometric = true
            biometricGateError = nil
            let bp = state.heartbeatContext.blueprintId
            let gate = biometricService
            Task {
                do {
                    let receipt = try await gate.requestHeartbeatL3HardwareReceipt(blueprintId: bp)
                    await MainActor.run {
                        isRequestingHardwareBiometric = false
                        guard receipt.verify(expectedBlueprintId: bp) else {
                            state.heartbeatContext.verifiedBiometricReceipt = nil
                            state.heartbeatContext.liveHumanBiometricApproved = false
                            biometricGateError = "Rejected unverified biometric receipt — L3 remains fail-closed."
                            return
                        }
                        withStudioAnimation {
                            state.heartbeatContext.verifiedBiometricReceipt = receipt
                            state.heartbeatContext.liveHumanBiometricApproved = false
                            state.activeQuickTest = nil
                        }
                    }
                } catch {
                    await MainActor.run {
                        isRequestingHardwareBiometric = false
                        state.heartbeatContext.verifiedBiometricReceipt = nil
                        state.heartbeatContext.liveHumanBiometricApproved = false
                        biometricGateError = error.localizedDescription
                    }
                }
            }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: isReceiptVerified ? "checkmark.shield.fill" : "faceid")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(isReceiptVerified ? Color.white : SelfwarePalette.chromeAccentInk)
                    .frame(width: 30, height: 30)
                    .background(isReceiptVerified ? Self.verifiedEmeraldFill : SelfwarePalette.panel)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 2) {
                    Text("Hardware Biometric Receipt Gate (SEP P-256)")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(statusText) · \(subtitleText)"))
                        .font(.caption2)
                        .foregroundStyle(biometricGateError != nil ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer(minLength: 4)

                Text(isReceiptVerified ? "REVOKE" : (isRequestingHardwareBiometric ? "VERIFY…" : "ATTEST"))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(isReceiptVerified ? Self.verifiedEmeraldFill : Self.primaryCobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(
                        isReceiptVerified ? Self.verifiedEmeraldFill.opacity(0.75) : SelfwarePalette.hairline,
                        lineWidth: isReceiptVerified ? 1.5 : 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "hb_action_hardware_biometric_gate")
        .accessibilityIdentifier("hb_action_hardware_biometric_gate")
        .accessibilityValue(statusText)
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
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(
                        (isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.45),
                        lineWidth: 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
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
